//! Product datagram plane (ADR-0046), behind the non-default `udp-carrier` feature.
//!
//! ADR-0046 decision 11 makes UDP a required product capability carried on its **own** datagram
//! path: each datagram keeps its boundary and length, nothing converts UDP into the TCP stream, and
//! authentication is the tunnel's own model (pinned peer identity plus a CA-issued chain with CRL).
//! This module is that path:
//!
//! * `serve` owns the exit-side QUIC endpoint (`udp.listen`) and a per-flow UDP socket towards the
//!   configured `udp.target`. A datagram arriving on a session is written to the target socket as
//!   one datagram; each reply is one datagram back with the same flow id.
//! * `forward` owns the user-facing UDP socket (`udp.listen`), maps a client address to a flow id,
//!   and carries those datagrams over an authenticated QUIC session to the exit side.
//!
//! Decisions this module implements, recorded in ADR-0046 decision 12:
//!
//! 1. **Payload protection is the QUIC/TLS 1.3 AEAD**: no second encryption layer inside, because
//!    the tunnel's TCP carrier already relies on TLS 1.3 for confidentiality and both planes use
//!    the same identity. A sequence number is carried for loss accounting, not replay defence.
//! 2. **Address validation is delegated to `quinn`'s handshake and bounded by our own accounting**:
//!    a handshake slot is taken before any per-source state exists, the per-source cap is applied on
//!    `Incoming::remote_address`, and no application work happens before the handshake completes.
//! 3. **Flood control is ours**: one token bucket per session bounds the datagrams the application
//!    parses, and excess is dropped and counted rather than queued.
//! 4. **Bounded accept**: at most `MAX_SESSIONS` live sessions and `MAX_PENDING_HANDSHAKES`
//!    concurrent handshakes, at most `MAX_PENDING_PER_IP` per source address, at most
//!    `MAX_FLOWS_PER_SESSION` flows per session, each flow idle-expired.
//! 5. **Fail closed, never fall back to TCP**: a rejected datagram (over the ceiling, undecodable,
//!    over the rate, unknown flow) is dropped with a log line and a counter; a lost session is
//!    re-established as a fresh QUIC session and nothing here ever opens a TCP stream.
//! 6. **Tunnel authorization is explicit**: the control hello carries the tunnel id, the direction,
//!    the protocol generation and both peer ids, and both sides refuse a mismatch before any
//!    datagram is forwarded.

use crate::session_status::Stage;
use anyhow::{Context, Result, bail, ensure};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, mpsc, watch};

/// Distinct ALPN: a misdirected client (or a TCP carrier) cannot complete this handshake.
pub const ALPN: &[u8] = b"baft-udp-datagram/1";
/// Assumed minimum path MTU (ADR-0046 decision 5); the application never fragments.
pub const MAX_DATAGRAM: usize = 1200;
/// magic(4) + version(1) + flow(4) + sequence(8) + payload length(2).
pub const HEADER_LEN: usize = 19;
/// Largest payload one datagram can carry. Anything above this is refused visibly, never truncated.
pub const MAX_PAYLOAD: usize = MAX_DATAGRAM - HEADER_LEN;
/// Bounded control-plane hello; a longer stream is refused before parsing.
pub const MAX_HELLO: usize = 256;
pub const NONCE_LEN: usize = 16;
const FRAME_MAGIC: &[u8; 4] = b"BUD2";
const HELLO_MAGIC: &[u8; 4] = b"BUH2";
const VERSION: u8 = 2;

/// Concurrent authenticated sessions one exit-side process serves.
pub const MAX_SESSIONS: usize = 8;
/// Concurrent handshakes; each also holds a per-source slot before it can allocate flow state.
pub const MAX_PENDING_HANDSHAKES: usize = 8;
/// Concurrent handshakes from one source address.
pub const MAX_PENDING_PER_IP: usize = 2;
/// Flows (distinct client addresses) one session may carry.
pub const MAX_FLOWS_PER_SESSION: usize = 256;
/// A flow with no traffic for this long is expired and its socket closed.
pub const FLOW_IDLE: Duration = Duration::from_secs(60);
/// Application-level datagram rate per session, and the burst it allows.
pub const DATAGRAMS_PER_SECOND: u32 = 4096;
pub const DATAGRAMS_BURST: u32 = 512;
/// Datagrams a forwarder may hold for a disconnected session before dropping new ones.
pub const SESSION_QUEUE: usize = 512;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const RECONNECT_MIN_MS: u64 = 200;
const RECONNECT_MAX_MS: u64 = 5_000;

// ---------------------------------------------------------------------------
// Wire format
// ---------------------------------------------------------------------------

/// One application datagram: `BUD2 | version | flow | sequence | len | payload`.
pub fn encode_datagram(flow: u32, sequence: u64, payload: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        payload.len() <= MAX_PAYLOAD,
        "datagram of {} bytes exceeds the {MAX_PAYLOAD}-byte payload ceiling of a {MAX_DATAGRAM}-byte MTU",
        payload.len()
    );
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(FRAME_MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&flow.to_be_bytes());
    out.extend_from_slice(&sequence.to_be_bytes());
    out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

/// Parse one datagram frame. Every malformed form fails closed with an error, never a panic.
pub fn decode_datagram(bytes: &[u8]) -> Result<(u32, u64, &[u8])> {
    ensure!(
        bytes.len() >= HEADER_LEN,
        "frame of {} bytes is shorter than the {HEADER_LEN}-byte header",
        bytes.len()
    );
    ensure!(&bytes[0..4] == FRAME_MAGIC, "frame magic mismatch");
    ensure!(bytes[4] == VERSION, "frame version {} refused", bytes[4]);
    let flow = u32::from_be_bytes(bytes[5..9].try_into().expect("4-byte slice"));
    let sequence = u64::from_be_bytes(bytes[9..17].try_into().expect("8-byte slice"));
    let len = u16::from_be_bytes(bytes[17..19].try_into().expect("2-byte slice")) as usize;
    ensure!(
        len <= MAX_PAYLOAD,
        "declared payload {len} exceeds the {MAX_PAYLOAD}-byte ceiling"
    );
    ensure!(
        bytes.len() == HEADER_LEN + len,
        "declared payload {len} does not match the {} frame bytes",
        bytes.len()
    );
    Ok((flow, sequence, &bytes[HEADER_LEN..]))
}

/// Which side of the handshake a hello comes from. Both values are checked by the other side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Client,
    Server,
}

impl Role {
    fn code(self) -> u8 {
        match self {
            Role::Client => 1,
            Role::Server => 2,
        }
    }

    fn from_code(code: u8) -> Result<Self> {
        match code {
            1 => Ok(Role::Client),
            2 => Ok(Role::Server),
            other => bail!("hello carries unknown role {other}"),
        }
    }
}

/// The control-plane hello: identity and authorization inputs, plus a liveness nonce.
#[derive(Debug, PartialEq, Eq)]
pub struct Hello<'a> {
    pub role: Role,
    pub tunnel_id: &'a str,
    pub peer_id: &'a str,
    pub protocol_version: u16,
    pub reverse: bool,
    pub nonce: [u8; NONCE_LEN],
}

/// `BUH2 | version | role | reverse | protocol | nonce | tunnel_len | peer_len | tunnel | peer`.
pub fn encode_hello(hello: &Hello<'_>) -> Result<Vec<u8>> {
    validate_id(hello.tunnel_id, "tunnel id")?;
    validate_id(hello.peer_id, "peer id")?;
    let mut out = Vec::with_capacity(MAX_HELLO);
    out.extend_from_slice(HELLO_MAGIC);
    out.push(VERSION);
    out.push(hello.role.code());
    out.push(u8::from(hello.reverse));
    out.extend_from_slice(&hello.protocol_version.to_be_bytes());
    out.extend_from_slice(&hello.nonce);
    out.push(hello.tunnel_id.len() as u8);
    out.push(hello.peer_id.len() as u8);
    out.extend_from_slice(hello.tunnel_id.as_bytes());
    out.extend_from_slice(hello.peer_id.as_bytes());
    ensure!(
        out.len() <= MAX_HELLO,
        "hello of {} bytes exceeds {MAX_HELLO}",
        out.len()
    );
    Ok(out)
}

/// Parse a bounded hello. Unknown versions, roles, ids and trailing bytes are refused.
pub fn decode_hello(bytes: &[u8]) -> Result<Hello<'_>> {
    // magic(4) + version(1) + role(1) + reverse(1) + protocol(2) + nonce(16) + two lengths(2).
    const FIXED: usize = 4 + 1 + 1 + 1 + 2 + NONCE_LEN + 2;
    ensure!(bytes.len() >= FIXED, "hello is shorter than its header");
    ensure!(bytes.len() <= MAX_HELLO, "hello exceeds {MAX_HELLO} bytes");
    ensure!(&bytes[0..4] == HELLO_MAGIC, "hello magic mismatch");
    ensure!(bytes[4] == VERSION, "hello version {} refused", bytes[4]);
    let role = Role::from_code(bytes[5])?;
    let reverse = match bytes[6] {
        0 => false,
        1 => true,
        other => bail!("hello carries reserved direction byte {other}"),
    };
    let protocol_version = u16::from_be_bytes(bytes[7..9].try_into().expect("2-byte slice"));
    let mut nonce = [0_u8; NONCE_LEN];
    nonce.copy_from_slice(&bytes[9..9 + NONCE_LEN]);
    let tunnel_len = bytes[9 + NONCE_LEN] as usize;
    let peer_len = bytes[10 + NONCE_LEN] as usize;
    let rest = &bytes[FIXED..];
    ensure!(
        rest.len() == tunnel_len + peer_len,
        "hello lengths do not match its body"
    );
    let tunnel_id = std::str::from_utf8(&rest[..tunnel_len]).context("tunnel id is not UTF-8")?;
    let peer_id = std::str::from_utf8(&rest[tunnel_len..]).context("peer id is not UTF-8")?;
    validate_id(tunnel_id, "tunnel id")?;
    validate_id(peer_id, "peer id")?;
    Ok(Hello {
        role,
        tunnel_id,
        peer_id,
        protocol_version,
        reverse,
        nonce,
    })
}

fn validate_id(value: &str, what: &str) -> Result<()> {
    ensure!(!value.is_empty(), "{what} is empty");
    ensure!(value.len() <= 63, "{what} is longer than 63 bytes");
    ensure!(
        value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.'),
        "{what} contains a byte outside [A-Za-z0-9._-]"
    );
    Ok(())
}

/// Lowercase hex SHA-256 of a DER certificate: the pin compared against `peer_fingerprint`.
pub fn pin_of(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

/// Refuse a session whose peer certificate does not match the pinned fingerprint.
fn verify_peer_pin(connection: &quinn::Connection, expected: &str) -> Result<()> {
    let identity = connection
        .peer_identity()
        .context("peer presented no certificate")?;
    let chain = identity
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| anyhow::anyhow!("peer identity is not a certificate chain"))?;
    let leaf = chain.first().context("peer certificate chain is empty")?;
    let got = pin_of(leaf.as_ref());
    ensure!(
        got.eq_ignore_ascii_case(expected),
        "peer certificate pin {got} does not match the configured {expected}"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// QUIC configuration: mutual auth, CA chain, CRL, pinned leaf, datagrams on
// ---------------------------------------------------------------------------

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn roots_of(path: &Path) -> Result<Arc<rustls::RootCertStore>> {
    let mut store = rustls::RootCertStore::empty();
    for cert in crate::tls::certificates(path)? {
        store.add(cert).context("add trust anchor")?;
    }
    ensure!(!store.is_empty(), "trust anchor file has no certificates");
    Ok(Arc::new(store))
}

fn owned_key(path: &Path) -> Result<PrivateKeyDer<'static>> {
    PrivateKeyDer::from_pem_file(path)
        .with_context(|| format!("parse private key {}", path.display()))
}

fn transport_config() -> quinn::TransportConfig {
    let mut transport = quinn::TransportConfig::default();
    transport.datagram_receive_buffer_size(Some(256 * 1024));
    transport.datagram_send_buffer_size(256 * 1024);
    transport.max_idle_timeout(Some(
        Duration::from_secs(30)
            .try_into()
            .expect("valid idle timeout"),
    ));
    // One bidirectional stream carries the hello; nothing else needs a stream.
    transport.max_concurrent_bidi_streams(quinn::VarInt::from_u32(4));
    transport
}

/// CRL policy: when a CRL file is supplied it is enforced with an expiry requirement, exactly as
/// the TCP carrier does; without one the chain and the pinned leaf are the only checks, which is
/// the documented `udp_carrier_crl=absent` behaviour of ADR-0046 decision 12.
fn revocation(
    path: Option<&Path>,
) -> Result<Option<Vec<rustls::pki_types::CertificateRevocationListDer<'static>>>> {
    match path {
        Some(path) => Ok(Some(crate::tls::revocation_lists(path)?)),
        None => Ok(None),
    }
}

/// How often the datagram plane looks for replaced PKI files. The TCP listener checks on every
/// accepted connection because that is when it needs the material; a QUIC endpoint has to swap its
/// configuration ahead of the ClientHello, so it polls on this cadence instead.
const PKI_RELOAD_INTERVAL: Duration = Duration::from_millis(250);

/// The PKI files one plane reads, as paths, so a file replaced on disk can be re-read without a
/// restart: `push-crl.sh --no-restart` and `apply-crl.sh --no-restart` must reach this plane the way
/// they reach the TCP carrier's `tls::ReloadingAcceptor` (S8).
#[derive(Clone)]
struct PkiFiles {
    ca: PathBuf,
    crl: Option<PathBuf>,
    cert: PathBuf,
    key: PathBuf,
}

/// Identity of a file's current contents, as the TCP listener defines it: a different inode, length
/// or mtime means "re-read it".
type FileStamp = (u64, u64, std::time::SystemTime);

fn file_stamp(path: &Path) -> Option<FileStamp> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.ino(), metadata.len(), metadata.modified().ok()?))
}

impl PkiFiles {
    fn new(ca: &Path, crl: Option<&Path>, cert: &Path, key: &Path) -> Self {
        Self {
            ca: ca.to_path_buf(),
            crl: crl.map(Path::to_path_buf),
            cert: cert.to_path_buf(),
            key: key.to_path_buf(),
        }
    }

    fn stamps(&self) -> [Option<FileStamp>; 4] {
        [
            file_stamp(&self.ca),
            self.crl.as_deref().and_then(file_stamp),
            file_stamp(&self.cert),
            file_stamp(&self.key),
        ]
    }
}

/// TLS material that follows its files on disk, rebuilt only when a stamp changes. Fail closed:
/// when changed material does not load, [`Reloader::current`] returns `Err` and the caller refuses
/// new handshakes instead of checking them against the material it was started with.
/// The stamps the material in hand was built from, and that material (or why it did not load).
type ReloadState<T> = ([Option<FileStamp>; 4], std::result::Result<T, String>);

struct Reloader<T> {
    files: PkiFiles,
    build: fn(&PkiFiles) -> Result<T>,
    state: Mutex<ReloadState<T>>,
}

impl<T: Clone> Reloader<T> {
    fn new(files: PkiFiles, build: fn(&PkiFiles) -> Result<T>) -> Result<Self> {
        // Stamp first, then build. A push that completes between the two then leaves stamps that are
        // older than the material, so the next `current()` sees the change and rebuilds; stamping
        // afterwards would store the new stamps beside material built before them and hide that push
        // until some later change. The extra rebuild in the racing case is harmless.
        let stamps = files.stamps();
        let material = build(&files)?;
        Ok(Self {
            state: Mutex::new((stamps, Ok(material))),
            files,
            build,
        })
    }

    /// Whether a file changed since the material in hand was built.
    fn changed(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.0 != self.files.stamps()
    }

    /// The material for the next handshake: rebuilt when a file changed, `Err` while the changed
    /// material does not load.
    fn current(&self) -> Result<T> {
        let stamps = self.files.stamps();
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.0 != stamps {
            state.1 = (self.build)(&self.files).map_err(|error| format!("{error:#}"));
            match &state.1 {
                Ok(_) => eprintln!(
                    "udp carrier: PKI material changed on disk; reloaded for new handshakes"
                ),
                Err(reason) => eprintln!(
                    "udp carrier: PKI material changed but does not load; refusing new handshakes: {reason}"
                ),
            }
            state.0 = stamps;
        }
        state
            .1
            .clone()
            .map_err(|reason| anyhow::anyhow!("PKI material does not load: {reason}"))
    }
}

fn server_config(
    cert: &Path,
    key: &Path,
    ca: &Path,
    crl: Option<&Path>,
) -> Result<quinn::ServerConfig> {
    let builder = WebPkiClientVerifier::builder_with_provider(roots_of(ca)?, provider());
    let builder = match revocation(crl)? {
        Some(lists) => builder.with_crls(lists).enforce_revocation_expiration(),
        None => builder,
    };
    let verifier = builder
        .build()
        .context("build client certificate verifier")?;
    let mut crypto = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(crate::tls::certificates(cert)?, owned_key(key)?)
        .context("build TLS 1.3 mutual-auth server configuration")?;
    crypto.alpn_protocols = vec![ALPN.to_vec()];
    let quic = QuicServerConfig::try_from(crypto)?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(quic));
    config.transport_config(Arc::new(transport_config()));
    Ok(config)
}

fn client_config(
    cert: &Path,
    key: &Path,
    ca: &Path,
    crl: Option<&Path>,
) -> Result<quinn::ClientConfig> {
    let builder = WebPkiServerVerifier::builder_with_provider(roots_of(ca)?, provider());
    let builder = match revocation(crl)? {
        Some(lists) => builder.with_crls(lists).enforce_revocation_expiration(),
        None => builder,
    };
    let verifier = builder
        .build()
        .context("build server certificate verifier")?;
    let mut crypto = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_webpki_verifier(verifier)
        .with_client_auth_cert(crate::tls::certificates(cert)?, owned_key(key)?)
        .context("build TLS 1.3 mutual-auth client configuration")?;
    crypto.alpn_protocols = vec![ALPN.to_vec()];
    crypto.enable_early_data = false;
    let quic = QuicClientConfig::try_from(crypto)?;
    let mut config = quinn::ClientConfig::new(Arc::new(quic));
    config.transport_config(Arc::new(transport_config()));
    Ok(config)
}

fn server_config_for(files: &PkiFiles) -> Result<quinn::ServerConfig> {
    server_config(&files.cert, &files.key, &files.ca, files.crl.as_deref())
}

fn client_config_for(files: &PkiFiles) -> Result<quinn::ClientConfig> {
    client_config(&files.cert, &files.key, &files.ca, files.crl.as_deref())
}

