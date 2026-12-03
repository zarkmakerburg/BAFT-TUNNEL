//! Agent-side reading of the evidence a running unit publishes in its runtime directory
//! (`session_status`, ADR-0024). Read-only. Every file is checked (regular file, small, valid
//! JSON, written by a live process and, when the unit's main PID is known, by that process);
//! anything that fails a check is treated as absent, so Unknown is never upgraded.
use std::path::Path;

use serde_json::{Value, json};

use crate::session_status::{
    COUNTERS_FILE, FAILURE_FILE, FILE as SESSION_FILE, HEALTH_FILE, UDP_FILE,
};

const MAX_FILE: u64 = 4096;

/// Evidence read from one runtime directory at one moment.
#[derive(Default)]
pub struct Evidence {
    pub session: Option<Value>,
    pub counters: Option<Value>,
    pub failure: Option<Value>,
    pub health: Option<Value>,
    /// The datagram plane's status (ADR-0046 amendment 2); absent unless the plane runs.
    pub udp: Option<Value>,
}

/// Whether an evidence timestamp can support a claim about *now*. It must not be in the future —
/// `now.saturating_sub(t)` is zero for a future stamp, so a backward clock step (or a corrupt
/// file) would otherwise read as the freshest possible evidence — and it must be inside `window`.
/// The same rule is the reason health (#610), policy (#611) and fleet (#612) reject future stamps;
/// a counter sample that fails it cannot prove a data path either.
pub fn recent(at: u64, now: u64, window: u64) -> bool {
    at <= now && now - at <= window
}

fn alive(pid: u64) -> bool {
    pid > 0 && Path::new("/proc").join(pid.to_string()).is_dir()
}

fn read_json(dir: &Path, name: &str) -> Option<Value> {
    let path = dir.join(name);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    // Bounded even if the file grows between the size check and the read.
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(std::fs::File::open(path).ok()?, MAX_FILE + 1),
        &mut bytes,
    )
    .ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn owned(v: &Value, expected_pid: Option<u32>) -> bool {
    let Some(pid) = v["pid"].as_u64() else {
        return false;
    };
    alive(pid) && expected_pid.is_none_or(|e| u64::from(e) == pid)
}

/// Read the unit's evidence. `expected_pid` is the unit's main PID when systemd reported it.
pub fn read(dir: &Path, expected_pid: Option<u32>) -> Evidence {
    Evidence {
        session: read_json(dir, SESSION_FILE)
            .filter(|v| v["state"] == "authorized" && owned(v, expected_pid)),
        counters: read_json(dir, COUNTERS_FILE)
            .filter(|v| v["counters_version"] == 1 && owned(v, expected_pid)),
        // A failure from an earlier process is still history; it is reported with its time.
        failure: read_json(dir, FAILURE_FILE).filter(|v| v["stage"].is_string()),
        health: read_json(dir, HEALTH_FILE)
            .filter(|v| v["health_version"] == 1 && owned(v, expected_pid)),
        udp: read_json(dir, UDP_FILE).filter(|v| v["udp_version"] == 1 && owned(v, expected_pid)),
    }
}

/// One reading of the unit's cumulative counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrafficSample {
    pub t: u64,
    pub pid: u64,
    pub from_peer: u64,
    pub to_peer: u64,
}

pub fn sample(counters: &Value) -> Option<TrafficSample> {
    Some(TrafficSample {
        t: counters["sampled_unix"].as_u64()?,
        pid: counters["pid"].as_u64()?,
        from_peer: counters["bytes_from_peer"].as_u64()?,
        to_peer: counters["bytes_to_peer"].as_u64()?,
    })
}

/// Rates between consecutive samples of the same process. A restart (new PID) or a counter that
/// went backwards starts a new series instead of producing a bogus rate.
pub fn rates(samples: &[TrafficSample]) -> Vec<Value> {
    samples
        .windows(2)
        .filter_map(|w| {
            let (a, b) = (w[0], w[1]);
            if a.pid != b.pid || b.t <= a.t || b.from_peer < a.from_peer || b.to_peer < a.to_peer {
                return None;
            }
            let window = (b.t - a.t) as f64;
            Some(json!({
                "t": b.t,
                "window_s": b.t - a.t,
                "from_peer_bps": (b.from_peer - a.from_peer) as f64 / window,
                "to_peer_bps": (b.to_peer - a.to_peer) as f64 / window,
            }))
        })
        .collect()
}

