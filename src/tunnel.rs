use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use crate::authorization::{PROTOCOL_V1, PROTOCOL_V3};
use crate::session_status::Stage;

use crate::{
    authorization::{ConnectionDirection, StreamCapability},
    engine::{BoxedSecureStream, NoiseEngine, NoiseSettings, StreamEngine, TlsEngine},
    handshake,
    policy_profile::PolicyProfile,
    tls,
};
use anyhow::{Context, Result, bail};
use futures::StreamExt;
use rand::{RngCore, rngs::OsRng};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{
        OwnedSemaphorePermit, Semaphore,
        mpsc::{self, Receiver},
        watch,
    },
    task::JoinSet,
    time::{sleep, timeout},
};
use tokio_yamux::{Config as YamuxConfig, Session};

pub(crate) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const MAX_SESSIONS: usize = 8;
/// Connections that have not finished authentication. Counted separately from
/// established sessions so unauthenticated sockets cannot evict a valid peer.
const MAX_PENDING_HANDSHAKES: usize = 32;
const MAX_PENDING_PER_IP: usize = 2;
/// A forwarded TCP stream with no data in a direction for this long is closed,
/// so stalled peers cannot hold stream slots forever.
pub(crate) const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(900);
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(200);
// Keep aggregate receive buffering bounded while allowing a 2 MiB payload
// to pass without depending on repeated window-update cycles over high-RTT links.
const MAX_STREAM_WINDOW_SIZE: u32 = 4 * 1024 * 1024;
pub(crate) const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
pub(crate) const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// Yamux ping cadence. Short enough that a stalled path always has unacknowledged data in
/// flight, so `engine::TCP_USER_TIMEOUT` can end a silently dead session quickly.
pub(crate) const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(20);
const STREAM_DRAIN_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a rotated-out session may keep serving its in-flight streams before it is closed.
const ROTATE_DRAIN_TIMEOUT: Duration = Duration::from_secs(120);
/// Retry spacing when dialing a replacement session fails (the old session keeps serving).
const ROTATE_RETRY: Duration = Duration::from_secs(15);
#[cfg(test)]
static ROTATIONS_COMPLETED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Reverse ingress: how long a user connection may wait for the service node's session before it is
/// closed. Bounded so users get a clean close instead of a silent hang while the service node is away.
const INGRESS_QUEUE_MAX_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(30)
};
/// Direct forward: how long a local connection may sit queued while no tunnel session is attached
/// before it is closed. The direct path had no bound at all: the connection was accepted, buffered
/// until the peer returned, and never closed — a client saw a successful TCP connect and then waited
/// forever. Same value and same contract as the reverse ingress bound above.
const FORWARD_QUEUE_MAX_WAIT: Duration = INGRESS_QUEUE_MAX_WAIT;

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("register SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

pub struct ServerOptions {
    pub listen: String,
    pub target: String,
    /// `Some(addr)`: reverse ingress (ADR-0021). The node still listens for the tunnel on
    /// `listen`, but it owns the user-facing listener `addr` and sends those connections to the
    /// dialing peer instead of dialing a `target` itself. `target` is then unused.
    pub ingress: Option<String>,
    pub local_id: String,
    pub peer_id: String,
    pub tunnel_id: String,
    pub direction: ConnectionDirection,
    pub peer_fingerprint: String,
    pub ca: PathBuf,
    pub crl: PathBuf,
    pub cert: PathBuf,
    pub key: PathBuf,
    /// `Some` selects the `noise-tcp` engine; the TLS fields are then unused.
    pub noise: Option<NoiseSettings>,
    pub max_streams: usize,
    /// ADR-0031: the tunnel's configured profile, absent when the config names none. Applied only
    /// when the `policy-pack` feature and `BAFT_TUNNEL_POLICY_PACK` both enable the pack.
    pub profile: Option<PolicyProfile>,
    /// ADR-0056: the tunnel's `policy.adaptive` opt-in. Inert unless the pack runs and a profile is
    /// configured.
    pub adaptive: bool,
}

pub struct ForwardOptions {
    pub listen: String,
    /// `Some(addr)`: reverse service node (ADR-0021). This node dials `remote` but does not open
    /// streams or bind `listen`: it accepts streams from the peer and relays them to `addr`.
    pub target: Option<String>,
    pub remote: String,
    pub server_name: String,
    pub local_id: String,
    pub peer_id: String,
    pub tunnel_id: String,
    pub direction: ConnectionDirection,
    pub peer_fingerprint: String,
    pub ca: PathBuf,
    pub crl: PathBuf,
    pub cert: PathBuf,
    pub key: PathBuf,
    /// `Some` selects the `noise-tcp` engine; the TLS fields are then unused.
    pub noise: Option<NoiseSettings>,
    pub max_streams: usize,
    /// ADR-0031: the tunnel's configured profile, absent when the config names none. Applied only
    /// when the `policy-pack` feature and `BAFT_TUNNEL_POLICY_PACK` both enable the pack.
    pub profile: Option<PolicyProfile>,
    /// ADR-0056: the tunnel's `policy.adaptive` opt-in. Inert unless the pack runs and a profile is
    /// configured.
    pub adaptive: bool,
    /// Alternate addresses of the SAME peer (same identity, same pinned fingerprint), in priority
    /// order after `remote` (ADR-0039). Empty keeps the single-link behaviour.
    pub backup_remotes: Vec<String>,
    /// ADR-0049: replace the session with a fresh one (make before break) after this age. `None`
    /// keeps one long-lived session. Direct forward dialer only.
    pub session_rotate: Option<Duration>,
}

#[cfg_attr(not(test), allow(dead_code))] // test and bench setups only; the relay uses the profile-aware form
pub(crate) fn yamux_config(max: usize) -> YamuxConfig {
    yamux_config_for(max, None)
}

/// The same, for a tunnel whose config names a profile (ADR-0031): when the pack is enabled the
/// profile's window replaces the switch's.
fn yamux_config_for(max: usize, profile: Option<PolicyProfile>) -> YamuxConfig {
    YamuxConfig {
        accept_backlog: max,
        enable_keepalive: true,
        keepalive_interval: KEEPALIVE_INTERVAL,
        connection_write_timeout: Duration::from_secs(10),
        max_stream_count: max,
        max_stream_window_size: stream_window(profile),
    }
}

/// Yamux per-stream window: the product's 4 MiB, or the pack's in-flight bound when the
/// `policy-pack` feature is compiled in and `BAFT_TUNNEL_POLICY_PACK` is set (ADR-0048 decision 4).
/// Feature off or switch unset is exactly today's value; a profile only applies while the switch is
/// on, and then supplies the ratified window (ADR-0031 decision 19).
fn stream_window(profile: Option<PolicyProfile>) -> u32 {
    #[cfg(feature = "policy-pack")]
    if let Some(policy) = crate::policy_relay::PolicyRelay::from_env_and_profile(profile) {
        return policy.stream_window;
    }
    let _ = profile;
    MAX_STREAM_WINDOW_SIZE
}

fn configured_control_server() -> Option<crate::control_socket::ControlServer> {
    match std::env::var_os("BAFT_TUNNEL_CONTROL_SOCKET") {
        Some(path) => match crate::control_socket::ControlServer::bind(PathBuf::from(path)) {
            Ok(server) => Some(server),
            Err(_) => {
                // The probe control plane is optional: a missing agent account or unsafe socket
                // path disables probes without taking down an otherwise healthy data plane.
                eprintln!("integrity probe control socket unavailable; data plane remains active");
                None
            }
        },
        None => None,
    }
}

fn socket(value: &str, name: &str) -> Result<SocketAddr> {
    value
        .parse()
        .with_context(|| format!("{name} must be an IP:port socket address"))
}

fn destination(value: &str) -> Result<SocketAddr> {
    let address = socket(value, "--target")?;
    if address.port() == 0 || address.ip().is_unspecified() || address.ip().is_multicast() {
        bail!("--target must be a specific unicast IP address with a non-zero port");
    }
    Ok(address)
}

/// Tracks one unauthenticated connection against the global and per-source
/// limits; the slot is released when the guard drops.
struct PendingGuard {
    _permit: tokio::sync::OwnedSemaphorePermit,
    per_ip: Arc<std::sync::Mutex<std::collections::HashMap<std::net::IpAddr, usize>>>,
    ip: std::net::IpAddr,
}

impl PendingGuard {
    fn try_new(
        pending: &Arc<Semaphore>,
        per_ip: &Arc<std::sync::Mutex<std::collections::HashMap<std::net::IpAddr, usize>>>,
        ip: std::net::IpAddr,
    ) -> Option<Self> {
        let ip = pending_source(ip);
        let permit = pending.clone().try_acquire_owned().ok()?;
        let mut map = per_ip.lock().unwrap_or_else(|e| e.into_inner());
        let count = map.entry(ip).or_insert(0);
        if *count >= MAX_PENDING_PER_IP {
            return None;
        }
        *count += 1;
        drop(map);
        Some(Self {
            _permit: permit,
            per_ip: per_ip.clone(),
            ip,
        })
    }
}

/// The per-source key for the unauthenticated limit: IPv4 (also IPv4-mapped IPv6) by address,
/// other IPv6 by /64, since one host or subscriber line usually holds a whole /64 (audit A-05).
fn pending_source(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip {
        std::net::IpAddr::V4(_) => ip,
        std::net::IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => std::net::IpAddr::V4(v4),
            None => std::net::IpAddr::V6(std::net::Ipv6Addr::from(
                u128::from(v6) & !((1u128 << 64) - 1),
            )),
        },
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        let mut map = self.per_ip.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = map.get_mut(&self.ip) {
            *count -= 1;
            if *count == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

async fn pump_with_idle_timeout<R, W>(
    mut reader: R,
    mut writer: W,
    idle: Duration,
    count: fn(usize),
) -> std::io::Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let read = timeout(idle, reader.read(&mut buffer))
            .await
            .map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "stream idle timeout")
            })??;
        if read == 0 {
            writer.shutdown().await?;
            return Ok(());
        }
        writer.write_all(&buffer[..read]).await?;
        count(read);
    }
}

/// Relay both directions until each side closes, failing a direction that is idle too long.
/// `peer` is the tunnel side (the multiplexed stream); `local` is the local socket. Relayed
/// payload bytes are counted per direction for the unit's traffic counters (ADR-0024).
pub(crate) async fn relay_with_idle_timeout<A, B>(
    peer: A,
    local: B,
    idle: Duration,
) -> std::io::Result<()>
where
    A: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    B: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    crate::session_status::stream_opened();
    let (a_read, a_write) = tokio::io::split(peer);
    let (b_read, b_write) = tokio::io::split(local);
    tokio::try_join!(
        pump_with_idle_timeout(a_read, b_write, idle, crate::session_status::add_from_peer),
        pump_with_idle_timeout(b_read, a_write, idle, crate::session_status::add_to_peer)
    )?;
    Ok(())
}

#[cfg(feature = "policy-pack")]
type PolicySessionHandle = std::sync::Arc<crate::policy_relay::PolicySession>;
/// Placeholder for the pack-off build: no session can be created, and `Arc` keeps the option
/// non-`Copy` so the two builds share the same plumbing.
#[cfg(not(feature = "policy-pack"))]
#[derive(Debug)]
struct PackDisabled;
#[cfg(not(feature = "policy-pack"))]
type PolicySessionHandle = std::sync::Arc<PackDisabled>;

/// The pack's per-session scheduler when `BAFT_TUNNEL_POLICY_PACK` enables it. `None` — feature
/// off, switch unset, or another switch value — is today's data path, byte for byte (ADR-0048).
/// A configured profile only chooses the numbers once the switch is on (ADR-0031 decision 19).
fn policy_session(profile: Option<PolicyProfile>, adaptive: bool) -> Option<PolicySessionHandle> {
    #[cfg(feature = "policy-pack")]
    {
        crate::policy_relay::PolicySession::from_env_and_profile(profile, adaptive)
    }
    #[cfg(not(feature = "policy-pack"))]
    {
        let _ = (profile, adaptive);
        None
    }
}

/// Name a relayed stream's failure so the unit can publish why a transfer did not complete. Purely
/// descriptive: the kind is never read as a link-health signal on its own.
fn stream_failure_kind(kind: std::io::ErrorKind) -> &'static str {
    use std::io::ErrorKind;
    match kind {
        ErrorKind::TimedOut => "idle_timeout",
        ErrorKind::ConnectionReset => "reset",
        ErrorKind::ConnectionAborted => "aborted",
        ErrorKind::BrokenPipe => "broken_pipe",
        ErrorKind::UnexpectedEof => "unexpected_eof",
        _ => "io_error",
    }
}

/// Relay a stream and record how it ended. A stream that ends in error did not complete, and the
/// bytes it moved before dying must not later be read as a working data path: the unit publishes
/// the failure, its kind and its time, and the agent stops calling the path healthy until a later
/// exchange completes (mission rule: a cut transfer is never Healthy).
async fn relay_stream<A, B>(
    peer: A,
    local: B,
    idle: Duration,
    policy: Option<&PolicySessionHandle>,
) -> std::io::Result<()>
where
    A: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    B: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let result = relay_stream_inner(peer, local, idle, policy).await;
    if let Err(error) = &result {
        crate::session_status::stream_failed(stream_failure_kind(error.kind()));
    }
    result
}

/// Relay a stream with the pack's scheduler when one was requested for this session, otherwise
/// exactly as before. The idle timeout, EOF shutdown and byte counters are the same in both paths.
async fn relay_stream_inner<A, B>(
    peer: A,
    local: B,
    idle: Duration,
    policy: Option<&PolicySessionHandle>,
) -> std::io::Result<()>
where
    A: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    B: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    #[cfg(feature = "policy-pack")]
    if let Some(policy) = policy {
        return crate::policy_relay::relay_with_policy(peer, local, idle, policy).await;
    }
    let _ = policy;
    relay_with_idle_timeout(peer, local, idle).await
}

fn next_backoff(current: Duration) -> Duration {
    current.saturating_mul(2).min(MAX_BACKOFF)
}

/// ADR-0039 clause 7: the peer rejecting our identity, or refusing authorization, will not fix
/// itself, so that link belongs at the backoff cap instead of being retried like a transient
/// refusal. Every other stage — TCP, secure channel, or an error that carries no stage — is a
/// network failure. The dial error already names its stage (`session_status::Stage`).
fn failure_kind(error: &anyhow::Error) -> crate::link_policy::FailureKind {
    use crate::link_policy::FailureKind;
    use crate::session_status::Stage;
    match error.downcast_ref::<Stage>() {
        Some(Stage::Identity) => FailureKind::IdentityMismatch,
        Some(Stage::Authorization) => FailureKind::Auth,
        Some(Stage::Tcp | Stage::SecureChannel) | None => FailureKind::Network,
    }
}

/// Ordered links of one tunnel (ADR-0039): `remote` first, then `backup_remotes`. Wraps the pure
/// `LinkPolicy`; failback is off (it would close a healthy session, and resume does not exist yet).
struct LinkSet {
    remotes: Vec<String>,
    policy: crate::link_policy::LinkPolicy,
    start: std::time::Instant,
    current: usize,
}

impl LinkSet {
    /// `None` when there are no backups, so the original single-link loop is untouched.
    fn new(options: &ForwardOptions) -> Option<Self> {
        if options.backup_remotes.is_empty() {
            return None;
        }
        let mut remotes = vec![options.remote.clone()];
        remotes.extend(options.backup_remotes.iter().cloned());
        let policy = crate::link_policy::LinkPolicy::new(
            crate::link_policy::PolicyConfig::default(),
            remotes.len(),
        )
        .ok()?;
        Some(Self {
            remotes,
            policy,
            start: std::time::Instant::now(),
            current: 0,
        })
    }

    fn remote(&self, link: usize) -> &str {
        &self.remotes[link]
    }

    /// `Ok(link)`: dial it now. `Err(wait)`: every link is penalized, wait that long.
    fn pick(&mut self) -> std::result::Result<usize, Duration> {
        use crate::link_policy::Decision;
        let now = self.start.elapsed();
        match self.policy.next(now) {
            Decision::Dial { link, probe, .. } => {
                self.policy.dial_started(link, probe, now);
                if link != self.current {
                    crate::session_status::link_switched();
                    eprintln!(
                        "tunnel link switched to link {link} of {}",
                        self.remotes.len()
                    );
                }
                self.current = link;
                Ok(link)
            }
            Decision::Wait { until, .. } => Err(until.saturating_sub(now)),
            // An attempt is already in flight (a spurious wake interrupted it): retry that link.
            Decision::Stay | Decision::Switch { .. } => Ok(self.current),
        }
    }

    fn up(&mut self) {
        self.established(self.start.elapsed());
    }

    /// A session is serving on `self.current`. A replacement session (ADR-0049) counts here too:
    /// it is a new session, so its own age is what `session_lost` scores against `stable_after`.
    /// Inheriting the replaced session's uptime would wipe the link's failure history and skip its
    /// backoff whenever a replacement dies young.
    fn established(&mut self, now: Duration) {
        self.policy.session_up(self.current, now);
    }

    /// The policy's view of the active session: `(link, when it was scored as started)`.
    #[cfg(test)]
    fn active_since(&self) -> Option<(usize, Duration)> {
        self.policy.active_since()
    }

    fn failed(&mut self, error: &anyhow::Error) {
        let jitter = OsRng.next_u32() % 1000;
        self.policy.dial_failed(
            self.current,
            failure_kind(error),
            self.start.elapsed(),
            jitter,
        );
    }

    fn lost(&mut self) {
        let jitter = OsRng.next_u32() % 1000;
        self.policy.session_lost(self.start.elapsed(), jitter);
    }
}

/// User-facing side of a reverse tunnel on the reachable node: local connections wait here for the
/// one active peer session. A newly authenticated session replaces the previous one, so a peer that
/// reconnects after a network cut is not locked out while the stale session times out.
struct IngressSide {
    listener: TcpListener,
    sender: mpsc::Sender<TcpStream>,
    receiver: tokio::sync::Mutex<Receiver<TcpStream>>,
    active: std::sync::Mutex<Option<watch::Sender<bool>>>,
    /// Number of authenticated service-node sessions currently attached (a replaced session may
    /// briefly overlap its successor).
    present: watch::Sender<usize>,
    /// Bounds user connections waiting for a session, like the queue bounds connections once attached.
    waiters: Arc<Semaphore>,
}

/// Counts one attached session in `IngressSide::present` for as long as it lives.
struct SessionPresence(Arc<IngressSide>);

impl SessionPresence {
    fn attach(side: Arc<IngressSide>) -> Self {
        side.present.send_modify(|count| *count += 1);
        Self(side)
    }
}