/// Follow the plane's PKI files for the endpoint's life: a CRL pushed onto a running node applies to
/// the handshakes that arrive after it, without restarting the unit, and while the changed material
/// does not load the endpoint is given no server configuration, so those handshakes are refused with
/// a stateless reset rather than checked against material that is no longer valid. Sessions already
/// established keep carrying — the same horizon the TCP carrier documents (S8).
fn spawn_pki_follower(
    endpoint: quinn::Endpoint,
    reloader: Arc<Reloader<quinn::ServerConfig>>,
    mut shutdown: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(PKI_RELOAD_INTERVAL) => {}
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        return;
                    }
                    continue;
                }
            }
            if !reloader.changed() {
                continue;
            }
            match reloader.current() {
                Ok(config) => endpoint.set_server_config(Some(config)),
                Err(_) => endpoint.set_server_config(None),
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Limits and accounting
// ---------------------------------------------------------------------------

/// Token bucket: bounds the datagrams the application parses per session.
pub struct TokenBucket {
    tokens: f64,
    per_second: f64,
    burst: f64,
    last: Instant,
}

impl TokenBucket {
    pub fn new(per_second: u32, burst: u32) -> Self {
        Self {
            tokens: f64::from(burst),
            per_second: f64::from(per_second),
            burst: f64::from(burst),
            last: Instant::now(),
        }
    }

    /// True when this datagram may be processed; false means it is dropped and counted.
    pub fn allow(&mut self) -> bool {
        self.allow_at(Instant::now())
    }

    fn allow_at(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * self.per_second).min(self.burst);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// One process's datagram counters. One instance is shared by every session the plane carries,
/// so `udp.json` reports the plane, not the last session; each session still logs its own delta.
#[derive(Default)]
struct SessionStats {
    received: AtomicU64,
    dropped_rate: AtomicU64,
    dropped_malformed: AtomicU64,
    dropped_oversize: AtomicU64,
    dropped_no_session: AtomicU64,
    forwarded: AtomicU64,
    replied: AtomicU64,
    refused_flows: AtomicU64,
    last_activity: AtomicU64,
    /// Reply workers this process is running right now. Not published in `udp.json`: it exists so a
    /// test can prove a session that ends really stops the workers it owns
    /// (`ending_a_session_stops_its_reply_workers`).
    live_reply_workers: AtomicU64,
}

impl SessionStats {
    fn snapshot(&self) -> Counters {
        Counters {
            received: self.received.load(Ordering::Relaxed),
            dropped_rate: self.dropped_rate.load(Ordering::Relaxed),
            dropped_malformed: self.dropped_malformed.load(Ordering::Relaxed),
            dropped_oversize: self.dropped_oversize.load(Ordering::Relaxed),
            dropped_no_session: self.dropped_no_session.load(Ordering::Relaxed),
            forwarded: self.forwarded.load(Ordering::Relaxed),
            replied: self.replied.load(Ordering::Relaxed),
            refused_flows: self.refused_flows.load(Ordering::Relaxed),
            last_activity: self.last_activity.load(Ordering::Relaxed),
        }
    }

    /// Mark that a datagram was handled; `udp.json` reports it as an age, never as an address.
    fn touch(&self) {
        self.last_activity.store(now_unix(), Ordering::Relaxed);
    }

    /// For the per-session log line: this session's own counts, never the plane's totals.
    ///
    /// Every counter named here is one a serving session can actually move, so a `0` on this line
    /// always means "it did not happen" — never "this mode cannot count it". That is why
    /// `dropped_no_session` is absent: it is the forwarding plane's counter, and a serving plane has
    /// no datagram path that exists before a session. `dropped_oversize` belongs here because an
    /// oversized reply is discarded inside the session's own reply loop.
    fn summary(&self, session: usize, since: &Counters) -> String {
        format!(
            "UDP_CARRIER_SESSION session={session} received={} forwarded={} replied={} dropped_rate={} dropped_malformed={} dropped_oversize={} refused_flows={}",
            self.received
                .load(Ordering::Relaxed)
                .saturating_sub(since.received),
            self.forwarded
                .load(Ordering::Relaxed)
                .saturating_sub(since.forwarded),
            self.replied
                .load(Ordering::Relaxed)
                .saturating_sub(since.replied),
            self.dropped_rate
                .load(Ordering::Relaxed)
                .saturating_sub(since.dropped_rate),
            self.dropped_malformed
                .load(Ordering::Relaxed)
                .saturating_sub(since.dropped_malformed),
            self.dropped_oversize
                .load(Ordering::Relaxed)
                .saturating_sub(since.dropped_oversize),
            self.refused_flows
                .load(Ordering::Relaxed)
                .saturating_sub(since.refused_flows),
        )
    }
}

/// Counters read at one moment; subtracting two of these gives one session's counts.
#[derive(Clone, Copy, Default)]
struct Counters {
    received: u64,
    dropped_rate: u64,
    dropped_malformed: u64,
    dropped_oversize: u64,
    dropped_no_session: u64,
    forwarded: u64,
    replied: u64,
    refused_flows: u64,
    last_activity: u64,
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Operator-visible plane status (ADR-0046 amendment 2)
// ---------------------------------------------------------------------------

const STATE_STARTING: u64 = 0;
const STATE_LISTENING: u64 = 1;
const STATE_SERVING: u64 = 2;
const STATE_STOPPED: u64 = 3;

/// What this process's datagram plane is doing, published as `udp.json` in the unit's runtime
/// directory. Counters and state names only: no addresses, payload, identities or error text, by
/// the same rule as `session.json`/`counters.json`. `pid` lets the agent drop a file left behind
/// by a dead process, so a stopped plane is reported as unknown rather than as running.
pub struct PlaneStatus {
    mode: &'static str,
    state: AtomicU64,
    sessions_active: AtomicU64,
    sessions_total: AtomicU64,
    /// Stage of the most recent failed session attempt, recorded with the same names and the same
    /// `{stage, at_unix}` shape as `last_failure.json`. A plane that keeps failing a handshake used
    /// to be visible only on stderr, while `udp.json` said `listening`.
    last_failure: Mutex<Option<(&'static str, u64)>>,
    /// The status publisher's own health. A write that failed cannot be reported in the document it
    /// failed to write, so every document that *is* written carries this: the next successful
    /// sample names the lost writes, and a task that died leaves `state: dead` instead of a frozen
    /// `serving` that looks current.
    publisher: Mutex<PublisherReport>,
}

/// What the status publisher itself is doing, published under `publisher` in `udp.json`. Only
/// states, counts and timestamps: no path, no error text.
#[derive(Clone, Copy)]
struct PublisherReport {
    state: &'static str,
    failed_writes: u64,
    last_failure_unix: u64,
    last_published_unix: u64,
}

impl Default for PublisherReport {
    fn default() -> Self {
        Self {
            state: "starting",
            failed_writes: 0,
            last_failure_unix: 0,
            last_published_unix: 0,
        }
    }
}

/// Counters whose meaning depends on the plane's mode. A serving plane has no datagram path that
/// exists before a session, so `dropped_no_session` can never move there; a forwarding plane has no
/// token bucket of its own, so `dropped_rate` can never move there. Publishing a bare zero for those
/// tells an operator "this did not happen" when the truth is "this cannot happen in this mode",
/// which is the same distinction the product already draws between `not-configured` and `unknown`.
/// The counters keep their names and their numeric type: this list is additive, and a consumer that
/// ignores it sees exactly the document it saw before.
const SERVE_NOT_APPLICABLE: &[&str] = &["dropped_no_session"];
const FORWARD_NOT_APPLICABLE: &[&str] = &["dropped_rate"];

impl PlaneStatus {
    fn new(mode: &'static str) -> Self {
        Self {
            mode,
            state: AtomicU64::new(STATE_STARTING),
            sessions_active: AtomicU64::new(0),
            sessions_total: AtomicU64::new(0),
            last_failure: Mutex::new(None),
            publisher: Mutex::new(PublisherReport::default()),
        }
    }

    fn set_state(&self, state: u64) {
        self.state.store(state, Ordering::Relaxed);
    }

    /// Record the stage a datagram session failed at. Stages are `session_status::Stage`'s, so an
    /// operator reads the same vocabulary the tunnel's `last_failure.json` uses; only the stage
    /// name and the time are kept, never the error text (which may hold addresses).
    fn record_failure(&self, stage: crate::session_status::Stage) {
        *self.last_failure.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((stage.as_str(), now_unix()));
    }

    fn session_started(&self) {
        self.sessions_active.fetch_add(1, Ordering::Relaxed);
        self.sessions_total.fetch_add(1, Ordering::Relaxed);
        self.set_state(STATE_SERVING);
    }

    fn session_finished(&self) {
        let active = self.sessions_active.load(Ordering::Relaxed);
        if active > 0 {
            self.sessions_active.fetch_sub(1, Ordering::Relaxed);
        }
        if self.sessions_active.load(Ordering::Relaxed) == 0 {
            self.set_state(STATE_LISTENING);
        }
    }

    /// The counters this mode cannot produce, named as they are published. An unrecognised mode
    /// makes no claim rather than guessing.
    fn not_applicable(&self) -> &'static [&'static str] {
        match self.mode {
            "serve" => SERVE_NOT_APPLICABLE,
            "forward" => FORWARD_NOT_APPLICABLE,
            _ => &[],
        }
    }

    fn publisher_report(&self) -> std::sync::MutexGuard<'_, PublisherReport> {
        self.publisher.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn publisher_started(&self) {
        self.publisher_report().state = "running";
    }

    /// A clean shutdown: the final document was written, the writer is leaving on purpose.
    fn publisher_stopped(&self) {
        self.publisher_report().state = "stopped";
    }

    /// The publishing task ended without being asked to (a panic or a cancellation). The plane may
    /// still be serving; what is gone is its observer, and the document must say so.
    fn publisher_died(&self) {
        self.publisher_report().state = "dead";
    }

    fn note_published(&self) {
        self.publisher_report().last_published_unix = now_unix();
    }

    /// Count a write that did not happen and record when. Returns the total lost writes.
    fn note_publish_failure(&self) -> u64 {
        let mut report = self.publisher_report();
        report.failed_writes += 1;
        report.last_failure_unix = now_unix();
        report.failed_writes
    }

    /// The published document. Pure, so a test can assert every field without sockets.
    fn body(&self, counters: &Counters, sampled: u64) -> serde_json::Value {
        let publisher = *self.publisher_report();
        let last_failure = self
            .last_failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .map(|(stage, at_unix)| serde_json::json!({"stage": stage, "at_unix": at_unix}));
        serde_json::json!({
            "udp_version": 1,
            "pid": process_id(),
            // The writer's kernel start time: the agent accepts this file only while the process
            // holding `pid` reports the same value, so a reused PID cannot inherit the plane's
            // last state.
            "proc_start": crate::session_status::process_start(),
            "mode": self.mode,
            "state": match self.state.load(Ordering::Relaxed) {
                STATE_LISTENING => "listening",
                STATE_SERVING => "serving",
                STATE_STOPPED => "stopped",
                _ => "starting",
            },
            "sessions_active": self.sessions_active.load(Ordering::Relaxed),
            "sessions_total": self.sessions_total.load(Ordering::Relaxed),
            "received": counters.received,
            "forwarded": counters.forwarded,
            "replied": counters.replied,
            "dropped_rate": counters.dropped_rate,
            "dropped_malformed": counters.dropped_malformed,
            "dropped_oversize": counters.dropped_oversize,
            "dropped_no_session": counters.dropped_no_session,
            "refused_flows": counters.refused_flows,
            // Not a different value for these counters, but a statement that this mode cannot move
            // them at all: `dropped_no_session` on a serving plane, `dropped_rate` on a forwarding
            // one. Empty for a mode this build does not know.
            "not_applicable": self.not_applicable(),
            "last_activity_unix": (counters.last_activity > 0).then_some(counters.last_activity),
            "last_failure": last_failure,
            "max_datagram_bytes": MAX_DATAGRAM,
            "max_payload_bytes": MAX_PAYLOAD,
            // The writer's own state, additively: `failed_writes_total` names sample gaps a reader
            // would otherwise blame on the plane, and `dead` says the last sample is not being
            // refreshed because nothing is running to refresh it.
            "publisher": {
                "state": publisher.state,
                "published_unix": (publisher.last_published_unix > 0)
                    .then_some(publisher.last_published_unix),
                "failed_writes_total": publisher.failed_writes,
                "last_failure_unix": (publisher.last_failure_unix > 0)
                    .then_some(publisher.last_failure_unix),
            },
            "sampled_unix": sampled,
        })
    }
}

/// Write the status document once, recording whether the write happened. The result is returned
/// rather than discarded: swallowing it is what let `udp.json` freeze on `serving` with no record
/// anywhere that the publisher had stopped writing it.
fn publish_once(plane: &PlaneStatus, counters: &SessionStats, dir: &Path) -> std::io::Result<()> {
    // The document carries the instant of this attempt as its publish time. A failed attempt writes
    // nothing and the next one overwrites the value, so only a write that happened is ever read.
    plane.note_published();
    let body = plane.body(&counters.snapshot(), now_unix());
    let result = crate::session_status::write_json(dir, crate::session_status::UDP_FILE, &body);
    match &result {
        Ok(()) => plane.note_published(),
        Err(_) => {
            plane.note_publish_failure();
        }
    }
    result
}

/// Publish once and report a failure where an operator will see it. The first failure of a streak
/// and its recovery go to the unit's journal, with one reminder a minute; the document itself
/// cannot name the write that failed it, so the next one that succeeds reports
/// `publisher.failed_writes_total` instead, and a publisher that never writes again leaves a sample
/// the agent already refuses as stale.
fn publish_and_report(plane: &PlaneStatus, counters: &SessionStats, dir: &Path, streak: &mut u64) {
    match publish_once(plane, counters, dir) {
        Ok(()) => {
            if *streak > 0 {
                eprintln!(
                    "udp carrier: publishing udp.json recovered after {} failed writes",
                    *streak
                );
                *streak = 0;
            }
        }
        Err(error) => {
            *streak += 1;
            if *streak == 1 || *streak % 60 == 0 {
                eprintln!(
                    "udp carrier: could not publish udp.json ({error}); the published datagram-plane status is stale until a write succeeds"
                );
            }
        }
    }
}

/// Rewrite `udp.json` every [`crate::session_status::COUNTER_SECONDS`] and once more on
/// shutdown, so an operator sees the plane's state within one sample interval of a change.
/// Outside systemd (`RUNTIME_DIRECTORY` unset) nothing is published and status stays unknown.
async fn publish_loop(
    plane: Arc<PlaneStatus>,
    counters: Arc<SessionStats>,
    dir: PathBuf,
    mut shutdown: watch::Receiver<bool>,
) {
    plane.publisher_started();
    let mut streak = 0;
    let mut interval =
        tokio::time::interval(Duration::from_secs(crate::session_status::COUNTER_SECONDS));
    loop {
        tokio::select! {
            _ = interval.tick() => publish_and_report(&plane, &counters, &dir, &mut streak),
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    plane.set_state(STATE_STOPPED);
                    publish_and_report(&plane, &counters, &dir, &mut streak);
                    plane.publisher_stopped();
                    return;
                }
            }
        }
    }
}

/// Watch the publishing task instead of dropping its handle. A panic in it used to leave
/// `udp.json` frozen on the last state it wrote, with a live `pid` and nothing anywhere saying the
/// writer had died; the supervisor republishes the plane's last known state with
/// `publisher.state: dead`, so the document itself names its dead writer.
async fn supervise_publisher(
    task: tokio::task::JoinHandle<()>,
    plane: Arc<PlaneStatus>,
    counters: Arc<SessionStats>,
    dir: PathBuf,
) {
    if let Err(error) = task.await {
        plane.publisher_died();
        eprintln!(
            "udp carrier: the udp.json publisher stopped unexpectedly ({error}); its status may be stale"
        );
        let mut streak = 0;
        publish_and_report(&plane, &counters, &dir, &mut streak);
    }
}

/// Start publishing this plane's status when the unit gave us a runtime directory.
fn spawn_publisher(
    plane: &Arc<PlaneStatus>,
    counters: &Arc<SessionStats>,
    shutdown: &watch::Receiver<bool>,
) {
    if let Some(dir) = crate::session_status::runtime_dir() {
        let plane = Arc::clone(plane);
        let counters = Arc::clone(counters);
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            let task = tokio::spawn(publish_loop(
                Arc::clone(&plane),
                Arc::clone(&counters),
                dir.clone(),
                shutdown,
            ));
            supervise_publisher(task, plane, counters, dir).await;
        });
    }
}

/// Counts one authorized datagram session for as long as it lives. Created only after the peer's
/// hello is authorized, so `sessions_total` counts authorized sessions and a failed handshake no
/// longer flashes `serving` or inflates the total.
struct SessionFinish(Arc<PlaneStatus>);

impl Drop for SessionFinish {
    fn drop(&mut self) {
        self.0.session_finished();
    }
}

/// The exit-side plane.
pub struct ServeParams {
    pub listen: SocketAddr,
    pub target: SocketAddr,
    pub tunnel_id: String,
    /// This node's own id, named in the hello reply.
    pub local_id: String,
    /// The connecting peer's id, which its hello must name.
    pub peer_id: String,
    pub reverse: bool,
    pub protocol_version: u16,
    pub peer_fingerprint: String,
    pub cert: PathBuf,
    pub key: PathBuf,
    pub ca: PathBuf,
    /// Enforced when present and non-empty; the product config always supplies one.
    pub crl: Option<PathBuf>,
    /// How long a flow may stay quiet before its socket is closed. The product passes
    /// [`FLOW_IDLE`]; the end-to-end expiry test passes a short window so it can observe the
    /// decision without waiting a minute.
    pub flow_idle: Duration,
    pub shutdown: watch::Receiver<bool>,
}

/// The user-facing plane.
pub struct ForwardParams {
    pub listen: SocketAddr,
    pub remote: SocketAddr,
    pub server_name: String,
    pub tunnel_id: String,
    pub peer_id: String,
    pub local_id: String,
    pub reverse: bool,
    pub protocol_version: u16,
    pub peer_fingerprint: String,
    pub cert: PathBuf,
    pub key: PathBuf,
    pub ca: PathBuf,
    /// Enforced when present and non-empty; the product config always supplies one.
    pub crl: Option<PathBuf>,
    /// How long a client-to-flow mapping may stay quiet before it is dropped. The product passes
    /// [`FLOW_IDLE`]; the streaming test passes a short window so it can observe the decision
    /// without waiting a minute.
    pub flow_idle: Duration,
    pub shutdown: watch::Receiver<bool>,
}

// ---------------------------------------------------------------------------
// Exit side
// ---------------------------------------------------------------------------

/// Bind the exit-side endpoint and serve authenticated datagram sessions until shutdown.
pub async fn serve(params: ServeParams) -> Result<()> {
    serve_counting(params, Arc::new(SessionStats::default())).await
}

/// [`serve`] with counters the caller owns, so a test can read what a real session counted instead
/// of trusting the code that increments them.
async fn serve_counting(params: ServeParams, counters: Arc<SessionStats>) -> Result<()> {
    let reloader = Arc::new(Reloader::new(
        PkiFiles::new(&params.ca, params.crl.as_deref(), &params.cert, &params.key),
        server_config_for,
    )?);
    let endpoint = quinn::Endpoint::server(reloader.current()?, params.listen)
        .with_context(|| format!("bind udp carrier endpoint on {}", params.listen))?;
    let params = Arc::new(params);
    // The serving plane follows its CRL file: a push applies to the next handshake, no restart.
    spawn_pki_follower(endpoint.clone(), reloader, params.shutdown.clone());
    let sessions = Arc::new(Semaphore::new(MAX_SESSIONS));
    let pending = Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES));
    let per_ip: Arc<Mutex<HashMap<IpAddr, usize>>> = Arc::new(Mutex::new(HashMap::new()));
    // One counter set and one status document for the whole plane: `udp.json` describes the
    // process, and each session logs the delta it added (see `SessionStats::summary`).
    let plane = Arc::new(PlaneStatus::new("serve"));
    plane.set_state(STATE_LISTENING);
    spawn_publisher(&plane, &counters, &params.shutdown);
    let mut shutdown = params.shutdown.clone();
    let mut session_index = 0_usize;
    eprintln!(
        "BAFT-TUNNEL udp carrier serving on {} -> target {}",
        params.listen, params.target
    );
    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    eprintln!("udp carrier: shutdown requested; stopping new sessions");
                    break;
                }
            }
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                let address = incoming.remote_address();
                let ip = address.ip();
                // Per-source accounting happens before any handshake or flow state exists.
                let over_source_cap = {
                    let mut counts = per_ip.lock().expect("per-ip map");
                    let count = counts.entry(ip).or_insert(0);
                    if *count >= MAX_PENDING_PER_IP {
                        true
                    } else {
                        *count += 1;
                        false
                    }
                };
                if over_source_cap {
                    eprintln!("udp carrier: refusing handshake from {address}: per-source cap of {MAX_PENDING_PER_IP} reached");
                    incoming.refuse();
                    continue;
                }
                let Ok(pending_permit) = pending.clone().try_acquire_owned() else {
                    let mut counts = per_ip.lock().expect("per-ip map");
                    if let Some(count) = counts.get_mut(&ip) {
                        *count = count.saturating_sub(1);
                    }
                    eprintln!("udp carrier: refusing handshake from {address}: {MAX_PENDING_HANDSHAKES} handshakes already in flight");
                    incoming.refuse();
                    continue;
                };
                let sessions_slot = sessions.clone();
                let params = params.clone();
                let per_ip = per_ip.clone();
                let counters = counters.clone();
                let plane = plane.clone();
                session_index += 1;
                let index = session_index;
                tokio::spawn(async move {
                    let permit = match sessions_slot.acquire_owned().await {
                        Ok(permit) => permit,
                        Err(_) => return,
                    };
                    let since = counters.snapshot();
                    let result = match tokio::time::timeout(HANDSHAKE_TIMEOUT, incoming).await {
                        Ok(Ok(connection)) => {
                            serve_session(
                                connection,
                                &params,
                                counters.clone(),
                                plane.clone(),
                            )
                            .await
                        }
                        Ok(Err(error)) => Err(anyhow::anyhow!("handshake failed: {error}")
                            .context(Stage::SecureChannel)),
                        Err(_) => Err(anyhow::anyhow!(
                            "handshake did not complete within {HANDSHAKE_TIMEOUT:?}"
                        )
                        .context(Stage::SecureChannel)),
                    };
                    drop(pending_permit);
                    {
                        let mut counts = per_ip.lock().expect("per-ip map");
                        if let Some(count) = counts.get_mut(&ip) {
                            *count = count.saturating_sub(1);
                            if *count == 0 {
                                counts.remove(&ip);
                            }
                        }
                    }
                    eprintln!("{}", counters.summary(index, &since));
                    if let Err(error) = result {
                        // The same stage names the tunnel's `last_failure.json` uses, published in
                        // `udp.json` so a failing datagram plane is not stderr-only.
                        if let Some(stage) = error.downcast_ref::<Stage>() {
                            plane.record_failure(*stage);
                        }
                        eprintln!("udp carrier session {index} ended: {error:#}");
                    }
                    drop(permit);
                });
            }
        }
    }
    endpoint.close(0_u32.into(), b"shutdown");
    endpoint.wait_idle().await;
    Ok(())
}

async fn serve_session(
    connection: quinn::Connection,
    params: &ServeParams,
    stats: Arc<SessionStats>,
    plane: Arc<PlaneStatus>,
) -> Result<()> {
    verify_peer_pin(&connection, &params.peer_fingerprint).context(Stage::Identity)?;
    let (mut send, mut recv) = connection
        .accept_bi()
        .await
        .context(Stage::SecureChannel)
        .context("accept the control hello stream")?;
    let request = recv
        .read_to_end(MAX_HELLO)
        .await
        .context(Stage::SecureChannel)
        .context("read the control hello")?;
    let hello = decode_hello(&request).context(Stage::Authorization)?;
    authorize_client_hello(&hello, params).context(Stage::Authorization)?;
    let reply = Hello {
        role: Role::Server,
        tunnel_id: &params.tunnel_id,
        peer_id: &params.local_id,
        protocol_version: params.protocol_version,
        reverse: params.reverse,
        nonce: hello.nonce,
    };
    send.write_all(&encode_hello(&reply)?)
        .await
        .context(Stage::SecureChannel)
        .context("write the control hello reply")?;
    send.finish().context("finish the control hello")?;
    // The hello is authorized and answered: this is a session. The guard keeps `session_finished`
    // on every exit path, and a handshake that failed before this point never counts as one.
    plane.session_started();
    let _finish = SessionFinish(plane);
    eprintln!(
        "udp carrier: session authorized tunnel={} direction={} peer={}",
        params.tunnel_id,
        if params.reverse { "reverse" } else { "direct" },
        hello.peer_id
    );

    let mut flows: HashMap<u32, Flow> = HashMap::new();
    let mut bucket = TokenBucket::new(DATAGRAMS_PER_SECOND, DATAGRAMS_BURST);
    loop {
        let frame = match connection.read_datagram().await {
            Ok(frame) => frame,
            Err(error) => {
                // The session is gone: no flow on it can deliver a reply any more. Stop each
                // reply worker instead of leaving it to spin on a dead connection until its
                // socket errors out on its own.
                abort_flows(&mut flows);
                return Err(anyhow::anyhow!("session read failed: {error}"));
            }
        };
        stats.received.fetch_add(1, Ordering::Relaxed);
        stats.touch();
        if !bucket.allow() {
            let dropped = stats.dropped_rate.fetch_add(1, Ordering::Relaxed) + 1;
            if dropped == 1 || dropped % 1024 == 0 {
                eprintln!(
                    "udp carrier: rate limit at {DATAGRAMS_PER_SECOND}/s; {dropped} datagrams dropped so far"
                );
            }
            continue;
        }
        let (flow_id, _sequence, payload) = match decode_datagram(&frame) {
            Ok(decoded) => decoded,
            Err(error) => {
                stats.dropped_malformed.fetch_add(1, Ordering::Relaxed);
                eprintln!("udp carrier: refused a datagram: {error:#}");
                continue;
            }
        };
        expire_flows(&mut flows, params.flow_idle).await;
        if !flows.contains_key(&flow_id) {
            if flows.len() >= MAX_FLOWS_PER_SESSION {
                stats.refused_flows.fetch_add(1, Ordering::Relaxed);
                eprintln!(
                    "udp carrier: refusing flow {flow_id}: {MAX_FLOWS_PER_SESSION} flows already open on this session"
                );
                continue;
            }
            let socket = tokio::net::UdpSocket::bind(("0.0.0.0", 0))
                .await
                .context("bind a per-flow udp socket")?;
            socket
                .connect(params.target)
                .await
                .with_context(|| format!("connect a flow socket to {}", params.target))?;
            let socket = Arc::new(socket);
            let sequence = Arc::new(AtomicU64::new(0));
            let clock = Arc::new(FlowClock::new());
            let replies = tokio::spawn(reply_loop(
                socket.clone(),
                connection.clone(),
                flow_id,
                sequence.clone(),
                stats.clone(),
                clock.clone(),
            ));
            eprintln!(
                "udp carrier: flow {flow_id} opened towards {target}",
                target = params.target
            );
            flows.insert(
                flow_id,
                Flow {
                    socket,
                    replies,
                    clock,
                },
            );
        }
        let Some(flow) = flows.get_mut(&flow_id) else {
            continue;
        };
        flow.clock.touch();
        // One write per datagram: the target sees exactly what the client sent.
        match flow.socket.send(payload).await {
            Ok(written) => {
                stats.forwarded.fetch_add(1, Ordering::Relaxed);
                if written != payload.len() {
                    eprintln!(
                        "udp carrier: short write on flow {flow_id}: {written} of {} bytes",
                        payload.len()
                    );
                }
            }
            Err(error) => {
                eprintln!("udp carrier: flow {flow_id} write to target failed: {error}");
            }
        }
    }
}

