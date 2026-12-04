//! Observable session indicator (ADR-0022, P0-2) and unit-side operational evidence (ADR-0024, P1).
//!
//! While at least one *authenticated and authorized* session exists, the running unit writes
//! `$RUNTIME_DIRECTORY/session.json`; it is removed when the last session ends. The record names one
//! of the sessions that are still held and counts exactly those, so it never names a session that
//! has ended. The agent reads it to tell "listener is up" apart from "a peer session was
//! authorized". It says nothing about data integrity: that stays Unknown until a data-path probe
//! observes it.
//!
//! The unit also publishes `counters.json` (cumulative relayed payload bytes per direction, stream
//! and session totals, sampled every [`COUNTER_SECONDS`]) and `last_failure.json` (the stage of
//! the most recent failed connection attempt). None of these files holds secrets, payload,
//! addresses or error text: only ids, counts, stage names, timestamps and the process id.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// One authorized session that is still held. `session.json` reports the identity of a session from
/// this set, never one that has already ended, so identity and `authorized_sessions` can never
/// describe different sessions.
struct LiveSession {
    id: u64,
    tunnel: String,
    peer: String,
    direction: String,
    /// When *this* session was authorized. The published `since_unix` is this fact and never the
    /// time of the publish: a session that survives a membership change did not start when its
    /// peer left, and the agent compares failures and payload growth against it (P1).
    since: u64,
}
/// The live sessions of this unit process, in the order they were authorized.
static ACTIVE: Mutex<Vec<LiveSession>> = Mutex::new(Vec::new());
static NEXT_MARK: AtomicU64 = AtomicU64::new(1);
static BYTES_FROM_PEER: AtomicU64 = AtomicU64::new(0);
static BYTES_TO_PEER: AtomicU64 = AtomicU64::new(0);
static STREAMS_TOTAL: AtomicU64 = AtomicU64::new(0);
static SESSIONS_TOTAL: AtomicU64 = AtomicU64::new(0);
/// Relayed streams that ended in error, with the newest one's time and a coarse kind. A stream
/// total alone cannot tell a completed transfer from a cut one (P1).
static STREAMS_FAILED: AtomicU64 = AtomicU64::new(0);
static LAST_STREAM_FAILURE: AtomicU64 = AtomicU64::new(0);
static LAST_STREAM_FAILURE_KIND: Mutex<&'static str> = Mutex::new("");
struct HealthState {
    tracker: crate::transport_health::HealthTracker,
    feed: crate::transport_health::LinkFeed,
}
static HEALTH: Mutex<Option<HealthState>> = Mutex::new(None);
/// The most recent carrier socket (fd and the peer it was connected to), for kernel TCP samples.
static CARRIER: Mutex<Option<(i32, std::net::SocketAddr)>> = Mutex::new(None);
static ROTATIONS: AtomicU64 = AtomicU64::new(0);
static LINK_SWITCHES: AtomicU64 = AtomicU64::new(0);
static LAST_ROTATION: AtomicU64 = AtomicU64::new(0);
static LAST_SWITCH: AtomicU64 = AtomicU64::new(0);
static PUBLISHER: std::sync::Once = std::sync::Once::new();
/// Where and since when the publisher writes, recorded once per process so a session transition
/// can republish `health.json` immediately instead of leaving the surface on the previous state.
static PUBLISHING: Mutex<Option<(PathBuf, u64)>> = Mutex::new(None);

pub const FILE: &str = "session.json";
pub const COUNTERS_FILE: &str = "counters.json";
pub const FAILURE_FILE: &str = "last_failure.json";
/// The datagram plane's operator-visible status (ADR-0046 amendment 2), written by
/// `udp_relay` only when the plane is configured and running.
pub const UDP_FILE: &str = "udp.json";
/// Transport health (ADR-0041), separate from Integrity (ADR-0028).
pub const HEALTH_FILE: &str = "health.json";
/// How often the unit rewrites `counters.json`.
pub const COUNTER_SECONDS: u64 = 5;

/// Connection-establishment stage, attached as `anyhow` context where a stage can fail, so a
/// failure is attributed to exactly one evidence tier (ADR-0024).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// TCP connect to the peer.
    Tcp,
    /// TLS 1.3 / Noise handshake: certificate chain, CRL, protocol, static key.
    SecureChannel,
    /// Peer certificate pin or URI SAN node identity.
    Identity,
    /// Protocol handshake: node ids, tunnel id and direction authorization.
    Authorization,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::SecureChannel => "secure_channel",
            Self::Identity => "identity",
            Self::Authorization => "authorization",
        }
    }
}