impl Drop for SessionPresence {
    fn drop(&mut self) {
        self.0
            .present
            .send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// Counts one attached tunnel session for the direct forwarder, so the accept loop can tell "queued
/// and about to be served" from "queued and nobody is serving".
struct ForwardPresence(watch::Sender<usize>);

impl ForwardPresence {
    fn attach(present: &watch::Sender<usize>) -> Self {
        present.send_modify(|count| *count += 1);
        Self(present.clone())
    }
}

impl Drop for ForwardPresence {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// Closes every local connection still waiting for the session that has just ended. They were
/// admitted because presence said a session was attached, so they never entered the bounded wait;
/// left in the queue they would hold the client past `FORWARD_QUEUE_MAX_WAIT` with nothing to serve
/// it. Returns how many were closed, so the caller can journal it.
fn close_unserved_local(receiver: &mut Receiver<TcpStream>) -> usize {
    let mut closed = 0usize;
    while receiver.try_recv().is_ok() {
        closed += 1;
    }
    if closed > 0 {
        eprintln!(
            "local connections closed: {closed} queued behind a session that ended before serving them"
        );
    }
    closed
}

/// Direct forward: holds a local connection until a session attaches, then queues it; closes it
/// after `FORWARD_QUEUE_MAX_WAIT` with a reason in the journal instead of leaving the client to
/// hang. `_permit` bounds how many connections may wait at once.
async fn hold_local_until_session(
    conn: TcpStream,
    sender: mpsc::Sender<TcpStream>,
    mut present: watch::Receiver<usize>,
    _permit: OwnedSemaphorePermit,
) {
    let attached = matches!(
        timeout(FORWARD_QUEUE_MAX_WAIT, present.wait_for(|count| *count > 0)).await,
        Ok(Ok(_))
    );
    if !attached {
        eprintln!("local connection closed: no tunnel session within {FORWARD_QUEUE_MAX_WAIT:?}");
    } else if sender.try_send(conn).is_err() {
        eprintln!("local connection rejected: bounded pending queue is full");
    }
}

/// Holds a user connection until a session attaches, then queues it; closes it after
/// `INGRESS_QUEUE_MAX_WAIT`.
async fn queue_when_session_present(
    side: Arc<IngressSide>,
    conn: TcpStream,
    _permit: OwnedSemaphorePermit,
) {
    let mut present = side.present.subscribe();
    let attached = matches!(
        timeout(INGRESS_QUEUE_MAX_WAIT, present.wait_for(|count| *count > 0)).await,
        Ok(Ok(_))
    );
    if !attached {
        eprintln!("local connection closed: no service session within {INGRESS_QUEUE_MAX_WAIT:?}");
    } else if side.sender.try_send(conn).is_err() {
        eprintln!("local connection rejected: bounded pending queue is full");
    }
}

#[allow(dead_code)]
pub async fn serve(options: ServerOptions) -> Result<()> {
    serve_versioned(options, PROTOCOL_V1).await
}

pub async fn serve_versioned(options: ServerOptions, protocol_version: u16) -> Result<()> {
    serve_versioned_prebound(options, protocol_version, None, None).await
}

/// [`serve_versioned`], with listeners the caller already bound.
///
/// It exists for the tests: reserving an ephemeral port, closing it and binding again later lets
/// any other process on the machine take that port in between, which showed up as a `connect`
/// panic in the reverse test and as a redial in the Direct one. Handing over the bound listener
/// removes the window. The product always passes `None` and binds from its configuration.
async fn serve_versioned_prebound(
    options: ServerOptions,
    protocol_version: u16,
    prebound_listen: Option<TcpListener>,
    prebound_ingress: Option<TcpListener>,
) -> Result<()> {
    crate::session_status::start_publisher();
    crate::policy_status::start_publisher(
        if options.noise.is_some() {
            "noise-tcp"
        } else {
            "tcp-tls"
        },
        options.profile,
        options.adaptive,
    );
    let probe_control = Arc::new(crate::integrity_probe::ProbeControl::default());
    let probe_limiter = Arc::new(crate::integrity_probe::ProbeLimiter::default());
    let listen = socket(&options.listen, "--listen")?;
    let ingress_addr = options
        .ingress
        .as_deref()
        .map(|a| socket(a, "--ingress"))
        .transpose()?;
    let target = match ingress_addr {
        Some(_) => SocketAddr::from(([127, 0, 0, 1], 9)),
        None => destination(&options.target)?,
    };
    let ingress = match ingress_addr {
        Some(addr) => {
            let listener = match prebound_ingress {
                Some(listener) => listener,
                None => TcpListener::bind(addr)
                    .await
                    .with_context(|| format!("bind {addr}"))?,
            };
            let (sender, receiver) = mpsc::channel::<TcpStream>(options.max_streams);
            Some(Arc::new(IngressSide {
                listener,
                sender,
                receiver: tokio::sync::Mutex::new(receiver),
                active: std::sync::Mutex::new(None),
                present: watch::channel(0).0,
                waiters: Arc::new(Semaphore::new(options.max_streams)),
            }))
        }
        None => None,
    };
    let engine: Arc<dyn StreamEngine> = match &options.noise {
        Some(noise) => Arc::new(NoiseEngine::from_settings(
            noise,
            &options.peer_id,
            &options.local_id,
            &options.tunnel_id,
            options.direction,
        )?),
        None => {
            let acceptor = Arc::new(tls::ReloadingAcceptor::new(
                &options.ca,
                &options.crl,
                &options.cert,
                &options.key,
            )?);
            Arc::new(TlsEngine::listener(
                acceptor,
                options.peer_id.clone(),
                options.peer_fingerprint.clone(),
            ))
        }
    };
    let listener = match prebound_listen {
        Some(listener) => listener,
        None => TcpListener::bind(listen)
            .await
            .with_context(|| format!("bind {listen}"))?,
    };
    let control_server = configured_control_server();
    let sessions = Arc::new(Semaphore::new(MAX_SESSIONS));
    let pending = Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES));
    let pending_per_ip = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let streams = Arc::new(Semaphore::new(options.max_streams));
    // ADR-0040 Preview: protocol v3 serves resumable streams (Direct, in memory, default off).
    let resume_server = if protocol_version == PROTOCOL_V3 {
        if ingress_addr.is_some() {
            bail!("protocol v3 (stream resume) supports Direct tunnels only");
        }
        Some(crate::resume_tunnel::ServerResume::new(
            target,
            crate::resume_tunnel::new_budget(),
            &crate::resume_tunnel::Limits::preview(),
        ))
    } else {
        None
    };
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let control_task = control_server.map(|server| {
        tokio::spawn(server.run(
            probe_control.clone(),
            probe_limiter.clone(),
            shutdown_rx.clone(),
        ))
    });
    let mut tasks = JoinSet::new();
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    eprintln!(
        "BAFT-TUNNEL server listening on {listen} (engine {})",
        engine.id()
    );

    loop {
        while tasks.try_join_next().is_some() {}
        tokio::select! {
            _ = &mut shutdown => {
                eprintln!("shutdown requested; stopping new peer sessions");
                break;
            }
            local = async {
                match &ingress {
                    Some(side) => side.listener.accept().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(side) = &ingress else { continue };
                match local {
                    Ok((conn, _)) => {
                        if *side.present.borrow() > 0 {
                            if side.sender.try_send(conn).is_err() {
                                eprintln!("local connection rejected: bounded pending queue is full");
                            }
                        } else if let Ok(permit) = side.waiters.clone().try_acquire_owned() {
                            tokio::spawn(queue_when_session_present(side.clone(), conn, permit));
                        } else {
                            eprintln!("local connection rejected: too many connections waiting for a service session");
                        }
                    }
                    Err(error) => {
                        eprintln!("local accept failed: {error}");
                        tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
                    }
                }
            }
            accepted = listener.accept() => {
                let (socket, remote) = match accepted {
                    Ok(pair) => pair,
                    Err(error) => {
                        // Transient accept failures (EMFILE, aborted handshakes) must not stop the server.
                        eprintln!("accept failed: {error}");
                        tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
                        continue;
                    }
                };
                let Some(pending_guard) = PendingGuard::try_new(&pending, &pending_per_ip, remote.ip()) else {
                    eprintln!("connection rejected: unauthenticated connection limit reached");
                    drop(socket);
                    continue;
                };
                let sessions = sessions.clone();
                let engine = engine.clone();
                let (local, peer, tunnel, direction, target, max, profile, adaptive, stream_slots) = (
                    options.local_id.clone(),
                    options.peer_id.clone(),
                    options.tunnel_id.clone(),
                    options.direction,
                    target,
                    options.max_streams,
                    options.profile,
                    options.adaptive,
                    streams.clone(),
                );
                let session_shutdown = shutdown_rx.clone();
                let ingress_side = ingress.clone();
                let session_probe_control = probe_control.clone();
                let session_probe_limiter = probe_limiter.clone();
                let resume_server = resume_server.clone();
                tasks.spawn(async move {
                    let result: Result<()> = async {
                        // A bare TCP connect that closes without sending anything is a reachability
                        // probe (the local agent samples this port every few seconds), not a failed
                        // secure-channel attempt: do not log it or record it as a failure.
                        if closed_without_data(&socket).await {
                            return Ok(());
                        }
                        let mut secure = engine.accept(socket).await?;
                        let grant = if resume_server.is_some() {
                            Some(
                                timeout(
                                    HANDSHAKE_TIMEOUT,
                                    handshake::server_handshake_grant(&mut secure, &local, &peer, &tunnel, direction),
                                )
                                .await
                                .context("protocol handshake timeout")
                                .context(Stage::Authorization)?
                                .context(Stage::Authorization)?,
                            )
                        } else {
                            timeout(
                                HANDSHAKE_TIMEOUT,
                                handshake::server_handshake_versioned(&mut secure, &local, &peer, &tunnel, direction, protocol_version),
                            )
                            .await
                            .context("protocol handshake timeout")
                            .context(Stage::Authorization)?
                            .context(Stage::Authorization)?;
                            None
                        };
                        // Authenticated: release the pre-auth slot, then take an established-session slot.
                        drop(pending_guard);
                        let _session_permit = sessions
                            .try_acquire_owned()
                            .map_err(|_| anyhow::anyhow!("session capacity reached"))?;
                        if let (Some(resume), Some(grant)) = (resume_server, grant) {
                            let _mark = crate::session_status::SessionMark::open(&tunnel, &peer, direction);
                            let who = crate::resume_tunnel::Who {
                                client_id: peer.clone(),
                                server_id: local.clone(),
                                tunnel_id: tunnel.clone(),
                            };
                            let session = Session::new_server(secure, yamux_config_for(max, profile));
                            resume.serve_session(session, grant, who, session_shutdown).await;
                            return Ok(());
                        }
                        match ingress_side {
                            None => {
                                server_session_versioned(secure, target, max, profile, adaptive, stream_slots, tunnel, peer, direction, protocol_version, session_probe_control, session_probe_limiter.clone(), session_shutdown).await;
                            }
                            Some(side) => {
                                // Reverse: the dialing peer holds the service. This node opens the streams.
                                let (replace_tx, replace_rx) = watch::channel(false);
                                if let Some(previous) = side.active.lock().unwrap().replace(replace_tx) {
                                    let _ = previous.send(true);
                                }
                                let mut stop = session_shutdown.clone();
                                let mut replaced = replace_rx.clone();
                                let (end_tx, end_rx) = watch::channel(false);
                                let relay_end = tokio::spawn(async move {
                                    tokio::select! {
                                        _ = stop.changed() => {},
                                        _ = replaced.changed() => {},
                                    }
                                    let _ = end_tx.send(true);
                                });
                                let _presence = SessionPresence::attach(side.clone());
                                let mut receiver = side.receiver.lock().await;
                                let session = Session::new_server(secure, yamux_config_for(max, profile));
                                let outcome = run_forward_session_versioned(session, &mut receiver, &stream_slots, direction, &tunnel, &peer, protocol_version, session_probe_control, session_probe_limiter.clone(), end_rx, profile, adaptive).await;
                                relay_end.abort();
                                if let Err(error) = outcome {
                                    eprintln!("reverse session ended: {error:#}");
                                }
                            }
                        }
                        Ok(())
                    }
                    .await;
                    if let Err(error) = result {
                        crate::session_status::record_failure(&error);
                        eprintln!("peer session from {remote} closed: {error:#}");
                    }
                });
            }
        }
    }

    let _ = shutdown_tx.send(true);
    if let Some(task) = control_task {
        match timeout(SHUTDOWN_TIMEOUT, task).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => eprintln!("control socket stopped: {error:#}"),
            Ok(Err(error)) => eprintln!("control socket task failed: {error}"),
            Err(_) => eprintln!("control socket did not stop before shutdown deadline"),
        }
    }
    let drain = async { while tasks.join_next().await.is_some() {} };
    if timeout(STREAM_DRAIN_TIMEOUT, drain).await.is_err() {
        eprintln!("graceful peer-session drain timed out; aborting remaining sessions");
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
    eprintln!("BAFT-TUNNEL server stopped");
    Ok(())
}

async fn drain_stream_tasks(tasks: &mut JoinSet<()>, role: &str) {
    if tasks.is_empty() {
        return;
    }
    let drain = async { while tasks.join_next().await.is_some() {} };
    if timeout(SHUTDOWN_TIMEOUT, drain).await.is_err() {
        eprintln!("{role} stream tasks exceeded shutdown deadline; aborting remaining tasks");
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
}

#[allow(clippy::too_many_arguments)] // one call site; the ids are the session identity
async fn server_session_versioned<S>(
    stream: S,
    target: SocketAddr,
    max: usize,
    profile: Option<PolicyProfile>,
    adaptive: bool,
    slots: Arc<Semaphore>,
    tunnel: String,
    peer: String,
    direction: ConnectionDirection,
    protocol_version: u16,
    probe_control: Arc<crate::integrity_probe::ProbeControl>,
    probe_limiter: Arc<crate::integrity_probe::ProbeLimiter>,
    shutdown: watch::Receiver<bool>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let session = Session::new_server(stream, yamux_config_for(max, profile));
    // The session mark belongs to the serving loop: it must be released before that loop drains the
    // streams left over from this carrier, or the cleanup would still be published as a live session.
    let mark = crate::session_status::SessionMark::open(&tunnel, &peer, direction);
    serve_streams_versioned(
        session,
        target,
        slots,
        tunnel,
        direction,
        protocol_version,
        probe_control,
        probe_limiter,
        shutdown,
        profile,
        adaptive,
        mark,
    )
    .await;
}

/// Accept multiplexed streams on an established, authenticated session and relay each to the
/// fixed `target`. Which node dialed the TCP connection does not matter here: Direct runs this on
/// the listener, Reverse (ADR-0021) runs it on the dialer.
#[allow(clippy::too_many_arguments)] // Keep authenticated session and probe authority explicit at this boundary.
async fn serve_streams_versioned<S>(
    mut session: Session<S>,
    target: SocketAddr,
    slots: Arc<Semaphore>,
    tunnel: String,
    direction: ConnectionDirection,
    protocol_version: u16,
    probe_control: Arc<crate::integrity_probe::ProbeControl>,
    probe_limiter: Arc<crate::integrity_probe::ProbeLimiter>,
    mut shutdown: watch::Receiver<bool>,
    profile: Option<PolicyProfile>,
    adaptive: bool,
    mark: crate::session_status::SessionMark,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (_probe_guard, mut probe_rx) = probe_control.begin_session();
    let mut control = session.control();
    let mut stream_tasks = JoinSet::new();
    let policy = policy_session(profile, adaptive);
    loop {
        let item = tokio::select! {
            probe = probe_rx.recv() => {
                if let Some(request) = probe {
                    let mut stream_control = control.clone();
                    let tunnel = tunnel.clone();
                    let version = protocol_version;
                    stream_tasks.spawn(async move {
                        let result = async {
                            if !crate::authorization::supports_integrity_probe(version) {
                                bail!("integrity probe requires protocol v2 or later on both peers");
                            }
                            crate::integrity_probe::run_on_session(|| async {
                                let mut stream = timeout(CONNECT_TIMEOUT, stream_control.open_stream())
                                    .await
                                    .context("opening integrity probe stream timed out")??;
                                handshake::client_stream_open_versioned(
                                    &mut stream,
                                    &tunnel,
                                    direction,
                                    StreamCapability::IntegrityProbe,
                                    version,
                                ).await.context("authorize IntegrityProbe stream")?;
                                Ok(stream)
                            }).await
                        }.await;
                        let _ = request.reply.send(result.map_err(|error| format!("{error:#}")));
                    });
                }
                continue;
            }
            item = session.next() => item,
            completed = stream_tasks.join_next(), if !stream_tasks.is_empty() => {
                let _ = completed;
                continue;
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    let close = tokio::spawn(async move { control.close().await });
                    while session.next().await.is_some() {}
                    let _ = close.await;
                    break;
                }
                continue;
            }
        };
        let Some(item) = item else {
            break;
        };
        match item {
            Ok(mut logical) => {
                eprintln!("yamux stream accepted; connecting fixed destination");
                let permit = match slots.clone().try_acquire_owned() {
                    Ok(p) => p,
                    Err(_) => {
                        drop(logical);
                        continue;
                    }
                };
                let destination = target;
                let stream_tunnel = tunnel.clone();
                let stream_probe_limiter = probe_limiter.clone();
                let stream_policy = policy.clone();
                stream_tasks.spawn(async move {
                    let _permit = permit;
                    let result: Result<()> = async {
                        let capability = timeout(
                            HANDSHAKE_TIMEOUT,
                            handshake::server_stream_open_capability(
                                &mut logical,
                                &stream_tunnel,
                                direction,
                                protocol_version,
                            ),
                        )
                        .await
                        .context("stream authorization timeout")??;
                        match capability {
                            StreamCapability::TcpForward => {
                                let mut upstream =
                                    timeout(CONNECT_TIMEOUT, TcpStream::connect(destination))
                                        .await
                                        .context("destination connect timeout")??;
                                eprintln!("fixed destination connected for yamux stream");
                                relay_stream(
                                    &mut logical,
                                    &mut upstream,
                                    STREAM_IDLE_TIMEOUT,
                                    stream_policy.as_ref(),
                                )
                                .await
                                .context("forward TCP stream")?;
                            }
                            StreamCapability::IntegrityProbe => {
                                if !crate::authorization::supports_integrity_probe(protocol_version)
                                {
                                    bail!("IntegrityProbe is unavailable before protocol v2");
                                }
                                let _probe_permit = stream_probe_limiter.acquire().await?;
                                crate::integrity_probe::respond(&mut logical).await?;
                            }
                            StreamCapability::ResumeStreams => {
                                bail!("ResumeStreams is not a stream type");
                            }
                        }
                        Ok(())
                    }
                    .await;
                    if let Err(error) = result {
                        eprintln!("forwarded stream closed: {error:#}");
                    }
                });
            }
            Err(error) => {
                eprintln!("yamux session failed: {error}");
                break;
            }
        }
    }
    // This carrier is gone; whatever streams it left behind are being cleaned up, and that cleanup is
    // not a live session. Release the mark first so the operational surface (`session.json`,
    // `health.json`) stops describing the link the moment it stops existing — the same ordering the
    // forwarder uses (ADR-0041: a session existed is not a session exists).
    drop(mark);
    drain_stream_tasks(&mut stream_tasks, "server").await;
}

/// True when the peer closed the TCP connection before sending a single byte.
async fn closed_without_data(socket: &TcpStream) -> bool {
    let mut byte = [0u8; 1];
    matches!(
        timeout(HANDSHAKE_TIMEOUT, socket.peek(&mut byte)).await,
        Ok(Ok(0))
    )
}

#[allow(dead_code)]
async fn connect_peer(options: &ForwardOptions) -> Result<Session<BoxedSecureStream>> {
    connect_peer_versioned(options, PROTOCOL_V1).await
}

async fn connect_peer_versioned(
    options: &ForwardOptions,
    protocol_version: u16,
) -> Result<Session<BoxedSecureStream>> {
    let result = connect_peer_staged(options, protocol_version).await;
    if let Err(error) = &result {
        crate::session_status::record_failure(error);
    }
    result
}

async fn dial_secure(options: &ForwardOptions) -> Result<BoxedSecureStream> {
    let remote = socket(&options.remote, "--remote")?;
    // Rebuilt on every (re)connect so a refreshed CRL on disk is picked up.
    let engine: Box<dyn StreamEngine> = match &options.noise {
        Some(noise) => Box::new(NoiseEngine::from_settings(
            noise,
            &options.local_id,
            &options.peer_id,
            &options.tunnel_id,
            options.direction,
        )?),
        None => Box::new(TlsEngine::dialer(
            tls::connector(tls::client_config(
                &options.ca,
                &options.crl,
                &options.cert,
                &options.key,
            )?),
            tls::server_name(&options.server_name)?,
            options.peer_id.clone(),
            options.peer_fingerprint.clone(),
        )),
    };
    engine.dial(remote).await
}

/// TLS 1.3 completes on the client before the server has checked the client certificate, so a
/// refusal (revoked, untrusted) arrives as an alert during the protocol handshake.
fn handshake_stage(e: anyhow::Error) -> anyhow::Error {
    let stage = if tls_alert(&e) {
        Stage::SecureChannel
    } else {
        Stage::Authorization
    };
    e.context(stage)
}

async fn connect_peer_staged(
    options: &ForwardOptions,
    protocol_version: u16,
) -> Result<Session<BoxedSecureStream>> {
    let mut secure = dial_secure(options).await?;
    timeout(
        HANDSHAKE_TIMEOUT,
        handshake::client_handshake_versioned(
            &mut secure,
            &options.local_id,
            &options.peer_id,
            &options.tunnel_id,
            options.direction,
            protocol_version,
        ),
    )
    .await
    .context("protocol handshake timeout")
    .and_then(|r| r)
    .map_err(handshake_stage)?;

    Ok(Session::new_client(
        secure,
        yamux_config_for(options.max_streams, options.profile),
    ))
}

/// Protocol v3 (ADR-0040): like [`connect_peer_staged`] but also returns the resume grant.
pub(crate) async fn connect_peer_grant(
    options: &ForwardOptions,
) -> Result<(Session<BoxedSecureStream>, handshake::ResumeGrant)> {
    let result: Result<_> = async {
        let mut secure = dial_secure(options).await?;
        let grant = timeout(
            HANDSHAKE_TIMEOUT,
            handshake::client_handshake_grant(
                &mut secure,
                &options.local_id,
                &options.peer_id,
                &options.tunnel_id,
                options.direction,
            ),
        )
        .await
        .context("protocol handshake timeout")
        .and_then(|r| r)
        .map_err(handshake_stage)?;
        Ok((
            Session::new_client(
                secure,
                yamux_config_for(options.max_streams, options.profile),
            ),
            grant,
        ))
    }
    .await;
    if let Err(error) = &result {
        crate::session_status::record_failure(error);
    }
    result
}

/// True when the error came from the TLS layer (for example an alert from the peer).
fn tls_alert(error: &anyhow::Error) -> bool {
    error.chain().any(|c| {
        c.downcast_ref::<std::io::Error>()
            .and_then(|io| io.get_ref())
            .is_some_and(|inner| inner.downcast_ref::<rustls::Error>().is_some())
    })
}

#[allow(dead_code)]
async fn run_forward_session(
    session: Session<BoxedSecureStream>,
    receiver: &mut Receiver<TcpStream>,
    slots: &Arc<Semaphore>,
    direction: ConnectionDirection,
    tunnel: &str,
    peer: &str,
    shutdown: watch::Receiver<bool>,
) -> Result<()> {
    run_forward_session_versioned(
        session,
        receiver,
        slots,
        direction,
        tunnel,
        peer,
        PROTOCOL_V1,
        Arc::new(crate::integrity_probe::ProbeControl::default()),
        Arc::new(crate::integrity_probe::ProbeLimiter::default()),
        shutdown,
        None,
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)] // Keep authenticated session, identity and probe authority explicit.
async fn run_forward_session_versioned(
    session: Session<BoxedSecureStream>,
    receiver: &mut Receiver<TcpStream>,
    slots: &Arc<Semaphore>,
    direction: ConnectionDirection,
    tunnel: &str,
    peer: &str,
    protocol_version: u16,
    probe_control: Arc<crate::integrity_probe::ProbeControl>,
    probe_limiter: Arc<crate::integrity_probe::ProbeLimiter>,
    shutdown: watch::Receiver<bool>,
    profile: Option<PolicyProfile>,
    adaptive: bool,
) -> Result<()> {
    run_forward_session_core(
        session,
        receiver,
        slots,
        direction,
        tunnel,
        peer,
        protocol_version,
        probe_control,
        probe_limiter,
        shutdown,
        None,
        profile,
        adaptive,
    )
    .await
}

type DialFuture<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<Session<BoxedSecureStream>>> + Send + 'a>,
>;

/// Keeps a rotated-out session alive for its in-flight streams, then closes it (ADR-0049).
async fn drain_rotated_session(
    mut control: tokio_yamux::Control,
    mut driver: tokio::task::JoinHandle<Result<()>>,
    mut stream_tasks: JoinSet<()>,
) {
    let finish = async { while stream_tasks.join_next().await.is_some() {} };
    if timeout(ROTATE_DRAIN_TIMEOUT, finish).await.is_err() {
        eprintln!("rotated session drain deadline reached; closing it");
        stream_tasks.abort_all();
    }
    control.close().await;
    if timeout(STREAM_DRAIN_TIMEOUT, &mut driver).await.is_err() {
        driver.abort();
        let _ = driver.await;
    }
}

#[allow(clippy::too_many_arguments)] // Keep authenticated session, identity and probe authority explicit.
async fn run_forward_session_core(
    mut session: Session<BoxedSecureStream>,
    receiver: &mut Receiver<TcpStream>,
    slots: &Arc<Semaphore>,
    direction: ConnectionDirection,
    tunnel: &str,
    peer: &str,
    protocol_version: u16,
    probe_control: Arc<crate::integrity_probe::ProbeControl>,
    probe_limiter: Arc<crate::integrity_probe::ProbeLimiter>,
    mut shutdown: watch::Receiver<bool>,
    mut rotate: Option<watch::Receiver<bool>>,
    profile: Option<PolicyProfile>,
    adaptive: bool,
) -> Result<()> {
    let _probe_guard_and_rx = probe_control.begin_session();
    let (_probe_guard, mut probe_rx) = _probe_guard_and_rx;
    let mark = crate::session_status::SessionMark::open(tunnel, peer, direction);
    let mut control = session.control();
    let mut stream_tasks = JoinSet::new();
    let policy = policy_session(profile, adaptive);
    let driver_tunnel = tunnel.to_owned();
    let driver_direction = direction;
    let driver_version = protocol_version;
    let driver_limiter = probe_limiter.clone();
    let mut driver = tokio::spawn(async move {
        let mut incoming_tasks = JoinSet::new();
        while let Some(item) = session.next().await {
            match item {
                Ok(mut incoming) => {
                    eprintln!("forward-side driver accepted peer stream");
                    let tunnel = driver_tunnel.clone();
                    let direction = driver_direction;
                    let version = driver_version;
                    let limiter = driver_limiter.clone();
                    incoming_tasks.spawn(async move {
                        let result: Result<()> = async {
                            let capability = timeout(
                                HANDSHAKE_TIMEOUT,
                                handshake::server_stream_open_capability(
                                    &mut incoming,
                                    &tunnel,
                                    direction,
                                    version,
                                ),
                            )
                            .await
                            .context("incoming stream authorization timeout")??;
                            eprintln!("forward-side stream capability: {capability:?}");
                            match capability {
                                StreamCapability::IntegrityProbe => {
                                    if !crate::authorization::supports_integrity_probe(version) {
                                        bail!("IntegrityProbe is unavailable before protocol v2");
                                    }
                                    let _probe_permit = limiter.acquire().await?;
                                    eprintln!("forward-side responding to integrity probe");
                                    crate::integrity_probe::respond(&mut incoming).await
                                }
                                StreamCapability::TcpForward => {
                                    bail!("unexpected peer-initiated TCP forwarding stream")
                                }
                                StreamCapability::ResumeStreams => {
                                    bail!("ResumeStreams is not a stream type")
                                }
                            }
                        }
                        .await;
                        if let Err(error) = result {
                            eprintln!("incoming peer stream refused: {error:#}");
                        }
                    });
                }
                Err(error) => {
                    drain_stream_tasks(&mut incoming_tasks, "incoming probe").await;
                    return Err(anyhow::anyhow!("yamux session failed: {error}"));
                }
            }
        }
        drain_stream_tasks(&mut incoming_tasks, "incoming probe").await;
        Err(anyhow::anyhow!("yamux session closed"))
    });

    loop {
        tokio::select! {
            probe = probe_rx.recv() => {
                if let Some(request) = probe {
                    let mut stream_control = control.clone();
                    let result = async {
                        if !crate::authorization::supports_integrity_probe(protocol_version) {
                            bail!("integrity probe requires protocol v2 or later on both peers");
                        }
                        crate::integrity_probe::run_on_session(|| async {
                            let mut stream = timeout(CONNECT_TIMEOUT, stream_control.open_stream())
                                .await
                                .context("opening integrity probe stream timed out")??;
                            handshake::client_stream_open_versioned(
                                &mut stream,
                                tunnel,
                                direction,
                                StreamCapability::IntegrityProbe,
                                protocol_version,
                            ).await.context("authorize IntegrityProbe stream")?;
                            Ok(stream)
                        }).await
                    }.await;
                    let _ = request.reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            completed = stream_tasks.join_next(), if !stream_tasks.is_empty() => {
                let _ = completed;
            }
            local = receiver.recv() => {
                let Some(mut local) = local else {
                    control.close().await;
                    match timeout(STREAM_DRAIN_TIMEOUT, &mut driver).await {
                        Ok(Ok(Err(error))) if error.to_string() == "yamux session closed" => {},
                        Ok(Ok(Ok(()))) => {},
                        Ok(Ok(Err(error))) => eprintln!("session closed during shutdown: {error:#}"),
                        Ok(Err(error)) => eprintln!("session driver failed during shutdown: {error}"),
                        Err(_) => {
                            eprintln!("session driver did not stop before shutdown deadline; aborting it");
                            driver.abort();
                            let _ = driver.await;
                        }
                    }
                    // No session can serve local connections from here on; the surface must not
                    // keep describing this link as up while the last streams are cleaned up.
                    drop(mark);
                    drain_stream_tasks(&mut stream_tasks, "forwarder").await;
                    return Ok(());
                };
                let permit = match slots.clone().try_acquire_owned() {
                    Ok(p) => p,
                    Err(_) => {
                        drop(local);
                        continue;
                    }
                };
                let mut stream_control = control.clone();
                let tunnel = tunnel.to_owned();
                let stream_policy = policy.as_ref().cloned();
                stream_tasks.spawn(async move {
                    let _permit = permit;
                    let result: Result<()> = async {
                        let mut stream = timeout(
                            CONNECT_TIMEOUT,
                            stream_control.open_stream(),
                        )
                        .await
                        .context("opening multiplexed stream timed out")?
                        .context("open multiplexed stream")?;
                        eprintln!("yamux stream opened for local connection");
                        handshake::client_stream_open_versioned(
                            &mut stream,
                            &tunnel,
                            direction,
                            StreamCapability::TcpForward,
                            protocol_version,
                        )
                        .await
                        .context("authorize TCP forwarding stream")?;
                        relay_stream(
                            &mut stream,
                            &mut local,
                            STREAM_IDLE_TIMEOUT,
                            stream_policy.as_ref(),
                        )
                        .await
                        .context("forward local TCP stream")?;
                        Ok(())
                    }
                    .await;
                    if let Err(error) = result {
                        eprintln!("local connection closed: {error:#}");
                    }
                });
            }
            rotated = async {
                match rotate.as_mut() {
                    Some(signal) => signal.wait_for(|due| *due).await.is_ok(),
                    None => std::future::pending().await,
                }
            } => {
                if rotated {
                    // The replacement is already authenticated: stop taking new local connections
                    // here (the caller resumes the same queue on the new session) and let this
                    // session finish its in-flight streams in the background.
                    eprintln!("session rotated: draining the previous session");
                    tokio::spawn(drain_rotated_session(control, driver, stream_tasks));
                    return Ok(());
                }
                rotate = None;
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    control.close().await;
                    if timeout(STREAM_DRAIN_TIMEOUT, &mut driver).await.is_err() {
                        driver.abort();
                        let _ = driver.await;
                    }
                    // The unit is stopping: publish the link as gone before the drain.
                    drop(mark);
                    drain_stream_tasks(&mut stream_tasks, "forwarder").await;
                    return Ok(());
                }
            }
            result = &mut driver => {
                let outcome = match result {
                    Ok(Err(error)) => Err(error),
                    Ok(Ok(())) => Err(anyhow::anyhow!("yamux session ended unexpectedly")),
                    Err(error) => Err(anyhow::anyhow!("yamux driver task failed: {error}")),
                };
                control.close().await;
                // The carrier is gone. Streams left over from it are cleaned up below, but their
                // cleanup is not a live session: release the mark first so the health surface
                // (`health.json`, ADR-0041) reports the link down instead of advertising the state
                // it had while the carrier was alive. This is the difference between "a session
                // existed" and "a session exists".
                drop(mark);
                drain_stream_tasks(&mut stream_tasks, "forwarder").await;
                return outcome;
            }
        }
    }
}

/// ADR-0040 Preview forwarder: local connections become resumable streams that survive a session
/// cut. After a cut it redials, authenticates again (fresh v3 grant) and resumes every live
/// stream within the grace window.
async fn supervise_forward_resume(
    options: ForwardOptions,
    mut receiver: Receiver<TcpStream>,
    present: watch::Sender<usize>,
    mut shutdown: watch::Receiver<bool>,
) {
    use crate::resume_tunnel::{ClientResume, Limits, new_budget};
    let limits = Limits::preview();
    let resume = ClientResume::new(&options.tunnel_id, new_budget(), &limits);
    let mut first = true;
    let mut backoff = INITIAL_BACKOFF;
    'outer: loop {
        if receiver.is_closed() || *shutdown.borrow() {
            break;
        }
        let connected = tokio::select! {
            result = connect_peer_grant(&options) => result,
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() { break; }
                continue;
            }
        };
        let (mut session, grant) = match connected {
            Ok(pair) => pair,
            Err(error) => {
                eprintln!("tunnel connect failed: {error:#}; retrying in {backoff:?}");
                tokio::select! {
                    _ = sleep(backoff) => {},
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() { break; }
                    }
                }
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        let mut control = session.control();
        // Drive the session (keepalive, incoming frames); it ending means the link is gone.
        let mut driver = tokio::spawn(async move {
            while let Some(item) = session.next().await {
                if item.is_err() {
                    break;
                }
            }
        });
        let _mark = crate::session_status::SessionMark::open(
            &options.tunnel_id,
            &options.peer_id,
            options.direction,
        );
        if first {
            resume.set_grant(grant);
            first = false;
        } else {
            match resume.resume(&mut control, grant).await {
                Ok(done) => eprintln!(
                    "session resumed: {} streams continued, {} gone",
                    done.resumed.len(),
                    done.gone.len()
                ),
                Err(error) => {
                    eprintln!("resume failed: {error:#}");
                    driver.abort();
                    tokio::select! {
                        _ = sleep(backoff) => {},
                        changed = shutdown.changed() => {
                            if changed.is_err() || *shutdown.borrow() { break 'outer; }
                        }
                    }
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                    continue;
                }
            }
        }
        // Only a session that can actually serve may report presence: a failed resume above leaves
        // it at zero through the backoff, so a waiting connection keeps its bounded wait instead of
        // being queued for a session that does not exist yet.
        let _presence = ForwardPresence::attach(&present);
        eprintln!("authenticated tunnel session established (resumable)");
        backoff = INITIAL_BACKOFF;
        loop {
            tokio::select! {
                _ = &mut driver => {
                    close_unserved_local(&mut receiver);
                    eprintln!("tunnel session lost; reconnecting");
                    break;
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        close_unserved_local(&mut receiver);
                        driver.abort();
                        break 'outer;
                    }
                }
                local = receiver.recv() => {
                    let Some(local) = local else {
                        close_unserved_local(&mut receiver);
                        driver.abort();
                        break 'outer;
                    };
                    if resume.live_streams() >= options.max_streams {
                        eprintln!("local connection rejected: stream limit reached");
                        continue;
                    }
                    if let Err(error) = resume.open_stream(&mut control, local).await {
                        eprintln!("open resumable stream failed: {error:#}");
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)] // one spawn call site; the parts are the forwarder's wiring
async fn supervise_forward(
    mut options: ForwardOptions,
    mut receiver: Receiver<TcpStream>,
    slots: Arc<Semaphore>,
    present: watch::Sender<usize>,
    protocol_version: u16,
    probe_control: Arc<crate::integrity_probe::ProbeControl>,
    probe_limiter: Arc<crate::integrity_probe::ProbeLimiter>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut backoff = INITIAL_BACKOFF;
    let mut links = LinkSet::new(&options);
    // ADR-0049: a replacement session dialed before the current one is retired.
    let mut carried: Option<Session<BoxedSecureStream>> = None;
    loop {
        if receiver.is_closed() || *shutdown.borrow() {
            break;
        }
        if carried.is_none() {
            if let Some(set) = links.as_mut() {
                match set.pick() {
                    Ok(link) => options.remote = set.remote(link).to_string(),
                    Err(wait) => {
                        tokio::select! {
                            _ = sleep(wait) => {},
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() { break; }
                            }
                        }
                        continue;
                    }
                }
            }
        }
        let connection = match carried.take() {
            Some(session) => Ok(session),
            None => {
                tokio::select! {
                    result = connect_peer_versioned(&options, protocol_version) => result,
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() { break; }
                        continue;
                    }
                }
            }
        };
        let mut lost_session = false;
        match connection {
            Ok(session) => {
                eprintln!("authenticated tunnel session established");
                backoff = INITIAL_BACKOFF;
                // The replacement of a rotation is a new session: it is scored from its own start.
                if let Some(set) = links.as_mut() {
                    set.up();
                }
                let (rotate_tx, rotate_rx) = watch::channel(false);
                let (outcome, replacement) = {
                    // Held for as long as this session can serve local connections, so the accept
                    // loop queues instead of holding when a session is attached.
                    let _presence = ForwardPresence::attach(&present);
                    let run = run_forward_session_core(
                        session,
                        &mut receiver,
                        &slots,
                        options.direction,
                        &options.tunnel_id,
                        &options.peer_id,
                        protocol_version,
                        probe_control.clone(),
                        probe_limiter.clone(),
                        shutdown.clone(),
                        options.session_rotate.map(|_| rotate_rx),
                        options.profile,
                        options.adaptive,
                    );
                    tokio::pin!(run);
                    let mut dial: Option<DialFuture<'_>> = None;
                    let mut due = options.session_rotate.map(|age| {
                        // Up to 10% jitter so rotations of several tunnels do not align.
                        let jitter = age / 10 * (OsRng.next_u32() % 1000) / 1000;
                        tokio::time::Instant::now() + age + jitter
                    });
                    let mut replacement: Option<Session<BoxedSecureStream>> = None;
                    let outcome = loop {
                        let dialing = dial.is_some();
                        tokio::select! {
                            result = &mut run => break result,
                            _ = async {
                                match due {
                                    Some(at) if !dialing => tokio::time::sleep_until(at).await,
                                    _ => std::future::pending().await,
                                }
                            } => {
                                eprintln!("session age limit reached; dialing a replacement session");
                                dial = Some(Box::pin(connect_peer_versioned(&options, protocol_version)));
                            }
                            dialed = async {
                                match dial.as_mut() {
                                    Some(future) => future.as_mut().await,
                                    None => std::future::pending().await,
                                }
                            } => {
                                dial = None;
                                match dialed {
                                    Ok(next) => {
                                        replacement = Some(next);
                                        due = None;
                                        let _ = rotate_tx.send(true);
                                    }
                                    Err(error) => {
                                        eprintln!("replacement session dial failed; keeping the current one: {error:#}");
                                        due = Some(tokio::time::Instant::now() + ROTATE_RETRY);
                                    }
                                }
                            }
                        }
                    };
                    drop(dial);
                    (outcome, replacement)
                };
                close_unserved_local(&mut receiver);
                if let Err(error) = outcome {
                    if !receiver.is_closed() {
                        eprintln!("tunnel session lost: {error:#}");
                    }
                    // The replacement (if any) is dropped with the failed session's turn; redial normally.
                } else if replacement.is_some() {
                    #[cfg(test)]
                    ROTATIONS_COMPLETED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    crate::session_status::rotation_completed();
                    carried = replacement;
                    continue;
                }
                lost_session = true;
                if let Some(set) = links.as_mut() {
                    set.lost();
                }
            }
            Err(error) => {
                if receiver.is_closed() {
                    break;
                }
                eprintln!("tunnel connection attempt failed: {error:#}");
                if let Some(set) = links.as_mut() {
                    set.failed(&error);
                }
            }
        }

        if receiver.is_closed() {
            break;
        }
        // Multi-link: a failed dial moves on to the next link at once (penalties decide waits);
        // only a lost session pauses, so a peer that drops us immediately cannot cause a spin.
        let pause = if links.is_none() {
            Some(backoff)
        } else {
            lost_session.then_some(INITIAL_BACKOFF)
        };
        let jitter_ms = u64::from(OsRng.next_u32() % 500);
        if let Some(pause) = pause {
            tokio::select! {
                _ = sleep(pause + Duration::from_millis(jitter_ms)) => {},
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
            }
            if links.is_none() {
                backoff = next_backoff(backoff);
            }
        }
    }
}

/// Reverse service node (ADR-0021): dial the reachable node, authenticate, then accept streams
/// from it and relay each to the fixed target. No inbound connection to this node is needed.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn reverse_service_versioned_with_control(
    options: ForwardOptions,
    protocol_version: u16,
    probe_control: Arc<crate::integrity_probe::ProbeControl>,
    probe_limiter: Arc<crate::integrity_probe::ProbeLimiter>,
    control_server: Option<crate::control_socket::ControlServer>,
) -> Result<()> {
    let target = destination(options.target.as_deref().unwrap_or_default())?;
    let slots = Arc::new(Semaphore::new(options.max_streams));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let control_task = control_server.map(|server| {
        tokio::spawn(server.run(
            probe_control.clone(),
            probe_limiter.clone(),
            shutdown_rx.clone(),
        ))
    });
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    eprintln!(
        "BAFT-TUNNEL reverse service node dialing {} (no inbound listener)",
        options.remote
    );
    // Aborting this future (or dropping it) must also stop the supervisor and its tunnel session.
    let mut supervisor = AbortOnDrop(tokio::spawn(supervise_reverse_service(
        options,
        target,
        slots,
        protocol_version,
        probe_control,
        probe_limiter,
        shutdown_rx,
    )));
    tokio::select! {
        _ = &mut shutdown => eprintln!("shutdown requested; stopping reverse service node"),
        _ = &mut supervisor.0 => {}
    }
    let _ = shutdown_tx.send(true);
    if timeout(SHUTDOWN_TIMEOUT, &mut supervisor.0).await.is_err() {
        eprintln!("reverse supervisor did not stop before shutdown deadline; aborting it");
        supervisor.0.abort();
    }
    if let Some(task) = control_task {
        match timeout(SHUTDOWN_TIMEOUT, task).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => eprintln!("control socket stopped: {error:#}"),
            Ok(Err(error)) => eprintln!("control socket task failed: {error}"),
            Err(_) => eprintln!("control socket did not stop before shutdown deadline"),
        }
    }
    eprintln!("BAFT-TUNNEL reverse service node stopped");
    Ok(())
}

async fn supervise_reverse_service(
    mut options: ForwardOptions,
    target: SocketAddr,
    slots: Arc<Semaphore>,
    protocol_version: u16,
    probe_control: Arc<crate::integrity_probe::ProbeControl>,
    probe_limiter: Arc<crate::integrity_probe::ProbeLimiter>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut backoff = INITIAL_BACKOFF;
    let mut links = LinkSet::new(&options);
    loop {
        if *shutdown.borrow() {
            break;
        }
        if let Some(set) = links.as_mut() {
            match set.pick() {
                Ok(link) => options.remote = set.remote(link).to_string(),
                Err(wait) => {
                    tokio::select! {
                        _ = sleep(wait) => {},
                        changed = shutdown.changed() => {
                            if changed.is_err() || *shutdown.borrow() { break; }
                        }
                    }
                    continue;
                }
            }
        }
        let connection = tokio::select! {
            result = connect_peer_versioned(&options, protocol_version) => result,
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() { break; }
                continue;
            }
        };
        let mut lost_session = false;
        match connection {
            Ok(session) => {
                eprintln!("authenticated reverse tunnel session established");
                backoff = INITIAL_BACKOFF;
                if let Some(set) = links.as_mut() {
                    set.up();
                }
                let mark = crate::session_status::SessionMark::open(
                    &options.tunnel_id,
                    &options.peer_id,
                    options.direction,
                );
                serve_streams_versioned(
                    session,
                    target,
                    slots.clone(),
                    options.tunnel_id.clone(),
                    options.direction,
                    protocol_version,
                    probe_control.clone(),
                    probe_limiter.clone(),
                    shutdown.clone(),
                    options.profile,
                    options.adaptive,
                    mark,
                )
                .await;
                if let Some(set) = links.as_mut() {
                    set.lost();
                }
                if *shutdown.borrow() {
                    break;
                }
                eprintln!("reverse tunnel session lost; reconnecting");
                lost_session = true;
            }
            Err(error) => {
                eprintln!("tunnel connection attempt failed: {error:#}");
                if let Some(set) = links.as_mut() {
                    set.failed(&error);
                }
            }
        }
        let pause = if links.is_none() {
            Some(backoff)
        } else {
            lost_session.then_some(INITIAL_BACKOFF)
        };
        let jitter_ms = u64::from(OsRng.next_u32() % 500);
        if let Some(pause) = pause {
            tokio::select! {
                _ = sleep(pause + Duration::from_millis(jitter_ms)) => {},
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
            }
            if links.is_none() {
                backoff = next_backoff(backoff);
            }
        }
    }
}

#[allow(dead_code)]
pub async fn forward(options: ForwardOptions) -> Result<()> {
    forward_versioned(options, PROTOCOL_V1).await
}

pub async fn forward_versioned(options: ForwardOptions, protocol_version: u16) -> Result<()> {
    crate::session_status::start_publisher();
    crate::policy_status::start_publisher(
        if options.noise.is_some() {
            "noise-tcp"
        } else {
            "tcp-tls"
        },
        options.profile,
        options.adaptive,
    );
    let probe_control = Arc::new(crate::integrity_probe::ProbeControl::default());
    let probe_limiter = Arc::new(crate::integrity_probe::ProbeLimiter::default());
    if options.target.is_some() {
        let control_server = configured_control_server();
        return reverse_service_versioned_with_control(
            options,
            protocol_version,
            probe_control,
            probe_limiter,
            control_server,
        )
        .await;
    }
    let listen = socket(&options.listen, "--listen")?;
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("bind {listen}"))?;
    let control_server = configured_control_server();
    let (sender, receiver) = mpsc::channel(options.max_streams);
    let slots = Arc::new(Semaphore::new(options.max_streams));
    // Tells the accept loop whether a session is attached, so a connection that arrives during an
    // outage waits for a bounded time instead of being buffered forever.
    let present = watch::channel(0usize).0;
    let waiters = Arc::new(Semaphore::new(options.max_streams));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let control_task = control_server.map(|server| {
        tokio::spawn(server.run(
            probe_control.clone(),
            probe_limiter.clone(),
            shutdown_rx.clone(),
        ))
    });
    let supervisor = if protocol_version == PROTOCOL_V3 {
        if options.session_rotate.is_some() || !options.backup_remotes.is_empty() {
            bail!("protocol v3 (stream resume) does not support rotation or backup links yet");
        }
        tokio::spawn(supervise_forward_resume(
            options,
            receiver,
            present.clone(),
            shutdown_rx,
        ))
    } else {
        tokio::spawn(supervise_forward(
            options,
            receiver,
            slots,
            present.clone(),
            protocol_version,
            probe_control,
            probe_limiter,
            shutdown_rx,
        ))
    };
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);

    eprintln!("BAFT-TUNNEL local forwarder listening on {listen}");
    loop {
        tokio::select! {
            _ = &mut shutdown => {
                eprintln!("shutdown requested; stopping new local connections");
                break;
            }
            accepted = listener.accept() => {
                let (local, _) = match accepted {
                    Ok(pair) => pair,
                    Err(error) => {
                        eprintln!("local accept failed: {error}");
                        tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
                        continue;
                    }
                };
                if *present.borrow() > 0 {
                    if sender.try_send(local).is_err() {
                        eprintln!("local connection rejected: bounded pending queue is full");
                    }
                } else if let Ok(permit) = waiters.clone().try_acquire_owned() {
                    tokio::spawn(hold_local_until_session(
                        local,
                        sender.clone(),
                        present.subscribe(),
                        permit,
                    ));
                } else {
                    eprintln!("local connection rejected: too many connections waiting for a tunnel session");
                }
            }
        }
    }
    let _ = shutdown_tx.send(true);
    drop(sender);
    let mut supervisor = supervisor;
    if timeout(SHUTDOWN_TIMEOUT, &mut supervisor).await.is_err() {
        eprintln!("forwarder supervisor did not stop before shutdown deadline; aborting it");
        supervisor.abort();
        let _ = supervisor.await;
    }
    if let Some(task) = control_task {
        match timeout(SHUTDOWN_TIMEOUT, task).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => eprintln!("control socket stopped: {error:#}"),
            Ok(Err(error)) => eprintln!("control socket task failed: {error}"),
            Err(_) => eprintln!("control socket did not stop before shutdown deadline"),
        }
    }
    eprintln!("BAFT-TUNNEL forwarder stopped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering as AtomicOrdering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

    #[tokio::test]
    async fn authenticated_v2_session_probes_work_in_both_directions_without_tcp_target_access() {
        let (client_io, server_io) = duplex(256 * 1024);
        let client_session =
            Session::new_client(Box::new(client_io) as BoxedSecureStream, yamux_config(8));
        let server_session = Session::new_server(server_io, yamux_config(8));
        let target: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let slots_client = Arc::new(Semaphore::new(8));
        let slots_server = Arc::new(Semaphore::new(8));
        let client_control = Arc::new(crate::integrity_probe::ProbeControl::default());
        let server_control = Arc::new(crate::integrity_probe::ProbeControl::default());
        let client_limiter = Arc::new(crate::integrity_probe::ProbeLimiter::default());
        let server_limiter = Arc::new(crate::integrity_probe::ProbeLimiter::default());
        let (local_tx, local_rx) = mpsc::channel(1);
        let (client_stop_tx, client_stop_rx) = watch::channel(false);
        let (server_stop_tx, server_stop_rx) = watch::channel(false);

        let client_control_for_task = client_control.clone();
        let client_task = tokio::spawn(async move {
            let mut local_rx = local_rx;
            run_forward_session_versioned(
                client_session,
                &mut local_rx,
                &slots_client,
                ConnectionDirection::Direct,
                "tunnel-probe",
                "peer-b",
                crate::authorization::PROTOCOL_V2,
                client_control_for_task,
                client_limiter,
                client_stop_rx,
                None,
                false,
            )
            .await
        });
        // A serving loop always runs under a real session mark; this test drives the loop directly,
        // so it takes the mark the way an authenticated session's caller would.
        let server_mark = crate::session_status::SessionMark::open(
            "tunnel-probe",
            "peer-b",
            ConnectionDirection::Direct,
        );
        let server_task = tokio::spawn(serve_streams_versioned(
            server_session,
            target,
            slots_server,
            "tunnel-probe".into(),
            ConnectionDirection::Direct,
            crate::authorization::PROTOCOL_V2,
            server_control.clone(),
            server_limiter.clone(),
            server_stop_rx,
            None,
            false,
            server_mark,
        ));

        timeout(Duration::from_secs(2), async {
            while !client_control.is_active() || !server_control.is_active() {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();

        let from_client = client_control.request().await.unwrap();
        assert_eq!(from_client.bytes, crate::integrity_probe::PROBE_BYTES);
        let from_server = server_control.request().await.unwrap();
        assert_eq!(from_server.bytes, crate::integrity_probe::PROBE_BYTES);

        let _ = client_stop_tx.send(true);
        let _ = server_stop_tx.send(true);
        drop(local_tx);
        timeout(SHUTDOWN_TIMEOUT, client_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        timeout(SHUTDOWN_TIMEOUT, server_task)
            .await
            .unwrap()
            .unwrap();
    }

    /// Reverse (ADR-0021, ADR-0037) with the real role assignment: the public node accepted the
    /// TCP connection (yamux server) and runs the user-ingress loop; the service node dialed out
    /// (yamux client) and serves streams to its fixed target. A probe must work from either node,
    /// and `responder_direction` lets a test bind the responder to a different label.
    async fn reverse_session_probe(
        responder_direction: ConnectionDirection,
    ) -> (
        Result<crate::integrity_probe::ProbeResult>,
        Result<crate::integrity_probe::ProbeResult>,
    ) {
        let (service_io, public_io) = duplex(256 * 1024);
        let public_session =
            Session::new_server(Box::new(public_io) as BoxedSecureStream, yamux_config(8));
        let service_session = Session::new_client(service_io, yamux_config(8));
        // Port 9 (discard) is never connected: probes must not reach the service target.
        let target: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let public_control = Arc::new(crate::integrity_probe::ProbeControl::default());
        let service_control = Arc::new(crate::integrity_probe::ProbeControl::default());
        let (ingress_tx, ingress_rx) = mpsc::channel(1);
        let (public_stop_tx, public_stop_rx) = watch::channel(false);
        let (service_stop_tx, service_stop_rx) = watch::channel(false);

        let public_control_for_task = public_control.clone();
        let public_task = tokio::spawn(async move {
            let mut ingress_rx = ingress_rx;
            run_forward_session_versioned(
                public_session,
                &mut ingress_rx,
                &Arc::new(Semaphore::new(8)),
                ConnectionDirection::Reverse,
                "tunnel-rev-probe",
                "service-node",
                crate::authorization::PROTOCOL_V2,
                public_control_for_task,
                Arc::new(crate::integrity_probe::ProbeLimiter::default()),
                public_stop_rx,
                None,
                false,
            )
            .await
        });
        let service_mark = crate::session_status::SessionMark::open(
            "tunnel-rev-probe",
            "peer-b",
            responder_direction,
        );
        let service_task = tokio::spawn(serve_streams_versioned(
            service_session,
            target,
            Arc::new(Semaphore::new(8)),
            "tunnel-rev-probe".into(),
            responder_direction,
            crate::authorization::PROTOCOL_V2,
            service_control.clone(),
            Arc::new(crate::integrity_probe::ProbeLimiter::default()),
            service_stop_rx,
            None,
            false,
            service_mark,
        ));

        timeout(Duration::from_secs(2), async {
            while !public_control.is_active() || !service_control.is_active() {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();

        let from_public = public_control.request().await;
        let from_service = service_control.request().await;

        let _ = public_stop_tx.send(true);
        let _ = service_stop_tx.send(true);
        drop(ingress_tx);
        timeout(SHUTDOWN_TIMEOUT, public_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        timeout(SHUTDOWN_TIMEOUT, service_task)
            .await
            .unwrap()
            .unwrap();
        (from_public, from_service)
    }

    #[tokio::test]
    async fn reverse_session_probes_work_from_the_public_and_the_service_node() {
        let (from_public, from_service) = reverse_session_probe(ConnectionDirection::Reverse).await;
        let from_public = from_public.expect("probe initiated by the public node");
        assert_eq!(from_public.bytes, crate::integrity_probe::PROBE_BYTES);
        let from_service = from_service.expect("probe initiated by the service node");
        assert_eq!(from_service.bytes, crate::integrity_probe::PROBE_BYTES);
    }

    #[tokio::test]
    async fn reverse_probe_is_refused_by_a_peer_bound_to_the_direct_label() {
        let (from_public, from_service) = reverse_session_probe(ConnectionDirection::Direct).await;
        assert!(
            from_public.is_err(),
            "Reverse probe accepted by a Direct-bound responder"
        );
        assert!(
            from_service.is_err(),
            "Direct probe accepted by a Reverse-bound responder"
        );
    }

    #[tokio::test]
    async fn reverse_revoked_certificate_refused_secure_channel() {
        // R9 (REVERSE_ACCEPTANCE.md): a revoked service-node certificate is refused and the
        // diagnostics attribute the failure to the secure channel tier.
        //
        // TLS 1.3 completes on the client before the server has checked the client
        // certificate, so a revocation refusal arrives as a TLS alert during the protocol
        // handshake. `handshake_stage` classifies such alerts as `Stage::SecureChannel`;
        // this test pins that classification with the same error shape the live path sees.
        let alert = std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            rustls::Error::AlertReceived(rustls::AlertDescription::CertificateRevoked),
        );
        let staged_err = handshake_stage(anyhow::Error::from(alert).context("read"));
        assert!(
            staged_err.to_string().contains("secure_channel"),
            "a revoked-certificate TLS alert must be attributed to the secure_channel tier, got: {staged_err}"
        );
    }

    /// R9 (REVERSE_ACCEPTANCE.md) end to end: the per-pair CA signs both nodes and owns the CRL,
    /// the service node's certificate is accepted, then it is revoked with the same helpers and
    /// the refreshed CRL makes the public node refuse the next real TLS handshake. `connect_peer`
    /// must attribute that refusal to the secure channel tier.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn revoked_service_node_certificate_is_refused_end_to_end() {
        use sha2::{Digest, Sha256};

        let root = std::env::temp_dir().join(format!(
            "baft-r9-revoked-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let ca_dir = root.join("pair-ca");
        let nodes = root.join("nodes");
        std::fs::create_dir_all(&nodes).unwrap();

        // A real P-256 key and certificate request per node, signed by the pair CA.
        fn issue(
            ca_dir: &std::path::Path,
            dir: &std::path::Path,
            node: &str,
        ) -> (PathBuf, PathBuf) {
            let key_path = dir.join(format!("{node}.key"));
            let key = crate::pair_ca::run(
                &[
                    "genpkey",
                    "-algorithm",
                    "EC",
                    "-pkeyopt",
                    "ec_paramgen_curve:P-256",
                ],
                None,
            )
            .unwrap();
            crate::pair_ca::write_private(&key_path, &key, 0o600).unwrap();
            let csr = crate::pair_ca::run(
                &[
                    "req",
                    "-new",
                    "-key",
                    &key_path.to_string_lossy(),
                    "-subj",
                    &format!("/CN={node}"),
                ],
                None,
            )
            .unwrap();
            let leaf =
                crate::pair_ca::sign(ca_dir, node, std::str::from_utf8(&csr).unwrap()).unwrap();
            let cert_path = dir.join(format!("{node}.crt"));
            std::fs::write(&cert_path, leaf).unwrap();
            (cert_path, key_path)
        }

        let members = [
            crate::pair_ca::Member {
                node_id: "public-node".into(),
                san: "DNS:public.pair.test".into(),
            },
            crate::pair_ca::Member {
                node_id: "service-node".into(),
                san: "IP:127.0.0.1".into(),
            },
        ];
        crate::pair_ca::create(&ca_dir, "BAFT R9 pair CA", &members).unwrap();
        let ca_cert = ca_dir.join("ca.crt");
        let crl_path = ca_dir.join("ca.crl");
        let (public_cert, public_key) = issue(&ca_dir, &nodes, "public-node");
        let (service_cert, service_key) = issue(&ca_dir, &nodes, "service-node");
        let pin = |cert: &std::path::Path| {
            let certs = crate::tls::certificates(cert).unwrap();
            hex::encode(Sha256::digest(certs[0].as_ref()))
        };
        let server_pin = pin(&public_cert);
        let service_pin = pin(&service_cert);

        let reservation = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_address = reservation.local_addr().unwrap();
        drop(reservation);
        let server_task = tokio::spawn(serve(ServerOptions {
            listen: server_address.to_string(),
            target: "127.0.0.1:9".to_owned(),
            ingress: None,
            local_id: "public-node".to_owned(),
            peer_id: "service-node".to_owned(),
            tunnel_id: "r9-revoked".to_owned(),
            direction: ConnectionDirection::Reverse,
            peer_fingerprint: service_pin,
            ca: ca_cert.clone(),
            crl: crl_path.clone(),
            cert: public_cert,
            key: public_key,
            noise: None,
            max_streams: 8,
            profile: None,
            adaptive: false,
        }));
        let mut ready = false;
        for _ in 0..100 {
            if TcpStream::connect(server_address).await.is_ok() {
                ready = true;
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        assert!(ready, "test server did not bind its TCP listener");

        let service_options = || ForwardOptions {
            listen: "127.0.0.1:0".to_owned(),
            target: None,
            remote: server_address.to_string(),
            server_name: "public.pair.test".to_owned(),
            local_id: "service-node".to_owned(),
            peer_id: "public-node".to_owned(),
            tunnel_id: "r9-revoked".to_owned(),
            direction: ConnectionDirection::Reverse,
            peer_fingerprint: server_pin.clone(),
            ca: ca_cert.clone(),
            crl: crl_path.clone(),
            cert: service_cert.clone(),
            key: service_key.clone(),
            noise: None,
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec![],
            session_rotate: None,
        };

        // Control: before revocation the very same handshake is accepted.
        let session = timeout(Duration::from_secs(10), connect_peer(&service_options()))
            .await
            .expect("pre-revocation handshake timed out")
            .unwrap_or_else(|error| {
                panic!("an issued service-node certificate must be accepted: {error:#}")
            });
        drop(session);

        // Revoke the service node's certificate in the CA database and refresh the CRL.
        let revoked = std::fs::read_to_string(&service_cert).unwrap();
        crate::pair_ca::revoke(&ca_dir, &revoked, crate::pair_ca::CRL_DAYS).unwrap();

        let attempt = timeout(Duration::from_secs(10), connect_peer(&service_options()))
            .await
            .expect("revoked-certificate handshake attempt timed out");
        let error = match attempt {
            Err(error) => error,
            Ok(_) => panic!("a revoked service-node certificate must be refused"),
        };
        // The same attribution `session_status::record_failure` writes to the diagnostics file.
        assert_eq!(
            error.downcast_ref::<Stage>(),
            Some(&Stage::SecureChannel),
            "the refusal must be attributed to the secure_channel tier, got: {error:#}"
        );
        assert!(
            tls_alert(&error),
            "the refusal must come from the TLS layer, got: {error:#}"
        );

        server_task.abort();
        let _ = server_task.await;
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn agent_uds_request_runs_probe_over_the_active_authenticated_v2_session() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!(
            "baft-probe-e2e-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let instance_dir = root.join("node-a");
        std::fs::create_dir_all(&instance_dir).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&instance_dir, std::fs::Permissions::from_mode(0o750)).unwrap();
        let socket_path = instance_dir.join("control.sock");
        let control = Arc::new(crate::integrity_probe::ProbeControl::default());
        let limiter = Arc::new(crate::integrity_probe::ProbeLimiter::default());
        let server = crate::control_socket::ControlServer::bind_for_test(
            socket_path.clone(),
            unsafe { libc::geteuid() },
            &root,
        )
        .unwrap();
        let (control_stop_tx, control_stop_rx) = watch::channel(false);
        let control_task =
            tokio::spawn(server.run(control.clone(), limiter.clone(), control_stop_rx));

        let (client_io, server_io) = duplex(256 * 1024);
        let client_session =
            Session::new_client(Box::new(client_io) as BoxedSecureStream, yamux_config(8));
        let server_session = Session::new_server(server_io, yamux_config(8));
        let target: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let slots_client = Arc::new(Semaphore::new(8));
        let slots_server = Arc::new(Semaphore::new(8));
        let peer_control = Arc::new(crate::integrity_probe::ProbeControl::default());
        let peer_limiter = Arc::new(crate::integrity_probe::ProbeLimiter::default());
        let (local_tx, local_rx) = mpsc::channel(1);
        let (client_stop_tx, client_stop_rx) = watch::channel(false);
        let (server_stop_tx, server_stop_rx) = watch::channel(false);

        let control_for_tunnel = control.clone();
        let client_task = tokio::spawn(async move {
            let mut local_rx = local_rx;
            run_forward_session_versioned(
                client_session,
                &mut local_rx,
                &slots_client,
                ConnectionDirection::Direct,
                "tunnel-uds-probe",
                "peer-b",
                crate::authorization::PROTOCOL_V2,
                control_for_tunnel,
                limiter,
                client_stop_rx,
                None,
                false,
            )
            .await
        });
        let server_mark = crate::session_status::SessionMark::open(
            "tunnel-uds-probe",
            "peer-b",
            ConnectionDirection::Direct,
        );
        let server_task = tokio::spawn(serve_streams_versioned(
            server_session,
            target,
            slots_server,
            "tunnel-uds-probe".into(),
            ConnectionDirection::Direct,
            crate::authorization::PROTOCOL_V2,
            peer_control,
            peer_limiter,
            server_stop_rx,
            None,
            false,
            server_mark,
        ));

        timeout(Duration::from_secs(2), async {
            while !control.is_active() {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();

        let response = crate::control_socket::request(&socket_path).await.unwrap();
        assert_eq!(response.result, "pass");
        assert_eq!(response.bytes, crate::integrity_probe::PROBE_BYTES);
        assert!(response.sha256_match);
        assert!(response.timestamp > 0);

        let _ = client_stop_tx.send(true);
        let _ = server_stop_tx.send(true);
        drop(local_tx);
        timeout(SHUTDOWN_TIMEOUT, client_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        timeout(SHUTDOWN_TIMEOUT, server_task)
            .await
            .unwrap()
            .unwrap();
        let _ = control_stop_tx.send(true);
        timeout(SHUTDOWN_TIMEOUT, control_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(!socket_path.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn bare_tcp_probe_is_told_apart_from_a_handshake_attempt() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(TcpStream::connect(addr).await.unwrap());
        let (probe, _) = listener.accept().await.unwrap();
        assert!(closed_without_data(&probe).await);
        let mut client = TcpStream::connect(addr).await.unwrap();
        client.write_all(&[0x16]).await.unwrap();
        let (attempt, _) = listener.accept().await.unwrap();
        assert!(!closed_without_data(&attempt).await);
    }

    #[test]
    fn destination_requires_specific_unicast_socket() {
        assert!(destination("127.0.0.1:8080").is_ok());
        assert!(destination("0.0.0.0:8080").is_err());
        assert!(destination("224.0.0.1:8080").is_err());
        assert!(destination("127.0.0.1:0").is_err());
        assert!(destination("example.invalid:8080").is_err());
    }

    #[test]
    fn tls_alerts_are_told_apart_from_protocol_refusals() {
        let alert = std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            rustls::Error::AlertReceived(rustls::AlertDescription::CertificateRevoked),
        );
        assert!(tls_alert(&anyhow::Error::from(alert).context("read")));
        assert!(!tls_alert(&anyhow::anyhow!(
            "peer rejected or returned an invalid protocol handshake"
        )));
        let eof = std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "eof");
        assert!(!tls_alert(&anyhow::Error::from(eof)));
    }

    #[test]
    fn reconnect_backoff_is_exponential_and_bounded() {
        let mut delay = INITIAL_BACKOFF;
        for _ in 0..6 {
            delay = next_backoff(delay);
        }
        assert_eq!(delay, MAX_BACKOFF);
        assert_eq!(next_backoff(delay), MAX_BACKOFF);
    }

    async fn authenticated_forwarding_case(client_id: &str, server_id: &str) {
        use rcgen::{
            BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
            KeyUsagePurpose, SanType, string::Ia5String,
        };
        use sha2::{Digest, Sha256};
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };

        let directory = std::env::temp_dir().join(format!(
            "baft-tunnel-e2e-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&directory).unwrap();

        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        let ca_key = KeyPair::generate().unwrap();
        let ca_key_pem = ca_key.serialize_pem();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();
        let issuer = Issuer::new(ca_params, ca_key);

        let mut server_params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        server_params
            .key_usages
            .push(KeyUsagePurpose::DigitalSignature);
        server_params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        server_params.subject_alt_names.push(SanType::URI(
            Ia5String::try_from(format!("urn:baft-tunnel:node:{server_id}")).unwrap(),
        ));
        server_params.use_authority_key_identifier_extension = true;
        let server_key = KeyPair::generate().unwrap();
        let server_cert = server_params.signed_by(&server_key, &issuer).unwrap();

        let mut client_params =
            CertificateParams::new(vec!["baft-test-client".to_owned()]).unwrap();
        client_params
            .key_usages
            .push(KeyUsagePurpose::DigitalSignature);
        client_params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ClientAuth,
            ExtendedKeyUsagePurpose::ServerAuth,
        ];
        client_params.subject_alt_names.push(SanType::URI(
            Ia5String::try_from(format!("urn:baft-tunnel:node:{client_id}")).unwrap(),
        ));
        client_params.use_authority_key_identifier_extension = true;
        let client_key = KeyPair::generate().unwrap();
        let client_cert = client_params.signed_by(&client_key, &issuer).unwrap();

        let ca_path = directory.join("ca.pem");
        let crl_path = directory.join("ca.crl");
        let openssl_db = directory.join("index.txt");
        let new_certs = directory.join("newcerts");
        fs::create_dir_all(&new_certs).unwrap();
        fs::write(&openssl_db, "").unwrap();
        fs::write(directory.join("serial"), "1000\n").unwrap();
        fs::write(directory.join("crlnumber"), "1000\n").unwrap();
        let openssl_config = format!(
            "[ ca ]\ndefault_ca = CA_default\n[ CA_default ]\ndatabase = {}\nnew_certs_dir = {}\ncertificate = {}\nprivate_key = {}\nserial = {}\ncrlnumber = {}\ndefault_md = sha256\ndefault_crl_days = 2\npolicy = policy_any\n[ policy_any ]\ncommonName = supplied\n",
            openssl_db.display(),
            new_certs.display(),
            directory.join("ca.pem").display(),
            directory.join("ca.key").display(),
            directory.join("serial").display(),
            directory.join("crlnumber").display()
        );
        fs::write(directory.join("openssl.cnf"), openssl_config).unwrap();
        let server_cert_path = directory.join("server.pem");
        let server_key_path = directory.join("server.key");
        let client_cert_path = directory.join("client.pem");
        let client_key_path = directory.join("client.key");
        fs::write(&ca_path, ca_cert.pem()).unwrap();
        fs::write(directory.join("ca.key"), ca_key_pem).unwrap();
        let crl_status = std::process::Command::new("openssl")
            .args(["ca", "-gencrl", "-batch", "-config"])
            .arg(directory.join("openssl.cnf"))
            .arg("-out")
            .arg(&crl_path)
            .status()
            .expect("openssl is required for CRL integration tests");
        assert!(crl_status.success(), "openssl failed to generate test CRL");
        fs::write(&server_cert_path, server_cert.pem()).unwrap();
        fs::write(&server_key_path, server_key.serialize_pem()).unwrap();
        fs::write(&client_cert_path, client_cert.pem()).unwrap();
        fs::write(&client_key_path, client_key.serialize_pem()).unwrap();

        let server_pin = hex::encode(Sha256::digest(server_cert.der().as_ref()));
        let client_pin = hex::encode(Sha256::digest(client_cert.der().as_ref()));

        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo_listener.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 1024];
                    loop {
                        let Ok(count) = stream.read(&mut buffer).await else {
                            break;
                        };
                        if count == 0 || stream.write_all(&buffer[..count]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let server_reservation = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_address = server_reservation.local_addr().unwrap();
        drop(server_reservation);
        let local_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local_address = local_listener.local_addr().unwrap();

        let direction = if client_id == "iran" {
            ConnectionDirection::Direct
        } else {
            ConnectionDirection::Reverse
        };
        let server_task = tokio::spawn(serve(ServerOptions {
            listen: server_address.to_string(),
            target: echo_address.to_string(),
            ingress: None,
            local_id: server_id.to_owned(),
            peer_id: client_id.to_owned(),
            tunnel_id: "e2e-tunnel".to_owned(),
            direction,
            peer_fingerprint: client_pin,
            ca: ca_path.clone(),
            crl: crl_path.clone(),
            cert: server_cert_path,
            key: server_key_path,
            noise: None,
            max_streams: 8,
            profile: None,
            adaptive: false,
        }));

        let mut ready = false;
        for _ in 0..100 {
            if TcpStream::connect(server_address).await.is_ok() {
                ready = true;
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        assert!(ready, "test server did not bind its TCP listener");

        let forward_options = ForwardOptions {
            listen: local_address.to_string(),
            target: None,
            remote: server_address.to_string(),
            server_name: "localhost".to_owned(),
            local_id: client_id.to_owned(),
            peer_id: server_id.to_owned(),
            tunnel_id: "e2e-tunnel".to_owned(),
            direction,
            peer_fingerprint: server_pin,
            ca: ca_path,
            crl: crl_path,
            cert: client_cert_path,
            key: client_key_path,
            noise: None,
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec![],
            session_rotate: None,
        };
        let session = timeout(Duration::from_secs(10), connect_peer(&forward_options))
            .await
            .expect("authenticated peer connection timed out")
            .expect("authenticated peer connection failed");

        let (sender, mut receiver) = mpsc::channel(8);
        let stream_slots = Arc::new(Semaphore::new(8));
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let forward_task = tokio::spawn(async move {
            run_forward_session(
                session,
                &mut receiver,
                &stream_slots,
                direction,
                "e2e-tunnel",
                "e2e-peer",
                shutdown_rx,
            )
            .await
        });

        let mut local_client = timeout(Duration::from_secs(5), TcpStream::connect(local_address))
            .await
            .expect("local test client connection timed out")
            .expect("local test client connection failed");
        let (local_stream, _) = local_listener.accept().await.unwrap();
        sender.send(local_stream).await.unwrap();

        // Exercise flow-control updates beyond the default Yamux initial window.
        let payload: Vec<u8> = (0..(2 * 1024 * 1024 + 137))
            .map(|index| (index % 251) as u8)
            .collect();
        timeout(Duration::from_secs(10), async {
            local_client.write_all(&payload).await.unwrap();
            let mut received = vec![0_u8; payload.len()];
            local_client.read_exact(&mut received).await.unwrap();
            assert_eq!(received, payload);
        })
        .await
        .expect("end-to-end forwarded payload timed out");

        drop(local_client);
        forward_task.abort();
        server_task.abort();
        echo_task.abort();
        let _ = forward_task.await;
        let _ = server_task.await;
        let _ = echo_task.await;
        fs::remove_dir_all(directory).unwrap();
    }

    /// A real per-pair CA (an OpenSSL database, as the product's own `pair_ca` builds) signing both
    /// nodes, a loopback echo target and a running TLS `serve`. The database is the point: a leaf
    /// signed here can be revoked, and `pair_ca::revoke` rewrites `ca.crl` — the exact file the
    /// serving node was started with — which is what makes the freshness question measurable
    /// without any CA service or LAB host.
    struct RevocableTlsPair {
        root: PathBuf,
        ca_dir: PathBuf,
        ca: PathBuf,
        crl: PathBuf,
        address: SocketAddr,
        server_pin: String,
        service_cert: PathBuf,
        service_key: PathBuf,
        /// The service credential exactly as issued, copied before any revocation: a replay of what
        /// was valid under the previous authorization set.
        replay_cert: PathBuf,
        replay_key: PathBuf,
        serve_task: tokio::task::JoinHandle<Result<()>>,
        echo_task: tokio::task::JoinHandle<()>,
    }

    async fn revocable_tls_pair(tag: &str) -> RevocableTlsPair {
        use sha2::{Digest, Sha256};

        let root = std::env::temp_dir().join(format!(
            "baft-revocation-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let ca_dir = root.join("pair-ca");
        let nodes = root.join("nodes");
        std::fs::create_dir_all(&nodes).unwrap();

        fn issue(
            ca_dir: &std::path::Path,
            dir: &std::path::Path,
            node: &str,
        ) -> (PathBuf, PathBuf) {
            let key_path = dir.join(format!("{node}.key"));
            let key = crate::pair_ca::run(
                &[
                    "genpkey",
                    "-algorithm",
                    "EC",
                    "-pkeyopt",
                    "ec_paramgen_curve:P-256",
                ],
                None,
            )
            .unwrap();
            crate::pair_ca::write_private(&key_path, &key, 0o600).unwrap();
            let csr = crate::pair_ca::run(
                &[
                    "req",
                    "-new",
                    "-key",
                    &key_path.to_string_lossy(),
                    "-subj",
                    &format!("/CN={node}"),
                ],
                None,
            )
            .unwrap();
            let leaf =
                crate::pair_ca::sign(ca_dir, node, std::str::from_utf8(&csr).unwrap()).unwrap();
            let cert_path = dir.join(format!("{node}.crt"));
            std::fs::write(&cert_path, leaf).unwrap();
            (cert_path, key_path)
        }

        let members = [
            crate::pair_ca::Member {
                node_id: "public-node".into(),
                san: "DNS:public.pair.test".into(),
            },
            crate::pair_ca::Member {
                node_id: "service-node".into(),
                san: "IP:127.0.0.1".into(),
            },
        ];
        crate::pair_ca::create(&ca_dir, "BAFT revocation pair CA", &members).unwrap();
        let ca = ca_dir.join("ca.crt");
        let crl = ca_dir.join("ca.crl");
        let (public_cert, public_key) = issue(&ca_dir, &nodes, "public-node");
        let (service_cert, service_key) = issue(&ca_dir, &nodes, "service-node");
        let pin = |cert: &std::path::Path| {
            let certs = crate::tls::certificates(cert).unwrap();
            hex::encode(Sha256::digest(certs[0].as_ref()))
        };
        let server_pin = pin(&public_cert);
        let service_pin = pin(&service_cert);

        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo_listener.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 1024];
                    loop {
                        let Ok(count) = stream.read(&mut buffer).await else {
                            break;
                        };
                        if count == 0 || stream.write_all(&buffer[..count]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        // Bound here and handed over, so a concurrent test's `bind(0)` cannot take the port.
        let listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listen.local_addr().unwrap();
        let serve_task = tokio::spawn(serve_versioned_prebound(
            ServerOptions {
                listen: address.to_string(),
                target: echo_address.to_string(),
                ingress: None,
                local_id: "public-node".to_owned(),
                peer_id: "service-node".to_owned(),
                tunnel_id: "revocation".to_owned(),
                direction: ConnectionDirection::Direct,
                peer_fingerprint: service_pin,
                ca: ca.clone(),
                crl: crl.clone(),
                cert: public_cert,
                key: public_key,
                noise: None,
                max_streams: 8,
                profile: None,
                adaptive: false,
            },
            PROTOCOL_V1,
            Some(listen),
            None,
        ));
        let mut ready = false;
        for _ in 0..100 {
            if TcpStream::connect(address).await.is_ok() {
                ready = true;
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        assert!(ready, "the revocation test server did not bind");

        let replay = root.join("replayed-credential");
        std::fs::create_dir_all(&replay).unwrap();
        let replay_cert = replay.join("service.crt");
        let replay_key = replay.join("service.key");
        std::fs::copy(&service_cert, &replay_cert).unwrap();
        std::fs::copy(&service_key, &replay_key).unwrap();

        RevocableTlsPair {
            root,
            ca_dir,
            ca,
            crl,
            address,
            server_pin,
            service_cert,
            service_key,
            replay_cert,
            replay_key,
            serve_task,
            echo_task,
        }
    }

    impl RevocableTlsPair {
        fn forward_options(&self, cert: &std::path::Path, key: &std::path::Path) -> ForwardOptions {
            ForwardOptions {
                listen: String::new(),
                target: None,
                remote: self.address.to_string(),
                server_name: "public.pair.test".to_owned(),
                local_id: "service-node".to_owned(),
                peer_id: "public-node".to_owned(),
                tunnel_id: "revocation".to_owned(),
                direction: ConnectionDirection::Direct,
                peer_fingerprint: self.server_pin.clone(),
                ca: self.ca.clone(),
                crl: self.crl.clone(),
                cert: cert.to_path_buf(),
                key: key.to_path_buf(),
                noise: None,
                max_streams: 8,
                profile: None,
                adaptive: false,
                backup_remotes: vec![],
                session_rotate: None,
            }
        }

        async fn dial_with(
            &self,
            cert: &std::path::Path,
            key: &std::path::Path,
        ) -> Result<TlsForward> {
            let session = timeout(
                Duration::from_secs(10),
                connect_peer(&self.forward_options(cert, key)),
            )
            .await
            .context("peer handshake timed out")??;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let local = listener.local_addr().unwrap();
            let (sender, mut receiver) = mpsc::channel::<TcpStream>(8);
            let slots = Arc::new(Semaphore::new(8));
            let (shutdown, shutdown_rx) = watch::channel(false);
            let task = tokio::spawn(async move {
                run_forward_session(
                    session,
                    &mut receiver,
                    &slots,
                    ConnectionDirection::Direct,
                    "revocation",
                    "public-node",
                    shutdown_rx,
                )
                .await
            });
            Ok(TlsForward {
                local,
                sender,
                listener,
                _shutdown: shutdown,
                task,
            })
        }

        async fn dial(&self) -> Result<TlsForward> {
            self.dial_with(&self.service_cert, &self.service_key).await
        }

        /// Revoke the service node's certificate in the CA database; the CA rewrites `ca.crl`,
        /// which is the file this serving node was started with.
        fn revoke_service(&self) -> String {
            let pem = std::fs::read_to_string(&self.service_cert).unwrap();
            crate::pair_ca::revoke(&self.ca_dir, &pem, crate::pair_ca::CRL_DAYS).expect("revoke")
        }

        async fn stop(self) {
            self.serve_task.abort();
            self.echo_task.abort();
            let _ = self.serve_task.await;
            let _ = self.echo_task.await;
            let _ = std::fs::remove_dir_all(self.root);
        }
    }

    struct TlsForward {
        local: SocketAddr,
        sender: mpsc::Sender<TcpStream>,
        listener: TcpListener,
        _shutdown: watch::Sender<bool>,
        task: tokio::task::JoinHandle<Result<()>>,
    }

    impl TlsForward {
        async fn open(&self) -> TcpStream {
            let client = TcpStream::connect(self.local)
                .await
                .expect("connect to the forwarder's local listener");
            let (accepted, _) = timeout(Duration::from_secs(5), self.listener.accept())
                .await
                .expect("the local listener did not accept")
                .expect("accept the local connection");
            timeout(Duration::from_secs(5), self.sender.send(accepted))
                .await
                .expect("the supervisor queue is stuck")
                .expect("hand the connection to the supervisor");
            client
        }

        async fn echo(&self, payload: &[u8]) {
            let mut stream = self.open().await;
            echo_exact(&mut stream, payload, Duration::from_secs(20)).await;
        }

        async fn stop(self) {
            let _ = self._shutdown.send(true);
            self.task.abort();
            let _ = self.task.await;
        }
    }

    /// **SIMULATED.** Revocation applied to an *already established* Direct/TLS session, and to the
    /// next establishment from the same peer. The CA is real (an OpenSSL database), the session is
    /// the product's own `serve` + forwarding supervisor over TLS 1.3 mutual auth, and the revocation
    /// is the product's own `pair_ca::revoke`, which rewrites the CRL file the serving node was
    /// started with. What it pins is the documented horizon rather than a hoped-for one: rustls
    /// verifies the peer at handshake time, so the live session keeps carrying on the credential it
    /// presented, while the following handshake is refused at the secure channel — no session, no
    /// stream, no bytes. Loopback simulation on one host; no LAB and no claim about real paths.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn revoked_peer_keeps_carrying_on_the_live_direct_session_and_the_next_establishment_is_refused()
     {
        let pair = revocable_tls_pair("live-session").await;
        let forward = pair
            .dial()
            .await
            .expect("an issued service-node certificate must establish a session");
        let payload: Vec<u8> = (0..(64 * 1024 + 3)).map(|i| (i % 251) as u8).collect();
        forward.echo(&payload).await;

        let crl = pair.revoke_service();
        assert!(
            crl.contains("BEGIN X509 CRL"),
            "revocation must return a refreshed CRL, got {} bytes",
            crl.len()
        );

        // The established session was authorized at handshake time and is not re-evaluated: it
        // keeps carrying on the credential it presented. This is the documented horizon, asserted
        // rather than assumed.
        forward.echo(&payload).await;
        println!(
            "REVOCATION_LIVE_SESSION result=carried streams=2 payload_bytes={}",
            payload.len() * 2
        );

        // The next establishment is refused: the serving node reloads the refreshed CRL for new
        // connections, and rustls answers with a revoked-certificate alert before any yamux frame.
        let error = pair
            .dial()
            .await
            .err()
            .expect("a revoked service-node certificate must not establish a new session");
        // Which tier the failure is filed under depends on when the server's fatal alert lands (TLS
        // 1.3 lets it arrive after the client's handshake completes), so the tier is not asserted;
        // the claim is that the same material that established a session a moment ago cannot do it
        // now, and that a second attempt is refused too.
        println!("REVOCATION_NEXT_ESTABLISHMENT result=refused error={error:#}");
        let retried = pair
            .dial()
            .await
            .err()
            .expect("a second attempt with the revoked certificate must also be refused");
        println!("REVOCATION_NEXT_ESTABLISHMENT_RETRY result=refused error={retried:#}");

        forward.stop().await;
        pair.stop().await;
    }

    /// **SIMULATED.** A credential that was valid under the previous authorization set cannot be
    /// replayed after it. The service credential is copied before the revocation, the peer is then
    /// revoked, and a fresh establishment with the *saved* files is attempted against the same, still
    /// running serving node: it must be refused at the secure channel. No new session is created and
    /// no byte of application data can be carried on one. Loopback simulation; a LAB run is not
    /// performed and no claim is made about it.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn credentials_saved_before_a_revocation_cannot_be_replayed_after_it() {
        let pair = revocable_tls_pair("replay").await;
        let replay_cert = pair.replay_cert.clone();
        let replay_key = pair.replay_key.clone();

        // Control: the saved material establishes a session and carries a record before the
        // revocation, so the only thing that changes between the two attempts is the authorization
        // set.
        let control = pair
            .dial_with(&replay_cert, &replay_key)
            .await
            .expect("the saved credential must work before the revocation");
        control.echo(b"valid-before-revocation").await;
        control.stop().await;

        pair.revoke_service();

        let error = pair
            .dial_with(&replay_cert, &replay_key)
            .await
            .err()
            .expect("a saved credential must not resume after its certificate was revoked");
        println!("REVOCATION_REPLAY result=refused error={error:#}");
        let retried = pair
            .dial_with(&replay_cert, &replay_key)
            .await
            .err()
            .expect("a second replay must also be refused");
        println!("REVOCATION_REPLAY_RETRY result=refused error={retried:#}");

        pair.stop().await;
    }

    #[tokio::test]
    async fn authenticated_tcp_tls_forwarding_works_with_each_side_as_dialer() {
        authenticated_forwarding_case("iran", "abroad").await;
        authenticated_forwarding_case("abroad", "iran").await;
    }

    /// ADR-0040 end to end through the real serve/forward loops: the TCP link between the two
    /// nodes is cut twice mid-transfer and the echoed bytes still match exactly.
    #[tokio::test]
    async fn v3_stream_survives_two_link_cuts_through_the_real_loops() {
        let directory = std::env::temp_dir().join(format!(
            "baft-resume-e2e-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let server_key = directory.join("server.noise");
        let client_key = directory.join("client.noise");
        let server_public = crate::engine::write_noise_keypair(&server_key).unwrap();
        let client_public = crate::engine::write_noise_keypair(&client_key).unwrap();
        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo_listener.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 4096];
                    while let Ok(count) = stream.read(&mut buffer).await {
                        if count == 0 || stream.write_all(&buffer[..count]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let reservation = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_address = reservation.local_addr().unwrap();
        drop(reservation);
        let server_task = tokio::spawn(serve_versioned(
            ServerOptions {
                listen: server_address.to_string(),
                target: echo_address.to_string(),
                ingress: None,
                local_id: "abroad".to_owned(),
                peer_id: "iran".to_owned(),
                tunnel_id: "resume-e2e".to_owned(),
                direction: ConnectionDirection::Direct,
                peer_fingerprint: String::new(),
                ca: PathBuf::new(),
                crl: PathBuf::new(),
                cert: PathBuf::new(),
                key: server_key.clone(),
                noise: Some(NoiseSettings {
                    private_key: server_key,
                    peer_public: client_public,
                }),
                max_streams: 8,
                profile: None,
                adaptive: false,
            },
            PROTOCOL_V3,
        ));
        for _ in 0..100 {
            if TcpStream::connect(server_address).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        // A TCP relay between the nodes that the test can sever.
        let relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay_address = relay.local_addr().unwrap();
        let links: Arc<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>> = Arc::default();
        let relay_links = links.clone();
        let relay_connections = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let relay_count = relay_connections.clone();
        let relay_task = tokio::spawn(async move {
            loop {
                let Ok((mut inbound, _)) = relay.accept().await else {
                    break;
                };
                let Ok(mut outbound) = TcpStream::connect(server_address).await else {
                    continue;
                };
                let task = tokio::spawn(async move {
                    let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                });
                relay_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                relay_links.lock().unwrap().push(task);
            }
        });
        let options = ForwardOptions {
            listen: "127.0.0.1:0".to_owned(),
            target: None,
            remote: relay_address.to_string(),
            server_name: String::new(),
            local_id: "iran".to_owned(),
            peer_id: "abroad".to_owned(),
            tunnel_id: "resume-e2e".to_owned(),
            direction: ConnectionDirection::Direct,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: client_key.clone(),
            noise: Some(NoiseSettings {
                private_key: client_key,
                peer_public: server_public,
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec![],
            session_rotate: None,
        };
        let (sender, receiver) = mpsc::channel(8);
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let supervisor = tokio::spawn(supervise_forward_resume(
            options,
            receiver,
            watch::channel(0usize).0,
            shutdown_rx,
        ));
        let local_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local_address = local_listener.local_addr().unwrap();
        let client = TcpStream::connect(local_address).await.unwrap();
        let (accepted, _) = local_listener.accept().await.unwrap();
        sender.send(accepted).await.unwrap();

        let total = 3 * 1024 * 1024;
        let payload: Vec<u8> = (0..total)
            .map(|i| ((i * 7 + i / 251) % 256) as u8)
            .collect();
        let (mut read_half, mut write_half) = client.into_split();
        let to_send = payload.clone();
        let writer = tokio::spawn(async move {
            for chunk in to_send.chunks(16 * 1024) {
                write_half.write_all(chunk).await.unwrap();
                sleep(Duration::from_millis(20)).await;
            }
            write_half
        });
        let reader = tokio::spawn(async move {
            let mut received = vec![0_u8; total];
            read_half.read_exact(&mut received).await.unwrap();
            received
        });
        for _ in 0..2 {
            sleep(Duration::from_millis(1000)).await;
            assert!(!writer.is_finished(), "transfer ended before the cut");
            for task in links.lock().unwrap().drain(..) {
                task.abort();
            }
        }
        let received = timeout(Duration::from_secs(60), reader)
            .await
            .expect("echo did not finish after two cuts")
            .unwrap();
        assert!(received == payload, "echoed bytes differ after resume");
        assert!(
            relay_connections.load(std::sync::atomic::Ordering::SeqCst) >= 3,
            "the link was not re-established after each cut"
        );
        let _ = writer.await;
        supervisor.abort();
        server_task.abort();
        relay_task.abort();
        echo_task.abort();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn session_rotation_keeps_old_streams_alive_and_serves_new_ones() {
        let directory = std::env::temp_dir().join(format!(
            "baft-rotate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let server_key = directory.join("server.noise");
        let client_key = directory.join("client.noise");
        let server_public = crate::engine::write_noise_keypair(&server_key).unwrap();
        let client_public = crate::engine::write_noise_keypair(&client_key).unwrap();
        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo_listener.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 1024];
                    while let Ok(count) = stream.read(&mut buffer).await {
                        if count == 0 || stream.write_all(&buffer[..count]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let reservation = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_address = reservation.local_addr().unwrap();
        drop(reservation);
        let direction = ConnectionDirection::Direct;
        let server_task = tokio::spawn(serve(ServerOptions {
            listen: server_address.to_string(),
            target: echo_address.to_string(),
            ingress: None,
            local_id: "abroad".to_owned(),
            peer_id: "iran".to_owned(),
            tunnel_id: "rotate".to_owned(),
            direction,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: server_key.clone(),
            noise: Some(NoiseSettings {
                private_key: server_key,
                peer_public: client_public,
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
        }));
        for _ in 0..100 {
            if TcpStream::connect(server_address).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let options = ForwardOptions {
            listen: "127.0.0.1:0".to_owned(),
            target: None,
            remote: server_address.to_string(),
            server_name: String::new(),
            local_id: "iran".to_owned(),
            peer_id: "abroad".to_owned(),
            tunnel_id: "rotate".to_owned(),
            direction,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: client_key.clone(),
            noise: Some(NoiseSettings {
                private_key: client_key,
                peer_public: server_public,
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec![],
            session_rotate: Some(Duration::from_secs(1)),
        };
        let (sender, receiver) = mpsc::channel(8);
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let before = ROTATIONS_COMPLETED.load(std::sync::atomic::Ordering::SeqCst);
        let supervisor = tokio::spawn(supervise_forward(
            options,
            receiver,
            Arc::new(Semaphore::new(8)),
            watch::channel(0usize).0,
            PROTOCOL_V1,
            Arc::new(crate::integrity_probe::ProbeControl::default()),
            Arc::new(crate::integrity_probe::ProbeLimiter::default()),
            shutdown_rx,
        ));
        let local_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local_address = local_listener.local_addr().unwrap();
        async fn open(
            sender: &mpsc::Sender<TcpStream>,
            listener: &TcpListener,
            address: SocketAddr,
        ) -> TcpStream {
            let client = TcpStream::connect(address).await.unwrap();
            let (accepted, _) = listener.accept().await.unwrap();
            sender.send(accepted).await.unwrap();
            client
        }
        async fn echo(stream: &mut TcpStream, byte: u8) {
            let payload = vec![byte; 4096];
            timeout(Duration::from_secs(10), async {
                stream.write_all(&payload).await.unwrap();
                let mut received = vec![0_u8; payload.len()];
                stream.read_exact(&mut received).await.unwrap();
                assert_eq!(received, payload);
            })
            .await
            .expect("echo through the tunnel timed out");
        }
        // A stream opened before the first rotation must survive it (make before break).
        let mut early = open(&sender, &local_listener, local_address).await;
        echo(&mut early, 1).await;
        let mut waited = 0;
        while ROTATIONS_COMPLETED.load(std::sync::atomic::Ordering::SeqCst) < before + 2
            && waited < 200
        {
            sleep(Duration::from_millis(100)).await;
            waited += 1;
        }
        assert!(
            ROTATIONS_COMPLETED.load(std::sync::atomic::Ordering::SeqCst) >= before + 2,
            "the session was not rotated twice within 20 s"
        );
        echo(&mut early, 2).await;
        let mut late = open(&sender, &local_listener, local_address).await;
        echo(&mut late, 3).await;
        drop(early);
        drop(late);
        supervisor.abort();
        server_task.abort();
        echo_task.abort();
        let _ = supervisor.await;
        let _ = server_task.await;
        let _ = echo_task.await;
        std::fs::remove_dir_all(directory).unwrap();
    }

    // -----------------------------------------------------------------------
    // P2: Direct stall detection, rotation and soak. Label: SIMULATED path.
    //
    // A userspace TCP relay on loopback stands in for the path between the Direct dialer and the
    // server. It can stop carrying bytes (a black-holed flow) or carry them at a slow, steady rate
    // (a slow link). Ordinary TCP sockets only: no CAP_NET_ADMIN, no tc/netem, no raw sockets, no
    // privileges, no firewall/route/sysctl change. Nothing below measures a real path or the
    // two-host LAB; every result is SIMULATED (ADR-0049, ADR-0041) and reflected in
    // docs/P2_DIRECT_STALL_ROTATION_SOAK.md.
    // -----------------------------------------------------------------------

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum LinkMode {
        Forward = 0,
        /// Stop carrying bytes in both directions: each sender's window fills and its oldest
        /// unacknowledged data ages, which is the dead-path condition the kernel timer watches.
        Stall = 1,
        /// Carry every byte, but at about 100 KiB/s, so the link is slow while always progressing.
        Trickle = 2,
        /// Carry every byte with a fixed latency plus per-chunk jitter, in small segments: a path
        /// whose delay varies rather than a clean loopback.
        Impair = 3,
    }

    struct LinkState {
        mode: AtomicU8,
        accepted: AtomicUsize,
        closed: AtomicUsize,
        bytes_up: std::sync::atomic::AtomicU64,
        bytes_down: std::sync::atomic::AtomicU64,
        /// Constant one-way latency added to every carried segment, in milliseconds.
        delay_ms: std::sync::atomic::AtomicU64,
        /// Upper bound of the extra per-segment delay drawn uniformly from 0..=jitter_ms.
        jitter_ms: std::sync::atomic::AtomicU64,
        /// How many bytes are written per step in `Impair` mode (a segmentation granularity).
        segment_bytes: std::sync::atomic::AtomicU64,
        /// Bumped to tear down every carrier of the previous generation at once: the abrupt path
        /// change a NAT rebinding or a middlebox reset produces.
        reset_seq: std::sync::atomic::AtomicU64,
    }

    impl LinkState {
        fn mode(&self) -> LinkMode {
            match self.mode.load(AtomicOrdering::SeqCst) {
                1 => LinkMode::Stall,
                2 => LinkMode::Trickle,
                3 => LinkMode::Impair,
                _ => LinkMode::Forward,
            }
        }

        fn delay(&self) -> Duration {
            Duration::from_millis(self.delay_ms.load(AtomicOrdering::SeqCst))
        }

        /// A fresh draw per carried segment, so successive segments take different times. `OsRng`
        /// keeps this out of the global thread RNG's state.
        fn jitter_sample(&self) -> u64 {
            let bound = self.jitter_ms.load(AtomicOrdering::SeqCst);
            if bound == 0 {
                0
            } else {
                u64::from(OsRng.next_u32()) % (bound + 1)
            }
        }

        fn segment(&self) -> usize {
            self.segment_bytes.load(AtomicOrdering::SeqCst).max(1) as usize
        }

        fn reset_seq(&self) -> u64 {
            self.reset_seq.load(AtomicOrdering::SeqCst)
        }
    }

    /// The simulated path: `forward` dials `address`, every accepted connection is relayed to the
    /// server address given at start.
    struct SimulatedLink {
        address: SocketAddr,
        state: Arc<LinkState>,
        task: tokio::task::JoinHandle<()>,
    }

    impl SimulatedLink {
        async fn start(upstream: SocketAddr) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind the simulated link");
            let address = listener.local_addr().expect("simulated link address");
            let state = Arc::new(LinkState {
                mode: AtomicU8::new(LinkMode::Forward as u8),
                accepted: AtomicUsize::new(0),
                closed: AtomicUsize::new(0),
                bytes_up: std::sync::atomic::AtomicU64::new(0),
                bytes_down: std::sync::atomic::AtomicU64::new(0),
                delay_ms: std::sync::atomic::AtomicU64::new(0),
                jitter_ms: std::sync::atomic::AtomicU64::new(0),
                segment_bytes: std::sync::atomic::AtomicU64::new(1024),
                reset_seq: std::sync::atomic::AtomicU64::new(0),
            });
            let for_task = state.clone();
            let task = tokio::spawn(async move {
                loop {
                    let Ok((down, _)) = listener.accept().await else {
                        return;
                    };
                    // A real black-holed flow does not acknowledge what it swallows. A userspace
                    // relay that merely stops reading would still ACK into its (auto-tuned, multi-
                    // megabyte) receive buffer, which is a different failure. An unprivileged
                    // SO_RCVBUF keeps the window small so the sender's bytes stay unacknowledged,
                    // which is the condition `engine::TCP_USER_TIMEOUT` exists for.
                    shrink_receive_buffer(&down, 8 * 1024);
                    for_task.accepted.fetch_add(1, AtomicOrdering::SeqCst);
                    let Ok(up) = TcpStream::connect(upstream).await else {
                        for_task.closed.fetch_add(1, AtomicOrdering::SeqCst);
                        continue;
                    };
                    let state = for_task.clone();
                    let generation = for_task.reset_seq();
                    tokio::spawn(async move {
                        relay(down, up, state.clone(), generation).await;
                        state.closed.fetch_add(1, AtomicOrdering::SeqCst);
                    });
                }
            });
            Self {
                address,
                state,
                task,
            }
        }

        fn set_mode(&self, mode: LinkMode) {
            self.state.mode.store(mode as u8, AtomicOrdering::SeqCst);
        }

        /// Latency, jitter and write granularity for `LinkMode::Impair`.
        fn impair(&self, delay: Duration, jitter_ms: u64, segment_bytes: usize) {
            self.state
                .delay_ms
                .store(delay.as_millis() as u64, AtomicOrdering::SeqCst);
            self.state
                .jitter_ms
                .store(jitter_ms, AtomicOrdering::SeqCst);
            self.state
                .segment_bytes
                .store(segment_bytes.max(1) as u64, AtomicOrdering::SeqCst);
        }

        /// Tear down every carrier this path is currently carrying. A supervisor that is not
        /// watching its session has to notice and redial, exactly as after a path reset.
        fn force_reset(&self) {
            self.state.reset_seq.fetch_add(1, AtomicOrdering::SeqCst);
        }

        fn accepted(&self) -> usize {
            self.state.accepted.load(AtomicOrdering::SeqCst)
        }

        fn closed(&self) -> usize {
            self.state.closed.load(AtomicOrdering::SeqCst)
        }

        /// Connections this path is carrying right now; a leak shows up as a number that never
        /// returns to the tunnel's one live session.
        fn live(&self) -> usize {
            self.accepted().saturating_sub(self.closed())
        }

        fn bytes_up(&self) -> u64 {
            self.state.bytes_up.load(AtomicOrdering::Relaxed)
        }

        fn bytes_down(&self) -> u64 {
            self.state.bytes_down.load(AtomicOrdering::Relaxed)
        }
    }

    /// Unprivileged per-socket option (allowed by ADR-0046 constraint 1's spirit: no privilege, no
    /// global state). Only the simulator's own sockets are touched.
    #[cfg(target_os = "linux")]
    fn shrink_receive_buffer(socket: &TcpStream, bytes: i32) {
        use std::os::fd::AsRawFd;
        let fd = socket.as_raw_fd();
        // SAFETY: `fd` is a live socket owned by `socket` for this call and `bytes` is a c_int
        // passed by pointer with its exact size.
        let rc = unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_RCVBUF,
                (&bytes as *const libc::c_int).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        assert_eq!(
            rc,
            0,
            "SO_RCVBUF on the simulated path: {}",
            std::io::Error::last_os_error()
        );
    }
    #[cfg(not(target_os = "linux"))]
    fn shrink_receive_buffer(_socket: &TcpStream, _bytes: i32) {}

    async fn relay(down: TcpStream, up: TcpStream, state: Arc<LinkState>, generation: u64) {
        let (down_read, down_write) = down.into_split();
        let (up_read, up_write) = up.into_split();
        let upward = pump(down_read, up_write, state.clone(), true, generation);
        let downward = pump(up_read, down_write, state.clone(), false, generation);
        let _ = tokio::join!(upward, downward);
    }

    async fn pump(
        mut read: tokio::net::tcp::OwnedReadHalf,
        mut write: tokio::net::tcp::OwnedWriteHalf,
        state: Arc<LinkState>,
        up: bool,
        generation: u64,
    ) {
        let mut buffer = vec![0_u8; 16 * 1024];
        loop {
            while state.mode() == LinkMode::Stall {
                sleep(Duration::from_millis(20)).await;
            }
            // A forced reset ends every carrier of the previous generation at once, the way a path
            // change does: the supervisor must notice the dead session and redial.
            if state.reset_seq() > generation {
                return;
            }
            let read = match timeout(Duration::from_millis(50), read.read(&mut buffer)).await {
                Ok(Ok(0)) | Ok(Err(_)) => return,
                Ok(Ok(read)) => read,
                Err(_) => continue,
            };
            match state.mode() {
                LinkMode::Stall => continue,
                LinkMode::Trickle => {
                    for chunk in buffer[..read].chunks(1024) {
                        while state.mode() == LinkMode::Stall {
                            sleep(Duration::from_millis(20)).await;
                        }
                        if write.write_all(chunk).await.is_err() {
                            return;
                        }
                        // About 100 KiB/s per direction: slow, but every byte is acknowledged.
                        sleep(Duration::from_millis(10)).await;
                    }
                }
                LinkMode::Impair => {
                    // Latency plus a fresh jitter draw per segment, written in small pieces so the
                    // peer sees payload arrive in many segments instead of MSS-sized runs. A
                    // userspace relay cannot drop or reorder a byte stream; loss and reordering
                    // need a packet-level shaper and are recorded as UNKNOWN in the P2 document.
                    let segment = state.segment();
                    for chunk in buffer[..read].chunks(segment) {
                        if state.reset_seq() > generation {
                            return;
                        }
                        let delay = state.delay() + Duration::from_millis(state.jitter_sample());
                        if !delay.is_zero() {
                            sleep(delay).await;
                        }
                        if write.write_all(chunk).await.is_err() {
                            return;
                        }
                    }
                }
                LinkMode::Forward => {
                    if write.write_all(&buffer[..read]).await.is_err() {
                        return;
                    }
                }
            }
            let counter = if up {
                &state.bytes_up
            } else {
                &state.bytes_down
            };
            counter.fetch_add(read as u64, AtomicOrdering::Relaxed);
        }
    }

    /// One Direct server with a loopback echo target, and the Noise key material the tunnels use.
    struct DirectServer {
        address: SocketAddr,
        dir: PathBuf,
        client_key: PathBuf,
        server_public: String,
        echo_task: tokio::task::JoinHandle<()>,
        server_task: tokio::task::JoinHandle<Result<()>>,
    }

    async fn direct_server(tag: &str) -> DirectServer {
        let dir = std::env::temp_dir().join(format!(
            "baft-direct-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let server_key = dir.join("server.noise");
        let client_key = dir.join("client.noise");
        let server_public = crate::engine::write_noise_keypair(&server_key).unwrap();
        let client_public = crate::engine::write_noise_keypair(&client_key).unwrap();

        let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = echo.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = vec![0_u8; 16 * 1024];
                    loop {
                        match stream.read(&mut buffer).await {
                            Ok(0) | Err(_) => break,
                            Ok(read) => {
                                if stream.write_all(&buffer[..read]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });

        // Bound here and handed over: `cargo test` runs many of these at once, and a port that was
        // reserved and dropped is the one another test's `bind(0)` picks next.
        let listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listen.local_addr().unwrap();
        let options = ServerOptions {
            listen: address.to_string(),
            target: target.to_string(),
            ingress: None,
            local_id: "abroad".to_owned(),
            peer_id: "iran".to_owned(),
            tunnel_id: "rotate".to_owned(),
            direction: ConnectionDirection::Direct,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: server_key.clone(),
            noise: Some(NoiseSettings {
                private_key: server_key.clone(),
                peer_public: client_public,
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
        };
        let server_task = tokio::spawn(serve_versioned_prebound(
            options,
            PROTOCOL_V1,
            Some(listen),
            None,
        ));
        for _ in 0..100 {
            if TcpStream::connect(address).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        DirectServer {
            address,
            dir,
            client_key,
            server_public,
            echo_task,
            server_task,
        }
    }

    /// A forwarding supervisor dialing through one simulated path, with the local listener its
    /// connections are handed to (the same shape the real accept loop has).
    struct DirectTunnel {
        local: SocketAddr,
        sender: mpsc::Sender<TcpStream>,
        listener: TcpListener,
        link: SimulatedLink,
        // Kept alive for as long as the tunnel runs: a closed watch channel ends the supervisor.
        _shutdown: watch::Sender<bool>,
        task: tokio::task::JoinHandle<()>,
    }

    async fn direct_tunnel(server: &DirectServer, rotate: Option<Duration>) -> DirectTunnel {
        let link = SimulatedLink::start(server.address).await;
        let options = ForwardOptions {
            listen: "127.0.0.1:0".to_owned(),
            target: None,
            remote: link.address.to_string(),
            server_name: String::new(),
            local_id: "iran".to_owned(),
            peer_id: "abroad".to_owned(),
            tunnel_id: "rotate".to_owned(),
            direction: ConnectionDirection::Direct,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: server.client_key.clone(),
            noise: Some(NoiseSettings {
                private_key: server.client_key.clone(),
                peer_public: server.server_public.clone(),
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec![],
            session_rotate: rotate,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = listener.local_addr().unwrap();
        let (sender, receiver) = mpsc::channel(64);
        let (shutdown, shutdown_rx) = watch::channel(false);
        let task = tokio::spawn(supervise_forward(
            options,
            receiver,
            Arc::new(Semaphore::new(8)),
            watch::channel(0usize).0,
            PROTOCOL_V1,
            Arc::new(crate::integrity_probe::ProbeControl::default()),
            Arc::new(crate::integrity_probe::ProbeLimiter::default()),
            shutdown_rx,
        ));
        DirectTunnel {
            local,
            sender,
            listener,
            link,
            _shutdown: shutdown,
            task,
        }
    }

    impl DirectTunnel {
        /// Open a user connection through the tunnel: connect to the local listener, hand the
        /// accepted socket to the supervisor and keep the client end.
        async fn open(&self) -> TcpStream {
            let client = TcpStream::connect(self.local)
                .await
                .expect("connect to the tunnel's local listener");
            let (accepted, _) = timeout(Duration::from_secs(5), self.listener.accept())
                .await
                .expect("the local listener did not accept")
                .expect("accept the local connection");
            timeout(Duration::from_secs(5), self.sender.send(accepted))
                .await
                .expect("the supervisor queue is stuck")
                .expect("hand the connection to the supervisor");
            client
        }

        async fn stop(self) {
            let _ = self._shutdown.send(true);
            self.task.abort();
            self.link.task.abort();
            let _ = self.task.await;
        }
    }

    async fn echo_exact(stream: &mut TcpStream, payload: &[u8], budget: Duration) {
        timeout(budget, async {
            stream
                .write_all(payload)
                .await
                .expect("write through the tunnel");
            let mut received = vec![0_u8; payload.len()];
            stream
                .read_exact(&mut received)
                .await
                .expect("read the echo back through the tunnel");
            assert_eq!(received, payload, "echoed bytes differ");
        })
        .await
        .expect("the echo did not complete inside its budget");
    }

    /// Wait for `count` completed rotations, or the budget. Returns how many happened meanwhile.
    async fn wait_for_rotations(count: usize, budget: Duration) -> usize {
        let before = ROTATIONS_COMPLETED.load(AtomicOrdering::SeqCst);
        let deadline = std::time::Instant::now() + budget;
        while ROTATIONS_COMPLETED.load(AtomicOrdering::SeqCst) < before + count
            && std::time::Instant::now() < deadline
        {
            sleep(Duration::from_millis(50)).await;
        }
        ROTATIONS_COMPLETED.load(AtomicOrdering::SeqCst) - before
    }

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
    /// Resident set size in KiB, a coarse leak signal (Linux only).
    #[cfg(target_os = "linux")]
    fn rss_kib() -> u64 {
        let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
        let pages: u64 = statm
            .split_whitespace()
            .nth(1)
            .and_then(|field| field.parse().ok())
            .unwrap_or(0);
        pages * 4
    }
    #[cfg(not(target_os = "linux"))]
    fn rss_kib() -> u64 {
        0
    }

    /// **SIMULATED.** Direct stall detection with a slow-but-progressing link as the
    /// false-positive control. The stalled path stops carrying bytes; the trickling path carries
    /// every byte at about 100 KiB/s. Both run on one loopback server at the same time, so the
    /// contrast is measured at the same instant.
    ///
    /// Which bound this can observe, stated honestly: a userspace relay cannot drop in-flight TCP
    /// segments, so stopping it produces a zero-window freeze, not packet loss. The kernel's 20 s
    /// `TCP_USER_TIMEOUT` is a retransmission bound and is not what ends a zero-window freeze;
    /// Yamux's fixed 30 s ping timeout is, and after the 10 s stream drain the documented end-to-end
    /// window is 30-45 s. The 20 s kernel bound is therefore UNKNOWN in simulation (it needs a path
    /// that drops packets, i.e. a LAB or privileged netem). What this pins is the observable
    /// detector and the false-positive control.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn direct_stall_is_detected_within_the_documented_bound_and_a_slow_path_survives() {
        let server = direct_server("stall").await;
        let stalled = direct_tunnel(&server, None).await;
        let slow = direct_tunnel(&server, None).await;

        let mut cold = stalled.open().await;
        echo_exact(&mut cold, b"stall-warmup", Duration::from_secs(15)).await;
        let mut trickling = slow.open().await;
        echo_exact(&mut trickling, b"slow-warmup", Duration::from_secs(15)).await;
        // What a tunnel owes after warmup is exactly one live carrier. `accepted()` is a history
        // counter, and a starved runner can make the supervisor give up on its first session and
        // redial, which is correct behaviour and not a second carrier. Two carriers live at the
        // same time would be one, and that is what these check.
        assert_eq!(
            stalled.link.live(),
            1,
            "the stalled tunnel held {} carriers after warmup",
            stalled.link.live()
        );
        assert_eq!(
            slow.link.live(),
            1,
            "the slow tunnel held {} carriers after warmup",
            slow.link.live()
        );
        // Both counters are taken from here, so the detector below is credited for one redial and
        // no more, and the slow control is still held to "not redialed at all" across the stall.
        let stalled_dials = stalled.link.accepted();
        let slow_dials = slow.link.accepted();

        slow.link.set_mode(LinkMode::Trickle);
        sleep(Duration::from_millis(150)).await;

        // Black-hole the first path, then give it more than its window can hold so transmitted
        // bytes stay unacknowledged and the kernel dead-peer bound has something to measure.
        stalled.link.set_mode(LinkMode::Stall);
        let bulk = vec![0x5a_u8; 2 * 1024 * 1024];
        timeout(Duration::from_secs(10), cold.write_all(&bulk))
            .await
            .expect("queueing the bulk write before the stall timed out")
            .expect("queue the bulk write");
        let stalled_at = std::time::Instant::now();

        // While the stalled path sits there, the trickling path must keep completing round trips.
        let mut trickle_round_trips = 0usize;
        let mut detected = None;
        while stalled_at.elapsed() < crate::engine::TCP_USER_TIMEOUT + Duration::from_secs(25) {
            echo_exact(&mut trickling, b"trickle", Duration::from_secs(20)).await;
            trickle_round_trips += 1;
            if stalled.link.accepted() > stalled_dials {
                detected = Some(stalled_at.elapsed());
                break;
            }
            sleep(Duration::from_millis(250)).await;
        }

        let detected = detected.unwrap_or_else(|| {
            panic!(
                "the black-holed Direct session was not declared dead within {:?} (documented window: the 20 s kernel bound or the 30-45 s Yamux fallback); the dialer never redialed",
                stalled_at.elapsed()
            )
        });
        assert!(
            detected + Duration::from_secs(8) >= crate::engine::TCP_USER_TIMEOUT,
            "the stalled session ended after only {detected:?}, inside the {:?} kernel bound: a healthy but quiet path would be torn down early",
            crate::engine::TCP_USER_TIMEOUT
        );
        assert!(
            detected <= Duration::from_secs(50),
            "stall detection took {detected:?}: the documented end-to-end window is the 30 s Yamux ping timeout (30-45 s with the stream drain), and 50 s is that plus slack"
        );
        assert!(
            trickle_round_trips >= 5,
            "the slow control path completed only {trickle_round_trips} round trips while the stalled one was being detected"
        );
        assert_eq!(
            slow.link.accepted(),
            slow_dials,
            "the slow-but-progressing path was redialed: the dead-peer bound fired on a link that never stopped making progress"
        );
        echo_exact(&mut trickling, b"slow-still-alive", Duration::from_secs(15)).await;

        // Bring the path back: the supervisor must reconnect and serve new connections again.
        stalled.link.set_mode(LinkMode::Forward);
        let mut recovered = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(45);
        while std::time::Instant::now() < deadline {
            let mut stream = stalled.open().await;
            let outcome = timeout(Duration::from_secs(8), async {
                stream.write_all(b"after-stall").await?;
                let mut echo = [0_u8; 11];
                stream.read_exact(&mut echo).await?;
                Ok::<bool, std::io::Error>(echo == *b"after-stall")
            })
            .await;
            if matches!(outcome, Ok(Ok(true))) {
                recovered = true;
                break;
            }
            sleep(Duration::from_millis(500)).await;
        }
        assert!(
            recovered,
            "the Direct tunnel did not recover and serve a new connection after the simulated path came back"
        );

        assert!(
            stalled.link.bytes_up() > 0 && slow.link.bytes_up() > 0,
            "both paths must have carried bytes"
        );
        assert!(
            stalled.link.bytes_down() > 0 && slow.link.bytes_down() > 0,
            "both paths must have carried replies"
        );
        stalled.stop().await;
        slow.stop().await;
        server.server_task.abort();
        server.echo_task.abort();
        let _ = std::fs::remove_dir_all(&server.dir);
    }

    /// **SIMULATED.** Rotation and stall/rotate soak, run in its own process so the descriptor,
    /// thread and memory readings belong to this work and not to the other tests running in the
    /// binary. The rotation phase keeps one stream open across several rotations and checks every
    /// record arrives exactly once and in order; the stall phase black-holes a non-rotating tunnel
    /// twice and requires detection and recovery each time. Growth is bounded at the end.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn direct_rotation_and_stall_soak_is_bounded_and_payload_exact() {
        if std::env::var_os("BAFT_DIRECT_SOAK_CHILD").is_none() {
            // Parent: one isolated child, so /proc readings are not polluted by parallel tests.
            let exe = std::env::current_exe().expect("test executable path");
            let output = std::process::Command::new(exe)
                .args([
                    "--exact",
                    "tunnel::tests::direct_rotation_and_stall_soak_is_bounded_and_payload_exact",
                    "--nocapture",
                ])
                .env("BAFT_DIRECT_SOAK_CHILD", "1")
                .output()
                .expect("spawn the soak child");
            let text = format!(
                "stdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                output.status.success(),
                "the isolated soak child failed: {}\n{text}",
                output.status
            );
            assert!(
                text.contains("DIRECT_SOAK_RESULT"),
                "the soak child did not print its summary line\n{text}"
            );
            // Surface the child's own numbers in the CI log; they are the soak's evidence.
            for line in text.lines().filter(|l| l.starts_with("DIRECT_SOAK_RESULT")) {
                println!("{line}");
            }
            return;
        }

        let server = direct_server("soak").await;
        let rotating = direct_tunnel(&server, Some(Duration::from_secs(1))).await;
        let stalling = direct_tunnel(&server, None).await;

        // Warm up both sessions and let the rotation timer start from a settled state.
        let mut warm = rotating.open().await;
        echo_exact(&mut warm, b"warmup", Duration::from_secs(20)).await;
        drop(warm);
        let rotations_before = ROTATIONS_COMPLETED.load(AtomicOrdering::SeqCst);
        let rotations = wait_for_rotations(1, Duration::from_secs(20)).await;
        assert!(rotations >= 1, "the rotation timer did not fire");
        let mut stall_warm = stalling.open().await;
        echo_exact(&mut stall_warm, b"stall-warmup", Duration::from_secs(20)).await;
        drop(stall_warm);

        let baseline_fds = open_fds();
        let baseline_tasks = live_tasks();
        let baseline_rss = rss_kib();
        let mut stall_cycles = 0usize;
        let mut rotation_cycles = 0usize;

        // One stream that outlives several rotations: every record must come back exactly once and
        // in order, so a rotation that silently dropped or duplicated payload fails here.
        let mut long_lived = rotating.open().await;
        let long_records = 80u32;
        for index in 0..long_records {
            let mut record = vec![0_u8; 512];
            record[..4].copy_from_slice(&index.to_be_bytes());
            record[4..].fill(index as u8);
            timeout(Duration::from_secs(10), async {
                long_lived.write_all(&record).await.unwrap();
                let mut echo = vec![0_u8; record.len()];
                long_lived.read_exact(&mut echo).await.unwrap();
                assert_eq!(
                    echo, record,
                    "record {index} was lost, duplicated or reordered across a rotation"
                );
            })
            .await
            .expect("a record did not survive the rotation window");
            // Pace the records across several rotation intervals (rotation is 1 s above), so
            // make-before-break is exercised while this one stream stays open.
            sleep(Duration::from_millis(50)).await;
        }
        let rotations_seen = ROTATIONS_COMPLETED.load(AtomicOrdering::SeqCst) - rotations_before;
        assert!(
            rotations_seen >= 3,
            "only {rotations_seen} rotations completed while a stream was open; the window did not cover make-before-break"
        );
        drop(long_lived);

        // Retired paths must be torn down once their streams end, not leaked. One live connection
        // is the current session; more than that after a settle window is a leak.
        let settle = std::time::Instant::now() + Duration::from_secs(20);
        while rotating.link.live() > 1 && std::time::Instant::now() < settle {
            sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(
            rotating.link.live(),
            1,
            "{} retired carrier connections are still open after the rotated streams ended",
            rotating.link.live().saturating_sub(1)
        );

        // Rotation soak: each cycle waits for a rotation, then proves the new session serves a
        // fresh connection with a payload unique to that cycle.
        for cycle in 0..8u32 {
            let fired = wait_for_rotations(1, Duration::from_secs(10)).await;
            assert!(
                fired >= 1,
                "rotation cycle {cycle}: the rotation timer did not fire within 10 s"
            );
            rotation_cycles += 1;
            let mut stream = rotating.open().await;
            let mut payload = vec![0_u8; 64 * 1024];
            payload[..4].copy_from_slice(&cycle.to_be_bytes());
            payload[4..].fill((cycle as u8).wrapping_mul(7));
            echo_exact(&mut stream, &payload, Duration::from_secs(20)).await;
            drop(stream);
        }

        // Two black-holed cycles on the non-rotating tunnel: the dead-peer bound must end each
        // session and the supervisor must recover, with no payload corruption on the way back.
        for cycle in 0..2u32 {
            let before = stalling.link.accepted();
            let mut probe = stalling.open().await;
            echo_exact(&mut probe, b"before-stall", Duration::from_secs(20)).await;
            stalling.link.set_mode(LinkMode::Stall);
            let bulk = vec![0xa5_u8; 2 * 1024 * 1024];
            timeout(Duration::from_secs(10), probe.write_all(&bulk))
                .await
                .expect("queueing the bulk write timed out")
                .expect("queue the bulk write");
            let stalled_at = std::time::Instant::now();
            let detected = loop {
                if stalling.link.accepted() > before {
                    break Some(stalled_at.elapsed());
                }
                if stalled_at.elapsed() > Duration::from_secs(60) {
                    break None;
                }
                sleep(Duration::from_millis(100)).await;
            };
            let detected = detected.unwrap_or_else(|| {
                panic!(
                    "stall cycle {cycle}: the black-holed session was not redialed within {:?}",
                    stalled_at.elapsed()
                )
            });
            assert!(
                detected <= Duration::from_secs(50),
                "stall cycle {cycle} took {detected:?}; the documented end-to-end window is the 30 s Yamux ping timeout plus the 10 s drain, with slack"
            );
            // The session that carried `probe` is gone; its local connection must be closed rather
            // than held open forever.
            let mut buffer = [0_u8; 16];
            let closed = timeout(Duration::from_secs(5), probe.read(&mut buffer)).await;
            assert!(
                !matches!(closed, Ok(Ok(n)) if n > 0),
                "stall cycle {cycle}: the dead session's local connection still delivered bytes"
            );
            stalling.link.set_mode(LinkMode::Forward);
            let mut recovered = false;
            let deadline = std::time::Instant::now() + Duration::from_secs(45);
            while std::time::Instant::now() < deadline {
                let mut stream = stalling.open().await;
                let outcome = timeout(Duration::from_secs(8), async {
                    stream.write_all(b"after-stall").await?;
                    let mut echo = [0_u8; 11];
                    stream.read_exact(&mut echo).await?;
                    Ok::<bool, std::io::Error>(echo == *b"after-stall")
                })
                .await;
                if matches!(outcome, Ok(Ok(true))) {
                    recovered = true;
                    break;
                }
                sleep(Duration::from_millis(500)).await;
            }
            assert!(
                recovered,
                "stall cycle {cycle}: no new session served a connection after the path recovered"
            );
            stall_cycles += 1;
        }

        // The last cycle retires a session, and the carrier counts a link as live until its socket
        // closes, which can land just after the cycle the soak ends on. Measure the settle instead of
        // one instant (`settled` exists for this), then read the resource counters and hold every
        // property: a connection that never closes still fails, and so does a real descriptor or task
        // leak — only the reading that catches sockets mid-close is gone.
        let live_carriers = settled(|| rotating.link.live(), Duration::from_secs(10)).await;
        let fds = open_fds();
        let tasks = live_tasks();
        let rss = rss_kib();
        let fd_growth = fds.saturating_sub(baseline_fds);
        let task_growth = tasks.saturating_sub(baseline_tasks);
        let rss_growth = rss.saturating_sub(baseline_rss);
        let rotations_seen = ROTATIONS_COMPLETED.load(AtomicOrdering::SeqCst) - rotations_before;
        println!(
            "DIRECT_SOAK_RESULT rotations={rotations_seen} rotation_cycles={rotation_cycles} stall_cycles={stall_cycles} fd_baseline={baseline_fds} fd_final={fds} fd_growth={fd_growth} task_baseline={baseline_tasks} task_final={tasks} task_growth={task_growth} rss_baseline_kib={baseline_rss} rss_final_kib={rss} rss_growth_kib={rss_growth}"
        );
        if cfg!(target_os = "linux") {
            assert!(
                fd_growth <= 8,
                "{fd_growth} file descriptors leaked across {rotation_cycles} rotations and {stall_cycles} stalls ({baseline_fds} -> {fds})"
            );
            assert!(
                task_growth <= 8,
                "{task_growth} tasks leaked across the soak ({baseline_tasks} -> {tasks})"
            );
            assert!(
                rss_growth <= 96 * 1024,
                "resident memory grew by {rss_growth} KiB across the soak"
            );
        }
        assert_eq!(
            live_carriers, 1,
            "the rotating tunnel ended the soak with {live_carriers} carrier connections"
        );

        rotating.stop().await;
        stalling.stop().await;
        server.server_task.abort();
        server.echo_task.abort();
        let _ = std::fs::remove_dir_all(&server.dir);
    }

    /// Wait until a resource counter stops moving (or the budget ends), so a reading taken right
    /// after teardown does not count sockets that are still closing.
    async fn settled(count: impl Fn() -> usize, budget: Duration) -> usize {
        let deadline = std::time::Instant::now() + budget;
        let mut last = count();
        let mut stable = 0u32;
        while std::time::Instant::now() < deadline {
            sleep(Duration::from_millis(200)).await;
            let now = count();
            if now == last {
                stable += 1;
                if stable >= 5 {
                    return now;
                }
            } else {
                stable = 0;
                last = now;
            }
        }
        last
    }

    /// **SIMULATED.** Connections that arrive while a rotation is dialing its replacement must be
    /// served, either by the session that is still draining or by the replacement — never reset
    /// because a rotation happened. The retired carrier must then close once those streams end
    /// rather than lingering for its whole drain budget.
    ///
    /// The window is held open deterministically instead of raced: the path is frozen, so the next
    /// rotation's replacement dial accepts a TCP connection at the relay but cannot finish its
    /// handshake, and a client opened then is queued behind the still-attached old session.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn connections_queued_while_a_rotation_dials_are_served_and_the_drain_closes() {
        let server = direct_server("rotation-window").await;
        let tunnel = direct_tunnel(&server, Some(Duration::from_secs(1))).await;
        let mut warm = tunnel.open().await;
        echo_exact(&mut warm, b"warmup", Duration::from_secs(20)).await;
        drop(warm);
        assert!(
            wait_for_rotations(1, Duration::from_secs(20)).await >= 1,
            "the rotation timer did not fire"
        );

        // Freeze the path so the replacement dial cannot complete, then wait for it to start: the
        // relay accepts the dialer's TCP connection before any handshake byte is carried.
        tunnel.link.set_mode(LinkMode::Stall);
        let before = tunnel.link.accepted();
        let deadline = std::time::Instant::now() + Duration::from_secs(25);
        while tunnel.link.accepted() == before {
            assert!(
                std::time::Instant::now() < deadline,
                "the rotation never dialed a replacement session"
            );
            sleep(Duration::from_millis(5)).await;
        }

        // These clients arrive while the old session is attached and the replacement is not
        // serving: they are queued, exactly as a client arriving during a real rotation is. More
        // than one is queued so that whichever the old session takes before it hands over, the rest
        // are still in the queue at the moment of handover.
        let mut queued = Vec::new();
        for _ in 0..5 {
            queued.push(tunnel.open().await);
        }
        sleep(Duration::from_millis(300)).await;
        tunnel.link.set_mode(LinkMode::Forward);

        for (index, mut stream) in queued.drain(..).enumerate() {
            let mut payload = b"queued-during-rotation".to_vec();
            payload[0] = b'a' + index as u8;
            let served = timeout(Duration::from_secs(25), async {
                stream.write_all(&payload).await?;
                let mut echo = vec![0_u8; payload.len()];
                stream.read_exact(&mut echo).await?;
                Ok::<bool, std::io::Error>(echo == payload)
            })
            .await;
            assert!(
                matches!(served, Ok(Ok(true))),
                "connection {index}, queued during the rotation window, was not served: {served:?}"
            );
            drop(stream);
        }

        // Ending those streams releases whatever the old session was still draining, so exactly one
        // carrier must remain. A retired carrier is held at most for `ROTATE_DRAIN_TIMEOUT` while
        // its streams live; once they end it must close, not linger for the full budget.
        let live = settled(|| tunnel.link.live(), Duration::from_secs(60)).await;
        assert_eq!(
            live,
            1,
            "the rotation left {live} carrier connections behind (accepted {}, closed {})",
            tunnel.link.accepted(),
            tunnel.link.closed()
        );
        tunnel.stop().await;
        server.server_task.abort();
        server.echo_task.abort();
        let _ = std::fs::remove_dir_all(&server.dir);
    }

    /// **SIMULATED.** Repeated Direct/TLS session establish/drop cycles in one process. Each cycle
    /// builds a fresh CA, leaf and CRL, starts the real `serve` and `forward` loops over TLS 1.3 with
    /// mutual authentication, carries 2 MiB through the tunnel, and tears every task down — six full
    /// sessions. Run in its own process so `/proc` readings describe this work alone; descriptors,
    /// tasks and RSS must stay flat, asserted numerically against the same bounds the adverse soak
    /// uses. This is the session path, not the datagram plane.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn direct_tls_sessions_repeatedly_established_and_dropped_stay_bounded() {
        if std::env::var_os("BAFT_DIRECT_CYCLE_CHILD").is_none() {
            let exe = std::env::current_exe().expect("test executable path");
            let output = std::process::Command::new(exe)
                .args([
                    "--exact",
                    "tunnel::tests::direct_tls_sessions_repeatedly_established_and_dropped_stay_bounded",
                    "--nocapture",
                ])
                .env("BAFT_DIRECT_CYCLE_CHILD", "1")
                .output()
                .expect("spawn the direct cycle child");
            let text = format!(
                "stdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                output.status.success(),
                "the isolated direct cycle child failed: {}\n{text}",
                output.status
            );
            for line in text
                .lines()
                .filter(|line| line.starts_with("DIRECT_CYCLE_RESULT"))
            {
                println!("{line}");
            }
            assert!(
                text.contains("DIRECT_CYCLE_RESULT"),
                "the direct cycle child did not print its summary line\n{text}"
            );
            return;
        }

        const CYCLES: u32 = 6;
        // Measured after the first cycle, so the first session's allocations (crypto providers,
        // buffers, the runtime's own growth) are not counted as growth of the cycle path.
        authenticated_forwarding_case("iran", "abroad").await;
        let baseline_fds = open_fds();
        let baseline_tasks = live_tasks();
        let baseline_rss = rss_kib();
        for cycle in 1..CYCLES {
            authenticated_forwarding_case("iran", "abroad").await;
            println!("DIRECT_CYCLE cycle={cycle} established=1 dropped=1");
        }

        let fds = settled(open_fds, Duration::from_secs(20)).await;
        let tasks = settled(live_tasks, Duration::from_secs(20)).await;
        let rss = rss_kib();
        let fd_growth = fds.saturating_sub(baseline_fds);
        let task_growth = tasks.saturating_sub(baseline_tasks);
        let rss_growth = rss.saturating_sub(baseline_rss);
        println!(
            "DIRECT_CYCLE_RESULT cycles={CYCLES} fd_baseline={baseline_fds} fd_final={fds} fd_growth={fd_growth} task_baseline={baseline_tasks} task_final={tasks} task_growth={task_growth} rss_baseline_kib={baseline_rss} rss_final_kib={rss} rss_growth_kib={rss_growth}"
        );
        if cfg!(target_os = "linux") {
            assert!(
                fd_growth <= 8,
                "{fd_growth} file descriptors leaked across {CYCLES} Direct/TLS sessions ({baseline_fds} -> {fds})"
            );
            assert!(
                task_growth <= 8,
                "{task_growth} tasks leaked across {CYCLES} Direct/TLS sessions ({baseline_tasks} -> {tasks})"
            );
            assert!(
                rss_growth <= 96 * 1024,
                "RSS grew by {rss_growth} KiB across {CYCLES} Direct/TLS sessions ({baseline_rss} -> {rss} KiB): the session path retains buffers"
            );
        }
    }

    /// **SIMULATED.** Adverse-path soak: latency, per-segment jitter and forced carrier resets on a
    /// real Direct tunnel, plus one write far larger than any segment. Run in its own process so
    /// `/proc` readings describe this work alone.
    ///
    /// Honest boundary: a userspace TCP relay cannot drop in-flight segments or reorder a byte
    /// stream, so "loss" here is an abrupt carrier reset and "reordering" is out of reach; both are
    /// recorded as UNKNOWN in `docs/P2_DIRECT_STALL_ROTATION_SOAK.md`. What it pins is payload
    /// exactness through a delayed/jittered path, recovery from repeated resets, and flat counts.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn direct_adverse_path_soak_recovers_and_stays_bounded() {
        if std::env::var_os("BAFT_DIRECT_ADVERSE_CHILD").is_none() {
            let exe = std::env::current_exe().expect("test executable path");
            let output = std::process::Command::new(exe)
                .args([
                    "--exact",
                    "tunnel::tests::direct_adverse_path_soak_recovers_and_stays_bounded",
                    "--nocapture",
                ])
                .env("BAFT_DIRECT_ADVERSE_CHILD", "1")
                .output()
                .expect("spawn the adverse soak child");
            let text = format!(
                "stdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                output.status.success(),
                "the isolated adverse soak child failed: {}\n{text}",
                output.status
            );
            assert!(
                text.contains("DIRECT_ADVERSE_RESULT"),
                "the adverse soak child did not print its summary line\n{text}"
            );
            for line in text
                .lines()
                .filter(|l| l.starts_with("DIRECT_ADVERSE_RESULT"))
            {
                println!("{line}");
            }
            return;
        }

        use sha2::{Digest, Sha256};

        let server = direct_server("adverse").await;
        let tunnel = direct_tunnel(&server, None).await;
        let mut warm = tunnel.open().await;
        echo_exact(&mut warm, b"warmup", Duration::from_secs(20)).await;
        drop(warm);

        let baseline_fds = open_fds();
        let baseline_tasks = live_tasks();
        let baseline_rss = rss_kib();

        tunnel.link.impair(Duration::from_millis(3), 12, 8 * 1024);
        tunnel.link.set_mode(LinkMode::Impair);

        // One write far larger than any segment or MSS: every byte must come back unchanged. This
        // is framing integrity over a delayed path, not a PMTU measurement (that needs a real
        // path's ICMP behaviour and is UNKNOWN here).
        let payload: Vec<u8> = (0..2 * 1024 * 1024u32)
            .map(|index| (index.wrapping_mul(31) % 251) as u8)
            .collect();
        let expected = Sha256::digest(&payload);
        let mut big = tunnel.open().await;
        let echoed = timeout(Duration::from_secs(90), async {
            big.write_all(&payload).await.unwrap();
            let mut echo = vec![0_u8; payload.len()];
            big.read_exact(&mut echo).await.unwrap();
            echo
        })
        .await
        .expect("the 2 MiB round trip did not finish through the adverse path");
        assert_eq!(
            Sha256::digest(&echoed),
            expected,
            "a 2 MiB write came back truncated or altered"
        );
        drop(big);

        // Forced resets stand in for the path changing under a live session: a stream on the old
        // carrier may end, but it must end cleanly, and the tunnel must keep taking connections.
        let mut resets = 0usize;
        for round in 0..6u32 {
            tunnel.link.force_reset();
            resets += 1;
            let mut stream = tunnel.open().await;
            let mut record = vec![0_u8; 4096];
            record[..4].copy_from_slice(&round.to_be_bytes());
            record[4..].fill(round as u8);
            let outcome = timeout(Duration::from_secs(15), async {
                stream.write_all(&record).await?;
                let mut echo = vec![0_u8; record.len()];
                stream.read_exact(&mut echo).await?;
                Ok::<bool, std::io::Error>(echo == record)
            })
            .await;
            match outcome {
                Ok(Ok(true)) => {}
                Ok(Ok(false)) => {
                    panic!("reset round {round}: a completed record came back altered")
                }
                // The carrier went away under this stream: a clean end, never a corrupt record.
                Ok(Err(_)) | Err(_) => {}
            }
            sleep(Duration::from_millis(150)).await;
        }

        // Once the resets stop the tunnel must serve records exactly again, repeatedly.
        let mut served = 0usize;
        let mut index = 0u32;
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while served < 20 && std::time::Instant::now() < deadline {
            let mut stream = tunnel.open().await;
            let mut record = vec![0_u8; 4096];
            record[..4].copy_from_slice(&index.to_be_bytes());
            record[4..].fill(index as u8);
            index += 1;
            let outcome = timeout(Duration::from_secs(15), async {
                stream.write_all(&record).await?;
                let mut echo = vec![0_u8; record.len()];
                stream.read_exact(&mut echo).await?;
                Ok::<bool, std::io::Error>(echo == record)
            })
            .await;
            match outcome {
                Ok(Ok(true)) => served += 1,
                Ok(Ok(false)) => panic!("record {index} came back altered after the resets"),
                Ok(Err(_)) | Err(_) => sleep(Duration::from_millis(200)).await,
            }
            sleep(Duration::from_millis(20)).await;
        }
        assert!(
            served >= 20,
            "only {served} records were served after the resets: the path did not recover"
        );

        let live = settled(|| tunnel.link.live(), Duration::from_secs(20)).await;
        let fds = settled(open_fds, Duration::from_secs(20)).await;
        let tasks = live_tasks();
        let rss = rss_kib();
        let fd_growth = fds.saturating_sub(baseline_fds);
        let task_growth = tasks.saturating_sub(baseline_tasks);
        let rss_growth = rss.saturating_sub(baseline_rss);
        println!(
            "DIRECT_ADVERSE_RESULT resets={resets} records_after_resets={served} fd_baseline={baseline_fds} fd_final={fds} fd_growth={fd_growth} task_baseline={baseline_tasks} task_final={tasks} task_growth={task_growth} rss_baseline_kib={baseline_rss} rss_final_kib={rss} rss_growth_kib={rss_growth}"
        );
        assert_eq!(
            live, 1,
            "the adverse soak ended with {live} carrier connections"
        );
        if cfg!(target_os = "linux") {
            assert!(
                fd_growth <= 8,
                "{fd_growth} file descriptors leaked across {resets} resets ({baseline_fds} -> {fds})"
            );
            assert!(
                task_growth <= 8,
                "{task_growth} tasks leaked across the adverse soak ({baseline_tasks} -> {tasks})"
            );
            assert!(
                rss_growth <= 96 * 1024,
                "resident memory grew by {rss_growth} KiB across the adverse soak"
            );
        }

        tunnel.stop().await;
        server.server_task.abort();
        server.echo_task.abort();
        let _ = std::fs::remove_dir_all(&server.dir);
    }

    #[tokio::test]
    async fn noise_tcp_forwarding_works_end_to_end_and_rejects_wrong_peer_key() {
        let directory = std::env::temp_dir().join(format!(
            "baft-noise-e2e-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let server_key = directory.join("server.noise");
        let client_key = directory.join("client.noise");
        let rogue_key = directory.join("rogue.noise");
        let server_public = crate::engine::write_noise_keypair(&server_key).unwrap();
        let client_public = crate::engine::write_noise_keypair(&client_key).unwrap();
        let rogue_public = crate::engine::write_noise_keypair(&rogue_key).unwrap();

        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo_listener.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 1024];
                    while let Ok(count) = stream.read(&mut buffer).await {
                        if count == 0 || stream.write_all(&buffer[..count]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let reservation = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_address = reservation.local_addr().unwrap();
        drop(reservation);
        let local_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local_address = local_listener.local_addr().unwrap();

        let direction = ConnectionDirection::Direct;
        let server_task = tokio::spawn(serve(ServerOptions {
            listen: server_address.to_string(),
            target: echo_address.to_string(),
            ingress: None,
            local_id: "abroad".to_owned(),
            peer_id: "iran".to_owned(),
            tunnel_id: "noise-e2e".to_owned(),
            direction,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: server_key.clone(),
            noise: Some(NoiseSettings {
                private_key: server_key,
                peer_public: client_public,
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
        }));
        for _ in 0..100 {
            if TcpStream::connect(server_address).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let options = |private: PathBuf, peer_public: String| ForwardOptions {
            listen: local_address.to_string(),
            target: None,
            remote: server_address.to_string(),
            server_name: String::new(),
            local_id: "iran".to_owned(),
            peer_id: "abroad".to_owned(),
            tunnel_id: "noise-e2e".to_owned(),
            direction,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: private.clone(),
            noise: Some(NoiseSettings {
                private_key: private,
                peer_public,
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec![],
            session_rotate: None,
        };

        // A dialer that pins the wrong server key must not obtain a session.
        let wrong = timeout(
            Duration::from_secs(10),
            connect_peer(&options(client_key.clone(), rogue_public)),
        )
        .await
        .expect("wrong-key attempt timed out");
        let Err(wrong) = wrong else {
            panic!("dialer accepted an unpinned server key")
        };
        assert_eq!(
            wrong.downcast_ref::<Stage>(),
            Some(&Stage::SecureChannel),
            "a wrong pinned key is attributed to the secure-channel tier: {wrong:#}"
        );
        // A dialer using an unenrolled static key must be refused by the server.
        let unenrolled = timeout(
            Duration::from_secs(10),
            connect_peer(&options(rogue_key, server_public.clone())),
        )
        .await
        .expect("unenrolled-key attempt timed out");
        assert!(
            unenrolled.is_err(),
            "server accepted an unenrolled client key"
        );

        let session = timeout(
            Duration::from_secs(10),
            connect_peer(&options(client_key, server_public)),
        )
        .await
        .expect("noise peer connection timed out")
        .expect("noise peer connection failed");
        let (sender, mut receiver) = mpsc::channel(8);
        let stream_slots = Arc::new(Semaphore::new(8));
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let forward_task = tokio::spawn(async move {
            run_forward_session(
                session,
                &mut receiver,
                &stream_slots,
                direction,
                "noise-e2e",
                "noise-peer",
                shutdown_rx,
            )
            .await
        });
        let mut local_client = TcpStream::connect(local_address).await.unwrap();
        let (local_stream, _) = local_listener.accept().await.unwrap();
        sender.send(local_stream).await.unwrap();
        let payload: Vec<u8> = (0..(512 * 1024 + 29)).map(|i| (i % 253) as u8).collect();
        timeout(Duration::from_secs(10), async {
            local_client.write_all(&payload).await.unwrap();
            let mut received = vec![0_u8; payload.len()];
            local_client.read_exact(&mut received).await.unwrap();
            assert_eq!(received, payload);
        })
        .await
        .expect("noise forwarded payload timed out");

        drop(local_client);
        forward_task.abort();
        server_task.abort();
        echo_task.abort();
        let _ = forward_task.await;
        let _ = server_task.await;
        let _ = echo_task.await;
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// Reverse ingress without a service session: a user connection is closed after the bounded wait,
    /// and one that arrives shortly before the service node attaches is served. Local evidence only.
    #[tokio::test]
    async fn reverse_ingress_closes_waiting_visitors_and_serves_those_that_wait_for_a_session() {
        let directory = std::env::temp_dir().join(format!(
            "baft-reverse-wait-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let public_key = directory.join("public.noise");
        let private_key = directory.join("private.noise");
        let public_pub = crate::engine::write_noise_keypair(&public_key).unwrap();
        let private_pub = crate::engine::write_noise_keypair(&private_key).unwrap();

        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo_listener.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 1024];
                    while let Ok(count) = stream.read(&mut buffer).await {
                        if count == 0 || stream.write_all(&buffer[..count]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        // Bound here and handed to `serve`: a reserved-then-dropped port can be taken by another
        // test binding an ephemeral port between the drop and the server's bind.
        let tunnel_listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tunnel_address = tunnel_listen.local_addr().unwrap();
        let ingress_listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ingress_address = ingress_listen.local_addr().unwrap();
        let direction = ConnectionDirection::Reverse;
        let options = ServerOptions {
            listen: tunnel_address.to_string(),
            target: String::new(),
            ingress: Some(ingress_address.to_string()),
            local_id: "public".to_owned(),
            peer_id: "private".to_owned(),
            tunnel_id: "reverse-wait".to_owned(),
            direction,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: public_key.clone(),
            noise: Some(NoiseSettings {
                private_key: public_key,
                peer_public: private_pub,
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
        };
        let public_task = tokio::spawn(serve_versioned_prebound(
            options,
            PROTOCOL_V1,
            Some(tunnel_listen),
            Some(ingress_listen),
        ));
        for _ in 0..100 {
            if TcpStream::connect(ingress_address).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }

        // No service session: the visitor is closed once the bound passes, not held open.
        let started = tokio::time::Instant::now();
        let mut idle = TcpStream::connect(ingress_address).await.unwrap();
        let mut byte = [0_u8; 1];
        let closed = timeout(
            INGRESS_QUEUE_MAX_WAIT + Duration::from_secs(5),
            idle.read(&mut byte),
        )
        .await
        .expect("visitor was still held open long after the bound");
        assert!(
            matches!(closed, Ok(0) | Err(_)),
            "visitor received data without a session"
        );
        assert!(started.elapsed() >= INGRESS_QUEUE_MAX_WAIT - Duration::from_millis(100));

        // A visitor that arrives first and a session that attaches within the bound: served.
        let mut early = TcpStream::connect(ingress_address).await.unwrap();
        let service_task = tokio::spawn(async move {
            sleep(Duration::from_millis(300)).await;
            forward(ForwardOptions {
                listen: String::new(),
                target: Some(echo_address.to_string()),
                remote: tunnel_address.to_string(),
                server_name: String::new(),
                local_id: "private".to_owned(),
                peer_id: "public".to_owned(),
                tunnel_id: "reverse-wait".to_owned(),
                direction,
                peer_fingerprint: String::new(),
                ca: PathBuf::new(),
                crl: PathBuf::new(),
                cert: PathBuf::new(),
                key: private_key.clone(),
                noise: Some(NoiseSettings {
                    private_key,
                    peer_public: public_pub,
                }),
                max_streams: 8,
                profile: None,
                adaptive: false,
                backup_remotes: vec![],
                session_rotate: None,
            })
            .await
        });
        let payload: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
        timeout(Duration::from_secs(20), async {
            early.write_all(&payload).await.unwrap();
            let mut received = vec![0_u8; payload.len()];
            early.read_exact(&mut received).await.unwrap();
            assert_eq!(received, payload);
        })
        .await
        .expect("early visitor was not served after the session attached");

        service_task.abort();
        public_task.abort();
        echo_task.abort();
        let _ = service_task.await;
        let _ = public_task.await;
        let _ = echo_task.await;
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// Reverse (ADR-0021) over Noise, in process: the node that hosts the service dials out, the
    /// reachable node owns the user-facing listener. Local evidence only, not a LAB result.
    #[tokio::test]
    async fn reverse_tunnel_carries_user_traffic_to_the_dialing_service_node_and_recovers() {
        let directory = std::env::temp_dir().join(format!(
            "baft-reverse-e2e-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let public_key = directory.join("public.noise");
        let private_key = directory.join("private.noise");
        let public_pub = crate::engine::write_noise_keypair(&public_key).unwrap();
        let private_pub = crate::engine::write_noise_keypair(&private_key).unwrap();

        // The service lives on the private (dialing) node.
        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo_listener.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 1024];
                    while let Ok(count) = stream.read(&mut buffer).await {
                        if count == 0 || stream.write_all(&buffer[..count]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        // Bound here and handed to `serve`: a reserved-then-dropped port can be taken by any other
        // test binding an ephemeral port between the drop and the server's bind.
        let tunnel_listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tunnel_address = tunnel_listen.local_addr().unwrap();
        let ingress_listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ingress_address = ingress_listen.local_addr().unwrap();

        let direction = ConnectionDirection::Reverse;
        let options = ServerOptions {
            listen: tunnel_address.to_string(),
            target: String::new(),
            ingress: Some(ingress_address.to_string()),
            local_id: "public".to_owned(),
            peer_id: "private".to_owned(),
            tunnel_id: "reverse-e2e".to_owned(),
            direction,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: public_key.clone(),
            noise: Some(NoiseSettings {
                private_key: public_key,
                peer_public: private_pub,
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
        };
        let public_task = tokio::spawn(serve_versioned_prebound(
            options,
            PROTOCOL_V1,
            Some(tunnel_listen),
            Some(ingress_listen),
        ));
        for _ in 0..100 {
            if TcpStream::connect(tunnel_address).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let service_options = |direction: ConnectionDirection| ForwardOptions {
            listen: String::new(),
            target: Some(echo_address.to_string()),
            remote: tunnel_address.to_string(),
            server_name: String::new(),
            local_id: "private".to_owned(),
            peer_id: "public".to_owned(),
            tunnel_id: "reverse-e2e".to_owned(),
            direction,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: private_key.clone(),
            noise: Some(NoiseSettings {
                private_key: private_key.clone(),
                peer_public: public_pub.clone(),
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec![],
            session_rotate: None,
        };

        // A service node that disagrees on the direction label is refused at the hello.
        let mismatched = timeout(
            Duration::from_secs(10),
            connect_peer(&service_options(ConnectionDirection::Direct)),
        )
        .await
        .expect("mismatched-direction attempt timed out");
        assert!(mismatched.is_err(), "direction mismatch was accepted");

        let payload: Vec<u8> = (0..(256 * 1024 + 17)).map(|i| (i % 251) as u8).collect();
        let roundtrip = |payload: Vec<u8>| async move {
            let mut user = TcpStream::connect(ingress_address).await.unwrap();
            timeout(Duration::from_secs(20), async {
                user.write_all(&payload).await.unwrap();
                let mut received = vec![0_u8; payload.len()];
                user.read_exact(&mut received).await.unwrap();
                assert_eq!(received, payload);
            })
            .await
            .expect("reverse payload timed out");
        };

        let service_task = tokio::spawn(forward(service_options(direction)));
        roundtrip(payload.clone()).await;

        // Recovery: the service node disappears and comes back; a new session carries traffic again.
        service_task.abort();
        let _ = service_task.await;
        let service_task = tokio::spawn(forward(service_options(direction)));
        roundtrip(payload).await;

        service_task.abort();
        public_task.abort();
        echo_task.abort();
        let _ = service_task.await;
        let _ = public_task.await;
        let _ = echo_task.await;
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn yamux_multiplexes_concurrent_streams_without_corrupting_bytes() {
        let (client_io, server_io) = duplex(1024 * 1024);
        let mut server_session = Session::new_server(server_io, yamux_config(8));
        let server_task = tokio::spawn(async move {
            while let Some(item) = server_session.next().await {
                match item {
                    Ok(mut stream) => {
                        tokio::spawn(async move {
                            let mut payload = vec![0_u8; 4096];
                            if stream.read_exact(&mut payload).await.is_ok() {
                                let _ = stream.write_all(&payload).await;
                            }
                        });
                    }
                    Err(_) => break,
                }
            }
        });

        let mut client_session = Session::new_client(client_io, yamux_config(8));
        let control = client_session.control();
        let client_task = tokio::spawn(async move {
            while let Some(item) = client_session.next().await {
                if item.is_err() {
                    break;
                }
            }
        });

        let mut tasks = Vec::new();
        for stream_id in 0_u8..8 {
            let mut stream_control = control.clone();
            tasks.push(tokio::spawn(async move {
                let mut stream = stream_control.open_stream().await.unwrap();
                let expected = vec![stream_id; 4096];
                stream.write_all(&expected).await.unwrap();
                let mut received = vec![0_u8; 4096];
                stream.read_exact(&mut received).await.unwrap();
                assert_eq!(received, expected);
            }));
        }

        for task in tasks {
            timeout(Duration::from_secs(5), task)
                .await
                .unwrap()
                .unwrap();
        }
        server_task.abort();
        client_task.abort();
    }

    #[test]
    fn pending_guard_limits_per_source_and_releases_slots() {
        let pending = Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES));
        let per_ip = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        let a: std::net::IpAddr = "198.51.100.1".parse().unwrap();
        let b: std::net::IpAddr = "198.51.100.2".parse().unwrap();
        let g1 = PendingGuard::try_new(&pending, &per_ip, a).unwrap();
        let _g2 = PendingGuard::try_new(&pending, &per_ip, a).unwrap();
        assert!(PendingGuard::try_new(&pending, &per_ip, a).is_none());
        // Another source is unaffected and the rejected attempt leaked no global slot.
        assert!(PendingGuard::try_new(&pending, &per_ip, b).is_some());
        assert_eq!(pending.available_permits(), MAX_PENDING_HANDSHAKES - 2);
        drop(g1);
        assert!(PendingGuard::try_new(&pending, &per_ip, a).is_some());
    }

    #[test]
    fn pending_guard_counts_ipv6_per_64_and_mapped_ipv4_as_ipv4() {
        let pending = Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES));
        let per_ip = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        let _a = PendingGuard::try_new(&pending, &per_ip, ip("2001:db8:1:2::1")).unwrap();
        let _b = PendingGuard::try_new(&pending, &per_ip, ip("2001:db8:1:2::ffff")).unwrap();
        // A third address in the same /64 is the same source; another /64 is not.
        assert!(PendingGuard::try_new(&pending, &per_ip, ip("2001:db8:1:2:abcd::9")).is_none());
        assert!(PendingGuard::try_new(&pending, &per_ip, ip("2001:db8:1:3::1")).is_some());
        let _c = PendingGuard::try_new(&pending, &per_ip, ip("198.51.100.7")).unwrap();
        let _d = PendingGuard::try_new(&pending, &per_ip, ip("::ffff:198.51.100.7")).unwrap();
        assert!(PendingGuard::try_new(&pending, &per_ip, ip("198.51.100.7")).is_none());
    }

    #[test]
    fn pending_guard_enforces_global_limit_independent_of_sessions() {
        let pending = Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES));
        let per_ip = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        let mut guards = Vec::new();
        for n in 0..MAX_PENDING_HANDSHAKES {
            let ip: std::net::IpAddr = format!("203.0.113.{n}").parse().unwrap();
            guards.push(PendingGuard::try_new(&pending, &per_ip, ip).unwrap());
        }
        let extra: std::net::IpAddr = "192.0.2.1".parse().unwrap();
        assert!(PendingGuard::try_new(&pending, &per_ip, extra).is_none());
    }

    #[tokio::test]
    async fn relay_closes_idle_stream_and_passes_data_both_ways() {
        let (mut client, relay_a) = duplex(1024);
        let (relay_b, mut server) = duplex(1024);
        let task = tokio::spawn(relay_with_idle_timeout(
            relay_a,
            relay_b,
            Duration::from_millis(300),
        ));
        client.write_all(b"ping").await.unwrap();
        let mut buffer = [0u8; 4];
        server.read_exact(&mut buffer).await.unwrap();
        assert_eq!(&buffer, b"ping");
        server.write_all(b"pong").await.unwrap();
        client.read_exact(&mut buffer).await.unwrap();
        assert_eq!(&buffer, b"pong");
        // No more traffic: the relay must give up instead of holding the slot forever.
        let result = timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
    }

    /// The kind is a description of the error, never an interpretation of the link.
    #[test]
    fn stream_failure_kinds_name_the_io_error() {
        use std::io::ErrorKind;
        assert_eq!(stream_failure_kind(ErrorKind::TimedOut), "idle_timeout");
        assert_eq!(stream_failure_kind(ErrorKind::ConnectionReset), "reset");
        assert_eq!(stream_failure_kind(ErrorKind::ConnectionAborted), "aborted");
        assert_eq!(stream_failure_kind(ErrorKind::BrokenPipe), "broken_pipe");
        assert_eq!(
            stream_failure_kind(ErrorKind::UnexpectedEof),
            "unexpected_eof"
        );
        assert_eq!(stream_failure_kind(ErrorKind::Other), "io_error");
    }

    /// A relay that dies is counted as a failed stream, not only printed: an idle stream has to
    /// end in error and the unit's evidence has to say so, or a cut transfer is indistinguishable
    /// from a completed one on every API surface.
    #[tokio::test]
    async fn a_relay_that_dies_records_a_failed_stream() {
        let (before, _, _) = crate::session_status::stream_failure_snapshot();
        let (_client, peer) = duplex(1024);
        let (local, _server) = duplex(1024);
        let result = timeout(
            Duration::from_secs(5),
            relay_stream(peer, local, Duration::from_millis(50), None),
        )
        .await
        .unwrap();
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        let (after, at, kind) = crate::session_status::stream_failure_snapshot();
        assert!(after > before, "a dead relay is a recorded failure");
        assert!(at.is_some(), "with the time it was observed");
        assert_eq!(kind, "idle_timeout", "and the way it ended");
    }

    /// ADR-0048 decision 5: when a session is selected the relay takes the scheduled path, and it
    /// keeps both the data path and the idle timeout of the unscheduled one.
    #[cfg(feature = "policy-pack")]
    #[tokio::test]
    async fn relay_stream_uses_the_pack_session_when_one_is_selected() {
        let session =
            crate::policy_relay::PolicySession::with_config(crate::policy_sched::SchedulerConfig {
                quantum_bytes: 4 * 1024,
                max_queued_bytes: 16 * 1024,
            });
        let (mut client, relay_a) = duplex(1024);
        let (relay_b, mut server) = duplex(1024);
        let handle = std::sync::Arc::clone(&session);
        let task = tokio::spawn(async move {
            relay_stream(relay_a, relay_b, Duration::from_millis(300), Some(&handle)).await
        });
        client.write_all(b"ping").await.unwrap();
        let mut buffer = [0u8; 4];
        server.read_exact(&mut buffer).await.unwrap();
        assert_eq!(&buffer, b"ping");
        server.write_all(b"pong").await.unwrap();
        client.read_exact(&mut buffer).await.unwrap();
        assert_eq!(&buffer, b"pong");
        let result = timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        assert_eq!(
            session.flows().await,
            (0, 0),
            "the scheduled relay must release both flow handles"
        );
    }

    /// ADR-0039: the first link is dead, the backup is the real peer; the service node must fail
    /// over on its own and carry traffic. In-process Noise, local evidence only, not LAB.
    #[tokio::test]
    async fn reverse_service_fails_over_to_a_backup_remote() {
        let directory = std::env::temp_dir().join(format!(
            "baft-failover-e2e-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let public_key = directory.join("public.noise");
        let private_key = directory.join("private.noise");
        let public_pub = crate::engine::write_noise_keypair(&public_key).unwrap();
        let private_pub = crate::engine::write_noise_keypair(&private_key).unwrap();

        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_address = echo_listener.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 1024];
                    while let Ok(count) = stream.read(&mut buffer).await {
                        if count == 0 || stream.write_all(&buffer[..count]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        async fn reserve() -> SocketAddr {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            drop(listener);
            address
        }
        let dead_address = reserve().await;
        // Handed to `serve` below: a reserved-then-dropped port can be taken by another test.
        let tunnel_listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tunnel_address = tunnel_listen.local_addr().unwrap();
        let ingress_listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ingress_address = ingress_listen.local_addr().unwrap();
        let direction = ConnectionDirection::Reverse;
        let options = ServerOptions {
            listen: tunnel_address.to_string(),
            target: String::new(),
            ingress: Some(ingress_address.to_string()),
            local_id: "public".to_owned(),
            peer_id: "private".to_owned(),
            tunnel_id: "failover".to_owned(),
            direction,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: public_key.clone(),
            noise: Some(NoiseSettings {
                private_key: public_key,
                peer_public: private_pub,
            }),
            max_streams: 8,
            profile: None,
            adaptive: false,
        };
        let public_task = tokio::spawn(serve_versioned_prebound(
            options,
            PROTOCOL_V1,
            Some(tunnel_listen),
            Some(ingress_listen),
        ));
        for _ in 0..100 {
            if TcpStream::connect(ingress_address).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let service_task = tokio::spawn(async move {
            forward(ForwardOptions {
                listen: String::new(),
                target: Some(echo_address.to_string()),
                remote: dead_address.to_string(),
                server_name: String::new(),
                local_id: "private".to_owned(),
                peer_id: "public".to_owned(),
                tunnel_id: "failover".to_owned(),
                direction,
                peer_fingerprint: String::new(),
                ca: PathBuf::new(),
                crl: PathBuf::new(),
                cert: PathBuf::new(),
                key: private_key.clone(),
                noise: Some(NoiseSettings {
                    private_key,
                    peer_public: public_pub,
                }),
                max_streams: 8,
                profile: None,
                adaptive: false,
                backup_remotes: vec![tunnel_address.to_string()],
                session_rotate: None,
            })
            .await
        });
        let mut visitor = TcpStream::connect(ingress_address).await.unwrap();
        let payload: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
        timeout(Duration::from_secs(20), async {
            visitor.write_all(&payload).await.unwrap();
            let mut received = vec![0_u8; payload.len()];
            visitor.read_exact(&mut received).await.unwrap();
            assert_eq!(received, payload);
        })
        .await
        .expect("traffic did not flow after failing over to the backup remote");

        service_task.abort();
        public_task.abort();
        echo_task.abort();
        let _ = service_task.await;
        let _ = public_task.await;
        let _ = echo_task.await;
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn link_set_is_absent_without_backups_and_orders_links_with_them() {
        let mut options = ForwardOptions {
            listen: String::new(),
            target: None,
            remote: "127.0.0.1:1".to_owned(),
            server_name: String::new(),
            local_id: "a".to_owned(),
            peer_id: "b".to_owned(),
            tunnel_id: "t".to_owned(),
            direction: ConnectionDirection::Direct,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: PathBuf::new(),
            noise: None,
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec![],
            session_rotate: None,
        };
        assert!(LinkSet::new(&options).is_none());
        options.backup_remotes = vec!["127.0.0.1:2".to_owned()];
        let mut set = LinkSet::new(&options).unwrap();
        assert_eq!(set.pick(), Ok(0));
        assert_eq!(set.remote(0), "127.0.0.1:1");
        set.failed(&anyhow::anyhow!("connection refused"));
        assert_eq!(
            set.pick(),
            Ok(1),
            "a failed primary moves on to the backup at once"
        );
        assert_eq!(set.remote(1), "127.0.0.1:2");
        set.failed(&anyhow::anyhow!("connection refused"));
        assert!(
            set.pick().is_err(),
            "both links penalized: wait, do not spin"
        );
    }

    /// ADR-0039 clause 7: a peer that rejects our identity will not start accepting it, so that
    /// link belongs at the backoff cap. Treating the rejection as a transient refusal retries a
    /// misconfigured or impersonating peer every second and keeps it ahead of a healthy backup.
    #[test]
    fn an_identity_rejection_parks_the_link_at_the_backoff_cap() {
        let options = ForwardOptions {
            listen: String::new(),
            target: None,
            remote: "127.0.0.1:1".to_owned(),
            server_name: String::new(),
            local_id: "a".to_owned(),
            peer_id: "b".to_owned(),
            tunnel_id: "t".to_owned(),
            direction: ConnectionDirection::Direct,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: PathBuf::new(),
            noise: None,
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec!["127.0.0.1:2".to_owned()],
            session_rotate: None,
        };
        let mut set = LinkSet::new(&options).unwrap();
        assert_eq!(set.pick(), Ok(0));
        let rejected = anyhow::anyhow!("peer presented a different identity")
            .context(crate::session_status::Stage::Identity);
        set.failed(&rejected);
        assert_eq!(
            set.pick(),
            Ok(1),
            "the backup is dialed, not the rejected peer"
        );
        set.failed(&rejected);
        let wait = set.pick().expect_err("both links parked");
        assert!(
            wait >= Duration::from_secs(50),
            "an identity rejection must sit at the cap (60 s), waited {wait:?}"
        );
    }

    /// ADR-0049: a replacement session is a *new* session. Its own age is what `session_lost`
    /// scores against `stable_after`, so a link whose replacement died in two seconds must not
    /// inherit the uptime of the session it replaced — that would wipe its failure history and
    /// skip the backoff exactly when the link keeps breaking.
    #[test]
    fn a_replacement_session_starts_its_own_stability_clock() {
        let options = ForwardOptions {
            listen: String::new(),
            target: None,
            remote: "127.0.0.1:1".to_owned(),
            server_name: String::new(),
            local_id: "a".to_owned(),
            peer_id: "b".to_owned(),
            tunnel_id: "t".to_owned(),
            direction: ConnectionDirection::Direct,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: PathBuf::new(),
            noise: None,
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec!["127.0.0.1:2".to_owned()],
            session_rotate: None,
        };
        let mut set = LinkSet::new(&options).unwrap();
        set.established(Duration::from_secs(10));
        assert_eq!(set.active_since(), Some((0, Duration::from_secs(10))));
        // The rotation replaced that session at t=310; the replacement is what is serving now.
        set.established(Duration::from_secs(310));
        assert_eq!(
            set.active_since(),
            Some((0, Duration::from_secs(310))),
            "a replacement session must start its own stability clock"
        );
    }

    /// Direct forward, no session: the local connection must be closed at the bound instead of being
    /// buffered until the peer happens to return. Before this bound existed the client's TCP connect
    /// succeeded and then nothing happened for as long as the outage lasted.
    #[tokio::test]
    async fn a_queued_direct_connection_is_closed_once_the_wait_bound_passes() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, mut receiver) = mpsc::channel::<TcpStream>(4);
        let present = watch::channel(0usize).0;
        let waiters = Arc::new(Semaphore::new(4));
        let mut client = TcpStream::connect(address).await.unwrap();
        let (accepted, _) = listener.accept().await.unwrap();
        let permit = waiters.clone().try_acquire_owned().unwrap();
        let started = tokio::time::Instant::now();
        let holder = tokio::spawn(hold_local_until_session(
            accepted,
            sender,
            present.subscribe(),
            permit,
        ));
        let mut byte = [0u8; 1];
        let closed = timeout(
            FORWARD_QUEUE_MAX_WAIT + Duration::from_secs(5),
            client.read(&mut byte),
        )
        .await
        .expect("the local connection was held open past the bound");
        assert!(
            matches!(closed, Ok(0) | Err(_)),
            "the client received data without a session"
        );
        assert!(started.elapsed() >= FORWARD_QUEUE_MAX_WAIT - Duration::from_millis(100));
        holder.await.unwrap();
        assert!(
            receiver.try_recv().is_err(),
            "nothing may be queued for a session that never attached"
        );
    }

    /// Direct forward, session attaches inside the bound: the connection that was waiting is queued
    /// and then carried, so a short reconnect keeps the user's connection instead of failing it.
    #[tokio::test]
    async fn a_queued_direct_connection_is_served_when_a_session_attaches_in_time() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, mut receiver) = mpsc::channel::<TcpStream>(4);
        let present = watch::channel(0usize).0;
        let waiters = Arc::new(Semaphore::new(4));
        let mut client = TcpStream::connect(address).await.unwrap();
        let (accepted, _) = listener.accept().await.unwrap();
        let permit = waiters.clone().try_acquire_owned().unwrap();
        let holder = tokio::spawn(hold_local_until_session(
            accepted,
            sender,
            present.subscribe(),
            permit,
        ));
        let attaching = present.clone();
        tokio::spawn(async move {
            sleep(Duration::from_millis(200)).await;
            attaching.send_modify(|count| *count += 1);
        });
        let mut queued = timeout(
            FORWARD_QUEUE_MAX_WAIT + Duration::from_secs(5),
            receiver.recv(),
        )
        .await
        .expect("the waiting connection was not queued after the session attached")
        .expect("the queue closed");
        holder.await.unwrap();
        queued.write_all(b"hello-direct").await.unwrap();
        let mut buffer = [0u8; 12];
        client.read_exact(&mut buffer).await.unwrap();
        assert_eq!(&buffer, b"hello-direct");
    }

    /// A socket queued on the strength of an attached session that ends before dequeuing it must be
    /// closed, not carried to the next session: the bounded wait never applied to it. This is the
    /// attachment-then-failure-before-dequeue case.
    #[tokio::test]
    async fn a_connection_queued_behind_a_lost_session_is_closed_not_left_waiting() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, mut receiver) = mpsc::channel::<TcpStream>(4);
        let mut client = TcpStream::connect(address).await.unwrap();
        let (accepted, _) = listener.accept().await.unwrap();
        sender.try_send(accepted).unwrap();
        assert_eq!(
            close_unserved_local(&mut receiver),
            1,
            "the queued connection must be closed, not left in the queue"
        );
        assert!(receiver.try_recv().is_err(), "nothing may stay queued");
        let mut byte = [0u8; 1];
        let closed = timeout(Duration::from_secs(5), client.read(&mut byte))
            .await
            .expect("the client was left waiting for a session that was already gone");
        assert!(
            matches!(closed, Ok(0) | Err(_)),
            "the client received data with no session"
        );
    }

    /// Presence must mean "a session can serve right now". A forwarder that cannot establish one
    /// keeps it at zero, so accepted connections stay on the bounded wait instead of being queued.
    #[tokio::test]
    async fn a_forwarder_without_a_session_never_reports_one_present() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let dropper = tokio::spawn(async move {
            while let Ok((conn, _)) = listener.accept().await {
                drop(conn);
            }
        });
        let (_sender, receiver) = mpsc::channel::<TcpStream>(4);
        let present = watch::channel(0usize).0;
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let options = ForwardOptions {
            listen: String::new(),
            target: None,
            remote: address.to_string(),
            server_name: String::new(),
            local_id: "a".to_owned(),
            peer_id: "b".to_owned(),
            tunnel_id: "t".to_owned(),
            direction: ConnectionDirection::Direct,
            peer_fingerprint: String::new(),
            ca: PathBuf::new(),
            crl: PathBuf::new(),
            cert: PathBuf::new(),
            key: PathBuf::new(),
            noise: None,
            max_streams: 8,
            profile: None,
            adaptive: false,
            backup_remotes: vec![],
            session_rotate: None,
        };
        let supervisor = tokio::spawn(supervise_forward_resume(
            options,
            receiver,
            present.clone(),
            shutdown_rx,
        ));
        sleep(Duration::from_millis(400)).await;
        assert_eq!(
            *present.borrow(),
            0,
            "presence claimed a session that was never established"
        );
        supervisor.abort();
        dropper.abort();
    }
}