struct Flow {
    socket: Arc<tokio::net::UdpSocket>,
    replies: tokio::task::JoinHandle<()>,
    clock: Arc<FlowClock>,
}

/// One flow's idle clock, shared by the client-facing loop and the reply loop, so datagrams in
/// **either** direction keep the flow alive. A flow whose target keeps pushing replies is carrying
/// traffic even while the client is quiet, and must not be swept.
struct FlowClock {
    base: Instant,
    last_millis: AtomicU64,
}

impl FlowClock {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            last_millis: AtomicU64::new(0),
        }
    }

    /// Record traffic on this flow, in either direction.
    fn touch(&self) {
        self.last_millis
            .store(self.base.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    /// How long this flow has been quiet, measured on its own monotonic base.
    fn idle(&self) -> Duration {
        self.base.elapsed().saturating_sub(Duration::from_millis(
            self.last_millis.load(Ordering::Relaxed),
        ))
    }
}

/// Stop every reply worker on this session, whatever ended it.
fn abort_flows(flows: &mut HashMap<u32, Flow>) {
    for (_, flow) in flows.drain() {
        flow.replies.abort();
    }
}

async fn expire_flows(flows: &mut HashMap<u32, Flow>, idle: Duration) {
    let expired: Vec<u32> = flows
        .iter()
        .filter(|(_, flow)| flow.clock.idle() > idle)
        .map(|(id, _)| *id)
        .collect();
    for id in expired {
        if let Some(flow) = flows.remove(&id) {
            flow.replies.abort();
            eprintln!("udp carrier: flow {id} expired after {idle:?} idle");
        }
    }
}

/// Counts one reply worker for as long as it runs — on `return`, on `abort` and on panic — so the
/// plane can account for workers it still owns. The count is per plane, never a global.
struct ReplyWorker(Arc<SessionStats>);

impl ReplyWorker {
    fn start(stats: Arc<SessionStats>) -> Self {
        stats.live_reply_workers.fetch_add(1, Ordering::SeqCst);
        Self(stats)
    }
}

impl Drop for ReplyWorker {
    fn drop(&mut self) {
        self.0.live_reply_workers.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Read replies from the target and put each one back on the session as one datagram.
async fn reply_loop(
    socket: Arc<tokio::net::UdpSocket>,
    connection: quinn::Connection,
    flow: u32,
    sequence: Arc<AtomicU64>,
    stats: Arc<SessionStats>,
    clock: Arc<FlowClock>,
) {
    let _live = ReplyWorker::start(stats.clone());
    let mut buf = vec![0_u8; 65_536];
    loop {
        let read = match socket.recv(&mut buf).await {
            Ok(read) => read,
            Err(error) => {
                eprintln!("udp carrier: flow {flow} reply read failed: {error}");
                return;
            }
        };
        let seq = sequence.fetch_add(1, Ordering::Relaxed);
        let frame = match encode_datagram(flow, seq, &buf[..read]) {
            Ok(frame) => frame,
            Err(error) => {
                // This is the point where a reply is actually discarded: it came back from the
                // target but does not fit one frame of the assumed MTU. `encode_datagram` only
                // fails above the payload ceiling, so the drop belongs to `dropped_oversize`
                // exactly here — otherwise `udp.json` advertises a counter that can never move.
                stats.dropped_oversize.fetch_add(1, Ordering::Relaxed);
                eprintln!("udp carrier: refusing a reply on flow {flow}: {error:#}");
                continue;
            }
        };
        if let Err(error) = connection.send_datagram(frame.into()) {
            eprintln!("udp carrier: flow {flow} reply send failed: {error}");
            return;
        }
        stats.replied.fetch_add(1, Ordering::Relaxed);
        stats.touch();
        // Reply traffic is traffic: a flow receiving replies is not idle.
        clock.touch();
    }
}

fn authorize_client_hello(hello: &Hello<'_>, params: &ServeParams) -> Result<()> {
    ensure!(
        hello.role == Role::Client,
        "a serving session received a {:?} hello",
        hello.role
    );
    ensure!(
        hello.tunnel_id == params.tunnel_id,
        "hello tunnel id {} does not match the configured {}",
        hello.tunnel_id,
        params.tunnel_id
    );
    ensure!(
        hello.peer_id == params.peer_id,
        "hello peer id {} does not match the configured {}",
        hello.peer_id,
        params.peer_id
    );
    ensure!(
        hello.protocol_version == params.protocol_version,
        "hello protocol {} does not match the configured {}",
        hello.protocol_version,
        params.protocol_version
    );
    ensure!(
        hello.reverse == params.reverse,
        "hello direction {} does not match the configured {}",
        if hello.reverse { "reverse" } else { "direct" },
        if params.reverse { "reverse" } else { "direct" }
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// User-facing side
// ---------------------------------------------------------------------------

/// Bind the user-facing UDP socket and carry its datagrams over an authenticated session.
///
/// The session is re-established after a cut with bounded backoff; a cut never switches carrier and
/// never turns these datagrams into a TCP stream.
pub async fn forward(params: ForwardParams) -> Result<()> {
    let socket = Arc::new(
        tokio::net::UdpSocket::bind(params.listen)
            .await
            .with_context(|| format!("bind udp carrier listener on {}", params.listen))?,
    );
    let params = Arc::new(params);
    // The client half follows the same files, so a CRL pushed onto this node also stops it dialing a
    // peer the refreshed list revokes, without a restart.
    let reloader = Reloader::new(
        PkiFiles::new(&params.ca, params.crl.as_deref(), &params.cert, &params.key),
        client_config_for,
    )?;
    let endpoint = quinn::Endpoint::client("0.0.0.0:0".parse()?)
        .context("bind the udp carrier client endpoint")?;
    let remote_routes: Arc<Mutex<HashMap<u32, SocketAddr>>> = Arc::new(Mutex::new(HashMap::new()));
    let counters = Arc::new(SessionStats::default());
    let plane = Arc::new(PlaneStatus::new("forward"));
    plane.set_state(STATE_LISTENING);
    spawn_publisher(&plane, &counters, &params.shutdown);
    let mut shutdown = params.shutdown.clone();
    let mut flows: HashMap<SocketAddr, (u32, Instant)> = HashMap::new();
    let mut next_flow: u32 = 1;
    let mut session: Option<SessionHandle> = None;
    let mut backoff_ms = RECONNECT_MIN_MS;
    let mut buffer = vec![0_u8; 65_536];
    // Reap stale mappings on a cadence bound to the idle window: production keeps the historical
    // five-second sweep of a sixty-second window, while a short window is swept in proportion so
    // a test can observe the decision without waiting for the next sweep.
    let sweep_every =
        (params.flow_idle / 2).clamp(Duration::from_millis(100), Duration::from_secs(5));
    let mut last_expiry = Instant::now();
    eprintln!(
        "BAFT-TUNNEL udp carrier forwarding on {} -> {} (tunnel {})",
        params.listen, params.remote, params.tunnel_id
    );

    loop {
        if session.as_ref().is_some_and(SessionHandle::finished) {
            if let Some(handle) = session.take() {
                handle.stop().await;
                plane.session_finished();
            }
            eprintln!(
                "udp carrier: session to {} lost; reconnecting in {backoff_ms} ms (no TCP fallback)",
                params.remote
            );
        }
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    eprintln!("udp carrier: shutdown requested");
                    break;
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(5)) => {}
            received = socket.recv_from(&mut buffer) => {
                let (read, from) = match received {
                    Ok(pair) => pair,
                    Err(error) => {
                        eprintln!("udp carrier: listener read failed: {error}");
                        continue;
                    }
                };
                counters.received.fetch_add(1, Ordering::Relaxed);
                counters.touch();
                if read > MAX_PAYLOAD {
                    counters
                        .dropped_oversize
                        .fetch_add(1, Ordering::Relaxed);
                    eprintln!(
                        "udp carrier: refusing a datagram of {read} bytes from {from}: above the {MAX_PAYLOAD}-byte payload ceiling of a {MAX_DATAGRAM}-byte MTU"
                    );
                    continue;
                }
                if flows.len() >= MAX_FLOWS_PER_SESSION && !flows.contains_key(&from) {
                    counters.refused_flows.fetch_add(1, Ordering::Relaxed);
                    eprintln!("udp carrier: refusing client {from}: {MAX_FLOWS_PER_SESSION} flows already mapped");
                    continue;
                }
                let flow = match flows.get_mut(&from) {
                    Some((flow, last)) => {
                        *last = Instant::now();
                        *flow
                    }
                    None => {
                        let flow = next_flow;
                        next_flow = next_flow.wrapping_add(1).max(1);
                        flows.insert(from, (flow, Instant::now()));
                        remote_routes.lock().expect("routes").insert(flow, from);
                        flow
                    }
                };
                match session.as_mut() {
                    Some(handle) => {
                        if let Err(error) = handle.offer(flow, 0, buffer[..read].to_vec()) {
                            counters
                                .dropped_no_session
                                .fetch_add(1, Ordering::Relaxed);
                            eprintln!("udp carrier: dropping a datagram for flow {flow}: {error}");
                        }
                    }
                    None => {
                        // Connect on demand; the datagram that triggered it is dropped, which is
                        // the honest behaviour of an unreliable plane (no queue, no retry).
                        match reloader.current() {
                            Ok(config) => match connect_session(
                                &endpoint,
                                &params,
                                config,
                                &counters,
                            )
                            .await
                            {
                            Ok(handle) => {
                                backoff_ms = RECONNECT_MIN_MS;
                                session = Some(handle);
                                plane.session_started();
                                eprintln!("udp carrier: session to {} established", params.remote);
                                if let Some(handle) = session.as_mut() {
                                    let _ = handle.offer(flow, 0, buffer[..read].to_vec());
                                }
                            }
                            Err(error) => {
                                counters
                                    .dropped_no_session
                                    .fetch_add(1, Ordering::Relaxed);
                                // Record the failing stage the way the tunnel does, so a plane that
                                // cannot establish a session is visible in `udp.json` and not only
                                // on stderr.
                                if let Some(stage) = error.downcast_ref::<Stage>() {
                                    plane.record_failure(*stage);
                                }
                                eprintln!(
                                    "udp carrier: session to {} failed: {error:#}; retrying in {backoff_ms} ms",
                                    params.remote
                                );
                                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                                backoff_ms = (backoff_ms * 2).min(RECONNECT_MAX_MS);
                            }
                            }
                            // Material that changed but does not load: refuse the dial, count the
                            // datagram, and say so in `udp.json` the way a failed handshake is said.
                            // The arm then falls through to the common sweep below, so a quiet mapping
                            // cannot be pinned in place by repeated failed reloads.
                            Err(error) => {
                                counters
                                    .dropped_no_session
                                    .fetch_add(1, Ordering::Relaxed);
                                plane.record_failure(Stage::SecureChannel);
                                eprintln!(
                                    "udp carrier: refusing to dial {}: {error:#}",
                                    params.remote
                                );
                                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                                backoff_ms = (backoff_ms * 2).min(RECONNECT_MAX_MS);
                            }
                        }
                    }
                }
            }
            reply = async {
                match session.as_ref() {
                    Some(handle) => handle.next_reply().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some((flow, payload)) = reply else { continue };
                let target = remote_routes.lock().expect("routes").get(&flow).copied();
                match target {
                    Some(address) => {
                        // Reply traffic is traffic: a mapping whose target is still streaming is
                        // not stale while the client is quiet. Without this refresh a long-lived
                        // stream loses its mapping after one idle window and every later reply is
                        // dropped as an unknown flow, even though its target is still answering.
                        if let Some((_, last)) = flows.get_mut(&address) {
                            *last = Instant::now();
                        }
                        match socket.send_to(&payload, address).await {
                            Ok(_) => {
                                counters.replied.fetch_add(1, Ordering::Relaxed);
                                counters.touch();
                            }
                            Err(error) => {
                                eprintln!("udp carrier: reply to {address} failed: {error}")
                            }
                        }
                    }
                    None => {
                        counters
                            .dropped_no_session
                            .fetch_add(1, Ordering::Relaxed);
                        eprintln!("udp carrier: reply for unknown flow {flow} dropped");
                    }
                }
            }
        }
        if last_expiry.elapsed() > sweep_every {
            last_expiry = Instant::now();
            let now = Instant::now();
            let stale: Vec<SocketAddr> = flows
                .iter()
                .filter(|(_, (_, last))| now.duration_since(*last) > params.flow_idle)
                .map(|(address, _)| *address)
                .collect();
            for address in stale {
                if let Some((flow, _)) = flows.remove(&address) {
                    remote_routes.lock().expect("routes").remove(&flow);
                    eprintln!("udp carrier: mapping for {address} expired");
                }
            }
        }
    }
    if let Some(handle) = session.take() {
        handle.stop().await;
        plane.session_finished();
    }
    endpoint.close(0_u32.into(), b"shutdown");
    endpoint.wait_idle().await;
    Ok(())
}

struct SessionHandle {
    outbound: mpsc::Sender<(u32, u64, Vec<u8>)>,
    replies: tokio::sync::Mutex<mpsc::Receiver<(u32, Vec<u8>)>>,
    task: tokio::task::JoinHandle<()>,
}

impl SessionHandle {
    fn offer(&self, flow: u32, sequence: u64, payload: Vec<u8>) -> Result<()> {
        self.outbound
            .try_send((flow, sequence, payload))
            .map_err(|error| anyhow::anyhow!("{error}"))
    }

    async fn next_reply(&self) -> Option<(u32, Vec<u8>)> {
        let mut replies = self.replies.lock().await;
        replies.recv().await
    }

    fn finished(&self) -> bool {
        self.task.is_finished()
    }

    async fn stop(self) {
        self.task.abort();
        let _ = self.task.await;
    }
}

async fn connect_session(
    endpoint: &quinn::Endpoint,
    params: &ForwardParams,
    config: quinn::ClientConfig,
    counters: &Arc<SessionStats>,
) -> Result<SessionHandle> {
    let connecting = endpoint
        .connect_with(config, params.remote, &params.server_name)
        .with_context(|| format!("dial udp carrier peer {}", params.remote))?;
    let connection = tokio::time::timeout(HANDSHAKE_TIMEOUT, connecting)
        .await
        .context(Stage::SecureChannel)
        .context("udp carrier handshake timed out")?
        .context(Stage::SecureChannel)
        .context("udp carrier handshake failed")?;
    verify_peer_pin(&connection, &params.peer_fingerprint).context(Stage::Identity)?;
    let mut nonce = [0_u8; NONCE_LEN];
    for (index, byte) in nonce.iter_mut().enumerate() {
        *byte = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap_or(0)
            ^ (u64::from(process_id()) << (index % 8 * 8))
            ^ (index as u64)) as u8;
    }
    let (mut send, mut recv) = connection
        .open_bi()
        .await
        .context(Stage::Authorization)
        .context("open the control hello stream")?;
    let hello = Hello {
        role: Role::Client,
        tunnel_id: &params.tunnel_id,
        peer_id: &params.local_id,
        protocol_version: params.protocol_version,
        reverse: params.reverse,
        nonce,
    };
    send.write_all(&encode_hello(&hello)?)
        .await
        .context(Stage::Authorization)
        .context("write the control hello")?;
    send.finish()
        .context(Stage::Authorization)
        .context("finish the control hello")?;
    let reply = recv
        .read_to_end(MAX_HELLO)
        .await
        .context(Stage::Authorization)
        .context("read the control hello reply")?;
    let reply = decode_hello(&reply).context(Stage::Authorization)?;
    let checks = (|| -> Result<()> {
        ensure!(
            reply.role == Role::Server,
            "the serving side answered with a {:?} hello",
            reply.role
        );
        ensure!(
            reply.tunnel_id == params.tunnel_id,
            "hello reply tunnel id {} does not match {}",
            reply.tunnel_id,
            params.tunnel_id
        );
        ensure!(
            reply.peer_id == params.peer_id,
            "hello reply peer id {} does not match {}",
            reply.peer_id,
            params.peer_id
        );
        ensure!(
            reply.protocol_version == params.protocol_version,
            "hello reply protocol {} does not match {}",
            reply.protocol_version,
            params.protocol_version
        );
        ensure!(
            reply.reverse == params.reverse,
            "hello reply direction does not match the configured direction"
        );
        ensure!(
            reply.nonce == nonce,
            "hello reply did not echo this session's nonce"
        );
        Ok(())
    })();
    checks.context(Stage::Authorization)?;

    let (outbound, mut outbound_rx) = mpsc::channel::<(u32, u64, Vec<u8>)>(SESSION_QUEUE);
    let (reply_tx, reply_rx) = mpsc::channel::<(u32, Vec<u8>)>(SESSION_QUEUE);
    let sequence = Arc::new(AtomicU64::new(0));
    let counters = counters.clone();

    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                outbound = outbound_rx.recv() => {
                    let Some((flow, _, payload)) = outbound else { break };
                    let seq = sequence.fetch_add(1, Ordering::Relaxed);
                    match encode_datagram(flow, seq, &payload) {
                        Ok(frame) => {
                            if let Err(error) = connection.send_datagram(frame.into()) {
                                eprintln!("udp carrier: datagram send failed: {error}");
                                break;
                            }
                            counters.forwarded.fetch_add(1, Ordering::Relaxed);
                            counters.touch();
                        }
                        Err(error) => {
                            counters
                                .dropped_oversize
                                .fetch_add(1, Ordering::Relaxed);
                            eprintln!("udp carrier: refusing to encode a datagram: {error:#}");
                        }
                    }
                }
                received = connection.read_datagram() => {
                    let frame = match received {
                        Ok(frame) => frame,
                        Err(error) => {
                            eprintln!("udp carrier: session read failed: {error}");
                            break;
                        }
                    };
                    match decode_datagram(&frame) {
                        Ok((flow, _seq, payload)) => {
                            if reply_tx.send((flow, payload.to_vec())).await.is_err() {
                                break;
                            }
                        }
                        Err(error) => {
                            counters
                                .dropped_malformed
                                .fetch_add(1, Ordering::Relaxed);
                            eprintln!("udp carrier: refusing an inbound datagram: {error:#}");
                        }
                    }
                }
            }
        }
    });
    Ok(SessionHandle {
        outbound,
        replies: tokio::sync::Mutex::new(reply_rx),
        task,
    })
}