impl std::fmt::Display for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} stage failed", self.as_str())
    }
}

/// This process's start time as the kernel reports it, in clock ticks since boot (field 22 of
/// `/proc/self/stat`), or `None` when that field cannot be read. A PID can be reused, this value
/// cannot repeat while the machine is up, so every evidence file carries it and the agent accepts a
/// file only while the process holding its `pid` reports the same start.
///
/// `None` is published as `null` and readers refuse that file (`observe::owned`), which is the
/// conservative direction. A start time of `0` is *not* unknown: a process started within the first
/// clock tick after boot reports it, as PID 1 does on a fast-booting container host, and it is
/// published and read as the real value it is.
pub fn process_start() -> Option<u64> {
    // The writer and the reader must read field 22 the same way — one parse, in `observe`.
    std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|stat| crate::observe::start_from_stat(&stat))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn dir() -> Option<PathBuf> {
    std::env::var_os("RUNTIME_DIRECTORY")
        .map(|v| {
            PathBuf::from(
                v.to_string_lossy()
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .to_owned(),
            )
        })
        .filter(|p| p.is_absolute() && p.is_dir())
}

/// The systemd-provided runtime directory, when this process runs inside the unit. Shared with
/// `policy_status`, which publishes the ADR-0047 running snapshot the same way.
pub(crate) fn runtime_dir() -> Option<PathBuf> {
    dir()
}