/// The latest sample time at which payload had grown in *both* directions, the strongest data-path
/// signal the agent can observe without payload. A short echo can straddle two sampling windows, so
/// growth in each direction within `BIDIRECTIONAL_SLACK_S` of the other counts as one exchange;
/// every such pair is considered, so later one-way growth never hides an earlier exchange.
pub fn last_bidirectional(samples: &[TrafficSample]) -> Option<u64> {
    const BIDIRECTIONAL_SLACK_S: u64 = 10;
    let mut last: Option<u64> = None;
    for pid in samples
        .iter()
        .map(|x| x.pid)
        .collect::<std::collections::BTreeSet<_>>()
    {
        let mut from: Vec<u64> = Vec::new();
        let mut to: Vec<u64> = Vec::new();
        for w in samples.windows(2) {
            if w[0].pid == pid && w[1].pid == pid {
                if w[1].from_peer > w[0].from_peer {
                    from.push(w[1].t);
                }
                if w[1].to_peer > w[0].to_peer {
                    to.push(w[1].t);
                }
            }
        }
        // Counter samples carry wall-clock timestamps, which can step backward, so `to` is not
        // necessarily in sample order. The pairing below assumes it is ordered.
        to.sort_unstable();
        // Pair every growth in one direction with the nearest growth of the other direction. The
        // newest sample of each direction alone is not enough: a later one-way burst would hide an
        // earlier in-slack exchange, so the strongest data-path signal would be lost. `to` is in
        // sample order, so the candidate is the last one not beyond the slack.
        for f in &from {
            let cut = to.partition_point(|t| *t <= f.saturating_add(BIDIRECTIONAL_SLACK_S));
            if let Some(t) = cut.checked_sub(1).map(|i| to[i]) {
                if t.saturating_add(BIDIRECTIONAL_SLACK_S) >= *f {
                    let at = (*f).max(t);
                    last = Some(last.map_or(at, |cur: u64| cur.max(at)));
                }
            }
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: u64, pid: u64, from_peer: u64, to_peer: u64) -> TrafficSample {
        TrafficSample {
            t,
            pid,
            from_peer,
            to_peer,
        }
    }

    #[test]
    fn recent_rejects_a_future_stamp_and_respects_the_window() {
        assert!(recent(100, 100, 60), "exactly now is current");
        assert!(recent(40, 100, 60), "inside the window is current");
        assert!(recent(40, 100, 60) && recent(41, 100, 59));
        assert!(!recent(39, 100, 60), "outside the window is not current");
        assert!(
            !recent(101, 100, 60),
            "a stamp from the future must never read as age zero"
        );
        assert!(!recent(100 + 3_600, 100, 60));
    }

    #[test]
    fn rates_skip_restarts_and_resets() {
        let list = [
            s(10, 1, 0, 0),
            s(15, 1, 500, 100),
            s(20, 2, 0, 0),
            s(25, 2, 50, 0),
        ];
        let r = rates(&list);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["from_peer_bps"], 100.0);
        assert_eq!(r[0]["to_peer_bps"], 20.0);
        assert_eq!(r[1]["t"], 25);
        assert_eq!(last_bidirectional(&list), Some(15));
        assert_eq!(last_bidirectional(&list[2..]), None);
    }

    #[test]
    fn an_exchange_split_across_two_windows_still_counts() {
        let split = [s(10, 1, 0, 0), s(15, 1, 0, 100), s(20, 1, 100, 100)];
        assert_eq!(last_bidirectional(&split), Some(20));
        let far = [s(10, 1, 0, 0), s(15, 1, 0, 100), s(60, 1, 100, 100)];
        assert_eq!(last_bidirectional(&far), None);
    }

    #[test]
    fn a_later_one_way_sample_keeps_the_earlier_in_window_exchange() {
        // Both directions grew at 15 (an echo), then only the upload side kept growing. The last
        // bidirectional exchange is still the one at 15, even though the newest growth of the two
        // directions is 45 s apart (60 - 15), which is outside the pairing slack.
        let echo_then_upload = [s(10, 1, 0, 0), s(15, 1, 100, 100), s(60, 1, 100, 200)];
        assert_eq!(last_bidirectional(&echo_then_upload), Some(15));
        // A one-way series is still no evidence, however long it runs.
        let one_way = [s(10, 1, 0, 0), s(15, 1, 0, 100), s(60, 1, 0, 200)];
        assert_eq!(last_bidirectional(&one_way), None);
    }

    #[test]
    fn wall_clock_steps_do_not_hide_an_exchange() {
        // The publisher timestamps samples from the wall clock, which can move backward.
        let stepped = [
            s(100, 1, 0, 0),
            s(120, 1, 100, 100),
            s(100, 1, 100, 200),
            s(105, 1, 100, 300),
        ];
        assert_eq!(last_bidirectional(&stepped), Some(120));
    }

    #[test]
    fn evidence_needs_a_live_owner_and_small_regular_files() {
        let d = std::env::temp_dir().join(format!("baft-observe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let me = std::process::id();
        std::fs::write(
            d.join(SESSION_FILE),
            json!({"state": "authorized", "pid": me}).to_string(),
        )
        .unwrap();
        std::fs::write(
            d.join(COUNTERS_FILE),
            json!({"counters_version": 1, "pid": u32::MAX}).to_string(),
        )
        .unwrap();
        let e = read(&d, None);
        assert!(e.session.is_some());
        assert!(e.counters.is_none(), "dead writer must not count");
        assert!(read(&d, Some(me + 1)).session.is_none(), "PID mismatch");
        std::fs::write(d.join(SESSION_FILE), "x".repeat(5000)).unwrap();
        assert!(read(&d, None).session.is_none());
        // The datagram plane's file is gated the same way: version, then owner.
        std::fs::write(
            d.join(UDP_FILE),
            json!({"udp_version": 1, "pid": me, "state": "serving"}).to_string(),
        )
        .unwrap();
        assert!(read(&d, None).udp.is_some());
        assert!(
            read(&d, Some(me + 1)).udp.is_none(),
            "another process's plane"
        );
        std::fs::write(
            d.join(UDP_FILE),
            json!({"udp_version": 2, "pid": me, "state": "serving"}).to_string(),
        )
        .unwrap();
        assert!(read(&d, None).udp.is_none(), "unknown version");
        let _ = std::fs::remove_dir_all(&d);
    }
}