fn process_id() -> u32 {
    std::process::id()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn datagram_frames_preserve_flow_length_and_refuse_over_ceiling() {
        let payload: Vec<u8> = (0..MAX_PAYLOAD).map(|value| value as u8).collect();
        let frame = encode_datagram(7, 42, &payload).expect("encode at the ceiling");
        assert_eq!(frame.len(), MAX_DATAGRAM);
        let (flow, sequence, decoded) = decode_datagram(&frame).expect("decode");
        assert_eq!((flow, sequence), (7, 42));
        assert_eq!(decoded, payload.as_slice());

        let error = encode_datagram(1, 1, &vec![0_u8; MAX_PAYLOAD + 1]).unwrap_err();
        assert!(error.to_string().contains("exceeds"), "{error}");

        assert!(decode_datagram(b"short").is_err());
        assert!(decode_datagram(&frame[..frame.len() - 1]).is_err());
        let mut trailing = frame.clone();
        trailing.push(0);
        assert!(decode_datagram(&trailing).is_err());
    }

    #[test]
    fn hellos_round_trip_and_refuse_hostile_input() {
        let nonce = [9_u8; NONCE_LEN];
        let hello = Hello {
            role: Role::Client,
            tunnel_id: "lab-tunnel",
            peer_id: "iran",
            protocol_version: 2,
            reverse: false,
            nonce,
        };
        let encoded = encode_hello(&hello).expect("encode");
        assert_eq!(decode_hello(&encoded).expect("decode"), hello);
        assert!(decode_hello(&encoded[..encoded.len() - 1]).is_err());
        let mut wrong_version = encoded.clone();
        wrong_version[4] = 99;
        assert!(decode_hello(&wrong_version).is_err());
        let mut bad_id = encoded.clone();
        let len = bad_id.len();
        bad_id[len - 1] = b'/';
        assert!(decode_hello(&bad_id).is_err());
    }

    #[test]
    fn token_bucket_bounds_the_application_rate() {
        let mut bucket = TokenBucket::new(10, 2);
        let start = Instant::now();
        assert!(bucket.allow_at(start));
        assert!(bucket.allow_at(start));
        assert!(!bucket.allow_at(start));
        assert!(bucket.allow_at(start + Duration::from_millis(150)));
    }

    #[test]
    fn plane_status_reports_counters_and_never_addresses_or_identities() {
        let plane = PlaneStatus::new("serve");
        let counters = SessionStats::default();
        let idle = plane.body(&counters.snapshot(), 1_000);
        assert_eq!(idle["udp_version"], 1);
        assert_eq!(idle["mode"], "serve");
        assert_eq!(idle["state"], "starting");
        assert_eq!(idle["sessions_active"], 0);
        assert_eq!(idle["last_activity_unix"], serde_json::Value::Null);
        assert_eq!(idle["last_failure"], serde_json::Value::Null);
        assert_eq!(idle["max_payload_bytes"], MAX_PAYLOAD);

        plane.set_state(STATE_LISTENING);
        plane.session_started();
        counters.received.fetch_add(4, Ordering::Relaxed);
        counters.forwarded.fetch_add(3, Ordering::Relaxed);
        counters.replied.fetch_add(2, Ordering::Relaxed);
        counters.dropped_oversize.fetch_add(1, Ordering::Relaxed);
        counters.touch();
        let body = plane.body(&counters.snapshot(), 1_100);
        assert_eq!(body["state"], "serving");
        assert_eq!(body["sessions_active"], 1);
        assert_eq!(body["sessions_total"], 1);
        assert_eq!(body["received"], 4);
        assert_eq!(body["forwarded"], 3);
        assert_eq!(body["replied"], 2);
        assert_eq!(body["dropped_oversize"], 1);
        assert!(body["last_activity_unix"].as_u64().unwrap() > 0);
        let text = body.to_string();
        for absent in ["127.0.0.1", "target", "peer_id", "tunnel"] {
            assert!(!text.contains(absent), "{absent} leaked into udp.json");
        }

        plane.session_finished();
        assert_eq!(
            plane.body(&counters.snapshot(), 1_200)["state"],
            "listening"
        );

        // A failure is published with the tunnel's own stage vocabulary and nothing else: no
        // error text, no address, and the healthy counters are untouched.
        plane.record_failure(Stage::Identity);
        let failed = plane.body(&counters.snapshot(), 1_300);
        assert_eq!(failed["last_failure"]["stage"], "identity");
        assert!(failed["last_failure"]["at_unix"].as_u64().unwrap() > 0);
        assert_eq!(failed["state"], "listening");
        assert_eq!(failed["sessions_total"], 1);
        let text = failed.to_string();
        for absent in ["127.0.0.1", "target", "peer_id", "tunnel", "failed:"] {
            assert!(!text.contains(absent), "{absent} leaked into udp.json");
        }
    }

    /// A real handshake that fails identity must be recorded at that stage and must not be counted
    /// as a session, so `udp.json` cannot say `serving` (or grow `sessions_total`) for a plane whose
    /// peer never authenticated. Before the plane published failures, this ran to stderr only.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_handshake_is_recorded_and_never_counted_as_a_session() {
        let dir = std::env::temp_dir().join(format!("baft-udp-pin-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let exit_cert = self_signed(&dir, "exit");
        let other_cert = self_signed(&dir, "other");

        let probe = std::net::UdpSocket::bind("127.0.0.1:0").expect("probe bind");
        let exit_address = probe.local_addr().expect("probe address");
        drop(probe);
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let serve_task = tokio::spawn(serve(ServeParams {
            listen: exit_address,
            target: "127.0.0.1:9".parse().unwrap(),
            tunnel_id: "pin-test".into(),
            local_id: "exit".into(),
            peer_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(self_signed(&dir, "entry").as_ref()),
            cert: dir.join("exit.crt"),
            key: dir.join("exit.key"),
            ca: dir.join("entry.crt"),
            crl: None,
            flow_idle: FLOW_IDLE,
            shutdown: shutdown_rx,
        }));
        tokio::time::sleep(Duration::from_millis(250)).await;

        // The forwarding side expects a pin that is not the certificate the exit side presents.
        let endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).expect("client");
        let params = ForwardParams {
            listen: "127.0.0.1:0".parse().unwrap(),
            remote: exit_address,
            server_name: "localhost".into(),
            tunnel_id: "pin-test".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(other_cert.as_ref()),
            cert: dir.join("entry.crt"),
            key: dir.join("entry.key"),
            ca: dir.join("exit.crt"),
            crl: None,
            flow_idle: FLOW_IDLE,
            shutdown: watch::channel(false).1,
        };
        let config =
            client_config(&params.cert, &params.key, &params.ca, None).expect("client cfg");
        let counters = Arc::new(SessionStats::default());
        let error = match connect_session(&endpoint, &params, config, &counters).await {
            Ok(_) => panic!("a pin mismatch must fail the session"),
            Err(error) => error,
        };
        let plane = PlaneStatus::new("forward");
        plane.set_state(STATE_LISTENING);
        if let Some(stage) = error.downcast_ref::<Stage>() {
            plane.record_failure(*stage);
        } else {
            panic!("the failure carries no stage: {error:#}");
        }
        let body = plane.body(&counters.snapshot(), now_unix());
        assert_eq!(body["last_failure"]["stage"], "identity");
        assert!(body["last_failure"]["at_unix"].as_u64().unwrap() > 0);
        assert_eq!(body["sessions_total"], 0);
        assert_eq!(body["sessions_active"], 0);
        assert_eq!(body["state"], "listening");

        endpoint.close(0_u32.into(), b"done");
        serve_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = exit_cert;
    }

    #[test]
    fn a_session_logs_its_own_delta_while_the_plane_counts_the_total() {
        let counters = SessionStats::default();
        let first = counters.snapshot();
        counters.received.fetch_add(5, Ordering::Relaxed);
        counters.forwarded.fetch_add(4, Ordering::Relaxed);
        counters.replied.fetch_add(4, Ordering::Relaxed);
        let line = counters.summary(1, &first);
        assert!(line.starts_with("UDP_CARRIER_SESSION session=1 "), "{line}");
        assert!(line.contains("received=5 forwarded=4 replied=4"), "{line}");
        let second = counters.snapshot();
        counters.received.fetch_add(1, Ordering::Relaxed);
        let line = counters.summary(2, &second);
        assert!(line.contains("received=1 forwarded=0 replied=0"), "{line}");
    }

    /// The per-session line is the only place a LAB or an operator sees one session's drops, so it
    /// must name every drop reason that session can produce — `dropped_oversize` included, since an
    /// oversized reply is discarded inside that session's reply loop — and it must not print a
    /// counter the mode cannot move, which would put a "nothing dropped" zero in front of something
    /// that cannot be dropped at all.
    #[test]
    fn the_session_line_names_exactly_the_drops_a_serving_session_can_produce() {
        let counters = SessionStats::default();
        let since = counters.snapshot();
        counters.received.fetch_add(2, Ordering::Relaxed);
        counters.forwarded.fetch_add(3, Ordering::Relaxed);
        counters.replied.fetch_add(4, Ordering::Relaxed);
        counters.dropped_rate.fetch_add(5, Ordering::Relaxed);
        counters.dropped_malformed.fetch_add(6, Ordering::Relaxed);
        counters.dropped_oversize.fetch_add(7, Ordering::Relaxed);
        counters.dropped_no_session.fetch_add(8, Ordering::Relaxed);
        counters.refused_flows.fetch_add(9, Ordering::Relaxed);

        let line = counters.summary(9, &since);
        assert_eq!(
            line,
            concat!(
                "UDP_CARRIER_SESSION session=9 received=2 forwarded=3 replied=4 dropped_rate=5 ",
                "dropped_malformed=6 dropped_oversize=7 refused_flows=9"
            ),
            "the line names this session's own deltas, field set pinned"
        );

        // Nothing the serving mode cannot move may appear, and `dropped_no_session` (8 above) is
        // exactly that: it belongs to the forwarding plane.
        let body = PlaneStatus::new("serve").body(&counters.snapshot(), now_unix());
        let impossible: Vec<&str> = body["not_applicable"]
            .as_array()
            .expect("not_applicable must be an array")
            .iter()
            .map(|name| name.as_str().expect("a counter name"))
            .collect();
        assert!(
            !impossible.is_empty(),
            "a serving plane must name at least one counter it cannot move"
        );
        for (key, value) in line
            .split_whitespace()
            .filter_map(|field| field.split_once('='))
        {
            assert!(
                !impossible.contains(&key),
                "{key} cannot move in serve mode, so it must not appear on the session line"
            );
            assert_ne!(
                key, "dropped_no_session",
                "that is the forwarding plane's counter"
            );
            assert!(
                value.parse::<u64>().is_ok(),
                "{key}={value} must be a count"
            );
        }
    }

    /// The operator guide shows one example of the per-session line so a reader knows what to look
    /// for in the journal. That example documents this code; it is not a second definition of the
    /// line's shape. Its fields, in order, must be exactly what `summary()` prints, or an operator
    /// learns a line the binary never writes. Proven against a stale example that lacked
    /// `dropped_oversize`: this test fails on that wording and passes on the current one.
    #[test]
    fn the_operator_guide_example_names_the_fields_the_line_prints_in_order() {
        fn fields(line: &str) -> Vec<&str> {
            // The first token is the `UDP_CARRIER_SESSION` tag, which has no `=`; every later
            // token is `name=value`.
            line.split_whitespace()
                .filter_map(|field| field.split_once('=').map(|(name, _)| name))
                .collect()
        }

        let guide = include_str!("../docs/OPERATOR_GUIDE.md");
        let example = guide
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("UDP_CARRIER_SESSION session="))
            .expect("the operator guide must show one UDP_CARRIER_SESSION example line");
        let counters = SessionStats::default();
        let printed = counters.summary(1, &counters.snapshot());
        assert_eq!(
            fields(example),
            fields(&printed),
            "the guide's example line and the printed line disagree; fix the docs to the code"
        );
    }

    #[test]
    fn what_the_plane_publishes_is_what_the_agent_reads() {
        let dir = std::env::temp_dir().join(format!("baft-udp-status-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let plane = PlaneStatus::new("forward");
        let counters = SessionStats::default();
        plane.session_started();
        counters.received.fetch_add(2, Ordering::Relaxed);
        counters.forwarded.fetch_add(2, Ordering::Relaxed);
        counters.replied.fetch_add(1, Ordering::Relaxed);
        counters.touch();
        publish_once(&plane, &counters, &dir).expect("publish the plane's status");
        // Read as the agent does: it names the process the plane runs in, so the document is
        // attributed instead of being taken on PID liveness.
        let udp = crate::observe::read(&dir, Some(std::process::id()))
            .udp
            .expect("the agent must read what this plane publishes");
        assert_eq!(udp["udp_version"], 1);
        assert_eq!(udp["mode"], "forward");
        assert_eq!(udp["state"], "serving");
        assert_eq!(udp["sessions_active"], 1);
        assert_eq!(udp["received"], 2);
        assert_eq!(udp["replied"], 1);
        assert!(udp["last_activity_unix"].as_u64().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A publisher whose write fails must not look healthy. The failure cannot be written into the
    /// document that failed, so it is counted on the plane and reported to the journal at once, and
    /// the next document that *does* get written names how many writes were lost. A reader can then
    /// see that the sample gap was the publisher's, not the plane's.
    #[test]
    fn a_publisher_whose_writes_fail_is_visible_in_the_next_document() {
        let dir = std::env::temp_dir().join(format!("baft-udp-publish-fail-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let plane = Arc::new(PlaneStatus::new("forward"));
        let counters = Arc::new(SessionStats::default());
        plane.publisher_started();
        // Deterministic failure even as root: the target name is occupied by a directory, so the
        // atomic rename cannot replace it.
        std::fs::create_dir(dir.join(crate::session_status::UDP_FILE)).expect("blocking directory");
        assert!(publish_once(&plane, &counters, &dir).is_err());
        assert!(publish_once(&plane, &counters, &dir).is_err());
        assert_eq!(plane.publisher_report().failed_writes, 2);
        assert!(plane.publisher_report().last_failure_unix > 0);
        assert!(
            !dir.join(crate::session_status::UDP_FILE).is_file(),
            "a failed publish must not leave a document behind"
        );
        assert!(
            !dir.join(format!(".{}.tmp", crate::session_status::UDP_FILE))
                .exists(),
            "a failed publish must not leave its temporary file behind"
        );

        std::fs::remove_dir(dir.join(crate::session_status::UDP_FILE)).unwrap();
        publish_once(&plane, &counters, &dir).expect("the write succeeds once the fault is gone");
        let body: serde_json::Value = serde_json::from_slice(
            &std::fs::read(dir.join(crate::session_status::UDP_FILE)).unwrap(),
        )
        .unwrap();
        assert_eq!(body["publisher"]["state"], "running");
        assert_eq!(body["publisher"]["failed_writes_total"], 2);
        assert!(body["publisher"]["last_failure_unix"].as_u64().is_some());
        assert!(body["publisher"]["published_unix"].as_u64().is_some());
        // The plane's own state was never overwritten by the publisher's trouble.
        assert_eq!(body["state"], "starting");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The registered P2: `spawn_publisher` used to drop the publishing task's handle, so a panic
    /// inside it left `udp.json` frozen on `serving` with a live `pid` and no record anywhere that
    /// the writer had died. The supervisor names it in the last document it leaves, so a dead
    /// publisher is visible at once instead of only after the sample ages out.
    #[tokio::test]
    async fn a_dead_status_publisher_is_named_in_the_document_it_leaves() {
        let dir = std::env::temp_dir().join(format!("baft-udp-publish-dead-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let plane = Arc::new(PlaneStatus::new("serve"));
        plane.set_state(STATE_SERVING);
        plane.publisher_started();
        let counters = Arc::new(SessionStats::default());
        publish_once(&plane, &counters, &dir).expect("the live publisher writes");

        // A publishing task that dies the way a panic in `publish_loop` would.
        let dead = tokio::spawn(async { panic!("status publisher died") });
        supervise_publisher(dead, Arc::clone(&plane), Arc::clone(&counters), dir.clone()).await;

        let body: serde_json::Value = serde_json::from_slice(
            &std::fs::read(dir.join(crate::session_status::UDP_FILE)).unwrap(),
        )
        .unwrap();
        assert_eq!(body["publisher"]["state"], "dead");
        assert_eq!(
            body["state"], "serving",
            "the supervisor reports the plane's last known state, not a guessed one"
        );
        assert!(body["publisher"]["published_unix"].as_u64().is_some());
        assert!(body["publisher"]["failed_writes_total"].as_u64().unwrap() == 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `udp.json` publishes every drop counter in both modes, so a `0` has to be readable: a serving
    /// plane can never count `dropped_no_session` and a forwarding plane can never count
    /// `dropped_rate`. The document names those, instead of leaving an operator to guess whether a
    /// zero means "did not happen" or "cannot happen here".
    #[test]
    fn the_published_status_names_the_counters_its_mode_cannot_produce() {
        fn names(body: &serde_json::Value) -> Vec<String> {
            body["not_applicable"]
                .as_array()
                .expect("not_applicable must be an array")
                .iter()
                .map(|name| name.as_str().expect("a counter name").to_string())
                .collect()
        }

        let counters = Counters::default();
        let serve = PlaneStatus::new("serve").body(&counters, 7);
        let forward = PlaneStatus::new("forward").body(&counters, 7);
        assert_eq!(names(&serve), vec!["dropped_no_session"]);
        assert_eq!(names(&forward), vec!["dropped_rate"]);

        // Only real counters may be named, and every counter keeps its name and its numeric type:
        // this is an addition to the document, never a rename or a removal.
        for (body, impossible) in [(&serve, "dropped_no_session"), (&forward, "dropped_rate")] {
            assert!(
                body[impossible].as_u64().is_some(),
                "a listed name must still be a published counter"
            );
            for counter in [
                "received",
                "forwarded",
                "replied",
                "dropped_rate",
                "dropped_malformed",
                "dropped_oversize",
                "dropped_no_session",
                "refused_flows",
            ] {
                assert!(
                    body[counter].as_u64().is_some(),
                    "{counter} must stay a published counter"
                );
            }
        }

        // A mode this build does not know makes no claim about applicability.
        assert!(names(&PlaneStatus::new("other").body(&counters, 7)).is_empty());
    }

    /// End to end over real sockets: a UDP client, the forward plane, the serve plane and a UDP
    /// echo target, for several sizes, with one datagram above the ceiling refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn datagrams_forge_end_to_end_over_real_sockets() {
        let dir = std::env::temp_dir().join(format!("baft-udp-relay-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let exit_cert = self_signed(&dir, "exit");
        let entry_cert = self_signed(&dir, "entry");

        // UDP echo target on the far side.
        let echo = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind echo");
        let echo_address = echo.local_addr().expect("echo address");
        let echo_task = tokio::spawn(async move {
            let mut buffer = vec![0_u8; 65_536];
            while let Ok((read, from)) = echo.recv_from(&mut buffer).await {
                let _ = echo.send_to(&buffer[..read], from).await;
            }
        });

        let exit_listen: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let serve_task = tokio::spawn(serve(ServeParams {
            listen: exit_listen,
            target: echo_address,
            tunnel_id: "relay-test".into(),
            local_id: "exit".into(),
            peer_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(entry_cert.as_ref()),
            cert: dir.join("exit.crt"),
            key: dir.join("exit.key"),
            ca: dir.join("entry.crt"),
            crl: None,
            flow_idle: FLOW_IDLE,
            shutdown: shutdown_rx.clone(),
        }));
        // The exit endpoint binds :0, so discover its real port by binding the same way: instead,
        // bind a fixed ephemeral port first.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!serve_task.is_finished(), "the serve plane must stay up");

        // Pick a concrete port for the exit endpoint so the client can dial it.
        let probe_socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("probe bind");
        let exit_address = probe_socket.local_addr().expect("probe address");
        drop(probe_socket);
        shutdown_tx.send(true).expect("stop the first serve task");
        let _ = serve_task.await;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let serve_task = tokio::spawn(serve(ServeParams {
            listen: exit_address,
            target: echo_address,
            tunnel_id: "relay-test".into(),
            local_id: "exit".into(),
            peer_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(entry_cert.as_ref()),
            cert: dir.join("exit.crt"),
            key: dir.join("exit.key"),
            ca: dir.join("entry.crt"),
            crl: None,
            flow_idle: FLOW_IDLE,
            shutdown: shutdown_rx.clone(),
        }));

        let probe = std::net::UdpSocket::bind("127.0.0.1:0").expect("probe bind");
        let forward_address = probe.local_addr().expect("forward address");
        drop(probe);
        let forward_task = tokio::spawn(forward(ForwardParams {
            listen: forward_address,
            remote: exit_address,
            server_name: "localhost".into(),
            tunnel_id: "relay-test".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(exit_cert.as_ref()),
            cert: dir.join("entry.crt"),
            key: dir.join("entry.key"),
            ca: dir.join("exit.crt"),
            crl: None,
            flow_idle: FLOW_IDLE,
            shutdown: watch::channel(false).1,
        }));
        tokio::time::sleep(Duration::from_millis(300)).await;

        let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("client socket");
        client
            .connect(forward_address)
            .await
            .expect("connect the client socket");

        for size in [64_usize, 512, 1181] {
            let payload: Vec<u8> = (0..size).map(|value| (value % 251) as u8).collect();
            let mut delivered = None;
            for _attempt in 0..20 {
                client.send(&payload).await.expect("send");
                let mut buffer = vec![0_u8; 4096];
                match tokio::time::timeout(Duration::from_millis(250), client.recv(&mut buffer))
                    .await
                {
                    Ok(Ok(read)) => {
                        delivered = Some(buffer[..read].to_vec());
                        break;
                    }
                    _ => continue,
                }
            }
            assert_eq!(
                delivered.as_deref(),
                Some(payload.as_slice()),
                "size {size} must arrive byte-exact"
            );
        }

        // Above the ceiling: the frame encoder refuses, and the forward plane never puts it on the
        // wire, so nothing comes back.
        assert!(encode_datagram(1, 1, &vec![0_u8; MAX_PAYLOAD + 1]).is_err());
        client.send(&vec![7_u8; 1300]).await.expect("oversize send");
        let mut buffer = vec![0_u8; 4096];
        assert!(
            tokio::time::timeout(Duration::from_millis(400), client.recv(&mut buffer))
                .await
                .is_err(),
            "a datagram above the ceiling must not be delivered"
        );

        shutdown_tx.send(true).expect("shutdown");
        let _ = serve_task.await;
        forward_task.abort();
        echo_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reverse topology end to end over real sockets: the service node (forward) initiates the
    /// session to the public node (serve). The client-facing socket is on the service side and
    /// the target socket is on the public side; there is no target socket on the service side.
    /// ADR-0058 gate (f): loopback test for the UDP Reverse topology.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn udp_reverse_topology_end_to_end_over_real_sockets() {
        let dir = std::env::temp_dir().join(format!("baft-udp-reverse-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let exit_cert = self_signed(&dir, "exit");
        let entry_cert = self_signed(&dir, "entry");

        // UDP echo target on the public (serve) side.
        let echo = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind echo");
        let echo_address = echo.local_addr().expect("echo address");
        let echo_task = tokio::spawn(async move {
            let mut buffer = vec![0_u8; 65_536];
            while let Ok((read, from)) = echo.recv_from(&mut buffer).await {
                let _ = echo.send_to(&buffer[..read], from).await;
            }
        });

        // Public (serve) node owns the QUIC endpoint + target socket.
        let exit_address = free_udp_address();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let serve_task = tokio::spawn(serve(ServeParams {
            listen: exit_address,
            target: echo_address,
            tunnel_id: "reverse-relay-test".into(),
            local_id: "exit".into(),
            peer_id: "entry".into(),
            reverse: true,
            protocol_version: 2,
            peer_fingerprint: pin_of(entry_cert.as_ref()),
            cert: dir.join("exit.crt"),
            key: dir.join("exit.key"),
            ca: dir.join("entry.crt"),
            crl: None,
            flow_idle: FLOW_IDLE,
            shutdown: shutdown_rx.clone(),
        }));

        // Service (forward) node owns the user-facing socket only -- no target socket.
        let forward_address = free_udp_address();
        let forward_task = tokio::spawn(forward(ForwardParams {
            listen: forward_address,
            remote: exit_address,
            server_name: "localhost".into(),
            tunnel_id: "reverse-relay-test".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: true,
            protocol_version: 2,
            peer_fingerprint: pin_of(exit_cert.as_ref()),
            cert: dir.join("entry.crt"),
            key: dir.join("entry.key"),
            ca: dir.join("exit.crt"),
            crl: None,
            flow_idle: FLOW_IDLE,
            shutdown: watch::channel(false).1,
        }));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!serve_task.is_finished(), "the serve plane must stay up");

        let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("client socket");
        client
            .connect(forward_address)
            .await
            .expect("connect the client socket");

        for size in [64_usize, 512, 1181] {
            let payload: Vec<u8> = (0..size).map(|value| (value % 251) as u8).collect();
            let mut delivered = None;
            for _attempt in 0..20 {
                client.send(&payload).await.expect("send");
                let mut buffer = vec![0_u8; 4096];
                match tokio::time::timeout(Duration::from_millis(250), client.recv(&mut buffer))
                    .await
                {
                    Ok(Ok(read)) => {
                        delivered = Some(buffer[..read].to_vec());
                        break;
                    }
                    _ => continue,
                }
            }
            assert_eq!(
                delivered.as_deref(),
                Some(payload.as_slice()),
                "size {size} must arrive byte-exact in Reverse mode"
            );
        }

        // Above the ceiling: refused.
        client.send(&vec![7_u8; 1300]).await.expect("oversize send");
        let mut buffer = vec![0_u8; 4096];
        assert!(
            tokio::time::timeout(Duration::from_millis(400), client.recv(&mut buffer))
                .await
                .is_err(),
            "a datagram above the ceiling must not be delivered in Reverse mode"
        );

        shutdown_tx.send(true).expect("shutdown");
        let _ = serve_task.await;
        forward_task.abort();
        echo_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A flow whose target keeps replying must survive idle expiry: `expire_flows` runs on every
    /// arriving datagram and must count reply traffic as activity. The client stays quiet for
    /// longer than `flow_idle` while the target streams; a second flow's datagram then runs the
    /// sweep, and the first flow must still deliver a reply pushed *after* the sweep finished.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_flow_still_receiving_replies_survives_idle_expiry() {
        const IDLE: Duration = Duration::from_millis(600);
        let dir = std::env::temp_dir().join(format!("baft-udp-relay-replies-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let exit_cert = self_signed(&dir, "exit");
        let entry_cert = self_signed(&dir, "entry");

        let (target_address, pushed, peers_seen, streaming_task) = streaming_target().await;

        let exit_address = free_udp_address();
        let forward_address = free_udp_address();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let serve_task = tokio::spawn(serve(ServeParams {
            listen: exit_address,
            target: target_address,
            tunnel_id: "relay-test".into(),
            local_id: "exit".into(),
            peer_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(entry_cert.as_ref()),
            cert: dir.join("exit.crt"),
            key: dir.join("exit.key"),
            ca: dir.join("entry.crt"),
            crl: None,
            flow_idle: IDLE,
            shutdown: shutdown_rx.clone(),
        }));
        let forward_task = tokio::spawn(forward(ForwardParams {
            listen: forward_address,
            remote: exit_address,
            server_name: "localhost".into(),
            tunnel_id: "relay-test".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(exit_cert.as_ref()),
            cert: dir.join("entry.crt"),
            key: dir.join("entry.key"),
            ca: dir.join("exit.crt"),
            crl: None,
            flow_idle: IDLE,
            shutdown: watch::channel(false).1,
        }));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!serve_task.is_finished(), "the serve plane must stay up");

        let flow_one = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("flow one");
        flow_one
            .connect(forward_address)
            .await
            .expect("connect flow one");
        let mut buffer = vec![0_u8; 4096];
        flow_one.send(b"open").await.expect("open the flow");
        let first = tokio::time::timeout(Duration::from_secs(3), flow_one.recv(&mut buffer))
            .await
            .expect("the target's first pushed reply must arrive")
            .expect("recv the first reply");
        assert!(
            String::from_utf8_lossy(&buffer[..first]).starts_with("tick "),
            "the reply must be the target's own payload"
        );

        // The client is silent for longer than the idle window while the target keeps pushing.
        tokio::time::sleep(IDLE + Duration::from_millis(600)).await;
        assert!(
            pushed.load(Ordering::Relaxed) > 10,
            "the target must still be streaming while the client is quiet"
        );
        // A datagram on a second flow runs the expiry sweep over every flow on this session. The
        // sweep happens before that flow's socket exists, so the target hearing from a second peer
        // proves this session already ran `expire_flows` for the trigger datagram. Without that
        // barrier a reply that was already in flight could satisfy the check below even when the
        // sweep wrongly killed the flow.
        let flow_two = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("flow two");
        flow_two
            .connect(forward_address)
            .await
            .expect("connect flow two");
        flow_two.send(b"sweep").await.expect("trigger the sweep");
        let barrier = Instant::now() + Duration::from_secs(3);
        while peers_seen.load(Ordering::Relaxed) < 2 && Instant::now() < barrier {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            peers_seen.load(Ordering::Relaxed) >= 2,
            "the target must hear from the second flow, which only happens after its sweep"
        );

        // Replies already in flight can still arrive here. A tick's number is taken before its
        // send, so any tick at or above the count sampled once the in-flight replies are drained
        // was pushed after this point, and therefore after the sweep: only a reply worker that is
        // still running can deliver one.
        let drain_until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < drain_until {
            let _ =
                tokio::time::timeout(Duration::from_millis(50), flow_one.recv(&mut buffer)).await;
        }
        let floor = pushed.load(Ordering::Relaxed);

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut fresh = None;
        while Instant::now() < deadline {
            let read =
                tokio::time::timeout(Duration::from_millis(100), flow_one.recv(&mut buffer)).await;
            if let Ok(Ok(read)) = read {
                let text = String::from_utf8_lossy(&buffer[..read]).to_string();
                let tick = text
                    .strip_prefix("tick ")
                    .and_then(|value| value.parse::<u64>().ok());
                if tick.is_some_and(|tick| tick >= floor) {
                    fresh = tick;
                    break;
                }
            }
        }
        assert!(
            fresh.is_some(),
            "a flow still receiving replies must not be expired: the target pushed {} replies while the client stayed quiet for {:?}, but nothing numbered {floor} or higher (that is, nothing pushed after the sweep) reached the client",
            pushed.load(Ordering::Relaxed),
            IDLE + Duration::from_millis(600)
        );

        shutdown_tx.send(true).expect("shutdown");
        let _ = serve_task.await;
        forward_task.abort();
        streaming_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A mapping on the forwarding side must stay while its target keeps replying, even though the
    /// client is quiet: otherwise a long-lived stream loses its route after one idle window and
    /// every later reply is dropped as belonging to an unknown flow.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_streaming_flow_keeps_its_forward_mapping_while_the_client_is_quiet() {
        const IDLE: Duration = Duration::from_millis(600);
        let dir = std::env::temp_dir().join(format!("baft-udp-relay-mapping-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let exit_cert = self_signed(&dir, "exit");
        let entry_cert = self_signed(&dir, "entry");

        let (target_address, pushed, _peers_seen, streaming_task) = streaming_target().await;
        let exit_address = free_udp_address();
        let forward_address = free_udp_address();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let serve_task = tokio::spawn(serve(ServeParams {
            listen: exit_address,
            target: target_address,
            tunnel_id: "relay-test".into(),
            local_id: "exit".into(),
            peer_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(entry_cert.as_ref()),
            cert: dir.join("exit.crt"),
            key: dir.join("exit.key"),
            ca: dir.join("entry.crt"),
            crl: None,
            // The exit side is not the subject of this test; only the forward mapping is.
            flow_idle: FLOW_IDLE,
            shutdown: shutdown_rx.clone(),
        }));
        let forward_task = tokio::spawn(forward(ForwardParams {
            listen: forward_address,
            remote: exit_address,
            server_name: "localhost".into(),
            tunnel_id: "relay-test".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(exit_cert.as_ref()),
            cert: dir.join("entry.crt"),
            key: dir.join("entry.key"),
            ca: dir.join("exit.crt"),
            crl: None,
            flow_idle: IDLE,
            shutdown: watch::channel(false).1,
        }));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!serve_task.is_finished(), "the serve plane must stay up");

        let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("client");
        client.connect(forward_address).await.expect("connect");
        let mut buffer = vec![0_u8; 4096];
        client.send(b"open").await.expect("open the flow");
        let first = tokio::time::timeout(Duration::from_secs(3), client.recv(&mut buffer))
            .await
            .expect("the target's first pushed reply must arrive")
            .expect("recv the first reply");
        assert!(
            String::from_utf8_lossy(&buffer[..first]).starts_with("tick "),
            "the reply must be the target's own payload"
        );

        // The client sends nothing while the target keeps streaming: the mapping has to be kept
        // alive by the replies alone, past more than one idle window.
        tokio::time::sleep(IDLE * 2 + Duration::from_millis(300)).await;
        let floor = pushed.load(Ordering::Relaxed);
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut fresh = None;
        while Instant::now() < deadline {
            let read =
                tokio::time::timeout(Duration::from_millis(100), client.recv(&mut buffer)).await;
            if let Ok(Ok(read)) = read {
                let text = String::from_utf8_lossy(&buffer[..read]).to_string();
                let tick = text
                    .strip_prefix("tick ")
                    .and_then(|value| value.parse::<u64>().ok());
                if tick.is_some_and(|tick| tick >= floor) {
                    fresh = tick;
                    break;
                }
            }
        }
        assert!(
            fresh.is_some(),
            "a flow whose target is still replying must keep its mapping: the target pushed {} replies while the client stayed quiet for {:?}, but nothing numbered {floor} or higher reached the client",
            pushed.load(Ordering::Relaxed),
            IDLE * 2 + Duration::from_millis(300)
        );

        shutdown_tx.send(true).expect("shutdown");
        let _ = serve_task.await;
        forward_task.abort();
        streaming_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `udp.json` publishes `dropped_oversize`, so an oversized reply has to move it. The reply comes
    /// back from the target and does not fit one frame: the reply loop is where it is discarded, and
    /// therefore where it must be counted. Without the increment the counter stays at zero while a
    /// target keeps sending replies the plane silently drops.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_oversized_reply_is_counted_where_it_is_discarded() {
        let dir = std::env::temp_dir().join(format!("baft-udp-relay-oversize-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let exit_cert = self_signed(&dir, "exit");
        let entry_cert = self_signed(&dir, "entry");

        // The target answers every datagram it receives with one above the payload ceiling.
        let target = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind the target");
        let target_address = target.local_addr().expect("target address");
        let oversized = vec![9_u8; MAX_PAYLOAD + 1];
        let target_task = tokio::spawn(async move {
            let mut buffer = vec![0_u8; 65_536];
            loop {
                let Ok((_, peer)) = target.recv_from(&mut buffer).await else {
                    return;
                };
                let _ = target.send_to(&oversized, peer).await;
            }
        });

        let exit_address = free_udp_address();
        let forward_address = free_udp_address();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let counters = Arc::new(SessionStats::default());
        let serve_task = tokio::spawn(serve_counting(
            ServeParams {
                listen: exit_address,
                target: target_address,
                tunnel_id: "relay-test".into(),
                local_id: "exit".into(),
                peer_id: "entry".into(),
                reverse: false,
                protocol_version: 2,
                peer_fingerprint: pin_of(entry_cert.as_ref()),
                cert: dir.join("exit.crt"),
                key: dir.join("exit.key"),
                ca: dir.join("entry.crt"),
                crl: None,
                flow_idle: FLOW_IDLE,
                shutdown: shutdown_rx.clone(),
            },
            counters.clone(),
        ));
        let forward_task = tokio::spawn(forward(ForwardParams {
            listen: forward_address,
            remote: exit_address,
            server_name: "localhost".into(),
            tunnel_id: "relay-test".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(exit_cert.as_ref()),
            cert: dir.join("entry.crt"),
            key: dir.join("entry.key"),
            ca: dir.join("exit.crt"),
            crl: None,
            flow_idle: FLOW_IDLE,
            shutdown: watch::channel(false).1,
        }));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!serve_task.is_finished(), "the serve plane must stay up");

        let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("client");
        client.connect(forward_address).await.expect("connect");
        client.send(b"ping").await.expect("send");

        let deadline = Instant::now() + Duration::from_secs(3);
        while counters.dropped_oversize.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            counters.dropped_oversize.load(Ordering::Relaxed),
            1,
            "an oversized reply must be counted where the reply loop discards it; otherwise udp.json advertises a counter that can never move"
        );
        assert_eq!(
            counters.replied.load(Ordering::Relaxed),
            0,
            "an oversized reply never reaches the wire, so nothing may be counted as replied"
        );
        let mut buffer = vec![0_u8; 4096];
        assert!(
            tokio::time::timeout(Duration::from_millis(300), client.recv(&mut buffer))
                .await
                .is_err(),
            "the oversized reply must not reach the client"
        );

        shutdown_tx.send(true).expect("shutdown");
        let _ = serve_task.await;
        forward_task.abort();
        target_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A session that ends must stop the reply workers it owns. Nothing else ends this worker: the
    /// target replies once and then goes quiet, so the worker is parked on its flow socket and a
    /// later send on the closed session is what could never wake it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn ending_a_session_stops_its_reply_workers() {
        let dir = std::env::temp_dir().join(format!("baft-udp-relay-end-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let exit_cert = self_signed(&dir, "exit");
        let entry_cert = self_signed(&dir, "entry");

        let target = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind the target");
        let target_address = target.local_addr().expect("target address");
        let target_task = tokio::spawn(async move {
            let mut buffer = vec![0_u8; 65_536];
            let Ok((_, peer)) = target.recv_from(&mut buffer).await else {
                return;
            };
            let _ = target.send_to(b"one reply", peer).await;
            // Silent, but alive: the flow socket is still open, so its worker waits forever unless
            // the session aborts it.
            std::future::pending::<()>().await;
        });

        let exit_address = free_udp_address();
        let forward_address = free_udp_address();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (forward_shutdown, forward_shutdown_rx) = watch::channel(false);
        let counters = Arc::new(SessionStats::default());
        let serve_task = tokio::spawn(serve_counting(
            ServeParams {
                listen: exit_address,
                target: target_address,
                tunnel_id: "relay-test".into(),
                local_id: "exit".into(),
                peer_id: "entry".into(),
                reverse: false,
                protocol_version: 2,
                peer_fingerprint: pin_of(entry_cert.as_ref()),
                cert: dir.join("exit.crt"),
                key: dir.join("exit.key"),
                ca: dir.join("entry.crt"),
                crl: None,
                // Long enough that no idle sweep can be what ends the flow during this test.
                flow_idle: FLOW_IDLE,
                shutdown: shutdown_rx.clone(),
            },
            counters.clone(),
        ));
        let forward_task = tokio::spawn(forward(ForwardParams {
            listen: forward_address,
            remote: exit_address,
            server_name: "localhost".into(),
            tunnel_id: "relay-test".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pin_of(exit_cert.as_ref()),
            cert: dir.join("entry.crt"),
            key: dir.join("entry.key"),
            ca: dir.join("exit.crt"),
            crl: None,
            flow_idle: FLOW_IDLE,
            shutdown: forward_shutdown_rx,
        }));
        tokio::time::sleep(Duration::from_millis(300)).await;

        let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("client");
        client.connect(forward_address).await.expect("connect");
        let mut buffer = vec![0_u8; 4096];
        client.send(b"open").await.expect("open the flow");
        let read = tokio::time::timeout(Duration::from_secs(3), client.recv(&mut buffer))
            .await
            .expect("the target's reply must arrive")
            .expect("recv the reply");
        assert_eq!(&buffer[..read], b"one reply");
        assert!(
            counters.live_reply_workers.load(Ordering::SeqCst) >= 1,
            "the flow's reply worker must be running before the session ends"
        );

        // Ending the user-facing plane closes the session; the exit side must then stop the worker.
        forward_shutdown.send(true).expect("stop the forward plane");
        let stopped = tokio::time::timeout(Duration::from_secs(5), forward_task)
            .await
            .expect("the forward plane must stop on shutdown")
            .expect("the forward plane must not be cancelled");
        assert!(
            stopped.is_ok(),
            "the forward plane must not fail on shutdown: {stopped:?}"
        );

        let deadline = Instant::now() + Duration::from_secs(5);
        while counters.live_reply_workers.load(Ordering::SeqCst) != 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            counters.live_reply_workers.load(Ordering::SeqCst),
            0,
            "a session that ends must abort the reply workers it owns; without that they stay parked on their flow socket until the process exits"
        );

        shutdown_tx.send(true).expect("shutdown");
        let _ = serve_task.await;
        target_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -----------------------------------------------------------------------
    // Simulated path impairment (P2). Label: SIMULATED.
    //
    // A plain userspace UDP relay on loopback stands in for a network path: it can drop, delay and
    // size-limit the QUIC packets a real path would carry, and it can move its own upstream source
    // port to imitate a NAT rebind. Nothing here needs a privilege, `tc`, `netem`, a sysctl or a
    // root helper, so these tests run in an ordinary unprivileged build step.
    //
    // This is simulation, not path evidence. Every result below describes a relay on 127.0.0.1 and
    // must never be quoted as a measurement of a real path, a two-host LAB run, or acceptance of
    // the datagram plane (ADR-0046 decisions 13/16; Reverse and UDP Reverse stay Preview).
    // -----------------------------------------------------------------------

    /// What the simulated path does to the packets on it. Disabled by default.
    #[derive(Clone, Copy, Default)]
    struct Impairment {
        /// Drop one packet in every N (0 keeps every packet), counted per direction.
        drop_every: u64,
        /// Delay one packet in every N (0 delays nothing); delaying some packets reorders the rest.
        delay_every: u64,
        /// How long a delayed packet waits.
        delay: Duration,
        /// Drop any datagram larger than this many bytes (0 applies no limit), which is what a path
        /// whose MTU is below the sender's assumption does silently.
        max_packet: usize,
        /// Send one packet in every N twice (0 sends nothing twice): a network that re-delivers a
        /// packet must never make the application see the same datagram twice.
        duplicate_every: u64,
        /// Spread delivery over 0..=N ms (0 sends at once), derived from the packet index so a fast
        /// sender's packets overtake each other — reordering, which a real path produces and which
        /// the plane must absorb without losing boundaries or bytes.
        jitter_millis: u64,
    }

    /// The simulated path's mutable behaviour and its counters, so a test can change the path
    /// while a session is up instead of rebuilding the pair.
    #[derive(Default)]
    struct SimulatedPathState {
        drop_every: AtomicU64,
        delay_every: AtomicU64,
        delay_millis: AtomicU64,
        max_packet: AtomicUsize,
        duplicate_every: AtomicU64,
        jitter_millis: AtomicU64,
        /// Set while the path carries nothing at all: a total outage, not a slow one.
        blackhole: std::sync::atomic::AtomicBool,
        dropped: AtomicU64,
        forwarded: AtomicU64,
        duplicated: AtomicU64,
        rebinds: AtomicU64,
    }

    /// A userspace path between the forwarding plane and the serving plane.
    struct SimulatedPath {
        address: SocketAddr,
        state: Arc<SimulatedPathState>,
        rebind: Arc<tokio::sync::Notify>,
        task: tokio::task::JoinHandle<()>,
    }

    impl SimulatedPath {
        fn start(destination: SocketAddr, impairment: Impairment) -> Self {
            let socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind the simulated path");
            socket
                .set_nonblocking(true)
                .expect("the simulated path must be non-blocking");
            let address = socket.local_addr().expect("simulated path address");
            let near = tokio::net::UdpSocket::from_std(socket).expect("tokio socket");
            let state = Arc::new(SimulatedPathState {
                drop_every: AtomicU64::new(impairment.drop_every),
                delay_every: AtomicU64::new(impairment.delay_every),
                delay_millis: AtomicU64::new(impairment.delay.as_millis() as u64),
                max_packet: AtomicUsize::new(impairment.max_packet),
                duplicate_every: AtomicU64::new(impairment.duplicate_every),
                jitter_millis: AtomicU64::new(impairment.jitter_millis),
                ..Default::default()
            });
            let rebind = Arc::new(tokio::sync::Notify::new());
            let task = tokio::spawn(relay(near, destination, state.clone(), rebind.clone()));
            Self {
                address,
                state,
                rebind,
                task,
            }
        }

        /// The same client keeps sending, but the far side now leaves from a different source port,
        /// which is what a NAT does when it refreshes a mapping.
        fn rebind(&self) {
            self.rebind.notify_one();
        }

        /// Start or stop dropping one packet in `every` (0 keeps every packet) while the session is
        /// already up, so a test measures loss on an established flow instead of losing handshake
        /// packets and measuring whether a handshake can complete.
        fn set_drop_every(&self, every: u64) {
            self.state.drop_every.store(every, Ordering::SeqCst);
        }

        /// Stop carrying datagrams larger than `bytes`, the way a path whose MTU is smaller than the
        /// sender assumes silently drops them.
        fn limit_packets_to(&self, bytes: usize) {
            self.state.max_packet.store(bytes, Ordering::SeqCst);
        }

        /// Carry nothing at all while set, then carry everything again: a path that goes away and
        /// comes back, which is what a roaming client or a flapping middlebox produces.
        fn blackhole(&self, on: bool) {
            self.state
                .blackhole
                .store(on, std::sync::atomic::Ordering::SeqCst);
        }

        fn dropped(&self) -> u64 {
            self.state.dropped.load(Ordering::Relaxed)
        }

        fn duplicated(&self) -> u64 {
            self.state.duplicated.load(Ordering::Relaxed)
        }

        fn forwarded(&self) -> u64 {
            self.state.forwarded.load(Ordering::Relaxed)
        }

        fn rebinds(&self) -> u64 {
            self.state.rebinds.load(Ordering::SeqCst)
        }
    }

    /// One simulated path: `near` is where the forwarding plane dials, the two far sockets are the
    /// 4-tuple the serving plane sees, and a rebind switches to the second one instead of rewriting
    /// a socket that a `select!` branch is borrowing.
    async fn relay(
        near: tokio::net::UdpSocket,
        destination: SocketAddr,
        state: Arc<SimulatedPathState>,
        rebind: Arc<tokio::sync::Notify>,
    ) {
        // Shared so a delayed packet can be sent from its own task: sleeping inside the receive
        // loop would hold every packet behind it and a delayed packet could never overtake a later
        // one, so the paths below would never reorder anything.
        let near = Arc::new(near);
        let first = Arc::new(
            tokio::net::UdpSocket::bind("127.0.0.1:0")
                .await
                .expect("bind the far side of the simulated path"),
        );
        let second = Arc::new(
            tokio::net::UdpSocket::bind("127.0.0.1:0")
                .await
                .expect("bind the alternate far side of the simulated path"),
        );
        let mut near_buffer = vec![0_u8; 65_536];
        let mut first_buffer = vec![0_u8; 65_536];
        let mut second_buffer = vec![0_u8; 65_536];
        let mut near_peer: Option<SocketAddr> = None;
        let mut near_index = 0_u64;
        let mut far_index = 0_u64;
        let mut use_second = false;
        loop {
            tokio::select! {
                _ = rebind.notified() => {
                    // The old mapping is simply gone: nothing is sent from `first` afterwards.
                    use_second = true;
                    state.rebinds.fetch_add(1, Ordering::SeqCst);
                }
                received = near.recv_from(&mut near_buffer) => match received {
                    Ok((read, from)) => {
                        near_peer = Some(from);
                        near_index += 1;
                        let far = if use_second {
                            Arc::clone(&second)
                        } else {
                            Arc::clone(&first)
                        };
                        carry(far, destination, &near_buffer[..read], state.clone(), near_index)
                            .await;
                    }
                    Err(_) => return,
                },
                received = first.recv_from(&mut first_buffer) => match received {
                    Ok((read, from)) if from == destination => {
                        far_index += 1;
                        if let Some(peer) = near_peer {
                            carry(
                                Arc::clone(&near),
                                peer,
                                &first_buffer[..read],
                                state.clone(),
                                far_index,
                            )
                            .await;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => return,
                },
                received = second.recv_from(&mut second_buffer) => match received {
                    Ok((read, from)) if from == destination => {
                        far_index += 1;
                        if let Some(peer) = near_peer {
                            carry(
                                Arc::clone(&near),
                                peer,
                                &second_buffer[..read],
                                state.clone(),
                                far_index,
                            )
                            .await;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => return,
                },
            }
        }
    }

    /// Apply the path's current impairment to one packet and pass it on if it survives.
    ///
    /// A packet that has to wait is handed to its own task, so a later packet that does not wait
    /// overtakes it: that is what makes the delayed and jittered paths reorder, as a real one does.
    async fn carry(
        out: Arc<tokio::net::UdpSocket>,
        destination: SocketAddr,
        bytes: &[u8],
        state: Arc<SimulatedPathState>,
        index: u64,
    ) {
        if state.blackhole.load(Ordering::Relaxed) {
            state.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let limit = state.max_packet.load(Ordering::Relaxed);
        if limit != 0 && bytes.len() > limit {
            state.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let drop_every = state.drop_every.load(Ordering::Relaxed);
        if drop_every != 0 && index % drop_every == 0 {
            state.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let delay_every = state.delay_every.load(Ordering::Relaxed);
        let delay = if delay_every != 0 && index % delay_every == 0 {
            state.delay_millis.load(Ordering::Relaxed)
        } else {
            0
        };
        let jitter = state.jitter_millis.load(Ordering::Relaxed);
        let spread = if jitter == 0 {
            0
        } else {
            (index.wrapping_mul(2_654_435_761) % 97) * jitter / 96
        };
        let duplicate_every = state.duplicate_every.load(Ordering::Relaxed);
        let copies = if duplicate_every != 0 && index % duplicate_every == 0 {
            state.duplicated.fetch_add(1, Ordering::Relaxed);
            2
        } else {
            1
        };
        let wait = delay.max(spread);
        if wait == 0 {
            for _ in 0..copies {
                let _ = out.send_to(bytes, destination).await;
                state.forwarded.fetch_add(1, Ordering::Relaxed);
            }
        } else {
            let owned = bytes.to_vec();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                for _ in 0..copies {
                    let _ = out.send_to(&owned, destination).await;
                    state.forwarded.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    }

    /// A serving plane, a forwarding plane whose carrier path is the simulated relay, and an echo
    /// target on the far side. Test-only: loopback, unprivileged, and not a product surface.
    struct SimulatedPair {
        dir: PathBuf,
        /// The direction both planes were configured with, so a test can assert which topology it
        /// actually exercised instead of assuming it.
        reverse: bool,
        client: tokio::net::UdpSocket,
        path: SimulatedPath,
        serve: Arc<SessionStats>,
        peers: Arc<Mutex<Vec<SocketAddr>>>,
        // Kept alive so the forwarding plane's `shutdown.changed()` keeps waiting instead of
        // resolving at once on a closed channel.
        forward_shutdown: watch::Sender<bool>,
        shutdown: watch::Sender<bool>,
        serve_task: tokio::task::JoinHandle<Result<()>>,
        forward_task: tokio::task::JoinHandle<Result<()>>,
        echo_task: tokio::task::JoinHandle<()>,
    }

    impl SimulatedPair {
        async fn stop(self) {
            let _ = self.shutdown.send(true);
            let _ = self.forward_shutdown.send(true);
            let _ = tokio::time::timeout(Duration::from_secs(5), self.serve_task).await;
            self.forward_task.abort();
            self.echo_task.abort();
            self.path.task.abort();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A CA-signed pair of leaves plus a CRL that revokes the entry leaf and one that revokes
    /// nothing. The datagram plane enforces a supplied CRL when it builds its TLS verifier, so a
    /// revoked leaf can be refused without any CA service or LAB.
    struct TestPki {
        ca: PathBuf,
        exit_cert: PathBuf,
        exit_key: PathBuf,
        entry_cert: PathBuf,
        entry_key: PathBuf,
        exit_pin: String,
        entry_pin: String,
        clean_crl: PathBuf,
        revoked_crl: PathBuf,
        /// The CRL each side trusts, so a test can swap only the CRL between two runs.
        serve_crl: Option<PathBuf>,
        forward_crl: Option<PathBuf>,
    }

    fn pin_file(path: &Path) -> String {
        let certs = crate::tls::certificates(path).expect("read a certificate");
        pin_of(certs[0].as_ref())
    }

    fn test_pki(root: &Path) -> TestPki {
        use rcgen::{
            BasicConstraints, CertificateParams, CertificateRevocationListParams, DnType,
            ExtendedKeyUsagePurpose, IsCa, Issuer, KeyIdMethod, KeyPair, KeyUsagePurpose,
            RevokedCertParams, SerialNumber,
        };
        const ENTRY_SERIAL: u64 = 0x4e5452;
        let dir = root.join(format!("pki-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("pki dir");

        let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("ca params");
        ca_params
            .distinguished_name
            .push(DnType::CommonName, "baft-udp-test-ca");
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        let ca_key = KeyPair::generate().expect("ca key");
        let ca_cert = ca_params.self_signed(&ca_key).expect("self-signed ca");
        let issuer = Issuer::new(ca_params, ca_key);
        let ca = dir.join("ca.pem");
        std::fs::write(&ca, ca_cert.pem()).expect("write ca");

        let leaf = |name: &str, serial: u64| {
            let mut params = CertificateParams::new(vec!["localhost".to_string()]).expect("leaf");
            params.distinguished_name.push(DnType::CommonName, name);
            params.serial_number = Some(SerialNumber::from(serial));
            params.use_authority_key_identifier_extension = true;
            params.key_usages.push(KeyUsagePurpose::DigitalSignature);
            params.extended_key_usages = vec![
                ExtendedKeyUsagePurpose::ServerAuth,
                ExtendedKeyUsagePurpose::ClientAuth,
            ];
            let key = KeyPair::generate().expect("leaf key");
            let cert = params.signed_by(&key, &issuer).expect("signed leaf");
            let cert_path = dir.join(format!("{name}.crt"));
            let key_path = dir.join(format!("{name}.key"));
            std::fs::write(&cert_path, cert.pem()).expect("write leaf cert");
            std::fs::write(&key_path, key.serialize_pem()).expect("write leaf key");
            (cert_path, key_path)
        };
        let (exit_cert, exit_key) = leaf("exit", 0x4e5453);
        let (entry_cert, entry_key) = leaf("entry", ENTRY_SERIAL);

        let write_crl = |name: &str, revoked: &[u64]| {
            // Valid well past any test run: the plane enforces CRL expiry, and an expired list
            // would test the wrong refusal.
            let now = rcgen::date_time_ymd(2026, 1, 1);
            let params = CertificateRevocationListParams {
                this_update: now,
                next_update: rcgen::date_time_ymd(2099, 1, 1),
                crl_number: SerialNumber::from(7u64),
                issuing_distribution_point: None,
                revoked_certs: revoked
                    .iter()
                    .map(|serial| RevokedCertParams {
                        serial_number: SerialNumber::from(*serial),
                        revocation_time: now,
                        reason_code: None,
                        invalidity_date: None,
                    })
                    .collect(),
                key_identifier_method: KeyIdMethod::Sha256,
            };
            let crl = params.signed_by(&issuer).expect("signed crl");
            let path = dir.join(name);
            std::fs::write(&path, crl.pem().expect("crl pem")).expect("write crl");
            path
        };
        let clean_crl = write_crl("clean.crl", &[]);
        let revoked_crl = write_crl("revoked.crl", &[ENTRY_SERIAL]);

        TestPki {
            ca,
            exit_pin: pin_file(&exit_cert),
            entry_pin: pin_file(&entry_cert),
            exit_cert,
            exit_key,
            entry_cert,
            entry_key,
            serve_crl: Some(clean_crl.clone()),
            forward_crl: Some(clean_crl.clone()),
            clean_crl,
            revoked_crl,
        }
    }

    /// What a simulated pair varies: the declared direction (and optionally a *different* direction
    /// on the forwarding side, to prove the hello's direction is enforced), the flow idle window,
    /// and whether the two leaves are self-signed or signed by a CA with a CRL to enforce.
    #[derive(Default)]
    struct PairOptions<'a> {
        reverse: bool,
        /// Deliberately disagree with `reverse` on the forwarding plane.
        forward_reverse: Option<bool>,
        flow_idle: Option<Duration>,
        pki: Option<&'a TestPki>,
    }

    async fn simulated_pair(tag: &str, impairment: Impairment) -> SimulatedPair {
        simulated_pair_with(tag, impairment, PairOptions::default()).await
    }

    async fn simulated_pair_with(
        tag: &str,
        impairment: Impairment,
        options: PairOptions<'_>,
    ) -> SimulatedPair {
        let dir = std::env::temp_dir().join(format!("baft-udp-sim-{tag}-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        // Self-signed leaves are their own trust anchors. A test that needs a CRL supplies a CA that
        // signs both leaves instead, and then both sides trust that CA.
        let own = || {
            let exit = self_signed(&dir, "exit");
            let entry = self_signed(&dir, "entry");
            (
                pin_of(exit.as_ref()),
                pin_of(entry.as_ref()),
                dir.join("exit.crt"),
                dir.join("exit.key"),
                dir.join("entry.crt"),
                dir.join("entry.key"),
                dir.join("entry.crt"),
                dir.join("exit.crt"),
                None::<PathBuf>,
                None::<PathBuf>,
            )
        };
        let (
            exit_pin,
            entry_pin,
            exit_cert,
            exit_key,
            entry_cert,
            entry_key,
            serve_ca,
            forward_ca,
            serve_crl,
            forward_crl,
        ) = match options.pki {
            Some(pki) => (
                pki.exit_pin.clone(),
                pki.entry_pin.clone(),
                pki.exit_cert.clone(),
                pki.exit_key.clone(),
                pki.entry_cert.clone(),
                pki.entry_key.clone(),
                pki.ca.clone(),
                pki.ca.clone(),
                pki.serve_crl.clone(),
                pki.forward_crl.clone(),
            ),
            None => own(),
        };
        let forward_reverse = options.forward_reverse.unwrap_or(options.reverse);
        let flow_idle = options.flow_idle.unwrap_or(FLOW_IDLE);

        let target = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind the echo target");
        let target_address = target.local_addr().expect("target address");
        let peers = Arc::new(Mutex::new(Vec::new()));
        let peers_by_task = peers.clone();
        let echo_task = tokio::spawn(async move {
            let mut buffer = vec![0_u8; 65_536];
            while let Ok((read, from)) = target.recv_from(&mut buffer).await {
                {
                    let mut seen = peers_by_task.lock().expect("peers");
                    if !seen.contains(&from) {
                        seen.push(from);
                    }
                }
                let _ = target.send_to(&buffer[..read], from).await;
            }
        });

        let exit_address = free_udp_address();
        let path = SimulatedPath::start(exit_address, impairment);
        let forward_address = free_udp_address();
        let (shutdown, shutdown_rx) = watch::channel(false);
        let (forward_shutdown, forward_shutdown_rx) = watch::channel(false);
        let serve = Arc::new(SessionStats::default());
        let serve_task = tokio::spawn(serve_counting(
            ServeParams {
                listen: exit_address,
                target: target_address,
                tunnel_id: "simulated-path".into(),
                local_id: "exit".into(),
                peer_id: "entry".into(),
                reverse: options.reverse,
                protocol_version: 2,
                peer_fingerprint: entry_pin,
                cert: exit_cert,
                key: exit_key,
                ca: serve_ca,
                crl: serve_crl,
                flow_idle,
                shutdown: shutdown_rx,
            },
            serve.clone(),
        ));
        let forward_task = tokio::spawn(forward(ForwardParams {
            listen: forward_address,
            remote: path.address,
            server_name: "localhost".into(),
            tunnel_id: "simulated-path".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: forward_reverse,
            protocol_version: 2,
            peer_fingerprint: exit_pin,
            cert: entry_cert,
            key: entry_key,
            ca: forward_ca,
            crl: forward_crl,
            flow_idle,
            shutdown: forward_shutdown_rx,
        }));
        let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind the test client");
        client
            .connect(forward_address)
            .await
            .expect("connect the test client");
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!serve_task.is_finished(), "the serving plane must stay up");
        assert!(
            !forward_task.is_finished(),
            "the forwarding plane must stay up"
        );
        SimulatedPair {
            dir,
            reverse: options.reverse,
            client,
            path,
            serve,
            peers,
            forward_shutdown,
            shutdown,
            serve_task,
            forward_task,
            echo_task,
        }
    }

    /// A payload whose first four bytes identify it, so an echo can be checked against exactly the
    /// datagram that produced it and a duplicate is visible.
    fn loss_payload(sequence: u32, size: usize) -> Vec<u8> {
        let mut payload = vec![0_u8; size];
        payload[..4].copy_from_slice(&sequence.to_be_bytes());
        for (index, byte) in payload.iter_mut().enumerate().skip(4) {
            *byte = (sequence as usize).wrapping_mul(31).wrapping_add(index) as u8;
        }
        payload
    }

    /// Send `payload` until its exact echo comes back. Every attempt is a fresh datagram: the plane
    /// never retransmits one by itself, so retrying here is the caller's decision, not the carrier's.
    async fn echo_once(
        pair: &SimulatedPair,
        payload: &[u8],
        attempts: u32,
        budget: Duration,
    ) -> Option<Vec<u8>> {
        let mut buffer = vec![0_u8; 4096];
        for _ in 0..attempts {
            pair.client.send(payload).await.expect("send");
            let deadline = Instant::now() + budget;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                match tokio::time::timeout(left, pair.client.recv(&mut buffer)).await {
                    Ok(Ok(read)) => {
                        if &buffer[..read] == payload {
                            return Some(payload.to_vec());
                        }
                    }
                    Ok(Err(_)) => return None,
                    Err(_) => break,
                }
            }
        }
        None
    }

    /// A second forwarding plane presenting `pki`'s entry leaf against an already-running serving
    /// plane, plus the client socket wired to it. It lets a test ask the serving plane a fresh
    /// handshake question without restarting or reconfiguring the plane that is already serving.
    async fn fresh_forward_plane(
        pki: &TestPki,
        remote: SocketAddr,
    ) -> (
        watch::Sender<bool>,
        tokio::task::JoinHandle<Result<()>>,
        tokio::net::UdpSocket,
    ) {
        let listen = free_udp_address();
        let (shutdown, shutdown_rx) = watch::channel(false);
        let task = tokio::spawn(forward(ForwardParams {
            listen,
            remote,
            server_name: "localhost".into(),
            tunnel_id: "simulated-path".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pki.exit_pin.clone(),
            cert: pki.entry_cert.clone(),
            key: pki.entry_key.clone(),
            ca: pki.ca.clone(),
            crl: pki.forward_crl.clone(),
            flow_idle: FLOW_IDLE,
            shutdown: shutdown_rx,
        }));
        let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind the fresh client");
        client
            .connect(listen)
            .await
            .expect("connect the fresh client");
        tokio::time::sleep(Duration::from_millis(150)).await;
        (shutdown, task, client)
    }

    /// Send `payload` from a fresh plane's client until its exact echo comes back, inside one budget:
    /// the handshake may land on either side of the plane's reload tick, so this waits by observation.
    async fn echo_once_client(
        client: &tokio::net::UdpSocket,
        payload: &[u8],
        budget: Duration,
    ) -> bool {
        let mut buffer = vec![0_u8; 4096];
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            client.send(payload).await.expect("send");
            match tokio::time::timeout(Duration::from_millis(400), client.recv(&mut buffer)).await {
                Ok(Ok(read)) if &buffer[..read] == payload => return true,
                Ok(Ok(_)) => {}
                Ok(Err(_)) => return false,
                Err(_) => {}
            }
        }
        false
    }

    /// Send `payload` from `client` for `budget` and report the first datagram that comes back.
    /// `None` means nothing came back, which for a refused handshake is the expected answer.
    async fn datagram_that_came_back(
        client: &tokio::net::UdpSocket,
        payload: &[u8],
        budget: Duration,
    ) -> Option<usize> {
        let mut buffer = vec![0_u8; 4096];
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            client.send(payload).await.expect("send");
            match tokio::time::timeout(Duration::from_millis(200), client.recv(&mut buffer)).await {
                Ok(Ok(read)) => return Some(read),
                Ok(Err(error)) => panic!("client recv failed: {error}"),
                Err(_) => {}
            }
        }
        None
    }

    /// The forward plane establishes its session on demand: the datagram that triggers it is
    /// dropped and the receive loop is parked inside `connect_session` until the QUIC handshake
    /// finishes (`src/udp_relay.rs:1383-1395`). Measuring before that point sees nothing at all,
    /// and on a loaded runner or a lossy path the handshake outlives any fixed sleep — which is how
    /// this suite failed once on `f2131ad`. Wait for a datagram to come back instead: the caller may
    /// retry (the carrier itself never retransmits), and one echo proves a session and a flow exist.
    async fn wait_until_the_plane_is_carrying(
        pair: &SimulatedPair,
        sentinel: u32,
        size: usize,
        budget: Duration,
    ) {
        let payload = loss_payload(sentinel, size);
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            if echo_once(pair, &payload, 1, Duration::from_millis(250))
                .await
                .is_some()
            {
                return;
            }
        }
        panic!(
            "the carrier never carried a datagram within {budget:?}: no session was established, so nothing could be measured"
        );
    }

    /// **SIMULATED.** Loss and jitter on the carrier path: a userspace relay on loopback drops one
    /// packet in three and delays one in four by 8 ms in each direction. What is asserted is what
    /// the plane promises for an unreliable, unordered plane: every datagram that survives arrives
    /// with its boundary and bytes intact, nothing is duplicated or retransmitted, and loss shows up
    /// as missing datagrams rather than a corrupted one. This is not a measurement of any real
    /// path and not LAB acceptance (ADR-0046 decision 16; P2).
    ///
    /// The burst is only sent once the plane is observably carrying (see the helper above) and the
    /// collection ends when the path goes quiet rather than at a fixed instant, so the result does
    /// not depend on how fast the machine establishes the session.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_loss_and_jitter_preserve_surviving_datagrams_exactly() {
        const SENT: u32 = 120;
        const SIZE: usize = 96;
        /// Outside the measured range, so a duplicate of the readiness probe can be recognised.
        const SENTINEL: u32 = u32::MAX;
        let pair = simulated_pair(
            "loss",
            Impairment {
                drop_every: 3,
                delay_every: 4,
                delay: Duration::from_millis(8),
                ..Default::default()
            },
        )
        .await;

        wait_until_the_plane_is_carrying(&pair, SENTINEL, SIZE, Duration::from_secs(20)).await;

        for sequence in 0..SENT {
            pair.client
                .send(&loss_payload(sequence, SIZE))
                .await
                .expect("send");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }

        let mut seen: HashMap<u32, Vec<u8>> = HashMap::new();
        let mut buffer = vec![0_u8; 4096];
        // Collect until the path has gone quiet after delivering something, so a slow machine is not
        // punished for being slow. A plane that carries nothing never reaches that state and is
        // failed after the hard cap instead of hanging.
        let started = Instant::now();
        let hard_deadline = started + Duration::from_secs(10);
        let mut quiet_since = Instant::now();
        while Instant::now() < hard_deadline {
            if seen.is_empty() && started.elapsed() > Duration::from_secs(5) {
                break;
            }
            if !seen.is_empty() && quiet_since.elapsed() > Duration::from_millis(400) {
                break;
            }
            match tokio::time::timeout(Duration::from_millis(100), pair.client.recv(&mut buffer))
                .await
            {
                Ok(Ok(read)) => {
                    let payload = buffer[..read].to_vec();
                    let sequence =
                        u32::from_be_bytes(payload[..4].try_into().expect("4-byte prefix"));
                    if sequence == SENTINEL {
                        // The readiness probe, re-sent until it was echoed. Not part of the burst.
                        continue;
                    }
                    quiet_since = Instant::now();
                    assert_eq!(
                        payload,
                        loss_payload(sequence, payload.len()),
                        "a datagram that survived the simulated path must arrive byte-exact"
                    );
                    assert!(
                        seen.insert(sequence, payload).is_none(),
                        "sequence {sequence} arrived twice: the plane retransmitted or duplicated a datagram"
                    );
                }
                Ok(Err(error)) => panic!("client recv failed: {error}"),
                Err(_) => {}
            }
        }

        assert!(
            pair.path.dropped() > 0,
            "the simulated path must have dropped at least one packet"
        );
        assert!(
            pair.path.forwarded() > 0,
            "the simulated path must have carried at least one packet"
        );
        assert!(
            !seen.is_empty(),
            "no datagram survived the simulated drop even though the plane had already carried one; the carrier is not moving application data"
        );
        assert!(
            seen.len() < SENT as usize,
            "the simulated path dropped one packet in three, yet all {SENT} application datagrams arrived: the drop is not reaching the carrier"
        );
        let received = pair.serve.received.load(Ordering::Relaxed);
        let forwarded = pair.serve.forwarded.load(Ordering::Relaxed);
        assert!(
            forwarded > 0 && received >= forwarded,
            "the serving plane read {received} datagrams and forwarded {forwarded}: it cannot forward more than it read"
        );
        pair.stop().await;
    }

    /// Send `count` numbered datagrams `size` bytes each, one per millisecond, then collect echoes
    /// until the path has gone quiet after delivering something. Returns the arrival order and every
    /// payload by sequence number; the readiness sentinel is filtered out. A duplicate is a failure
    /// here, and a survivor that is not byte-exact is a failure too.
    async fn burst_and_collect(
        pair: &SimulatedPair,
        count: u32,
        size: usize,
        cap: Duration,
    ) -> (Vec<u32>, HashMap<u32, Vec<u8>>) {
        for sequence in 0..count {
            pair.client
                .send(&loss_payload(sequence, size))
                .await
                .expect("send");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        collect_echoes(pair, cap).await
    }

    /// Collect echoes until the path has gone quiet after delivering something, or `cap` passes.
    async fn collect_echoes(
        pair: &SimulatedPair,
        cap: Duration,
    ) -> (Vec<u32>, HashMap<u32, Vec<u8>>) {
        /// Outside the measured range, so a re-echoed readiness probe can be recognised.
        const SENTINEL: u32 = u32::MAX;
        let mut order: Vec<u32> = Vec::new();
        let mut seen: HashMap<u32, Vec<u8>> = HashMap::new();
        let mut buffer = vec![0_u8; 4096];
        let started = Instant::now();
        let hard_deadline = started + cap.max(Duration::from_secs(10));
        let mut quiet_since = Instant::now();
        while Instant::now() < hard_deadline {
            if seen.is_empty() && started.elapsed() > Duration::from_secs(5) {
                break;
            }
            if !seen.is_empty() && quiet_since.elapsed() > Duration::from_millis(400) {
                break;
            }
            match tokio::time::timeout(Duration::from_millis(100), pair.client.recv(&mut buffer))
                .await
            {
                Ok(Ok(read)) => {
                    let payload = buffer[..read].to_vec();
                    assert!(
                        payload.len() >= 4,
                        "a {}-byte datagram cannot carry the sequence prefix these tests write",
                        payload.len()
                    );
                    let sequence =
                        u32::from_be_bytes(payload[..4].try_into().expect("4-byte prefix"));
                    if sequence == SENTINEL {
                        continue;
                    }
                    quiet_since = Instant::now();
                    assert_eq!(
                        payload,
                        loss_payload(sequence, payload.len()),
                        "a datagram that survived the simulated path must arrive byte-exact"
                    );
                    assert!(
                        seen.insert(sequence, payload).is_none(),
                        "sequence {sequence} arrived twice: the plane surfaced a re-delivered packet to the application"
                    );
                    order.push(sequence);
                }
                Ok(Err(error)) => panic!("client recv failed: {error}"),
                Err(_) => {}
            }
        }
        (order, seen)
    }

    /// Open file descriptors, a leak signal across repeated cycles (Linux only).
    #[cfg(target_os = "linux")]
    fn open_fds() -> usize {
        std::fs::read_dir("/proc/self/fd")
            .map(|entries| entries.count())
            .unwrap_or(0)
    }
    #[cfg(not(target_os = "linux"))]
    fn open_fds() -> usize {
        0
    }
    /// Live threads/tasks in this process, a leak signal for spawned relay and plane tasks.
    #[cfg(target_os = "linux")]
    fn live_tasks() -> usize {
        std::fs::read_dir("/proc/self/task")
            .map(|entries| entries.count())
            .unwrap_or(0)
    }
    #[cfg(not(target_os = "linux"))]
    fn live_tasks() -> usize {
        0
    }

    /// **SIMULATED.** Loss at several rates on the carrier path, with a real multi-packet workload:
    /// one packet in ten, one in three and one in two, each measured on its own pair. What is
    /// asserted is the plane's contract for an unreliable path — a survivor is byte-exact and never
    /// duplicated, loss shows up as missing datagrams — and that a tighter path delivers less, so the
    /// drop is really reaching the carrier rather than being absorbed somewhere above it. This is
    /// loopback simulation, not a path measurement and not LAB acceptance (ADR-0046 decision 16).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_loss_rates_scale_delivery_and_never_corrupt_a_survivor() {
        const SENT: u32 = 160;
        const SIZE: usize = 96;
        // The session is established first and the loss applied to it afterwards, which is the
        // condition a real client meets: loss on an established flow, not a handshake under loss.
        //
        // How much of a burst survives is not asserted beyond the mildest rate: a datagram crosses
        // three dropping legs, and at the harsher rates the connection's congestion window collapses
        // too, so the surviving fraction measures QUIC's congestion control on this host rather than
        // the plane's contract. What the contract fixes — and what is asserted at every rate — is
        // that a survivor is byte-exact and never duplicated, that loss really reaches the carrier,
        // and that the flow carries again as soon as the path stops dropping.
        let rates: [(u64, Option<usize>); 3] = [(10, Some(50)), (3, None), (2, None)];
        for (drop_every, floor) in rates {
            let pair = simulated_pair(&format!("loss-{drop_every}"), Impairment::default()).await;
            wait_until_the_plane_is_carrying(&pair, u32::MAX - 1, SIZE, Duration::from_secs(20))
                .await;
            pair.path.set_drop_every(drop_every);

            let (_, seen) = burst_and_collect(&pair, SENT, SIZE, Duration::from_secs(10)).await;
            assert!(
                pair.path.dropped() > 0,
                "the path dropped nothing although it was told to drop one packet in {drop_every}"
            );
            assert!(
                seen.len() < SENT as usize,
                "all {SENT} application datagrams arrived although the path dropped one packet in {drop_every}: the loss is not reaching the carrier"
            );
            let percent = seen.len() * 100 / SENT as usize;
            if let Some(floor) = floor {
                assert!(
                    percent >= floor,
                    "only {percent}% of {SENT} datagrams survived a one-in-{drop_every} drop, below the {floor}% floor: loss is costing far more than the three dropping legs explain"
                );
            }
            let received = pair.serve.received.load(Ordering::Relaxed);
            let forwarded = pair.serve.forwarded.load(Ordering::Relaxed);
            assert!(
                forwarded > 0 && received >= forwarded,
                "the serving plane read {received} datagrams and forwarded {forwarded}: it cannot forward more than it read"
            );
            println!(
                "UDP_SIM_LOSS drop_every={drop_every} sent={SENT} delivered={} percent={percent} path_dropped={} path_forwarded={}",
                seen.len(),
                pair.path.dropped(),
                pair.path.forwarded()
            );
            // The path stops dropping: the same flow must carry again without a new session. A
            // carrier that gives up on loss would leave this silent.
            pair.path.set_drop_every(0);
            let probe = loss_payload(9_000 + drop_every as u32, SIZE);
            assert!(
                echo_once(&pair, &probe, 40, Duration::from_millis(250))
                    .await
                    .is_some(),
                "the flow never carried again after a one-in-{drop_every} path stopped dropping: loss leaves the session wedged instead of recovering"
            );
            assert_eq!(
                pair.peers.lock().expect("peers").len(),
                1,
                "a second peer appeared after loss cleared: the plane re-established the session instead of recovering it"
            );
            pair.stop().await;
        }
    }

    /// **SIMULATED.** Reordering: the path spreads each packet's delivery over 0..=25 ms, derived from
    /// the packet index, so a fast sender's datagrams overtake each other. Every datagram must still
    /// arrive exactly once with its boundary intact, and the test fails if the path never actually
    /// reordered anything — otherwise it would prove nothing about unordered delivery. Loopback
    /// simulation, not path evidence and not LAB acceptance.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_reordering_delivers_every_datagram_exactly_once() {
        const SENT: u32 = 120;
        const SIZE: usize = 96;
        let pair = simulated_pair(
            "reorder",
            Impairment {
                jitter_millis: 25,
                ..Default::default()
            },
        )
        .await;
        wait_until_the_plane_is_carrying(&pair, u32::MAX - 2, SIZE, Duration::from_secs(20)).await;

        let (order, seen) = burst_and_collect(&pair, SENT, SIZE, Duration::from_secs(10)).await;
        let reordered = order.windows(2).any(|pair| pair[1] < pair[0]);
        assert!(
            reordered,
            "the jittered path delivered {} datagrams in strict order, so reordering was never exercised and this test would prove nothing",
            order.len()
        );
        println!(
            "UDP_SIM_REORDER sent={SENT} delivered={} reordered={reordered} path_forwarded={}",
            seen.len(),
            pair.path.forwarded()
        );
        assert_eq!(
            pair.serve.dropped_malformed.load(Ordering::Relaxed),
            0,
            "the serving plane rejected datagrams as malformed after they were only reordered: reordering must not corrupt a frame"
        );
        // Reordering costs some delivery, and that is the plane's documented contract rather than a
        // defect: QUIC discards a packet whose number falls far enough below the largest it has seen,
        // which a 25 ms spread does to a 1 ms burst, and an unreliable plane never retransmits a
        // datagram to make up the difference. The floor only fails a collapse.
        assert!(
            seen.len() * 2 >= SENT as usize,
            "only {} of {SENT} datagrams arrived over a path that only reorders (no drops, no duplicates): the flow collapsed instead of absorbing unordered delivery",
            seen.len()
        );
        pair.stop().await;
    }

    /// **SIMULATED.** Duplicate delivery: the path sends one packet in three twice, which is what a
    /// network that re-delivers a packet does. The plane must not surface the second copy to the
    /// application — `burst_and_collect` fails on any sequence that arrives twice — and the path's own
    /// counter proves the duplicates were really injected, so a pass cannot come from a path that
    /// duplicated nothing. Loopback simulation, not path evidence and not LAB acceptance.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_duplicate_delivery_never_reaches_the_application_twice() {
        const SENT: u32 = 120;
        const SIZE: usize = 96;
        let pair = simulated_pair(
            "duplicate",
            Impairment {
                duplicate_every: 3,
                ..Default::default()
            },
        )
        .await;
        wait_until_the_plane_is_carrying(&pair, u32::MAX - 3, SIZE, Duration::from_secs(20)).await;

        let (_, seen) = burst_and_collect(&pair, SENT, SIZE, Duration::from_secs(10)).await;
        println!(
            "UDP_SIM_DUP sent={SENT} delivered={} path_duplicated={} path_forwarded={}",
            seen.len(),
            pair.path.duplicated(),
            pair.path.forwarded()
        );
        assert!(
            pair.path.duplicated() > 0,
            "the path duplicated no packet, so nothing was tested: the plane was never handed the re-delivery this case is about"
        );
        assert!(
            !seen.is_empty(),
            "no datagram arrived over a path that only duplicates and never drops"
        );
        assert!(
            seen.len() <= SENT as usize,
            "{} application datagrams arrived although {SENT} were sent, each at most once: the extra datagrams are the path's duplicates reaching the application",
            seen.len()
        );
        pair.stop().await;
    }

    /// **SIMULATED.** A path that goes away and comes back: six outage cycles, each carrying ten
    /// datagrams into a black hole and then requiring the same flow to work again. The plane must
    /// recover the session without opening a second one (the target must still see exactly one peer),
    /// and repeated cycles must not leak descriptors or tasks. Loopback simulation: a black hole in a
    /// userspace relay, not a real outage, not path evidence and not LAB acceptance.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_outage_recovery_keeps_the_session_and_resources_bounded() {
        const CYCLES: u32 = 6;
        const LOST: u32 = 10;
        const SIZE: usize = 96;
        let pair = simulated_pair("outage", Impairment::default()).await;
        wait_until_the_plane_is_carrying(&pair, u32::MAX - 4, SIZE, Duration::from_secs(20)).await;
        let baseline_fds = open_fds();
        let baseline_tasks = live_tasks();

        for cycle in 0..CYCLES {
            pair.path.blackhole(true);
            for sequence in 0..LOST {
                pair.client
                    .send(&loss_payload(1_000 + cycle * 100 + sequence, SIZE))
                    .await
                    .expect("send into the outage");
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
            pair.path.blackhole(false);

            let payload = loss_payload(9_000 + cycle, SIZE);
            assert!(
                echo_once(&pair, &payload, 40, Duration::from_millis(250))
                    .await
                    .is_some(),
                "the flow never recovered after outage cycle {cycle}: a transient path failure must not end the session or stall it"
            );
        }

        assert_eq!(
            pair.peers.lock().expect("peers").len(),
            1,
            "the target saw a second peer after the outages: the plane re-established the session instead of recovering it"
        );
        let (_, seen) = burst_and_collect(&pair, 20, SIZE, Duration::from_secs(10)).await;
        assert!(
            seen.len() * 10 >= 20 * 9,
            "only {} of 20 datagrams arrived after the outage cycles: the recovered flow is not carrying reliably",
            seen.len()
        );
        let fds = open_fds();
        let tasks = live_tasks();
        println!(
            "UDP_SIM_OUTAGE cycles={CYCLES} lost_per_cycle={LOST} recovered={CYCLES} delivered_after={} fds={baseline_fds}->{fds} tasks={baseline_tasks}->{tasks} peers={}",
            seen.len(),
            pair.peers.lock().expect("peers").len()
        );
        assert!(
            fds <= baseline_fds + 8,
            "file descriptors grew from {baseline_fds} to {fds} across {CYCLES} outage cycles: the recovery path leaks"
        );
        assert!(
            tasks <= baseline_tasks + 8,
            "tasks grew from {baseline_tasks} to {tasks} across {CYCLES} outage cycles: the recovery path leaks spawned work"
        );
        pair.stop().await;
    }

    /// **SIMULATED.** The Reverse topology — the public node serves the session and the service node
    /// forwards towards it — under loss, jitter and duplicate delivery at once, with a real
    /// multi-packet workload. What is asserted is the plane's contract on that topology (survivors
    /// byte-exact and never duplicated, one flow, the loss really reaching the carrier) and that the
    /// declared direction is the one both sides negotiated; the direction itself is enforced by the
    /// hello check pinned in `simulated_reverse_direction_mismatch_is_refused`. This is loopback
    /// simulation of the reverse *topology* — the datagram plane still opens its session from the
    /// forwarding side, because a reverse-dialed datagram path is not implemented (#244).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_reverse_topology_carries_datagrams_under_loss_jitter_and_duplicates() {
        const SENT: u32 = 120;
        const SIZE: usize = 96;
        let pair = simulated_pair_with(
            "reverse-adverse",
            Impairment {
                drop_every: 4,
                jitter_millis: 12,
                duplicate_every: 3,
                ..Default::default()
            },
            PairOptions {
                reverse: true,
                ..Default::default()
            },
        )
        .await;
        wait_until_the_plane_is_carrying(&pair, u32::MAX - 6, SIZE, Duration::from_secs(20)).await;

        let (order, seen) = burst_and_collect(&pair, SENT, SIZE, Duration::from_secs(10)).await;
        println!(
            "UDP_SIM_REVERSE reverse={} sent={SENT} delivered={} reordered={} path_dropped={} path_duplicated={} peers={}",
            pair.reverse,
            seen.len(),
            order.windows(2).any(|pair| pair[1] < pair[0]),
            pair.path.dropped(),
            pair.path.duplicated(),
            pair.peers.lock().expect("peers").len()
        );
        assert!(
            pair.reverse,
            "this case must run the reverse topology, not the direct one"
        );
        assert!(
            pair.path.dropped() > 0 && pair.path.duplicated() > 0,
            "the path neither dropped nor duplicated anything, so the adverse path was not exercised"
        );
        assert!(
            !seen.is_empty(),
            "reverse topology carried no datagram at all under loss, jitter and duplicates: the session or the flow is not surviving the impaired path"
        );
        assert!(
            seen.len() <= SENT as usize,
            "{} datagrams arrived for {SENT} sent, each at most once: the reverse path duplicated to the application",
            seen.len()
        );
        assert_eq!(
            pair.peers.lock().expect("peers").len(),
            1,
            "a reverse session opened more than one flow towards its target"
        );
        pair.stop().await;
    }

    /// **SIMULATED.** The declared direction is enforced, not decorative: the serving plane is
    /// configured Reverse and the forwarding plane declares Direct, so the hello disagrees with the
    /// plan and no session may be authorized. Nothing may reach the serving plane and the target must
    /// never see a peer — a plane that ignored the direction flag would carry traffic here.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_reverse_direction_mismatch_is_refused() {
        const SIZE: usize = 96;
        let pair = simulated_pair_with(
            "reverse-mismatch",
            Impairment::default(),
            PairOptions {
                reverse: true,
                forward_reverse: Some(false),
                ..Default::default()
            },
        )
        .await;

        let payload = loss_payload(11, SIZE);
        let mut buffer = vec![0_u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            pair.client.send(&payload).await.expect("send");
            match tokio::time::timeout(Duration::from_millis(150), pair.client.recv(&mut buffer))
                .await
            {
                Ok(Ok(read)) => panic!(
                    "a {read}-byte datagram was carried although the forwarding plane declared the opposite direction: the hello's direction is not enforced"
                ),
                Ok(Err(error)) => panic!("client recv failed: {error}"),
                Err(_) => {}
            }
        }

        assert_eq!(
            pair.serve.received.load(Ordering::Relaxed),
            0,
            "the serving plane read datagrams from a hello whose direction it must refuse"
        );
        assert!(
            pair.peers.lock().expect("peers").is_empty(),
            "the target saw a peer behind a direction mismatch: a session was authorized that must have been refused"
        );
        pair.stop().await;
    }

    /// **SIMULATED.** Recovery across the flow idle window: traffic, then silence longer than the
    /// configured window, then traffic again. The flow must be torn down on both planes and a new one
    /// opened — the target sees a second peer, which is what proves the expiry path really ran — and
    /// the session must keep carrying afterwards instead of wedging on a half-closed flow. The window
    /// is injected (500 ms) rather than any product timeout being widened.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_flow_idle_boundary_tears_down_and_reopens_the_flow() {
        const IDLE: Duration = Duration::from_millis(500);
        const SIZE: usize = 96;
        let pair = simulated_pair_with(
            "idle-boundary",
            Impairment::default(),
            PairOptions {
                flow_idle: Some(IDLE),
                ..Default::default()
            },
        )
        .await;

        assert!(
            echo_once(
                &pair,
                &loss_payload(1, SIZE),
                20,
                Duration::from_millis(250)
            )
            .await
            .is_some(),
            "the flow must carry before the idle window is reached"
        );
        assert_eq!(
            pair.peers.lock().expect("peers").len(),
            1,
            "one flow must mean one peer before the idle window"
        );

        tokio::time::sleep(IDLE * 3).await;

        assert!(
            echo_once(
                &pair,
                &loss_payload(2, SIZE),
                40,
                Duration::from_millis(250)
            )
            .await
            .is_some(),
            "traffic after an outage longer than the flow idle window was never carried: the flow expired and nothing re-opened it"
        );
        let peers = pair.peers.lock().expect("peers").len();
        println!(
            "UDP_SIM_IDLE idle_ms={} peers_after={peers} path_forwarded={}",
            IDLE.as_millis(),
            pair.path.forwarded()
        );
        assert_eq!(
            peers, 2,
            "the target still sees {peers} peer(s) across the idle window: the flow was reused instead of being torn down and re-opened, so expiry was never exercised"
        );
        assert!(
            echo_once(
                &pair,
                &loss_payload(3, SIZE),
                20,
                Duration::from_millis(250)
            )
            .await
            .is_some(),
            "the re-opened flow did not stay usable: recovery half-worked"
        );
        pair.stop().await;
    }

    /// **SIMULATED.** A revoked client certificate is refused when the datagram plane builds its
    /// verifier, and the same CA with a CRL that revokes nothing still carries — so the refusal comes
    /// from the CRL and not from a broken chain. This is the "re-established session must fail closed"
    /// case: a plane that is (re)started after a revocation cannot resume on the revoked credential.
    /// The boundary is real and recorded: this plane reads its CRL when it starts and has no live
    /// reload, so an already-running session keeps its old verifier until the plane restarts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_revoked_client_certificate_is_refused_by_the_datagram_plane() {
        const SIZE: usize = 96;
        let dir = std::env::temp_dir().join(format!("baft-udp-pki-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("pki root");
        let mut pki = test_pki(&dir);

        // Control: identical leaves and CA, CRL revoking nothing.
        let accepted = simulated_pair_with(
            "pki-clean",
            Impairment::default(),
            PairOptions {
                pki: Some(&pki),
                ..Default::default()
            },
        )
        .await;
        assert!(
            echo_once(
                &accepted,
                &loss_payload(1, SIZE),
                20,
                Duration::from_millis(250)
            )
            .await
            .is_some(),
            "a leaf the CRL does not revoke must be carried: the CA wiring itself is wrong"
        );
        accepted.stop().await;

        // Only the CRL changes: it now lists the entry leaf's serial.
        pki.serve_crl = Some(pki.revoked_crl.clone());
        let refused = simulated_pair_with(
            "pki-revoked",
            Impairment::default(),
            PairOptions {
                pki: Some(&pki),
                ..Default::default()
            },
        )
        .await;

        let payload = loss_payload(2, SIZE);
        let mut buffer = vec![0_u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            refused.client.send(&payload).await.expect("send");
            match tokio::time::timeout(Duration::from_millis(150), refused.client.recv(&mut buffer))
                .await
            {
                Ok(Ok(read)) => panic!(
                    "a {read}-byte datagram was carried for a client certificate the CRL revokes: the plane resumed on stale credentials"
                ),
                Ok(Err(error)) => panic!("client recv failed: {error}"),
                Err(_) => {}
            }
        }

        println!(
            "UDP_SIM_REVOKED clean_crl={} revoked_crl={} refused_received={}",
            pki.clean_crl.display(),
            pki.revoked_crl.display(),
            refused.serve.received.load(Ordering::Relaxed)
        );
        assert_eq!(
            refused.serve.received.load(Ordering::Relaxed),
            0,
            "the serving plane read datagrams from a revoked client certificate"
        );
        assert!(
            refused.peers.lock().expect("peers").is_empty(),
            "the target saw a peer behind a revoked client certificate"
        );
        refused.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **SIMULATED.** A CRL pushed onto a *running* datagram plane, exactly as
    /// `push-crl.sh --no-restart` does it: the serving plane follows its CRL file, so the revocation
    /// applies to the next handshake without restarting the unit, while the session established
    /// before the push keeps carrying — the same horizon the TCP carrier documents (S8). Both halves
    /// are asserted, because either one alone would be a weaker claim: the flow that was live through
    /// the push still echoes byte-exact with one peer, and a *second* forwarding plane presenting the
    /// now-revoked leaf never establishes, with the serving plane reading none of its datagrams.
    /// Loopback simulation on one host; no LAB, no path measurement.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_crl_pushed_under_a_live_flow_applies_to_new_handshakes_without_a_restart() {
        const SIZE: usize = 96;
        let dir = std::env::temp_dir().join(format!("baft-udp-pki-live-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("pki root");
        let mut pki = test_pki(&dir);
        assert_eq!(
            pki.serve_crl.as_deref(),
            Some(pki.clean_crl.as_path()),
            "this test measures the serving plane's configured CRL, not a spare one"
        );
        // The forwarding half reads its own copy of the clean list, so replacing or corrupting the
        // serving plane's file cannot make the client refuse locally: each half's answer is
        // attributable to that half, which is what makes the two assertions below mean anything.
        let client_crl = dir.join("client.crl");
        std::fs::copy(&pki.clean_crl, &client_crl).expect("copy the client CRL");
        pki.forward_crl = Some(client_crl);

        let pair = simulated_pair_with(
            "pki-live",
            Impairment::default(),
            PairOptions {
                pki: Some(&pki),
                ..Default::default()
            },
        )
        .await;
        assert!(
            echo_once(
                &pair,
                &loss_payload(11, SIZE),
                40,
                Duration::from_millis(250)
            )
            .await
            .is_some(),
            "a leaf the CRL does not revoke must be carried before the push"
        );

        // Fail closed first, while the list in force still accepts this leaf: material that changed
        // but does not load must stop new handshakes outright, not fall back to the list the plane
        // was started with (the TCP carrier refuses on the same condition). A plane that kept the
        // stale list would carry the fresh plane below, so this case discriminates.
        std::fs::write(&pki.clean_crl, b"not a crl").expect("corrupt the CRL file in place");
        tokio::time::sleep(Duration::from_millis(800)).await;
        let before_broken = pair.serve.received.load(Ordering::Relaxed);
        let (broken_shutdown, broken_task, broken_client) =
            fresh_forward_plane(&pki, pair.path.address).await;
        assert!(
            datagram_that_came_back(
                &broken_client,
                &loss_payload(14, SIZE),
                Duration::from_secs(5)
            )
            .await
            .is_none(),
            "a plane with an unreadable CRL carried a fresh handshake: changed material that does not load must fail closed"
        );
        assert_eq!(
            pair.serve.received.load(Ordering::Relaxed),
            before_broken,
            "the serving plane read datagrams from a fresh handshake while its CRL was unreadable"
        );
        println!("UDP_SIM_REVOKED_PUSH_LIVE broken_crl_refused_new_handshake=1");
        broken_shutdown.send(true).ok();
        let _ = tokio::time::timeout(Duration::from_secs(10), broken_task).await;

        // Put the list back, as an operator would on a corrected push. The plane must recover for new
        // handshakes without a restart, and accepting them here is the control that makes the refusal
        // after the revocation attributable to the revocation rather than to the corruption above.
        let clean = pki.forward_crl.clone().expect("the clean list copy");
        std::fs::copy(&clean, &pki.clean_crl).expect("restore the clean CRL");
        let (healed_shutdown, healed_task, healed_client) =
            fresh_forward_plane(&pki, pair.path.address).await;
        assert!(
            echo_once_client(
                &healed_client,
                &loss_payload(15, SIZE),
                Duration::from_secs(15)
            )
            .await,
            "the plane did not accept new handshakes after the CRL file was corrected: a good push must not need a restart either"
        );
        println!("UDP_SIM_REVOKED_PUSH_LIVE restored_crl_carried_new_handshake=1");
        healed_shutdown.send(true).ok();
        let _ = tokio::time::timeout(Duration::from_secs(10), healed_task).await;

        // The count the push must leave alone: recorded before it, compared after the reload has
        // actually been applied, so the assertion is about the push and not about timing.
        let peers_before = pair.peers.lock().expect("peers").len();

        // What `push-crl.sh` does to a running node: replace the CRL file in place.
        std::fs::copy(&pki.revoked_crl, &pki.clean_crl).expect("push the revoked CRL");
        let pushed = std::fs::read_to_string(&pki.clean_crl).expect("read the pushed CRL");
        assert!(
            pushed.contains("BEGIN X509 CRL"),
            "the pushed file is not a CRL"
        );

        // The plane applies a replaced file within one reload tick (250 ms); let the tick happen, so
        // the echo below is measured against the plane that has already rebuilt its verifier, and the
        // handshake question further down is not one racing the tick. Nothing else is touched.
        tokio::time::sleep(Duration::from_millis(1_000)).await;

        assert!(
            echo_once(
                &pair,
                &loss_payload(12, SIZE),
                60,
                Duration::from_millis(250)
            )
            .await
            .is_some(),
            "the running plane's flow stopped carrying after a CRL push and its reload tick: an established session is not re-evaluated, so this is the documented horizon, not a failure"
        );
        let peers = pair.peers.lock().expect("peers").len();
        println!(
            "UDP_SIM_REVOKED_LIVE pushed=1 carried_after_push=1 peers={peers} peers_before={peers_before}"
        );
        assert_eq!(
            peers, peers_before,
            "a CRL push (and its reload tick) replaced or duplicated the peers already carrying"
        );

        // A *second* forwarding plane presenting the leaf the pushed CRL revokes, against the same
        // still-running serving plane: nothing here restarts or reconfigures it, only the CRL file
        // changed. It must never establish.
        let before = pair.serve.received.load(Ordering::Relaxed);
        let (late_shutdown, late_task, late_client) =
            fresh_forward_plane(&pki, pair.path.address).await;
        assert!(
            datagram_that_came_back(
                &late_client,
                &loss_payload(13, SIZE),
                Duration::from_secs(10)
            )
            .await
            .is_none(),
            "a plane whose CRL revokes this leaf carried a datagram for a fresh handshake after the push, without a restart"
        );
        println!(
            "UDP_SIM_REVOKED_PUSH_LIVE refused_new_handshake=1 received_before={before} received_after={} peers={}",
            pair.serve.received.load(Ordering::Relaxed),
            pair.peers.lock().expect("peers").len()
        );
        assert_eq!(
            pair.serve.received.load(Ordering::Relaxed),
            before,
            "the serving plane read datagrams from a revoked leaf on a fresh handshake after the CRL push: the pushed CRL never reached this plane"
        );
        assert_eq!(
            pair.peers.lock().expect("peers").len(),
            peers,
            "a refused fresh handshake reached the target as a second peer"
        );
        late_shutdown.send(true).ok();
        let _ = tokio::time::timeout(Duration::from_secs(10), late_task).await;
        pair.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **SIMULATED.** The forwarding half's own fail-closed path, which until now was the one
    /// branch of the reload change that no test had ever executed: a plane whose CRL file changes to
    /// something that does not load must **not dial** — no session, no peer at the target, nothing
    /// counted as carried — and must dial again once the file is corrected, without either plane
    /// restarting. The two planes keep separate CRL files here on purpose (as in the live-push case),
    /// so a refusal is attributable to the forwarding half and not to the serving plane.
    /// Loopback simulation on one host; no LAB, no path measurement.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_forwarding_half_refuses_to_dial_while_its_crl_does_not_load() {
        const SIZE: usize = 96;
        let dir = std::env::temp_dir().join(format!("baft-udp-forward-pki-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("pki root");
        let mut pki = test_pki(&dir);
        // The forwarding half gets its own copy of the list: the serving plane keeps reading the
        // file this test is about to corrupt, and must stay healthy throughout.
        let client_crl = dir.join("client.crl");
        std::fs::copy(&pki.clean_crl, &client_crl).expect("copy the client CRL");
        pki.forward_crl = Some(client_crl.clone());

        let pair = simulated_pair_with(
            "forward-pki",
            Impairment::default(),
            PairOptions {
                pki: Some(&pki),
                ..Default::default()
            },
        )
        .await;

        // Break the forwarding half's file before it has ever dialed: the plane starts with material
        // that loaded, and the change lands before the datagram that would establish its session.
        std::fs::write(&client_crl, b"not a crl").expect("corrupt the forwarding half's CRL");
        assert!(
            datagram_that_came_back(
                &pair.client,
                &loss_payload(21, SIZE),
                Duration::from_secs(3)
            )
            .await
            .is_none(),
            "the forwarding half dialed with material it could not read: changed PKI that does not load must refuse the dial, not fall back to the list it started with"
        );
        assert_eq!(
            pair.serve.received.load(Ordering::Relaxed),
            0,
            "the serving plane read datagrams from a forwarding half whose own CRL did not load"
        );
        assert!(
            pair.peers.lock().expect("peers").is_empty(),
            "the target saw a peer reached by a forwarding half whose own CRL did not load"
        );

        // Correct the file, as an operator would: the same process must dial again, with no restart
        // of either plane. This is the control that makes the refusal above attributable to the
        // material rather than to a plane that gave up for good.
        std::fs::copy(&pki.clean_crl, &client_crl).expect("restore the forwarding half's CRL");
        assert!(
            echo_once(
                &pair,
                &loss_payload(22, SIZE),
                60,
                Duration::from_millis(250)
            )
            .await
            .is_some(),
            "the forwarding half never dialed again after its CRL was corrected: a good file must not need a restart either"
        );
        println!(
            "UDP_SIM_FORWARD_PKI refused_to_dial=1 received_while_refused=0 peers_while_refused=0 recovered_without_restart=1 peers={}",
            pair.peers.lock().expect("peers").len()
        );
        pair.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A forwarding plane whose CRL cannot be read at start must not start at all — the counterpart
    /// of the dial refusal above, on the same half. It is asserted from outside the process boundary
    /// the product cares about: `forward` returns an error naming the revocation list, and the
    /// listener address it bound is free again, so nothing is left half-running on unreadable
    /// material.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn forward_refuses_to_start_while_its_crl_does_not_load() {
        let dir = std::env::temp_dir().join(format!("baft-udp-start-pki-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("pki root");
        let pki = test_pki(&dir);
        let broken_crl = dir.join("broken.crl");
        std::fs::write(&broken_crl, b"not a crl").expect("write an unreadable CRL");

        let listen = free_udp_address();
        let (_shutdown, shutdown_rx) = watch::channel(false);
        let error = forward(ForwardParams {
            listen,
            remote: free_udp_address(),
            server_name: "localhost".into(),
            tunnel_id: "start-pki".into(),
            peer_id: "exit".into(),
            local_id: "entry".into(),
            reverse: false,
            protocol_version: 2,
            peer_fingerprint: pki.exit_pin.clone(),
            cert: pki.entry_cert.clone(),
            key: pki.entry_key.clone(),
            ca: pki.ca.clone(),
            crl: Some(broken_crl.clone()),
            flow_idle: FLOW_IDLE,
            shutdown: shutdown_rx,
        })
        .await
        .expect_err("a forwarding plane started on a CRL that does not load");
        let message = format!("{error:#}");
        assert!(
            message.contains("revocation list"),
            "the refusal does not name the revocation list it could not read: {message}"
        );
        tokio::net::UdpSocket::bind(listen)
            .await
            .expect("a refused forwarding plane left its listener bound");
        println!("UDP_SIM_FORWARD_PKI start_refused=1 listener_released=1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A CRL file may carry one list per CA (an operator rotating a CA concatenates them), and that
    /// stays supported. Two lists from the **same** issuer must not be: the verifier keeps one list
    /// per issuer, so the other is dropped silently, and a bundle of [unrevoked, revoked] would look
    /// applied while the revocation was ignored. `scripts/pki/apply-crl.sh` already refuses that
    /// shape; this asserts the runtime does too, at the plane's own boundary, instead of honouring
    /// whichever list the verifier happened to keep. Loopback simulation; no LAB.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_bundle_with_two_lists_from_one_issuer_is_refused_instead_of_silently_honouring_one()
    {
        let dir = std::env::temp_dir().join(format!("baft-udp-bundle-{}", process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("pki root");
        let pki = test_pki(&dir);
        let clean = std::fs::read_to_string(&pki.clean_crl).expect("read the clean list");
        let revoked = std::fs::read_to_string(&pki.revoked_crl).expect("read the revoked list");
        let bundle = dir.join("bundle.crl");

        // Either order: the refusal may not depend on which list came first, because an operator
        // appending rather than prepending is exactly the case that used to lose the revocation.
        for (tag, order) in [
            ("clean-first", format!("{clean}{revoked}")),
            ("revoked-first", format!("{revoked}{clean}")),
        ] {
            std::fs::write(&bundle, &order).expect("write the bundle");
            let (_shutdown, shutdown_rx) = watch::channel(false);
            let listen = free_udp_address();
            let error = serve(ServeParams {
                listen,
                target: free_udp_address(),
                tunnel_id: "bundle".into(),
                local_id: "exit".into(),
                peer_id: "entry".into(),
                reverse: false,
                protocol_version: 2,
                peer_fingerprint: pki.entry_pin.clone(),
                cert: pki.exit_cert.clone(),
                key: pki.exit_key.clone(),
                ca: pki.ca.clone(),
                crl: Some(bundle.clone()),
                flow_idle: FLOW_IDLE,
                shutdown: shutdown_rx,
            })
            .await
            .expect_err(
                "a plane started on a bundle with two CRLs from one issuer, so one of the lists was silently dropped",
            );
            let message = format!("{error:#}");
            assert!(
                message.contains("two CRLs from the same issuer")
                    && message.contains("apply-crl.sh"),
                "the refusal does not say what is wrong or what to do about it ({tag}): {message}"
            );
            tokio::net::UdpSocket::bind(listen)
                .await
                .expect("a refused plane left its listener bound");
            println!("UDP_SIM_CRL_BUNDLE {tag}=refused");
        }

        // The supported shape: one list per issuer. A second CA's list is not this leaf's issuer, so
        // it must not be mistaken for a duplicate — an operator rotating a CA keeps exactly this.
        let second = dir.join("second-ca.crl");
        {
            use rcgen::{
                BasicConstraints, CertificateParams, CertificateRevocationListParams, DnType, IsCa,
                Issuer, KeyIdMethod, KeyPair, KeyUsagePurpose, SerialNumber,
            };
            let mut params = CertificateParams::new(Vec::<String>::new()).expect("ca params");
            params
                .distinguished_name
                .push(DnType::CommonName, "baft-udp-test-ca-two");
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
            let key = KeyPair::generate().expect("ca key");
            let issuer = Issuer::new(params, key);
            let now = rcgen::date_time_ymd(2026, 1, 1);
            let list = CertificateRevocationListParams {
                this_update: now,
                next_update: rcgen::date_time_ymd(2099, 1, 1),
                crl_number: SerialNumber::from(9u64),
                issuing_distribution_point: None,
                revoked_certs: Vec::new(),
                key_identifier_method: KeyIdMethod::Sha256,
            }
            .signed_by(&issuer)
            .expect("signed second crl");
            std::fs::write(&second, list.pem().expect("crl pem")).expect("write second crl");
        }
        let second_text = std::fs::read_to_string(&second).expect("read the second list");
        std::fs::write(&bundle, format!("{clean}{second_text}")).expect("write the mixed bundle");
        assert_eq!(
            crate::tls::revocation_lists(&bundle)
                .expect("a bundle with one list per issuer must still load")
                .len(),
            2,
            "a bundle of two different issuers was not read as two lists"
        );
        println!("UDP_SIM_CRL_BUNDLE two_issuers=accepted duplicate_issuer=refused");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **SIMULATED.** A path that cannot carry QUIC's 1200-byte minimum at all, from the first packet:
    /// the plane must fail closed. No session may be established (the target must never see a peer),
    /// no datagram may come back, and the path must show that it discarded the handshake — a plane
    /// that half-works here would report a flow the path cannot carry. Loopback simulation, not a
    /// measurement of any real path and not LAB acceptance.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_path_below_the_quic_minimum_fails_closed() {
        const SIZE: usize = 96;
        let pair = simulated_pair(
            "pmtu-closed",
            Impairment {
                max_packet: 1_000,
                ..Default::default()
            },
        )
        .await;

        let payload = loss_payload(7, SIZE);
        let mut buffer = vec![0_u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            pair.client.send(&payload).await.expect("send");
            match tokio::time::timeout(Duration::from_millis(100), pair.client.recv(&mut buffer))
                .await
            {
                Ok(Ok(read)) => panic!(
                    "a {read}-byte datagram came back over a path that cannot carry the 1200-byte QUIC minimum: the plane must fail closed, not carry a flow the path cannot support"
                ),
                Ok(Err(error)) => panic!("client recv failed: {error}"),
                Err(_) => {}
            }
        }

        assert!(
            pair.path.dropped() > 0,
            "the path discarded nothing, so the 1000-byte limit never met a packet: this case measured nothing"
        );
        assert!(
            pair.peers.lock().expect("peers").is_empty(),
            "the target saw a peer on a path that cannot carry the handshake: a flow was exposed that can never work"
        );
        assert_eq!(
            (
                pair.serve.received.load(Ordering::Relaxed),
                pair.serve.forwarded.load(Ordering::Relaxed)
            ),
            (0, 0),
            "the serving plane read and forwarded datagrams on a path that cannot carry QUIC's minimum packet: it established a session instead of failing closed"
        );
        pair.stop().await;
    }

    /// **SIMULATED.** A NAT rebind in the middle of a burst rather than at rest: the source port the
    /// serving plane sees changes while datagrams are still in flight. The plane must keep the one
    /// flow (the target still sees exactly one peer), and datagrams from both sides of the switch must
    /// arrive — a rebind that silently wedged the flow until something else re-established it would
    /// leave the second half missing. Loopback simulation, not path evidence and not LAB acceptance.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_nat_rebind_mid_burst_keeps_the_flow_carrying() {
        const SENT: u32 = 60;
        const SIZE: usize = 96;
        let pair = simulated_pair("rebind-live", Impairment::default()).await;
        wait_until_the_plane_is_carrying(&pair, u32::MAX - 5, SIZE, Duration::from_secs(20)).await;

        for sequence in 0..SENT {
            pair.client
                .send(&loss_payload(sequence, SIZE))
                .await
                .expect("send");
            if sequence == SENT / 2 {
                pair.path.rebind();
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let (_, seen) = collect_echoes(&pair, Duration::from_secs(10)).await;

        assert_eq!(
            pair.path.rebinds(),
            1,
            "the simulated path must rebind exactly once during the burst"
        );
        assert!(
            seen.keys().any(|&sequence| sequence < SENT / 2),
            "no datagram sent before the rebind arrived: the burst did not exercise a live switch"
        );
        assert!(
            seen.keys().any(|&sequence| sequence > SENT / 2),
            "no datagram sent after the rebind arrived: the flow stopped carrying when the source port changed mid-session"
        );
        println!(
            "UDP_SIM_REBIND sent={SENT} delivered={} rebinds={} peers={}",
            seen.len(),
            pair.path.rebinds(),
            pair.peers.lock().expect("peers").len()
        );
        assert!(
            seen.len() * 10 >= SENT as usize * 6,
            "only {} of {SENT} datagrams survived a rebind during the burst: a mapping refresh must not cost the flow most of its traffic",
            seen.len()
        );
        assert_eq!(
            pair.peers.lock().expect("peers").len(),
            1,
            "the target saw a second peer across a mid-burst rebind: the plane re-established the session instead of migrating it"
        );
        pair.stop().await;
    }

    /// **SIMULATED.** A NAT rebinding: the relay moves the source port the serving plane sees, which
    /// is what a NAT does when it refreshes a mapping, while the client socket and the entry side's
    /// path are unchanged. The plane must keep the one authenticated session and the one flow: the
    /// target must never see a second peer (a new flow socket would mean a new session) and the same
    /// client must keep receiving its echoes. Not LAB, not path evidence.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_nat_rebinding_keeps_the_authenticated_session_and_flow() {
        let pair = simulated_pair("rebind", Impairment::default()).await;
        // Establishment is observed, not assumed: the 5 s of wall clock this test used to allow was
        // the one place left in the file where a slow handshake could read as a lost flow, and 35
        // socket tests on four cores outlive any fixed budget (see
        // `wait_until_the_plane_is_carrying`). The mid-burst rebind test already waits this way.
        wait_until_the_plane_is_carrying(&pair, u32::MAX - 11, 96, Duration::from_secs(20)).await;

        pair.path.rebind();
        // The rebind is a condition to observe, not a fixed 50 ms sleep: under load that sleep
        // stretches, and a stretched idle window is what makes this test read as a lost flow.
        let rebound = Instant::now() + Duration::from_secs(20);
        while pair.path.rebinds() == 0 {
            assert!(
                Instant::now() < rebound,
                "the simulated path never rebound within 20 s"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(
            pair.path.rebinds(),
            1,
            "the simulated path must rebind once"
        );

        assert!(
            echo_once(&pair, b"after-rebind", 80, Duration::from_millis(250))
                .await
                .is_some(),
            "a NAT rebind must not end the authenticated session or its flow: the same client kept sending and never got its echo"
        );
        assert_eq!(
            pair.peers.lock().expect("peers").len(),
            1,
            "the target saw a second peer: a new flow socket means the session was re-established instead of migrated"
        );
        pair.stop().await;
    }

    /// **SIMULATED.** A path MTU below what the largest frame needs: after the session is up the
    /// relay is told to drop any datagram above 1200 bytes, and a datagram at the plane's ceiling
    /// (a 1181-byte payload in a 1200-byte frame becomes a larger UDP datagram once QUIC's header and
    /// AEAD tag are added) is black-holed. The plane must not truncate, fragment or convert it:
    /// nothing arrives at all, and a small datagram still works afterwards on the same session. That
    /// the ceiling datagram is dropped by a 1200-byte-limited path is itself the measurement: the
    /// frame is 1200 bytes, so the UDP datagram carrying it is strictly larger, and the plane never
    /// shrinks, truncates or splits it to fit. Not LAB, not a real-path MTU measurement.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn simulated_path_mtu_black_hole_never_truncates_and_small_datagrams_survive() {
        let pair = simulated_pair("pmtu", Impairment::default()).await;
        assert!(
            echo_once(&pair, &loss_payload(1, 64), 20, Duration::from_millis(250))
                .await
                .is_some(),
            "a small datagram must work before the path is limited"
        );

        pair.path.limit_packets_to(1200);
        // Drain replies already in flight so the black-hole check cannot mistake a stale echo for
        // the ceiling datagram's reply.
        let mut buffer = vec![0_u8; 4096];
        let drain = Instant::now() + Duration::from_millis(250);
        while Instant::now() < drain {
            let _ = tokio::time::timeout(Duration::from_millis(50), pair.client.recv(&mut buffer))
                .await;
        }

        pair.client
            .send(&loss_payload(2, MAX_PAYLOAD))
            .await
            .expect("send the ceiling datagram");
        let deadline = Instant::now() + Duration::from_millis(1_200);
        while Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(100), pair.client.recv(&mut buffer))
                .await
            {
                Ok(Ok(read)) => panic!(
                    "a {read}-byte datagram arrived over a path that cannot carry it: the plane must drop it whole, never truncate or fragment it"
                ),
                Ok(Err(error)) => panic!("client recv failed: {error}"),
                Err(_) => {}
            }
        }

        assert!(
            echo_once(&pair, &loss_payload(3, 64), 30, Duration::from_millis(250))
                .await
                .is_some(),
            "the session must survive a black-holed datagram: a small datagram afterwards must still be carried"
        );
        assert!(
            pair.path.dropped() > 0,
            "the simulated path must have dropped the datagram it could not carry"
        );
        pair.stop().await;
    }

    /// A target that streams a numbered reply every 50 ms to every peer it has heard from, the way
    /// an RTP source does. Returns its address, replies pushed, distinct peers seen and its task.
    async fn streaming_target() -> (
        SocketAddr,
        Arc<AtomicU64>,
        Arc<AtomicU64>,
        tokio::task::JoinHandle<()>,
    ) {
        let target = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind the streaming target");
        let address = target.local_addr().expect("target address");
        let pushed = Arc::new(AtomicU64::new(0));
        let peers_seen = Arc::new(AtomicU64::new(0));
        let pushed_by_task = pushed.clone();
        let peers_by_task = peers_seen.clone();
        let handle = tokio::spawn(async move {
            let mut buffer = vec![0_u8; 65_536];
            let mut peers: Vec<SocketAddr> = Vec::new();
            let mut ticker = tokio::time::interval(Duration::from_millis(50));
            loop {
                tokio::select! {
                    received = target.recv_from(&mut buffer) => {
                        let Ok((_, peer)) = received else { return };
                        if !peers.contains(&peer) {
                            peers.push(peer);
                            peers_by_task.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    _ = ticker.tick() => {
                        let tick = pushed_by_task.fetch_add(1, Ordering::Relaxed);
                        for peer in &peers {
                            let _ = target
                                .send_to(format!("tick {tick}").as_bytes(), *peer)
                                .await;
                        }
                    }
                }
            }
        });
        (address, pushed, peers_seen, handle)
    }

    /// A loopback port that is free right now; both planes in these tests bind `:0` internally.
    fn free_udp_address() -> SocketAddr {
        let probe = std::net::UdpSocket::bind("127.0.0.1:0").expect("probe bind");
        let address = probe.local_addr().expect("probe address");
        drop(probe);
        address
    }

    /// Writes a throwaway self-signed certificate and PKCS#8 key for `name`, and returns its DER.
    /// A self-signed certificate is its own trust anchor, so each side uses the other's file as
    /// its "CA" — the same chain-then-pin shape the product path uses with a real CA.
    fn self_signed(dir: &Path, name: &str) -> CertificateDer<'static> {
        let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
            .expect("generate certificate");
        let der = certified.cert.der().clone();
        std::fs::write(dir.join(format!("{name}.crt")), certified.cert.pem()).expect("write cert");
        std::fs::write(
            dir.join(format!("{name}.key")),
            certified.signing_key.serialize_pem(),
        )
        .expect("write key");
        der
    }
}