/// Atomically publish one evidence file into the unit's runtime directory: write then rename, so a
/// reader never sees a partial document. The result is returned, not discarded — a publisher whose
/// write failed has to say so itself, because the file still holds the previous sample and only the
/// caller knows the new one never arrived. A failed write or rename leaves no temporary file
/// behind, so a permanently failing publisher does not accumulate them.
pub(crate) fn write_json(dir: &Path, name: &str, body: &serde_json::Value) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = dir.join(format!(".{name}.tmp"));
    if let Err(error) = std::fs::write(&tmp, body.to_string()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    // 0644 so the agent can read what the unit wrote; the runtime directory's 0750 is the boundary.
    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
    if let Err(error) = std::fs::rename(&tmp, dir.join(name)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

/// Publish one evidence file and report a failed write where an operator will see it. The first
/// failure of a streak and its recovery are printed, plus one reminder a minute: silence would
/// leave a frozen evidence file with no explanation anywhere, and printing every 5-second tick
/// would bury the line.
pub(crate) fn publish_or_report(
    dir: &Path,
    name: &str,
    body: &serde_json::Value,
    streak: &mut u64,
) {
    match write_json(dir, name, body) {
        Ok(()) => {
            if *streak > 0 {
                eprintln!(
                    "evidence: {name} published again after {} failed writes",
                    *streak
                );
                *streak = 0;
            }
        }
        Err(error) => {
            *streak += 1;
            if *streak == 1 || *streak % 60 == 0 {
                eprintln!(
                    "evidence: could not publish {name} ({error}); readers see its last successful sample"
                );
            }
        }
    }
}

fn write(dir: &Path, tunnel: &str, peer: &str, direction: &str, since: u64, count: u32) {
    let body = serde_json::json!({
        "state": "authorized",
        "authorized_sessions": count,
        "tunnel_id": tunnel,
        "peer_id": peer,
        "direction": direction,
        "pid": std::process::id(),
        "proc_start": process_start(),
        "since_unix": since,
    });
    let mut streak = 0;
    publish_or_report(dir, FILE, &body, &mut streak);
}

/// Count payload bytes relayed from the peer (tunnel → local side).
pub fn add_from_peer(n: usize) {
    BYTES_FROM_PEER.fetch_add(n as u64, Ordering::Relaxed);
}

/// Count payload bytes relayed to the peer (local side → tunnel).
pub fn add_to_peer(n: usize) {
    BYTES_TO_PEER.fetch_add(n as u64, Ordering::Relaxed);
}

/// Count one authorized multiplexed stream.
pub fn stream_opened() {
    STREAMS_TOTAL.fetch_add(1, Ordering::Relaxed);
}

/// Count one relayed stream that ended in error instead of reaching end of stream on both sides:
/// an idle timeout, a reset or a broken pipe. The bytes such a stream moved before it died stay
/// counted, so the byte counters alone cannot tell a cut transfer from a completed one; this record
/// is how the agent learns that the newest growth may belong to a transfer that then failed.
pub fn stream_failed(kind: &'static str) {
    STREAMS_FAILED.fetch_add(1, Ordering::Relaxed);
    LAST_STREAM_FAILURE.store(now(), Ordering::Relaxed);
    *LAST_STREAM_FAILURE_KIND
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = kind;
}

/// The stream-failure record as published, for tests that drive a real relay.
#[cfg(test)]
pub(crate) fn stream_failure_snapshot() -> (u64, Option<u64>, &'static str) {
    let at = LAST_STREAM_FAILURE.load(Ordering::Relaxed);
    (
        STREAMS_FAILED.load(Ordering::Relaxed),
        (at > 0).then_some(at),
        *LAST_STREAM_FAILURE_KIND
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
    )
}

fn counters_body(started: u64) -> serde_json::Value {
    let failed_at = LAST_STREAM_FAILURE.load(Ordering::Relaxed);
    let failed_kind = *LAST_STREAM_FAILURE_KIND
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    serde_json::json!({
        "counters_version": 1,
        "pid": std::process::id(),
        "proc_start": process_start(),
        "started_unix": started,
        "sampled_unix": now(),
        "interval_s": COUNTER_SECONDS,
        "units": "bytes",
        "bytes_from_peer": BYTES_FROM_PEER.load(Ordering::Relaxed),
        "bytes_to_peer": BYTES_TO_PEER.load(Ordering::Relaxed),
        "streams_total": STREAMS_TOTAL.load(Ordering::Relaxed),
        "sessions_total": SESSIONS_TOTAL.load(Ordering::Relaxed),
        // A stream that did not complete: how many, when the newest one failed, and in which way.
        // Null until the first failure, so a reader never mistakes "none recorded yet" for zero.
        "streams_failed": STREAMS_FAILED.load(Ordering::Relaxed),
        "last_stream_failure_unix": (failed_at > 0).then_some(failed_at),
        "last_stream_failure_kind": (!failed_kind.is_empty()).then_some(failed_kind),
    })
}

/// A make-before-break session rotation completed (ADR-0049). Counted as an event; it does not
/// by itself say anything about link quality.
pub fn rotation_completed() {
    ROTATIONS.fetch_add(1, Ordering::Relaxed);
    LAST_ROTATION.store(now(), Ordering::Relaxed);
}

/// The dialing loop moved to a different configured link (failover or failback, ADR-0039).
pub fn link_switched() {
    LINK_SWITCHES.fetch_add(1, Ordering::Relaxed);
    LAST_SWITCH.store(now(), Ordering::Relaxed);
}

fn events_body() -> serde_json::Value {
    let opt = |v: u64| (v > 0).then_some(v);
    serde_json::json!({
        "rotations_total": ROTATIONS.load(Ordering::Relaxed),
        "link_switches_total": LINK_SWITCHES.load(Ordering::Relaxed),
        "last_rotation_unix": opt(LAST_ROTATION.load(Ordering::Relaxed)),
        "last_link_switch_unix": opt(LAST_SWITCH.load(Ordering::Relaxed)),
    })
}

/// Remember the newest carrier socket so the sampler can read its kernel TCP state. Called when a
/// tunnel socket is tuned. The fd is only ever read (`TCP_INFO`), never written or closed, and a
/// sample is accepted only while `getpeername` still returns the recorded peer, so a closed and
/// reused descriptor is detected instead of misread.
pub fn register_carrier(fd: i32, peer: std::net::SocketAddr) {
    *CARRIER.lock().unwrap_or_else(|e| e.into_inner()) = Some((fd, peer));
    if let Some(h) = HEALTH.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        h.feed.reset();
    }
}

fn clear_carrier() {
    *CARRIER.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(target_os = "linux")]
fn read_tcp_info(
    fd: i32,
    peer: std::net::SocketAddr,
) -> Option<crate::transport_health::LinkSample> {
    use std::time::Duration;
    // SAFETY: zeroed sockaddr_storage/tcp_info are valid plain-data buffers; lengths are passed
    // by pointer with their exact sizes; the calls only read socket state.
    unsafe {
        let mut ss: libc::sockaddr_storage = std::mem::zeroed();
        let mut sl = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
        if libc::getpeername(fd, (&mut ss as *mut libc::sockaddr_storage).cast(), &mut sl) != 0 {
            return None;
        }
        let actual = match ss.ss_family as libc::c_int {
            libc::AF_INET => {
                let a = &*(&ss as *const libc::sockaddr_storage).cast::<libc::sockaddr_in>();
                std::net::SocketAddr::from((
                    std::net::Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr)),
                    u16::from_be(a.sin_port),
                ))
            }
            libc::AF_INET6 => {
                let a = &*(&ss as *const libc::sockaddr_storage).cast::<libc::sockaddr_in6>();
                std::net::SocketAddr::from((
                    std::net::Ipv6Addr::from(a.sin6_addr.s6_addr),
                    u16::from_be(a.sin6_port),
                ))
            }
            _ => return None,
        };
        if actual != peer {
            return None;
        }
        let mut info: libc::tcp_info = std::mem::zeroed();
        let mut len = std::mem::size_of::<libc::tcp_info>() as libc::socklen_t;
        if libc::getsockopt(
            fd,
            libc::IPPROTO_TCP,
            libc::TCP_INFO,
            (&mut info as *mut libc::tcp_info).cast(),
            &mut len,
        ) != 0
        {
            return None;
        }
        // An older kernel returns a shorter struct; the fields used here need the newer layout.
        if (len as usize) < std::mem::offset_of!(libc::tcp_info, tcpi_busy_time) + 8 {
            return None;
        }
        Some(crate::transport_health::LinkSample {
            at: Duration::from_secs(now()),
            rtt: Duration::from_micros(u64::from(info.tcpi_rtt)),
            retrans_total: info.tcpi_total_retrans,
            bytes_acked: info.tcpi_bytes_acked,
            busy: Duration::from_micros(info.tcpi_busy_time),
        })
    }
}

