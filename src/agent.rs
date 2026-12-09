//! Local status API (P3-002 slice A1; P1 operations evidence, ADR-0024).
//!
//! Loopback only, bearer-token protected. It reports the redacted support report, the tunnel's
//! end-to-end evidence tiers, traffic counters and peer-aware diagnostics read from the running
//! unit. It never starts, stops or changes a tunnel except through the confirmed Apply stages.

use std::{
    io::{Read, Write},
    net::SocketAddr,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use rand::RngCore;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Mutex, Semaphore},
    time::timeout,
};

use crate::config::RuntimeConfig;

const MIN_TOKEN_LEN: usize = 32;
const MAX_REQUEST_BYTES: usize = 8 * 1024;
const MAX_BODY_BYTES: usize = 512 * 1024;
const DESIRED_FILE: &str = "desired.json";
const AUDIT_FILE: &str = "audit.log";
/// Previous generation after rotation (SA-08). Only one is kept.
const AUDIT_ROTATED: &str = "audit.log.1";
/// `audit.log` is rotated before an append that would find it at or above this size.
const AUDIT_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// `GET /v1/audit` reads at most this many bytes from the end of each file.
const AUDIT_TAIL_BYTES: u64 = 256 * 1024;
const DIAGNOSTICS_FILE: &str = "diagnostics.json";
/// Agent-side traffic samples kept in memory (one hour at the default interval).
const TRAFFIC_LEN: usize = 720;
/// Bidirectional payload within this window counts as "data path observed".
const DATA_WINDOW_S: u64 = 60;
const MAX_CONNECTIONS: usize = 16;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// Bound on the route phase of one request (reading and writing have their own `IO_TIMEOUT`).
///
/// It must exceed every bounded wait a route performs, or the route's own refusal is replaced by
/// a closed connection: the root setup helper is waited on for up to 60 s
/// (`setup_helper::WAIT`), the root PKI helper for up to 65 s (`pki_helper::HELPER_WAIT`), and
/// Apply `start` waits about 20 s for systemd. A route that exceeds this bound is answered with a
/// `503` refusal (`handle`), never by dropping the socket.
const HANDLER_TIMEOUT: Duration = Duration::from_secs(80);
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
const PEER_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Create a random API token (hex, 0600, never overwrites). Returns nothing secret.
pub fn write_token(path: &Path) -> Result<()> {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| {
            format!(
                "cannot create token file {} (never overwritten)",
                path.display()
            )
        })?;
    file.write_all(hex::encode(bytes).as_bytes())?;
    Ok(())
}

pub fn read_token(path: &Path) -> Result<String> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("cannot read token file {}", path.display()))?;
    if !meta.file_type().is_file() {
        bail!("token file must be a regular file");
    }
    if meta.permissions().mode() & 0o077 != 0 {
        bail!("token file must not be accessible by group or others (use mode 0600)");
    }
    let token = std::fs::read_to_string(path)?.trim().to_string();
    if token.len() < MIN_TOKEN_LEN {
        bail!("token must be at least {MIN_TOKEN_LEN} characters");
    }
    Ok(token)
}

pub fn parse_listen(value: &str) -> Result<SocketAddr> {
    let addr: SocketAddr = value.parse().context("agent listen must be IP:port")?;
    if !addr.ip().is_loopback() {
        bail!("the agent API only listens on loopback addresses");
    }
    if addr.port() == 0 {
        bail!("agent listen port must not be 0");
    }
    Ok(addr)
}

pub struct Ctx {
    /// `None` in setup mode: the bound instance has no configuration yet. Only the setup routes
    /// (and a reduced status) answer; the agent exits once the configuration appears so systemd
    /// restarts it with the configuration loaded.
    pub config: Option<RuntimeConfig>,
    pub token: String,
    /// Directory for `desired.json` and `audit.log`; `None` disables the desired-state routes.
    pub state_dir: Option<PathBuf>,
    pub lock: Mutex<()>,
    /// Listener probes, oldest first; kept in memory only (one hour at the default interval).
    history: std::sync::Mutex<std::collections::VecDeque<Sample>>,
    /// `baft-tunnel@NAME` this agent reports on; `None` leaves unit state Unknown.
    instance: Option<String>,
    /// The unit's runtime directory (session, counters, last failure); `None` = no unit evidence.
    runtime_dir: Option<PathBuf>,
    /// Unit counter readings, oldest first, deduplicated by sample time.
    traffic: std::sync::Mutex<std::collections::VecDeque<crate::observe::TrafficSample>>,
    /// 24 h of one-minute buckets persisted in `state_dir` (B5).
    long: std::sync::Mutex<crate::history_store::LongHistory>,
    /// ADR-0045 F1: reports received from enrolled nodes. Memory only; empty until the hub
    /// listener exists, so every node is Never (unknown, not zero).
    pub fleet: std::sync::Mutex<crate::fleet::Hub>,
    /// Address the Fleet hub listener is bound to; `Some` only after `--fleet-config` bound it.
    #[allow(dead_code)] // read by GET /v1/fleet/nodes once that route reports the hub listener
    pub fleet_hub_listen: std::sync::Mutex<Option<SocketAddr>>,
    /// Public, non-secret parameters used to create a one-time encoded Fleet Join offer.
    pub fleet_join_offer: std::sync::Mutex<Option<crate::fleet_run::JoinOfferContext>>,
    /// ADR-0051 Path A enrollment offers (in memory only; nothing persists a token).
    pub fleet_enroll: std::sync::Mutex<crate::fleet_enroll::Enroller>,
    /// The unit's main PID as systemd last reported it, or 0 while unknown. The unit's records are
    /// attributed to this process and to no other; see `observe::owned`. Routes that ask systemd
    /// themselves pass its answer, the others use this value.
    unit_pid: std::sync::atomic::AtomicU32,
    /// The start time systemd's main PID had when it was learned, so a reused PID is noticed.
    unit_start: std::sync::atomic::AtomicU64,
    /// systemd access for the bound instance: state reads, and start/stop/enable/disable requests
    /// through the root control helper (ADR-0023). Tests substitute a fake.
    units: Arc<dyn crate::apply::Units + Send + Sync>,
    /// Where `NAME.json` lives; lifecycle actions only manage instances here.
    config_dir: PathBuf,
    /// Root setup helper (ADR-0026) for `init`/`join` of the bound instance. Tests use a fake.
    setup: Arc<dyn crate::setup_helper::SetupHelper + Send + Sync>,
    /// Root PKI helper (ADR-0027) for host-local CSR create/read before tcp-tls Init.
    pki: Arc<dyn crate::pki_helper::PkiHelperClient + Send + Sync>,
    /// Request/status directory of the root pairing helper (ADR-0050).
    pair_dir: PathBuf,
    /// Root tunnel helper (ADR-0055) for remove and edit of the bound instance. Tests use a fake.
    manage: Arc<dyn crate::tunnel_helper::ManageHelper + Send + Sync>,
    /// How long one route may run before it is answered with a refusal. Production uses
    /// `HANDLER_TIMEOUT`; tests shorten it so the refusal path is reachable without a long wait.
    reply_budget: Duration,
}

const SAMPLE_SECONDS: u64 = 5;
const HISTORY_LEN: usize = 720;

#[derive(Clone, Copy)]
struct Sample {
    ts: u64,
    up: bool,
    rtt_ms: Option<f64>,
}

impl crate::fleet_hub::HubStore for Ctx {
    fn hub(&self) -> &std::sync::Mutex<crate::fleet::Hub> {
        &self.fleet
    }

    fn report_accepted(&self, identity: &crate::fleet_hub::Identity) {
        // Capture time after the report has been read and accepted, not before a bounded body read.
        let now = unix_now();
        let mut enroller = self
            .fleet_enroll
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _ = enroller.acknowledge_first_report(&identity.node_id, &identity.fingerprint, now);
    }
}

impl Ctx {
    pub fn new(config: RuntimeConfig, token: String, state_dir: Option<PathBuf>) -> Self {
        Self::with_config(Some(config), token, state_dir)
    }

    /// `config: None` starts the agent in setup mode (see `Ctx::config`).
    pub fn with_config(
        config: Option<RuntimeConfig>,
        token: String,
        state_dir: Option<PathBuf>,
    ) -> Self {
        let long = crate::history_store::LongHistory::open(state_dir.as_deref(), unix_now());
        Self {
            config,
            token,
            state_dir,
            lock: Mutex::new(()),
            history: std::sync::Mutex::new(std::collections::VecDeque::new()),
            instance: None,
            runtime_dir: None,
            traffic: std::sync::Mutex::new(std::collections::VecDeque::new()),
            long: std::sync::Mutex::new(long),
            fleet: std::sync::Mutex::new(crate::fleet::Hub::default()),
            fleet_hub_listen: std::sync::Mutex::new(None),
            fleet_join_offer: std::sync::Mutex::new(None),
            fleet_enroll: std::sync::Mutex::new(crate::fleet_enroll::Enroller::default()),
            unit_pid: std::sync::atomic::AtomicU32::new(0),
            unit_start: std::sync::atomic::AtomicU64::new(0),
            units: Arc::new(crate::apply::SystemUnits::default()),
            config_dir: PathBuf::from("/etc/baft-tunnel"),
            setup: Arc::new(crate::setup_helper::SystemSetupHelper::default()),
            pki: Arc::new(crate::pki_helper::SystemPkiClient::default()),
            pair_dir: PathBuf::from(crate::apply::CONTROL_DIR),
            manage: Arc::new(crate::tunnel_helper::SystemManageHelper::default()),
            reply_budget: HANDLER_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_reply_budget(mut self, budget: Duration) -> Self {
        self.reply_budget = budget;
        self
    }

    #[cfg(test)]
    fn with_manage_helper(
        mut self,
        helper: Arc<dyn crate::tunnel_helper::ManageHelper + Send + Sync>,
    ) -> Self {
        self.manage = helper;
        self
    }

    #[cfg(test)]
    fn with_setup_helper(
        mut self,
        helper: Arc<dyn crate::setup_helper::SetupHelper + Send + Sync>,
    ) -> Self {
        self.setup = helper;
        self
    }

    #[cfg(test)]
    fn with_pair_dir(mut self, dir: PathBuf) -> Self {
        self.pair_dir = dir;
        self
    }

    #[cfg(test)]
    fn with_pki_helper(
        mut self,
        helper: Arc<dyn crate::pki_helper::PkiHelperClient + Send + Sync>,
    ) -> Self {
        self.pki = helper;
        self
    }

    /// Setup stages for the bound instance go through the root helper (installed layout).
    fn via_helper(&self, plan: &crate::setup::PlanRequest) -> bool {
        self.instance.is_some() && plan.instance == self.instance && plan.dir == self.config_dir
    }

    /// `NAME.json` of the bound instance.
    fn instance_config(&self) -> Option<PathBuf> {
        self.instance
            .as_ref()
            .map(|n| self.config_dir.join(format!("{n}.json")))
    }

    #[cfg(test)]
    fn with_units(
        mut self,
        units: Arc<dyn crate::apply::Units + Send + Sync>,
        config_dir: PathBuf,
    ) -> Self {
        self.units = units;
        self.config_dir = config_dir;
        self
    }

    /// Report on `baft-tunnel@NAME`, reading its evidence from `runtime_dir`.
    pub fn with_unit(mut self, instance: Option<String>, runtime_dir: Option<PathBuf>) -> Self {
        self.instance = instance;
        self.runtime_dir = runtime_dir;
        self
    }

    /// Non-secret actor id for audit lines: a domain-separated hash prefix of the API token.
    fn actor(&self) -> Value {
        let mut h = Sha256::new();
        h.update(b"baft-tunnel/agent-token/v1\0");
        h.update(self.token.as_bytes());
        json!({"kind": "api_token", "fingerprint": hex::encode(&h.finalize()[..8])})
    }

    fn record_traffic(&self, sample: crate::observe::TrafficSample) {
        let mut list = self.traffic.lock().unwrap_or_else(|e| e.into_inner());
        if list.back().is_some_and(|last| {
            last.t == sample.t && last.pid == sample.pid && last.proc_start == sample.proc_start
        }) {
            return;
        }
        if list.len() >= TRAFFIC_LEN {
            list.pop_front();
        }
        list.push_back(sample);
    }

    fn traffic_samples(&self) -> Vec<crate::observe::TrafficSample> {
        let list = self.traffic.lock().unwrap_or_else(|e| e.into_inner());
        list.iter().copied().collect()
    }

    /// The unit's main PID as systemd last reported it. `None` means this agent does not know which
    /// process its unit's records belong to, and then none of them is attributed.
    fn unit_pid(&self) -> Option<u32> {
        let pid = self.unit_pid.load(std::sync::atomic::Ordering::Relaxed);
        (pid > 0).then_some(pid)
    }

    /// The identity this agent last learned for the unit: its main PID and that process's start
    /// time. Both have to match a published record before it is trusted, so a reused PID shows up
    /// as a changed identity and not as the same one.
    fn unit_identity(&self) -> (Option<u32>, Option<u64>) {
        let start = self.unit_start.load(std::sync::atomic::Ordering::Relaxed);
        (self.unit_pid(), (start > 0).then_some(start))
    }

    fn remember_unit_pid(&self, pid: Option<u32>) {
        self.unit_pid
            .store(pid.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
        let start = pid
            .and_then(|pid| crate::observe::started_ticks(u64::from(pid)))
            .unwrap_or(0);
        self.unit_start
            .store(start, std::sync::atomic::Ordering::Relaxed);
    }

    fn evidence(&self, main_pid: Option<u32>) -> crate::observe::Evidence {
        // Routes that already asked systemd pass its answer; the rest reuse the one this agent last
        // learned, so every read is attributed to the unit's own process instead of to whichever
        // process happens to be alive in the runtime directory.
        let main_pid = main_pid.or_else(|| self.unit_pid());
        self.runtime_dir
            .as_deref()
            .map(|d| crate::observe::read(d, main_pid))
            .unwrap_or_default()
    }

    fn record_long(&self, sample: Sample, traffic: Option<crate::observe::TrafficSample>) {
        let mut long = self.long.lock().unwrap_or_else(|e| e.into_inner());
        long.record(
            sample.ts,
            sample.up,
            sample.rtt_ms,
            traffic.map(|t| (t.pid, t.proc_start, t.from_peer, t.to_peer)),
        );
        long.flush_if_due(sample.ts);
    }

    fn record(&self, sample: Sample) {
        let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        if history.len() >= HISTORY_LEN {
            history.pop_front();
        }
        history.push_back(sample);
    }

    async fn probe(&self) -> Sample {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let start = std::time::Instant::now();
        let listen = self
            .config
            .as_ref()
            .map(|c| c.listen_addr().to_string())
            .unwrap_or_default();
        let up = match listen.parse::<SocketAddr>() {
            Ok(addr) => matches!(
                timeout(PROBE_TIMEOUT, TcpStream::connect(addr)).await,
                Ok(Ok(_))
            ),
            Err(_) => false,
        };
        Sample {
            ts,
            up,
            rtt_ms: up.then(|| start.elapsed().as_secs_f64() * 1000.0),
        }
    }
}

/// Digest of `NAME.json` (ADR-0055): `None` when it is missing or unreadable.
fn config_digest(ctx: &Ctx) -> Option<Vec<u8>> {
    let path = ctx.instance_config()?;
    std::fs::read(path)
        .ok()
        .map(|b| Sha256::digest(&b).to_vec())
}

async fn sampler(ctx: Arc<Ctx>) {
    let mut tick = tokio::time::interval(Duration::from_secs(SAMPLE_SECONDS));
    let loaded = ctx.config.as_ref().and_then(|_| config_digest(&ctx));
    loop {
        tick.tick().await;
        // A policy or edit request holds `ctx.lock` until it has recorded its outcome and built
        // its response; reloading underneath it would kill the process before that response is
        // sent. The next tick after the guard is released reloads (ADR-0057 decision 6).
        if ctx.lock.try_lock().is_err() {
            continue;
        }
        // ADR-0055: the tunnel was removed (back to setup mode) or edited (reload the new
        // configuration). systemd (Restart=always) starts the agent again.
        if loaded.is_some() && config_digest(&ctx) != loaded {
            eprintln!("configuration removed or changed; restarting the agent to reload it");
            tokio::time::sleep(Duration::from_secs(1)).await;
            std::process::exit(0);
        }
        if ctx.config.is_none() {
            // Setup mode: once `setup join` (panel or CLI) wrote NAME.json, exit so systemd
            // (Restart=always) starts the agent again with the configuration loaded.
            if ctx.instance_config().is_some_and(|p| p.is_file()) {
                eprintln!("configuration appeared; restarting the agent to load it");
                tokio::time::sleep(Duration::from_secs(1)).await;
                std::process::exit(0);
            }
            continue;
        }
        // The records name the process that wrote them. Ask systemd when this agent has not learned
        // the unit's main PID yet, or the unit now publishes from a different process (a restart),
        // so counters stay attributed to the process that owns them: one `systemctl show` per
        // restart, not one per tick.
        let published = ctx
            .runtime_dir
            .as_deref()
            .map(crate::observe::published_identity)
            .unwrap_or((None, None));
        if published != ctx.unit_identity() {
            let _ = unit_view(&ctx).await;
        }
        let sample = ctx.probe().await;
        ctx.record(sample);
        let traffic = ctx
            .evidence(None)
            .counters
            .as_ref()
            .and_then(crate::observe::sample);
        if let Some(t) = traffic {
            ctx.record_traffic(t);
        }
        ctx.record_long(sample, traffic);
    }
}

pub async fn run(
    config: Option<RuntimeConfig>,
    listen: SocketAddr,
    token: String,
    state_dir: Option<PathBuf>,
    instance: Option<String>,
    fleet: Option<crate::fleet_run::FleetConfig>,
) -> Result<()> {
    if let Some(name) = &instance {
        if !crate::apply::valid_instance(name) {
            bail!("invalid --instance name");
        }
    }
    let runtime_dir = instance
        .as_ref()
        .map(|name| Path::new("/run/baft-tunnel").join(name));
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("cannot bind agent API on {listen}"))?;
    eprintln!("Agent API listening on {listen} (token required; never applies a config itself)");
    if config.is_none() && instance.is_none() {
        bail!("setup mode (no configuration yet) needs --instance");
    }
    if let (Some(name), Some(dir)) = (&instance, &state_dir) {
        publish_agent_address(dir, name, listen);
    }
    let ctx = Arc::new(
        Ctx::with_config(config, token, state_dir).with_unit(instance.clone(), runtime_dir),
    );
    tokio::spawn(sampler(ctx.clone()));
    // ADR-0045 F1: only when `--fleet-config` is given; nothing listens or reports otherwise.
    if let Some(fleet) = fleet {
        crate::fleet_run::start(ctx.clone(), fleet, instance.as_deref()).await?;
    }
    serve(listener, ctx).await
}

pub async fn serve(listener: TcpListener, ctx: Arc<Ctx>) -> Result<()> {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let (stream, _) = listener.accept().await?;
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let _ = handle(stream, &ctx).await;
            drop(permit);
        });
    }
}

/// The single `Host` value of a request, when the request has exactly one plain host token.
/// HTTP/1.1 requires `Host`; duplicate lines are ambiguous, and whitespace or control
/// characters would let the name that is validated differ from the name that is read.
fn host_name(head: &str) -> Option<&str> {
    let mut values = header_values(head, "host");
    let host = values.next()?;
    let ambiguous = host.is_empty()
        || values.next().is_some()
        || host.chars().any(|c| c.is_whitespace() || c.is_control());
    if ambiguous {
        return None;
    }
    Some(host)
}

/// Host names a browser may use to reach the loopback agent (any port, so `ssh -L` keeps working).
/// Anything else is refused before routing: a DNS-rebinding page names its own domain here.
fn allowed_host(head: &str) -> bool {
    let Some(host) = host_name(head) else {
        return false;
    };
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split_once(']').map_or(rest, |(n, _)| n)
    } else {
        host.rsplit_once(':').map_or(host, |(n, _)| n)
    };
    matches!(
        name.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

async fn handle(mut stream: TcpStream, ctx: &Ctx) -> Result<()> {
    // The whole request must arrive within one I/O timeout, so a client trickling bytes cannot
    // hold one of the few connection slots for the full handler time.
    let read = timeout(IO_TIMEOUT, read_request(&mut stream)).await;
    let Ok(read) = read else {
        return Ok(());
    };
    let (buf, head_end, length) = match read? {
        ReadOutcome::Request {
            buf,
            head_end,
            length,
        } => (buf, head_end, length),
        ReadOutcome::Closed => return Ok(()),
        ReadOutcome::HeadTooLarge => {
            return respond(&mut stream, 431, &json!({"error": "request too large"})).await;
        }
        ReadOutcome::BadRequest(message) => {
            return respond(&mut stream, 400, &json!({"error": message})).await;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    if length > MAX_BODY_BYTES {
        return respond(&mut stream, 413, &json!({"error": "body too large"})).await;
    }
    // A missing, duplicated or malformed Host is refused before any routing or authentication.
    if host_name(&head).is_none() {
        return respond(
            &mut stream,
            400,
            &json!({"error": "missing or invalid host"}),
        )
        .await;
    }
    if !allowed_host(&head) {
        return respond(&mut stream, 421, &json!({"error": "misdirected request"})).await;
    }
    let body = &buf[head_end..head_end + length];
    if let Some((kind, bytes)) = static_asset(&head) {
        return respond_static(&mut stream, kind, bytes).await;
    }
    // A route that cannot finish within its budget is answered with a refusal. Dropping the
    // future instead (what a plain `timeout` around the whole handler did before issue #588)
    // closes the socket with no HTTP response at all: the client then reports "empty reply",
    // cannot tell "the helper refused" from "the agent never answered", and every other refusal
    // in this API is structured. The stage is not confirmed either way, so the refusal says to
    // read the operation's receipt before retrying.
    let path = head.split_whitespace().nth(1).unwrap_or("");
    // Prometheus text-format metrics endpoint: served as text/plain, not JSON.
    if path == "/v1/metrics" {
        let presented = header(&head, "authorization")
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        if !constant_time_eq(presented.as_bytes(), ctx.token.as_bytes()) {
            return respond(&mut stream, 401, &json!({"error": "unauthorized"})).await;
        }
        let text = metrics_text(ctx);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; version=0.0.4; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            text.len()
        );
        return timeout(IO_TIMEOUT, async {
            stream.write_all(head.as_bytes()).await?;
            stream.write_all(text.as_bytes()).await?;
            stream.shutdown().await
        })
        .await?
        .map_err(Into::into);
    }
    let (status, out) = match timeout(ctx.reply_budget, route(&head, body, ctx)).await {
        Ok(answer) => answer,
        Err(_) => (
            503,
            json!({
                "error": format!(
                    "the agent did not finish this request within {} s; the operation is not confirmed — read its receipt before retrying",
                    ctx.reply_budget.as_secs()
                )
            }),
        ),
    };
    respond(&mut stream, status, &out).await
}

/// What one read produced. Framing that could be interpreted two ways (a transfer coding,
/// duplicated or malformed `Content-Length`) is refused rather than guessed at, so a proxy and
/// this agent cannot disagree on where the body ends.
enum ReadOutcome {
    Request {
        buf: Vec<u8>,
        head_end: usize,
        length: usize,
    },
    Closed,
    HeadTooLarge,
    BadRequest(&'static str),
}

/// Read one request. `Closed` = the client closed early.
async fn read_request<S>(stream: &mut S) -> Result<ReadOutcome>
where
    S: AsyncRead + Unpin,
{
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() >= MAX_REQUEST_BYTES {
            return Ok(ReadOutcome::HeadTooLarge);
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(ReadOutcome::Closed);
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    // S5-AUD-01: a field line that is not `name ":" value` is refused instead of ignored. An
    // ignored `Transfer-Encoding : chunked` would be a zero-length body here but a chunked body
    // for an intermediary that accepts the form, which is exactly the framing disagreement
    // S5-01 is about.
    if !field_lines_are_well_formed(&head) {
        return Ok(ReadOutcome::BadRequest("malformed header line"));
    }
    if header_values(&head, "transfer-encoding").next().is_some() {
        return Ok(ReadOutcome::BadRequest(
            "transfer-encoding is not supported",
        ));
    }
    let mut declared = header_values(&head, "content-length");
    let length = match (declared.next(), declared.next()) {
        (None, _) => 0,
        (Some(_), Some(_)) => return Ok(ReadOutcome::BadRequest("duplicate content-length")),
        (Some(value), None) => {
            // `usize::from_str` accepts a leading sign; HTTP defines a length as digits only.
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Ok(ReadOutcome::BadRequest("invalid content-length"));
            }
            match value.parse::<usize>() {
                Ok(length) => length,
                Err(_) => return Ok(ReadOutcome::BadRequest("invalid content-length")),
            }
        }
    };
    if length > MAX_BODY_BYTES {
        return Ok(ReadOutcome::Request {
            buf,
            head_end,
            length,
        });
    }
    while buf.len() < head_end + length {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(ReadOutcome::Closed);
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(ReadOutcome::Request {
        buf,
        head_end,
        length,
    })
}

/// Fuzz entry (see fuzz/): the request reader alone, over arbitrary bytes.
///
/// The S5-AUD-01 invariant is re-checked here, independently of the parser's own validation: a
/// head this reader accepts must consist of field lines of the form `name ":" value` whose name is
/// non-empty and carries no SP or HTAB. Removing or bypassing the validation in `read_request`
/// therefore fails this fuzz target instead of passing silently. Returns `(kind, body length)` so
/// the harness can keep the outcome from being optimised away: `0` accepted, `1` closed early,
/// `2` head too large, `3` refused, `4` I/O error.
#[allow(dead_code)] // used by the fuzz harness only
pub async fn fuzz_read_request<S>(stream: &mut S) -> (u8, usize)
where
    S: AsyncRead + Unpin,
{
    match read_request(stream).await {
        Ok(ReadOutcome::Request {
            buf,
            head_end,
            length,
        }) => {
            let head = String::from_utf8_lossy(&buf[..head_end]);
            for line in head.split("\r\n").skip(1).filter(|l| !l.is_empty()) {
                let Some((name, _)) = line.split_once(':') else {
                    panic!("accepted a field line without a colon: {line:?}");
                };
                assert!(
                    !name.is_empty() && !name.contains([' ', '\t']),
                    "accepted a field line whose name has whitespace: {line:?}"
                );
            }
            (0, length)
        }
        Ok(ReadOutcome::Closed) => (1, 0),
        Ok(ReadOutcome::HeadTooLarge) => (2, 0),
        Ok(ReadOutcome::BadRequest(_)) => (3, 0),
        Err(_) => (4, 0),
    }
}

/// Fuzz entry (see fuzz/): the request parser and router with no state directory.
#[allow(dead_code)] // used by the fuzz harness only
pub fn fuzz_route(head: &str, body: &[u8]) -> (u16, Value) {
    let config = serde_json::from_value(json!({
        "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
        "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
        "direction": "direct", "peer_fingerprint": "00", "key": "/nonexistent/key.pem"
    }))
    .expect("fixed config");
    let ctx = Ctx::new(config, "t".repeat(40), None);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let _ = static_asset(head);
    runtime.block_on(route(head, body, &ctx))
}

/// Fuzz entry: authenticated POST/PUT routes that need no root helper and no real systemd,
/// with a throw-away state directory. `selector` picks the route, `body` is the request body.
#[allow(dead_code)] // used by the fuzz harness only
pub fn fuzz_authed(selector: u8, body: &[u8], state_dir: &Path) -> (u16, Value) {
    const ROUTES: [(&str, &str); 5] = [
        ("POST", "/v1/setup/plan"),
        ("POST", "/v1/setup/preflight"),
        ("POST", "/v1/setup/bundle/inspect"),
        ("PUT", "/v1/desired"),
        ("POST", "/v1/verify"),
    ];
    let (method, path) = ROUTES[selector as usize % ROUTES.len()];
    let config = serde_json::from_value(json!({
        "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
        "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
        "direction": "direct", "peer_fingerprint": "00", "key": "/nonexistent/key.pem"
    }))
    .expect("fixed config");
    let token = "t".repeat(40);
    let ctx = Ctx::new(config, token.clone(), Some(state_dir.to_path_buf()));
    let head = format!(
        "{method} {path} HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(route(&head, body, &ctx))
}

/// Fuzz entry: the state-directory files the agent reads back (`update-check.json`, sibling
/// `agent.json`) through their endpoints, with a throw-away state directory.
#[allow(dead_code)] // used by the fuzz harness only
pub fn fuzz_state_files(data: &[u8], root: &Path) {
    let state = root.join("a");
    let sibling = root.join("b");
    let _ = std::fs::create_dir_all(&state);
    let _ = std::fs::create_dir_all(&sibling);
    let _ = std::fs::write(state.join(UPDATE_FILE), data);
    let _ = std::fs::write(sibling.join(AGENT_FILE), data);
    let config = serde_json::from_value(json!({
        "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
        "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
        "direction": "direct", "peer_fingerprint": "00", "key": "/nonexistent/key.pem"
    }))
    .expect("fixed config");
    let ctx = Ctx::new(config, "t".repeat(40), Some(state)).with_unit(Some("a".into()), None);
    let _ = update_notice(&ctx);
    let _ = host_tunnels(&ctx);
}

/// Fuzz entry: the Apply request body (strict struct) and the plan it carries.
#[allow(dead_code)] // used by the fuzz harness only
pub fn fuzz_apply_body(data: &[u8]) {
    if let Ok(req) = serde_json::from_slice::<ApplyBody>(data) {
        let _ = setup_plan(req.plan.to_string().as_bytes());
        let _ = (
            req.confirm,
            req.idempotency_key.len(),
            req.bundle,
            req.checksum,
        );
    }
}

/// The panel is a fixed set of files compiled into the binary; they hold no secrets and no data.
const PANEL_ASSETS: &[(&str, &str, &str)] = &[
    (
        "/index.html",
        "text/html; charset=utf-8",
        include_str!("../panel/index.html"),
    ),
    (
        "/panel.css",
        "text/css; charset=utf-8",
        include_str!("../panel/panel.css"),
    ),
    (
        "/i18n.js",
        "text/javascript; charset=utf-8",
        include_str!("../panel/i18n.js"),
    ),
    (
        "/crl-contract.js",
        "text/javascript; charset=utf-8",
        include_str!("../panel/crl-contract.js"),
    ),
    (
        "/charts.js",
        "text/javascript; charset=utf-8",
        include_str!("../panel/charts.js"),
    ),
    (
        "/app.js",
        "text/javascript; charset=utf-8",
        include_str!("../panel/app.js"),
    ),
    (
        "/ui.js",
        "text/javascript; charset=utf-8",
        include_str!("../panel/ui.js"),
    ),
    (
        "/pages.js",
        "text/javascript; charset=utf-8",
        include_str!("../panel/pages.js"),
    ),
    (
        "/boot.js",
        "text/javascript; charset=utf-8",
        include_str!("../panel/boot.js"),
    ),
    // React panel (panel-react/, committed build output). Served at "/" (default) and "/next/"; the
    // classic panel stays at "/classic" for one release; same API, same token, same CSP.
    (
        "/next/index.html",
        "text/html; charset=utf-8",
        include_str!("../panel-react/dist/index.html"),
    ),
    (
        "/next/assets/app.js",
        "text/javascript; charset=utf-8",
        include_str!("../panel-react/dist/assets/app.js"),
    ),
    (
        "/next/assets/app.css",
        "text/css; charset=utf-8",
        include_str!("../panel-react/dist/assets/app.css"),
    ),
];

/// Self-hosted Persian font (Vazirmatn, SIL OFL 1.1; licence text in panel/fonts/OFL.txt).
const FONT_ASSETS: &[(&str, &[u8])] = &[
    (
        "/fonts/Vazirmatn-Regular.woff2",
        include_bytes!("../panel/fonts/Vazirmatn-Regular.woff2"),
    ),
    (
        "/fonts/Vazirmatn-Medium.woff2",
        include_bytes!("../panel/fonts/Vazirmatn-Medium.woff2"),
    ),
    (
        "/fonts/Vazirmatn-Bold.woff2",
        include_bytes!("../panel/fonts/Vazirmatn-Bold.woff2"),
    ),
];

fn static_asset(head: &str) -> Option<(&'static str, &'static [u8])> {
    let mut parts = head.split("\r\n").next()?.split(' ');
    if parts.next()? != "GET" {
        return None;
    }
    let path = match parts.next()? {
        // React panel is the default; the classic panel stays at /classic for one release as a fallback.
        "/" | "/next" | "/next/" => "/next/index.html",
        "/classic" | "/classic/" => "/index.html",
        other => other,
    };
    if let Some((_, bytes)) = FONT_ASSETS.iter().find(|(name, _)| *name == path) {
        return Some(("font/woff2", *bytes));
    }
    PANEL_ASSETS
        .iter()
        .find(|(name, _, _)| *name == path)
        .map(|(_, kind, text)| (*kind, text.as_bytes()))
}

async fn respond_static(stream: &mut TcpStream, kind: &str, body: &[u8]) -> Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        body.len()
    );
    timeout(IO_TIMEOUT, async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body).await?;
        stream.shutdown().await
    })
    .await??;
    Ok(())
}

/// RFC 9112 §5.1: a field line is `field-name ":" OWS field-value OWS`. A field name is a
/// token, so it never contains SP or HTAB; a line without a colon is not a field line at all.
/// `header_values` compares the raw name, so such a line would otherwise be dropped silently.
fn field_lines_are_well_formed(head: &str) -> bool {
    head.trim_end_matches("\r\n")
        .split("\r\n")
        .skip(1)
        .all(|line| {
            line.split_once(':').is_some_and(|(name, _)| {
                !name.is_empty() && !name.bytes().any(|b| b == b' ' || b == b'\t')
            })
        })
}

fn header_values<'a>(head: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    head.split("\r\n")
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .filter(move |(k, _)| k.eq_ignore_ascii_case(name))
        // HTTP optional whitespace is SP and HTAB only. A bare CR or LF inside a value must
        // stay visible so the Host and Content-Length checks reject it instead of trimming
        // it into an otherwise valid value.
        .map(|(_, v)| v.trim_matches([' ', '\t']))
}

fn header<'a>(head: &'a str, name: &'a str) -> Option<&'a str> {
    header_values(head, name).next()
}

/// Every path the management API serves. A path outside this list is answered 404 before any
/// credential is read, so a probe cannot tell a missing route from a refused one.
fn known_path(path: &str) -> bool {
    matches!(
        path,
        "/v1/status"
            | "/v1/desired"
            | "/v1/setup/plan"
            | "/v1/setup/preflight"
            | "/v1/setup/apply"
            | "/v1/history"
            | "/v1/security"
            | "/v1/audit"
            | "/v1/engines"
            | "/v1/traffic"
            | "/v1/metrics"
            | "/v1/diagnostics"
            | "/v1/support"
            | "/v1/update"
            | "/v1/host/tunnels"
            | "/v1/verify"
            | "/v1/tunnel/lifecycle"
            | "/v1/tunnel/remove"
            | "/v1/tunnel/edit"
            | "/v1/policy/apply"
            | "/v1/setup/bundle"
            | "/v1/setup/bundle/inspect"
            | "/v1/pki/csr/create"
            | "/v1/pki/csr/read"
            | "/v1/pki/certificate/install"
            | "/v1/pair/offer"
            | "/v1/pair/accept"
            | "/v1/pair/status"
            | "/v1/pair/approve"
            | "/v1/probe/consent"
            | "/v1/probe/run"
            | "/v1/geo"
            | "/v1/fleet/nodes"
            | "/v1/fleet/hub/provision"
            | "/v1/fleet/hub/restart"
            | "/v1/fleet/enroll"
            | "/v1/fleet/enroll/offer"
            | "/v1/fleet/enroll/confirm"
            | "/v1/fleet/enroll/deny"
            | "/v1/operations"
            | "/v1/auth/login"
            | "/v1/auth/logout"
            | "/v1/auth/renew"
            | "/v1/auth/whoami"
            | "/v1/operators"
            | "/v1/operators/role"
            | "/v1/operators/disable"
            | "/v1/operators/revoke"
    ) || path.starts_with("/v1/operations/")
}

/// Entry point of one request: health, routing, authentication (ADR-0061), authorization, then
/// the handler. A request that a session makes is written to the audit log with the operator's
/// name, so the log says who asked for what and how it ended.
async fn route(head: &str, body: &[u8], ctx: &Ctx) -> (u16, Value) {
    let mut parts = head.split("\r\n").next().unwrap_or_default().split(' ');
    let method = parts.next().unwrap_or("");
    // The target carries an optional query; only `/v1/operations` reads it.
    let target = parts.next().unwrap_or("");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path == "/v1/health" {
        return if method == "GET" {
            (200, json!({"ok": true}))
        } else {
            (405, json!({"error": "method not allowed"}))
        };
    }
    if !known_path(path) {
        return (404, json!({"error": "not found"}));
    }
    // Login is the only route that takes its credential in the body.
    if path == "/v1/auth/login" {
        return if method == "POST" {
            login_route(ctx, body)
        } else {
            (405, json!({"error": "method not allowed"}))
        };
    }
    let credential = match credential(head, ctx) {
        Ok(credential) => credential,
        Err(refusal) => {
            return (
                401,
                json!({"error": "unauthorized", "reason": refusal.as_str()}),
            );
        }
    };
    if !crate::operator_auth::permits(credential.role(), method, path) {
        audit_request(ctx, &credential, method, path, "denied", 403);
        return (
            403,
            json!({
                "error": "forbidden",
                "role": credential.role().as_str(),
                "required_role": crate::operator_auth::required_role(method, path)
                    .map(crate::operator_auth::Role::as_str),
            }),
        );
    }
    let answer = match path {
        "/v1/auth/whoami" => {
            if method == "GET" {
                let mut view = credential.view();
                if let Some(object) = view.as_object_mut() {
                    // Shown so a client can hide what this role cannot do. The server still
                    // decides every request itself (ADR-0061).
                    object.insert(
                        "permissions".into(),
                        json!(crate::operator_auth::permissions(credential.role())),
                    );
                    object.insert(
                        "may_approve_privileged".into(),
                        json!(crate::operator_auth::may_approve_privileged(
                            credential.role()
                        )),
                    );
                }
                (200, view)
            } else {
                (405, json!({"error": "method not allowed"}))
            }
        }
        "/v1/auth/logout" => logout_route(method, head, ctx, &credential),
        "/v1/auth/renew" => renew_route(method, head, ctx, &credential),
        _ if path == "/v1/operators" || path.starts_with("/v1/operators/") => {
            operators_route(method, path, body, ctx, &credential)
        }
        _ => dispatch(method, path, query, body, ctx).await,
    };
    if credential.operator().is_some() {
        audit_request(ctx, &credential, method, path, "allowed", answer.0);
    }
    answer
}

/// The presented credential: the agent's own token (the root owner), or an operator session.
fn credential(
    head: &str,
    ctx: &Ctx,
) -> Result<crate::operator_auth::Credential, crate::operator_auth::SessionRefusal> {
    let presented = header(head, "authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if constant_time_eq(presented.as_bytes(), ctx.token.as_bytes()) {
        return Ok(crate::operator_auth::Credential::AgentToken);
    }
    let Some(dir) = ctx.state_dir.as_deref() else {
        return Err(crate::operator_auth::SessionRefusal::Unknown);
    };
    crate::operator_auth::authenticate(dir, presented, unix_now())
}

/// The actor an audit line is attributed to: the operator for a session, the token fingerprint
/// otherwise.
fn audit_actor(ctx: &Ctx, credential: &crate::operator_auth::Credential) -> Value {
    match credential {
        crate::operator_auth::Credential::AgentToken => ctx.actor(),
        crate::operator_auth::Credential::Session { operator, role, .. } => json!({
            "kind": "operator",
            "operator": operator,
            "role": role.as_str(),
        }),
    }
}

fn audit_request(
    ctx: &Ctx,
    credential: &crate::operator_auth::Credential,
    method: &str,
    path: &str,
    result: &str,
    status: u16,
) {
    audit_line(
        ctx,
        audit_actor(ctx, credential),
        "api.request",
        result,
        &format!("{method} {path}"),
        &format!("HTTP {status}"),
    );
}

/// Append one audit line for an event this module produces. Never holds a password, a token or a
/// key: callers pass names, routes and outcomes only.
fn audit_line(ctx: &Ctx, actor: Value, action: &str, result: &str, resource: &str, detail: &str) {
    let Some(dir) = ctx.state_dir.as_deref() else {
        return;
    };
    let line = json!({
        "audit_version": 2,
        "ts": unix_now(),
        "actor": actor,
        "action": action,
        "target": {
            "node": ctx.config.as_ref().map(|c| c.ids().0),
            "instance": ctx.instance.as_deref(),
        },
        "resource": resource,
        "result": result,
        "sha256": "",
        "detail": detail,
        "receipt_id": null,
    });
    let _ = append_audit(dir, &line);
}

#[derive(serde::Deserialize)]
struct LoginBody {
    operator: String,
    password: String,
}

/// `POST /v1/auth/login`: one answer for an unknown account, a wrong password and a disabled
/// account, so a caller cannot learn which accounts exist.
fn login_route(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    let Ok(request) = serde_json::from_slice::<LoginBody>(body) else {
        return (422, json!({"error": "invalid login request"}));
    };
    let Some(dir) = ctx.state_dir.as_deref() else {
        return (
            503,
            json!({"error": "operator accounts need a state directory"}),
        );
    };
    let named =
        crate::operator_auth::valid_name(&request.operator).then(|| request.operator.clone());
    match crate::operator_auth::login(dir, &request.operator, &request.password, unix_now()) {
        Ok(login) => {
            audit_line(
                ctx,
                json!({"kind": "operator", "operator": login.operator, "role": login.role.as_str()}),
                "auth.login",
                "accepted",
                "operator_account",
                "",
            );
            (
                200,
                json!({
                    "kind": "operator_session",
                    "session": login.token,
                    "operator": login.operator,
                    "role": login.role.as_str(),
                    "expires_unix": login.expires_unix,
                }),
            )
        }
        Err(crate::operator_auth::LoginError::Locked { retry_after_s }) => {
            audit_line(
                ctx,
                json!({"kind": "anonymous"}),
                "auth.login",
                "locked",
                "operator_account",
                &format!("retry after {retry_after_s} s"),
            );
            (
                429,
                json!({"error": "too many failed attempts", "retry_after_s": retry_after_s}),
            )
        }
        Err(crate::operator_auth::LoginError::Refused) => {
            audit_line(
                ctx,
                json!({"kind": "anonymous"}),
                "auth.login",
                "rejected",
                "operator_account",
                named.as_deref().unwrap_or("invalid operator name"),
            );
            (401, json!({"error": "invalid credentials"}))
        }
        Err(crate::operator_auth::LoginError::Unavailable) => {
            (500, json!({"error": "operator store unavailable"}))
        }
    }
}

fn presented_token(head: &str) -> &str {
    header(head, "authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
}

/// `POST /v1/auth/logout`: revoke the session that made this request. The agent token is not a
/// session and has nothing to revoke.
fn logout_route(
    method: &str,
    head: &str,
    ctx: &Ctx,
    credential: &crate::operator_auth::Credential,
) -> (u16, Value) {
    if method != "POST" {
        return (405, json!({"error": "method not allowed"}));
    }
    if credential.operator().is_none() {
        return (400, json!({"error": "the agent token is not a session"}));
    }
    let Some(dir) = ctx.state_dir.as_deref() else {
        return (
            503,
            json!({"error": "operator accounts need a state directory"}),
        );
    };
    let revoked = crate::operator_auth::logout(dir, presented_token(head), unix_now());
    if revoked {
        audit_line(
            ctx,
            audit_actor(ctx, credential),
            "auth.logout",
            "accepted",
            "operator_session",
            "",
        );
    }
    (200, json!({"revoked": revoked}))
}

/// `POST /v1/auth/renew`: rotate the session secret and extend the expiry within the hard limit.
fn renew_route(
    method: &str,
    head: &str,
    ctx: &Ctx,
    credential: &crate::operator_auth::Credential,
) -> (u16, Value) {
    if method != "POST" {
        return (405, json!({"error": "method not allowed"}));
    }
    if credential.operator().is_none() {
        return (400, json!({"error": "the agent token is not a session"}));
    }
    let Some(dir) = ctx.state_dir.as_deref() else {
        return (
            503,
            json!({"error": "operator accounts need a state directory"}),
        );
    };
    match crate::operator_auth::renew(dir, presented_token(head), unix_now()) {
        Ok(login) => {
            audit_line(
                ctx,
                audit_actor(ctx, credential),
                "auth.renew",
                "accepted",
                "operator_session",
                "",
            );
            (
                200,
                json!({
                    "kind": "operator_session",
                    "session": login.token,
                    "operator": login.operator,
                    "role": login.role.as_str(),
                    "expires_unix": login.expires_unix,
                }),
            )
        }
        Err(reason) => (
            401,
            json!({"error": "unauthorized", "reason": reason.as_str()}),
        ),
    }
}

#[derive(serde::Deserialize)]
struct NewOperatorBody {
    operator: String,
    role: String,
    password: String,
}

#[derive(serde::Deserialize)]
struct RoleBody {
    operator: String,
    role: String,
}

#[derive(serde::Deserialize)]
struct DisableBody {
    operator: String,
    disabled: bool,
}

#[derive(serde::Deserialize)]
struct RevokeBody {
    operator: String,
}

/// Store errors become a status: unknown account, a refused rule, or a store that cannot be
/// written. The message is a fixed phrase from the module, never client text.
fn operator_store_error(message: &str) -> (u16, Value) {
    let status = if message.contains("unknown operator") {
        404
    } else if message.starts_with("cannot write") {
        500
    } else {
        409
    };
    (status, json!({"error": message}))
}

/// `/v1/operators*` (owner only): create an account, change a role, disable an account, or revoke
/// its sessions. Every accepted change is written to the audit log with the acting operator.
fn operators_route(
    method: &str,
    path: &str,
    body: &[u8],
    ctx: &Ctx,
    credential: &crate::operator_auth::Credential,
) -> (u16, Value) {
    use crate::operator_auth::{self, Role};
    let Some(dir) = ctx.state_dir.as_deref() else {
        return (
            503,
            json!({"error": "operator accounts need a state directory"}),
        );
    };
    let now = unix_now();
    match (method, path) {
        ("GET", "/v1/operators") => operator_auth::list_json(dir, now),
        ("POST", "/v1/operators") => {
            let Ok(request) = serde_json::from_slice::<NewOperatorBody>(body) else {
                return (422, json!({"error": "invalid operator request"}));
            };
            let Some(role) = Role::parse(&request.role) else {
                return (422, json!({"error": "unknown role"}));
            };
            match operator_auth::create_operator(
                dir,
                &request.operator,
                role,
                &request.password,
                now,
            ) {
                Ok(()) => {
                    audit_line(
                        ctx,
                        audit_actor(ctx, credential),
                        "operator.create",
                        "accepted",
                        &format!("operator:{}", request.operator),
                        &format!("role {}", role.as_str()),
                    );
                    (
                        201,
                        json!({
                            "created": true,
                            "operator": request.operator,
                            "role": role.as_str(),
                        }),
                    )
                }
                Err(message) => operator_store_error(message),
            }
        }
        ("POST", "/v1/operators/role") => {
            let Ok(request) = serde_json::from_slice::<RoleBody>(body) else {
                return (422, json!({"error": "invalid role request"}));
            };
            let Some(role) = Role::parse(&request.role) else {
                return (422, json!({"error": "unknown role"}));
            };
            match operator_auth::set_role(dir, &request.operator, role, now) {
                Ok(role) => {
                    audit_line(
                        ctx,
                        audit_actor(ctx, credential),
                        "operator.role",
                        "accepted",
                        &format!("operator:{}", request.operator),
                        &format!("role {}", role.as_str()),
                    );
                    (
                        200,
                        json!({"operator": request.operator, "role": role.as_str()}),
                    )
                }
                Err(message) => operator_store_error(message),
            }
        }
        ("POST", "/v1/operators/disable") => {
            let Ok(request) = serde_json::from_slice::<DisableBody>(body) else {
                return (422, json!({"error": "invalid account request"}));
            };
            match operator_auth::set_disabled(dir, &request.operator, request.disabled, now) {
                Ok(()) => {
                    audit_line(
                        ctx,
                        audit_actor(ctx, credential),
                        "operator.disable",
                        "accepted",
                        &format!("operator:{}", request.operator),
                        if request.disabled {
                            "disabled"
                        } else {
                            "enabled"
                        },
                    );
                    (
                        200,
                        json!({"operator": request.operator, "disabled": request.disabled}),
                    )
                }
                Err(message) => operator_store_error(message),
            }
        }
        ("POST", "/v1/operators/revoke") => {
            let Ok(request) = serde_json::from_slice::<RevokeBody>(body) else {
                return (422, json!({"error": "invalid revoke request"}));
            };
            let revoked = operator_auth::revoke_sessions(dir, &request.operator, now);
            audit_line(
                ctx,
                audit_actor(ctx, credential),
                "operator.revoke",
                "accepted",
                &format!("operator:{}", request.operator),
                &format!("{revoked} session(s) revoked"),
            );
            (
                200,
                json!({"operator": request.operator, "revoked_sessions": revoked}),
            )
        }
        _ => (404, json!({"error": "not found"})),
    }
}

/// A request that passed authentication, on its way to its handler.
async fn dispatch(method: &str, path: &str, query: &str, body: &[u8], ctx: &Ctx) -> (u16, Value) {
    // ADR-0060 decision 4: the durable operation ledger works in setup mode too, so a client can
    // still read the result of the last operation after a failed install.
    if path == "/v1/operations" || path.starts_with("/v1/operations/") {
        return operations_route(method, path, query, ctx);
    }
    let Some(config) = ctx.config.as_ref() else {
        return setup_mode_route(method, path, body, ctx).await;
    };
    match (method, path) {
        ("GET", "/v1/probe/consent") => (
            200,
            crate::probe_api::consent_json(crate::probe_api::read_consent(
                ctx.state_dir.as_deref(),
            )),
        ),
        ("POST", "/v1/probe/consent") => {
            crate::probe_api::consent_set(ctx.state_dir.as_deref(), body)
        }
        ("POST", "/v1/probe/run") => crate::probe_api::run(ctx.state_dir.as_deref(), body).await,
        ("GET", "/v1/geo") => (
            200,
            crate::geoip::geo_json(ctx.state_dir.as_deref(), config.remote()),
        ),
        ("GET", "/v1/fleet/nodes") => (200, fleet_nodes(ctx)),
        ("POST", "/v1/fleet/hub/provision") => fleet_hub_provision_route(ctx, body).await,
        ("POST", "/v1/fleet/hub/restart") => fleet_hub_restart_route(ctx, body).await,
        ("GET", "/v1/fleet/enroll") => fleet_enroll_route(ctx, "list", body),
        ("POST", "/v1/fleet/enroll/offer") => fleet_enroll_route(ctx, "offer", body),
        ("POST", "/v1/fleet/enroll/confirm") => fleet_enroll_route(ctx, "confirm", body),
        ("POST", "/v1/fleet/enroll/deny") => fleet_enroll_route(ctx, "deny", body),
        ("GET", "/v1/status") => (200, status(ctx, config).await),
        ("GET", "/v1/traffic") => (200, traffic(ctx)),
        ("GET", "/v1/update") => (200, update_notice(ctx)),
        ("GET", "/v1/host/tunnels") => (200, host_tunnels(ctx)),
        ("GET", "/v1/support") => (200, support_bundle(ctx, config).await),
        ("GET", "/v1/diagnostics") => get_diagnostics(ctx),
        ("POST", "/v1/diagnostics") => (200, run_diagnostics(ctx, config).await),
        ("POST", "/v1/verify") => verify_integrity(ctx, config, body).await,
        ("GET", "/v1/history") => (200, history(ctx)),
        ("GET", "/v1/security") => (200, security(config)),
        ("GET", "/v1/audit") => get_audit(ctx),
        ("GET", "/v1/engines") => (200, engines()),
        ("GET", "/v1/desired") => get_desired(ctx),
        ("PUT", "/v1/desired") => put_desired(ctx, body).await,
        ("POST", "/v1/setup/plan") => setup_plan(body),
        ("POST", "/v1/setup/preflight") => preflight(ctx, body).await,
        ("POST", "/v1/setup/apply") => setup_apply(ctx, body).await,
        ("POST", "/v1/tunnel/lifecycle") => tunnel_lifecycle(ctx, body).await,
        ("POST", "/v1/tunnel/remove") => tunnel_manage(ctx, body, true).await,
        ("POST", "/v1/tunnel/edit") => tunnel_manage(ctx, body, false).await,
        ("POST", "/v1/policy/apply") => policy_apply(ctx, body).await,
        ("GET", "/v1/setup/bundle") => own_bundle(ctx),
        ("POST", "/v1/setup/bundle/inspect") => inspect_bundle(ctx, body),
        ("POST", "/v1/pki/csr/create") => (
            409,
            json!({"error": "CSR generation is a pre-Init operation; this instance is already configured"}),
        ),
        ("POST", "/v1/pki/csr/read") => {
            pki_csr_action(ctx, body, crate::pki_helper::PkiOperation::ReadCsr).await
        }
        ("POST", "/v1/pki/certificate/install") => (
            409,
            json!({"error": "certificate import is a pre-Init operation; this instance is already configured"}),
        ),
        _ => (405, json!({"error": "method not allowed"})),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PairOfferBody {
    name: String,
    service_port: u16,
    #[serde(default)]
    tunnel_port: Option<u16>,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    direction: Option<crate::pair_flow::Direction>,
    confirm: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PairAcceptBody {
    code: String,
    confirm: bool,
    #[serde(default)]
    location: Option<crate::pair_flow::Location>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PairApproveBody {
    approve: bool,
    nonce: String,
}

/// Automatic pairing (ADR-0050), setup mode only: offer/accept/status/approve through the root helper.
fn pair_route(method: &str, path: &str, body: &[u8], ctx: &Ctx) -> (u16, Value) {
    let Some(name) = ctx.instance.as_deref() else {
        return (409, json!({"error": "pairing needs an installed instance"}));
    };
    // Parser details are not echoed back (nothing about the request's content is reflected).
    let bad = |_: serde_json::Error| (422, json!({"error": "invalid request"}));
    let submit = |req: Value| match crate::pair_helper::submit(&ctx.pair_dir, name, &req) {
        Ok(()) => (202, json!({"state": "starting"})),
        Err(e) => (409, json!({"error": e})),
    };
    match (method, path) {
        ("GET", "/v1/pair/status") => (200, crate::pair_helper::status(&ctx.pair_dir, name)),
        ("POST", "/v1/pair/offer") => match serde_json::from_slice::<PairOfferBody>(body) {
            Err(e) => bad(e),
            Ok(b) if !b.confirm => (422, json!({"error": "pairing requires \"confirm\": true"})),
            Ok(b) => {
                let port_ok = |p: u16| p >= 1024;
                let name_ok = !b.name.is_empty()
                    && b.name.len() <= 32
                    && b.name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b' ');
                let host_ok = b.host.as_deref().is_none_or(|h| {
                    !h.is_empty()
                        && h.len() <= 253
                        && h.bytes().all(|c| {
                            c.is_ascii_alphanumeric() || c == b'.' || c == b'-' || c == b':'
                        })
                });
                if !(port_ok(b.service_port)
                    && b.tunnel_port.is_none_or(port_ok)
                    && name_ok
                    && host_ok)
                {
                    return (422, json!({"error": "invalid name, port or host"}));
                }
                submit(
                    json!({"op": "offer", "name": b.name, "service_port": b.service_port,
                    "tunnel_port": b.tunnel_port.unwrap_or(8443), "host": b.host,
                    "direction": b.direction.unwrap_or_default()}),
                )
            }
        },
        ("POST", "/v1/pair/accept") => match serde_json::from_slice::<PairAcceptBody>(body) {
            Err(e) => bad(e),
            Ok(b) if !b.confirm => (422, json!({"error": "pairing requires \"confirm\": true"})),
            Ok(b) => match crate::pair_proto::PairCode::decode(&b.code) {
                Err(_) => (422, json!({"error": "invalid pairing code"})),
                Ok(c) if c.expired() => (
                    422,
                    json!({"error": "this pairing code has expired; create a new one"}),
                ),
                Ok(_) => {
                    submit(json!({"op": "accept", "code": b.code.trim(), "location": b.location}))
                }
            },
        },
        ("POST", "/v1/pair/approve") => match serde_json::from_slice::<PairApproveBody>(body) {
            Err(e) => bad(e),
            Ok(b) => match crate::pair_helper::approve(&ctx.pair_dir, name, b.approve, &b.nonce) {
                Ok(()) => (200, json!({"ok": true})),
                Err(e) => (409, json!({"error": e})),
            },
        },
        _ => (405, json!({"error": "method not allowed"})),
    }
}

/// Setup mode: the instance has no configuration yet. Only what pairing needs answers.
async fn setup_mode_route(method: &str, path: &str, body: &[u8], ctx: &Ctx) -> (u16, Value) {
    match (method, path) {
        (_, "/v1/pair/offer" | "/v1/pair/accept" | "/v1/pair/status" | "/v1/pair/approve") => {
            pair_route(method, path, body, ctx)
        }
        ("GET", "/v1/probe/consent") => (
            200,
            crate::probe_api::consent_json(crate::probe_api::read_consent(
                ctx.state_dir.as_deref(),
            )),
        ),
        ("POST", "/v1/probe/consent") => {
            crate::probe_api::consent_set(ctx.state_dir.as_deref(), body)
        }
        ("POST", "/v1/probe/run") => crate::probe_api::run(ctx.state_dir.as_deref(), body).await,
        ("GET", "/v1/geo") => (200, crate::geoip::geo_json(ctx.state_dir.as_deref(), None)),
        ("GET", "/v1/fleet/nodes") => (200, fleet_nodes(ctx)),
        ("POST", "/v1/fleet/hub/provision") => fleet_hub_provision_route(ctx, body).await,
        ("POST", "/v1/fleet/hub/restart") => fleet_hub_restart_route(ctx, body).await,
        ("GET", "/v1/fleet/enroll") => fleet_enroll_route(ctx, "list", body),
        ("POST", "/v1/fleet/enroll/offer") => fleet_enroll_route(ctx, "offer", body),
        ("POST", "/v1/fleet/enroll/confirm") => fleet_enroll_route(ctx, "confirm", body),
        ("POST", "/v1/fleet/enroll/deny") => fleet_enroll_route(ctx, "deny", body),
        ("GET", "/v1/status") => (200, setup_status(ctx)),
        ("GET", "/v1/engines") => (200, engines()),
        ("GET", "/v1/host/tunnels") => (200, host_tunnels(ctx)),
        ("GET", "/v1/audit") => get_audit(ctx),
        ("POST", "/v1/setup/plan") => setup_plan(body),
        ("POST", "/v1/setup/preflight") => preflight(ctx, body).await,
        ("POST", "/v1/setup/apply") => setup_apply(ctx, body).await,
        ("GET", "/v1/setup/bundle") => own_bundle(ctx),
        ("POST", "/v1/setup/bundle/inspect") => inspect_bundle(ctx, body),
        ("POST", "/v1/pki/csr/create") => {
            pki_csr_action(ctx, body, crate::pki_helper::PkiOperation::CreateCsr).await
        }
        ("POST", "/v1/pki/csr/read") => {
            pki_csr_action(ctx, body, crate::pki_helper::PkiOperation::ReadCsr).await
        }
        ("POST", "/v1/pki/certificate/install") => pki_certificate_action(ctx, body).await,
        (
            "GET" | "PUT" | "POST",
            "/v1/history"
            | "/v1/security"
            | "/v1/traffic"
            | "/v1/metrics"
            | "/v1/diagnostics"
            | "/v1/desired"
            | "/v1/tunnel/lifecycle"
            | "/v1/tunnel/remove"
            | "/v1/tunnel/edit"
            | "/v1/policy/apply",
        ) => (
            409,
            json!({"error": "setup pending: this instance has no configuration yet", "setup_pending": true}),
        ),
        _ => (405, json!({"error": "method not allowed"})),
    }
}

fn setup_status(ctx: &Ctx) -> Value {
    let dir = &ctx.config_dir;
    let name = ctx.instance.as_deref().unwrap_or_default();
    json!({
        "agent": "baft-tunnel",
        "version": env!("CARGO_PKG_VERSION"),
        "setup_pending": true,
        "instance": name,
        "config_dir": dir.to_string_lossy(),
        "listener_accepting": false,
        "pairing": pairing_view(ctx),
        "setup_helper": match ctx.setup.available(name) {
            Ok(()) => json!({"available": true}),
            Err(why) => json!({"available": false, "reason": why}),
        },
        "pki_helper": if !ctx.pki.supports_config_dir(dir) {
            json!({"available": false, "reason": "the root PKI helper only serves /etc/baft-tunnel"})
        } else {
            match ctx.pki.available(name) {
                Ok(()) => json!({"available": true}),
                Err(why) => json!({"available": false, "reason": why}),
            }
        },
        "tunnel": null,
        "warnings": [],
    })
}

/// What exists of the local pairing (public files only): init done, own bundle present.
fn pairing_view(ctx: &Ctx) -> Value {
    let dir = &ctx.config_dir;
    let state: Option<Value> = std::fs::read(dir.join(crate::setup::STATE_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let own = read_bundle(&dir.join("bundle.json")).ok();
    json!({
        "initialized": state.is_some(),
        "tunnel_id": state.as_ref().map(|s| s["tunnel_id"].clone()),
        "node_id": state.as_ref().map(|s| s["node_id"].clone()),
        "peer_id": state.as_ref().map(|s| s["peer_id"].clone()),
        "role": state.as_ref().map(|s| s["role"].clone()),
        "engine": state.as_ref().map(|s| s["engine"].clone()),
        "own_bundle": own.is_some(),
        "own_checksum": own.as_ref().map(|(_, b)| b.checksum()),
        "joined": ctx.instance_config().is_some_and(|p| p.is_file()),
    })
}

fn read_bundle(path: &Path) -> Result<(String, crate::setup::Bundle)> {
    let meta = std::fs::symlink_metadata(path).context("no bundle")?;
    if !meta.is_file() || meta.len() > crate::setup::BUNDLE_MAX_BYTES {
        bail!("the bundle is not a regular file of at most 4 KiB");
    }
    let text = std::fs::read_to_string(path)?;
    let bundle: crate::setup::Bundle =
        serde_json::from_str(&text).context("the bundle is not valid")?;
    Ok((text, bundle))
}

/// Export: this node's public pairing bundle (written by `init`) with its checksum. Public data
/// only (ADR-0026): no key, credential or host address is in a bundle.
fn own_bundle(ctx: &Ctx) -> (u16, Value) {
    match read_bundle(&ctx.config_dir.join("bundle.json")) {
        Ok((text, bundle)) => (
            200,
            json!({"bundle": text, "checksum": bundle.checksum(), "fields": bundle}),
        ),
        Err(e) => (
            404,
            json!({"error": "no public bundle yet; run the init stage first", "detail": format!("{e:#}")}),
        ),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct InspectBody {
    bundle: String,
    checksum: Option<String>,
}

/// Import preview: parse a peer bundle, compute its checksum, compare it with the value the
/// operator typed (out of band) and with this node's pairing state. Changes nothing.
fn inspect_bundle(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    let req: InspectBody = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid request", "detail": error.to_string()}),
            );
        }
    };
    if req.bundle.len() as u64 > crate::setup::BUNDLE_MAX_BYTES {
        return (422, json!({"error": "bundle is larger than 4 KiB"}));
    }
    let bundle: crate::setup::Bundle = match serde_json::from_str(&req.bundle) {
        Ok(b) => b,
        Err(error) => {
            return (
                422,
                json!({"error": "this is not a pairing bundle", "detail": error.to_string()}),
            );
        }
    };
    if !crate::setup::valid_bundle_version(bundle.version, &bundle.engine) {
        return (
            422,
            json!({"error": "pairing bundle version does not match its engine profile"}),
        );
    }
    if (bundle.engine == "baft") != bundle.engine_sha256.is_some() {
        return (
            422,
            json!({"error": "BAFT v2 bundles require an engine digest; other engines must omit it"}),
        );
    }
    let checksum = bundle.checksum();
    let checksum_match = req
        .checksum
        .as_deref()
        .map(|c| crate::setup::same_checksum(c, &checksum));
    let state: Option<Value> = std::fs::read(ctx.config_dir.join(crate::setup::STATE_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let mut problems: Vec<&str> = Vec::new();
    if let Some(s) = &state {
        let peer_role = serde_json::to_value(bundle.role).unwrap_or_default();
        for (ok, what) in [
            (s["engine"] == json!(bundle.engine), "engine"),
            (s["direction"] == json!(bundle.direction), "direction"),
            (s["tunnel_id"] == json!(bundle.tunnel_id), "tunnel_id"),
            (
                s["service_port"] == json!(bundle.service_port),
                "service_port",
            ),
            (s["tunnel_port"] == json!(bundle.tunnel_port), "tunnel_port"),
            (s["peer_id"] == json!(bundle.node_id), "node_id"),
            (s["node_id"] == json!(bundle.peer_id), "peer_id"),
            (s["role"] != peer_role, "role"),
            (s["own_public"] != json!(bundle.public), "public"),
        ] {
            if !ok {
                problems.push(what);
            }
        }
        if s["engine"] == "baft" {
            if s["engine_sha256"] != json!(bundle.engine_sha256) {
                problems.push("engine_sha256");
            }
            let current = crate::baft_engine::pinned_sha256().ok();
            if current.as_deref() != s["engine_sha256"].as_str() {
                problems.push("local_engine_sha256");
            }
        }
    }
    (
        200,
        json!({
            "fields": bundle,
            "checksum": checksum,
            "checksum_match": checksum_match,
            "matches_this_node": state.as_ref().map(|_| problems.is_empty()),
            "mismatches": problems,
            "changed": false,
        }),
    )
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlanBody {
    engine: crate::config::EngineKind,
    role: crate::setup::Role,
    direction: crate::authorization::ConnectionDirection,
    #[serde(default)]
    protocol_version: Option<u16>,
    node_id: String,
    peer_id: String,
    tunnel_id: String,
    service_port: u16,
    tunnel_port: Option<u16>,
    peer_host: Option<String>,
    #[serde(default)]
    backup_peer_hosts: Vec<String>,
    server_name: Option<String>,
    dir: Option<PathBuf>,
    instance: Option<String>,
}

impl PlanBody {
    pub(crate) fn to_request(&self) -> crate::setup::PlanRequest {
        crate::setup::PlanRequest {
            engine: self.engine,
            role: self.role,
            direction: self.direction,
            protocol_version: self
                .protocol_version
                .unwrap_or_else(|| crate::setup::default_protocol_for(self.engine)),
            node_id: self.node_id.clone(),
            peer_id: self.peer_id.clone(),
            tunnel_id: self.tunnel_id.clone(),
            service_port: self.service_port,
            tunnel_port: self
                .tunnel_port
                .unwrap_or(crate::setup::DEFAULT_TUNNEL_PORT),
            peer_host: self.peer_host.clone(),
            backup_peer_hosts: self.backup_peer_hosts.clone(),
            server_name: self.server_name.clone(),
            dir: self
                .dir
                .clone()
                .unwrap_or_else(|| PathBuf::from("/etc/baft-tunnel")),
            instance: self.instance.clone(),
        }
    }
}

fn check_code(id: &str, result: &str, evidence: String, code: String, params: Value) -> Value {
    json!({"id": id, "result": result, "evidence": evidence, "code": code, "params": params})
}

fn check_with_params(id: &str, result: &str, evidence: String, params: Value) -> Value {
    check_code(id, result, evidence, format!("pf.{id}.{result}"), params)
}

fn check(id: &str, result: &str, evidence: String) -> Value {
    check_with_params(id, result, evidence, json!({}))
}

async fn port_accepting(port: u16) -> bool {
    matches!(
        timeout(
            PROBE_TIMEOUT,
            TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port)))
        )
        .await,
        Ok(Ok(_))
    )
}

/// Read-only preflight of THIS host for a planned tunnel. Results are pass / warning / blocked /
/// unknown; anything the agent cannot observe from here is `unknown`, never `pass`. Writes
/// nothing, runs nothing, and does not contact the peer.
/// Guided baft setup needs the pinned engine in the root-owned store before Init: the
/// configuration it writes launches only that store's verified `current` release.
fn baft_engine_store_check(store: &Path) -> Value {
    let pinned = match crate::baft_engine::pinned_sha256() {
        Ok(sha) => sha,
        Err(error) => return check("engine_store", "blocked", format!("{error:#}")),
    };
    match crate::engine_store::resolve_for_launch(store, "baft", &pinned) {
        Ok(_) => check_with_params(
            "engine_store",
            "pass",
            "the pinned BAFT engine is installed and verified in the engine store".into(),
            json!({"store": store.display().to_string(), "sha256": pinned}),
        ),
        Err(error) => check_with_params(
            "engine_store",
            "blocked",
            format!(
                "the pinned BAFT engine is not ready in the engine store ({error:#}); install it with: sudo /usr/local/lib/baft-tunnel/scripts/install.sh --binary /usr/local/bin/baft-tunnel --baft-engine PATH_TO_SIGNED_ENGINE"
            ),
            json!({"store": store.display().to_string(), "sha256": pinned}),
        ),
    }
}

async fn preflight(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    let request: PlanBody = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid request", "detail": error.to_string()}),
            );
        }
    };
    let req = request.to_request();
    let mut checks: Vec<Value> = Vec::new();
    match crate::setup::plan(&req) {
        Ok(_) => checks.push(check(
            "planner",
            "pass",
            "the same planner as the command line accepted these settings".into(),
        )),
        Err(error) => {
            checks.push(check("planner", "blocked", format!("{error:#}")));
            return (200, preflight_report(checks));
        }
    }
    {
        let direction = serde_json::to_value(req.direction)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        if crate::capabilities::supports_direction(req.engine.as_str(), &direction) {
            checks.push(check_with_params(
                "direction_support",
                "pass",
                format!(
                    "{} supports the {direction} direction in this build",
                    req.engine.as_str()
                ),
                json!({"engine": req.engine.as_str(), "direction": direction}),
            ));
        } else {
            checks.push(check_with_params(
                "direction_support",
                "blocked",
                format!("the {direction} direction is not operational for {} in this build (no real data path has been proven for it)", req.engine.as_str()),
                json!({"engine": req.engine.as_str(), "direction": direction}),
            ));
        }
    }
    let dir = &req.dir;
    if dir.is_dir() {
        checks.push(check(
            "directory",
            "pass",
            "the setup directory exists on this host".into(),
        ));
    } else if dir.exists() {
        checks.push(check(
            "directory",
            "blocked",
            "the setup path exists but is not a directory".into(),
        ));
    } else {
        checks.push(check(
            "directory",
            "warning",
            "the setup directory does not exist on this host yet".into(),
        ));
    }
    if ctx.via_helper(&req) {
        // Installed instance: root writes the files through the setup helper (ADR-0026).
        let name = req.instance.as_deref().unwrap_or_default();
        checks.push(match ctx.setup.available(name) {
            Ok(()) => check_with_params(
                "setup_helper",
                "pass",
                format!("the root setup helper for {name} is installed; it writes the files with the service owners"),
                json!({"instance": name}),
            ),
            Err(why) => check_with_params("setup_helper", "blocked", why, json!({"instance": name})),
        });
    } else {
        checks.push(directory_writable_check(dir));
    }
    if dir.join("pairing-state.json").exists() {
        checks.push(check(
            "existing_pairing",
            "blocked",
            "this directory already holds a pairing; setup never overwrites it. Choose another directory or instance".into(),
        ));
    } else {
        checks.push(check(
            "existing_pairing",
            "pass",
            "no earlier pairing in this directory".into(),
        ));
    }
    if crate::setup::uses_certificates(req.engine) && ctx.via_helper(&req) {
        let name = req.instance.as_deref().unwrap_or_default();
        checks.push(if !ctx.pki.supports_config_dir(dir) {
            check(
                "pki_helper",
                "blocked",
                "the root PKI helper only serves /etc/baft-tunnel; custom config directories are not supported".into(),
            )
        } else {
            match ctx.pki.available(name) {
                Ok(()) => check_with_params(
                    "pki_helper",
                    "pass",
                    "the root PKI CSR helper is installed for this instance".into(),
                    json!({"instance": name}),
                ),
                Err(why) => check_with_params("pki_helper", "blocked", why, json!({"instance": name})),
            }
        });
    }
    if req.engine == crate::config::EngineKind::Baft {
        checks.push(baft_engine_store_check(Path::new(
            crate::baft_engine::STORE_DIR,
        )));
    }
    if crate::setup::uses_certificates(req.engine) {
        match crate::pki_helper::active_set_dir(dir) {
            Err(error) => checks.push(check(
                "pki_files",
                "blocked",
                format!("active credential set is invalid: {error:#}"),
            )),
            Ok(active_set) => {
                let material_dir = active_set.as_deref().unwrap_or(dir);
                let mut missing: Vec<&str> = ["node.key"]
                    .into_iter()
                    .filter(|name| !dir.join(name).is_file())
                    .collect();
                for name in ["node.crt", "ca.crt", "ca.crl"] {
                    if !material_dir.join(name).is_file() {
                        missing.push(name);
                    }
                }
                if missing.is_empty() {
                    checks.push(check("pki_files", "pass", "certificate, key, CA and CRL files are present (validity is checked by setup init)".into()));
                } else {
                    let no_certificate_material = ["node.crt", "ca.crt", "ca.crl"]
                        .into_iter()
                        .all(|name| !dir.join(name).exists() && !material_dir.join(name).exists());
                    let pristine = no_certificate_material
                        && !dir.join("node.key").exists()
                        && !dir.join("node.csr").exists()
                        && !dir.join("node.csr.meta").exists();
                    let csr_pending = no_certificate_material
                        && ["node.key", "node.csr", "node.csr.meta"]
                            .into_iter()
                            .all(|name| dir.join(name).is_file());
                    if pristine || csr_pending {
                        checks.push(check(
                            "pki_files",
                            "warning",
                            "certificate set is not installed yet; create or recover this node's CSR and import the signed certificate, CA and CRL in the panel before Init".into(),
                        ));
                    } else {
                        checks.push(check_with_params(
                            "pki_files",
                            "blocked",
                            format!(
                                "partial or incomplete credentials; missing: {}",
                                missing.join(", ")
                            ),
                            json!({"missing": missing.join(", ")}),
                        ));
                    }
                }
            }
        }
    } else if dir.join("node.noise").exists() {
        checks.push(check(
            "node_key",
            "blocked",
            "a node key already exists here; setup never overwrites it".into(),
        ));
    } else {
        checks.push(check(
            "node_key",
            "pass",
            "no node key yet; setup init will create one".into(),
        ));
    }
    let serve = req.role == crate::setup::Role::Serve;
    let service_up = port_accepting(req.service_port).await;
    match (serve, service_up) {
        (true, true) => checks.push(check_code("service_port", "pass", format!("something accepts connections on 127.0.0.1:{}", req.service_port), "pf.service_port.serve_accepting".into(), json!({"port": req.service_port}))),
        (true, false) => checks.push(check_code("service_port", "warning", format!("nothing accepts connections on 127.0.0.1:{} yet; start the service before users connect", req.service_port), "pf.service_port.serve_waiting".into(), json!({"port": req.service_port}))),
        (false, true) => checks.push(check_code("service_port", "warning", format!("127.0.0.1:{} is already in use on this host", req.service_port), "pf.service_port.forward_busy".into(), json!({"port": req.service_port}))),
        (false, false) => checks.push(check_code("service_port", "pass", format!("127.0.0.1:{} is free", req.service_port), "pf.service_port.forward_free".into(), json!({"port": req.service_port}))),
    }
    if serve {
        if port_accepting(req.tunnel_port).await {
            checks.push(check_with_params(
                "tunnel_port",
                "warning",
                format!(
                    "port {} already accepts connections here (possibly a running tunnel)",
                    req.tunnel_port
                ),
                json!({"port": req.tunnel_port}),
            ));
        } else {
            checks.push(check_with_params(
                "tunnel_port",
                "pass",
                format!("port {} is not in use on loopback", req.tunnel_port),
                json!({"port": req.tunnel_port}),
            ));
        }
    }
    if req.instance.is_some() {
        let unit = [
            "/etc/systemd/system/baft-tunnel@.service",
            "/lib/systemd/system/baft-tunnel@.service",
            "/usr/lib/systemd/system/baft-tunnel@.service",
        ];
        if unit.iter().any(|u| std::path::Path::new(u).is_file()) {
            checks.push(check(
                "service_unit",
                "pass",
                "the baft-tunnel@ systemd unit is installed".into(),
            ));
        } else {
            checks.push(check("service_unit", "warning", "the baft-tunnel@ systemd unit is not installed on this host; run scripts/install.sh".into()));
        }
    }
    match (req.role, req.peer_host.as_deref()) {
        (crate::setup::Role::Forward, Some(host)) => {
            checks.push(probe_peer(host, req.tunnel_port).await);
        }
        _ => checks.push(check(
            "peer_reachability",
            "unknown",
            "this side listens, so it cannot test the peer from here; not verified".into(),
        )),
    }
    for (id, why) in [
        (
            "peer_identity",
            "the peer's identity can only be verified during pairing; not verified",
        ),
        (
            "firewall",
            "the agent does not inspect firewall rules; not verified",
        ),
    ] {
        checks.push(check(id, "unknown", why.into()));
    }
    (200, preflight_report(checks))
}

/// One outbound TCP connect to the peer's tunnel port (no data is sent). It proves only that
/// something answers; it says nothing about who answers.
async fn probe_peer(host: &str, port: u16) -> Value {
    let Ok(ip) = host.parse::<std::net::IpAddr>() else {
        return check_with_params(
            "peer_reachability",
            "unknown",
            "the peer address is not an IP address; not probed".into(),
            json!({"port": port}),
        );
    };
    match timeout(
        PEER_PROBE_TIMEOUT,
        TcpStream::connect(SocketAddr::new(ip, port)),
    )
    .await
    {
        Ok(Ok(_)) => check_with_params(
            "peer_reachability",
            "pass",
            format!(
                "a TCP connection to the peer on port {port} was accepted (who answered is not verified)"
            ),
            json!({"port": port}),
        ),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => check_with_params(
            "peer_reachability",
            "warning",
            format!("the peer host answered but nothing listens on port {port} yet"),
            json!({"port": port}),
        ),
        Ok(Err(e)) => check_code(
            "peer_reachability",
            "blocked",
            format!("cannot reach the peer on port {port}: {e}"),
            "pf.peer_reachability.error".into(),
            json!({"port": port}),
        ),
        Err(_) => check_with_params(
            "peer_reachability",
            "blocked",
            format!(
                "no answer from the peer on port {port} within {} s",
                PEER_PROBE_TIMEOUT.as_secs()
            ),
            json!({"port": port, "timeout_seconds": PEER_PROBE_TIMEOUT.as_secs()}),
        ),
    }
}

/// Can this agent process create files where Apply `init` will write them? On the installed
/// layout `/etc/baft-tunnel` is `root:baft-tunnel 0750`, so an agent running as `baft-tunnel`
/// cannot; Apply must then stay disabled and the printed commands are run as root instead.
/// Read-only: uses access(2), never creates a probe file.
fn directory_writable_check(dir: &std::path::Path) -> Value {
    let target = if dir.is_dir() {
        Some(dir)
    } else if dir.exists() {
        None
    } else {
        dir.parent().filter(|p| p.is_dir())
    };
    let Some(target) = target else {
        return check_with_params(
            "directory_writable",
            "unknown",
            "neither the setup directory nor its parent exists, so write access could not be checked".into(),
            json!({"path": dir.display().to_string()}),
        );
    };
    let Ok(c_path) = std::ffi::CString::new(target.as_os_str().as_encoded_bytes()) else {
        return check_with_params(
            "directory_writable",
            "blocked",
            "the setup path contains a NUL byte".into(),
            json!({"path": dir.display().to_string()}),
        );
    };
    // SAFETY: c_path is a valid NUL-terminated string; access(2) only reads it.
    let ok = unsafe { libc::access(c_path.as_ptr(), libc::W_OK | libc::X_OK) } == 0;
    if ok {
        check_with_params(
            "directory_writable",
            "pass",
            format!("the agent can create files in {}", target.display()),
            json!({"path": target.display().to_string()}),
        )
    } else {
        check_with_params(
            "directory_writable",
            "blocked",
            format!(
                "the agent user cannot create files in {}; Apply cannot run here. Run the printed setup commands as root instead",
                target.display()
            ),
            json!({"path": target.display().to_string()}),
        )
    }
}

fn remediation(id: &str) -> &'static str {
    match id {
        "planner" => "Fix the highlighted setting; the same rule applies on the command line.",
        "direction_support" => {
            "Choose the Direct direction. Reverse is offered only for tcp-tls, as a Preview."
        }
        "directory" => "Create the setup directory or choose another one.",
        "setup_helper" => {
            "Run sudo scripts/install-agent-control.sh --instance NAME (or install.sh --register NAME) to install the root setup helper."
        }
        "pki_helper" => {
            "Run sudo scripts/install-agent-control.sh --instance NAME to install the root PKI CSR helper."
        }
        "directory_writable" => {
            "Run the printed setup commands as root on this server; the panel Apply button stays disabled here."
        }
        "existing_pairing" => {
            "Choose another directory or instance; setup never overwrites a pairing."
        }
        "pki_files" => {
            "Complete the panel TLS certificate step: create or recover the CSR, obtain an offline CA signature, and import the node certificate, CA and CRL before Init."
        }
        "node_key" => "Choose another directory; setup never overwrites a node key.",
        "service_port" => "Start the local service, or pick a free port.",
        "tunnel_port" => "Check whether a tunnel already runs on this port, or pick another port.",
        "service_unit" => "Run scripts/install.sh to install the systemd unit.",
        "peer_reachability" => {
            "Start the peer first, check its address and port, and allow the port in its firewall."
        }
        "peer_identity" => {
            "Identity is verified when pairing; compare the fingerprints on both servers."
        }
        "firewall" => "Check the firewall on both servers by hand; the agent cannot inspect it.",
        _ => "",
    }
}

fn check_meta(id: &str, result: &str) -> (&'static str, &'static str) {
    let scope = if matches!(id, "peer_reachability" | "peer_identity" | "firewall") {
        "peer"
    } else {
        "local"
    };
    let source = match (id, result) {
        (_, "unknown") => "not-observed",
        ("peer_reachability", _) => "network-probe",
        _ => "local-observation",
    };
    (scope, source)
}

fn preflight_report(checks: Vec<Value>) -> Value {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let checks: Vec<Value> = checks
        .into_iter()
        .map(|mut c| {
            let id = c["id"].as_str().unwrap_or("").to_string();
            let result = c["result"].as_str().unwrap_or("").to_string();
            let (scope, source) = check_meta(&id, &result);
            if c.get("code").is_none() {
                c["code"] = json!(format!("pf.{id}.{result}"));
            }
            if c.get("params").is_none() {
                c["params"] = json!({});
            }
            c["scope"] = json!(scope);
            c["source"] = json!(source);
            c["checked_at"] = json!(now);
            if result != "pass" {
                c["remediation"] = json!(remediation(&id));
            }
            c
        })
        .collect();
    let has = |r: &str| checks.iter().any(|c| c["result"] == r);
    let overall = if has("blocked") {
        "blocked"
    } else if has("unknown") {
        "unknown"
    } else if has("warning") {
        "warning"
    } else {
        "pass"
    };
    json!({"overall": overall, "checks": checks, "applied": false, "apply_available": true})
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyBody {
    stage: crate::apply::Stage,
    /// Must be literally `true`: Apply writes files on this host.
    confirm: bool,
    idempotency_key: String,
    plan: serde_json::Value,
    bundle: Option<String>,
    checksum: Option<String>,
}

/// Authorized, gated Apply -> Verify -> Receipt for the two local setup stages (ADR-0022).
async fn setup_apply(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    let Some(state_dir) = &ctx.state_dir else {
        return (
            404,
            json!({"error": "desired state is disabled; receipts need the state directory"}),
        );
    };
    let req: ApplyBody = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid request", "detail": error.to_string()}),
            );
        }
    };
    if !req.confirm {
        return (422, json!({"error": "apply requires \"confirm\": true"}));
    }
    if !crate::apply::valid_key(&req.idempotency_key) {
        return (
            422,
            json!({"error": "idempotency_key must be 8-64 characters of A-Z a-z 0-9 - _"}),
        );
    }
    let plan_bytes = req.plan.to_string().into_bytes();
    let plan: PlanBody = match serde_json::from_slice(&plan_bytes) {
        Ok(p) => p,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid plan", "detail": error.to_string()}),
            );
        }
    };
    let request = crate::apply::ApplyRequest {
        stage: req.stage,
        plan: plan.to_request(),
        key: req.idempotency_key,
        bundle: req.bundle,
        checksum: req.checksum,
    };
    // One apply at a time per agent.
    let _guard = ctx.lock.lock().await;
    let gate = if request.stage == crate::apply::Stage::Init {
        let (code, report) = preflight(ctx, &plan_bytes).await;
        if code != 200 {
            return (code, report);
        }
        let list = report["checks"].as_array().cloned().unwrap_or_default();
        // Only checks about this host gate the local init; peer reachability is reported, not required.
        let blocked = list
            .iter()
            .filter(|c| c["result"] == "blocked" && c["scope"] != "peer")
            .filter_map(|c| c["id"].as_str().map(str::to_string))
            .collect();
        Some(crate::apply::Gate {
            overall: report["overall"].as_str().unwrap_or("unknown").to_string(),
            checks: list
                .iter()
                .map(|c| {
                    (
                        c["id"].as_str().unwrap_or("").to_string(),
                        c["result"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect(),
            blocked,
        })
    } else {
        None
    };
    let receipts_dir = state_dir.join("receipts");
    if let Some(name) = &ctx.instance {
        if !request.stage.is_lifecycle() && !ctx.via_helper(&request.plan) {
            return (
                422,
                json!({"error": format!("this agent sets up only instance {name} in {}", ctx.config_dir.display())}),
            );
        }
    }
    let blocked = gate.as_ref().is_some_and(|g| !g.blocked.is_empty());
    if !request.stage.is_lifecycle() && ctx.via_helper(&request.plan) && !blocked {
        let (code, receipt) = match helper_apply(ctx, &request, &receipts_dir).await {
            Ok(out) => out,
            Err((code, error)) => return (code, json!({"error": error})),
        };
        if receipt["replayed"] != json!(true) {
            let stage = request.stage.as_str();
            let _ = audit(
                state_dir,
                ctx,
                AuditEvent {
                    action: "apply",
                    result: receipt["result"].as_str().unwrap_or("conflict"),
                    resource: format!("setup/{stage}"),
                    node: Some(&request.plan.node_id),
                    instance: request.plan.instance.as_deref(),
                    sha256: receipt["request_sha256"].as_str().unwrap_or_default(),
                    detail: stage,
                    receipt_id: receipt["id"].as_str(),
                },
            );
        }
        return (code, receipt);
    }
    // Start waits for systemd; keep the async runtime free while it does.
    let (code, receipt) = match tokio::task::spawn_blocking({
        let request = request.clone();
        move || crate::apply::run(&request, &receipts_dir, gate.as_ref())
    })
    .await
    {
        Ok(out) => out,
        Err(e) => return (500, json!({"error": format!("apply task failed: {e}")})),
    };
    let digest = receipt["request_sha256"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let result = receipt["result"].as_str().unwrap_or("conflict");
    if receipt["replayed"] != json!(true) {
        let stage = request.stage.as_str();
        let _ = audit(
            state_dir,
            ctx,
            AuditEvent {
                action: "apply",
                result,
                resource: format!("setup/{stage}"),
                node: Some(&request.plan.node_id),
                instance: request.plan.instance.as_deref(),
                sha256: &digest,
                detail: stage,
                receipt_id: receipt["id"].as_str(),
            },
        );
    }
    (code, receipt)
}

/// `init`/`join` of the bound instance through the root setup helper (ADR-0026). The agent keeps
/// its own copy of the receipt (idempotent replay) and accepts the helper's answer only when it
/// carries this request's key and digest.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PkiCertificateBody {
    request_id: String,
    node_id: String,
    server_name: String,
    confirm: bool,
    certificate_pem: String,
    ca_pem: String,
    crl_pem: String,
}

/// Installs only a fully validated public credential set. The root helper stages an immutable
/// version and atomically switches one symlink; this endpoint never restarts or applies a tunnel.
async fn pki_certificate_action(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    const MAX_CERTIFICATE_BODY_BYTES: usize = crate::pki_helper::MAX_REQUEST_BYTES as usize;
    if body.len() > MAX_CERTIFICATE_BODY_BYTES {
        return (
            413,
            json!({"error": "certificate upload exceeds the bounded request size"}),
        );
    }
    let Some(state_dir) = ctx.state_dir.as_ref() else {
        return (
            404,
            json!({"error": "PKI operations are disabled; audit state is unavailable"}),
        );
    };
    let Some(name) = ctx.instance.as_deref() else {
        return (
            409,
            json!({"error": "PKI enrollment requires an instance-bound agent"}),
        );
    };
    if !crate::apply::valid_instance(name) || !ctx.pki.supports_config_dir(&ctx.config_dir) {
        return (
            409,
            json!({"error": "PKI helper is not bound to the fixed system config directory"}),
        );
    }
    let req: PkiCertificateBody = match serde_json::from_slice(body) {
        Ok(req) => req,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid certificate upload request", "detail": error.to_string()}),
            );
        }
    };
    if !req.confirm {
        return (
            409,
            json!({"error": "explicit certificate installation confirmation is required"}),
        );
    }
    if !crate::apply::valid_key(&req.request_id)
        || !crate::pki_helper::valid_node_id(&req.node_id)
        || crate::pki_helper::expected_server_san(&req.server_name).is_err()
    {
        return (
            422,
            json!({"error": "request ID, node identity or DNS/IP server name is invalid"}),
        );
    }
    if req.certificate_pem.is_empty()
        || req.certificate_pem.len() > crate::pki_helper::MAX_CERTIFICATE_BYTES
        || req.ca_pem.is_empty()
        || req.ca_pem.len() > crate::pki_helper::MAX_CA_BYTES
        || req.crl_pem.is_empty()
        || req.crl_pem.len() > crate::pki_helper::MAX_CRL_BYTES
    {
        return (
            413,
            json!({"error": "certificate, CA or CRL PEM is empty or exceeds its individual size limit"}),
        );
    }
    let request = crate::pki_helper::certificate_request_document(
        &req.request_id,
        &req.node_id,
        &req.server_name,
        &req.certificate_pem,
        &req.ca_pem,
        &req.crl_pem,
    );
    let request_bytes = match serde_json::to_vec(&request) {
        Ok(bytes) if bytes.len() as u64 <= crate::pki_helper::MAX_REQUEST_BYTES => bytes,
        _ => {
            return (
                413,
                json!({"error": "encoded certificate upload exceeds the root helper request limit"}),
            );
        }
    };
    let digest = hex::encode(Sha256::digest(&request_bytes));
    let operation = crate::pki_helper::PkiOperation::InstallCertificate;
    // Serialize credential installation with other state-changing agent operations, but
    // keep the blocking helper wait off the async runtime worker (the helper may take 65 s).
    let _guard = ctx.lock.lock().await;
    let helper = ctx.pki.clone();
    let instance = name.to_owned();
    let receipt = match tokio::task::spawn_blocking(move || helper.submit(&instance, &request))
        .await
    {
        Ok(Ok(receipt)) => receipt,
        Ok(Err(error)) => {
            audit_pki_csr(
                state_dir,
                ctx,
                name,
                &req.node_id,
                operation,
                &digest,
                &req.request_id,
                "helper_error",
            );
            return (
                503,
                json!({"error": "root PKI helper did not complete certificate installation", "detail": error}),
            );
        }
        Err(error) => {
            audit_pki_csr(
                state_dir,
                ctx,
                name,
                &req.node_id,
                operation,
                &digest,
                &req.request_id,
                "helper_task_error",
            );
            return (
                500,
                json!({"error": format!("PKI helper task failed: {error}")}),
            );
        }
    };
    let result = receipt["result"].as_str().unwrap_or_default();
    if result != "installed" {
        audit_pki_csr(
            state_dir,
            ctx,
            name,
            &req.node_id,
            operation,
            &digest,
            &req.request_id,
            "refused",
        );
        return (
            409,
            json!({"error": "certificate set was refused; the active credential set was not changed", "detail": receipt["reason"], "receipt": receipt}),
        );
    }
    let set_id = receipt["active_set"].as_str().unwrap_or_default();
    let fingerprint = receipt["certificate_sha256"].as_str().unwrap_or_default();
    let not_after = receipt["certificate_not_after"]
        .as_i64()
        .unwrap_or_default();
    let crl_remaining = receipt["crl_seconds_remaining"]
        .as_i64()
        .unwrap_or_default();
    if receipt["receipt_version"] != json!(1)
        || receipt["request_id"] != json!(req.request_id)
        || receipt["operation"] != json!("install_certificate")
        || receipt["node_id"] != json!(req.node_id)
        || receipt["private_key_exported"] != json!(false)
        || set_id.len() != 64
        || !set_id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || fingerprint.len() != 64
        || !fingerprint
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || not_after <= 0
        || crl_remaining < 24 * 3600
    {
        audit_pki_csr(
            state_dir,
            ctx,
            name,
            &req.node_id,
            operation,
            &digest,
            &req.request_id,
            "invalid_receipt",
        );
        return (
            502,
            json!({"error": "root PKI helper returned an invalid certificate installation receipt"}),
        );
    }
    audit_pki_csr(
        state_dir,
        ctx,
        name,
        &req.node_id,
        operation,
        &digest,
        &req.request_id,
        "installed",
    );
    (
        200,
        json!({
            "result": "installed",
            "node_id": req.node_id,
            "certificate_sha256": fingerprint,
            "certificate_not_after": not_after,
            "crl_seconds_remaining": crl_remaining,
            "active_set": set_id,
            "service_restarted": false,
            "private_key_exported": false
        }),
    )
}

async fn helper_apply(
    ctx: &Ctx,
    request: &crate::apply::ApplyRequest,
    receipts: &Path,
) -> std::result::Result<(u16, Value), (u16, String)> {
    let digest = crate::apply::request_digest(request);
    if let Some(old) = crate::apply::replay_key(receipts, &request.key, &digest) {
        return Ok(old);
    }
    let name = ctx.instance.clone().unwrap_or_default();
    let document = crate::setup_helper::request_document(request);
    let helper = ctx.setup.clone();
    let mut receipt = tokio::task::spawn_blocking(move || helper.submit(&name, &document))
        .await
        .map_err(|e| (500, format!("setup helper task failed: {e}")))?
        .map_err(|e| (503, e))?;
    if receipt["id"] != json!(request.key) || receipt["request_sha256"] != json!(digest) {
        let reason = receipt["reason"].as_str().unwrap_or("").to_string();
        return Err((
            502,
            format!(
                "the setup helper answered for another request; nothing is trusted from it. {reason}"
            ),
        ));
    }
    receipt["replayed"] = json!(false);
    crate::apply::store_receipt(receipts, &request.key, &mut receipt);
    Ok((crate::apply::result_code(&receipt), receipt))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PkiCsrBody {
    request_id: String,
    node_id: String,
    server_name: String,
    #[serde(default)]
    confirm: bool,
    /// Engine the certificate is for (`tcp-tls` default, or `baft`); it fixes the node URI SAN
    /// the root helper will require when the signed certificate is uploaded.
    #[serde(default)]
    engine: Option<crate::config::EngineKind>,
}

#[allow(clippy::too_many_arguments)]
fn audit_pki_csr(
    state_dir: &Path,
    ctx: &Ctx,
    instance: &str,
    node_id: &str,
    operation: crate::pki_helper::PkiOperation,
    digest: &str,
    request_id: &str,
    result: &str,
) {
    let _ = audit(
        state_dir,
        ctx,
        AuditEvent {
            action: "pki_csr",
            result,
            resource: "pki/csr".into(),
            node: Some(node_id),
            instance: Some(instance),
            sha256: digest,
            detail: operation.as_str(),
            receipt_id: Some(request_id),
        },
    );
}

/// Pre-Init CSR generation and recovery. The Agent never reads node.key; it only submits a
/// bounded public request to the fixed root PKI helper and validates the public receipt.
async fn pki_csr_action(
    ctx: &Ctx,
    body: &[u8],
    operation: crate::pki_helper::PkiOperation,
) -> (u16, Value) {
    const MAX_PKI_BODY_BYTES: usize = 4096;
    if body.len() > MAX_PKI_BODY_BYTES {
        return (413, json!({"error": "PKI request exceeds 4 KiB"}));
    }
    let Some(state_dir) = ctx.state_dir.as_ref() else {
        return (
            404,
            json!({"error": "PKI operations are disabled; audit state is unavailable"}),
        );
    };
    let Some(name) = ctx.instance.as_deref() else {
        return (
            409,
            json!({"error": "PKI enrollment requires an instance-bound agent"}),
        );
    };
    if !crate::apply::valid_instance(name) {
        return (409, json!({"error": "the bound instance name is invalid"}));
    }
    if !ctx.pki.supports_config_dir(&ctx.config_dir) {
        return (
            409,
            json!({"error": "the root PKI helper only serves /etc/baft-tunnel; custom config directories are not supported"}),
        );
    }
    let req: PkiCsrBody = match serde_json::from_slice(body) {
        Ok(req) => req,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid PKI request", "detail": error.to_string()}),
            );
        }
    };
    if !crate::apply::valid_key(&req.request_id) {
        return (
            422,
            json!({"error": "request_id must be 8-64 characters of A-Z a-z 0-9 - _"}),
        );
    }
    if !crate::pki_helper::valid_node_id(&req.node_id) {
        return (422, json!({"error": "node_id is invalid"}));
    }
    let expected_san = match crate::pki_helper::expected_server_san(&req.server_name) {
        Ok(value) => value,
        Err(error) => {
            return (
                422,
                json!({"error": "server_name is invalid", "detail": format!("{error:#}")}),
            );
        }
    };
    if operation == crate::pki_helper::PkiOperation::CreateCsr && !req.confirm {
        return (
            422,
            json!({"error": "CSR generation requires confirm: true"}),
        );
    }

    let requested_engine = req.engine.unwrap_or(crate::config::EngineKind::TcpTls);
    if !crate::setup::uses_certificates(requested_engine) {
        return (
            422,
            json!({"error": "PKI enrollment is only valid for tcp-tls or baft"}),
        );
    }
    let mut profile = crate::pki_helper::IdentityProfile::for_engine(requested_engine);
    // CSR generation is strictly before Init. Once a config exists, only read is available.
    if let Some(config) = ctx.config.as_ref() {
        let (local_id, engine) = match config {
            RuntimeConfig::Serve {
                local_id, engine, ..
            } => (local_id.as_str(), *engine),
            RuntimeConfig::Forward {
                local_id, engine, ..
            } => (local_id.as_str(), *engine),
        };
        if operation == crate::pki_helper::PkiOperation::CreateCsr {
            return (
                409,
                json!({"error": "CSR generation is only available before Init"}),
            );
        }
        if !crate::setup::uses_certificates(engine)
            || local_id != req.node_id
            || req.engine.is_some_and(|wanted| wanted != engine)
        {
            return (
                409,
                json!({"error": "CSR retrieval is only available for this configured tcp-tls or baft node"}),
            );
        }
        profile = crate::pki_helper::IdentityProfile::for_engine(engine);
    } else {
        if operation == crate::pki_helper::PkiOperation::CreateCsr
            && ctx.instance_config().is_some_and(|path| path.is_file())
        {
            return (
                409,
                json!({"error": "an instance config already exists; CSR generation is pre-Init only"}),
            );
        }
        let state_path = ctx.config_dir.join(crate::setup::STATE_FILE);
        let state = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&state_path)
        {
            Ok(mut file) => {
                let meta = match file.metadata() {
                    Ok(meta) => meta,
                    Err(error) => {
                        return (
                            409,
                            json!({"error": "cannot inspect existing setup state", "detail": error.to_string()}),
                        );
                    }
                };
                if !meta.is_file() || meta.len() > 16 * 1024 {
                    return (
                        409,
                        json!({"error": "existing setup state is not a safe bounded regular file"}),
                    );
                }
                let mut bytes = Vec::new();
                if let Err(error) = std::io::Read::by_ref(&mut file)
                    .take(16 * 1024 + 1)
                    .read_to_end(&mut bytes)
                {
                    return (
                        409,
                        json!({"error": "cannot read existing setup state", "detail": error.to_string()}),
                    );
                }
                if bytes.len() > 16 * 1024 {
                    return (409, json!({"error": "existing setup state exceeds 16 KiB"}));
                }
                match serde_json::from_slice::<Value>(&bytes) {
                    Ok(state) => Some(state),
                    Err(error) => {
                        return (
                            409,
                            json!({"error": "existing setup state is invalid", "detail": error.to_string()}),
                        );
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return (
                    409,
                    json!({"error": "cannot safely open existing setup state", "detail": error.to_string()}),
                );
            }
        };
        if let Some(state) = state {
            let state_engine = match state["engine"].as_str() {
                Some("tcp-tls") => crate::config::EngineKind::TcpTls,
                Some("baft") => crate::config::EngineKind::Baft,
                _ => {
                    return (
                        409,
                        json!({"error": "PKI enrollment is only valid for tcp-tls or baft"}),
                    );
                }
            };
            if req.engine.is_some_and(|wanted| wanted != state_engine) {
                return (
                    409,
                    json!({"error": "engine does not match the existing setup state"}),
                );
            }
            profile = crate::pki_helper::IdentityProfile::for_engine(state_engine);
            if state["node_id"].as_str() != Some(req.node_id.as_str()) {
                return (
                    409,
                    json!({"error": "node_id does not match the existing setup state"}),
                );
            }
        }
    }

    let request = crate::pki_helper::request_document(
        &req.request_id,
        operation,
        &req.node_id,
        &req.server_name,
        profile,
    );
    let request_bytes = match serde_json::to_vec(&request) {
        Ok(bytes) => bytes,
        Err(error) => {
            return (
                500,
                json!({"error": format!("cannot encode PKI request: {error}")}),
            );
        }
    };
    let digest = hex::encode(Sha256::digest(&request_bytes));
    let _guard = ctx.lock.lock().await;
    if let Err(error) = ctx.pki.available(name) {
        audit_pki_csr(
            state_dir,
            ctx,
            name,
            &req.node_id,
            operation,
            &digest,
            &req.request_id,
            "helper_unavailable",
        );
        return (
            503,
            json!({"error": "root PKI helper unavailable", "detail": error}),
        );
    }
    let helper = ctx.pki.clone();
    let instance = name.to_owned();
    let receipt =
        match tokio::task::spawn_blocking(move || helper.submit(&instance, &request)).await {
            Ok(Ok(receipt)) => receipt,
            Ok(Err(error)) => {
                audit_pki_csr(
                    state_dir,
                    ctx,
                    name,
                    &req.node_id,
                    operation,
                    &digest,
                    &req.request_id,
                    "helper_error",
                );
                return (
                    503,
                    json!({"error": "root PKI helper failed", "detail": error}),
                );
            }
            Err(error) => {
                audit_pki_csr(
                    state_dir,
                    ctx,
                    name,
                    &req.node_id,
                    operation,
                    &digest,
                    &req.request_id,
                    "helper_task_error",
                );
                return (
                    500,
                    json!({"error": format!("PKI helper task failed: {error}")}),
                );
            }
        };

    let expected_operation = operation.as_str();
    if receipt["request_id"] != json!(req.request_id)
        || receipt["operation"] != json!(expected_operation)
        || receipt["private_key_exported"] != json!(false)
    {
        audit_pki_csr(
            state_dir,
            ctx,
            name,
            &req.node_id,
            operation,
            &digest,
            &req.request_id,
            "invalid_receipt",
        );
        return (
            502,
            json!({"error": "PKI helper receipt did not match this request or violated key-custody policy"}),
        );
    }
    let result = receipt["result"].as_str().unwrap_or("refused");
    if result == "refused" {
        audit_pki_csr(
            state_dir,
            ctx,
            name,
            &req.node_id,
            operation,
            &digest,
            &req.request_id,
            "refused",
        );
        return (
            409,
            json!({"error": "CSR operation refused", "detail": receipt["reason"], "receipt": receipt}),
        );
    }
    let expected_result = match operation {
        crate::pki_helper::PkiOperation::CreateCsr => "created",
        crate::pki_helper::PkiOperation::ReadCsr => "retrieved",
        crate::pki_helper::PkiOperation::InstallCertificate => "installed",
    };
    let csr = receipt["csr_pem"].as_str().unwrap_or_default();
    let fingerprint = receipt["public_key_sha256"].as_str().unwrap_or_default();
    if result != expected_result
        || receipt["node_id"] != json!(req.node_id)
        || receipt["expected_server_san"] != json!(expected_san)
        || csr.len() > crate::pki_helper::MAX_CSR_BYTES as usize
        || !csr.starts_with("-----BEGIN CERTIFICATE REQUEST-----")
        || !csr
            .trim_end()
            .ends_with("-----END CERTIFICATE REQUEST-----")
        || fingerprint.len() != 64
        || !fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        audit_pki_csr(
            state_dir,
            ctx,
            name,
            &req.node_id,
            operation,
            &digest,
            &req.request_id,
            "invalid_receipt",
        );
        return (
            502,
            json!({"error": "PKI helper returned an invalid CSR receipt"}),
        );
    }
    let replayed = receipt["replayed"] == json!(true);
    audit_pki_csr(
        state_dir,
        ctx,
        name,
        &req.node_id,
        operation,
        &digest,
        &req.request_id,
        if replayed { "replayed" } else { result },
    );
    let code = if operation == crate::pki_helper::PkiOperation::CreateCsr && !replayed {
        201
    } else {
        200
    };
    (code, receipt)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LifecycleBody {
    /// `start` (and enable at boot), `stop` (and disable at boot) or `restart`.
    action: crate::apply::Stage,
    /// Must be literally `true`: this changes the running tunnel.
    confirm: bool,
    idempotency_key: String,
}

/// Panel Start / Stop / Restart for the instance this agent is bound to (`--instance`). The agent
/// only drops a request file for the root control helper; it has no other systemd rights.
async fn tunnel_lifecycle(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    let Some(state_dir) = &ctx.state_dir else {
        return (
            404,
            json!({"error": "lifecycle actions are disabled; receipts need the state directory"}),
        );
    };
    let Some(name) = ctx.instance.clone() else {
        return (
            409,
            json!({"error": "the agent was started without --instance; it does not manage a unit"}),
        );
    };
    let req: LifecycleBody = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid request", "detail": error.to_string()}),
            );
        }
    };
    if !req.confirm {
        return (
            422,
            json!({"error": "lifecycle actions require \"confirm\": true"}),
        );
    }
    if !req.action.is_lifecycle() {
        return (
            422,
            json!({"error": "action must be start, stop or restart"}),
        );
    }
    if !crate::apply::valid_key(&req.idempotency_key) {
        return (
            422,
            json!({"error": "idempotency_key must be 8-64 characters of A-Z a-z 0-9 - _"}),
        );
    }
    let operation = crate::operations::begin(
        state_dir,
        "tunnel.lifecycle",
        Some(&name),
        Some(&req.idempotency_key),
        unix_now(),
    );
    let _guard = ctx.lock.lock().await;
    let receipts_dir = state_dir.join("receipts");
    let (units, dir, stage, key) = (
        ctx.units.clone(),
        ctx.config_dir.clone(),
        req.action,
        req.idempotency_key.clone(),
    );
    let instance = name.clone();
    let (code, receipt) = match tokio::task::spawn_blocking(move || {
        crate::apply::lifecycle(stage, &instance, &dir, &key, &receipts_dir, units.as_ref())
    })
    .await
    {
        Ok(out) => out,
        Err(e) => return (500, json!({"error": format!("lifecycle task failed: {e}")})),
    };
    if receipt["replayed"] != json!(true) && receipt.get("receipt_version").is_some() {
        let digest = receipt["request_sha256"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let _ = audit(
            state_dir,
            ctx,
            AuditEvent {
                action: "lifecycle",
                result: receipt["result"].as_str().unwrap_or("conflict"),
                resource: format!("tunnel/{}", stage.as_str()),
                node: None,
                instance: Some(&name),
                sha256: &digest,
                detail: stage.as_str(),
                receipt_id: receipt["id"].as_str(),
            },
        );
    }
    if let Some(started) = operation {
        if !started.replayed {
            let state = if (200..300).contains(&code) {
                crate::operations::State::Succeeded
            } else {
                crate::operations::State::Failed
            };
            crate::operations::finish(
                state_dir,
                &started.operation.id,
                state,
                Some(json!({"http_status": code, "receipt": &receipt})),
                receipt["result"].as_str().or(receipt["error"].as_str()),
                unix_now(),
            );
        }
    }
    (code, receipt)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ManageBody {
    /// Must be literally `true`.
    confirm: bool,
    idempotency_key: String,
    /// Remove only: the instance name typed again by the operator.
    #[serde(default)]
    confirm_name: Option<String>,
    /// Edit only: the new primary peer address (IP) of a forward (dialing) node.
    #[serde(default)]
    peer_host: Option<String>,
    /// Edit only: replaces the backup peer addresses (IP, at most 3); absent or empty clears them.
    #[serde(default)]
    backup_peer_hosts: Option<Vec<String>>,
}

/// Key for a lifecycle step inside a remove/edit (same character rules, at most 64).
fn sub_key(key: &str, step: &str) -> String {
    hex::encode(Sha256::digest(format!("{key}\0{step}").as_bytes()))
}

/// Remove or edit the instance this agent is bound to (ADR-0055). The agent decides the order
/// (stop, helper, restart) and the rollback; file changes happen only in the root tunnel helper.
async fn tunnel_manage(ctx: &Ctx, body: &[u8], remove: bool) -> (u16, Value) {
    let Some(state_dir) = &ctx.state_dir else {
        return (
            404,
            json!({"error": "tunnel changes are disabled; receipts need the state directory"}),
        );
    };
    let Some(name) = ctx.instance.clone() else {
        return (
            409,
            json!({"error": "the agent was started without --instance; it does not manage a unit"}),
        );
    };
    let req: ManageBody = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid request", "detail": error.to_string()}),
            );
        }
    };
    if !req.confirm {
        return (
            422,
            json!({"error": "this action requires \"confirm\": true"}),
        );
    }
    if !crate::apply::valid_key(&req.idempotency_key) {
        return (
            422,
            json!({"error": "idempotency_key must be 8-64 characters of A-Z a-z 0-9 - _"}),
        );
    }
    let op = if remove {
        if req.peer_host.is_some() || req.backup_peer_hosts.is_some() {
            return (422, json!({"error": "remove takes no peer addresses"}));
        }
        if req.confirm_name.as_deref() != Some(name.as_str()) {
            return (
                422,
                json!({"error": format!("type the tunnel name ({name}) in confirm_name to remove it")}),
            );
        }
        crate::tunnel_helper::Op::Remove
    } else {
        if req.confirm_name.is_some() || req.peer_host.is_none() {
            return (
                422,
                json!({"error": "edit takes peer_host (and optional backup_peer_hosts)"}),
            );
        }
        crate::tunnel_helper::Op::Edit
    };
    let backups = req.backup_peer_hosts.clone().filter(|b| !b.is_empty());
    let request = json!({"op": op.as_str(), "instance": name, "peer_host": req.peer_host,
        "backup_peer_hosts": backups});
    let digest = hex::encode(Sha256::digest(request.to_string().as_bytes()));
    let key = req.idempotency_key.clone();
    let _guard = ctx.lock.lock().await;
    let receipts = state_dir.join("receipts");
    if let Some(old) = crate::apply::replay_key(&receipts, &key, &digest) {
        return old;
    }
    let operation = crate::operations::begin(
        state_dir,
        if remove {
            "tunnel.remove"
        } else {
            "tunnel.edit"
        },
        Some(&name),
        Some(&key),
        unix_now(),
    );
    let helper_req = crate::tunnel_helper::Request {
        op,
        key: key.clone(),
        peer_host: req.peer_host.clone(),
        backup_peer_hosts: backups,
        action: None,
        profile: None,
    };
    let (units, manage, dir) = (
        ctx.units.clone(),
        ctx.manage.clone(),
        ctx.config_dir.clone(),
    );
    let (inst, rdir, dg) = (name.clone(), receipts.clone(), digest.clone());
    let mut receipt = match tokio::task::spawn_blocking(move || {
        manage_steps(
            &inst,
            &dir,
            &rdir,
            &dg,
            helper_req,
            units.as_ref(),
            manage.as_ref(),
        )
    })
    .await
    {
        Ok(r) => r,
        Err(e) => return (500, json!({"error": format!("tunnel task failed: {e}")})),
    };
    crate::apply::store_receipt(&receipts, &key, &mut receipt);
    let _ = audit(
        state_dir,
        ctx,
        AuditEvent {
            action: "tunnel_manage",
            result: receipt["result"].as_str().unwrap_or("failed"),
            resource: format!("tunnel/{}", op.as_str()),
            node: None,
            instance: Some(&name),
            sha256: &digest,
            detail: op.as_str(),
            receipt_id: receipt["id"].as_str(),
        },
    );
    let code = crate::apply::result_code(&receipt);
    if let Some(started) = operation {
        if !started.replayed {
            let state = if (200..300).contains(&code) {
                crate::operations::State::Succeeded
            } else {
                crate::operations::State::Failed
            };
            crate::operations::finish(
                state_dir,
                &started.operation.id,
                state,
                Some(json!({"http_status": code, "receipt": &receipt})),
                receipt["result"].as_str().or(receipt["error"].as_str()),
                unix_now(),
            );
        }
    }
    (code, receipt)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyBody {
    /// Must be literally `true` (ADR-0022 decision 2).
    confirm: bool,
    idempotency_key: String,
    /// Closed set: `enable`, `disable`, `select`, `reset`. An unknown action is a 422.
    action: crate::tunnel_helper::PolicyAction,
    /// `select` only; refused for the other three so a typo cannot be mistaken for intent.
    #[serde(default)]
    profile: Option<String>,
}

fn policy_code(receipt: &Value) -> u16 {
    match receipt["result"].as_str() {
        Some("configured" | "unchanged") => 200,
        Some("refused") => 409,
        _ => 500,
    }
}

/// ADR-0057: the pack's write surface. One typed action changes one of the three existing inputs
/// (the switch drop-in, `policy.profile`, `policy.adaptive`) through the root helper; nothing here
/// reads or reports a "status", and the receipt never claims the pack is active.
async fn policy_apply(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    let Some(state_dir) = &ctx.state_dir else {
        return (
            404,
            json!({"error": "policy changes are disabled; receipts need the state directory"}),
        );
    };
    let Some(name) = ctx.instance.clone() else {
        return (
            409,
            json!({"error": "the agent was started without --instance; it does not manage a unit"}),
        );
    };
    let req: PolicyBody = match serde_json::from_slice(body) {
        Ok(req) => req,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid request", "detail": error.to_string()}),
            );
        }
    };
    if !req.confirm {
        return (
            422,
            json!({"error": "this action requires \"confirm\": true"}),
        );
    }
    if !crate::apply::valid_key(&req.idempotency_key) {
        return (
            422,
            json!({"error": "idempotency_key must be 8-64 characters of A-Z a-z 0-9 - _"}),
        );
    }
    let action = req.action;
    match action {
        crate::tunnel_helper::PolicyAction::Select => {
            if req.profile.as_deref().is_none_or(str::is_empty) {
                return (422, json!({"error": "select needs a profile id"}));
            }
        }
        _ => {
            if req.profile.is_some() {
                return (
                    422,
                    json!({"error": format!("{} takes no profile", action.as_str())}),
                );
            }
        }
    }
    // ADR-0057 decision 3: without the feature the pack cannot run, so accepting `enable` or
    // `select` would record a state that can never take effect.
    if matches!(
        action,
        crate::tunnel_helper::PolicyAction::Enable | crate::tunnel_helper::PolicyAction::Select
    ) && cfg!(not(feature = "policy-pack"))
    {
        return (
            409,
            json!({
                "error": "feature_not_compiled",
                "detail": "this agent was built without the policy-pack feature, so the pack cannot run; install a build with --features policy-pack"
            }),
        );
    }
    let request = json!({"op": "policy", "instance": name, "action": action.as_str(),
        "profile": req.profile});
    let digest = hex::encode(Sha256::digest(request.to_string().as_bytes()));
    let key = req.idempotency_key.clone();
    let _guard = ctx.lock.lock().await;
    let receipts = state_dir.join("receipts");
    let helper_req = crate::tunnel_helper::Request {
        op: crate::tunnel_helper::Op::Policy,
        key: key.clone(),
        peer_host: None,
        backup_peer_hosts: None,
        action: Some(action),
        profile: req.profile.clone(),
    };
    if let Some((code, old)) = crate::apply::replay_key(&receipts, &key, &digest) {
        // A replay is the same answer again: a refusal replays as 409, never as a
        // transport-level success. An answer that is not a policy receipt (the same key with a
        // different request) keeps the status the replay itself chose.
        let code = if old.get("result").is_some() {
            policy_code(&old)
        } else {
            code
        };
        return (code, old);
    }
    let (manage, rdir, dg) = (ctx.manage.clone(), receipts.clone(), digest.clone());
    let inst = name.clone();
    let mut receipt = match tokio::task::spawn_blocking(move || {
        policy_steps(&inst, &rdir, &dg, helper_req, manage.as_ref())
    })
    .await
    {
        Ok(receipt) => receipt,
        Err(error) => {
            return (
                500,
                json!({"error": format!("policy task failed: {error}")}),
            );
        }
    };
    if receipt["result"] == "failed" {
        // The helper was never dispatched to (its socket was unavailable), so nothing was written
        // and this is not a policy outcome. A stored receipt would make the same key replay the
        // failure instead of applying the request once the socket is back.
        let _ = audit(
            state_dir,
            ctx,
            AuditEvent {
                action: "policy_apply",
                result: "failed",
                resource: format!("policy/{}", action.as_str()),
                node: None,
                instance: Some(&name),
                sha256: &digest,
                detail: action.as_str(),
                receipt_id: None,
            },
        );
        return (
            503,
            json!({
                "error": "helper_unavailable",
                "detail": receipt["reason"].clone(),
                "note": "nothing was written; retry the same request with the same idempotency key once the helper is reachable"
            }),
        );
    }
    if receipt["result"] == "unknown" {
        // No receipt: the helper may have written the files, and a stored "unknown" would replay
        // as if it were an outcome. The operator is told what to inspect instead.
        let _ = audit(
            state_dir,
            ctx,
            AuditEvent {
                action: "policy_apply",
                result: "unknown",
                resource: format!("policy/{}", action.as_str()),
                node: None,
                instance: Some(&name),
                sha256: &digest,
                detail: action.as_str(),
                receipt_id: None,
            },
        );
        return (500, receipt);
    }
    // ADR-0057: one audit line per apply. If the log cannot take it, the completed write must not
    // look fully recorded, and the failure has to be visible without repeating the write.
    let recorded = audit(
        state_dir,
        ctx,
        AuditEvent {
            action: "policy_apply",
            result: receipt["result"].as_str().unwrap_or("failed"),
            resource: format!("policy/{}", action.as_str()),
            node: None,
            instance: Some(&name),
            sha256: &digest,
            detail: action.as_str(),
            receipt_id: receipt["id"].as_str(),
        },
    );
    if let Err(error) = &recorded {
        eprintln!("policy apply: the audit line could not be written: {error:#}");
        receipt["audit_recorded"] = json!(false);
        receipt["audit_error"] = json!(format!("{error:#}"));
    }
    crate::apply::store_receipt(&receipts, &key, &mut receipt);
    (policy_code(&receipt), receipt)
}

/// The agent's receipt around the helper's answer: ADR-0057's closed result set, one step, and the
/// helper's own fields passed through unchanged (nothing is re-derived on this side).
fn policy_steps(
    name: &str,
    _receipts: &Path,
    digest: &str,
    req: crate::tunnel_helper::Request,
    manage: &dyn crate::tunnel_helper::ManageHelper,
) -> Value {
    let action = req
        .action
        .unwrap_or(crate::tunnel_helper::PolicyAction::Reset);
    let mut rc = json!({
        "receipt_version": 1, "id": req.key, "stage": format!("policy-{}", action.as_str()),
        "started_at": unix_now(), "request_sha256": digest, "replayed": false,
        "instance": name, "action": action.as_str(), "steps": [],
        "secrets": "none recorded: file names only; key material, the agent token and file contents are never written to a receipt",
    });
    let out = manage.submit(name, &req).unwrap_or_else(helper_error);
    rc["steps"] = json!([{"step": "policy_write", "result": out["result"],
        "files": out["files"], "reason": out.get("reason")}]);
    if out["result"] == "unknown" {
        rc["result"] = json!("unknown");
        rc["reason"] = json!(UNKNOWN_NOTE);
        rc["finished_at"] = json!(unix_now());
        return rc;
    }
    for field in [
        "files",
        "backup",
        "previous",
        "requested",
        "restart_required",
        "verification",
        "next_commands",
        "cause",
        "failed_step",
        "restored",
        "file_state",
        "unconfirmed",
        "recovery_error",
        "operator_action",
    ] {
        if let Some(value) = out.get(field) {
            rc[field] = value.clone();
        }
    }
    rc["result"] = match out["result"].as_str() {
        Some("applied") => json!("configured"),
        Some(other) => json!(other),
        None => json!("unknown"),
    };
    if out["result"] != "applied" {
        rc["reason"] = out.get("reason").cloned().unwrap_or(Value::Null);
    }
    rc["finished_at"] = json!(unix_now());
    rc
}

/// A submit error: `unknown` when the helper may have acted (late or foreign result), else `failed`.
fn helper_error(e: String) -> Value {
    let unknown = e.starts_with(crate::tunnel_helper::UNKNOWN_OUTCOME);
    json!({"result": if unknown { "unknown" } else { "failed" }, "reason": e})
}

const UNKNOWN_NOTE: &str =
    "the root helper's outcome is unknown; check the tunnel's files and state before retrying";

fn manage_steps(
    name: &str,
    dir: &Path,
    receipts: &Path,
    digest: &str,
    req: crate::tunnel_helper::Request,
    units: &dyn crate::apply::Units,
    manage: &dyn crate::tunnel_helper::ManageHelper,
) -> Value {
    use crate::apply::Stage;
    use crate::tunnel_helper::Op;
    let key = req.key.clone();
    let op = req.op;
    let mut rc = json!({
        "receipt_version": 1, "id": key, "stage": format!("tunnel-{}", op.as_str()),
        "started_at": unix_now(), "request_sha256": digest, "replayed": false,
        "instance": name, "steps": [],
        "secrets": "none recorded: file names only; key material, the agent token and file contents are never written to a receipt",
    });
    let mut steps: Vec<Value> = Vec::new();
    let lifecycle = |stage: Stage, step: &str, steps: &mut Vec<Value>| -> bool {
        let (_, r) =
            crate::apply::lifecycle(stage, name, dir, &sub_key(&key, step), receipts, units);
        let ok = r["result"] == "applied";
        steps.push(
            json!({"step": step, "result": r["result"], "receipt": r["id"],
            "reason": r.get("reason")}),
        );
        ok
    };
    let finish = |mut rc: Value, steps: Vec<Value>, result: &str, reason: Option<String>| {
        rc["steps"] = json!(steps);
        rc["result"] = json!(result);
        if let Some(r) = reason {
            rc["reason"] = json!(r);
        }
        rc["finished_at"] = json!(unix_now());
        rc
    };
    let before = units.state(name);
    let was_up = matches!(
        before.active.as_str(),
        "active" | "activating" | "reloading"
    );
    rc["before"] = json!({"active_state": before.active, "enabled": before.enabled});
    match op {
        Op::Remove => {
            if (was_up || before.enabled == "enabled")
                && !lifecycle(Stage::Stop, "stop", &mut steps)
            {
                return finish(
                    rc,
                    steps,
                    "failed",
                    Some("the tunnel could not be stopped; nothing was removed".into()),
                );
            }
            let out = manage.submit(name, &req).unwrap_or_else(helper_error);
            steps.push(
                json!({"step": "remove_files", "result": out["result"], "files": out["files"],
                "reason": out.get("reason")}),
            );
            if out["result"] == "unknown" {
                return finish(rc, steps, "unknown", Some(UNKNOWN_NOTE.into()));
            }
            if out["result"] == "applied" {
                rc["files_removed"] = out["files"].clone();
                rc["backup"] = out["backup"].clone();
                rc["not_done"] = json!([
                    "the peer node was not changed; remove the tunnel there too",
                    "operator PKI files (node.key, node.crt, ca.crt, ca.crl) were kept",
                    "the agent and its root helpers stay installed; the panel returns to setup",
                ]);
                rc["rollback"] = json!({"performed": false,
                    "how_to_undo": "the removed files are kept in the root-only backup named above (the newest 3 per tunnel)"});
                return finish(rc, steps, "applied", None);
            }
            let restored =
                before.enabled == "enabled" && lifecycle(Stage::Start, "restore", &mut steps);
            rc["rollback"] = json!({"performed": true, "service_restarted": restored});
            finish(
                rc,
                steps,
                if out["result"] == "refused" {
                    "refused"
                } else {
                    "rolled_back"
                },
                Some(format!(
                    "removal did not happen: {}",
                    out["reason"].as_str().unwrap_or("unknown")
                )),
            )
        }
        // ADR-0057 writes have their own route and receipt; this function is remove/edit only.
        Op::Policy => unreachable!("policy writes do not use the tunnel lifecycle"),
        Op::Edit | Op::Revert => {
            let out = manage.submit(name, &req).unwrap_or_else(helper_error);
            steps.push(
                json!({"step": "edit_files", "result": out["result"], "files": out["files"],
                "reason": out.get("reason")}),
            );
            if out["result"] == "unknown" {
                return finish(rc, steps, "unknown", Some(UNKNOWN_NOTE.into()));
            }
            if out["result"] != "applied" {
                rc["changes"] = json!([]);
                return finish(
                    rc,
                    steps,
                    if out["result"] == "refused" {
                        "refused"
                    } else {
                        "failed"
                    },
                    Some(format!(
                        "nothing was changed: {}",
                        out["reason"].as_str().unwrap_or("unknown")
                    )),
                );
            }
            rc["files_changed"] = out["files"].clone();
            rc["backup"] = out["backup"].clone();
            if !was_up {
                rc["service"] =
                    json!("not running; the new peer address is used at the next start");
                return finish(rc, steps, "applied", None);
            }
            if lifecycle(Stage::Restart, "restart", &mut steps) {
                return finish(rc, steps, "applied", None);
            }
            // Rollback: put the old files back and bring the unit up on them again.
            let revert = crate::tunnel_helper::Request {
                op: Op::Revert,
                key: req.key.clone(),
                peer_host: None,
                backup_peer_hosts: None,
                action: None,
                profile: None,
            };
            let back = manage.submit(name, &revert).unwrap_or_else(helper_error);
            steps.push(json!({"step": "revert_files", "result": back["result"], "reason": back.get("reason")}));
            let up = matches!(units.state(name).active.as_str(), "active" | "activating");
            let again = if up { Stage::Restart } else { Stage::Start };
            let restarted = lifecycle(again, "rollback", &mut steps);
            rc["rollback"] = json!({"performed": true, "files_restored": back["result"] == "applied",
                "service_restarted": restarted});
            finish(rc, steps, "rolled_back",
                Some("the tunnel did not come back with the new peer address; the previous configuration was restored".into()))
        }
    }
}

fn shell_quote(value: &str) -> Result<String> {
    if value.contains('\'') || value.chars().any(char::is_control) {
        bail!("value contains characters that cannot be quoted safely");
    }
    Ok(format!("'{value}'"))
}

/// Wizard backend: the same validated `setup::plan` as the CLI. Writes nothing and runs nothing;
/// it returns the exact commands the operator then runs on the host.
fn setup_plan(body: &[u8]) -> (u16, Value) {
    let request: PlanBody = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(error) => {
            return (
                422,
                json!({"error": "invalid request", "detail": error.to_string()}),
            );
        }
    };
    let result = (|| -> Result<Value> {
        let req = request.to_request();
        let plan = crate::setup::plan(&req)?;
        let dir = shell_quote(&req.dir.to_string_lossy())?;
        let enum_arg = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let engine = req.engine.as_str().to_string();
        let role = enum_arg(&serde_json::to_value(req.role)?);
        let direction = enum_arg(&serde_json::to_value(req.direction)?);
        let mut init = format!(
            "baft-tunnel setup init --engine {engine} --role {role} --direction {direction} --protocol-version {} --node-id {} --peer-id {} --tunnel-id {} --service-port {} --tunnel-port {} --dir {dir}",
            req.protocol_version,
            shell_quote(&req.node_id)?,
            shell_quote(&req.peer_id)?,
            shell_quote(&req.tunnel_id)?,
            req.service_port,
            req.tunnel_port
        );
        if let Some(h) = &req.peer_host {
            init += &format!(" --peer-host {}", shell_quote(h)?);
        }
        for h in &req.backup_peer_hosts {
            init += &format!(" --backup-peer-host {}", shell_quote(h)?);
        }
        if let Some(n) = &req.server_name {
            init += &format!(" --server-name {}", shell_quote(n)?);
        }
        if let Some(name) = &req.instance {
            init += &format!(" --instance {}", shell_quote(name)?);
        }
        let join = format!(
            "baft-tunnel setup join --dir {dir} --bundle <peer bundle.json> --checksum <peer checksum>"
        );
        let commands: Vec<String> = match &req.instance {
            // Installed service: the unit runs as the baft-tunnel user, so it must own its key.
            Some(name) => {
                let key = if crate::setup::uses_certificates(req.engine) {
                    "node.key"
                } else {
                    "node.noise"
                };
                let d = req.dir.to_string_lossy();
                vec![
                    init,
                    join,
                    format!(
                        "chown baft-tunnel:baft-tunnel {}",
                        shell_quote(&format!("{d}/{key}"))?
                    ),
                    // setup writes NAME.json as root:root 0640; the unit reads it as baft-tunnel.
                    format!(
                        "chgrp baft-tunnel {}",
                        shell_quote(&format!("{d}/{name}.json"))?
                    ),
                    format!("systemctl enable --now baft-tunnel@{name}"),
                ]
            }
            None => vec![
                init,
                join,
                format!(
                    "baft-tunnel apply --config {}/config.json --confirm",
                    req.dir.to_string_lossy()
                ),
            ],
        };
        let files: Vec<Value> = plan
            .files
            .iter()
            .map(|f| json!({"path": f.path.to_string_lossy(), "mode": f.mode, "note": f.note}))
            .collect();
        Ok(
            json!({"config": plan.config, "files": files, "pending": plan.pending, "commands": commands, "applied": false}),
        )
    })();
    match result {
        Ok(v) => (200, v),
        Err(error) => (
            422,
            json!({"error": "plan rejected", "detail": format!("{error:#}")}),
        ),
    }
}

fn history(ctx: &Ctx) -> Value {
    let history = ctx.history.lock().unwrap_or_else(|e| e.into_inner());
    let samples: Vec<Value> = history
        .iter()
        .map(|s| json!({"t": s.ts, "up": s.up, "rtt_ms": s.rtt_ms}))
        .collect();
    let now = unix_now();
    let long = ctx.long.lock().unwrap_or_else(|e| e.into_inner());
    json!({
        "interval_s": SAMPLE_SECONDS,
        "capacity": HISTORY_LEN,
        "samples": samples,
        "long": long.view(now),
        "alerts": long.alerts(now),
        "diagnostics_runs": long.diagnostics_runs(now),
    })
}

/// Certificate and CRL lifetime, when the engine uses them. Values are seconds (negative = expired).
/// A CRL file the engine will not load (unparseable, expired-list rules, or a bundle with two lists
/// from one issuer) publishes its reason as `crl_error`, because `crl_state: unknown` alone cannot
/// tell an operator "no CRL here" from "this file is refused and every new connection is refused".
fn security(config: &RuntimeConfig) -> Value {
    let Some((crl, cert)) = config.tls_files() else {
        return json!({"engine": config.engine_name(), "tls": false});
    };
    let (crl_remaining, crl_error) = crl_reading(crl);
    let cert_remaining = crate::tls::certificate_seconds_remaining(cert).ok();
    json!({
        "engine": config.engine_name(),
        "tls": true,
        "crl_seconds_remaining": crl_remaining,
        "crl_state": crl_state(crl_remaining),
        "crl_error": crl_error,
        "crl_next": crl_error.as_ref().map(|_| crl_remedy(&crl_error)),
        "certificate_seconds_remaining": cert_remaining,
        "certificate_state": certificate_state(cert_remaining),
    })
}

/// The CRL lifetime the agent can read, or the reason it cannot: the same `tls::revocation_lists`
/// path the carriers use, so a file they refuse is named here with their reason instead of reading
/// as a bare `unknown`.
fn crl_reading(crl: &std::path::Path) -> (Option<i64>, Option<String>) {
    match crate::tls::crl_seconds_remaining(crl) {
        Ok(remaining) => (Some(remaining), None),
        Err(error) => {
            let reason = format!("{error:#}");
            // A multi-line chain would be unreadable in a status document; the first line names the
            // file and the cause, which is what the operator needs to act on.
            let first = reason.lines().next().unwrap_or("").trim().to_string();
            (None, Some(first))
        }
    }
}

/// `expired`: peers refuse every connection now. `renew_now`: under 72 h, the point where
/// `push-crl.sh` refuses to distribute it. `renew_soon`: under 7 days. `unknown`: unreadable.
fn crl_state(remaining: Option<i64>) -> &'static str {
    match remaining {
        None => "unknown",
        Some(r) if r <= 0 => "expired",
        Some(r) if r < 72 * 3600 => "renew_now",
        Some(r) if r < crate::config::CRL_WARNING_SECONDS => "renew_soon",
        Some(_) => "ok",
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct IntegrityVerifyBody {
    idempotency_key: String,
}

const INTEGRITY_RECEIPTS_FILE: &str = "integrity-probe-receipts.json";
const INTEGRITY_RECEIPTS_MAX: usize = 64;

fn integrity_request_hash(key: &str, config: &RuntimeConfig) -> String {
    let material = json!({
        "operation": "integrity_probe",
        "idempotency_key": key,
        "node_id": config.ids().0,
        "peer_id": config.ids().1,
        "tunnel_id": config.ids().2,
        "direction": config.direction_name(),
    });
    hex::encode(Sha256::digest(material.to_string().as_bytes()))
}

fn load_integrity_receipts(dir: &Path) -> Result<Value> {
    match std::fs::read(dir.join(INTEGRITY_RECEIPTS_FILE)) {
        Ok(bytes) => {
            let store: Value = serde_json::from_slice(&bytes)?;
            if store["version"] != 1 || !store["entries"].is_array() {
                bail!("integrity receipt store has an unsupported schema");
            }
            Ok(store)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(json!({"version": 1, "entries": []}))
        }
        Err(error) => Err(error.into()),
    }
}

fn save_integrity_receipts(dir: &Path, store: &Value) -> Result<()> {
    write_private(
        dir,
        INTEGRITY_RECEIPTS_FILE,
        serde_json::to_string(store)?.as_bytes(),
    )
}

/// A process restart can leave an in-progress receipt behind. After 60 seconds no original
/// operation can still be active; close it as Unknown so retries never silently launch a second
/// operation using the same idempotency key.
fn expire_stale_integrity_receipts(store: &mut Value, now: u64) -> bool {
    let Some(entries) = store["entries"].as_array_mut() else {
        return false;
    };
    let mut changed = false;
    for entry in entries {
        if entry["state"] != "in_progress" {
            continue;
        }
        let created = entry["created_unix"].as_u64().unwrap_or(0);
        if created > now || now.saturating_sub(created) <= 60 {
            continue;
        }
        let key = entry["key"].as_str().unwrap_or_default().to_owned();
        entry["state"] = json!("completed");
        entry["completed_unix"] = json!(now);
        entry["http_status"] = json!(200);
        entry["response"] = json!({
            "result": "unknown",
            "reason": "request_interrupted",
            "bytes": 0,
            "sha256_match": false,
            "timestamp": now,
            "receipt_id": key,
            "replayed": false,
        });
        changed = true;
    }
    changed
}

async fn verify_integrity(ctx: &Ctx, config: &RuntimeConfig, body: &[u8]) -> (u16, Value) {
    let Some(state_dir) = ctx.state_dir.as_deref() else {
        return (
            409,
            json!({"result":"unknown","reason":"audit_unavailable"}),
        );
    };
    let request: IntegrityVerifyBody = match serde_json::from_slice(body) {
        Ok(request) => request,
        Err(_) => return (422, json!({"error":"invalid request"})),
    };
    if !crate::apply::valid_key(&request.idempotency_key) {
        return (
            422,
            json!({"error":"idempotency_key must be 8-64 characters of A-Z a-z 0-9 - _"}),
        );
    }

    // Serialize probe operations so the durable receipt journal cannot double-start on retry.
    let _guard = ctx.lock.lock().await;
    let request_sha256 = integrity_request_hash(&request.idempotency_key, config);
    let mut receipts = match load_integrity_receipts(state_dir) {
        Ok(receipts) => receipts,
        Err(_) => {
            return (
                500,
                json!({"result":"unknown","reason":"receipt_store_unavailable"}),
            );
        }
    };
    if expire_stale_integrity_receipts(&mut receipts, unix_now())
        && save_integrity_receipts(state_dir, &receipts).is_err()
    {
        return (
            500,
            json!({"result":"unknown","reason":"receipt_store_unavailable"}),
        );
    }

    let existing_index = receipts["entries"].as_array().and_then(|entries| {
        entries
            .iter()
            .position(|entry| entry["key"].as_str() == Some(request.idempotency_key.as_str()))
    });
    if let Some(index) = existing_index {
        let entry = &receipts["entries"][index];
        if entry["request_sha256"].as_str() != Some(request_sha256.as_str()) {
            return (409, json!({"error":"idempotency_conflict"}));
        }
        if entry["state"] == "completed" && entry["response"].is_object() {
            let mut replay = entry["response"].clone();
            if let Some(fields) = replay.as_object_mut() {
                fields.insert("replayed".into(), json!(true));
            }
            let status = entry["http_status"].as_u64().unwrap_or(200) as u16;
            return (status, replay);
        }
        return (
            409,
            json!({
                "result": "unknown",
                "reason": "request_in_progress",
                "receipt_id": request.idempotency_key,
            }),
        );
    }

    {
        let entries = receipts["entries"]
            .as_array_mut()
            .expect("validated receipt entries");
        if entries.len() >= INTEGRITY_RECEIPTS_MAX {
            if let Some(index) = entries
                .iter()
                .position(|entry| entry["state"] == "completed")
            {
                entries.remove(index);
            } else {
                return (
                    503,
                    json!({"result":"unknown","reason":"receipt_store_full"}),
                );
            }
        }
        entries.push(json!({
            "key": request.idempotency_key.clone(),
            "request_sha256": request_sha256,
            "state": "in_progress",
            "created_unix": unix_now(),
            "response": null,
        }));
    }
    if save_integrity_receipts(state_dir, &receipts).is_err() {
        return (
            500,
            json!({"result":"unknown","reason":"receipt_store_unavailable"}),
        );
    }

    let probe = match ctx.runtime_dir.as_deref() {
        Some(runtime_dir) => {
            match crate::control_socket::request(&runtime_dir.join("control.sock")).await {
                Ok(response) => response,
                Err(_) => crate::control_socket::ProbeControlResponse {
                    result: "unknown".into(),
                    reason: Some("control_unavailable".into()),
                    bytes: 0,
                    sha256_match: false,
                    duration_ms: None,
                    timestamp: unix_now(),
                },
            }
        }
        None => crate::control_socket::ProbeControlResponse {
            result: "unknown".into(),
            reason: Some("control_unavailable".into()),
            bytes: 0,
            sha256_match: false,
            duration_ms: None,
            timestamp: unix_now(),
        },
    };

    let resource = format!(
        "integrity_probe/tunnel/{}/peer/{}/direction/{}",
        config.ids().2,
        config.ids().1,
        config.direction_name()
    );
    let audit_result = audit(
        state_dir,
        ctx,
        AuditEvent {
            action: "integrity_probe",
            result: probe.result.as_str(),
            resource,
            node: Some(config.ids().0),
            instance: ctx.instance.as_deref(),
            sha256: &request_sha256,
            detail: probe.reason.as_deref().unwrap_or("sha256_verified"),
            receipt_id: Some(&request.idempotency_key),
        },
    );

    let mut response = serde_json::to_value(probe)
        .unwrap_or_else(|_| json!({"result":"unknown","reason":"response_encoding_failed"}));
    if let Some(fields) = response.as_object_mut() {
        fields.insert("peer_id".into(), json!(config.ids().1));
        fields.insert("tunnel_id".into(), json!(config.ids().2));
        fields.insert("direction".into(), json!(config.direction_name()));
        fields.insert("receipt_id".into(), json!(request.idempotency_key.clone()));
        fields.insert("replayed".into(), json!(false));
    }
    let status = if audit_result.is_err() {
        response = json!({
            "result":"unknown",
            "reason":"audit_failed",
            "bytes":0,
            "sha256_match":false,
            "timestamp":unix_now(),
            "peer_id":config.ids().1,
            "tunnel_id":config.ids().2,
            "direction":config.direction_name(),
            "receipt_id":request.idempotency_key.clone(),
            "replayed":false,
        });
        500
    } else {
        200
    };

    let entries = receipts["entries"].as_array_mut().expect("receipt entries");
    if let Some(entry) = entries
        .iter_mut()
        .find(|entry| entry["key"].as_str() == Some(request.idempotency_key.as_str()))
    {
        entry["state"] = json!("completed");
        entry["completed_unix"] = json!(unix_now());
        entry["http_status"] = json!(status);
        entry["response"] = response.clone();
    }
    if save_integrity_receipts(state_dir, &receipts).is_err() {
        return (
            500,
            json!({"result":"unknown","reason":"receipt_store_unavailable"}),
        );
    }
    (status, response)
}
fn get_audit(ctx: &Ctx) -> (u16, Value) {
    let Some(dir) = &ctx.state_dir else {
        return (404, json!({"error": "desired state is disabled"}));
    };
    // Newest-last, at most 100. Reads only the tail of each file (SA-08), so the cost is bounded.
    let mut entries: Vec<Value> = Vec::new();
    for name in [AUDIT_ROTATED, AUDIT_FILE] {
        entries.extend(
            audit_tail(&dir.join(name))
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok()),
        );
    }
    let start = entries.len().saturating_sub(100);
    (200, json!({"entries": entries.split_off(start)}))
}

/// The last `AUDIT_TAIL_BYTES` of an audit file, cut to whole lines. Missing file: empty.
fn audit_tail(path: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(AUDIT_TAIL_BYTES);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if f.take(AUDIT_TAIL_BYTES).read_to_end(&mut buf).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    if from > 0 {
        // The first line may be cut in half: drop it.
        text.split_once('\n')
            .map(|(_, r)| r.to_string())
            .unwrap_or_default()
    } else {
        text
    }
}

/// Engine capability contract (see `capabilities`): real, versioned, unknown stays unknown.
fn engines() -> Value {
    engines_with_store(Path::new(crate::baft_engine::STORE_DIR))
}

fn engines_with_store(store: &Path) -> Value {
    let mut catalog = crate::capabilities::catalog();
    let store_check = baft_engine_store_check(store);
    let available = store_check["result"] == "pass";
    if let Some(engine) = catalog["engines"]
        .as_array_mut()
        .and_then(|engines| engines.iter_mut().find(|engine| engine["id"] == "baft"))
    {
        engine["guided_setup"]["available"] = json!(available);
        if !available {
            engine["guided_setup"]["reason"] = store_check["evidence"].clone();
        }
    }
    catalog
}

fn get_desired(ctx: &Ctx) -> (u16, Value) {
    let Some(dir) = &ctx.state_dir else {
        return (404, json!({"error": "desired state is disabled"}));
    };
    match std::fs::read(dir.join(DESIRED_FILE)) {
        Ok(bytes) => match serde_json::from_slice::<RuntimeConfig>(&bytes) {
            Ok(cfg) => (
                200,
                json!({"sha256": hex::encode(Sha256::digest(&bytes)), "config": cfg.support_report(), "applied": false}),
            ),
            Err(_) => (500, json!({"error": "stored desired state is unreadable"})),
        },
        Err(_) => (404, json!({"error": "no desired state stored"})),
    }
}

async fn put_desired(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    let Some(dir) = &ctx.state_dir else {
        return (404, json!({"error": "desired state is disabled"}));
    };
    let _guard = ctx.lock.lock().await;
    let digest = hex::encode(Sha256::digest(body));
    let checked = serde_json::from_slice::<RuntimeConfig>(body)
        .map_err(anyhow::Error::from)
        .and_then(|c| c.validate());
    if let Err(error) = checked {
        let detail = format!("{error:#}");
        let _ = audit(
            dir,
            ctx,
            AuditEvent {
                action: "put_desired",
                result: "rejected",
                resource: "desired_state".into(),
                node: None,
                instance: None,
                sha256: &digest,
                detail: &detail,
                receipt_id: None,
            },
        );
        return (
            422,
            json!({"error": "configuration rejected", "detail": detail}),
        );
    }
    let accepted = AuditEvent {
        action: "put_desired",
        result: "accepted",
        resource: "desired_state".into(),
        node: None,
        instance: None,
        sha256: &digest,
        detail: "",
        receipt_id: None,
    };
    match store(dir, body).and_then(|()| audit(dir, ctx, accepted)) {
        Ok(()) => (
            200,
            json!({"accepted": true, "sha256": digest, "applied": false}),
        ),
        Err(error) => (500, json!({"error": format!("cannot store: {error:#}")})),
    }
}

fn store(dir: &Path, body: &[u8]) -> Result<()> {
    write_private(dir, DESIRED_FILE, body)
}

/// Atomic 0600 write of `dir/name`.
fn write_private(dir: &Path, name: &str, body: &[u8]) -> Result<()> {
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(body)?;
    file.sync_all()?;
    std::fs::rename(&tmp, dir.join(name))?;
    Ok(())
}

/// One audit event (ADR-0024). Who (`actor`: token fingerprint), on what (`target`: node and
/// systemd instance), which `resource`, the outcome, the request hash, a short reason and the
/// durable receipt it produced. Never holds secrets, tokens, keys or payload.
struct AuditEvent<'a> {
    action: &'a str,
    result: &'a str,
    resource: String,
    node: Option<&'a str>,
    instance: Option<&'a str>,
    sha256: &'a str,
    detail: &'a str,
    receipt_id: Option<&'a str>,
}

/// Append one audit line and flush it to disk before the response is sent.
fn audit(dir: &Path, ctx: &Ctx, e: AuditEvent<'_>) -> Result<()> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let line = json!({
        "audit_version": 2,
        "ts": ts,
        "actor": ctx.actor(),
        "action": e.action,
        "target": {
            "node": e.node.or(ctx.config.as_ref().map(|c| c.ids().0)),
            "instance": e.instance.or(ctx.instance.as_deref()),
        },
        "resource": e.resource,
        "result": e.result,
        "sha256": e.sha256,
        "detail": e.detail,
        "receipt_id": e.receipt_id,
    });
    append_audit(dir, &line)
}

/// Append one line, rotating a full file first (SA-08). Rename is atomic, so a reader never sees a
/// half-written generation.
fn append_audit(dir: &Path, line: &Value) -> Result<()> {
    let path = dir.join(AUDIT_FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() >= AUDIT_MAX_BYTES) {
        // Bounded growth: keep one previous generation.
        std::fs::rename(&path, dir.join(AUDIT_ROTATED))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)?;
    writeln!(file, "{line}")?;
    file.sync_data()?;
    Ok(())
}

async fn listener_accepting(config: &RuntimeConfig) -> bool {
    match config.listen_addr().parse::<SocketAddr>() {
        Ok(addr) => matches!(
            timeout(PROBE_TIMEOUT, TcpStream::connect(addr)).await,
            Ok(Ok(_))
        ),
        Err(_) => false,
    }
}

pub(crate) async fn status(ctx: &Ctx, config: &RuntimeConfig) -> Value {
    let listening = listener_accepting(config).await;
    // One systemd read serves both members (ADR-0047 needs the same unit evidence ADR-0024's
    // `tunnel` tier reports), so a status poll still shells out at most once for the unit.
    let (unit, pid) = unit_view(ctx).await;
    let policy = crate::policy_status::compose(crate::policy_status::Inputs {
        instance: ctx.instance.as_deref(),
        runtime_dir: ctx.runtime_dir.as_deref(),
        config,
        unit_result: unit["result"].as_str(),
        main_pid: pid,
    });
    json!({
        "agent": "baft-tunnel",
        "version": env!("CARGO_PKG_VERSION"),
        "engine": config.engine_name(),
        "config": config.support_report(),
        "listener_accepting": listening,
        "tunnel": tunnel_status(ctx, config, listening, &unit, pid).await,
        "udp": udp_status(ctx, config),
        "policy": policy,
        "warnings": status_warnings(config),
    })
}

/// The datagram plane (ADR-0046), from the unit's own `udp.json`. A node whose configuration has
/// no `udp` block reports `not-configured`; a configured plane whose unit publishes nothing stays
/// `unknown` — never "off" and never "working", because the agent did not observe either.
fn udp_status(ctx: &Ctx, config: &RuntimeConfig) -> Value {
    if !config.udp_configured() {
        // A `udp.json` left by an earlier configuration is not evidence for this one.
        return json!({
            "configured": false,
            "available": false,
            "state": "not-configured",
            "reason": "this node's configuration has no udp block",
        });
    }
    let Some(udp) = ctx.evidence(None).udp else {
        return json!({
            "configured": true,
            "available": false,
            "state": "unknown",
            "reason": "the unit publishes no datagram-plane status (not running, an older version, or a build without the udp-carrier feature)",
        });
    };
    let sampled = udp["sampled_unix"].as_u64().unwrap_or(0);
    let now = unix_now();
    // A sample stamped ahead of the reader's clock is not current evidence: a backward clock step
    // would otherwise make the saturating age zero and present a stale/future document as live.
    if sampled > now {
        return json!({
            "configured": true,
            "available": false,
            "state": "unknown",
            "reason": "the unit's datagram-plane sample is from the future; it is not current evidence",
            "sampled_unix": sampled,
            "age_s": 0,
        });
    }
    let age = now - sampled;
    // A publisher that died cannot refresh its own file. The supervisor leaves the plane's last
    // known state with `publisher.state: dead` and a fresh timestamp, so waiting for the sample to
    // age out would present a plane nobody is observing as current for three intervals. The death
    // is answered here; a document written before the field existed makes no claim either way.
    if udp["publisher"]["state"] == "dead" {
        return json!({
            "configured": true,
            "available": false,
            "state": "unknown",
            "reason": "the unit's datagram-plane status publisher died; it no longer observes the plane, so the last published state is not current evidence",
            "sampled_unix": sampled,
            "age_s": age,
            "publisher": udp["publisher"],
        });
    }
    // A dead publisher is answered above. A publisher that keeps failing its writes still cannot
    // rewrite the file, so it keeps the last state it wrote — often `serving` — with a live `pid`,
    // and the pid check in `evidence()` cannot see that. Report the last published state only while
    // it is current; health and traffic already refuse a sample older than three intervals.
    if age > 3 * crate::session_status::COUNTER_SECONDS {
        return json!({
            "configured": true,
            "available": false,
            "state": "unknown",
            "reason": "the unit's datagram-plane sample is stale (its publisher stopped or its writes keep failing); the last published state is not evidence of what the plane is doing now",
            "sampled_unix": sampled,
            "age_s": age,
        });
    }
    json!({
        "configured": true,
        "available": true,
        "source": "unit status: datagram counters of the running plane; each datagram keeps its boundary and length",
        "mode": udp["mode"],
        "state": udp["state"],
        "sessions_active": udp["sessions_active"],
        "sessions_total": udp["sessions_total"],
        "counters": {
            "received": udp["received"],
            "forwarded": udp["forwarded"],
            "replied": udp["replied"],
            "dropped_rate": udp["dropped_rate"],
            "dropped_malformed": udp["dropped_malformed"],
            "dropped_oversize": udp["dropped_oversize"],
            "dropped_no_session": udp["dropped_no_session"],
            "refused_flows": udp["refused_flows"],
        },
        // Which of those counters this plane's mode cannot move at all (`udp.json`'s
        // `not_applicable`): a `0` there means "not possible here", not "did not happen". Null
        // when the plane's document predates the field — the plane made no claim, so neither does
        // this surface.
        "not_applicable": udp["not_applicable"],
        "last_activity_unix": udp["last_activity_unix"],
        // The stage of the last failed datagram session, in the same `{stage, at_unix}` shape and
        // vocabulary as the tunnel's `last_failure`. Null means this plane has not recorded one.
        "last_failure": udp["last_failure"],
        "max_datagram_bytes": udp["max_datagram_bytes"],
        "max_payload_bytes": udp["max_payload_bytes"],
        // The writer's own health: `failed_writes_total` explains sample gaps that the plane did
        // not cause; null when the plane's document predates the field.
        "publisher": udp["publisher"],
        "sampled_unix": sampled,
        "age_s": age,
    })
}

/// Local leaf certificate lifetime: `expired` (peers refuse it), `renew_now` (under 7 days),
/// `renew_soon` (under 30 days), `ok`, or `unknown` when it cannot be read.
fn certificate_state(remaining: Option<i64>) -> &'static str {
    match remaining {
        None => "unknown",
        Some(r) if r <= 0 => "expired",
        Some(r) if r < 7 * 86400 => "renew_now",
        Some(r) if r < 30 * 86400 => "renew_soon",
        Some(_) => "ok",
    }
}

fn certificate_warning(cert: &std::path::Path) -> Option<Value> {
    let remaining = crate::tls::certificate_seconds_remaining(cert).ok();
    let state = certificate_state(remaining);
    let (severity, text) = match state {
        "ok" => return None,
        "expired" => (
            "error",
            "this node's certificate has expired; peers refuse every connection until a renewed certificate is installed",
        ),
        "renew_now" => ("error", "this node's certificate expires in under 7 days"),
        "renew_soon" => (
            "warning",
            "this node's certificate expires in under 30 days",
        ),
        _ => (
            "warning",
            "this node's certificate lifetime could not be read",
        ),
    };
    Some(json!({
        "id": "certificate",
        "state": state,
        "severity": severity,
        "seconds_remaining": remaining,
        "text": text,
        "next": "enroll a new certificate for this node from the panel (Servers, certificate) or with the offline CA, then restart the tunnel service",
    }))
}

/// Operator warnings drawn only from local observation: certificate and CRL lifetime, because
/// an expired certificate or CRL makes the TLS roles refuse every connection (fail closed).
fn status_warnings(config: &RuntimeConfig) -> Value {
    let Some((crl, cert)) = config.tls_files() else {
        return json!([]);
    };
    // CRL first: existing consumers read warnings[0] as the CRL entry.
    let mut out: Vec<Value> = crl_warning(crl).into_iter().collect();
    out.extend(certificate_warning(cert));
    Value::Array(out)
}

fn crl_warning(crl: &std::path::Path) -> Option<Value> {
    let (remaining, error) = crl_reading(crl);
    let state = crl_state(remaining);
    // Severity, id, text and the remedy all come from `contracts/crl_failure_surface.json`: this
    // function decides only whether a state raises a warning at all. A state the contract does not
    // cover gets none rather than an invented severity or sentence, so the published contract is the
    // one place an operator-facing value can be changed.
    let severity = crate::crl_contract::severity_for_state(state)?;
    let text = crate::crl_contract::text_for_state(state, error.as_deref())?;
    Some(json!({
        "id": crate::crl_contract::warning_id(),
        "state": state,
        "severity": severity,
        "seconds_remaining": remaining,
        "text": text,
        "next": crl_remedy(&error),
    }))
}

/// What to do about a CRL the agent could not read. The remedy depends on the cause: a
/// duplicate-issuer bundle is a shape, not a stale file, and renewing it would reproduce the same
/// bundle. The text lives in `contracts/crl_failure_surface.json` (`remedies`), and one helper reads
/// it for both the status warning and `GET /v1/security`, so they cannot disagree.
fn crl_remedy(error: &Option<String>) -> &'static str {
    crate::crl_contract::remedy_for(error.as_deref())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// systemd state of the instance and its main PID, when the agent knows the instance.
async fn unit_view(ctx: &Ctx) -> (Value, Option<u32>) {
    let Some(name) = ctx.instance.clone() else {
        ctx.remember_unit_pid(None);
        return (
            json!({"result": "unknown", "reason": "the agent was started without --instance"}),
            None,
        );
    };
    let units = ctx.units.clone();
    let (unit, pid) = match tokio::task::spawn_blocking(move || units.state(&name)).await {
        Ok(st) => {
            let result = match st.active.as_str() {
                "active" => "active",
                "unknown" | "" => "unknown",
                _ => "inactive",
            };
            (
                json!({
                    "result": result,
                    "active_state": st.active,
                    "sub_state": st.sub,
                    "restarts": st.restarts,
                    "enabled_at_boot": st.enabled == "enabled",
                    "unit_file_state": if st.enabled.is_empty() { "unknown" } else { st.enabled.as_str() },
                }),
                (st.main_pid > 0).then_some(st.main_pid),
            )
        }
        Err(_) => (json!({"result": "unknown"}), None),
    };
    // Every route that reports on the unit goes through here, so this is where the agent learns
    // which process its records may belong to. `None` (systemd unreachable, unit stopped) means the
    // records cannot be attributed and `observe::read` refuses all of them.
    ctx.remember_unit_pid(pid);
    (unit, pid)
}

fn stored_diagnostics(ctx: &Ctx) -> Option<Value> {
    let path = ctx.state_dir.as_ref()?.join(DIAGNOSTICS_FILE);
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn last_integrity_probe(ctx: &Ctx) -> Option<Value> {
    let dir = ctx.state_dir.as_ref()?;
    let mut latest: Option<Value> = None;
    for name in [AUDIT_ROTATED, AUDIT_FILE] {
        for line in audit_tail(&dir.join(name)).lines() {
            let Ok(event) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if event["action"] != "integrity_probe" {
                continue;
            }
            let timestamp = event["ts"].as_u64().unwrap_or(0);
            if latest
                .as_ref()
                .and_then(|value| value["timestamp"].as_u64())
                .is_none_or(|current| timestamp >= current)
            {
                let Some(result) = event["result"].as_str() else {
                    continue;
                };
                if !matches!(result, "pass" | "fail" | "unknown") {
                    continue;
                }
                latest = Some(json!({
                    "result": result,
                    "reason": event["detail"],
                    "timestamp": timestamp,
                    "source": "in_product_probe",
                }));
            }
        }
    }
    latest
}

const INTEGRITY_UNKNOWN: &str =
    "no recent in-product integrity probe; run Test tunnel explicitly (ready remains Unknown)";

fn integrity_tier(last_probe: Option<Value>, now: u64) -> Value {
    let timestamp = last_probe
        .as_ref()
        .and_then(|probe| probe["timestamp"].as_u64());
    let age = timestamp.map(|at| now.saturating_sub(at));
    let fresh = timestamp.is_some_and(|at| at <= now)
        && age.is_some_and(|seconds| seconds <= DATA_WINDOW_S);
    let result = if fresh {
        last_probe
            .as_ref()
            .and_then(|probe| probe["result"].as_str())
            .unwrap_or("unknown")
    } else {
        "unknown"
    };
    let reason = if fresh {
        last_probe
            .as_ref()
            .and_then(|probe| probe["reason"].as_str())
            .unwrap_or("probe_result_unavailable")
    } else if last_probe.is_some() {
        "stale_probe"
    } else {
        INTEGRITY_UNKNOWN
    };
    json!({
        "result": result,
        "reason": reason,
        "source": if fresh { Some("in_product_probe") } else { None },
        "timestamp": if fresh { timestamp } else { None },
        "age_s": age,
        "freshness_s": DATA_WINDOW_S,
        "last_probe": last_probe,
    })
}

/// Whether the bound unit is running. An explicit systemd `inactive` (or any non-active state)
/// wins over fallbacks: a port that answers or a still-live counters file must not call a stopped
/// unit running. Fallbacks are used only while the unit state is genuinely `unknown`.
fn unit_is_running(unit: &Value, counters_live: bool, listening: bool) -> bool {
    match unit["result"].as_str() {
        Some("active") => true,
        Some("inactive") => false,
        _ => counters_live || listening,
    }
}

/// End-to-end tunnel state as separate evidence tiers (ADR-0024). The summary `state` is the
/// highest tier actually observed; it never says "ready" and never implies integrity.
async fn tunnel_status(
    ctx: &Ctx,
    config: &RuntimeConfig,
    listening: bool,
    unit: &Value,
    pid: Option<u32>,
) -> Value {
    let now = unix_now();
    let ev = ctx.evidence(pid);
    // Only samples written by the process the counters describe can vouch for this unit. The ring
    // outlives a restart, and a reused PID would otherwise let the previous generation's exchange
    // stand for the new one.
    let samples = crate::observe::samples_of(
        &ctx.traffic_samples(),
        ev.counters
            .as_ref()
            .and_then(crate::observe::published_generation),
    );
    let last_bidi = crate::observe::last_bidirectional(&samples).filter(|&t| t <= now);
    let traffic_recent = last_bidi.is_some_and(|t| now - t <= DATA_WINDOW_S);
    let counters_age = ev
        .counters
        .as_ref()
        .and_then(|c| c["sampled_unix"].as_u64())
        .filter(|&t| t <= now)
        .map(|t| now - t);
    let has_listener = !config.listen_addr().is_empty();
    let session = ev.session.is_some();
    let running = unit_is_running(
        unit,
        counters_age.is_some_and(|a| a <= 3 * crate::session_status::COUNTER_SECONDS),
        has_listener && listening,
    );
    let state = if session && traffic_recent {
        "carrying_traffic"
    } else if session {
        "session_authorized"
    } else if running {
        "running_no_session"
    } else if ctx.runtime_dir.is_none() && ctx.instance.is_none() {
        "unknown"
    } else {
        "down"
    };
    let stored = stored_diagnostics(ctx);
    let last_probe = last_integrity_probe(ctx);
    json!({
        "state": state,
        "observed_unix": now,
        "tiers": {
            "unit": unit,
            "listener": {"result": if !has_listener { "not_applicable" } else if listening { "pass" } else { "fail" }},
            "authorized_session": match &ev.session {
                Some(s) => json!({
                    "result": "observed",
                    "peer_id": s["peer_id"],
                    "direction": s["direction"],
                    "sessions": s["authorized_sessions"],
                    "since_unix": s["since_unix"],
                }),
                None if ctx.runtime_dir.is_none() => json!({"result": "unknown", "reason": "no unit runtime evidence (--instance not set)"}),
                None => json!({"result": "not_observed"}),
            },
            "data_path": json!({
                "result": if !session { "unknown" } else if traffic_recent { "traffic_observed" } else { "no_recent_traffic" },
                "window_s": DATA_WINDOW_S,
                "last_bidirectional_unix": last_bidi,
            }),
            "integrity": integrity_tier(last_probe, now),
        },
        "last_failure": ev.failure,
        "health": health_view(ev.health.as_ref(), now),
        "last_verified_unix": stored.as_ref().and_then(|d| d["verified_unix"].as_u64()),
        "last_diagnostics_unix": stored.as_ref().and_then(|d| d["at_unix"].as_u64()),
    })
}

/// Transport health (ADR-0041) as published by the unit. Separate from the integrity tier: it
/// describes link quality, not data correctness. Missing or stale evidence is `unknown`, never a
/// healthy-looking default.
fn health_view(h: Option<&Value>, now: u64) -> Value {
    let Some(h) = h else {
        return json!({"state": "unknown", "reason": "the unit publishes no health evidence"});
    };
    let sampled = h["sampled_unix"].as_u64().unwrap_or(0);
    if sampled > now {
        return json!({
            "state": "unknown",
            "reason": "health evidence is from the future",
            "sampled_unix": sampled,
        });
    }
    let age = now - sampled;
    if age > 3 * crate::session_status::COUNTER_SECONDS {
        return json!({"state": "unknown", "reason": "health evidence is stale", "age_s": age});
    }
    json!({
        "state": h["state"],
        "reasons": h["reasons"],
        "rtt_ms": h["rtt_ms"],
        "jitter_ms": h["jitter_ms"],
        "probe_loss": h["probe_loss"],
        "loss_basis": h["loss_basis"],
        "rtt_basis": h["rtt_basis"],
        "throttled_rate_bps": h["throttled_rate_bps"],
        "events": h["events"],
        "age_s": age,
    })
}

/// Traffic counters of the running unit with units, sampling interval, provenance and freshness.
fn metrics_text(ctx: &Ctx) -> String {
    let mut out = String::new();
    out.push_str("# HELP baft_tunnel_info BAFT-TUNNEL agent info\n");
    out.push_str("# TYPE baft_tunnel_info gauge\n");
    out.push_str(concat!(
        "baft_tunnel_info{version=\"",
        env!("CARGO_PKG_VERSION"),
        "\"} 1\n"
    ));
    let now = unix_now();
    let Some(c) = ctx.evidence(None).counters else {
        out.push_str("# HELP baft_tunnel_traffic_available Traffic counters available\n");
        out.push_str("# TYPE baft_tunnel_traffic_available gauge\n");
        out.push_str("baft_tunnel_traffic_available 0\n");
        return out;
    };
    out.push_str("# HELP baft_tunnel_traffic_available Traffic counters available\n");
    out.push_str("# TYPE baft_tunnel_traffic_available gauge\n");
    out.push_str("baft_tunnel_traffic_available 1\n");
    if let Some(v) = c["bytes_from_peer"].as_u64() {
        out.push_str("# HELP baft_tunnel_bytes_from_peer Total bytes received from peer\n");
        out.push_str("# TYPE baft_tunnel_bytes_from_peer counter\n");
        out.push_str(&format!("baft_tunnel_bytes_from_peer {v}\n"));
    }
    if let Some(v) = c["bytes_to_peer"].as_u64() {
        out.push_str("# HELP baft_tunnel_bytes_to_peer Total bytes sent to peer\n");
        out.push_str("# TYPE baft_tunnel_bytes_to_peer counter\n");
        out.push_str(&format!("baft_tunnel_bytes_to_peer {v}\n"));
    }
    if let Some(v) = c["streams_total"].as_u64() {
        out.push_str("# HELP baft_tunnel_streams_total Total streams\n");
        out.push_str("# TYPE baft_tunnel_streams_total counter\n");
        out.push_str(&format!("baft_tunnel_streams_total {v}\n"));
    }
    if let Some(v) = c["sessions_total"].as_u64() {
        out.push_str("# HELP baft_tunnel_sessions_total Total sessions\n");
        out.push_str("# TYPE baft_tunnel_sessions_total counter\n");
        out.push_str(&format!("baft_tunnel_sessions_total {v}\n"));
    }
    let sampled = c["sampled_unix"].as_u64().unwrap_or(0);
    let age = now.saturating_sub(sampled);
    out.push_str("# HELP baft_tunnel_traffic_age_seconds Age of last traffic sample in seconds\n");
    out.push_str("# TYPE baft_tunnel_traffic_age_seconds gauge\n");
    out.push_str(&format!("baft_tunnel_traffic_age_seconds {age}\n"));
    out.push_str("# HELP baft_tunnel_up Agent is up\n");
    out.push_str("# TYPE baft_tunnel_up gauge\n");
    out.push_str("baft_tunnel_up 1\n");
    let _ = sampled;
    out
}

fn traffic(ctx: &Ctx) -> Value {
    let now = unix_now();
    let Some(c) = ctx.evidence(None).counters else {
        return json!({
            "available": false,
            "result": "unknown",
            "reason": if ctx.runtime_dir.is_none() {
                "the agent was started without --instance"
            } else {
                "the unit publishes no live counters (not running, or an older version)"
            },
        });
    };
    let samples = crate::observe::samples_of(
        &ctx.traffic_samples(),
        crate::observe::published_generation(&c),
    );
    let rates = crate::observe::rates(&samples);
    let sampled = c["sampled_unix"].as_u64().unwrap_or(0);
    let age = now.saturating_sub(sampled);
    // A sample stamped ahead of the reader's clock is not current evidence; the saturating age
    // would otherwise be zero and make a future-dated document look maximally fresh.
    let fresh = sampled <= now && age <= 3 * crate::session_status::COUNTER_SECONDS;
    json!({
        "available": true,
        "source": "unit counters: relayed payload bytes; excludes TLS/Noise and multiplexing overhead",
        "units": "bytes",
        "rate_units": "bytes_per_second",
        "sampling_interval_s": crate::session_status::COUNTER_SECONDS,
        "agent_interval_s": SAMPLE_SECONDS,
        "pid": c["pid"],
        "started_unix": c["started_unix"],
        "sampled_unix": sampled,
        "age_s": age,
        "fresh": fresh,
        "bytes_from_peer": c["bytes_from_peer"],
        "bytes_to_peer": c["bytes_to_peer"],
        "streams_total": c["streams_total"],
        "sessions_total": c["sessions_total"],
        "rate": rates.last().cloned(),
        "history": rates,
    })
}

const UPDATE_FILE: &str = "update-check.json";

/// `vX.Y.Z` / `X.Y.Z` as a comparable triple; anything else (including prerelease tags) is None.
fn parse_release(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.strip_prefix('v').unwrap_or(v).split('.');
    let t = (
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    );
    if it.next().is_some() {
        return None;
    }
    Some(t)
}

/// ADR-0035 accepts only a stable `vMAJOR.MINOR.PATCH` tag. Re-render the parsed numbers so the
/// displayed tag and the installer URL never carry a noncanonical spelling such as leading zeros
/// or a `+` sign from a hand-edited file. Missing `v`, prerelease and malformed tags stay rejected.
fn canonical_release_tag(v: &str) -> Option<String> {
    let core = v.strip_prefix('v')?;
    if core.starts_with('v') {
        return None;
    }
    let (major, minor, patch) = parse_release(core)?;
    Some(format!("v{major}.{minor}.{patch}"))
}

/// ADR-0035: compare the running version with the tag `update-check.sh` recorded. The agent
/// never goes online. Releases up to v0.2.1 report 0.1.0, which is "unknown", never a guess.
fn update_state(installed: &str, latest: Option<&str>) -> &'static str {
    let Some(latest) = latest.and_then(parse_release) else {
        return "unchecked";
    };
    if installed == "0.1.0" {
        return "unknown_installed";
    }
    match parse_release(installed) {
        None => "unknown_installed",
        Some(i) if latest > i => "update_available",
        Some(_) => "current",
    }
}

fn update_notice(ctx: &Ctx) -> Value {
    let installed = env!("CARGO_PKG_VERSION");
    let file: Option<Value> = ctx
        .state_dir
        .as_ref()
        .and_then(|d| std::fs::read(d.join(UPDATE_FILE)).ok())
        .and_then(|b| serde_json::from_slice(&b).ok());
    let latest = file
        .as_ref()
        .and_then(|f| f["latest_tag"].as_str())
        .and_then(canonical_release_tag);
    let state = update_state(installed, latest.as_deref());
    let shown = matches!(state, "update_available" | "unknown_installed");
    json!({
        "state": state,
        "installed": installed,
        "latest_tag": latest.as_deref(),
        "checked_unix": file.as_ref().and_then(|f| f["checked_unix"].as_u64()),
        "command": latest.as_deref().filter(|_| shown).map(|t| format!(
            "curl -fsSL https://raw.githubusercontent.com/zarkmakerburg/BAFT-TUNNEL/{t}/scripts/quick-install.sh | sudo bash -s -- --register NAME"
        )),
    })
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FleetHubProvisionRequest {
    hub_name: String,
    dial_san: String,
    listen: String,
    #[serde(default)]
    join_listen: Option<String>,
}

/// Provision a Hub identity through the bounded root helper. The response is deliberately marked
/// restart_required: the helper has installed the per-instance LoadCredential drop-in and config,
/// but this Agent process does not claim the Hub listener is active until systemd restarts it.
async fn fleet_hub_provision_route(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    if body.len() > 4096 {
        return (413, json!({"error": "request too large"}));
    }
    let request: FleetHubProvisionRequest = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(_) => return (400, json!({"error": "invalid Hub provisioning request"})),
    };
    let Some(instance) = ctx.instance.clone() else {
        return (
            503,
            json!({"error": "this Agent is not bound to an instance"}),
        );
    };
    let control_dir = ctx.pair_dir.clone();
    let result = tokio::task::spawn_blocking(move || {
        crate::fleet_helper::request_hub_identity(
            &control_dir,
            &instance,
            &request.hub_name,
            &request.dial_san,
            &request.listen,
            request.join_listen.as_deref(),
            Duration::from_secs(30),
        )
    })
    .await;
    match result {
        Ok(Ok(value)) => (202, value),
        Ok(Err(error)) => (503, json!({"error": error})),
        Err(_) => (500, json!({"error": "Hub provisioning worker failed"})),
    }
}

/// Queue a bounded restart of this Agent after the operator has reviewed the pending Hub setup.
/// The endpoint returns immediately; the browser reconnects and reads the real listener state.
async fn fleet_hub_restart_route(ctx: &Ctx, body: &[u8]) -> (u16, Value) {
    if body.len() > 16 || (!body.is_empty() && body != b"{}") {
        return (400, json!({"error": "invalid restart request"}));
    }
    let Some(instance) = ctx.instance.clone() else {
        return (
            503,
            json!({"error": "this Agent is not bound to an instance"}),
        );
    };
    let config_path = std::path::Path::new(crate::fleet_helper::FLEET_CONFIG_ROOT)
        .join(format!("{instance}.json"));
    let config_ready = std::fs::read(&config_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|config| {
            config["hub"]["key_credential"] == crate::fleet_helper::HUB_CREDENTIAL_ID
        });
    if !config_ready {
        return (
            409,
            json!({"error": "Hub configuration is not ready for activation"}),
        );
    }
    let control_dir = ctx.pair_dir.clone();
    let result = tokio::task::spawn_blocking(move || {
        crate::fleet_helper::queue_agent_restart(&control_dir, &instance)
    })
    .await;
    match result {
        Ok(Ok(())) => (202, json!({"state": "restart_queued"})),
        Ok(Err(error)) => (409, json!({"error": error})),
        Err(_) => (500, json!({"error": "Agent restart worker failed"})),
    }
}

/// Fleet enrollment operator routes (ADR-0051 Path A). Signing goes through the root Fleet helper
/// (the CA key never reaches the agent, M5); without an instance or helper `confirm` answers 503.
fn fleet_enroll_route(ctx: &Ctx, op: &str, body: &[u8]) -> (u16, Value) {
    let now = unix_now();
    if op == "confirm" {
        let signer = ctx.instance.as_deref().map(|name| {
            |node_id: &str, csr: &str| {
                crate::fleet_helper::sign(
                    &ctx.pair_dir,
                    name,
                    node_id,
                    csr,
                    std::time::Duration::from_secs(8),
                )
                .map_err(|_| crate::fleet_enroll::Error::Sign)
            }
        });
        return match signer.as_ref() {
            Some(sign) => {
                crate::fleet_api::confirm_shared(&ctx.fleet_enroll, body, now, Some(sign))
            }
            None => crate::fleet_api::confirm_shared(&ctx.fleet_enroll, body, now, None),
        };
    }
    let join_offer = if op == "offer" {
        ctx.fleet_join_offer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    } else {
        None
    };
    let mut e = ctx.fleet_enroll.lock().unwrap_or_else(|e| e.into_inner());
    match op {
        "list" => crate::fleet_api::list(&mut e, now),
        "offer" => crate::fleet_api::offer(&mut e, body, now, join_offer.as_ref()),
        _ => crate::fleet_api::deny(&mut e, body),
    }
}

/// `GET /v1/fleet/nodes` (ADR-0045/0053): enrolled nodes with version, update state and
/// freshness. A node that is Stale or Never shows every measured field as `unknown`, never
/// its last value. Tunnel state, Integrity and Health stay separate. The hub's own verified
/// release notice is the only source of "latest" (ADR-0053 section 2).
/// `GET /v1/operations` and `GET /v1/operations/{id}`: the node's own operation ledger.
///
/// The work is recorded here, not in the client, so closing the app or the browser does not lose
/// the outcome (ADR-0060 decision 4). A missing state directory answers 404; it never invents
/// records.
fn operations_route(method: &str, path: &str, query: &str, ctx: &Ctx) -> (u16, Value) {
    if method != "GET" {
        return (405, json!({"error": "method not allowed"}));
    }
    let Some(dir) = ctx.state_dir.as_ref() else {
        return (
            404,
            json!({"error": "operations are disabled; the agent has no state directory"}),
        );
    };
    if path == "/v1/operations" {
        if query.is_empty() {
            return crate::operations::list_json(dir, 50, unix_now());
        }
        let filter = match crate::operations::parse_query(query) {
            Ok(filter) => filter,
            Err(error) => return (400, json!({"error": error})),
        };
        return crate::operations::list_filtered(dir, &filter, unix_now());
    }
    let id = path.trim_start_matches("/v1/operations/");
    if id.contains('/') {
        return (404, json!({"error": "not found"}));
    }
    crate::operations::get_json(dir, id, unix_now())
}

fn fleet_nodes(ctx: &Ctx) -> Value {
    use crate::fleet::Freshness;
    let now = unix_now();
    let notice = update_notice(ctx);
    let latest = notice["latest_tag"].as_str();
    let unknown = || json!("unknown");
    let hub = ctx.fleet.lock().unwrap_or_else(|e| e.into_inner());
    let nodes: Vec<Value> = hub
        .nodes()
        .map(|n| {
            let (fresh, age) = match hub.freshness(&n.node_id, now) {
                Freshness::Live => ("live", Some(now.saturating_sub(n.last_report_unix))),
                Freshness::Stale { age_s } => ("stale", Some(age_s)),
                Freshness::Future => ("future", None),
                Freshness::Never => ("never", None),
            };
            let live = fresh == "live";
            let version = n.version.as_deref().filter(|_| live);
            let update = match version {
                Some(v) => update_state(v, latest),
                None => "unknown",
            };
            let instances: Vec<Value> = n
                .instances
                .iter()
                .map(|i| {
                    json!({
                        "name": i.name,
                        "tunnel": if live { i.tunnel.as_deref().map_or_else(unknown, |s| json!(s)) } else { unknown() },
                        "integrity": if live { i.integrity.as_deref().map_or_else(unknown, |s| json!(s)) } else { unknown() },
                        "health": if live { i.health.as_deref().map_or_else(unknown, |s| json!(s)) } else { unknown() },
                        // The hub already holds the node's measured samples (absent means unknown,
                        // never zero). They must reach the operator, and a stale report turns them
                        // back into unknown like every other measured field here.
                        "rtt_ms": if live { i.rtt_ms.map_or_else(unknown, |x| json!(x)) } else { unknown() },
                        "jitter_ms": if live { i.jitter_ms.map_or_else(unknown, |x| json!(x)) } else { unknown() },
                    })
                })
                .collect();
            json!({
                "node_id": n.node_id,
                "freshness": fresh,
                "age_s": age,
                "version": version,
                "update": update,
                "instances": instances,
            })
        })
        .collect();
    let hub_listen = ctx.fleet_hub_listen.lock().ok().and_then(|listen| *listen);
    let hub_configured = ctx.instance.as_ref().is_some_and(|instance| {
        let path = std::path::Path::new(crate::fleet_helper::FLEET_CONFIG_ROOT)
            .join(format!("{instance}.json"));
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|config| {
                config["hub"]["key_credential"] == crate::fleet_helper::HUB_CREDENTIAL_ID
            })
    });
    let hub = json!({
        "configured": hub_configured,
        "listener": hub_listen.is_some(),
        "listen": hub_listen.map(|address| address.to_string()),
        "restart_required": hub_configured && hub_listen.is_none(),
        "reason": if !hub_configured { Some("Hub is not configured") } else if hub_listen.is_none() { Some("Agent restart required to activate Hub") } else { None },
    });
    json!({
        "hub": hub,
        "latest_tag": latest,
        "nodes": nodes,
    })
}

const AGENT_FILE: &str = "agent.json";
const MAX_HOST_TUNNELS: usize = 32;

/// Records this agent's loopback address in its state directory so sibling agents of the same
/// host can list it (ADR-0036). Best effort; the file holds no secret.
fn publish_agent_address(state_dir: &Path, instance: &str, listen: SocketAddr) {
    let body = json!({"instance": instance, "listen": listen.to_string()}).to_string();
    let _ = std::fs::create_dir_all(state_dir)
        .and_then(|_| std::fs::write(state_dir.join(AGENT_FILE), body));
}

/// Read-only list of the tunnel instances on this host: every `NAME.json` in the config
/// directory plus agents that published an address (setup mode). Sibling state directories are
/// only read when this agent's own state dir is `PARENT/<instance>` (the installed layout).
/// Never returns keys, tokens or configuration contents.
fn host_tunnels(ctx: &Ctx) -> Value {
    let mut names = std::collections::BTreeSet::new();
    if let Ok(rd) = std::fs::read_dir(&ctx.config_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            if let Some(n) = p.file_stem().and_then(|x| x.to_str()) {
                if crate::apply::valid_instance(n) {
                    names.insert(n.to_owned());
                }
            }
        }
    }
    let parent = match (&ctx.state_dir, &ctx.instance) {
        (Some(d), Some(i)) if d.file_name().and_then(|x| x.to_str()) == Some(i.as_str()) => {
            d.parent().map(Path::to_path_buf)
        }
        _ => None,
    };
    if let Some(rd) = parent.as_ref().and_then(|p| std::fs::read_dir(p).ok()) {
        for e in rd.flatten() {
            if let Some(n) = e.file_name().to_str() {
                if crate::apply::valid_instance(n) && e.path().join(AGENT_FILE).is_file() {
                    names.insert(n.to_owned());
                }
            }
        }
    }
    let total = names.len();
    let list: Vec<Value> = names
        .iter()
        .take(MAX_HOST_TUNNELS)
        .map(|n| {
            let listen = parent
                .as_ref()
                .and_then(|p| std::fs::read(p.join(n).join(AGENT_FILE)).ok())
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .and_then(|v| v["listen"].as_str().map(str::to_owned))
                .and_then(|l| l.parse::<SocketAddr>().ok())
                .filter(|a| a.ip().is_loopback())
                .map(|a| a.to_string());
            let unit = ctx.units.state(n);
            json!({
                "instance": n,
                "current": ctx.instance.as_deref() == Some(n.as_str()),
                "configured": ctx.config_dir.join(format!("{n}.json")).is_file(),
                "agent_listen": listen,
                "active": unit.active,
                "sub": unit.sub,
                "enabled": unit.enabled,
            })
        })
        .collect();
    json!({"tunnels": list, "total": total, "truncated": total > MAX_HOST_TUNNELS})
}

/// Secret-free support bundle: only the outputs of the read-only endpoints above, which never
/// carry key material, bundle contents or the agent token, plus the newest audit entries.
async fn support_bundle(ctx: &Ctx, config: &RuntimeConfig) -> Value {
    let generated = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (_, audit) = get_audit(ctx);
    let mut entries = audit["entries"].as_array().cloned().unwrap_or_default();
    let keep = entries.len().saturating_sub(50);
    let entries = entries.split_off(keep);
    json!({
        "bundle_version": 1,
        "generated_unix": generated,
        "excluded": ["private keys", "certificates and pairing bundle contents", "the agent token", "network endpoints beyond what status reports"],
        "status": status(ctx, config).await,
        "security": security(config),
        "traffic": traffic(ctx),
        "history": history(ctx),
        "diagnostics": stored_diagnostics(ctx),
        "audit": entries,
        "engines": engines(),
    })
}

fn get_diagnostics(ctx: &Ctx) -> (u16, Value) {
    match stored_diagnostics(ctx) {
        Some(v) => (200, v),
        None => (404, json!({"error": "no diagnostics stored"})),
    }
}

fn tier_with_params(
    id: &str,
    result: &str,
    source: &str,
    evidence: String,
    params: Value,
) -> Value {
    json!({"id": id, "result": result, "source": source, "evidence": evidence,
           "code": format!("diag.{id}.{result}"), "params": params})
}

fn tier(id: &str, result: &str, source: &str, evidence: String) -> Value {
    tier_with_params(id, result, source, evidence, json!({}))
}

const STAGES: [&str; 4] = ["tcp", "secure_channel", "identity", "authorization"];

/// One operator action for a tier that did not pass. `None` when the tier passed or there is
/// nothing to do on this node.
fn tier_next(id: &str, result: &str, dials_peer: bool) -> Option<&'static str> {
    if !matches!(result, "fail" | "unknown") || id == "integrity" {
        return None;
    }
    let fail = result == "fail";
    Some(match (id, fail) {
        ("tcp_reachability", true) => {
            "the peer's tunnel port does not answer: check that the peer is started, its address and port, and any firewall between the nodes"
        }
        ("tcp_reachability", false) if dials_peer => "start the peer and run diagnostics again",
        ("tcp_reachability", false) => return None,
        ("secure_channel", true) => {
            "the TLS/Noise handshake failed: check that both nodes use the same engine and that certificates, CA and CRL are valid (renew the CRL if it expired)"
        }
        ("identity", true) => {
            "the peer's identity did not match: compare the pinned fingerprint or Noise key with the peer's bundle checksum and re-run join if it changed"
        }
        ("authorization", true) => {
            "the peer was not authorized: check the peer id, tunnel id and that its certificate is not revoked"
        }
        ("session", true) => {
            "the unit runs but no peer is connected: start the peer node, then run diagnostics again"
        }
        ("data_path", _) => {
            "send traffic through the tunnel (open the service through it), then run diagnostics again"
        }
        (_, _) => return None,
    })
}

/// The single next step for the whole report: the unit first, then the first tier (in order)
/// that did not pass, which is what blocks every later tier.
fn report_next(unit: &Value, tiers: &[Value], verified: bool) -> Value {
    match unit["result"].as_str() {
        Some("inactive") => {
            return json!({"action": "start", "code": "diag.next.start", "params": {}, "text": "the tunnel unit is not running: press Start (it is then enabled at boot)"});
        }
        Some("unknown") | None => {
            return json!({"action": "check", "code": "diag.next.check", "params": {}, "text": "the unit state could not be read: check baft-tunnel@NAME with systemctl status on this host, then run diagnostics again"});
        }
        _ => {}
    }
    if verified {
        let integrity_result = tiers
            .iter()
            .find(|item| item["id"] == "integrity")
            .and_then(|item| item["result"].as_str())
            .unwrap_or("unknown");
        let text = match integrity_result {
            "pass" => {
                "the in-product 64 KiB integrity probe passed for this peer, tunnel and time; Apply ready remains Unknown"
            }
            "fail" => {
                "the latest integrity probe failed; inspect the reported reason and test again after correcting the path"
            }
            _ => {
                "the data path was observed; integrity is Unknown or stale—use the explicit Test tunnel action"
            }
        };
        let code = match integrity_result {
            "pass" => "diag.next.integrity_pass",
            "fail" => "diag.next.integrity_fail",
            _ => "diag.next.integrity_unknown",
        };
        return json!({"action": "none", "code": code, "params": {}, "text": text});
    }
    let blocker = tiers.iter().find(|t| {
        t["id"] != "integrity" && !matches!(t["result"].as_str(), Some("pass" | "not_applicable"))
    });
    match blocker {
        Some(t) if t.get("next").is_some() => {
            json!({"action": "fix", "tier": t["id"], "code": t["next_code"], "params": t["next_params"], "text": t["next"]})
        }
        Some(t) => {
            json!({"action": "rerun", "tier": t["id"], "code": "diag.next.rerun_tier", "params": {"tier": t["id"]}, "text": "no evidence for this tier yet: wait a minute (or start the peer), then run diagnostics again"})
        }
        None => {
            json!({"action": "rerun", "code": "diag.next.rerun", "params": {}, "text": "run diagnostics again in a minute"})
        }
    }
}

/// Peer-aware diagnostics (ADR-0024): TCP reachability, secure channel, identity, authorization,
/// session and data path are separate tiers, each with its own source. A tier is `pass` only on
/// direct evidence; otherwise it is `fail` (a recorded failure at that stage) or `unknown`.
async fn run_diagnostics(ctx: &Ctx, config: &RuntimeConfig) -> Value {
    let now = unix_now();
    let (unit, pid) = unit_view(ctx).await;
    let ev = ctx.evidence(pid);
    let samples = crate::observe::samples_of(
        &ctx.traffic_samples(),
        ev.counters
            .as_ref()
            .and_then(crate::observe::published_generation),
    );
    let session = ev.session.as_ref();
    let since = session.and_then(|s| s["since_unix"].as_u64()).unwrap_or(0);
    let failure = ev
        .failure
        .as_ref()
        .filter(|f| session.is_none() || f["at_unix"].as_u64().unwrap_or(0) > since);
    let failed_at = failure.and_then(|f| f["at_unix"].as_u64()).unwrap_or(0);
    let failed = failure
        .and_then(|f| f["stage"].as_str())
        .and_then(|s| STAGES.iter().position(|o| *o == s));
    let noise = config.engine_name() == "noise-tcp";
    let mut tiers = Vec::new();

    tiers.push(match (session, config.remote()) {
        (Some(_), _) => tier(
            "tcp_reachability",
            "pass",
            "unit_session",
            "an authenticated peer session exists".into(),
        ),
        (None, Some(remote)) => match remote.parse::<SocketAddr>() {
            Ok(addr) => {
                let c = probe_peer(&addr.ip().to_string(), addr.port()).await;
                let result = match c["result"].as_str() {
                    Some("pass") => "pass",
                    Some("unknown") | None => "unknown",
                    _ => "fail",
                };
                tier_with_params(
                    "tcp_reachability",
                    result,
                    "active_tcp_probe",
                    format!("{} (who answers is not verified)", c["evidence"].as_str().unwrap_or("")),
                    json!({"port": addr.port()}),
                )
            }
            Err(_) => tier(
                "tcp_reachability",
                "unknown",
                "config",
                "the peer address is not an IP socket address; not probed".into(),
            ),
        },
        (None, None) => match failed {
            // Only a client that got past the secure channel (a CA-issued certificate or the
            // enrolled Noise key) counts; an anonymous connection can come from anyone.
            Some(i) if i >= 2 => tier_with_params(
                "tcp_reachability", "pass", "last_failure",
                format!("an enrolled client reached this node over TCP at {failed_at}; a later stage failed"),
                json!({"at_unix": failed_at}),
            ),
            _ => tier(
                "tcp_reachability",
                "not_applicable",
                "config",
                "the peer dials this node; run diagnostics on the peer".into(),
            ),
        },
    });
    for (i, id) in STAGES.iter().enumerate().skip(1) {
        let t = if session.is_some() {
            let what = if *id == "identity" && noise {
                "the pinned Noise static key (the peer identity) was proven by the handshake"
            } else {
                "the unit records a session only after this stage succeeded"
            };
            tier(id, "pass", "unit_session", what.into())
        } else {
            match failed {
                // An inbound handshake failure has no identified sender yet (a scanner, or this
                // node's own peer's TCP probe, looks the same), so it is not blamed on the peer.
                Some(f) if f == i && f == 1 && config.remote().is_none() => tier(
                    id,
                    "unknown",
                    "last_failure",
                    format!(
                        "an inbound connection failed the handshake at {failed_at}; the sender is not identified"
                    ),
                ),
                Some(f) if f == i => tier_with_params(
                    id,
                    "fail",
                    "last_failure",
                    format!("the latest connection attempt failed at this stage at {failed_at}"),
                    json!({"at_unix": failed_at}),
                ),
                Some(f) if f > i => tier_with_params(
                    id,
                    "pass",
                    "last_failure",
                    format!("passed in the attempt at {failed_at}; a later stage failed"),
                    json!({"at_unix": failed_at}),
                ),
                Some(_) => tier(
                    id,
                    "unknown",
                    "last_failure",
                    "not reached: an earlier stage failed".into(),
                ),
                None => tier(
                    id,
                    "unknown",
                    "none",
                    "no authorized session and no recorded attempt".into(),
                ),
            }
        };
        tiers.push(t);
    }
    let running = unit_is_running(&unit, ev.counters.is_some(), false);
    tiers.push(match session {
        Some(s) => tier_with_params(
            "session", "pass", "unit_session",
            format!("{} authorized session(s) with peer {} since {}", s["authorized_sessions"], s["peer_id"].as_str().unwrap_or("?"), since),
            json!({"sessions": s["authorized_sessions"], "peer_id": s["peer_id"], "since_unix": since}),
        ),
        None if running => tier(
            "session",
            "fail",
            "unit_session",
            "the unit runs but has no authorized session".into(),
        ),
        None => tier(
            "session",
            "unknown",
            "none",
            "the unit's runtime evidence is not available".into(),
        ),
    });
    let last_bidi = crate::observe::last_bidirectional(&samples);
    tiers.push(match (session, last_bidi) {
        (None, _) => tier("data_path", "unknown", "none", "not reached: no authorized session".into()),
        (Some(_), Some(t)) if t <= now && now - t <= DATA_WINDOW_S => tier_with_params("data_path", "pass", "unit_counters", format!("payload bytes were relayed in both directions at {t}"), json!({"at_unix": t})),
        (Some(_), _) => tier_with_params("data_path", "unknown", "unit_counters", format!("no payload in both directions within {DATA_WINDOW_S} s; send traffic through the tunnel and run again"), json!({"window_seconds": DATA_WINDOW_S})),
    });
    let integrity = integrity_tier(last_integrity_probe(ctx), now);
    tiers.push(tier_with_params(
        "integrity",
        integrity["result"].as_str().unwrap_or("unknown"),
        integrity["source"].as_str().unwrap_or("none"),
        integrity["reason"]
            .as_str()
            .unwrap_or(INTEGRITY_UNKNOWN)
            .to_owned(),
        json!({
            "timestamp": integrity["timestamp"],
            "age_s": integrity["age_s"],
            "freshness_s": integrity["freshness_s"],
            "last_probe": integrity["last_probe"],
        }),
    ));

    let mut highest = Value::Null;
    for t in &tiers {
        match t["result"].as_str() {
            Some("pass") => highest = t["id"].clone(),
            Some("not_applicable") => {}
            _ => break,
        }
    }
    let verified = highest == "data_path" || highest == "integrity";
    let remote = config.remote().is_some();
    for t in &mut tiers {
        if let Some(n) = tier_next(
            t["id"].as_str().unwrap_or(""),
            t["result"].as_str().unwrap_or(""),
            remote,
        ) {
            t["next"] = json!(n);
            let id = t["id"].as_str().unwrap_or("");
            let result = t["result"].as_str().unwrap_or("");
            t["next_code"] = json!(format!("diag.next.{id}.{result}"));
            t["next_params"] = t["params"].clone();
        }
    }
    // Sending traffic only helps once a session exists; before that the session tier is the blocker.
    if session.is_none() {
        for t in &mut tiers {
            if t["id"] == "data_path" {
                if let Some(o) = t.as_object_mut() {
                    o.remove("next");
                }
            }
        }
    }
    let next_action = report_next(&unit, &tiers, verified);
    let previous = stored_diagnostics(ctx).and_then(|d| d["verified_unix"].as_u64());
    let report = json!({
        "diagnostics_version": 1,
        "at_unix": now,
        "engine": config.engine_name(),
        "unit": unit,
        "tiers": tiers,
        "highest_passed_tier": highest,
        "verified": verified,
        "verified_unix": if verified { Some(now) } else { previous },
        "next_action": next_action,
        "note": "each tier is separate evidence; TCP reachability alone never means a working tunnel; integrity is Pass only for a recent explicit authenticated probe, and ready remains unknown",
    });
    if let Some(dir) = &ctx.state_dir {
        let _ = write_private(dir, DIAGNOSTICS_FILE, report.to_string().as_bytes());
        ctx.long
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_diagnostics(crate::history_store::DiagRun {
                at_unix: now,
                highest_passed_tier: highest.as_str().unwrap_or("none").to_string(),
                verified,
                tiers: report["tiers"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|t| {
                                (
                                    t["id"].as_str().unwrap_or("").to_string(),
                                    t["result"].as_str().unwrap_or("").to_string(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            });
        let digest = hex::encode(Sha256::digest(report.to_string().as_bytes()));
        let _ = audit(
            dir,
            ctx,
            AuditEvent {
                action: "diagnostics",
                result: highest.as_str().unwrap_or("none"),
                resource: "diagnostics".into(),
                node: None,
                instance: None,
                sha256: &digest,
                detail: if verified { "data path observed" } else { "" },
                receipt_id: None,
            },
        );
    }
    report
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Reason phrase for a status line. Unlisted codes get a phrase for their class,
/// never the phrase of a different status.
fn reason_phrase(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        c if (200..300).contains(&c) => "Success",
        c if (400..500).contains(&c) => "Client Error",
        c if (500..600).contains(&c) => "Server Error",
        _ => "Unknown",
    }
}

async fn respond(stream: &mut TcpStream, code: u16, body: &Value) -> Result<()> {
    let reason = reason_phrase(code);
    let payload = serde_json::to_vec(body)?;
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    timeout(IO_TIMEOUT, async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(&payload).await?;
        stream.shutdown().await
    })
    .await??;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reason_phrases_match_their_status() {
        for (code, phrase) in [
            (200, "OK"),
            (401, "Unauthorized"),
            (404, "Not Found"),
            (405, "Method Not Allowed"),
            (409, "Conflict"),
            (413, "Payload Too Large"),
            (421, "Misdirected Request"),
            (422, "Unprocessable Entity"),
            (431, "Request Header Fields Too Large"),
            (500, "Internal Server Error"),
            (502, "Bad Gateway"),
            (503, "Service Unavailable"),
        ] {
            assert_eq!(super::reason_phrase(code), phrase, "status {code}");
        }
        // An unlisted status must not borrow another status's phrase.
        assert_eq!(super::reason_phrase(418), "Client Error");
        assert_eq!(super::reason_phrase(599), "Server Error");
    }

    use super::*;

    const TOKEN: &str = "tttttttttttttttttttttttttttttttttttttttt";

    #[test]
    fn fleet_offer_unavailable_without_join_listener() {
        let ctx = Ctx::with_config(None, TOKEN.to_string(), None);
        let (status, body) = fleet_enroll_route(&ctx, "offer", br#"{"node_id":"edge-1"}"#);
        assert_eq!(status, 503);
        assert!(body["error"].as_str().unwrap().contains("Join listener"));
        let (_, listed) = fleet_enroll_route(&ctx, "list", b"");
        assert!(listed["offers"].as_array().unwrap().is_empty());
    }

    #[test]
    fn fleet_offer_contains_configured_endpoint_and_hub_pin() {
        let ctx = Ctx::with_config(None, TOKEN.to_string(), None);
        *ctx.fleet_join_offer.lock().unwrap() = Some(crate::fleet_run::JoinOfferContext {
            host: "join.example.test".into(),
            port: 18444,
            report_host: "join.example.test".into(),
            report_port: 18443,
            hub_id: "hub-1".into(),
            hub_name: "hub-1.fleet.baft.invalid".into(),
            hub_pin: "ab".repeat(32),
        });
        let (status, body) = fleet_enroll_route(&ctx, "offer", br#"{"node_id":"edge-1"}"#);
        assert_eq!(status, 200);
        let code = body["join_offer"].as_str().unwrap();
        let decoded = crate::fleet_join::JoinOffer::decode(code, unix_now()).unwrap();
        assert_eq!(decoded.host, "join.example.test");
        assert_eq!(decoded.port, 18444);
        assert_eq!(decoded.report_host, "join.example.test");
        assert_eq!(decoded.report_port, 18443);
        assert_eq!(decoded.hub_id, "hub-1");
        assert_eq!(decoded.hub_name, "hub-1.fleet.baft.invalid");
        assert_eq!(decoded.hub_pin, "ab".repeat(32));
        assert_eq!(decoded.node_id, "edge-1");
    }

    #[tokio::test]
    async fn fleet_hub_provision_route_requires_valid_request_and_bound_helper() {
        let unbound = Ctx::with_config(None, TOKEN.to_string(), None);
        let (status, _) = fleet_hub_provision_route(&unbound, b"{}").await;
        assert_eq!(status, 400);

        let request =
            br#"{"hub_name":"hub-1","dial_san":"DNS:hub.example.test","listen":"0.0.0.0:18443"}"#;
        let (status, body) = fleet_hub_provision_route(&unbound, request).await;
        assert_eq!(status, 503);
        assert_eq!(body["error"], "this Agent is not bound to an instance");

        let bound = Ctx::with_config(None, TOKEN.to_string(), None)
            .with_unit(Some("edge".into()), None)
            .with_pair_dir(
                std::env::temp_dir().join(format!("missing-fleet-control-{}", std::process::id())),
            );
        let (status, body) = fleet_hub_provision_route(&bound, request).await;
        assert_eq!(status, 503);
        assert_eq!(body["error"], "the root Fleet helper is not installed");

        let oversized = vec![b'x'; 4097];
        let (status, _) = fleet_hub_provision_route(&bound, &oversized).await;
        assert_eq!(status, 413);

        let (status, _) = fleet_hub_restart_route(&unbound, b"bad").await;
        assert_eq!(status, 400);
        let (status, _) = fleet_hub_restart_route(&unbound, b"{}").await;
        assert_eq!(status, 503);
        let (status, body) = fleet_hub_restart_route(&bound, b"{}").await;
        assert_eq!(status, 409);
        assert_eq!(
            body["error"],
            "Hub configuration is not ready for activation"
        );
    }

    /// S5 control-plane proof at the HTTP boundary: a request without a valid bearer token is
    /// refused before any route runs, so nothing is queued for the root helper and no desired state
    /// is written. The positive control at the end sends the same requests with the token and shows
    /// they do reach their routes, so an empty control directory means "refused", not "this route
    /// never writes anything".
    #[tokio::test]
    async fn unauthorized_requests_never_reach_a_mutating_route() {
        async fn call_ctx(
            ctx: Arc<Ctx>,
            method: &str,
            path: &str,
            auth: Option<&str>,
            body: &str,
        ) -> u16 {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let task = tokio::spawn(serve(listener, ctx));
            let mut s = TcpStream::connect(addr).await.unwrap();
            let mut req = format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:18080\r\nContent-Length: {}\r\n",
                body.len()
            );
            if let Some(a) = auth {
                req += &format!("Authorization: Bearer {a}\r\n");
            }
            s.write_all(format!("{req}\r\n{body}").as_bytes())
                .await
                .unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).await.unwrap();
            task.abort();
            out[9..12].parse().unwrap()
        }

        let ctl = std::env::temp_dir().join(format!("baft-agent-authz-ctl-{}", std::process::id()));
        let state =
            std::env::temp_dir().join(format!("baft-agent-authz-state-{}", std::process::id()));
        for dir in [&ctl, &state] {
            let _ = std::fs::remove_dir_all(dir);
            std::fs::create_dir_all(dir).unwrap();
        }
        let ctx = || {
            Arc::new(
                Ctx::new(sample(), TOKEN.into(), Some(state.clone()))
                    .with_unit(Some("edge".into()), None)
                    .with_pair_dir(ctl.clone()),
            )
        };

        let requests: [(&str, &str, &str); 4] = [
            (
                "POST",
                "/v1/fleet/hub/provision",
                r#"{"hub_name":"hub-1","dial_san":"DNS:hub.example.test","listen":"127.0.0.1:18443"}"#,
            ),
            ("POST", "/v1/fleet/hub/restart", "{}"),
            ("POST", "/v1/tunnel/remove", "{}"),
            ("PUT", "/v1/desired", "{}"),
        ];
        for (method, path, body) in requests {
            assert_eq!(
                call_ctx(ctx(), method, path, None, body).await,
                401,
                "{method} {path} without a token"
            );
            assert_eq!(
                call_ctx(ctx(), method, path, Some("wrong-token"), body).await,
                401,
                "{method} {path} with a wrong token"
            );
        }
        assert_eq!(
            std::fs::read_dir(&ctl).unwrap().count(),
            0,
            "an unauthorized request queued a root-helper request"
        );
        assert!(
            !state.join("desired.json").exists(),
            "an unauthorized request wrote desired state"
        );

        // Positive control: the same requests with the token reach their routes.
        assert_eq!(
            call_ctx(ctx(), "POST", "/v1/fleet/hub/restart", Some(TOKEN), "{}").await,
            409,
            "the restart route must be reachable, and refuse only because no Hub config is installed"
        );
        assert_ne!(
            call_ctx(ctx(), "PUT", "/v1/desired", Some(TOKEN), "{}").await,
            401,
            "the desired-state route must be reachable with the token"
        );
        let _ = std::fs::remove_dir_all(&ctl);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn hub_store_enrolls_only_the_exact_delivered_node_certificate() {
        let ctx = Ctx::with_config(None, TOKEN.to_owned(), None);
        let now = unix_now();
        let mut enroller = crate::fleet_enroll::Enroller::default();
        let (offer_id, delivered_fingerprint) =
            crate::fleet_enroll::test_support::awaiting_report(&mut enroller, "edge-1", now);
        *ctx.fleet_enroll.lock().unwrap() = enroller;

        let identity = |node_id: &str, fingerprint: &str| crate::fleet_hub::Identity {
            node_id: node_id.to_owned(),
            serial: "01".to_owned(),
            fingerprint: fingerprint.to_owned(),
            ekus: vec![crate::fleet::EKU_FLEET_NODE.to_owned()],
        };
        <Ctx as crate::fleet_hub::HubStore>::report_accepted(
            &ctx,
            &identity("edge-1", &"cd".repeat(32)),
        );
        assert_eq!(
            ctx.fleet_enroll.lock().unwrap().pending(now + 1)[0].state,
            crate::fleet_enroll::State::AwaitingReport
        );

        <Ctx as crate::fleet_hub::HubStore>::report_accepted(
            &ctx,
            &identity("edge-2", &delivered_fingerprint),
        );
        assert_eq!(
            ctx.fleet_enroll.lock().unwrap().pending(now + 2)[0].state,
            crate::fleet_enroll::State::AwaitingReport
        );

        <Ctx as crate::fleet_hub::HubStore>::report_accepted(
            &ctx,
            &identity("edge-1", &delivered_fingerprint),
        );
        assert_eq!(
            ctx.fleet_enroll
                .lock()
                .unwrap()
                .pending(now + 3)
                .into_iter()
                .find(|pending| pending.id == offer_id)
                .unwrap()
                .state,
            crate::fleet_enroll::State::Enrolled
        );
    }

    fn sample() -> RuntimeConfig {
        serde_json::from_value(json!({
            "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
            "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
            "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem"
        }))
        .unwrap()
    }

    fn state_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("baft-agent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    async fn call(
        dir: Option<&Path>,
        method: &str,
        path: &str,
        auth: Option<&str>,
        body: &str,
    ) -> (u16, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(serve(
            listener,
            Arc::new(Ctx::new(sample(), TOKEN.into(), dir.map(Path::to_path_buf))),
        ));
        let mut s = TcpStream::connect(addr).await.unwrap();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:18080\r\nContent-Length: {}\r\n",
            body.len()
        );
        if let Some(a) = auth {
            req += &format!("Authorization: Bearer {a}\r\n");
        }
        s.write_all(format!("{req}\r\n{body}").as_bytes())
            .await
            .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        task.abort();
        (out[9..12].parse().unwrap(), out)
    }

    #[tokio::test]
    async fn status_requires_token_and_redacts() {
        assert_eq!(call(None, "GET", "/v1/status", None, "").await.0, 401);
        assert_eq!(
            call(None, "GET", "/v1/status", Some("wrong"), "").await.0,
            401
        );
        let (code, body) = call(None, "GET", "/v1/status", Some(TOKEN), "").await;
        assert_eq!(code, 200);
        assert!(body.contains("\"listener_accepting\":false"));
        assert!(!body.contains("/secret"));
        assert!(!body.contains("192.0.2.1"));
        // ADR-0047: the policy member is always present and, with no instance, honestly unknown.
        let payload: Value = serde_json::from_str(body.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(payload["policy"]["interface_version"], 1);
        assert_eq!(payload["policy"]["state"], "unknown");
        assert_eq!(payload["policy"]["reason"], "no_instance");
        // A metric nothing observed is null with its reason, never a zero that reads as measured.
        assert_eq!(
            payload["policy"]["metrics"]["guard_violations"]["value"],
            Value::Null
        );
        assert_eq!(
            payload["policy"]["metrics"]["guard_violations"]["available"],
            false
        );
        // ADR-0046: a node without a `udp` block says so; it never reports a datagram plane.
        assert_eq!(payload["udp"]["configured"], false);
        assert_eq!(payload["udp"]["state"], "not-configured");
        assert_eq!(payload["udp"]["available"], false);
    }

    /// ADR-0046: the datagram plane's status is the unit's, not the config's. A configured node
    /// whose plane publishes nothing is `unknown`; a published file is reported with its counters.
    #[tokio::test]
    async fn datagram_plane_status_comes_from_the_unit_and_never_from_optimism() {
        let dir = state_dir("udp-plane");
        let config: RuntimeConfig = serde_json::from_value(json!({
            "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
            "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
            "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem",
            "udp": {"listen": "127.0.0.1:5353", "remote": "192.0.2.1:5353"}
        }))
        .unwrap();
        let ctx = Ctx::new(config, TOKEN.into(), None)
            .with_unit(Some("udp-test".into()), Some(dir.clone()))
            .with_units(units_with(std::process::id(), "active"), dir.clone());
        let config = ctx.config.as_ref().expect("loaded configuration");
        let payload = status(&ctx, config).await;
        assert_eq!(payload["udp"]["configured"], true);
        assert_eq!(payload["udp"]["available"], false);
        assert_eq!(payload["udp"]["state"], "unknown");

        let now = unix_now();
        std::fs::write(
            dir.join(crate::session_status::UDP_FILE),
            json!({
                "udp_version": 1, "pid": std::process::id(),
                "proc_start": proc_start(std::process::id()), "mode": "forward",
                "state": "serving", "sessions_active": 1, "sessions_total": 3,
                "received": 9, "forwarded": 8, "replied": 7, "dropped_rate": 0,
                "dropped_malformed": 1, "dropped_oversize": 0, "dropped_no_session": 2,
                "refused_flows": 0, "not_applicable": ["dropped_rate"],
                "last_activity_unix": now,
                "max_datagram_bytes": 1200, "max_payload_bytes": 1181, "sampled_unix": now
            })
            .to_string(),
        )
        .unwrap();
        let config = ctx.config.as_ref().expect("loaded configuration");
        let payload = status(&ctx, config).await;
        assert_eq!(payload["udp"]["available"], true);
        assert_eq!(payload["udp"]["mode"], "forward");
        assert_eq!(payload["udp"]["state"], "serving");
        assert_eq!(payload["udp"]["sessions_total"], 3);
        assert_eq!(payload["udp"]["counters"]["received"], 9);
        assert_eq!(payload["udp"]["counters"]["replied"], 7);
        // The mode's impossible counters travel with the numbers, so a reader can tell "not possible
        // here" from "did not happen".
        assert_eq!(payload["udp"]["not_applicable"][0], "dropped_rate");
        assert_eq!(payload["udp"]["last_failure"], Value::Null);
        assert!(payload["udp"]["age_s"].as_u64().unwrap() < 5);
        assert!(
            !payload.to_string().contains("192.0.2.1"),
            "addresses stay out"
        );

        // A plane that keeps failing a handshake publishes the failing stage in the same shape as
        // the tunnel's `last_failure`; the status surface must report it, not just "listening".
        std::fs::write(
            dir.join(crate::session_status::UDP_FILE),
            json!({
                "udp_version": 1, "pid": std::process::id(),
                "proc_start": proc_start(std::process::id()), "mode": "forward",
                "state": "listening", "sessions_active": 0, "sessions_total": 0,
                "received": 0, "forwarded": 0, "replied": 0, "dropped_rate": 0,
                "dropped_malformed": 0, "dropped_oversize": 0, "dropped_no_session": 3,
                "refused_flows": 0, "last_activity_unix": Value::Null,
                "last_failure": {"stage": "identity", "at_unix": now},
                "max_datagram_bytes": 1200, "max_payload_bytes": 1181, "sampled_unix": now
            })
            .to_string(),
        )
        .unwrap();
        let payload = status(&ctx, config).await;
        assert_eq!(payload["udp"]["state"], "listening");
        assert_eq!(payload["udp"]["last_failure"]["stage"], "identity");
        assert_eq!(payload["udp"]["last_failure"]["at_unix"], now);
        assert_eq!(payload["udp"]["counters"]["dropped_no_session"], 3);
        // A plane whose document predates `not_applicable` is reported as having made no claim, not
        // guessed at from `mode`.
        assert_eq!(payload["udp"]["not_applicable"], Value::Null);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The registered P2: `spawn_publisher` detaches the publishing task and never inspects its
    /// handle, so a panic (or a write that fails for good) leaves `udp.json` frozen with whatever
    /// state it last wrote — a live `pid`, `state: serving`, and a `sampled_unix` that stops
    /// advancing. Passing that document through would report a served plane nobody is observing;
    /// the agent already refuses stale health and counter samples for the same reason.
    #[tokio::test]
    async fn a_frozen_datagram_sample_is_unknown_not_a_served_plane() {
        let dir = state_dir("udp-frozen");
        let config: RuntimeConfig = serde_json::from_value(json!({
            "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
            "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
            "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem",
            "udp": {"listen": "127.0.0.1:5353", "remote": "192.0.2.1:5353"}
        }))
        .unwrap();
        let ctx = Ctx::new(config, TOKEN.into(), None)
            .with_unit(Some("udp-frozen".into()), Some(dir.clone()))
            // The record names `/proc/1`, the boot process, so the unit fake names it too.
            .with_units(units_with(1, "active"), dir.clone());
        let config = ctx.config.as_ref().expect("loaded configuration");

        // A publisher that stopped 20 s ago: the file still names a live pid, still carries that
        // process's own start time and still says `serving`, because nothing rewrites it and nothing
        // reaps the task. The record names `/proc/1`, the boot process, so the unit fake names it too.
        let frozen = unix_now() - 20;
        std::fs::write(
            dir.join(crate::session_status::UDP_FILE),
            json!({
                "udp_version": 1, "pid": 1, "proc_start": proc_start(1), "mode": "forward",
                "state": "serving", "sessions_active": 1, "sessions_total": 2,
                "received": 9, "forwarded": 8, "replied": 7, "dropped_rate": 0,
                "dropped_malformed": 0, "dropped_oversize": 0, "dropped_no_session": 0,
                "refused_flows": 0, "not_applicable": ["dropped_rate"],
                "last_activity_unix": frozen,
                "max_datagram_bytes": 1200, "max_payload_bytes": 1181, "sampled_unix": frozen
            })
            .to_string(),
        )
        .unwrap();

        let payload = status(&ctx, config).await;
        assert_eq!(
            payload["udp"]["state"], "unknown",
            "a frozen `serving` sample is not evidence of a served plane"
        );
        assert_eq!(payload["udp"]["available"], false);
        assert!(payload["udp"]["age_s"].as_u64().unwrap() >= 20);
        assert!(
            payload["udp"]["reason"].as_str().unwrap().contains("stale"),
            "the surface must say why it cannot answer: {}",
            payload["udp"]["reason"]
        );
        // The frozen numbers must not be presented as current counters.
        assert!(
            payload["udp"].get("counters").is_none(),
            "{}",
            payload["udp"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A datagram sample stamped ahead of the reader's clock is not current evidence: a backward
    /// clock step would otherwise make the saturating age zero and present a stale document as live.
    #[tokio::test]
    async fn a_future_datagram_sample_is_unknown_not_a_served_plane() {
        let dir = state_dir("udp-future");
        let config: RuntimeConfig = serde_json::from_value(json!({
            "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
            "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
            "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem",
            "udp": {"listen": "127.0.0.1:5353", "remote": "192.0.2.1:5353"}
        }))
        .unwrap();
        let ctx = Ctx::new(config, TOKEN.into(), None)
            .with_unit(Some("udp-future".into()), Some(dir.clone()))
            .with_units(units_with(1, "active"), dir.clone());
        let config = ctx.config.as_ref().expect("loaded configuration");

        let future = unix_now() + 3600;
        std::fs::write(
            dir.join(crate::session_status::UDP_FILE),
            json!({
                "udp_version": 1, "pid": 1, "proc_start": proc_start(1), "mode": "forward",
                "state": "serving", "sessions_active": 1, "sessions_total": 2,
                "received": 9, "forwarded": 8, "replied": 7, "dropped_rate": 0,
                "dropped_malformed": 0, "dropped_oversize": 0, "dropped_no_session": 0,
                "refused_flows": 0, "not_applicable": ["dropped_rate"],
                "last_activity_unix": future,
                "max_datagram_bytes": 1200, "max_payload_bytes": 1181, "sampled_unix": future
            })
            .to_string(),
        )
        .unwrap();

        let payload = status(&ctx, config).await;
        assert_eq!(payload["udp"]["state"], "unknown", "{payload}");
        assert_eq!(payload["udp"]["available"], false);
        assert_eq!(
            payload["udp"]["reason"],
            "the unit's datagram-plane sample is from the future; it is not current evidence"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A dead publisher must be visible without waiting for its sample to age: the supervisor
    /// republishes the last plane state with `publisher.state: dead` and a fresh timestamp, which
    /// is not evidence that anything is still watching the plane.
    #[tokio::test]
    async fn a_dead_datagram_publisher_is_unknown_not_a_served_plane() {
        let dir = state_dir("udp-publisher-dead");
        let config: RuntimeConfig = serde_json::from_value(json!({
            "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
            "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
            "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem",
            "udp": {"listen": "127.0.0.1:5353", "remote": "192.0.2.1:5353"}
        }))
        .unwrap();
        let ctx = Ctx::new(config, TOKEN.into(), None)
            .with_unit(Some("udp-publisher".into()), Some(dir.clone()))
            .with_units(units_with(std::process::id(), "active"), dir.clone());
        let config = ctx.config.as_ref().expect("loaded configuration");
        let now = unix_now();
        std::fs::write(
            dir.join(crate::session_status::UDP_FILE),
            json!({
                "udp_version": 1, "pid": std::process::id(),
                "proc_start": proc_start(std::process::id()), "mode": "forward",
                "state": "serving", "sessions_active": 1, "sessions_total": 2,
                "received": 9, "forwarded": 8, "replied": 7, "dropped_rate": 0,
                "dropped_malformed": 0, "dropped_oversize": 0, "dropped_no_session": 0,
                "refused_flows": 0, "not_applicable": ["dropped_rate"],
                "last_activity_unix": now,
                "max_datagram_bytes": 1200, "max_payload_bytes": 1181, "sampled_unix": now,
                "publisher": {
                    "state": "dead", "published_unix": now,
                    "failed_writes_total": 3, "last_failure_unix": now
                }
            })
            .to_string(),
        )
        .unwrap();

        let payload = status(&ctx, config).await;
        assert_eq!(payload["udp"]["available"], false);
        assert_eq!(
            payload["udp"]["state"], "unknown",
            "a sample whose publisher is dead is not current evidence"
        );
        assert!(
            payload["udp"]["reason"]
                .as_str()
                .unwrap()
                .contains("publisher"),
            "the surface must name the dead publisher: {}",
            payload["udp"]["reason"]
        );
        assert_eq!(payload["udp"]["publisher"]["failed_writes_total"], 3);
        assert!(
            payload["udp"].get("counters").is_none(),
            "frozen counters must not be shown as current: {}",
            payload["udp"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn raw(req: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(serve(
            listener,
            Arc::new(Ctx::new(sample(), TOKEN.into(), None)),
        ));
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out).await;
        task.abort();
        out
    }

    #[test]
    fn only_loopback_host_names_are_accepted() {
        for ok in [
            "127.0.0.1",
            "127.0.0.1:18080",
            "localhost:9999",
            "LOCALHOST",
            "[::1]:18080",
            "[::1]",
        ] {
            assert!(
                allowed_host(&format!("GET / HTTP/1.1\r\nHost: {ok}\r\n\r\n")),
                "{ok}"
            );
        }
        for bad in [
            "evil.example",
            "evil.example:18080",
            "127.0.0.1.evil.example",
            "localhost.evil.example:18080",
            "[::2]:18080",
            "",
        ] {
            assert!(
                !allowed_host(&format!("GET / HTTP/1.1\r\nHost: {bad}\r\n\r\n")),
                "{bad}"
            );
        }
        // A request without Host carries no origin to check, so it is not accepted.
        assert!(!allowed_host("GET / HTTP/1.0\r\n\r\n"));
    }

    #[tokio::test]
    async fn host_is_required_and_unambiguous() {
        for head in [
            "GET /v1/health HTTP/1.1\r\n\r\n",
            "GET /v1/health HTTP/1.1\r\nHost: \r\n\r\n",
            "GET /v1/health HTTP/1.1\r\nHost: localhost\r\nHost: localhost\r\n\r\n",
            "GET /v1/health HTTP/1.1\r\nHost: local host\r\n\r\n",
            "GET /v1/health HTTP/1.1\r\nHost: localhost\n\r\n\r\n",
        ] {
            let out = raw(head).await;
            assert!(out.starts_with("HTTP/1.1 400 "), "{head:?}: {out}");
        }
        let out = raw("GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1:18080\r\n\r\n").await;
        assert!(out.starts_with("HTTP/1.1 200 "), "{out}");
    }

    #[tokio::test]
    async fn ambiguous_body_framing_is_refused() {
        for head in [
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            // A transfer coding alongside a length is ambiguous whichever one wins.
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nContent-Length: 0\r\n\r\n",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nContent-Length: 1\r\n\r\nX",
            // Identical duplicates are still two field lines and still ambiguous.
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\nX",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1, 1\r\n\r\nX",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0, 1\r\n\r\n",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: -1\r\n\r\nX",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1x\r\n\r\nX",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: +0\r\n\r\n",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: +1\r\n\r\nX",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\n\r\n\r\n",
        ] {
            let out = raw(head).await;
            assert!(out.starts_with("HTTP/1.1 400 "), "{head:?}: {out}");
        }
        // One well-formed Content-Length is still routed normally (405: health is GET-only),
        // so the refusals above are about ambiguity, not about rejecting request bodies.
        let out =
            raw("POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n").await;
        assert!(out.starts_with("HTTP/1.1 405 "), "{out}");
    }

    /// S5 resource-bound check: once all 16 Agent connection slots are occupied by
    /// incomplete requests, the next accepted socket is dropped instead of being queued.
    #[tokio::test]
    async fn excess_agent_connections_are_dropped_at_the_semaphore_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(serve(
            listener,
            Arc::new(Ctx::new(sample(), TOKEN.into(), None)),
        ));

        let mut held = Vec::new();
        for _ in 0..MAX_CONNECTIONS {
            let mut stream = TcpStream::connect(addr).await.unwrap();
            // An incomplete header holds the real handler inside read_request until IO_TIMEOUT.
            stream
                .write_all(b"GET /v1/health HTTP/1.1\r\n")
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(25)).await;
            held.push(stream);
        }

        let mut excess = TcpStream::connect(addr).await.unwrap();
        excess
            .write_all(b"GET /v1/health HTTP/1.1\r\n")
            .await
            .unwrap();
        let mut excess_response = Vec::new();
        let excess_result = timeout(
            Duration::from_secs(1),
            excess.read_to_end(&mut excess_response),
        )
        .await;
        // The server drops the socket while unread request bytes are still queued, so the
        // kernel may answer with RST and the client sees ECONNRESET instead of a clean EOF.
        // Both mean "refused"; neither may carry a response.
        let excess_refused = matches!(&excess_result, Ok(Ok(0)))
            || matches!(&excess_result,
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionReset);
        assert!(
            excess_refused,
            "the 17th connection must be closed immediately, not admitted or queued: {excess_result:?}"
        );
        assert!(
            excess_response.is_empty(),
            "the 17th connection must not be served: {:?}",
            String::from_utf8_lossy(&excess_response)
        );

        // Releasing one request must return exactly one permit to the accept loop.
        let mut released = held.remove(0);
        released
            .write_all(b"Host: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut released_response = Vec::new();
        timeout(
            Duration::from_secs(1),
            released.read_to_end(&mut released_response),
        )
        .await
        .expect("the released request did not finish")
        .unwrap();
        assert!(released_response.starts_with(b"HTTP/1.1 200 "));

        let mut replacement_response = Vec::new();
        let mut replacement_admitted = false;
        // The client can observe EOF just before the handler task drops its semaphore permit.
        // Retry only the replacement probe, with a strict bound, to avoid a scheduling race.
        for _ in 0..20 {
            let mut replacement = TcpStream::connect(addr).await.unwrap();
            replacement
                .write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n")
                .await
                .unwrap();
            let mut response = Vec::new();
            match timeout(
                Duration::from_secs(1),
                replacement.read_to_end(&mut response),
            )
            .await
            {
                Ok(Ok(_)) => {}
                // A probe refused before a permit was released sees the same RST.
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                other => panic!("replacement probe did not close: {other:?}"),
            }
            if response.starts_with(b"HTTP/1.1 200 ") {
                replacement_response = response;
                replacement_admitted = true;
                break;
            }
            assert!(
                response.is_empty(),
                "replacement probe returned an unexpected response: {}",
                String::from_utf8_lossy(&response)
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            replacement_admitted,
            "a replacement connection was not admitted after a permit was released: {}",
            String::from_utf8_lossy(&replacement_response)
        );

        // The remaining 15 requests were still occupying their permits while the replacement ran.
        for stream in &mut held {
            stream.write_all(b"Host: localhost\r\n\r\n").await.unwrap();
            let mut response = Vec::new();
            timeout(Duration::from_secs(1), stream.read_to_end(&mut response))
                .await
                .expect("an admitted request did not finish")
                .unwrap();
            assert!(
                response.starts_with(b"HTTP/1.1 200 "),
                "an admitted request should still be served: {}",
                String::from_utf8_lossy(&response)
            );
        }
        task.abort();
    }

    /// S5-AUD-01: whitespace before the colon and a line without a colon are refused rather than
    /// dropped, so no framing header can be visible to a proxy and invisible to this parser.
    #[tokio::test]
    async fn malformed_field_lines_are_refused() {
        for head in [
            // SP or HTAB between the field name and the colon (RFC 9112 §5.1 forbids it).
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding : chunked\r\n\r\n0\r\n\r\n",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding\t: chunked\r\n\r\n0\r\n\r\n",
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length : 1\r\n\r\nX",
            "POST /v1/health HTTP/1.1\r\nHost : localhost\r\n\r\n",
            // A line without a colon is not a field line.
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nX-Not-A-Header\r\n\r\n",
            // Obsolete line folding starts with SP/HTAB and is refused for the same reason.
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nX-Folded: a\r\n b: c\r\n\r\n",
            // An empty field name is not a token.
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\n: value\r\n\r\n",
        ] {
            let out = raw(head).await;
            assert!(out.starts_with("HTTP/1.1 400 "), "{head:?}: {out}");
        }
        // A well-formed unknown header still reaches routing; only malformed lines are refused.
        let out = raw("GET /v1/health HTTP/1.1\r\nHost: localhost\r\nX-Ok: value\r\n\r\n").await;
        assert!(out.starts_with("HTTP/1.1 200 "), "{out}");
    }

    /// Bytes after the declared body must never be served as a second request: this agent has no
    /// keep-alive loop and closes the connection after one answer (S5-AUD-01 / S5-01).
    #[tokio::test]
    async fn trailing_bytes_are_never_parsed_as_a_second_request() {
        let second = "GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n";
        for head in [
            // Pipelined requests in one write.
            format!("GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n{second}"),
            // Bytes beyond the declared Content-Length.
            format!(
                "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{{}}{second}"
            ),
        ] {
            let out = raw(&head).await;
            assert_eq!(
                out.matches("HTTP/1.1 ").count(),
                1,
                "second request was served: {out}"
            );
        }
    }

    /// S5-AUD-01 on a long-lived connection: the malformed field line is followed by a second
    /// pipelined request in the same stream. The client gets exactly one 400 and the connection is
    /// closed, so neither a keep-alive client nor a pipelining intermediary can have the second
    /// request answered on a stream whose framing this parser refused.
    #[tokio::test]
    async fn malformed_field_line_closes_a_long_lived_connection() {
        let second = "GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n";
        let request = format!(
            "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding : chunked\r\n\r\n0\r\n\r\n{second}"
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(serve(
            listener,
            Arc::new(Ctx::new(sample(), TOKEN.into(), None)),
        ));
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(request.as_bytes()).await.unwrap();
        // Reading to EOF is the evidence that the server ends the connection after its one answer.
        let mut bytes = Vec::new();
        timeout(Duration::from_secs(5), s.read_to_end(&mut bytes))
            .await
            .expect("connection left open after a refused request")
            .unwrap();
        task.abort();
        let out = String::from_utf8_lossy(&bytes);
        assert!(out.starts_with("HTTP/1.1 400 "), "{out}");
        assert_eq!(
            out.matches("HTTP/1.1 ").count(),
            1,
            "second pipelined request was served: {out}"
        );
        // A client that ignores the close and writes another request gets no answer on that stream.
        let _ = s.write_all(second.as_bytes()).await;
        let mut probe = [0u8; 1];
        let n = timeout(Duration::from_secs(2), s.read(&mut probe))
            .await
            .expect("connection stayed open for a further request")
            .unwrap();
        assert_eq!(n, 0, "further bytes were served on the refused connection");
    }

    /// S5-AUD-01 differential check against a real nginx in front of this agent: does the proxy
    /// agree that `Transfer-Encoding : chunked` (SP before the colon) is not chunked framing?
    ///
    /// The proxy is started from `BAFT_NGINX_BIN` (or `nginx` on PATH) in a throwaway prefix and
    /// listens on loopback in front of `serve`. Both answers must be refusals: either nginx rejects
    /// the request itself (its error log records `client sent invalid header line`), or, if a proxy
    /// ever forwards the line verbatim, `read_request` refuses it with 400. A 2xx from either side
    /// would mean the header was silently dropped by a server that still framed the body some other
    /// way, which is exactly the S5-AUD-01 disagreement. The well-formed control request must still
    /// return 200 through the same proxy, so a 400 is a rejection and not a dead proxy path.
    ///
    /// S5 stays OPEN: this is loopback evidence with one proxy build, not a deployment.
    /// Run by hand:
    /// `BAFT_NGINX_BIN=/path/to/nginx cargo test --locked --bin baft-tunnel \
    ///      nginx_differential -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "needs a real nginx binary (BAFT_NGINX_BIN or nginx on PATH)"]
    async fn nginx_differential_on_a_whitespace_te_header() {
        async fn exchange(what: &str, addr: &str, req: &str) -> String {
            let mut s = TcpStream::connect(addr).await.unwrap();
            s.write_all(req.as_bytes()).await.unwrap();
            let mut out = Vec::new();
            timeout(Duration::from_secs(5), s.read_to_end(&mut out))
                .await
                .unwrap_or_else(|_| panic!("{what}: no EOF from {addr}"))
                .unwrap();
            String::from_utf8_lossy(&out).into_owned()
        }

        let bin = std::env::var("BAFT_NGINX_BIN").unwrap_or_else(|_| "nginx".into());
        if std::process::Command::new(&bin).arg("-v").output().is_err() {
            panic!("no nginx to test with ({bin}); set BAFT_NGINX_BIN to a local nginx binary");
        }
        let dir = state_dir("nginx-diff");
        for sub in [
            "client_body",
            "proxy_temp",
            "fastcgi_temp",
            "uwsgi_temp",
            "scgi_temp",
        ] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let agent = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let agent_addr = agent.local_addr().unwrap();
        let task = tokio::spawn(serve(
            agent,
            Arc::new(Ctx::new(sample(), TOKEN.into(), None)),
        ));
        // A free port for the proxy: bind one, read it, release it for nginx.
        let proxy_port = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let conf = dir.join("nginx.conf");
        std::fs::write(
            &conf,
            format!(
                "worker_processes 1;\n\
                 daemon off;\n\
                 error_log {d}/error.log info;\n\
                 pid {d}/nginx.pid;\n\
                 events {{ worker_connections 64; }}\n\
                 http {{\n\
                   access_log {d}/access.log;\n\
                   client_body_temp_path {d}/client_body;\n\
                   proxy_temp_path {d}/proxy_temp;\n\
                   fastcgi_temp_path {d}/fastcgi_temp;\n\
                   uwsgi_temp_path {d}/uwsgi_temp;\n\
                   scgi_temp_path {d}/scgi_temp;\n\
                   server {{\n\
                     listen 127.0.0.1:{proxy_port};\n\
                     keepalive_timeout 0;\n\
                     location / {{\n\
                       proxy_pass http://{agent_addr};\n\
                       proxy_http_version 1.1;\n\
                     }}\n\
                   }}\n\
                 }}\n",
                d = dir.display()
            ),
        )
        .unwrap();
        let mut child = std::process::Command::new(&bin)
            .arg("-p")
            .arg(&dir)
            .arg("-c")
            .arg(&conf)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("start nginx");
        let proxy = format!("127.0.0.1:{proxy_port}");
        let mut listening = false;
        for _ in 0..100 {
            if TcpStream::connect(&proxy).await.is_ok() {
                listening = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let malformed = "POST /v1/health HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding : chunked\r\n\r\n0\r\n\r\n";
        let mut via_nginx = String::new();
        let mut direct = String::new();
        let mut control = String::new();
        if listening {
            via_nginx = exchange("malformed via nginx", &proxy, malformed).await;
            direct = exchange("malformed direct", &agent_addr.to_string(), malformed).await;
            control = exchange(
                "control via nginx",
                &proxy,
                "GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
            .await;
        }
        let log = std::fs::read_to_string(dir.join("error.log")).unwrap_or_default();
        child.kill().ok();
        child.wait().ok();
        task.abort();
        assert!(listening, "nginx never listened on {proxy}; log:\n{log}");

        let nginx_answered = via_nginx.contains("Server: nginx");
        let agent_answered_via_proxy = via_nginx.contains("Content-Type: application/json");
        eprintln!(
            "nginx differential: via proxy -> {} | agent direct -> {} | control -> {} | \
             nginx answered itself: {nginx_answered} | forwarded to agent: {agent_answered_via_proxy}",
            via_nginx.lines().next().unwrap_or("<empty>"),
            direct.lines().next().unwrap_or("<empty>"),
            control.lines().next().unwrap_or("<empty>"),
        );
        if let Some(line) = log.lines().find(|l| l.contains("invalid header line")) {
            eprintln!("nginx log: {line}");
        }
        let _ = std::fs::remove_dir_all(&dir);

        // The well-formed control proves the proxy really reaches this agent, so the 400 below is
        // a refusal and not a broken path.
        assert!(control.starts_with("HTTP/1.1 200 "), "control: {control}");
        // This parser refuses the line regardless of what any proxy does with it.
        assert!(
            direct.starts_with("HTTP/1.1 400 "),
            "agent direct: {direct}"
        );
        // Through nginx the outcome must also be a refusal, from nginx or from the agent.
        assert!(
            via_nginx.starts_with("HTTP/1.1 4"),
            "proxy/parser disagreement: nginx returned {via_nginx}"
        );
    }

    #[tokio::test]
    async fn a_rebinding_host_is_refused_before_auth_and_assets() {
        for path in ["/", "/v1/health", "/v1/status"] {
            let out = raw(&format!(
                "GET {path} HTTP/1.1\r\nHost: rebind.example:18080\r\nAuthorization: Bearer {TOKEN}\r\n\r\n"
            ))
            .await;
            assert!(out.starts_with("HTTP/1.1 421 "), "{path}: {out}");
        }
        let out = raw(&format!(
            "GET /v1/status HTTP/1.1\r\nHost: localhost:18080\r\nAuthorization: Bearer {TOKEN}\r\n\r\n"
        ))
        .await;
        assert!(out.starts_with("HTTP/1.1 200 "), "{out}");
    }

    #[tokio::test]
    async fn a_trickling_client_is_dropped_within_one_io_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(serve(
            listener,
            Arc::new(Ctx::new(sample(), TOKEN.into(), None)),
        ));
        let mut s = TcpStream::connect(addr).await.unwrap();
        let started = std::time::Instant::now();
        let mut closed = false;
        // One byte every second never completes the head; the agent must close the connection.
        for b in b"GET /v1/health HTTP/1.1\r\nX-Slow: aaaaaaaaaaaaaaaaaaaa" {
            if s.write_all(&[*b]).await.is_err() {
                closed = true;
                break;
            }
            let mut probe = [0u8; 1];
            if let Ok(Ok(0)) = timeout(Duration::from_secs(1), s.read(&mut probe)).await {
                closed = true;
                break;
            }
        }
        task.abort();
        assert!(closed, "connection still open");
        assert!(started.elapsed() < IO_TIMEOUT + Duration::from_secs(3));
    }

    #[test]
    fn future_health_evidence_is_unknown_not_fresh() {
        let now = 1_700_000_000u64;
        let at = |sampled| {
            health_view(
                Some(&json!({"state": "healthy", "sampled_unix": sampled, "rtt_ms": 12.5})),
                now,
            )
        };

        let ahead = at(now + 60);
        assert_eq!(ahead["state"], "unknown", "{ahead}");
        assert_eq!(ahead["reason"], "health evidence is from the future");
        assert_eq!(
            at(now)["state"],
            "healthy",
            "evidence exactly at now is current"
        );
        let stale = at(now - 3 * crate::session_status::COUNTER_SECONDS - 1);
        assert_eq!(stale["state"], "unknown");
        assert_eq!(stale["reason"], "health evidence is stale");
    }

    /// The runtime directory is writable by the unit's user. A second live process there — a stray
    /// publisher, a leftover script, a process that reused the PID after a kill — must not light up
    /// any unit surface: the agent knows the unit's main PID from systemd, and this is not it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_foreign_live_process_cannot_light_up_the_unit_surfaces() {
        use crate::observe::TrafficSample;
        let dir = state_dir("foreign-surface");
        let mut other = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let foreign = other.id();
        let now = unix_now();
        std::fs::write(
            dir.join("session.json"),
            json!({"state": "authorized", "authorized_sessions": 1, "peer_id": "iran",
                   "direction": "direct", "pid": foreign, "proc_start": proc_start(foreign),
                   "since_unix": now})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("counters.json"),
            json!({"counters_version": 1, "pid": foreign, "proc_start": proc_start(foreign),
                   "started_unix": now - 60,
                   "sampled_unix": now, "bytes_from_peer": 900, "bytes_to_peer": 400,
                   "streams_total": 1, "sessions_total": 1})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("health.json"),
            json!({"health_version": 1, "pid": foreign, "proc_start": proc_start(foreign),
                   "sampled_unix": now,
                   "state": "healthy", "rtt_ms": 12.0})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("udp.json"),
            json!({"udp_version": 1, "pid": foreign, "proc_start": proc_start(foreign),
                   "mode": "forward", "state": "serving",
                   "sessions_active": 1, "sessions_total": 1, "received": 9, "forwarded": 9,
                   "replied": 9, "sampled_unix": now, "max_datagram_bytes": 1200,
                   "max_payload_bytes": 1181})
            .to_string(),
        )
        .unwrap();
        let config: RuntimeConfig = serde_json::from_value(json!({
            "mode": "serve", "listen": "127.0.0.1:1", "target": "127.0.0.1:2",
            "local_id": "abroad", "peer_id": "iran", "tunnel_id": "t",
            "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem",
            "udp": {"listen": "127.0.0.1:5353", "remote": "192.0.2.1:5353"}
        }))
        .unwrap();
        // systemd reports the unit inactive and no main PID: nothing in the directory is attributable.
        let ctx = Ctx::new(config, TOKEN.into(), Some(state_dir("foreign-state")))
            .with_unit(Some("foreign".into()), Some(dir.clone()))
            .with_units(units_with(0, "inactive"), state_dir("foreign-config"));
        for (t, from_peer, to_peer) in [(now - 20, 0, 0), (now - 10, 900, 400)] {
            ctx.record_traffic(TrafficSample {
                t,
                pid: u64::from(foreign),
                proc_start: proc_start(foreign),
                from_peer,
                to_peer,
            });
        }

        let (code, st) = get_json(&ctx, "/v1/status").await;
        assert_eq!(code, 200);
        assert_eq!(st["tunnel"]["state"], "down", "{st}");
        assert_eq!(
            st["tunnel"]["tiers"]["authorized_session"]["result"],
            "not_observed"
        );
        assert_eq!(st["tunnel"]["tiers"]["data_path"]["result"], "unknown");
        assert_eq!(
            st["tunnel"]["health"]["state"], "unknown",
            "another process's health is not this unit's"
        );
        assert_eq!(st["udp"]["state"], "unknown");
        assert_eq!(st["udp"]["available"], false);
        let (code, tr) = get_json(&ctx, "/v1/traffic").await;
        assert_eq!(code, 200);
        assert_eq!(tr["available"], false, "{tr}");
        let (_, d) = post_json(&ctx, "/v1/diagnostics").await;
        assert_eq!(d["tiers"][4]["result"], "unknown");
        assert_eq!(d["tiers"][5]["result"], "unknown");
        assert_eq!(d["verified"], false);

        other.kill().unwrap();
        let _ = other.wait();
    }

    /// A PID the unit held before a `SIGKILL` can be reused. The leftover records then name a live
    /// process, but one that started after they were written, so they cannot describe this unit —
    /// and once the restarted unit publishes its own records the surfaces recover on their own.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_reused_pid_cannot_verify_the_data_path_and_a_restart_recovers() {
        use crate::observe::TrafficSample;
        let dir = state_dir("reused-surface");
        let now = unix_now();
        let mut old = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let reused = old.id();
        let old_start = proc_start(reused);
        // The unit is killed outright, so no shutdown code removes its files.
        old.kill().unwrap();
        let _ = old.wait();
        // The kernel can hand the PID to an unrelated process; two spawns can share a clock tick, a
        // new generation cannot, so the holder starts after the one that wrote the files.
        std::thread::sleep(std::time::Duration::from_millis(80));
        let mut holder = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let reused = holder.id();
        assert!(proc_start(reused) > old_start);
        std::fs::write(
            dir.join("session.json"),
            json!({"state": "authorized", "authorized_sessions": 1, "peer_id": "iran",
                   "direction": "direct", "pid": reused, "proc_start": old_start,
                   "since_unix": now - 3_600})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("counters.json"),
            json!({"counters_version": 1, "pid": reused, "proc_start": old_start,
                   "started_unix": now - 3_600,
                   "sampled_unix": now - 3_600, "bytes_from_peer": 900, "bytes_to_peer": 400,
                   "streams_total": 1, "sessions_total": 1})
            .to_string(),
        )
        .unwrap();
        let ctx = Ctx::new(
            serve_config(),
            TOKEN.into(),
            Some(state_dir("reused-state")),
        )
        .with_unit(Some("reused".into()), Some(dir.clone()))
        .with_units(units_with(reused, "active"), state_dir("reused-config"));
        for (t, from_peer, to_peer) in [(now - 20, 0, 0), (now - 10, 900, 400)] {
            ctx.record_traffic(TrafficSample {
                t,
                pid: u64::from(reused),
                proc_start: old_start,
                from_peer,
                to_peer,
            });
        }
        let (_, st) = get_json(&ctx, "/v1/status").await;
        assert_eq!(st["tunnel"]["tiers"]["unit"]["result"], "active");
        assert_eq!(st["tunnel"]["state"], "running_no_session", "{st}");
        assert_eq!(
            st["tunnel"]["tiers"]["authorized_session"]["result"], "not_observed",
            "a record that predates the process holding its PID is not a session"
        );
        assert_eq!(st["tunnel"]["tiers"]["data_path"]["result"], "unknown");

        // The restarted unit: a new PID, its own session, counters and exchange.
        let mut new = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let restarted = new.id();
        let fresh = unix_now();
        std::fs::write(
            dir.join("session.json"),
            json!({"state": "authorized", "authorized_sessions": 1, "peer_id": "iran",
                   "direction": "direct", "pid": restarted, "proc_start": proc_start(restarted),
                   "since_unix": now - 6})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("counters.json"),
            json!({"counters_version": 1, "pid": restarted, "proc_start": proc_start(restarted),
                   "started_unix": fresh,
                   "sampled_unix": fresh, "bytes_from_peer": 0, "bytes_to_peer": 0,
                   "streams_total": 0, "sessions_total": 1})
            .to_string(),
        )
        .unwrap();
        for (t, from_peer, to_peer) in [(now - 5, 0, 0), (now - 4, 800, 300)] {
            ctx.record_traffic(TrafficSample {
                t,
                pid: u64::from(restarted),
                proc_start: proc_start(restarted),
                from_peer,
                to_peer,
            });
        }
        let restarted_ctx = Ctx::new(
            serve_config(),
            TOKEN.into(),
            Some(state_dir("restart-state")),
        )
        .with_unit(Some("reused".into()), Some(dir.clone()))
        .with_units(units_with(restarted, "active"), state_dir("restart-config"));
        for (t, from_peer, to_peer) in [(now - 5, 0, 0), (now - 4, 800, 300)] {
            restarted_ctx.record_traffic(TrafficSample {
                t,
                pid: u64::from(restarted),
                proc_start: proc_start(restarted),
                from_peer,
                to_peer,
            });
        }
        let (_, st) = get_json(&restarted_ctx, "/v1/status").await;
        assert_eq!(st["tunnel"]["state"], "carrying_traffic", "{st}");
        assert_eq!(
            st["tunnel"]["tiers"]["data_path"]["result"],
            "traffic_observed"
        );
        let (_, tr) = get_json(&restarted_ctx, "/v1/traffic").await;
        assert_eq!(tr["available"], true, "{tr}");

        holder.kill().unwrap();
        let _ = holder.wait();
        new.kill().unwrap();
        let _ = new.wait();
    }

    /// A sample as the agent reads it from a published counters record.
    fn traffic_sample(
        t: u64,
        pid: u32,
        start: u64,
        from_peer: u64,
        to_peer: u64,
    ) -> crate::observe::TrafficSample {
        crate::observe::sample(&json!({
            "counters_version": 1, "sampled_unix": t, "pid": pid, "proc_start": start,
            "bytes_from_peer": from_peer, "bytes_to_peer": to_peer
        }))
        .expect("a complete counters record is a sample")
    }

    /// The ring outlives a restart. An exchange the previous generation relayed is its own traffic,
    /// so it cannot establish the data path of the process that holds its PID now.
    #[tokio::test]
    async fn an_exchange_from_the_previous_generation_cannot_verify_the_data_path() {
        let state = state_dir("gen-state");
        let run = state_dir("gen-run");
        let me = std::process::id();
        let now = unix_now();
        let current = proc_start(me);
        std::fs::write(
            run.join("session.json"),
            json!({"state": "authorized", "authorized_sessions": 1, "peer_id": "iran",
                   "direction": "direct", "pid": me, "proc_start": current,
                   "since_unix": now - 3_600})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            run.join("counters.json"),
            json!({"counters_version": 1, "pid": me, "proc_start": current,
                   "started_unix": now - 3_600, "sampled_unix": now,
                   "bytes_from_peer": 100, "bytes_to_peer": 100,
                   "streams_total": 1, "sessions_total": 1})
            .to_string(),
        )
        .unwrap();
        let ctx = Ctx::new(serve_config(), TOKEN.into(), Some(state.clone()))
            .with_unit(Some("gen".into()), Some(run.clone()))
            .with_units(units_with(me, "active"), state_dir("gen-config"));
        // What the killed generation left in the ring: an exchange, from the same PID it held.
        let previous = current + 1;
        for (t, from_peer, to_peer) in [(now - 15, 0, 0), (now - 10, 500, 500)] {
            ctx.record_traffic(traffic_sample(t, me, previous, from_peer, to_peer));
        }
        let (_, st) = get_json(&ctx, "/v1/status").await;
        assert_eq!(st["tunnel"]["state"], "session_authorized", "{st}");
        assert_eq!(
            st["tunnel"]["tiers"]["data_path"]["result"],
            "no_recent_traffic"
        );
        assert_eq!(
            st["tunnel"]["tiers"]["data_path"]["last_bidirectional_unix"],
            Value::Null,
            "the previous process's exchange is not this one's"
        );
        let (_, tr) = get_json(&ctx, "/v1/traffic").await;
        assert_eq!(tr["available"], true, "{tr}");
        assert_eq!(
            tr["history"],
            json!([]),
            "no rate is carried across the restart: {tr}"
        );

        // Control: this process's own exchange verifies normally, and only its windows are rated.
        for (t, from_peer, to_peer) in [(now - 4, 0, 0), (now - 2, 100, 100)] {
            ctx.record_traffic(traffic_sample(t, me, current, from_peer, to_peer));
        }
        let (_, st) = get_json(&ctx, "/v1/status").await;
        assert_eq!(st["tunnel"]["state"], "carrying_traffic", "{st}");
        assert_eq!(
            st["tunnel"]["tiers"]["data_path"]["result"],
            "traffic_observed"
        );
        let (_, tr) = get_json(&ctx, "/v1/traffic").await;
        let history = tr["history"].as_array().unwrap();
        assert_eq!(history.len(), 1, "{tr}");
        assert_eq!(history[0]["from_peer_bps"], 50.0);
        assert_eq!(history[0]["to_peer_bps"], 50.0);
    }

    #[tokio::test]
    async fn health_open_and_other_routes_rejected() {
        assert_eq!(call(None, "GET", "/v1/health", None, "").await.0, 200);
        assert_eq!(call(None, "GET", "/v1/other", None, "").await.0, 404);
        assert_eq!(
            call(None, "POST", "/v1/status", Some(TOKEN), "").await.0,
            405
        );
    }

    #[tokio::test]
    async fn desired_state_needs_token_and_state_dir() {
        let dir = state_dir("auth");
        assert_eq!(
            call(Some(&dir), "PUT", "/v1/desired", None, "{}").await.0,
            401
        );
        assert_eq!(
            call(None, "PUT", "/v1/desired", Some(TOKEN), "{}").await.0,
            404
        );
        assert!(!dir.join(DESIRED_FILE).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn invalid_desired_state_is_rejected_unchanged_and_audited() {
        let dir = state_dir("bad");
        std::fs::write(dir.join(DESIRED_FILE), b"previous").unwrap();
        for body in ["not json", r#"{"mode":"serve"}"#] {
            let (code, _) = call(Some(&dir), "PUT", "/v1/desired", Some(TOKEN), body).await;
            assert_eq!(code, 422);
        }
        assert_eq!(std::fs::read(dir.join(DESIRED_FILE)).unwrap(), b"previous");
        let log = std::fs::read_to_string(dir.join(AUDIT_FILE)).unwrap();
        assert_eq!(log.lines().count(), 2);
        assert!(log.lines().all(|l| l.contains("\"rejected\"")));
        assert_eq!(
            std::fs::metadata(dir.join(AUDIT_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn valid_desired_state_is_stored_audited_and_not_applied() {
        let dir = state_dir("ok");
        let key = dir.join("node.noise");
        crate::engine::write_noise_keypair(&key).unwrap();
        let peer = crate::engine::write_noise_keypair(&dir.join("peer.noise")).unwrap();
        let body = json!({
            "mode": "forward", "listen": "127.0.0.1:18999", "remote": "192.0.2.1:8443",
            "local_id": "a", "peer_id": "b", "tunnel_id": "t", "direction": "direct",
            "engine": "noise-tcp", "key": key, "noise_peer_public": peer
        })
        .to_string();
        let (code, out) = call(Some(&dir), "PUT", "/v1/desired", Some(TOKEN), &body).await;
        assert_eq!(code, 200, "{out}");
        assert!(out.contains("\"applied\":false"));
        assert_eq!(
            std::fs::read(dir.join(DESIRED_FILE)).unwrap(),
            body.as_bytes()
        );
        let log = std::fs::read_to_string(dir.join(AUDIT_FILE)).unwrap();
        assert!(log.contains("\"accepted\"") && !log.contains(&peer));
        let (code, out) = call(Some(&dir), "GET", "/v1/desired", Some(TOKEN), "").await;
        assert_eq!(code, 200);
        assert!(!out.contains("192.0.2.1") && !out.contains(&peer));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn panel_is_served_without_token_under_a_strict_csp() {
        let (code, out) = call(None, "GET", "/", None, "").await;
        assert_eq!(code, 200);
        assert!(out.contains("script-src 'self'") && out.contains("frame-ancestors 'none'"));
        assert!(out.contains("<title>BAFT-TUNNEL</title>"));
        for (name, _, _) in PANEL_ASSETS {
            let (code, out) = call(None, "GET", name, None, "").await;
            assert_eq!(code, 200, "{name}");
            if name.starts_with("/next/") {
                // The React bundle contains react-dom, which mentions innerHTML internally. Our own
                // sources never use it (checked below); the bundle must still never eval.
                assert!(
                    !out.contains("eval(") && !out.contains("new Function("),
                    "{name}: panel must not evaluate strings"
                );
            } else {
                assert!(
                    !out.contains("innerHTML") && !out.contains("eval("),
                    "{name}: panel must only use textContent"
                );
            }
        }
        assert_eq!(call(None, "POST", "/", None, "").await.0, 404);
        // Every local script the classic page loads must be embedded above: a module the agent does
        // not serve would 404 under `script-src 'self'` and leave the panel half-initialised. This is
        // how the generated severity module could have shipped "working" in QA and broken in the
        // agent, where the QA server reads the file from disk and the agent serves PANEL_ASSETS.
        for tag in include_str!("../panel/index.html")
            .split("<script src=\"/")
            .skip(1)
        {
            let name = tag.split('"').next().unwrap_or_default();
            assert!(
                PANEL_ASSETS
                    .iter()
                    .any(|(served, _, _)| *served == format!("/{name}").as_str()),
                "panel/index.html loads /{name}, which the agent does not serve"
            );
        }
        // The React panel is the default at "/" and "/next"; the classic panel is the fallback at "/classic".
        for path in ["/", "/next", "/next/"] {
            let (code, out) = call(None, "GET", path, None, "").await;
            assert_eq!(code, 200, "{path}");
            assert!(out.contains("script-src 'self'") && out.contains("/next/assets/app.js"));
        }
        let (code, classic) = call(None, "GET", "/classic", None, "").await;
        assert_eq!(code, 200);
        assert!(classic.contains("/app.js") && !classic.contains("/next/assets/app.js"));
    }

    #[test]
    fn react_panel_sources_never_inject_html() {
        for (name, src) in [
            ("main", include_str!("../panel-react/src/main.tsx")),
            ("app", include_str!("../panel-react/src/app.tsx")),
            ("ui", include_str!("../panel-react/src/components/ui.tsx")),
            ("shell", include_str!("../panel-react/src/shell/Shell.tsx")),
            ("setup", include_str!("../panel-react/src/pages/Setup.tsx")),
            ("parts", include_str!("../panel-react/src/pages/parts.tsx")),
            (
                "policy",
                include_str!("../panel-react/src/pages/PolicyCard.tsx"),
            ),
        ] {
            assert!(
                !src.contains("dangerouslySetInnerHTML") && !src.contains("innerHTML"),
                "{name}"
            );
        }
    }

    #[tokio::test]
    async fn preflight_is_read_only_and_never_turns_unknown_into_pass() {
        let missing = std::env::temp_dir().join(format!("baft-pf-missing-{}", std::process::id()));
        let body = plan_body(&missing.to_string_lossy());
        assert_eq!(
            call(None, "POST", "/v1/setup/preflight", None, &body)
                .await
                .0,
            401
        );
        let (code, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &body).await;
        assert_eq!(code, 200, "{out}");
        let v: Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
        assert_eq!(v["overall"], "unknown", "{out}");
        assert_eq!(v["applied"], false);
        assert_eq!(v["apply_available"], true);
        let result = |id: &str| {
            v["checks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == id)
                .map(|c| c["result"].as_str().unwrap().to_string())
        };
        assert_eq!(result("planner").as_deref(), Some("pass"));
        assert_eq!(result("directory").as_deref(), Some("warning"));
        for check in v["checks"].as_array().unwrap() {
            assert!(
                check["code"]
                    .as_str()
                    .is_some_and(|code| code.starts_with("pf.")),
                "{check}"
            );
            assert!(check["params"].is_object(), "{check}");
        }
        for id in ["peer_reachability", "peer_identity", "firewall"] {
            assert_eq!(result(id).as_deref(), Some("unknown"), "{id}");
        }
        assert_eq!(result("directory_writable").as_deref(), Some("pass"));
        assert!(!missing.exists());
    }

    #[test]
    fn certificate_state_warns_a_month_ahead_and_never_invents_ok() {
        assert_eq!(certificate_state(None), "unknown");
        assert_eq!(certificate_state(Some(0)), "expired");
        assert_eq!(certificate_state(Some(86400)), "renew_now");
        assert_eq!(certificate_state(Some(7 * 86400)), "renew_soon");
        assert_eq!(certificate_state(Some(30 * 86400 - 1)), "renew_soon");
        assert_eq!(certificate_state(Some(30 * 86400)), "ok");
    }

    #[test]
    fn crl_state_warns_a_week_ahead_and_never_invents_ok() {
        assert_eq!(crl_state(None), "unknown");
        assert_eq!(crl_state(Some(-1)), "expired");
        assert_eq!(crl_state(Some(0)), "expired");
        assert_eq!(crl_state(Some(71 * 3600)), "renew_now");
        assert_eq!(crl_state(Some(3 * 86400)), "renew_soon");
        assert_eq!(crl_state(Some(7 * 86400 - 1)), "renew_soon");
        assert_eq!(crl_state(Some(7 * 86400)), "ok");
        assert_eq!(crl_state(Some(30 * 86400)), "ok");
    }

    #[test]
    fn directory_writable_blocks_where_the_agent_cannot_create_files() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("baft-pf-w-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        assert_eq!(directory_writable_check(&base)["result"], "pass");
        // A missing directory is judged by its parent, which setup would create it in.
        assert_eq!(
            directory_writable_check(&base.join("new"))["result"],
            "pass"
        );
        assert_eq!(
            directory_writable_check(&base.join("a/b"))["result"],
            "unknown"
        );
        let ro = base.join("ro");
        std::fs::create_dir(&ro).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o550)).unwrap();
        // SAFETY: geteuid has no preconditions and cannot fail.
        if unsafe { libc::geteuid() } != 0 {
            let c = directory_writable_check(&ro);
            assert_eq!(c["result"], "blocked", "{c}");
            assert!(c["evidence"].as_str().unwrap().contains("as root"));
        }
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o750)).unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[tokio::test]
    async fn preflight_warns_for_missing_pki_and_blocks_invalid_plans() {
        let dir = std::env::temp_dir().join(format!("baft-pf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let body = json!({
            "engine": "tcp-tls", "role": "serve", "direction": "direct", "node_id": "node-a",
            "peer_id": "node-b", "tunnel_id": "tunnel-1", "service_port": 8080,
            "dir": dir.to_string_lossy()
        })
        .to_string();
        let (_, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &body).await;
        let v: Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
        assert_ne!(v["overall"], "blocked", "{out}");
        let pki = v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == "pki_files")
            .unwrap();
        assert_eq!(pki["result"], "warning", "{out}");
        assert!(
            pki["evidence"]
                .as_str()
                .unwrap()
                .contains("not installed yet")
        );
        // baft adds the engine store gate; with no pinned engine installed Init is blocked.
        let baft = body.replace("tcp-tls", "baft");
        let (_, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &baft).await;
        let v: Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
        let ids: Vec<&str> = v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        assert!(
            ids.contains(&"pki_files") && ids.contains(&"engine_store"),
            "{out}"
        );
        let store = baft_engine_store_check(&dir.join("no-store"));
        assert_eq!(store["result"], "blocked");
        assert!(
            store["evidence"]
                .as_str()
                .unwrap()
                .contains("--baft-engine")
        );
        let bad = body.replace("node-b", "node-a");
        let (code, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &bad).await;
        assert_eq!(code, 200);
        assert!(
            out.contains("\"planner\"") && out.contains("\"blocked\""),
            "{out}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn peer_probe_distinguishes_listening_refused_and_carries_evidence_fields() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let open = listener.local_addr().unwrap().port();
        let closed = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let dir = std::env::temp_dir().join(format!("baft-pf-peer-{}", std::process::id()));
        let run = |port: u16| {
            let body = json!({
                "engine": "noise-tcp", "role": "forward", "direction": "direct", "node_id": "node-a",
                "peer_id": "node-b", "tunnel_id": "tunnel-1", "service_port": 8080,
                "tunnel_port": port, "peer_host": "127.0.0.1", "dir": dir.to_string_lossy()
            })
            .to_string();
            async move {
                let (_, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &body).await;
                let v: Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
                v["checks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|c| c["id"] == "peer_reachability")
                    .cloned()
                    .unwrap()
            }
        };
        let up = run(open).await;
        assert_eq!(up["result"], "pass", "{up}");
        assert_eq!(up["scope"], "peer");
        assert_eq!(up["source"], "network-probe");
        assert_eq!(up["code"], "pf.peer_reachability.pass");
        assert_eq!(up["params"]["port"], open);
        assert!(up["checked_at"].as_u64().unwrap() > 0);
        let down = run(closed).await;
        assert_eq!(down["result"], "warning", "{down}");
        assert!(
            down["remediation"]
                .as_str()
                .unwrap()
                .contains("Start the peer")
        );
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn preflight_blocks_noise_reverse_because_it_is_not_proven() {
        let body = plan_body("/nonexistent-baft-dir").replace("\"direct\"", "\"reverse\"");
        let (_, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &body).await;
        let v: Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
        assert_eq!(v["overall"], "blocked", "{out}");
        let c = v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "direction_support")
            .unwrap();
        assert_eq!(c["result"], "blocked");
        assert_eq!(c["code"], "pf.direction_support.blocked");
        assert!(
            !c["remediation"]
                .as_str()
                .unwrap_or_default()
                .contains("Reverse preview"),
            "blocked Reverse preflight must not advertise a preview: {c}"
        );
        assert!(
            c["remediation"]
                .as_str()
                .unwrap_or_default()
                .contains("Direct"),
            "blocked Reverse preflight should direct the operator to Direct: {c}"
        );
    }

    fn apply_body(dir: &str, key: &str, confirm: bool, direction: &str) -> String {
        json!({
            "stage": "init", "confirm": confirm, "idempotency_key": key,
            "plan": {
                "engine": "noise-tcp", "role": "serve", "direction": direction, "node_id": "node-a",
                "peer_id": "node-b", "tunnel_id": "tunnel-1", "service_port": 8080, "dir": dir
            }
        })
        .to_string()
    }

    #[tokio::test]
    async fn apply_needs_token_state_dir_confirm_and_a_passing_gate() {
        let state = state_dir("apply");
        let work = state_dir("apply-work");
        let dir = work.to_string_lossy().to_string();
        let ok = apply_body(&dir, "key-apply-0001", true, "direct");
        assert_eq!(
            call(Some(&state), "POST", "/v1/setup/apply", None, &ok)
                .await
                .0,
            401
        );
        assert_eq!(
            call(None, "POST", "/v1/setup/apply", Some(TOKEN), &ok)
                .await
                .0,
            404
        );
        let no_confirm = apply_body(&dir, "key-apply-0001", false, "direct");
        assert_eq!(
            call(
                Some(&state),
                "POST",
                "/v1/setup/apply",
                Some(TOKEN),
                &no_confirm
            )
            .await
            .0,
            422
        );
        // Noise Reverse is unproven: the gate refuses and nothing is written.
        let rev = apply_body(&dir, "key-apply-0002", true, "reverse");
        let (code, out) = call(Some(&state), "POST", "/v1/setup/apply", Some(TOKEN), &rev).await;
        assert_eq!(code, 409, "{out}");
        assert!(out.contains("\"result\":\"refused\""));
        assert!(!work.join("node.noise").exists());
        // Direct is applied, verified and receipted; the audit records it without secrets.
        let (code, out) = call(Some(&state), "POST", "/v1/setup/apply", Some(TOKEN), &ok).await;
        assert_eq!(code, 200, "{out}");
        assert!(out.contains("\"result\":\"applied\""));
        assert!(work.join("node.noise").exists());
        let audit = std::fs::read_to_string(state.join("audit.log")).unwrap_or_default();
        assert!(audit.contains("\"action\":\"apply\""), "{audit}");
        let (code, again) = call(Some(&state), "POST", "/v1/setup/apply", Some(TOKEN), &ok).await;
        assert_eq!(code, 200);
        assert!(again.contains("\"replayed\":true"));
    }

    #[tokio::test]
    async fn tcp_tls_preflight_allows_empty_or_csr_pending_credentials_for_panel_enrollment() {
        let empty = state_dir("pki-preflight-empty");
        let body = plan_body(&empty.to_string_lossy()).replace("noise-tcp", "tcp-tls");
        let (code, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &body).await;
        assert_eq!(code, 200, "{out}");
        let value: Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
        let pki = value["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == "pki_files")
            .unwrap();
        assert_eq!(pki["result"], "warning", "{out}");

        // A generated CSR plus its metadata is a valid pending enrollment state after reload.
        for name in ["node.key", "node.csr", "node.csr.meta"] {
            std::fs::write(empty.join(name), b"test-placeholder").unwrap();
        }
        let (code, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &body).await;
        assert_eq!(code, 200, "{out}");
        let value: Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
        let pki = value["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == "pki_files")
            .unwrap();
        assert_eq!(pki["result"], "warning", "{out}");
    }

    #[tokio::test]
    async fn tcp_tls_preflight_still_blocks_partial_or_invalid_credentials() {
        let dir = state_dir("pki-preflight-partial");
        std::fs::write(dir.join("node.key"), b"partial-key").unwrap();
        let body = plan_body(&dir.to_string_lossy()).replace("noise-tcp", "tcp-tls");
        let (code, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &body).await;
        assert_eq!(code, 200, "{out}");
        let value: Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
        let pki = value["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == "pki_files")
            .unwrap();
        assert_eq!(pki["result"], "blocked", "{out}");
    }

    #[tokio::test]
    async fn preflight_passes_tcp_tls_reverse_as_a_preview_only() {
        let body = plan_body("/nonexistent-baft-dir")
            .replace("\"direct\"", "\"reverse\"")
            .replace("noise-tcp", "tcp-tls");
        let (_, out) = call(None, "POST", "/v1/setup/preflight", Some(TOKEN), &body).await;
        let v: Value = serde_json::from_str(&out[out.find('{').unwrap()..]).unwrap();
        let c = v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "direction_support")
            .unwrap();
        assert_eq!(c["result"], "pass", "{out}");
    }

    fn plan_body(dir: &str) -> String {
        json!({
            "engine": "noise-tcp", "role": "serve", "direction": "direct", "node_id": "node-a",
            "peer_id": "node-b", "tunnel_id": "tunnel-1", "service_port": 8080, "dir": dir
        })
        .to_string()
    }

    #[tokio::test]
    async fn wizard_plan_needs_token_returns_commands_and_writes_nothing() {
        let body = plan_body("/etc/baft-tunnel");
        assert_eq!(
            call(None, "POST", "/v1/setup/plan", None, &body).await.0,
            401
        );
        let (code, out) = call(None, "POST", "/v1/setup/plan", Some(TOKEN), &body).await;
        assert_eq!(code, 200, "{out}");
        assert!(out.contains("setup init --engine noise-tcp --role serve --direction direct"));
        assert!(out.contains("--protocol-version 2"));
        let response_body = out.split("\r\n\r\n").nth(1).unwrap();
        let plan: Value = serde_json::from_str(response_body).unwrap();
        assert_eq!(plan["config"]["protocol_version"], 2);
        assert!(out.contains("\"applied\":false"));
        assert!(!std::path::Path::new("/etc/baft-tunnel/config.json").exists());
    }

    #[tokio::test]
    async fn wizard_plan_propagates_protocol_v2_and_rejects_external_baft_v2() {
        let body = json!({
            "engine": "noise-tcp", "role": "serve", "direction": "direct", "protocol_version": 2,
            "node_id": "node-a", "peer_id": "node-b", "tunnel_id": "tunnel-1", "service_port": 8080
        })
        .to_string();
        let (code, out) = call(None, "POST", "/v1/setup/plan", Some(TOKEN), &body).await;
        assert_eq!(code, 200, "{out}");
        assert!(out.contains("--protocol-version 2"));
        let response_body = out.split("\r\n\r\n").nth(1).unwrap();
        let plan: Value = serde_json::from_str(response_body).unwrap();
        assert_eq!(plan["config"]["protocol_version"], 2);

        let external_baft = body.replace("noise-tcp", "baft");
        let (code, _) = call(None, "POST", "/v1/setup/plan", Some(TOKEN), &external_baft).await;
        assert_eq!(code, 422);
    }

    #[tokio::test]
    async fn wizard_plan_for_a_service_instance_names_the_systemd_steps() {
        let body = json!({
            "engine": "noise-tcp", "role": "serve", "direction": "direct", "node_id": "node-a",
            "peer_id": "node-b", "tunnel_id": "tunnel-1", "service_port": 8080, "instance": "edge"
        })
        .to_string();
        let (code, out) = call(None, "POST", "/v1/setup/plan", Some(TOKEN), &body).await;
        assert_eq!(code, 200, "{out}");
        assert!(out.contains("--instance 'edge'"));
        assert!(out.contains("chown baft-tunnel:baft-tunnel '/etc/baft-tunnel/node.noise'"));
        assert!(out.contains("chgrp baft-tunnel '/etc/baft-tunnel/edge.json'"));
        assert!(out.contains("systemctl enable --now baft-tunnel@edge"));
        assert!(out.contains("/etc/baft-tunnel/edge.json"));
        let bad = body.replace("edge", "../edge");
        assert_eq!(
            call(None, "POST", "/v1/setup/plan", Some(TOKEN), &bad)
                .await
                .0,
            422
        );
    }

    #[tokio::test]
    async fn wizard_plan_rejects_bad_input_and_shell_metacharacters() {
        for body in [
            plan_body("/tmp/x'; touch /tmp/pwned; echo '"),
            plan_body("relative/dir"),
            r#"{"engine":"noise-tcp"}"#.to_string(),
            r#"{"engine":"noise-tcp","unknown":1}"#.to_string(),
        ] {
            let (code, _) = call(None, "POST", "/v1/setup/plan", Some(TOKEN), &body).await;
            assert_eq!(code, 422, "{body}");
        }
    }

    async fn get_json(ctx: &Ctx, path: &str) -> (u16, Value) {
        let head = format!("GET {path} HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\r\n");
        route(&head, b"", ctx).await
    }

    #[tokio::test]
    async fn operations_routes_need_the_token_and_the_state_directory() {
        let dir = std::env::temp_dir().join(format!("baft-agent-ops-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ctx = Ctx::new(sample(), TOKEN.into(), None);
        ctx.state_dir = Some(dir.clone());
        let started =
            crate::operations::begin(&dir, "tunnel.lifecycle", Some("edge"), None, 5).unwrap();
        crate::operations::finish(
            &dir,
            &started.operation.id,
            crate::operations::State::Succeeded,
            Some(json!({"result": "started"})),
            None,
            6,
        );
        let (code, body) = get_json(&ctx, "/v1/operations").await;
        assert_eq!(code, 200);
        assert_eq!(body["operations"][0]["state"], "succeeded");
        let (code, body) =
            get_json(&ctx, &format!("/v1/operations/{}", started.operation.id)).await;
        assert_eq!(code, 200);
        assert_eq!(body["result"]["result"], "started");
        assert_eq!(get_json(&ctx, "/v1/operations/0000ffff").await.0, 404);
        assert_eq!(get_json(&ctx, "/v1/operations/not/an/id").await.0, 404);
        let head = "GET /v1/operations HTTP/1.1\r\nAuthorization: Bearer wrong\r\n\r\n";
        assert_eq!(route(head, b"", &ctx).await.0, 401);
        let head = format!("POST /v1/operations HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\r\n");
        assert_eq!(route(&head, b"{}", &ctx).await.0, 405);
        let mut bare = Ctx::new(sample(), TOKEN.into(), None);
        bare.state_dir = None;
        assert_eq!(get_json(&bare, "/v1/operations").await.0, 404);
        let _ = std::fs::remove_dir_all(dir);
    }

    // ---- operator sessions and roles (ADR-0061) ----

    const PASSWORD: &str = "correct horse battery";

    fn auth_state(tag: &str) -> (PathBuf, Ctx) {
        let dir =
            std::env::temp_dir().join(format!("baft-authz-{tag}-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.clone()));
        (dir, ctx)
    }

    async fn send(ctx: &Ctx, method: &str, target: &str, token: &str, body: &str) -> (u16, Value) {
        let head = format!("{method} {target} HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n");
        route(&head, body.as_bytes(), ctx).await
    }

    async fn login_as(ctx: &Ctx, operator: &str, password: &str) -> (u16, Value) {
        let body = json!({"operator": operator, "password": password}).to_string();
        send(ctx, "POST", "/v1/auth/login", "", &body).await
    }

    fn session_of(body: &Value) -> String {
        body["session"]
            .as_str()
            .expect("a session token")
            .to_owned()
    }

    #[tokio::test]
    async fn operator_sessions_are_limited_by_role_and_audited() {
        use crate::operator_auth::{Role, create_test_account};
        let (dir, ctx) = auth_state("roles");
        for (name, role) in [
            ("owner", Role::Owner),
            ("view", Role::Viewer),
            ("admin", Role::Administrator),
        ] {
            create_test_account(&dir, name, role, PASSWORD).unwrap();
        }

        let (code, body) = login_as(&ctx, "view", PASSWORD).await;
        assert_eq!(code, 200);
        let viewer = session_of(&body);
        assert!(viewer.starts_with("btops_"));
        assert_eq!(body["role"], "viewer");

        // Reads are allowed; management, security and accounts are not.
        assert_eq!(send(&ctx, "GET", "/v1/history", &viewer, "").await.0, 200);
        let (code, body) = send(&ctx, "POST", "/v1/tunnel/lifecycle", &viewer, "{}").await;
        assert_eq!(code, 403);
        assert_eq!(body["required_role"], "administrator");
        assert_eq!(body["role"], "viewer");
        assert_eq!(
            send(&ctx, "POST", "/v1/policy/apply", &viewer, "{}")
                .await
                .0,
            403
        );
        assert_eq!(send(&ctx, "GET", "/v1/operators", &viewer, "").await.0, 403);
        // The refused action did not run: the ledger is still empty.
        assert_eq!(
            crate::operations::list_json(&dir, 10, unix_now()).1["total"],
            0
        );

        // whoami describes the session and never repeats its secret.
        let (code, who) = send(&ctx, "GET", "/v1/auth/whoami", &viewer, "").await;
        assert_eq!(code, 200);
        assert_eq!(who["kind"], "operator_session");
        assert_eq!(who["operator"], "view");
        assert_eq!(who["permissions"], json!(["read"]));
        assert!(!who.to_string().contains(&viewer));

        // An administrator manages tunnels, but not accounts or security settings.
        let admin = session_of(&login_as(&ctx, "admin", PASSWORD).await.1);
        let (code, _) = send(&ctx, "POST", "/v1/tunnel/lifecycle", &admin, "{}").await;
        assert_ne!(code, 403);
        assert_ne!(code, 401);
        assert_eq!(
            send(&ctx, "POST", "/v1/operators", &admin, "{}").await.0,
            403
        );
        assert_eq!(
            send(&ctx, "POST", "/v1/policy/apply", &admin, "{}").await.0,
            403
        );

        // The audit log names the operator and the route, and holds no password or token.
        let log = std::fs::read_to_string(dir.join(AUDIT_FILE)).unwrap();
        assert!(log.contains("\"operator\":\"view\""));
        assert!(log.contains("POST /v1/tunnel/lifecycle"));
        assert!(log.contains("\"denied\""));
        assert!(!log.contains(PASSWORD));
        assert!(!log.contains(&viewer));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn expired_revoked_and_unknown_sessions_are_refused() {
        let (dir, ctx) = auth_state("sessions");
        crate::operator_auth::create_test_account(
            &dir,
            "view",
            crate::operator_auth::Role::Viewer,
            PASSWORD,
        )
        .unwrap();

        // Issued long ago: past its lifetime now.
        let stale = crate::operator_auth::login(&dir, "view", PASSWORD, 1_000).unwrap();
        let (code, body) = send(&ctx, "GET", "/v1/history", &stale.token, "").await;
        assert_eq!(code, 401);
        assert_eq!(body["reason"], "session_expired");

        // Revoked at logout: refused afterwards, and the revocation is audited.
        let issued = session_of(&login_as(&ctx, "view", PASSWORD).await.1);
        assert_eq!(send(&ctx, "GET", "/v1/history", &issued, "").await.0, 200);
        assert_eq!(
            send(&ctx, "POST", "/v1/auth/logout", &issued, "").await.0,
            200
        );
        let (code, body) = send(&ctx, "GET", "/v1/history", &issued, "").await;
        assert_eq!(code, 401);
        assert_eq!(body["reason"], "session_revoked");

        // A well-formed token that was never issued, and plain garbage.
        let forged = format!("btops_{}_{}", "0".repeat(16), "0".repeat(64));
        assert_eq!(send(&ctx, "GET", "/v1/history", &forged, "").await.0, 401);
        assert_eq!(
            send(&ctx, "GET", "/v1/history", "not-a-token", "").await.0,
            401
        );
        let log = std::fs::read_to_string(dir.join(AUDIT_FILE)).unwrap();
        assert!(log.contains("auth.logout"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn renewal_rotates_the_session_secret() {
        let (dir, ctx) = auth_state("renew");
        crate::operator_auth::create_test_account(
            &dir,
            "ops",
            crate::operator_auth::Role::Operator,
            PASSWORD,
        )
        .unwrap();
        let issued = session_of(&login_as(&ctx, "ops", PASSWORD).await.1);
        let (code, body) = send(&ctx, "POST", "/v1/auth/renew", &issued, "").await;
        assert_eq!(code, 200);
        let renewed = session_of(&body);
        assert_ne!(renewed, issued);
        assert_eq!(body["operator"], "ops");
        assert_eq!(send(&ctx, "GET", "/v1/history", &issued, "").await.0, 401);
        assert_eq!(send(&ctx, "GET", "/v1/history", &renewed, "").await.0, 200);
        // The agent token is not a session, so it has nothing to renew or end.
        assert_eq!(send(&ctx, "POST", "/v1/auth/renew", TOKEN, "").await.0, 400);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_role_change_and_a_disable_reach_a_live_session() {
        let (dir, ctx) = auth_state("change");
        for (name, role) in [
            ("root", crate::operator_auth::Role::Owner),
            ("view", crate::operator_auth::Role::Viewer),
        ] {
            crate::operator_auth::create_test_account(&dir, name, role, PASSWORD).unwrap();
        }
        let viewer = session_of(&login_as(&ctx, "view", PASSWORD).await.1);
        assert_eq!(
            send(&ctx, "POST", "/v1/tunnel/lifecycle", &viewer, "{}")
                .await
                .0,
            403
        );
        // The role is read from the account on every request: no re-login needed.
        let change = json!({"operator": "view", "role": "administrator"}).to_string();
        assert_eq!(
            send(&ctx, "POST", "/v1/operators/role", TOKEN, &change)
                .await
                .0,
            200
        );
        assert_ne!(
            send(&ctx, "POST", "/v1/tunnel/lifecycle", &viewer, "{}")
                .await
                .0,
            403
        );
        // Disabling the account ends its sessions at once.
        let disable = json!({"operator": "view", "disabled": true}).to_string();
        assert_eq!(
            send(&ctx, "POST", "/v1/operators/disable", TOKEN, &disable)
                .await
                .0,
            200
        );
        let (code, body) = send(&ctx, "GET", "/v1/history", &viewer, "").await;
        assert_eq!(code, 401);
        assert_eq!(body["reason"], "account_disabled");
        let log = std::fs::read_to_string(dir.join(AUDIT_FILE)).unwrap();
        assert!(log.contains("operator.role") && log.contains("operator.disable"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_agent_token_stays_root_and_login_failures_do_not_leak() {
        let (dir, ctx) = auth_state("root");
        crate::operator_auth::create_test_account(
            &dir,
            "view",
            crate::operator_auth::Role::Viewer,
            PASSWORD,
        )
        .unwrap();
        let (code, who) = send(&ctx, "GET", "/v1/auth/whoami", TOKEN, "").await;
        assert_eq!(code, 200);
        assert_eq!(who["kind"], "agent_token");
        assert_eq!(who["role"], "owner");
        assert_eq!(who["may_approve_privileged"], true);

        // The token keeps full authority, and has no session to end.
        let create =
            json!({"operator": "ops", "role": "operator", "password": PASSWORD}).to_string();
        assert_eq!(
            send(&ctx, "POST", "/v1/operators", TOKEN, &create).await.0,
            201
        );
        assert_eq!(
            send(&ctx, "POST", "/v1/operators", TOKEN, &create).await.0,
            409,
            "a duplicate name is refused"
        );
        assert_eq!(
            send(&ctx, "POST", "/v1/auth/logout", TOKEN, "").await.0,
            400
        );
        // The last owner cannot be demoted.
        let demote = json!({"operator": "ops", "role": "viewer"}).to_string();
        assert_eq!(
            send(&ctx, "POST", "/v1/operators/role", TOKEN, &demote)
                .await
                .0,
            200,
            "ops is not an owner, so this is allowed"
        );

        // One fixed answer for a wrong password and an unknown account.
        let (code, body) = login_as(&ctx, "view", "wrong password 1").await;
        assert_eq!(
            (code, body["error"].clone()),
            (401, json!("invalid credentials"))
        );
        let (code, body) = login_as(&ctx, "nobody", PASSWORD).await;
        assert_eq!(
            (code, body["error"].clone()),
            (401, json!("invalid credentials"))
        );
        let log = std::fs::read_to_string(dir.join(AUDIT_FILE)).unwrap();
        assert!(log.contains("auth.login") && log.contains("rejected"));
        assert!(!log.contains("wrong password 1"));

        // Repeated failures lock the account and say for how long.
        for _ in 0..5 {
            let _ = login_as(&ctx, "view", "wrong password 1").await;
        }
        let (code, body) = login_as(&ctx, "view", "wrong password 1").await;
        assert_eq!(code, 429);
        assert!(body["retry_after_s"].as_u64().unwrap() > 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn operations_accept_filters_and_refuse_a_bad_query() {
        let (dir, ctx) = auth_state("opsquery");
        let started =
            crate::operations::begin(&dir, "tunnel.lifecycle", Some("edge"), None, 5).unwrap();
        crate::operations::finish(
            &dir,
            &started.operation.id,
            crate::operations::State::Succeeded,
            None,
            Some("start"),
            7,
        );
        let (code, body) = send(
            &ctx,
            "GET",
            "/v1/operations?state=succeeded&limit=5",
            TOKEN,
            "",
        )
        .await;
        assert_eq!(code, 200);
        assert_eq!(body["returned"], 1);
        assert_eq!(body["operations"][0]["duration_s"], 2);
        let (code, body) = send(&ctx, "GET", "/v1/operations?state=done", TOKEN, "").await;
        assert_eq!(code, 400);
        assert_eq!(body["error"], "unknown operation state");
        assert_eq!(
            send(&ctx, "GET", "/v1/operations?limit=0", TOKEN, "")
                .await
                .0,
            400
        );
        // A viewer session reads the same ledger through the same contract.
        crate::operator_auth::create_test_account(
            &dir,
            "view",
            crate::operator_auth::Role::Viewer,
            PASSWORD,
        )
        .unwrap();
        let viewer = session_of(&login_as(&ctx, "view", PASSWORD).await.1);
        let (code, body) = send(
            &ctx,
            "GET",
            "/v1/operations?kind=tunnel.lifecycle",
            &viewer,
            "",
        )
        .await;
        assert_eq!(code, 200);
        assert_eq!(body["total"], 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn history_is_bounded_and_reports_real_probes() {
        let ctx = Ctx::new(sample(), TOKEN.into(), None);
        for i in 0..(HISTORY_LEN as u64 + 10) {
            ctx.record(Sample {
                ts: i,
                up: i % 2 == 0,
                rtt_ms: (i % 2 == 0).then_some(1.5),
            });
        }
        let (code, body) = get_json(&ctx, "/v1/history").await;
        assert_eq!(code, 200);
        let samples = body["samples"].as_array().unwrap();
        assert_eq!(samples.len(), HISTORY_LEN);
        assert_eq!(samples[0]["t"], 10, "oldest samples are dropped first");
        let probe = ctx.probe().await;
        assert!(
            !probe.up && probe.rtt_ms.is_none(),
            "nothing listens on port 1"
        );
    }

    #[tokio::test]
    async fn long_history_persists_across_agent_restart() {
        let dir = state_dir("longhist");
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.clone()));
        let now = unix_now();
        ctx.record_long(
            Sample {
                ts: now,
                up: true,
                rtt_ms: Some(2.0),
            },
            Some(crate::observe::TrafficSample {
                t: now,
                pid: u64::from(std::process::id()),
                proc_start: proc_start(std::process::id()),
                from_peer: 10,
                to_peer: 20,
            }),
        );
        ctx.long.lock().unwrap().flush(now);
        let again = Ctx::new(sample(), TOKEN.into(), Some(dir));
        let (code, body) = get_json(&again, "/v1/history").await;
        assert_eq!(code, 200);
        assert_eq!(body["long"]["persisted"], true);
        assert_eq!(
            body["long"]["samples"].as_array().unwrap().len(),
            1,
            "{body}"
        );
        assert_eq!(body["long"]["totals"]["probes"], 1);
        assert!(body["alerts"].as_array().unwrap().is_empty());
    }

    #[test]
    fn fleet_nodes_show_measured_rtt_only_while_the_report_is_live() {
        let ctx = Ctx::new(sample(), TOKEN.into(), None);
        let ekus = [crate::fleet::EKU_FLEET_NODE];
        let peer = crate::fleet::PeerCert {
            node_id: "n1",
            serial: "01",
            ekus: &ekus,
        };
        let body = br#"{"schema":"node.status.v1","seq":1,"version":"0.3.1","instances":[{"name":"t1","tunnel":"connected","integrity":"verified","health":"ok","rtt_ms":12.5,"jitter_ms":2.0}]}"#;
        ctx.fleet
            .lock()
            .unwrap()
            .accept(&peer, body, unix_now())
            .unwrap();
        let v = fleet_nodes(&ctx);
        assert_eq!(
            v["nodes"][0]["instances"][0]["rtt_ms"],
            serde_json::json!(12.5),
            "the measured round-trip time the node reported must reach the operator: {v}"
        );
        assert_eq!(
            v["nodes"][0]["instances"][0]["jitter_ms"],
            serde_json::json!(2.0),
            "the measured jitter the node reported must reach the operator: {v}"
        );
        // The same report an hour later is stale: the measurement must read unknown, never 12.5.
        ctx.fleet
            .lock()
            .unwrap()
            .accept(
                &crate::fleet::PeerCert {
                    node_id: "n2",
                    ..peer
                },
                body,
                unix_now() - 3600,
            )
            .unwrap();
        let v = fleet_nodes(&ctx);
        assert_eq!(v["nodes"][1]["instances"][0]["rtt_ms"], "unknown");
        assert_eq!(v["nodes"][1]["instances"][0]["jitter_ms"], "unknown");
    }

    #[test]
    fn fleet_nodes_are_unknown_when_stale_and_empty_when_none() {
        let ctx = Ctx::new(sample(), TOKEN.into(), None);
        let v = fleet_nodes(&ctx);
        assert_eq!(v["nodes"].as_array().unwrap().len(), 0);
        assert_eq!(v["hub"]["listener"], false);
        let ekus = [crate::fleet::EKU_FLEET_NODE];
        let peer = crate::fleet::PeerCert {
            node_id: "n1",
            serial: "01",
            ekus: &ekus,
        };
        let body = br#"{"schema":"node.status.v1","seq":1,"version":"0.2.2","instances":[{"name":"t1","tunnel":"connected","integrity":"verified","health":"ok"}]}"#;
        ctx.fleet
            .lock()
            .unwrap()
            .accept(&peer, body, unix_now())
            .unwrap();
        let v = fleet_nodes(&ctx);
        assert_eq!(v["nodes"][0]["freshness"], "live");
        assert_eq!(v["nodes"][0]["version"], "0.2.2");
        assert_eq!(v["nodes"][0]["instances"][0]["integrity"], "verified");
        // an old report: every measured field becomes unknown
        ctx.fleet
            .lock()
            .unwrap()
            .accept(
                &crate::fleet::PeerCert {
                    node_id: "n2",
                    ..peer
                },
                body,
                unix_now() - 3600,
            )
            .unwrap();
        let v = fleet_nodes(&ctx);
        let n2 = v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["node_id"] == "n2")
            .unwrap();
        assert_eq!(n2["freshness"], "stale");
        assert!(n2["version"].is_null());
        assert_eq!(n2["update"], "unknown");
        assert_eq!(n2["instances"][0]["tunnel"], "unknown");
        assert_eq!(n2["instances"][0]["health"], "unknown");
    }

    #[test]
    fn release_tags_are_canonicalized_before_use() {
        assert_eq!(canonical_release_tag("v1.2.3").as_deref(), Some("v1.2.3"));
        assert_eq!(
            canonical_release_tag("v01.02.003").as_deref(),
            Some("v1.2.3")
        );
        assert_eq!(canonical_release_tag("v+1.2.3").as_deref(), Some("v1.2.3"));
        assert_eq!(canonical_release_tag("1.2.3"), None);
        assert_eq!(canonical_release_tag("vv1.2.3"), None);
        assert_eq!(canonical_release_tag("v1.2.3-rc.1"), None);
        assert_eq!(canonical_release_tag("v1.2.3; rm -rf /"), None);
    }

    #[test]
    fn update_state_never_guesses() {
        assert_eq!(update_state("0.2.2", None), "unchecked");
        assert_eq!(update_state("0.2.2", Some("junk")), "unchecked");
        assert_eq!(update_state("0.2.2", Some("v0.3.0-rc.1")), "unchecked");
        assert_eq!(update_state("0.1.0", Some("v0.2.1")), "unknown_installed");
        assert_eq!(update_state("0.2.2", Some("v0.2.2")), "current");
        assert_eq!(update_state("0.2.3", Some("v0.2.2")), "current");
        assert_eq!(update_state("0.2.2", Some("v0.2.10")), "update_available");
        assert_eq!(update_state("0.2.2", Some("v1.0.0")), "update_available");
        assert_eq!(
            update_state("0.3.0-rc.1", Some("v0.3.0")),
            "unknown_installed"
        );
    }

    #[tokio::test]
    async fn update_endpoint_reads_only_the_recorded_file() {
        let dir = state_dir("update");
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.clone()));
        let (code, body) = get_json(&ctx, "/v1/update").await;
        assert_eq!(code, 200);
        assert_eq!(body["state"], "unchecked");
        assert!(body["command"].is_null());
        std::fs::write(
            dir.join(UPDATE_FILE),
            r#"{"latest_tag":"v9.9.9","checked_unix":1700000000}"#,
        )
        .unwrap();
        let (_, body) = get_json(&ctx, "/v1/update").await;
        assert_eq!(body["state"], "update_available", "{body}");
        assert_eq!(body["latest_tag"], "v9.9.9");
        assert!(
            body["command"]
                .as_str()
                .unwrap()
                .contains("/v9.9.9/scripts/quick-install.sh")
        );
        std::fs::write(
            dir.join(UPDATE_FILE),
            r#"{"latest_tag":"v1.0.0; rm -rf /"}"#,
        )
        .unwrap();
        let (_, body) = get_json(&ctx, "/v1/update").await;
        assert_eq!(body["state"], "unchecked");
        assert!(body["latest_tag"].is_null());
    }

    #[tokio::test]
    async fn update_notice_normalizes_the_release_tag_before_the_command() {
        let dir = state_dir("update-tag-normalization");
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.clone()));
        std::fs::write(
            dir.join(UPDATE_FILE),
            r#"{"latest_tag":"v01.02.003","checked_unix":1700000000}"#,
        )
        .unwrap();
        let (_, body) = get_json(&ctx, "/v1/update").await;
        assert_eq!(body["state"], "update_available", "{body}");
        assert_eq!(body["latest_tag"], "v1.2.3", "{body}");
        let command = body["command"].as_str().unwrap();
        assert!(
            command.contains("/v1.2.3/scripts/quick-install.sh"),
            "{body}"
        );
        assert!(!command.contains("01.02.003"), "{body}");
    }

    #[tokio::test]
    async fn host_tunnels_lists_siblings_without_secrets() {
        let root = state_dir("host");
        let cfg = root.join("etc");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(cfg.join("alpha.json"), r#"{"secret":"PRIVATE KEY"}"#).unwrap();
        std::fs::write(cfg.join("beta.json"), "{}").unwrap();
        std::fs::write(cfg.join("not valid.json"), "{}").unwrap();
        std::fs::write(cfg.join("notes.txt"), "x").unwrap();
        let st = root.join("var");
        for (n, l) in [
            ("alpha", "127.0.0.1:18080"),
            ("beta", "127.0.0.1:18081"),
            ("gamma", "8.8.8.8:1"),
        ] {
            publish_agent_address(&st.join(n), n, l.parse().unwrap());
        }
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(st.join("alpha")))
            .with_unit(Some("alpha".into()), None)
            .with_units(
                Arc::new(AgentFake {
                    st: std::sync::Mutex::new(crate::apply::UnitState::default()),
                    log: std::sync::Mutex::new(vec![]),
                }),
                cfg,
            );
        let (code, body) = get_json(&ctx, "/v1/host/tunnels").await;
        assert_eq!(code, 200, "{body}");
        let t = body["tunnels"].as_array().unwrap();
        let names: Vec<_> = t.iter().map(|x| x["instance"].as_str().unwrap()).collect();
        assert_eq!(names, ["alpha", "beta", "gamma"]);
        assert_eq!(t[0]["current"], true);
        assert_eq!(t[1]["agent_listen"], "127.0.0.1:18081");
        assert!(
            t[2]["agent_listen"].is_null(),
            "non-loopback address must not be listed"
        );
        assert_eq!(t[2]["configured"], false);
        let text = body.to_string();
        assert!(!text.contains("PRIVATE KEY") && !text.contains(TOKEN));
        let (code, _) = route("GET /v1/host/tunnels HTTP/1.1\r\n\r\n", b"", &ctx).await;
        assert_eq!(code, 401);
    }

    #[tokio::test]
    async fn support_bundle_is_authenticated_and_holds_no_secret() {
        let dir = state_dir("support");
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir));
        let (code, _) = route("GET /v1/support HTTP/1.1\r\n\r\n", b"", &ctx).await;
        assert_eq!(code, 401);
        let (code, body) = get_json(&ctx, "/v1/support").await;
        assert_eq!(code, 200, "{body}");
        assert_eq!(body["bundle_version"], 1);
        for key in [
            "status", "security", "traffic", "history", "audit", "engines",
        ] {
            assert!(body.get(key).is_some(), "missing {key}");
        }
        let text = body.to_string();
        assert!(!text.contains(TOKEN), "agent token leaked");
        assert!(!text.contains("PRIVATE KEY"), "key material leaked");
    }

    #[tokio::test]
    async fn security_audit_and_engines_endpoints() {
        let dir = state_dir("dash");
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.clone()));
        let (code, body) = get_json(&ctx, "/v1/security").await;
        assert_eq!(code, 200);
        assert_eq!(body["tls"], true, "sample() is a tcp-tls config");
        assert!(
            body["crl_seconds_remaining"].is_null(),
            "unreadable CRL is null, not invented"
        );
        assert_eq!(body["crl_state"], "unknown");
        assert!(
            body["certificate_seconds_remaining"].is_null(),
            "unreadable certificate is null, not invented"
        );
        assert_eq!(body["certificate_state"], "unknown");
        let (_, st) = get_json(&ctx, "/v1/status").await;
        assert_eq!(st["warnings"][0]["id"], "crl", "{st}");
        assert_eq!(st["warnings"][0]["state"], "unknown");
        assert!(
            st["warnings"][0]["next"]
                .as_str()
                .unwrap()
                .contains("renew-crl")
        );
        audit(
            &dir,
            &ctx,
            AuditEvent {
                action: "put_desired",
                result: "accepted",
                resource: "desired_state".into(),
                node: None,
                instance: None,
                sha256: "abc",
                detail: "",
                receipt_id: None,
            },
        )
        .unwrap();
        let (_, body) = get_json(&ctx, "/v1/audit").await;
        assert_eq!(body["entries"].as_array().unwrap().len(), 1);
        let (_, body) = get_json(&ctx, "/v1/engines").await;
        assert_eq!(body["engines"].as_array().unwrap().len(), 3);
        let bare = Ctx::new(sample(), TOKEN.into(), None);
        assert_eq!(get_json(&bare, "/v1/audit").await.0, 404);
        let unauth = route("GET /v1/history HTTP/1.1\r\n\r\n", b"", &bare).await;
        assert_eq!(unauth.0, 401);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A CRL the carriers will not load is not a quiet `unknown`: they build their verifier from that
    /// file, so every new connection is refused until it is fixed. Both read surfaces must say so and
    /// name the cause — the duplicate-issuer bundle the loader now refuses is the case that made the
    /// old "the CRL lifetime could not be read / renew it" text actively misleading, because renewing
    /// reproduces the same bundle.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn an_unusable_crl_is_reported_with_its_reason_not_a_bare_unknown() {
        let dir = state_dir("crl-reason");
        let ca_dir = dir.join("pair-ca");
        crate::pair_ca::create(
            &ca_dir,
            "baft crl-reason CA",
            &[
                crate::pair_ca::Member {
                    node_id: "node-a".into(),
                    san: "DNS:node-a.test".into(),
                },
                crate::pair_ca::Member {
                    node_id: "node-b".into(),
                    san: "DNS:node-b.test".into(),
                },
            ],
        )
        .unwrap();
        let crl = ca_dir.join("ca.crl");
        let cert = ca_dir.join("ca.crt");
        let config = || {
            serde_json::from_value::<RuntimeConfig>(json!({
                "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
                "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
                "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem",
                "cert": cert, "crl": crl
            }))
            .unwrap()
        };

        // Control: the same paths with a readable list report a state and no reason at all.
        let readable = security(&config());
        assert_eq!(readable["crl_state"], "ok", "{readable}");
        assert!(readable["crl_error"].is_null(), "{readable}");
        assert!(readable["crl_next"].is_null(), "{readable}");
        assert_eq!(
            status_warnings(&config()).as_array().unwrap().len(),
            0,
            "a readable CRL and a valid certificate must not raise a warning"
        );

        // The shape the loader refuses: two lists from one issuer, concatenated.
        let one = std::fs::read_to_string(&crl).unwrap();
        std::fs::write(&crl, format!("{one}{one}")).unwrap();

        let body = security(&config());
        assert_eq!(body["crl_state"], "unknown", "{body}");
        assert!(body["crl_seconds_remaining"].is_null(), "{body}");
        let reason = body["crl_error"]
            .as_str()
            .unwrap_or_else(|| panic!("a refused CRL must publish its reason, got {body}"));
        assert!(
            reason.contains("two CRLs from the same issuer"),
            "the reason must name the cause: {reason}"
        );
        assert!(
            body["crl_next"]
                .as_str()
                .unwrap_or("")
                .contains("one list per issuer"),
            "the remedy must fit a bundle, not a renewal: {body}"
        );

        let warnings = status_warnings(&config());
        let first = &warnings[0];
        assert_eq!(first["id"], "crl", "{warnings}");
        assert_eq!(first["state"], "unknown", "{warnings}");
        assert_eq!(
            first["severity"], "error",
            "a node that refuses every connection cannot report this as a warning: {warnings}"
        );
        let text = first["text"].as_str().unwrap_or("");
        assert!(
            text.contains("refuses every new connection") && text.contains("same issuer"),
            "the warning must say what is happening and why: {text}"
        );
        assert_eq!(
            first["next"].as_str(),
            body["crl_next"].as_str(),
            "the warning and /v1/security must not give different remedies"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The published contract (`contracts/crl_failure_surface.json`) has to describe what the agent
    /// actually emits for a CRL the carriers refuse. The bundle is built here with the product's own
    /// pair CA and every emitted value is checked against the contract; a severity or a next action the
    /// contract does not list is refused, not accepted as a variant.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_refused_crl_matches_the_published_crl_failure_contract() {
        let dir = state_dir("crl-contract");
        let ca_dir = dir.join("pair-ca");
        crate::pair_ca::create(
            &ca_dir,
            "baft crl contract CA",
            &[
                crate::pair_ca::Member {
                    node_id: "node-a".into(),
                    san: "DNS:node-a.test".into(),
                },
                crate::pair_ca::Member {
                    node_id: "node-b".into(),
                    san: "DNS:node-b.test".into(),
                },
            ],
        )
        .unwrap();
        let crl = ca_dir.join("ca.crl");
        let cert = ca_dir.join("ca.crt");
        let config = || {
            serde_json::from_value::<RuntimeConfig>(json!({
                "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
                "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
                "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem",
                "cert": cert, "crl": crl
            }))
            .unwrap()
        };

        // A readable CRL is inside the contract too: a state with no reason and no remedy.
        crate::crl_contract::validate_security(&security(&config()))
            .expect("a loadable CRL must match the contract");
        assert!(status_warnings(&config()).as_array().unwrap().is_empty());

        // The shape the loader refuses: two lists from one issuer, concatenated.
        let one = std::fs::read_to_string(&crl).unwrap();
        std::fs::write(&crl, format!("{one}{one}")).unwrap();

        let body = security(&config());
        crate::crl_contract::validate_security(&body)
            .expect("the refused CRL must match the contract");
        let warnings = status_warnings(&config());
        let first = warnings[0].clone();
        crate::crl_contract::validate_warning(&first)
            .expect("the CRL warning must match the contract");
        assert!(
            first["text"]
                .as_str()
                .unwrap()
                .contains(body["crl_error"].as_str().unwrap()),
            "the contract's text template must carry the agent's own reason: {first}"
        );
        for warning in warnings.as_array().unwrap() {
            let severity = warning["severity"].as_str().unwrap();
            assert!(
                crate::crl_contract::panel_visual(severity).is_some(),
                "the panel contract must map every emitted severity, got {severity:?}"
            );
        }

        // Drift is rejected rather than described: an unpublished severity, an unpublished next
        // action, and a published severity on the wrong state all fail the validator.
        let mut drifted = first.clone();
        drifted["severity"] = json!("fatal");
        assert!(
            crate::crl_contract::validate_warning(&drifted).is_err(),
            "an unpublished severity must fail the contract check"
        );
        drifted["severity"] = json!("error");
        drifted["next"] = json!("restart the tunnel service");
        assert!(
            crate::crl_contract::validate_warning(&drifted).is_err(),
            "a next action the contract does not publish must fail the contract check"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The admin panel shows a CRL the carriers refuse with the agent's own words: `crl_error` and
    /// `crl_next`, plus the `error`-severity warning the agent publishes. The browser check
    /// (`scripts/panel-qa/crl-refused.js`) renders the real panel against this fixture, so the fixture
    /// must be exactly what the agent produces for a genuinely refused bundle. This test builds that
    /// bundle again and fails when the two drift apart.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_panel_crl_fixture_is_what_the_agent_publishes_for_a_refused_bundle() {
        let dir = state_dir("crl-panel-fixture");
        let ca_dir = dir.join("pair-ca");
        crate::pair_ca::create(
            &ca_dir,
            "baft panel crl CA",
            &[
                crate::pair_ca::Member {
                    node_id: "node-a".into(),
                    san: "DNS:node-a.test".into(),
                },
                crate::pair_ca::Member {
                    node_id: "node-b".into(),
                    san: "DNS:node-b.test".into(),
                },
            ],
        )
        .unwrap();
        let crl = ca_dir.join("ca.crl");
        let cert = ca_dir.join("ca.crt");
        let config = || {
            serde_json::from_value::<RuntimeConfig>(json!({
                "mode": "forward", "listen": "127.0.0.1:1", "remote": "192.0.2.1:8443",
                "server_name": "x", "local_id": "a", "peer_id": "b", "tunnel_id": "t",
                "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem",
                "cert": cert, "crl": crl
            }))
            .unwrap()
        };
        // The fixture is host-independent: the CA lives in a fresh temporary directory per run.
        let scrub = |text: &str| text.replace(&ca_dir.to_string_lossy().to_string(), "<ca>");

        let readable = security(&config());
        assert!(status_warnings(&config()).as_array().unwrap().is_empty());

        let one = std::fs::read_to_string(&crl).unwrap();
        std::fs::write(&crl, format!("{one}{one}")).unwrap();
        let refused = security(&config());
        let warning = status_warnings(&config())[0].clone();

        let built = json!({
            "readable": {
                "crl_state": readable["crl_state"],
                "crl_error": readable["crl_error"],
                "crl_next": readable["crl_next"],
            },
            "refused": {
                "crl_state": refused["crl_state"],
                "crl_error": scrub(refused["crl_error"].as_str().expect("a refused CRL must publish its reason")),
                "crl_next": refused["crl_next"],
                "warning": {
                    "id": warning["id"],
                    "state": warning["state"],
                    "severity": warning["severity"],
                    "seconds_remaining": warning["seconds_remaining"],
                    "text": scrub(warning["text"].as_str().unwrap()),
                    "next": warning["next"],
                },
            },
        });
        let fixture: Value = serde_json::from_str(
            &std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/scripts/panel-qa/fixtures/crl-refused.json"
            ))
            .expect("the panel's CRL fixture must exist"),
        )
        .unwrap();
        for section in ["readable", "refused"] {
            for field in ["crl_state", "crl_error", "crl_next"] {
                assert_eq!(
                    built[section][field], fixture[section][field],
                    "scripts/panel-qa/fixtures/crl-refused.json {section}.{field} is not what the agent publishes"
                );
            }
        }
        for field in [
            "id",
            "state",
            "severity",
            "seconds_remaining",
            "text",
            "next",
        ] {
            assert_eq!(
                built["refused"]["warning"][field], fixture["refused"]["warning"][field],
                "the panel fixture's refused warning {field} drifted from /v1/status"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn baft_guided_setup_catalog_requires_a_verified_engine_store() {
        let missing = state_dir("missing-baft-store");
        let catalog = engines_with_store(&missing);
        assert_eq!(catalog["engines"][2]["id"], "baft");
        assert_eq!(catalog["engines"][2]["guided_setup"]["available"], false);
        assert!(
            catalog["engines"][2]["guided_setup"]["reason"]
                .as_str()
                .unwrap()
                .contains("engine store")
        );
        std::fs::remove_dir_all(&missing).unwrap();
    }

    #[test]
    fn wizard_strings_for_baft_and_reverse_exist_in_both_languages_and_never_claim_ready() {
        let i18n = include_str!("../panel/i18n.js");
        let (fa, en) = i18n.split_once("    en: {").expect("two language blocks");
        for key in [
            "role.rev.serve",
            "role.rev.forward",
            "srv.rev.serve",
            "srv.rev.serve.d",
            "srv.rev.forward",
            "srv.rev.forward.d",
            "f.port.ingress",
            "pv.ingress",
            "meth.baft",
            "meth.baft.limits",
            "meth.rev.note",
        ] {
            let needle = format!("'{key}':");
            assert!(fa.contains(&needle), "fa missing {key}");
            assert!(en.contains(&needle), "en missing {key}");
        }
        let pages = include_str!("../panel/pages.js");
        assert!(!pages.contains("meth.ready"));
        assert!(en.contains(
            "'meth.rev.note': 'Reverse is a Preview for tcp-tls only (ADR-0037); it is not Stable.'"
        ));
    }

    #[test]
    fn lifecycle_and_next_action_strings_exist_in_both_languages() {
        let i18n = include_str!("../panel/i18n.js");
        let (fa, en) = i18n.split_once("    en: {").expect("two language blocks");
        for key in [
            "life.state",
            "life.boot",
            "life.boot.on",
            "life.boot.off",
            "life.act.start",
            "life.act.stop",
            "life.act.restart",
            "life.confirm.start",
            "life.confirm.stop",
            "life.confirm.restart",
            "life.rolled",
            "life.noinstance",
            "diag.col.next",
            "diag.next",
            "diag.next.start",
            "verify.title",
            "verify.run",
            "verify.pass",
            "verify.pass.prefix",
            "verify.pass.bytes",
            "verify.pass.duration",
            "verify.reason.unsupported_protocol",
            "verify.reason.request_interrupted",
            "verify.reason.audit_failed",
            "diag.next.integrity_pass",
            "diag.next.integrity_fail",
            "diag.next.integrity_unknown",
            "verify.reason.control_unavailable",
            "verify.fail",
            "verify.last",
            "verify.result.pass",
            "verify.result.fail",
            "verify.result.unknown",
        ] {
            let needle = format!("'{key}':");
            assert!(fa.contains(&needle), "fa missing {key}");
            assert!(en.contains(&needle), "en missing {key}");
        }
        let pages = include_str!("../panel/pages.js");
        assert!(pages.contains("'/v1/verify'"));
        assert!(pages.contains("verify.title"));
        assert!(pages.contains("'/v1/tunnel/lifecycle'"));
        assert!(pages.contains("U.confirm(t('life.act.' + action), t('life.confirm.' + action)"));
        assert!(!pages.contains("window.confirm"));
    }

    #[test]
    fn stale_in_progress_integrity_receipts_become_unknown_without_restarting_probe() {
        let mut store = json!({
            "version": 1,
            "entries": [
                {"key":"old-key-0001","state":"in_progress","created_unix":100,"response":null},
                {"key":"new-key-0001","state":"in_progress","created_unix":195,"response":null},
                {"key":"done-key-0001","state":"completed","created_unix":50,"response":{"result":"pass"}}
            ]
        });
        assert!(expire_stale_integrity_receipts(&mut store, 200));
        assert_eq!(store["entries"][0]["state"], "completed");
        assert_eq!(store["entries"][0]["response"]["result"], "unknown");
        assert_eq!(
            store["entries"][0]["response"]["reason"],
            "request_interrupted"
        );
        assert_eq!(store["entries"][0]["http_status"], 200);
        assert_eq!(store["entries"][1]["state"], "in_progress");
        assert_eq!(store["entries"][2]["response"]["result"], "pass");
        assert!(!expire_stale_integrity_receipts(&mut store, 200));
    }

    #[test]
    fn integrity_tier_passes_only_for_a_recent_probe_and_preserves_history_when_stale() {
        let recent = json!({
            "result": "pass",
            "reason": "sha256_verified",
            "timestamp": 950,
            "source": "in_product_probe"
        });
        let fresh = integrity_tier(Some(recent.clone()), 1_000);
        assert_eq!(fresh["result"], "pass");
        assert_eq!(fresh["source"], "in_product_probe");
        assert_eq!(fresh["age_s"], 50);
        assert_eq!(fresh["freshness_s"], DATA_WINDOW_S);
        assert_eq!(fresh["last_probe"]["result"], "pass");

        let stale = integrity_tier(Some(recent), 1_011);
        assert_eq!(stale["result"], "unknown");
        assert_eq!(stale["reason"], "stale_probe");
        assert_eq!(stale["source"], Value::Null);
        assert_eq!(stale["last_probe"]["result"], "pass");

        let failed = integrity_tier(
            Some(json!({"result":"fail","reason":"integrity_mismatch","timestamp":999})),
            1_000,
        );
        assert_eq!(failed["result"], "fail");
        let missing = integrity_tier(None, 1_000);
        assert_eq!(missing["result"], "unknown");
        assert_eq!(missing["reason"], INTEGRITY_UNKNOWN);
    }

    #[tokio::test]
    async fn integrity_verify_route_is_authenticated_idempotent_and_audits_unknown_without_a_control_socket()
     {
        let dir = state_dir("verify");
        let runtime = dir.join("runtime");
        std::fs::create_dir(&runtime).unwrap();
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.clone()))
            .with_unit(Some("verify-node".into()), Some(runtime));
        let request_body = json!({"idempotency_key":"verify-test-0001"}).to_string();
        let (status, response) = route(&post("/v1/verify"), request_body.as_bytes(), &ctx).await;
        assert_eq!(status, 200);
        assert_eq!(response["result"], "unknown");
        assert_eq!(response["reason"], "control_unavailable");
        assert_eq!(response["bytes"], 0);
        assert_eq!(response["sha256_match"], false);
        assert_eq!(response["peer_id"], sample().ids().1);
        assert_eq!(response["tunnel_id"], sample().ids().2);
        assert_eq!(response["direction"], sample().direction_name());

        let audit_path = dir.join(AUDIT_FILE);
        let lines = std::fs::read_to_string(&audit_path).unwrap();
        let event: Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
        assert_eq!(event["action"], "integrity_probe");
        assert_eq!(event["result"], "unknown");
        assert_eq!(event["detail"], "control_unavailable");
        assert_eq!(
            event["resource"],
            "integrity_probe/tunnel/t/peer/b/direction/direct"
        );
        assert!(
            event["sha256"]
                .as_str()
                .is_some_and(|hash| hash.len() == 64)
        );
        assert!(event["receipt_id"].as_str().is_some());
        assert!(response.get("sha256").is_none());

        let (replay_status, replay) =
            route(&post("/v1/verify"), request_body.as_bytes(), &ctx).await;
        assert_eq!(replay_status, 200);
        assert_eq!(replay["result"], "unknown");
        assert_eq!(replay["replayed"], true);
        let lines_after_replay = std::fs::read_to_string(&audit_path).unwrap();
        assert_eq!(lines_after_replay.lines().count(), 1);
        assert!(!lines_after_replay.contains(TOKEN));

        let no_runtime_dir = state_dir("verify-no-runtime");
        let no_runtime = Ctx::new(sample(), TOKEN.into(), Some(no_runtime_dir.clone()))
            .with_unit(Some("verify-node".into()), None);
        let no_runtime_body = json!({"idempotency_key":"verify-no-run-0001"}).to_string();
        let (status, response) =
            route(&post("/v1/verify"), no_runtime_body.as_bytes(), &no_runtime).await;
        assert_eq!(status, 200);
        assert_eq!(response["result"], "unknown");
        assert_eq!(response["reason"], "control_unavailable");
        let event: Value = serde_json::from_str(
            std::fs::read_to_string(no_runtime_dir.join(AUDIT_FILE))
                .unwrap()
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(event["action"], "integrity_probe");
        assert_eq!(event["result"], "unknown");
        let _ = std::fs::remove_dir_all(&no_runtime_dir);

        let bare = Ctx::new(sample(), TOKEN.into(), None);
        assert_eq!(
            route("POST /v1/verify HTTP/1.1\r\n\r\n", b"", &bare)
                .await
                .0,
            401
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn latest_probe_audit_is_exposed_as_historical_evidence() {
        let dir = state_dir("last-probe");
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.clone()));
        audit(
            &dir,
            &ctx,
            AuditEvent {
                action: "integrity_probe",
                result: "pass",
                resource: "tunnel/demo".into(),
                node: None,
                instance: None,
                sha256: "test-digest",
                detail: "sha256_verified",
                receipt_id: None,
            },
        )
        .unwrap();
        let last = last_integrity_probe(&ctx).unwrap();
        assert_eq!(last["result"], "pass");
        assert_eq!(last["source"], "in_product_probe");
        assert!(last["timestamp"].as_u64().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn latest_probe_wins_when_audit_events_share_the_same_second() {
        let dir = state_dir("same-second-probe");
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.clone()));
        let event = |result: &str, detail: &str| {
            json!({
                "ts": 1_800_000_000_u64,
                "action": "integrity_probe",
                "result": result,
                "detail": detail,
            })
            .to_string()
        };
        std::fs::write(
            dir.join(AUDIT_FILE),
            format!(
                "{}\n{}\n",
                event("pass", "sha256_verified"),
                event("unknown", "rate_limited")
            ),
        )
        .unwrap();
        let last = last_integrity_probe(&ctx).unwrap();
        assert_eq!(last["timestamp"], 1_800_000_000_u64);
        assert_eq!(last["result"], "unknown");
        assert_eq!(last["reason"], "rate_limited");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn audit_log_rotates_and_the_endpoint_reads_only_a_bounded_tail() {
        let dir = state_dir("auditrot");
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.clone()));
        let ev = |detail: &'static str| AuditEvent {
            action: "put_desired",
            result: "accepted",
            resource: "desired_state".into(),
            node: None,
            instance: None,
            sha256: "abc",
            detail,
            receipt_id: None,
        };
        // Pre-fill past the cap with valid lines, then one more append must rotate.
        let big = "{\"audit_version\":2,\"detail\":\"old\"}\n";
        let n = (AUDIT_MAX_BYTES as usize / big.len()) + 1;
        std::fs::write(dir.join(AUDIT_FILE), big.repeat(n)).unwrap();
        audit(&dir, &ctx, ev("new")).unwrap();
        assert!(dir.join(AUDIT_ROTATED).exists(), "rotated generation kept");
        let live = std::fs::metadata(dir.join(AUDIT_FILE)).unwrap();
        assert!(live.len() < 4096, "live file restarted small");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(live.permissions().mode() & 0o777, 0o600);
        // The endpoint returns the newest 100 (old tail + the new line), never the whole file.
        let (code, body) = get_json(&ctx, "/v1/audit").await;
        assert_eq!(code, 200);
        let entries = body["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 100);
        assert_eq!(entries.last().unwrap()["detail"], "new");
        // A cut first line in the tail is dropped, not misparsed.
        let tail = audit_tail(&dir.join(AUDIT_ROTATED));
        assert!(tail.len() as u64 <= AUDIT_TAIL_BYTES);
        assert!(
            tail.lines()
                .all(|l| serde_json::from_str::<Value>(l).is_ok())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn serve_config() -> RuntimeConfig {
        serde_json::from_value(json!({
            "mode": "serve", "listen": "127.0.0.1:1", "target": "127.0.0.1:2",
            "local_id": "abroad", "peer_id": "iran", "tunnel_id": "t",
            "direction": "direct", "peer_fingerprint": "00", "key": "/secret/key.pem"
        }))
        .unwrap()
    }

    async fn post_json(ctx: &Ctx, path: &str) -> (u16, Value) {
        let head = format!("POST {path} HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\r\n");
        route(&head, b"", ctx).await
    }

    #[tokio::test]
    async fn diagnostics_status_and_traffic_report_each_tier_from_unit_evidence() {
        use crate::observe::TrafficSample;
        let state = state_dir("diag-state");
        let run = state_dir("diag-run");
        let me = std::process::id();
        let now = unix_now();
        std::fs::write(
            run.join("session.json"),
            json!({"state": "authorized", "authorized_sessions": 1, "peer_id": "iran",
                   "direction": "direct", "pid": me, "proc_start": proc_start(me),
                   "since_unix": now - 30})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            run.join("counters.json"),
            json!({"counters_version": 1, "pid": me, "proc_start": proc_start(me),
                   "started_unix": now - 60, "sampled_unix": now,
                   "bytes_from_peer": 100, "bytes_to_peer": 50, "streams_total": 1, "sessions_total": 1})
            .to_string(),
        )
        .unwrap();
        let fake_units = Arc::new(AgentFake {
            st: std::sync::Mutex::new(crate::apply::UnitState {
                active: "unknown".into(),
                sub: "unknown".into(),
                result: "unknown".into(),
                main_pid: me,
                enabled: "unknown".into(),
                ..Default::default()
            }),
            log: std::sync::Mutex::new(vec![]),
        });
        let ctx = Ctx::new(serve_config(), TOKEN.into(), Some(state.clone()))
            .with_unit(Some("diag".into()), Some(run.clone()))
            .with_units(fake_units, state.clone());
        for (t, a, b) in [(now - 10, 0, 0), (now - 5, 100, 50)] {
            ctx.record_traffic(TrafficSample {
                t,
                pid: u64::from(me),
                proc_start: proc_start(me),
                from_peer: a,
                to_peer: b,
            });
        }

        let (code, d) = post_json(&ctx, "/v1/diagnostics").await;
        assert_eq!(code, 200);
        let results: Vec<(&str, &str)> = d["tiers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| (t["id"].as_str().unwrap(), t["result"].as_str().unwrap()))
            .collect();
        assert_eq!(
            results,
            [
                ("tcp_reachability", "pass"),
                ("secure_channel", "pass"),
                ("identity", "pass"),
                ("authorization", "pass"),
                ("session", "pass"),
                ("data_path", "pass"),
                ("integrity", "unknown"),
            ]
        );
        assert_eq!(d["highest_passed_tier"], "data_path");
        assert_eq!(d["verified"], true);
        for tier in d["tiers"].as_array().unwrap() {
            assert!(
                tier["code"]
                    .as_str()
                    .is_some_and(|code| code.starts_with("diag.")),
                "{tier}"
            );
            assert!(tier["params"].is_object(), "{tier}");
        }
        assert_eq!(d["tiers"][4]["code"], "diag.session.pass");
        assert_eq!(d["tiers"][4]["params"]["peer_id"], "iran");
        assert_eq!(d["next_action"]["code"], "diag.next.check"); // The test unit has no readable systemd state; never hide that Unknown.
        assert_eq!(
            get_json(&ctx, "/v1/diagnostics").await.1["at_unix"],
            d["at_unix"]
        );
        let audit = std::fs::read_to_string(state.join(AUDIT_FILE)).unwrap();
        let line: Value = serde_json::from_str(audit.lines().last().unwrap()).unwrap();
        assert_eq!(line["action"], "diagnostics");
        assert_eq!(line["actor"]["kind"], "api_token");
        assert_eq!(line["target"]["node"], "abroad");
        assert_eq!(line["resource"], "diagnostics");
        assert!(
            !audit.contains(TOKEN),
            "the token never reaches the audit log"
        );

        let (_, st) = get_json(&ctx, "/v1/status").await;
        assert_eq!(st["tunnel"]["state"], "carrying_traffic");
        assert_eq!(
            st["tunnel"]["tiers"]["authorized_session"]["peer_id"],
            "iran"
        );
        assert_eq!(st["tunnel"]["tiers"]["integrity"]["result"], "unknown");
        assert_eq!(st["tunnel"]["last_verified_unix"], d["verified_unix"]);
        let (_, tr) = get_json(&ctx, "/v1/traffic").await;
        assert_eq!(tr["available"], true);
        assert_eq!(tr["units"], "bytes");
        assert_eq!(tr["rate"]["from_peer_bps"], 20.0);
        assert_eq!(tr["fresh"], true);

        // The session ends and the peer is then refused at the identity stage.
        std::fs::remove_file(run.join("session.json")).unwrap();
        std::fs::write(
            run.join("last_failure.json"),
            json!({"stage": "identity", "at_unix": now, "pid": me}).to_string(),
        )
        .unwrap();
        let (_, d) = post_json(&ctx, "/v1/diagnostics").await;
        let r: Vec<&str> = d["tiers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["result"].as_str().unwrap())
            .collect();
        assert_eq!(
            r,
            [
                "pass", "pass", "fail", "unknown", "fail", "unknown", "unknown"
            ]
        );
        assert_eq!(d["highest_passed_tier"], "secure_channel");
        assert_eq!(d["tiers"][2]["code"], "diag.identity.fail");
        assert_eq!(d["tiers"][2]["next_code"], "diag.next.identity.fail");
        assert_eq!(d["next_action"]["code"], "diag.next.check"); // Unit state is Unknown, so the unit-level action takes precedence.
        // An anonymous handshake failure on the listening node is not blamed on the peer.
        std::fs::write(
            run.join("last_failure.json"),
            json!({"stage": "secure_channel", "at_unix": now, "pid": me}).to_string(),
        )
        .unwrap();
        let (_, d2) = post_json(&ctx, "/v1/diagnostics").await;
        assert_eq!(d2["tiers"][0]["result"], "not_applicable");
        assert_eq!(d2["tiers"][1]["result"], "unknown");
        assert_eq!(d["verified"], false);
        assert!(
            d["verified_unix"].is_u64(),
            "the last verified time is kept"
        );
        let (_, st) = get_json(&ctx, "/v1/status").await;
        assert_eq!(st["tunnel"]["state"], "running_no_session");
        assert_eq!(st["tunnel"]["last_failure"]["stage"], "secure_channel");
        std::fs::remove_dir_all(&state).unwrap();
        std::fs::remove_dir_all(&run).unwrap();
    }

    #[tokio::test]
    async fn without_unit_evidence_status_and_traffic_stay_unknown() {
        let ctx = Ctx::new(serve_config(), TOKEN.into(), None);
        let (_, st) = get_json(&ctx, "/v1/status").await;
        assert_eq!(st["tunnel"]["state"], "unknown");
        assert_eq!(
            st["tunnel"]["tiers"]["authorized_session"]["result"],
            "unknown"
        );
        let (_, tr) = get_json(&ctx, "/v1/traffic").await;
        assert_eq!(tr["available"], false);
        assert_eq!(get_json(&ctx, "/v1/diagnostics").await.0, 404);
        let (_, d) = post_json(&ctx, "/v1/diagnostics").await;
        assert_eq!(d["tiers"][0]["result"], "not_applicable");
        assert_eq!(d["tiers"][4]["result"], "unknown");
        assert_eq!(d["verified"], false);
    }

    #[tokio::test]
    async fn an_explicitly_inactive_unit_is_not_running_because_a_port_answers() {
        let state = state_dir("status-inactive");
        let run = state_dir("status-inactive-run");
        let fake_units = Arc::new(AgentFake {
            st: std::sync::Mutex::new(crate::apply::UnitState {
                active: "inactive".into(),
                sub: "dead".into(),
                ..Default::default()
            }),
            log: std::sync::Mutex::new(vec![]),
        });
        let ctx = Ctx::new(serve_config(), TOKEN.into(), Some(state.clone()))
            .with_unit(Some("edge".into()), Some(run.clone()))
            .with_units(fake_units, state.clone());
        let (unit, pid) = unit_view(&ctx).await;
        assert_eq!(unit["result"], "inactive", "{unit}");
        let tunnel = tunnel_status(&ctx, &serve_config(), true, &unit, pid).await;
        assert_eq!(
            tunnel["state"], "down",
            "an inactive unit must not be called running just because the port answers: {tunnel}"
        );
        assert_eq!(tunnel["tiers"]["unit"]["result"], "inactive");
        assert_eq!(tunnel["tiers"]["listener"]["result"], "pass");
        std::fs::remove_dir_all(&state).unwrap();
        std::fs::remove_dir_all(&run).unwrap();
    }

    #[tokio::test]
    async fn diagnostics_do_not_call_an_inactive_unit_running_from_live_counters() {
        let state = state_dir("diag-inactive");
        let run = state_dir("diag-inactive-run");
        let me = std::process::id();
        std::fs::write(
            run.join("counters.json"),
            json!({"counters_version": 1, "pid": me, "proc_start": proc_start(me),
                   "started_unix": unix_now(),
                   "sampled_unix": unix_now(), "bytes_from_peer": 0, "bytes_to_peer": 0,
                   "streams_total": 0, "sessions_total": 0})
            .to_string(),
        )
        .unwrap();
        let fake_units = Arc::new(AgentFake {
            st: std::sync::Mutex::new(crate::apply::UnitState {
                active: "inactive".into(),
                sub: "dead".into(),
                ..Default::default()
            }),
            log: std::sync::Mutex::new(vec![]),
        });
        let ctx = Ctx::new(serve_config(), TOKEN.into(), Some(state.clone()))
            .with_unit(Some("edge".into()), Some(run.clone()))
            .with_units(fake_units, state.clone());
        let report = run_diagnostics(&ctx, &serve_config()).await;
        let session = report["tiers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tier| tier["id"] == "session")
            .expect("session tier");
        assert_eq!(
            session["result"], "unknown",
            "a counters file does not make an inactive unit run: {report}"
        );
        assert!(
            !session["evidence"]
                .as_str()
                .unwrap_or_default()
                .contains("unit runs"),
            "{report}"
        );
        std::fs::remove_dir_all(&state).unwrap();
        std::fs::remove_dir_all(&run).unwrap();
    }

    #[test]
    fn listen_must_be_loopback() {
        assert!(parse_listen("127.0.0.1:9000").is_ok());
        assert!(parse_listen("0.0.0.0:9000").is_err());
        assert!(parse_listen("127.0.0.1:0").is_err());
    }

    #[test]
    fn token_is_private_never_overwritten_and_checked() {
        let dir = state_dir("token");
        let p = dir.join("token");
        write_token(&p).unwrap();
        assert!(write_token(&p).is_err());
        assert_eq!(read_token(&p).unwrap().len(), 64);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_token(&p).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    struct AgentFake {
        st: std::sync::Mutex<crate::apply::UnitState>,
        log: std::sync::Mutex<Vec<String>>,
    }

    impl crate::apply::Units for AgentFake {
        fn request(&self, name: &str, verb: &str) -> Result<(), String> {
            self.log.lock().unwrap().push(format!("{verb} {name}"));
            let mut st = self.st.lock().unwrap();
            if verb == "disable" {
                st.active = "inactive".into();
                st.enabled = "disabled".into();
            }
            Ok(())
        }
        fn state(&self, _: &str) -> crate::apply::UnitState {
            self.st.lock().unwrap().clone()
        }
        fn settle(&self, _: Duration) {}
    }

    /// A `Units` fake that reports exactly one main PID: the process this test says wrote the
    /// runtime records. `observe::read` attributes evidence only to that process.
    /// The kernel start time a writer publishes, so a hand-written record carries a real identity.
    fn proc_start(pid: u32) -> u64 {
        crate::observe::started_ticks(u64::from(pid)).expect("a live process has a start time")
    }

    fn units_with(main_pid: u32, active: &str) -> Arc<dyn crate::apply::Units + Send + Sync> {
        Arc::new(AgentFake {
            st: std::sync::Mutex::new(crate::apply::UnitState {
                active: active.into(),
                sub: active.into(),
                result: active.into(),
                main_pid,
                enabled: "enabled".into(),
                ..Default::default()
            }),
            log: std::sync::Mutex::new(vec![]),
        })
    }

    fn lifecycle_ctx(dir: &Path, instance: Option<&str>, active: &str) -> (Ctx, Arc<AgentFake>) {
        let fake = Arc::new(AgentFake {
            st: std::sync::Mutex::new(crate::apply::UnitState {
                active: active.into(),
                sub: "running".into(),
                enabled: "enabled".into(),
                ..Default::default()
            }),
            log: std::sync::Mutex::new(vec![]),
        });
        let ctx = Ctx::new(sample(), TOKEN.into(), Some(dir.to_path_buf()))
            .with_unit(instance.map(str::to_string), None)
            .with_units(fake.clone(), dir.to_path_buf());
        (ctx, fake)
    }

    fn post(path: &str) -> String {
        format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}")
    }

    #[tokio::test]
    async fn lifecycle_needs_token_instance_confirm_and_a_lifecycle_action() {
        let dir = state_dir("life");
        let (ctx, fake) = lifecycle_ctx(&dir, None, "active");
        let body = br#"{"action":"stop","confirm":true,"idempotency_key":"life-0001"}"#;
        let head = "POST /v1/tunnel/lifecycle HTTP/1.1\r\nHost: 127.0.0.1";
        assert_eq!(route(head, body, &ctx).await.0, 401);
        assert_eq!(
            route(&post("/v1/tunnel/lifecycle"), body, &ctx).await.0,
            409
        );
        let (ctx, _) = lifecycle_ctx(&dir, Some("edge"), "active");
        for bad in [
            r#"{"action":"stop","confirm":false,"idempotency_key":"life-0001"}"#,
            r#"{"action":"init","confirm":true,"idempotency_key":"life-0001"}"#,
            r#"{"action":"reboot","confirm":true,"idempotency_key":"life-0001"}"#,
            r#"{"action":"stop","confirm":true,"idempotency_key":"x"}"#,
        ] {
            assert_eq!(
                route(&post("/v1/tunnel/lifecycle"), bad.as_bytes(), &ctx)
                    .await
                    .0,
                422,
                "{bad}"
            );
        }
        assert!(fake.log.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn lifecycle_stop_writes_a_receipt_and_an_audit_line() {
        let dir = state_dir("life-stop");
        let (ctx, fake) = lifecycle_ctx(&dir, Some("edge"), "active");
        let body = br#"{"action":"stop","confirm":true,"idempotency_key":"life-stop-1"}"#;
        let (code, out) = route(&post("/v1/tunnel/lifecycle"), body, &ctx).await;
        assert_eq!(code, 200, "{out}");
        assert_eq!(out["result"], "applied");
        assert_eq!(out["boot"]["enabled_at_boot"], false);
        assert_eq!(*fake.log.lock().unwrap(), vec!["disable edge"]);
        assert!(dir.join("receipts/life-stop-1.json").exists());
        let audit = std::fs::read_to_string(dir.join(AUDIT_FILE)).unwrap();
        assert!(audit.contains("\"resource\":\"tunnel/stop\""), "{audit}");
        assert!(!audit.contains(TOKEN));
    }

    #[test]
    fn manage_subkeys_hash_the_full_idempotency_key_and_step() {
        let key_a = format!("{}{}", "a".repeat(54), "A".repeat(10));
        let key_b = format!("{}{}", "a".repeat(54), "B".repeat(10));
        let a_stop = super::sub_key(&key_a, "stop");
        let b_stop = super::sub_key(&key_b, "stop");
        assert_eq!(a_stop.len(), 64);
        assert_eq!(b_stop.len(), 64);
        assert_ne!(
            a_stop, b_stop,
            "different full caller keys must not collide"
        );
        assert_ne!(
            a_stop,
            super::sub_key(&key_a, "start"),
            "different lifecycle steps must not collide"
        );
    }

    struct ManageFake(crate::tunnel_helper::tests::Env);
    impl crate::tunnel_helper::ManageHelper for ManageFake {
        fn submit(&self, name: &str, req: &crate::tunnel_helper::Request) -> Result<Value, String> {
            std::fs::write(
                self.0.control.join(format!("{name}.manage")),
                serde_json::to_vec(req).unwrap(),
            )
            .unwrap();
            crate::tunnel_helper::run(name, &self.0.dirs()).map_err(|e| e.to_string())
        }
    }

    fn manage_ctx(tag: &str, active: &str) -> (Ctx, Arc<AgentFake>, Arc<ManageFake>, PathBuf) {
        let state = state_dir(tag);
        let env = crate::tunnel_helper::tests::Env::new(tag);
        env.forward("edge");
        let conf = env.config.clone();
        let helper = Arc::new(ManageFake(env));
        let (ctx, fake) = lifecycle_ctx(&state, Some("edge"), active);
        let ctx = ctx
            .with_units(fake.clone(), conf)
            .with_manage_helper(helper.clone());
        (ctx, fake, helper, state)
    }

    #[tokio::test]
    async fn remove_needs_token_confirm_and_the_typed_name() {
        let (ctx, fake, helper, _) = manage_ctx("rm-gate", "active");
        let ok = br#"{"confirm":true,"confirm_name":"edge","idempotency_key":"rm-gate-01"}"#;
        let head = "POST /v1/tunnel/remove HTTP/1.1\r\nHost: 127.0.0.1";
        assert_eq!(route(head, ok, &ctx).await.0, 401);
        for bad in [
            r#"{"confirm":false,"confirm_name":"edge","idempotency_key":"rm-gate-01"}"#,
            r#"{"confirm":true,"confirm_name":"other","idempotency_key":"rm-gate-01"}"#,
            r#"{"confirm":true,"idempotency_key":"rm-gate-01"}"#,
            r#"{"confirm":true,"confirm_name":"edge","idempotency_key":"rm-gate-01","peer_host":"198.51.100.9"}"#,
            r#"{"confirm":true,"confirm_name":"edge","idempotency_key":"rm-gate-01","path":"/etc"}"#,
        ] {
            let (code, _) = route(&post("/v1/tunnel/remove"), bad.as_bytes(), &ctx).await;
            assert_eq!(code, 422, "{bad}");
        }
        assert!(fake.log.lock().unwrap().is_empty());
        assert!(helper.0.config.join("edge.json").exists());
    }

    #[tokio::test]
    async fn remove_stops_the_unit_moves_files_to_backup_and_audits() {
        let (ctx, fake, helper, state) = manage_ctx("rm-run", "active");
        let body = br#"{"confirm":true,"confirm_name":"edge","idempotency_key":"rm-run-0001"}"#;
        let (code, out) = route(&post("/v1/tunnel/remove"), body, &ctx).await;
        assert_eq!(code, 200, "{out}");
        assert_eq!(out["result"], "applied");
        assert_eq!(*fake.log.lock().unwrap(), vec!["disable edge"]);
        assert!(!helper.0.config.join("edge.json").exists());
        assert!(!helper.0.config.join("node.noise").exists());
        assert!(helper.0.config.join("ca.crt").exists());
        assert!(!out.to_string().contains("secret-key-bytes"));
        let audit = std::fs::read_to_string(state.join(AUDIT_FILE)).unwrap();
        assert!(audit.contains("\"resource\":\"tunnel/remove\""), "{audit}");
        assert!(!audit.contains(TOKEN));
        // Same key and request: replayed, nothing done twice.
        let (code, again) = route(&post("/v1/tunnel/remove"), body, &ctx).await;
        assert_eq!(code, 200);
        assert_eq!(again["replayed"], true);
        assert_eq!(fake.log.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn remove_that_the_helper_refuses_restarts_the_unit() {
        let (ctx, fake, helper, _) = manage_ctx("rm-back", "active");
        // The helper sees the unit as still running and refuses; the agent starts it again.
        std::fs::create_dir(helper.0.run.join("edge")).unwrap();
        let body = br#"{"confirm":true,"confirm_name":"edge","idempotency_key":"rm-back-001"}"#;
        let (_, out) = route(&post("/v1/tunnel/remove"), body, &ctx).await;
        assert_eq!(out["result"], "refused", "{out}");
        assert_eq!(out["rollback"]["performed"], true);
        assert!(helper.0.config.join("edge.json").exists());
        let log = fake.log.lock().unwrap().clone();
        assert_eq!(log[0], "disable edge");
        assert!(log.iter().any(|l| l == "enable edge"), "{log:?}");
    }

    #[tokio::test]
    async fn edit_of_a_stopped_tunnel_changes_only_peer_addresses() {
        let (ctx, fake, helper, _) = manage_ctx("ed-stop", "inactive");
        let body = br#"{"confirm":true,"idempotency_key":"ed-stop-001","peer_host":"198.51.100.9","backup_peer_hosts":["198.51.100.10"]}"#;
        let (code, out) = route(&post("/v1/tunnel/edit"), body, &ctx).await;
        assert_eq!(code, 200, "{out}");
        assert_eq!(out["result"], "applied");
        assert!(
            fake.log.lock().unwrap().is_empty(),
            "no restart of a stopped unit"
        );
        let cfg: Value =
            serde_json::from_slice(&std::fs::read(helper.0.config.join("edge.json")).unwrap())
                .unwrap();
        assert_eq!(cfg["remote"], "198.51.100.9:8443");
        for bad in [
            r#"{"confirm":true,"idempotency_key":"ed-stop-002"}"#,
            r#"{"confirm":true,"idempotency_key":"ed-stop-003","peer_host":"10.0.0.1","listen":"0.0.0.0:1"}"#,
            r#"{"confirm":true,"idempotency_key":"ed-stop-004","peer_host":"10.0.0.1","confirm_name":"edge"}"#,
        ] {
            assert_eq!(
                route(&post("/v1/tunnel/edit"), bad.as_bytes(), &ctx)
                    .await
                    .0,
                422,
                "{bad}"
            );
        }
        let bad_ip = br#"{"confirm":true,"idempotency_key":"ed-stop-005","peer_host":"127.0.0.1"}"#;
        let (code, out) = route(&post("/v1/tunnel/edit"), bad_ip, &ctx).await;
        assert_eq!(
            (code, out["result"].as_str()),
            (409, Some("refused")),
            "{out}"
        );
    }

    #[tokio::test]
    async fn edit_whose_restart_fails_restores_the_previous_configuration() {
        let (ctx, _fake, helper, _) = manage_ctx("ed-back", "active");
        let before = std::fs::read(helper.0.config.join("edge.json")).unwrap();
        let body =
            br#"{"confirm":true,"idempotency_key":"ed-back-001","peer_host":"198.51.100.9"}"#;
        let (code, out) = route(&post("/v1/tunnel/edit"), body, &ctx).await;
        assert_eq!(code, 500, "{out}");
        assert_eq!(out["result"], "rolled_back", "{out}");
        assert_eq!(out["rollback"]["files_restored"], true);
        assert_eq!(
            std::fs::read(helper.0.config.join("edge.json")).unwrap(),
            before
        );
    }

    fn policy_bad_requests() -> Vec<&'static str> {
        vec![
            r#"{"confirm":false,"idempotency_key":"po-gate-01","action":"enable"}"#,
            r#"{"confirm":true,"idempotency_key":"x","action":"enable"}"#,
            r#"{"confirm":true,"idempotency_key":"po-gate-02","action":"pause"}"#,
            r#"{"confirm":true,"idempotency_key":"po-gate-03"}"#,
            r#"{"confirm":true,"idempotency_key":"po-gate-04","action":"select"}"#,
            r#"{"confirm":true,"idempotency_key":"po-gate-05","action":"select","profile":""}"#,
            r#"{"confirm":true,"idempotency_key":"po-gate-06","action":"enable","profile":"gaming/1"}"#,
            r#"{"confirm":true,"idempotency_key":"po-gate-07","action":"reset","profile":"gaming/1"}"#,
            r#"{"confirm":true,"idempotency_key":"po-gate-08","action":"disable","instance":"other"}"#,
            r#"{"confirm":true,"idempotency_key":"po-gate-09","action":"enable","confirm_name":"edge"}"#,
        ]
    }

    #[tokio::test]
    async fn policy_apply_is_typed_and_validated_before_anything_is_written() {
        let (ctx, fake, helper, state) = manage_ctx("po-gate", "active");
        let ok = br#"{"confirm":true,"idempotency_key":"po-gate-00","action":"reset"}"#;
        let head = "POST /v1/policy/apply HTTP/1.1\r\nHost: 127.0.0.1";
        assert_eq!(route(head, ok, &ctx).await.0, 401);
        for bad in policy_bad_requests() {
            assert_eq!(
                route(&post("/v1/policy/apply"), bad.as_bytes(), &ctx)
                    .await
                    .0,
                422,
                "{bad}"
            );
        }
        assert!(fake.log.lock().unwrap().is_empty());
        assert!(!helper.0.drop_in("edge").exists());
        assert!(!state.join("receipts").exists());
        // No state directory: the route is off, exactly as the tunnel routes are.
        let (bare, _) = lifecycle_ctx(&state_dir("po-bare"), Some("edge"), "active");
        let bare = Ctx {
            state_dir: None,
            ..bare
        };
        assert_eq!(route(&post("/v1/policy/apply"), ok, &bare).await.0, 404);
        // No --instance: nothing can be bound to a unit.
        let (loose, _) = lifecycle_ctx(&state_dir("po-loose"), None, "active");
        assert_eq!(route(&post("/v1/policy/apply"), ok, &loose).await.0, 409);
    }

    #[cfg(not(feature = "policy-pack"))]
    #[tokio::test]
    async fn policy_without_the_feature_refuses_enable_and_select_without_writing() {
        let (ctx, _fake, helper, state) = manage_ctx("po-off", "active");
        for (i, body) in [
            r#"{"confirm":true,"idempotency_key":"po-off-0001","action":"enable"}"#,
            r#"{"confirm":true,"idempotency_key":"po-off-0002","action":"select","profile":"gaming/1"}"#,
        ]
        .iter()
        .enumerate()
        {
            let (code, out) = route(&post("/v1/policy/apply"), body.as_bytes(), &ctx).await;
            assert_eq!(code, 409, "case {i}: {out}");
            assert_eq!(out["error"], "feature_not_compiled", "{out}");
            assert!(!state.join("receipts").exists());
        }
        assert!(!helper.0.drop_in("edge").exists());
        // The two actions that can only remove state remain available.
        let body = br#"{"confirm":true,"idempotency_key":"po-off-0003","action":"disable"}"#;
        let (code, out) = route(&post("/v1/policy/apply"), body, &ctx).await;
        assert_eq!(code, 200, "{out}");
        assert_eq!(out["result"], "unchanged");
    }

    #[cfg(feature = "policy-pack")]
    #[tokio::test]
    async fn policy_apply_writes_through_the_helper_replays_and_detects_conflicts() {
        let (ctx, _fake, helper, state) = manage_ctx("po-on", "inactive");
        let body = br#"{"confirm":true,"idempotency_key":"po-on-0001","action":"select","profile":"gaming/1"}"#;
        let (code, out) = route(&post("/v1/policy/apply"), body, &ctx).await;
        assert_eq!(code, 200, "{out}");
        assert_eq!(out["result"], "configured");
        assert_eq!(out["action"], "select");
        assert_eq!(out["instance"], "edge");
        assert!(state.join("receipts/po-on-0001.json").exists());
        let cfg: Value =
            serde_json::from_slice(&std::fs::read(helper.0.config.join("edge.json")).unwrap())
                .unwrap();
        assert_eq!(cfg["policy"]["profile"], "gaming/1");
        // The same key and the same request is the stored receipt, never a second write.
        let (code, again) = route(&post("/v1/policy/apply"), body, &ctx).await;
        assert_eq!(code, 200);
        assert_eq!(again["replayed"], true, "{again}");
        // The same key with a different request is a conflict.
        let other = br#"{"confirm":true,"idempotency_key":"po-on-0001","action":"enable"}"#;
        assert_eq!(route(&post("/v1/policy/apply"), other, &ctx).await.0, 409);
        // A fresh key for the same converged state is `unchanged` and writes nothing.
        let same = br#"{"confirm":true,"idempotency_key":"po-on-0002","action":"select","profile":"gaming/1"}"#;
        let (code, out) = route(&post("/v1/policy/apply"), same, &ctx).await;
        assert_eq!(code, 200, "{out}");
        assert_eq!(out["result"], "unchanged");
        assert_eq!(out["files"], json!([]));
        // The switch: write the managed drop-in, then remove it again.
        let enable = br#"{"confirm":true,"idempotency_key":"po-on-0003","action":"enable"}"#;
        let (code, out) = route(&post("/v1/policy/apply"), enable, &ctx).await;
        assert_eq!(code, 200, "{out}");
        assert_eq!(out["result"], "configured");
        assert_eq!(
            std::fs::read(helper.0.drop_in("edge")).unwrap(),
            crate::tunnel_helper::MANAGED_DROP_IN
        );
        let disable = br#"{"confirm":true,"idempotency_key":"po-on-0004","action":"disable"}"#;
        let (code, out) = route(&post("/v1/policy/apply"), disable, &ctx).await;
        assert_eq!(code, 200, "{out}");
        assert!(!helper.0.drop_in("edge").exists());
        // An id the runtime does not know is a refusal, not a write.
        let bad = br#"{"confirm":true,"idempotency_key":"po-on-0005","action":"select","profile":"baft/1"}"#;
        let (code, out) = route(&post("/v1/policy/apply"), bad, &ctx).await;
        assert_eq!(code, 409, "{out}");
        assert_eq!(out["result"], "refused");
        assert_eq!(out["cause"], "policy_not_valid");
        // A refusal replays as the same refusal, never as a transport-level success.
        let (code, again) = route(&post("/v1/policy/apply"), bad, &ctx).await;
        assert_eq!(code, 409, "{again}");
        assert_eq!(again["replayed"], true, "{again}");
        assert_eq!(again["result"], "refused", "{again}");
        let audit = std::fs::read_to_string(state.join(AUDIT_FILE)).unwrap();
        assert!(audit.contains("\"action\":\"policy_apply\""), "{audit}");
        assert!(audit.contains("\"resource\":\"policy/select\""), "{audit}");
        assert!(!audit.contains(TOKEN));
        let receipts = std::fs::read_dir(state.join("receipts")).unwrap().count();
        assert_eq!(
            receipts, 5,
            "one receipt per accepted key, including refusals"
        );
    }

    #[cfg(feature = "policy-pack")]
    #[tokio::test]
    async fn a_helper_that_is_not_reachable_stores_no_receipt() {
        struct Down;
        impl crate::tunnel_helper::ManageHelper for Down {
            fn submit(&self, _: &str, _: &crate::tunnel_helper::Request) -> Result<Value, String> {
                Err("helper socket unavailable (test)".into())
            }
        }
        let state = state_dir("po-down");
        let (ctx, _) = lifecycle_ctx(&state, Some("edge"), "inactive");
        let ctx = ctx.with_manage_helper(Arc::new(Down));
        let body = br#"{"confirm":true,"idempotency_key":"po-down-0001","action":"disable"}"#;
        let (code, out) = route(&post("/v1/policy/apply"), body, &ctx).await;
        assert_eq!(code, 503, "{out}");
        assert_eq!(out["error"], "helper_unavailable");
        assert!(
            !state.join("receipts/po-down-0001.json").exists(),
            "nothing was written, so nothing is stored"
        );
        let audit = std::fs::read_to_string(state.join(AUDIT_FILE)).unwrap();
        assert!(audit.contains("\"result\":\"failed\""), "{audit}");
        // The key is not poisoned by the failure: the next attempt is dispatched again.
        assert_eq!(route(&post("/v1/policy/apply"), body, &ctx).await.0, 503);
    }

    #[tokio::test]
    async fn diagnostics_name_one_next_action() {
        let dir = state_dir("diag-next");
        let (ctx, _) = lifecycle_ctx(&dir, Some("edge"), "inactive");
        let (code, out) = route(&post("/v1/diagnostics"), b"", &ctx).await;
        assert_eq!(code, 200);
        assert_eq!(out["next_action"]["action"], "start", "{out}");
        assert_eq!(out["unit"]["enabled_at_boot"], true);
        assert!(
            out["tiers"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["id"] != "integrity" || t.get("next").is_none())
        );
        assert_eq!(
            tier_next("session", "fail", true),
            Some(
                "the unit runs but no peer is connected: start the peer node, then run diagnostics again"
            )
        );
        assert_eq!(tier_next("session", "pass", true), None);
        assert_eq!(tier_next("tcp_reachability", "unknown", false), None);
        let tiers = vec![
            json!({"id": "tcp_reachability", "result": "pass"}),
            json!({"id": "session", "result": "fail", "next": "x"}),
            json!({"id": "data_path", "result": "unknown", "next": "y"}),
        ];
        assert_eq!(
            report_next(&json!({"result": "active"}), &tiers, false)["tier"],
            "session"
        );
        assert_eq!(
            report_next(&json!({"result": "active"}), &[], true)["action"],
            "none"
        );
    }

    #[derive(Default)]
    struct PkiFake {
        requests: std::sync::Mutex<Vec<Value>>,
        unavailable: bool,
        refused: bool,
        replayed: bool,
        wrong_request_id: bool,
        export_private: bool,
    }

    impl crate::pki_helper::PkiHelperClient for PkiFake {
        fn available(&self, _: &str) -> std::result::Result<(), String> {
            if self.unavailable {
                Err("PKI helper unavailable in test".into())
            } else {
                Ok(())
            }
        }

        fn submit(&self, _: &str, request: &Value) -> std::result::Result<Value, String> {
            self.requests.lock().unwrap().push(request.clone());
            let operation = request["operation"].as_str().unwrap();
            let node_id = request["node_id"].as_str().unwrap();
            let server_name = request["server_name"].as_str().unwrap();
            let expected_san = crate::pki_helper::expected_server_san(server_name)
                .map_err(|error| format!("{error:#}"))?;
            if self.refused {
                return Ok(json!({
                    "receipt_version": 1,
                    "request_id": if self.wrong_request_id { json!("wrong-request") } else { request["request_id"].clone() },
                    "operation": operation,
                    "result": "refused",
                    "reason": "test refusal",
                    "private_key_exported": false
                }));
            }
            if operation == "install_certificate" {
                return Ok(json!({
                    "receipt_version": 1,
                    "request_id": if self.wrong_request_id { json!("wrong-request") } else { request["request_id"].clone() },
                    "operation": operation,
                    "result": "installed",
                    "node_id": node_id,
                    "certificate_sha256": "b".repeat(64),
                    "certificate_not_after": 1_800_000_000i64,
                    "crl_seconds_remaining": 7 * 24 * 3600,
                    "active_set": "c".repeat(64),
                    "private_key_exported": self.export_private
                }));
            }
            Ok(json!({
                "receipt_version": 1,
                "request_id": if self.wrong_request_id { json!("wrong-request") } else { request["request_id"].clone() },
                "operation": operation,
                "result": if operation == "create_csr" { "created" } else { "retrieved" },
                "node_id": node_id,
                "expected_server_san": expected_san,
                "public_key_sha256": "a".repeat(64),
                "csr_pem": "-----BEGIN CERTIFICATE REQUEST-----\\nZmFrZQ==\\n-----END CERTIFICATE REQUEST-----",
                "private_key_exported": self.export_private,
                "replayed": self.replayed
            }))
        }
    }

    /// Runs the real root helper code in-process against temporary directories.
    struct InProcessHelper {
        control: PathBuf,
        conf: PathBuf,
        receipts: PathBuf,
    }

    impl crate::setup_helper::SetupHelper for InProcessHelper {
        fn available(&self, _: &str) -> std::result::Result<(), String> {
            Ok(())
        }
        fn submit(&self, name: &str, request: &Value) -> std::result::Result<Value, String> {
            std::fs::write(
                self.control.join(format!("{name}.setup")),
                request.to_string(),
            )
            .map_err(|e| e.to_string())?;
            crate::setup_helper::run(name, &self.control, &self.conf, &self.receipts)
                .map_err(|e| format!("{e:#}"))
        }
    }

    fn setup_mode_ctx(base: &Path) -> (Ctx, PathBuf) {
        let conf = base.join("etc");
        let control = base.join("control");
        for d in [&conf, &control, &base.join("state")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let helper = Arc::new(InProcessHelper {
            control,
            conf: conf.clone(),
            receipts: base.join("helper-receipts"),
        });
        let fake = Arc::new(AgentFake {
            st: std::sync::Mutex::new(crate::apply::UnitState::default()),
            log: std::sync::Mutex::new(vec![]),
        });
        let ctx = Ctx::with_config(None, TOKEN.into(), Some(base.join("state")))
            .with_unit(Some("pair1".into()), None)
            .with_units(fake, conf.clone())
            .with_setup_helper(helper);
        (ctx, conf)
    }

    /// Issue #588: the route budget must outlive every bounded helper wait it wraps. The shipped
    /// agent waited 60 s (`setup_helper::WAIT`) for the root setup helper and 65 s
    /// (`pki_helper::HELPER_WAIT`) for the PKI helper inside a 45 s whole-request bound, so those
    /// helpers' own refusals could never reach a client: the socket was closed first. A helper
    /// wait added later without raising this bound must fail here, not in CI as a dropped request.
    #[test]
    fn the_route_budget_outlives_the_root_helper_waits() {
        for (what, wait) in [
            ("setup", crate::setup_helper::WAIT),
            ("pki", crate::pki_helper::HELPER_WAIT),
        ] {
            assert!(
                HANDLER_TIMEOUT > wait + Duration::from_secs(5),
                "the {what} helper waits {} s but the route budget is {} s",
                wait.as_secs(),
                HANDLER_TIMEOUT.as_secs()
            );
        }
    }

    /// Issue #588: a route that overruns its budget must be answered with a refusal. The shipped
    /// agent dropped the future instead, which closes the socket with no HTTP response at all; CI
    /// saw exactly that from `POST /v1/setup/apply` after 45 s (`curl: (52) Empty reply from
    /// server`) while the agent unit was healthy, and the panel could not tell "the helper
    /// refused" from "the agent never answered". The fake helper blocks like a root setup helper
    /// whose path unit does not fire; the client must still get a 503 with the JSON refusal, and
    /// it must arrive at the budget rather than when the helper finally returns.
    #[tokio::test]
    async fn setup_apply_over_its_budget_is_answered_with_a_refusal() {
        struct StalledHelper(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);
        impl crate::setup_helper::SetupHelper for StalledHelper {
            fn available(&self, _: &str) -> std::result::Result<(), String> {
                Ok(())
            }
            fn submit(&self, _: &str, _: &Value) -> std::result::Result<Value, String> {
                let _ = self.0.lock().unwrap().recv_timeout(Duration::from_secs(2));
                Err("the helper never answered".into())
            }
        }

        let base = state_dir("slow-setup-helper");
        let (ctx, conf) = setup_mode_ctx(&base);
        let (release, blocked) = std::sync::mpsc::channel();
        let ctx = Arc::new(
            ctx.with_setup_helper(Arc::new(StalledHelper(std::sync::Mutex::new(blocked))))
                .with_reply_budget(Duration::from_millis(150)),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(serve(listener, ctx));
        let plan = json!({"engine": "noise-tcp", "role": "serve", "direction": "direct",
            "node_id": "abroad", "peer_id": "iran", "tunnel_id": "pairdemo",
            "service_port": 18140, "tunnel_port": 18141, "dir": conf, "instance": "pair1"});
        let body = json!({"stage": "join", "confirm": true, "idempotency_key": "pair-join-slow",
            "plan": plan, "bundle": "{}", "checksum": "00000000-00000000-00000000-00000000"})
        .to_string();
        let request = format!(
            "POST /v1/setup/apply HTTP/1.1\r\nHost: 127.0.0.1:18080\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let mut s = TcpStream::connect(addr).await.unwrap();
        let started = std::time::Instant::now();
        s.write_all(request.as_bytes()).await.unwrap();
        // Reading to EOF is what curl does; EOF without any bytes is its exit 52.
        let mut bytes = Vec::new();
        timeout(Duration::from_secs(3), s.read_to_end(&mut bytes))
            .await
            .expect("the agent left the request unanswered")
            .unwrap();
        let elapsed = started.elapsed();
        let _ = release.send(());
        task.abort();
        let out = String::from_utf8_lossy(&bytes);
        assert!(out.starts_with("HTTP/1.1 503 "), "no refusal: {out:?}");
        let payload: Value = serde_json::from_str(out.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert!(
            payload["error"]
                .as_str()
                .unwrap()
                .contains("is not confirmed"),
            "{payload}"
        );
        assert!(
            elapsed < Duration::from_millis(800),
            "the refusal must come from the budget, not when the helper finishes: {elapsed:?}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn pki_certificate_upload_is_confirmed_bounded_audited_and_never_restarts_service() {
        let base = state_dir("pki-certificate-api");
        let (ctx, _conf) = setup_mode_ctx(&base);
        let fake = Arc::new(PkiFake::default());
        let ctx = ctx.with_pki_helper(fake.clone());
        let request = json!({
            "request_id": "cert-upload-01",
            "node_id": "abroad",
            "server_name": "abroad.lab",
            "confirm": true,
            "certificate_pem": "-----BEGIN CERTIFICATE-----\\nZmFrZQ==\\n-----END CERTIFICATE-----",
            "ca_pem": "-----BEGIN CERTIFICATE-----\\nQ0E=\\n-----END CERTIFICATE-----",
            "crl_pem": "-----BEGIN X509 CRL-----\\nQ1JM\\n-----END X509 CRL-----"
        });
        let body = request.to_string();
        let (status, installed) =
            route(&post("/v1/pki/certificate/install"), body.as_bytes(), &ctx).await;
        assert_eq!(status, 200, "{installed}");
        assert_eq!(installed["result"], "installed");
        assert_eq!(installed["service_restarted"], false);
        assert_eq!(installed["private_key_exported"], false);
        assert_eq!(installed["certificate_sha256"], "b".repeat(64));
        {
            let requests = fake.requests.lock().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0]["operation"], "install_certificate");
            assert!(
                requests[0]["certificate_pem"]
                    .as_str()
                    .unwrap()
                    .contains("BEGIN CERTIFICATE")
            );
            assert!(!requests[0].to_string().contains("PRIVATE KEY"));
        }

        let no_confirm = json!({
            "request_id": "cert-upload-02",
            "node_id": "abroad",
            "server_name": "abroad.lab",
            "confirm": false,
            "certificate_pem": "x",
            "ca_pem": "y",
            "crl_pem": "z"
        });
        assert_eq!(
            route(
                &post("/v1/pki/certificate/install"),
                no_confirm.to_string().as_bytes(),
                &ctx
            )
            .await
            .0,
            409
        );
        assert_eq!(
            route(
                &post("/v1/pki/certificate/install"),
                &vec![b' '; crate::pki_helper::MAX_REQUEST_BYTES as usize + 1],
                &ctx
            )
            .await
            .0,
            413
        );
        let audit_text = std::fs::read_to_string(base.join("state").join(AUDIT_FILE)).unwrap();
        assert!(audit_text.contains("install_certificate"));
        assert!(!audit_text.contains("BEGIN CERTIFICATE"));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn pki_csr_routes_are_authenticated_bounded_audited_and_keep_keys_local() {
        let base = state_dir("pki-api");
        let (ctx, _conf) = setup_mode_ctx(&base);
        let fake = Arc::new(PkiFake::default());
        let ctx = ctx.with_pki_helper(fake.clone());
        let create = json!({
            "request_id": "csr-create-01",
            "node_id": "abroad",
            "server_name": "abroad.lab",
            "confirm": true
        });
        let body = create.to_string();

        let no_auth = "POST /v1/pki/csr/create HTTP/1.1\r\nHost: 127.0.0.1";
        assert_eq!(route(no_auth, body.as_bytes(), &ctx).await.0, 401);
        assert_eq!(
            route(&get("/v1/pki/csr/create"), body.as_bytes(), &ctx)
                .await
                .0,
            405
        );
        assert_eq!(route(&get("/v1/pki/csr/unknown"), b"", &ctx).await.0, 404);
        assert_eq!(
            route(&post("/v1/pki/csr/create"), &vec![b' '; 4097], &ctx)
                .await
                .0,
            413
        );
        let no_confirm =
            json!({"request_id":"csr-create-02","node_id":"abroad","server_name":"abroad.lab"});
        assert_eq!(
            route(
                &post("/v1/pki/csr/create"),
                no_confirm.to_string().as_bytes(),
                &ctx
            )
            .await
            .0,
            422
        );
        let bad_san = json!({"request_id":"csr-create-03","node_id":"abroad","server_name":"*.lab","confirm":true});
        assert_eq!(
            route(
                &post("/v1/pki/csr/create"),
                bad_san.to_string().as_bytes(),
                &ctx
            )
            .await
            .0,
            422
        );

        let (code, created) = route(&post("/v1/pki/csr/create"), body.as_bytes(), &ctx).await;
        assert_eq!(code, 201, "{created}");
        assert_eq!(created["result"], "created");
        assert_eq!(created["private_key_exported"], false);
        assert_eq!(created["expected_server_san"], "DNS:abroad.lab");
        assert!(
            created["csr_pem"]
                .as_str()
                .unwrap()
                .contains("BEGIN CERTIFICATE REQUEST")
        );

        let read =
            json!({"request_id":"csr-read-01","node_id":"abroad","server_name":"abroad.lab"});
        let (code, retrieved) =
            route(&post("/v1/pki/csr/read"), read.to_string().as_bytes(), &ctx).await;
        assert_eq!(code, 200, "{retrieved}");
        assert_eq!(retrieved["result"], "retrieved");
        let requests = fake.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0]["operation"], "create_csr");
        assert_eq!(requests[1]["operation"], "read_csr");
        drop(requests);
        let audit_text = std::fs::read_to_string(base.join("state").join(AUDIT_FILE)).unwrap();
        assert!(audit_text.contains("pki_csr"));
        assert!(!audit_text.contains("BEGIN CERTIFICATE REQUEST"));
        assert!(!audit_text.contains("PRIVATE KEY"));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn pki_csr_helper_failures_and_untrusted_receipts_are_audited() {
        let create = json!({"request_id":"csr-create-05","node_id":"abroad","server_name":"abroad.lab","confirm":true});
        let body = create.to_string();

        let unavailable_dir = state_dir("pki-unavailable");
        let (ctx, _) = setup_mode_ctx(&unavailable_dir);
        let unavailable = Arc::new(PkiFake {
            unavailable: true,
            ..PkiFake::default()
        });
        let ctx = ctx.with_pki_helper(unavailable);
        assert_eq!(
            route(&post("/v1/pki/csr/create"), body.as_bytes(), &ctx)
                .await
                .0,
            503
        );
        let audit =
            std::fs::read_to_string(unavailable_dir.join("state").join(AUDIT_FILE)).unwrap();
        assert!(audit.contains("helper_unavailable"));

        let refused_dir = state_dir("pki-refused");
        let (ctx, _) = setup_mode_ctx(&refused_dir);
        let refused = Arc::new(PkiFake {
            refused: true,
            ..PkiFake::default()
        });
        let ctx = ctx.with_pki_helper(refused);
        assert_eq!(
            route(&post("/v1/pki/csr/create"), body.as_bytes(), &ctx)
                .await
                .0,
            409
        );
        let audit = std::fs::read_to_string(refused_dir.join("state").join(AUDIT_FILE)).unwrap();
        assert!(audit.contains(r#""result":"refused""#));

        let invalid_dir = state_dir("pki-invalid-receipt");
        let (ctx, _) = setup_mode_ctx(&invalid_dir);
        let invalid = Arc::new(PkiFake {
            wrong_request_id: true,
            ..PkiFake::default()
        });
        let ctx = ctx.with_pki_helper(invalid);
        assert_eq!(
            route(&post("/v1/pki/csr/create"), body.as_bytes(), &ctx)
                .await
                .0,
            502
        );
        let audit = std::fs::read_to_string(invalid_dir.join("state").join(AUDIT_FILE)).unwrap();
        assert!(audit.contains("invalid_receipt"));

        let export_dir = state_dir("pki-export-attempt");
        let (ctx, _) = setup_mode_ctx(&export_dir);
        let invalid = Arc::new(PkiFake {
            export_private: true,
            ..PkiFake::default()
        });
        let ctx = ctx.with_pki_helper(invalid);
        assert_eq!(
            route(&post("/v1/pki/csr/create"), body.as_bytes(), &ctx)
                .await
                .0,
            502
        );
        let audit = std::fs::read_to_string(export_dir.join("state").join(AUDIT_FILE)).unwrap();
        assert!(audit.contains("invalid_receipt"));

        let replay_dir = state_dir("pki-replayed");
        let (ctx, _) = setup_mode_ctx(&replay_dir);
        let replay = Arc::new(PkiFake {
            replayed: true,
            ..PkiFake::default()
        });
        let ctx = ctx.with_pki_helper(replay);
        assert_eq!(
            route(&post("/v1/pki/csr/create"), body.as_bytes(), &ctx)
                .await
                .0,
            200
        );

        for dir in [
            unavailable_dir,
            refused_dir,
            invalid_dir,
            export_dir,
            replay_dir,
        ] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[tokio::test]
    async fn pki_csr_setup_and_configured_modes_fail_closed_on_wrong_state() {
        let base = state_dir("pki-api-modes");
        let (ctx, conf) = setup_mode_ctx(&base);
        let fake = Arc::new(PkiFake::default());
        let ctx = ctx.with_pki_helper(fake.clone());
        let create = json!({"request_id":"csr-create-04","node_id":"abroad","server_name":"abroad.lab","confirm":true});
        std::fs::write(
            conf.join(crate::setup::STATE_FILE),
            json!({"engine":"noise-tcp","node_id":"abroad"}).to_string(),
        )
        .unwrap();
        assert_eq!(
            route(
                &post("/v1/pki/csr/create"),
                create.to_string().as_bytes(),
                &ctx
            )
            .await
            .0,
            409
        );
        assert!(fake.requests.lock().unwrap().is_empty());
        let state_path = conf.join(crate::setup::STATE_FILE);
        std::fs::remove_file(&state_path).unwrap();
        let victim = base.join("state-victim");
        std::fs::write(&victim, br#"{"engine":"tcp-tls","node_id":"abroad"}"#).unwrap();
        std::os::unix::fs::symlink(&victim, &state_path).unwrap();
        assert_eq!(
            route(
                &post("/v1/pki/csr/create"),
                create.to_string().as_bytes(),
                &ctx
            )
            .await
            .0,
            409
        );
        std::fs::remove_file(&state_path).unwrap();
        std::fs::write(&state_path, b"not-json").unwrap();
        assert_eq!(
            route(
                &post("/v1/pki/csr/create"),
                create.to_string().as_bytes(),
                &ctx
            )
            .await
            .0,
            409
        );
        assert!(fake.requests.lock().unwrap().is_empty());

        let missing_instance = Ctx::with_config(None, TOKEN.into(), Some(base.join("state")))
            .with_pki_helper(fake.clone());
        assert_eq!(
            route(
                &post("/v1/pki/csr/create"),
                create.to_string().as_bytes(),
                &missing_instance
            )
            .await
            .0,
            409
        );

        // The engine fixes the certificate identity profile at CSR time (baft: urn:baft:node).
        std::fs::remove_file(&state_path).unwrap();
        let mut baft = create.clone();
        baft["request_id"] = json!("csr-create-baft1");
        baft["engine"] = json!("noise-tcp");
        let code = route(
            &post("/v1/pki/csr/create"),
            baft.to_string().as_bytes(),
            &ctx,
        )
        .await
        .0;
        assert_eq!(code, 422);
        baft["engine"] = json!("baft");
        let (code, out) = route(
            &post("/v1/pki/csr/create"),
            baft.to_string().as_bytes(),
            &ctx,
        )
        .await;
        assert_eq!(code, 201, "{out}");
        assert_eq!(
            fake.requests.lock().unwrap().last().unwrap()["identity_profile"],
            "baft"
        );
        std::fs::write(&state_path, br#"{"engine":"baft","node_id":"abroad"}"#).unwrap();
        baft["request_id"] = json!("csr-create-baft2");
        baft["engine"] = json!("tcp-tls");
        let code = route(&post("/v1/pki/csr/read"), baft.to_string().as_bytes(), &ctx)
            .await
            .0;
        assert_eq!(code, 409);
        std::fs::remove_file(&state_path).unwrap();
        fake.requests.lock().unwrap().clear();

        let state = state_dir("pki-configured");
        let configured = Ctx::new(serve_config(), TOKEN.into(), Some(state.clone()))
            .with_unit(Some("pair1".into()), None)
            .with_pki_helper(fake.clone());
        assert_eq!(
            route(
                &post("/v1/pki/csr/create"),
                create.to_string().as_bytes(),
                &configured
            )
            .await
            .0,
            409
        );
        let read =
            json!({"request_id":"csr-read-02","node_id":"abroad","server_name":"abroad.lab"});
        let (code, receipt) = route(
            &post("/v1/pki/csr/read"),
            read.to_string().as_bytes(),
            &configured,
        )
        .await;
        assert_eq!(code, 200, "{receipt}");
        std::fs::remove_dir_all(base).unwrap();
        std::fs::remove_dir_all(state).unwrap();
    }

    fn get(path: &str) -> String {
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}")
    }

    #[tokio::test]
    async fn automatic_pairing_routes_validate_confirm_and_use_the_control_directory() {
        let base = state_dir("auto-pair");
        let (ctx, _conf) = setup_mode_ctx(&base);
        let ctl = base.join("control");
        let ctx = ctx.with_pair_dir(ctl.clone());
        let ctx_ref = &ctx;
        let offer = |v: Value| async move {
            route(&post("/v1/pair/offer"), v.to_string().as_bytes(), ctx_ref).await
        };
        let no_auth = "POST /v1/pair/offer HTTP/1.1\r\nHost: 127.0.0.1";
        assert_eq!(route(no_auth, b"{}", &ctx).await.0, 401);
        // confirmation, ports and names are checked before anything reaches root
        assert_eq!(
            offer(json!({"name": "demo", "service_port": 9000, "confirm": false}))
                .await
                .0,
            422
        );
        assert_eq!(
            offer(json!({"name": "demo", "service_port": 80, "confirm": true}))
                .await
                .0,
            422
        );
        assert_eq!(
            offer(json!({"name": "../x", "service_port": 9000, "confirm": true}))
                .await
                .0,
            422
        );
        assert_eq!(
            offer(json!({"name": "demo", "service_port": 9000, "confirm": true, "extra": 1}))
                .await
                .0,
            422
        );
        assert!(!ctl.join("pair1.pair").exists());
        let (code, body) =
            offer(json!({"name": "demo", "service_port": 9000, "confirm": true})).await;
        assert_eq!(code, 202, "{body}");
        let req: Value =
            serde_json::from_slice(&std::fs::read(ctl.join("pair1.pair")).unwrap()).unwrap();
        assert_eq!(req["op"], "offer");
        assert_eq!(req["tunnel_port"], 8443);
        // a second request while one is pending is refused
        assert_eq!(
            offer(json!({"name": "demo", "service_port": 9000, "confirm": true}))
                .await
                .0,
            409
        );
        // accept needs a well-formed, unexpired code
        let bad = route(
            &post("/v1/pair/accept"),
            json!({"code": "nonsense", "confirm": true})
                .to_string()
                .as_bytes(),
            &ctx,
        )
        .await;
        assert_eq!(bad.0, 422);
        let bad_loc = route(
            &post("/v1/pair/accept"),
            json!({"code": "nonsense", "confirm": true, "location": "mars"})
                .to_string()
                .as_bytes(),
            &ctx,
        )
        .await;
        assert_eq!(bad_loc.0, 422, "location must be iran or abroad");
        // status and approval go through files
        assert_eq!(
            route(&get("/v1/pair/status"), b"", &ctx).await.1["state"],
            "idle"
        );
        std::fs::write(
            ctl.join("pair1.pair-status"),
            br#"{"state":"approval","nonce":"abc123","verify":"aaaa-bbbb-cccc","peer":{"node_id":"n","address":"1.2.3.4:5"}}"#,
        )
        .unwrap();
        assert_eq!(
            route(&get("/v1/pair/status"), b"", &ctx).await.1["state"],
            "approval"
        );
        assert_eq!(
            route(&post("/v1/pair/approve"), br#"{"approve":true}"#, &ctx)
                .await
                .0,
            422,
            "approval needs the nonce"
        );
        assert_eq!(
            route(
                &post("/v1/pair/approve"),
                br#"{"approve":true,"nonce":"zzz"}"#,
                &ctx
            )
            .await
            .0,
            409,
            "wrong nonce"
        );
        assert_eq!(
            route(
                &post("/v1/pair/approve"),
                br#"{"approve":true,"nonce":"abc123"}"#,
                &ctx
            )
            .await
            .0,
            200
        );
        let a: Value =
            serde_json::from_slice(&std::fs::read(ctl.join("pair1.pair-approve")).unwrap())
                .unwrap();
        assert_eq!(a["decision"], "approve");
    }

    #[tokio::test]
    async fn panel_pairing_runs_init_and_join_through_the_root_helper_in_setup_mode() {
        let base = state_dir("pairing");
        let (ctx, conf) = setup_mode_ctx(&base);
        // Setup mode: reduced status, unrelated routes say so.
        let (code, st) = route(&get("/v1/status"), b"", &ctx).await;
        assert_eq!(code, 200);
        assert_eq!(st["setup_pending"], true);
        assert_eq!(st["instance"], "pair1");
        assert_eq!(st["pairing"]["initialized"], false);
        let (code, out) = route(&get("/v1/security"), b"", &ctx).await;
        assert_eq!((code, out["setup_pending"].clone()), (409, json!(true)));
        assert_eq!(route(&get("/v1/setup/bundle"), b"", &ctx).await.0, 404);

        let plan = json!({"engine": "noise-tcp", "role": "serve", "direction": "direct",
            "node_id": "abroad", "peer_id": "iran", "tunnel_id": "pairdemo", "service_port": 18180,
            "tunnel_port": 18181, "dir": conf, "instance": "pair1"});
        // Preflight checks the helper instead of the agent's own write access.
        let (_, pf) = route(
            &post("/v1/setup/preflight"),
            plan.to_string().as_bytes(),
            &ctx,
        )
        .await;
        let ids: Vec<&str> = pf["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        assert!(
            ids.contains(&"setup_helper") && !ids.contains(&"directory_writable"),
            "{ids:?}"
        );
        // Another directory or instance is refused before anything runs.
        let mut other = plan.clone();
        other["dir"] = json!("/tmp");
        let bad = json!({"stage": "init", "confirm": true, "idempotency_key": "pair-init-x", "plan": other});
        assert_eq!(
            route(&post("/v1/setup/apply"), bad.to_string().as_bytes(), &ctx)
                .await
                .0,
            422
        );

        let init = json!({"stage": "init", "confirm": true, "idempotency_key": "pair-init-1", "plan": plan});
        let (code, rc) = route(&post("/v1/setup/apply"), init.to_string().as_bytes(), &ctx).await;
        assert_eq!(code, 200, "{rc}");
        assert_eq!(rc["result"], "applied");
        assert_eq!(rc["source"], "root setup helper");
        assert_eq!(rc["receipt_stored"], true);
        let (_, again) = route(&post("/v1/setup/apply"), init.to_string().as_bytes(), &ctx).await;
        assert_eq!(again["replayed"], true, "same key is replayed by the agent");

        // Export.
        let (code, own) = route(&get("/v1/setup/bundle"), b"", &ctx).await;
        assert_eq!(code, 200);
        assert_eq!(own["checksum"], rc["pairing"]["checksum"]);
        assert!(!own["bundle"].as_str().unwrap().contains("private"));
        // Our own bundle is not a valid peer.
        let ins = json!({"bundle": own["bundle"], "checksum": own["checksum"]});
        let (_, v) = route(
            &post("/v1/setup/bundle/inspect"),
            ins.to_string().as_bytes(),
            &ctx,
        )
        .await;
        assert_eq!(v["checksum_match"], true);
        assert_eq!(v["matches_this_node"], false);

        // The peer prepares itself (CLI on the other host).
        let peer = base.join("peer");
        let peer_init = crate::setup::init(
            &crate::setup::PlanRequest {
                engine: crate::config::EngineKind::NoiseTcp,
                role: crate::setup::Role::Forward,
                direction: crate::authorization::ConnectionDirection::Direct,
                protocol_version: crate::authorization::PROTOCOL_V2,
                node_id: "iran".into(),
                peer_id: "abroad".into(),
                tunnel_id: "pairdemo".into(),
                service_port: 18180,
                tunnel_port: 18181,
                peer_host: Some("127.0.0.1".into()),
                backup_peer_hosts: vec![],
                server_name: None,
                dir: peer.clone(),
                instance: None,
            },
            None,
        )
        .unwrap();
        let peer_bundle = std::fs::read_to_string(peer.join("bundle.json")).unwrap();
        // Import preview: wrong checksum is flagged, right one matches this node.
        let ins = json!({"bundle": peer_bundle, "checksum": "00000000-00000000-00000000-00000000"});
        let (_, v) = route(
            &post("/v1/setup/bundle/inspect"),
            ins.to_string().as_bytes(),
            &ctx,
        )
        .await;
        assert_eq!(v["checksum_match"], false);
        let ins = json!({"bundle": peer_bundle, "checksum": peer_init.checksum});
        let (_, v) = route(
            &post("/v1/setup/bundle/inspect"),
            ins.to_string().as_bytes(),
            &ctx,
        )
        .await;
        assert_eq!(
            (v["checksum_match"].clone(), v["matches_this_node"].clone()),
            (json!(true), json!(true)),
            "{v}"
        );
        assert!(!conf.join("pair1.json").exists(), "inspect changes nothing");

        // A wrong checksum at join is refused by the helper and writes no configuration.
        let join_bad = json!({"stage": "join", "confirm": true, "idempotency_key": "pair-join-0",
            "plan": plan, "bundle": peer_bundle, "checksum": "00000000-00000000-00000000-00000000"});
        let (code, rc) = route(
            &post("/v1/setup/apply"),
            join_bad.to_string().as_bytes(),
            &ctx,
        )
        .await;
        assert_ne!(code, 200, "{rc}");
        assert!(!conf.join("pair1.json").exists());

        let join = json!({"stage": "join", "confirm": true, "idempotency_key": "pair-join-1",
            "plan": plan, "bundle": peer_bundle, "checksum": peer_init.checksum});
        let (code, rc) = route(&post("/v1/setup/apply"), join.to_string().as_bytes(), &ctx).await;
        assert_eq!(code, 200, "{rc}");
        assert!(conf.join("pair1.json").is_file());
        let (_, st) = route(&get("/v1/status"), b"", &ctx).await;
        assert_eq!(st["pairing"]["joined"], true);
        let audit = std::fs::read_to_string(base.join("state").join(AUDIT_FILE)).unwrap();
        assert!(audit.contains("setup/init") && audit.contains("setup/join"));
        assert!(!audit.contains(TOKEN));
        let _ = std::fs::remove_dir_all(&base);
    }
}