#[cfg(not(target_os = "linux"))]
fn read_tcp_info(_: i32, _: std::net::SocketAddr) -> Option<crate::transport_health::LinkSample> {
    None
}

/// Take one kernel sample of the current carrier and feed the health model. No carrier, no
/// session or an unreadable socket feeds nothing, so quality stays Unknown.
fn sample_link() {
    let active = !ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
    let carrier = *CARRIER.lock().unwrap_or_else(|e| e.into_inner());
    let (true, Some((fd, peer))) = (active, carrier) else {
        return;
    };
    let Some(sample) = read_tcp_info(fd, peer) else {
        return;
    };
    let mut g = HEALTH.lock().unwrap_or_else(|e| e.into_inner());
    let h = g.get_or_insert_with(new_health);
    h.feed.observe(sample);
}

fn new_health() -> HealthState {
    HealthState {
        tracker: crate::transport_health::HealthTracker::new(
            crate::transport_health::Thresholds::default(),
        ),
        feed: crate::transport_health::LinkFeed::new(),
    }
}

/// Health of the link as the unit can honestly state it. Quality comes only from kernel TCP
/// samples of the carrier socket (smoothed RTT, retransmitting intervals, delivery rate while
/// busy); with none, an authorized session reports `authenticated` and the numbers are null.
/// Not Integrity.
///
/// `at_unix` is the wall-clock second this report is judged at. Every
/// [`crate::transport_health::LinkSample`] stamps its `at` from the same wall clock, so staleness
/// must be measured in that base: an elapsed-since-start value here would sit below every sample
/// stamp, `saturating_sub` would yield zero, and a sample from an hour ago would be published as
/// current.
fn health_body(at_unix: u64) -> serde_json::Value {
    use crate::transport_health::{HealthState as S, Phase};
    let active = !ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
    let phase = if active {
        Phase::Authenticated
    } else if SESSIONS_TOTAL.load(Ordering::Relaxed) > 0 {
        Phase::Down
    } else {
        Phase::Connecting
    };
    let mut guard = HEALTH.lock().unwrap_or_else(|e| e.into_inner());
    let h = guard.get_or_insert_with(new_health);
    let elapsed = std::time::Duration::from_secs(at_unix);
    let throttled = h.feed.watch.throttled_rate();
    let r = h
        .tracker
        .evaluate_with(elapsed, phase, &h.feed.rtt, &h.feed.probes, None, throttled);
    let state = match r.state {
        S::Connecting => "connecting",
        S::Connected => "connected",
        S::Authenticated => "authenticated",
        S::Healthy => "healthy",
        S::Degraded => "degraded",
        S::Recovering => "recovering",
        S::Unavailable => "unavailable",
    };
    serde_json::json!({
        "health_version": 1,
        "pid": std::process::id(),
        "proc_start": process_start(),
        "sampled_unix": at_unix,
        "state": state,
        "reasons": r.reasons,
        "rtt_ms": r.rtt_ms,
        "jitter_ms": r.jitter_ms,
        "probe_loss": r.probe_loss,
        "loss_basis": "share of sampling intervals with TCP retransmissions",
        "rtt_basis": "kernel smoothed RTT of the carrier socket",
        "throttled_rate_bps": throttled,
        "events": events_body(),
    })
}

/// Start (once per process) the task that rewrites `counters.json`. A no-op outside a systemd
/// unit (no `RUNTIME_DIRECTORY`). Must be called inside a Tokio runtime.
pub fn start_publisher() {
    let Some(d) = dir() else { return };
    PUBLISHER.call_once(|| {
        let started = now();
        *PUBLISHING.lock().unwrap_or_else(|e| e.into_inner()) = Some((d.clone(), started));
        let mut counters_streak = 0;
        let mut health_streak = 0;
        publish_or_report(
            &d,
            COUNTERS_FILE,
            &counters_body(started),
            &mut counters_streak,
        );
        publish_or_report(&d, HEALTH_FILE, &health_body(now()), &mut health_streak);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(COUNTER_SECONDS));
            loop {
                tick.tick().await;
                sample_link();
                publish_or_report(
                    &d,
                    COUNTERS_FILE,
                    &counters_body(started),
                    &mut counters_streak,
                );
                publish_or_report(&d, HEALTH_FILE, &health_body(now()), &mut health_streak);
            }
        });
    });
}

/// Republish `health.json` for the unit's current session state. The periodic publisher only runs
/// every [`COUNTER_SECONDS`]; a link that appeared or disappeared in between would otherwise be
/// described by a state that is no longer true — an operator surface claiming a live authorized
/// session after the exit side is gone, or reporting a working link as still `connecting`.
/// Outside a systemd unit (no publisher, no runtime directory) this is a no-op.
fn publish_health_now() {
    let target = PUBLISHING.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some((d, _)) = target else { return };
    let mut streak = 0;
    publish_or_report(&d, HEALTH_FILE, &health_body(now()), &mut streak);
}

/// Record the stage of a failed connection attempt, if the error carries one. Only the stage
/// name, time and process id are written; the error text (which may hold addresses) is not.
pub fn record_failure(error: &anyhow::Error) {
    let Some(stage) = error.downcast_ref::<Stage>() else {
        return;
    };
    if let Some(d) = dir() {
        let mut streak = 0;
        publish_or_report(
            &d,
            FAILURE_FILE,
            &serde_json::json!({
                "stage": stage.as_str(),
                "at_unix": now(),
                "pid": std::process::id(),
                "proc_start": process_start(),
            }),
            &mut streak,
        );
    }
}

/// Held for the lifetime of one authorized session.
pub struct SessionMark {
    id: u64,
}

impl SessionMark {
    pub fn open(tunnel: &str, peer: &str, direction: impl std::fmt::Debug) -> Self {
        let direction = format!("{direction:?}").to_lowercase();
        let id = NEXT_MARK.fetch_add(1, Ordering::Relaxed);
        let since = now();
        SESSIONS_TOTAL.fetch_add(1, Ordering::Relaxed);
        {
            let mut live = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            live.push(LiveSession {
                id,
                tunnel: tunnel.to_owned(),
                peer: peer.to_owned(),
                direction: direction.clone(),
                since,
            });
            let count = count(&live);
            if let Some(d) = dir() {
                write(&d, tunnel, peer, &direction, since, count);
            }
        }
        // The link is authenticated from this moment; do not keep advertising the state that was
        // true before it existed (ADR-0041: the surface describes the link, not the last tick).
        publish_health_now();
        Self { id }
    }
}

/// `authorized_sessions` is a `u32` in the published record; a unit cannot hold more sessions than
/// this, so the conversion never truncates in practice.
fn count(live: &[LiveSession]) -> u32 {
    u32::try_from(live.len()).unwrap_or(u32::MAX)
}

impl Drop for SessionMark {
    fn drop(&mut self) {
        {
            let mut live = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(position) = live.iter().position(|session| session.id == self.id) {
                live.remove(position);
            }
            if live.is_empty() {
                clear_carrier();
            }
            if let Some(d) = dir() {
                // The identity and the count come from the same set of sessions that are still held:
                // this mark is gone, so the record may only describe a survivor, and if there is no
                // survivor there is no record. Publishing this mark's own ids here would name a
                // session that has ended next to a count that does not include it.
                match live.first() {
                    Some(survivor) => write(
                        &d,
                        &survivor.tunnel,
                        &survivor.peer,
                        &survivor.direction,
                        // The survivor's own start, not the moment its peer left.
                        survivor.since,
                        count(&live),
                    ),
                    None => {
                        let _ = std::fs::remove_file(d.join(FILE));
                    }
                }
            }
        }
        // The session is gone: publish that before anyone reads the file, so a dead link is never
        // reported with the state it had while the session existed.
        publish_health_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_open_and_clear_the_file_and_failures_carry_only_the_stage() {
        let d = std::env::temp_dir().join(format!("baft-sess-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // SAFETY: single test touching this variable in this module.
        unsafe { std::env::set_var("RUNTIME_DIRECTORY", &d) };
        let a = SessionMark::open("t1", "abroad", "Direct");
        let v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(d.join(FILE)).unwrap()).unwrap();
        assert_eq!(v["state"], "authorized");
        assert_eq!(v["authorized_sessions"], 1);
        assert_eq!(v["peer_id"], "abroad");
        assert_eq!(v["pid"], std::process::id());
        let b = SessionMark::open("t1", "abroad", "Direct");
        drop(a);
        assert!(d.join(FILE).exists());
        drop(b);
        assert!(!d.join(FILE).exists());

        let staged = anyhow::anyhow!("handshake with 192.0.2.7 failed").context(Stage::Identity);
        record_failure(&staged.context("outer"));
        let text = std::fs::read_to_string(d.join(FAILURE_FILE)).unwrap();
        let f: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(f["stage"], "identity");
        assert!(!text.contains("192.0.2.7"), "{text}");
        std::fs::remove_file(d.join(FAILURE_FILE)).unwrap();
        record_failure(&anyhow::anyhow!("no stage"));
        assert!(!d.join(FAILURE_FILE).exists());

        add_from_peer(10);
        add_to_peer(3);
        stream_opened();
        let c = counters_body(1);
        assert!(c["bytes_from_peer"].as_u64().unwrap() >= 10);
        assert!(c["bytes_to_peer"].as_u64().unwrap() >= 3);
        assert_eq!(c["units"], "bytes");
        // Health: no session left -> unavailable; with a session -> authenticated and quality
        // stays unknown (null), never healthy without samples.
        let down = health_body(now());
        assert_eq!(down["state"], "unavailable");
        let live = SessionMark::open("t1", "abroad", "Direct");
        let up = health_body(now());
        assert_eq!(up["state"], "authenticated");
        assert!(up["rtt_ms"].is_null() && up["jitter_ms"].is_null() && up["probe_loss"].is_null());
        drop(live);
        // Events are counted and timestamped; they are not a quality signal.
        rotation_completed();
        link_switched();
        let ev = health_body(now())["events"].clone();
        assert!(ev["rotations_total"].as_u64().unwrap() >= 1);
        assert!(ev["link_switches_total"].as_u64().unwrap() >= 1);
        assert!(ev["last_rotation_unix"].is_u64() && ev["last_link_switch_unix"].is_u64());

        // `since_unix` is a fact about the session, not about the publish: when one session ends, the
        // survivor must keep the start it was authorized at. Restamping it with the time of the
        // write made every session look freshly established and let the agent treat a failure on a
        // live session as older than the session itself.
        let read_since = || -> u64 {
            let v: serde_json::Value =
                serde_json::from_slice(&std::fs::read(d.join(FILE)).unwrap()).unwrap();
            v["since_unix"].as_u64().unwrap()
        };
        let first = SessionMark::open("t1", "one", "Direct");
        let first_since = read_since();
        // The stamp has one-second resolution; sleep past it so a restamp is visible.
        std::thread::sleep(std::time::Duration::from_millis(1_100));
        let survivor = SessionMark::open("t1", "two", "Direct");
        let survivor_since = read_since();
        assert!(
            survivor_since > first_since,
            "the second session started later"
        );
        // Cross a second boundary again: a restamp on drop would now store a different value, so the
        // assertion below detects it rather than relying on the two writes landing in one second.
        std::thread::sleep(std::time::Duration::from_millis(1_100));
        drop(first);
        assert_eq!(
            read_since(),
            survivor_since,
            "the surviving session did not start when its peer left"
        );
        drop(survivor);
        unsafe { std::env::remove_var("RUNTIME_DIRECTORY") };
    }

    /// A write that cannot happen is an error, not a silent no-op: the datagram publisher has to
    /// report it, and a reader must never be handed a document that was never written.
    #[test]
    fn a_failed_publish_is_an_error_and_leaves_nothing_behind() {
        let d = std::env::temp_dir().join(format!("baft-publish-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::create_dir(d.join("blocked.json")).unwrap();
        assert!(write_json(&d, "blocked.json", &serde_json::json!({"ok": true})).is_err());
        assert!(!d.join("blocked.json").is_file());
        assert!(
            !d.join(".blocked.json.tmp").exists(),
            "a failed publish must not leave its temporary file behind"
        );
        assert!(write_json(&d, "ok.json", &serde_json::json!({"ok": true})).is_ok());
        assert!(d.join("ok.json").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `LinkSample.at` is stamped from the wall clock, so the freshness check has to run on that
    /// clock too. An elapsed-since-start value sits below every sample stamp, `saturating_sub`
    /// yields zero, and a sample from an hour ago is published as current — the surface then
    /// claims a live RTT for a link that stopped producing samples.
    #[test]
    fn a_stale_rtt_sample_is_not_published_as_current() {
        let mut g = HEALTH.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = new_health();
        h.feed.rtt.record(
            std::time::Duration::from_millis(12),
            std::time::Duration::from_secs(now().saturating_sub(3600)),
        );
        *g = Some(h);
        drop(g);

        let body = health_body(now());
        HEALTH.lock().unwrap_or_else(|e| e.into_inner()).take();
        assert!(
            body["rtt_ms"].is_null() && body["jitter_ms"].is_null(),
            "an hour-old sample must not be reported as current: {body}"
        );
    }

    /// A stream that dies is not a stream that completed: the unit publishes the count, the time
    /// and the kind, so the agent can stop calling the data path healthy when the newest transfer
    /// failed. `counters_version` stays 1: the file only gains keys, which older readers ignore.
    #[test]
    fn a_failed_stream_is_counted_with_its_kind_and_time() {
        let (before, _, _) = stream_failure_snapshot();
        stream_failed("idle_timeout");
        let (after, at, kind) = stream_failure_snapshot();
        assert!(after > before, "the failure counter moves");
        assert!(
            at.is_some_and(|t| t <= now()),
            "stamped, never in the future"
        );
        assert_eq!(kind, "idle_timeout");
        let c = counters_body(1);
        assert_eq!(c["counters_version"], 1);
        assert!(c["streams_failed"].as_u64().unwrap() >= 1);
        assert_eq!(c["last_stream_failure_kind"], "idle_timeout");
        assert!(c["last_stream_failure_unix"].is_u64());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tcp_info_is_read_only_while_the_peer_matches() {
        use std::os::fd::AsRawFd;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let c = std::net::TcpStream::connect(addr).unwrap();
        let (_s, _) = l.accept().unwrap();
        let sample = read_tcp_info(c.as_raw_fd(), addr).expect("sample");
        assert!(sample.busy >= std::time::Duration::ZERO);
        // A different recorded peer (a reused descriptor) must not be sampled.
        let other: std::net::SocketAddr = "127.0.0.1:9".parse().unwrap();
        assert!(read_tcp_info(c.as_raw_fd(), other).is_none());
        // An invalid descriptor yields nothing.
        assert!(read_tcp_info(-1, addr).is_none());
    }
}
