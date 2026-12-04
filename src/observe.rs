//! Agent-side reading of the evidence a running unit publishes in its runtime directory
//! (`session_status`, ADR-0024). Read-only. Every file is checked (regular file, small, valid
//! JSON, written by the unit's own process); anything that fails a check is treated as absent, so
//! Unknown is never upgraded.
//!
//! Identity is not liveness. The reader knows which process the unit's records belong to because
//! systemd reports the unit's main PID; only that PID is accepted, and only while the record's
//! `proc_start` equals the start time the kernel reports for that process now. A PID the unit held
//! can be reused by an unrelated process after the unit stops, and a record left behind then names
//! a process that is alive but is not the one that wrote it. That holds in both directions in time:
//! an owner looked up before the records were read is not trusted after the fact, and a killed
//! process that has not been reaped yet is not a running unit. Unknown identity attributes nothing.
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

/// The fields of one `/proc/<pid>/stat` line after the command name. The name is parenthesised and
/// may itself contain spaces or parentheses, so the boundary is the last `)`, never the first.
fn after_name(stat: &str) -> Option<&str> {
    stat.get(stat.rfind(')')? + 1..)
}

/// Field 22 of `/proc/<pid>/stat`: the process start time, in clock ticks since boot.
pub(crate) fn start_from_stat(stat: &str) -> Option<u64> {
    after_name(stat)?.split_whitespace().nth(19)?.parse().ok()
}

/// Field 3 of `/proc/<pid>/stat`: the process state.
fn state_from_stat(stat: &str) -> Option<char> {
    after_name(stat)?.split_whitespace().next()?.chars().next()
}

/// The start time of the process that holds `pid` now, or `None` when no process can be the unit
/// behind that PID. A zombie (`Z`) or dead (`X`) entry is not a running unit: a unit killed without
/// being reaped still answers for its PID and its old start time, so its last records would
/// otherwise describe a unit that is gone.
pub(crate) fn live_start(pid: u64) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    if matches!(state_from_stat(&stat), Some('Z' | 'X')) {
        return None;
    }
    start_from_stat(&stat)

/// Whether an evidence timestamp can support a claim about *now*. It must not be in the future —
/// `now.saturating_sub(t)` is zero for a future stamp, so a backward clock step (or a corrupt
/// file) would otherwise read as the freshest possible evidence — and it must be inside `window`.
/// The same rule is the reason health (#610), policy (#611) and fleet (#612) reject future stamps;
/// a counter sample that fails it cannot prove a data path either.
pub fn recent(at: u64, now: u64, window: u64) -> bool {
    at <= now && now - at <= window
}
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

/// The kernel's start time of `pid`, in clock ticks since boot (field 22 of `/proc/<pid>/stat`). A
/// PID can be reused over time; this value cannot repeat while the machine is up, so a record that
/// carries it names one process and not the next holder of the same PID.
pub(crate) fn started_ticks(pid: u64) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    start_from_stat(&stat)
}

/// Whether `v` is this unit's own evidence. The caller must know which process the unit's records
/// belong to — the main PID systemd reports — and that process must be alive and must report the
/// same kernel start time the record names. A live writer alone is not identity: after the unit
/// stops, its PID can be reused by any process, and the records it left behind would otherwise name
/// a live process that never wrote them. Unknown identity therefore fails closed, and so does a
/// record written before this field existed.
fn owned(v: &Value, owner: Option<&Owner>) -> bool {
    judge(v, owner, live_start(v["pid"].as_u64().unwrap_or(0)))
}

/// The identity rule itself, with the kernel's current answer for the record's PID supplied by the
/// caller.
///
/// A start time of `0` is a value the kernel reports: a process started within the first clock tick
/// after boot has field 22 equal to `0`, and that is what PID 1 looks like on a fast-booting
/// container or VM host. So the identity claim is the field's *presence*, never a non-zero
/// sentinel — a writer that cannot read `/proc` publishes `null`, which no reader accepts. Both
/// halves are still checked: the per-read snapshot and the kernel's answer now must each repeat the
/// record's own value, so a `0` is believed only for a process the kernel really reports as having
/// started at tick 0.
fn judge(v: &Value, owner: Option<&Owner>, live: Option<u64>) -> bool {
    let Some(owner) = owner else {
        return false;
    };
    let (Some(pid), Some(start)) = (v["pid"].as_u64(), v["proc_start"].as_u64()) else {
        return false;
    };
    // The owner is a snapshot taken before the records were read, and that snapshot is not enough.
    // A unit killed in between leaves its records behind; once the kernel has handed the PID to
    // another process, the record's start time still matches the dead owner while the PID now
    // names a live stranger. So the kernel's answer *now* must repeat the record's own start time,
    // which also refuses a writer that has died and has not been reaped yet.
    pid == u64::from(owner.pid) && owner.start == Some(start) && live == Some(start)
}

/// The process one read attributes records to: the caller's main PID and that PID's start time,
/// read **once** so every record in the same snapshot is judged against one generation. Reading it
/// per record would let the unit die and its PID be reused between two checks of one read, and then
/// the session could match the old process while the counters matched the new one. The snapshot
/// alone is still not proof: `owned` also requires the kernel to report the same start time for the
/// PID when the record is checked, so a generation that has ended cannot vouch for its successor.
pub(crate) struct Owner {
    pid: u32,
    start: Option<u64>,
}

fn owner_of(expected_pid: Option<u32>) -> Option<Owner> {
    let pid = expected_pid?;
    Some(Owner {
        pid,
        start: started_ticks(u64::from(pid)),
    })
}

/// Read the unit's evidence. `expected_pid` is the unit's main PID when systemd reported it.
pub fn read(dir: &Path, expected_pid: Option<u32>) -> Evidence {
    let owner = owner_of(expected_pid);
    let o = owner.as_ref();
    Evidence {
        // The session record is an identity claim: it is evidence only when the reader knows which
        // process must have written it. `owned` fails closed without the unit's main PID — and,
        // unlike liveness alone, it also requires that process's kernel start time — because
        // `session.json` outlives a `SIGKILL`ed unit, and a recycled PID would otherwise become
        // this unit's `session_authorized` / `carrying_traffic`, a passing session tier and a
        // `data_path` claim. Counters, health and the datagram plane are judged the same way.
        session: read_json(dir, SESSION_FILE).filter(|v| v["state"] == "authorized" && owned(v, o)),
        counters: read_json(dir, COUNTERS_FILE)
            .filter(|v| v["counters_version"] == 1 && owned(v, o)),
        // A failure from an earlier process is still history; it is reported with its time.
        failure: read_json(dir, FAILURE_FILE).filter(|v| v["stage"].is_string()),
        health: read_json(dir, HEALTH_FILE).filter(|v| v["health_version"] == 1 && owned(v, o)),
        udp: read_json(dir, UDP_FILE).filter(|v| v["udp_version"] == 1 && owned(v, o)),
    }
}

/// The identity (`pid`, `proc_start`) the unit's counters name, without any ownership check. The
/// agent uses it only to notice that the process publishing for this instance has changed — a
/// restart, or a PID that now belongs to another process — so it can ask systemd again; the value is
/// not evidence and proves nothing about the writer.
pub fn published_identity(dir: &Path) -> (Option<u32>, Option<u64>) {
    let Some(counters) = read_json(dir, COUNTERS_FILE) else {
        return (None, None);
    };
    (
        counters["pid"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok()),
        counters["proc_start"].as_u64(),
    )
}

/// One reading of the unit's cumulative counters, with the process generation that published it.
///
/// The PID alone is not the writer: the kernel can hand a stopped unit's PID to another process, and
/// the second generation's counters start again from zero. A sample therefore carries the same
/// `proc_start` every runtime record does, and a series, a rate or an exchange is only ever formed
/// from samples whose `(pid, proc_start)` agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrafficSample {
    pub t: u64,
    pub pid: u64,
    /// The writer's start time, field 22 of `/proc/<pid>/stat` in clock ticks since boot.
    pub proc_start: u64,
    pub from_peer: u64,
    pub to_peer: u64,
}

impl TrafficSample {
    /// The process generation that wrote this sample.
    fn generation(&self) -> (u64, u64) {
        (self.pid, self.proc_start)
    }
}

/// The process generation a counters record names, or `None` when it names none. A PID without a
/// start time cannot say which holder of that PID wrote the bytes; the field's presence is that
/// claim, and `0` is a start time the kernel reports for a process started within the first clock
/// tick after boot, so it is a generation like any other.
pub fn published_generation(counters: &Value) -> Option<(u64, u64)> {
    Some((counters["pid"].as_u64()?, counters["proc_start"].as_u64()?))
}

/// The samples written by one process generation, and nothing else. `generation` is the identity a
/// live counters record names; when it is unknown, no sample is current evidence. A restart —
/// including a reused PID — therefore starts an empty series instead of continuing the old one.
pub fn samples_of(samples: &[TrafficSample], generation: Option<(u64, u64)>) -> Vec<TrafficSample> {
    let Some(generation) = generation else {
        return Vec::new();
    };
    samples
        .iter()
        .filter(|s| s.generation() == generation)
        .copied()
        .collect()
}

pub fn sample(counters: &Value) -> Option<TrafficSample> {
    Some(TrafficSample {
        t: counters["sampled_unix"].as_u64()?,
        pid: counters["pid"].as_u64()?,
        // Unknown generation is not evidence: a counters record with no start time cannot be tied
        // to the process that wrote it, so it contributes no sample at all. A reported `0` is not
        // unknown — it is the start time of a process that began within the first clock tick.
        proc_start: counters["proc_start"].as_u64()?,
        from_peer: counters["bytes_from_peer"].as_u64()?,
        to_peer: counters["bytes_to_peer"].as_u64()?,
    })
}

/// Rates between consecutive samples of the same process generation. A restart (a new PID, or a
/// reused PID with a new start time) or a counter that went backwards starts a new series instead of
/// producing a bogus rate.
pub fn rates(samples: &[TrafficSample]) -> Vec<Value> {
    samples
        .windows(2)
        .filter_map(|w| {
            let (a, b) = (w[0], w[1]);
            if a.generation() != b.generation()
                || b.t <= a.t
                || b.from_peer < a.from_peer
                || b.to_peer < a.to_peer
            {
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
/// every such pair is considered, so later one-way growth never hides an earlier exchange. Both
/// directions must come from samples of one process generation: growth before a restart and growth
/// after it are two processes' traffic, not an exchange.
pub fn last_bidirectional(samples: &[TrafficSample]) -> Option<u64> {
    const BIDIRECTIONAL_SLACK_S: u64 = 10;
    let mut last: Option<u64> = None;
    for generation in samples
        .iter()
        .map(TrafficSample::generation)
        .collect::<std::collections::BTreeSet<_>>()
    {
        let mut from: Vec<u64> = Vec::new();
        let mut to: Vec<u64> = Vec::new();
        for w in samples.windows(2) {
            if w[0].generation() == generation && w[1].generation() == generation {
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

    /// A sample of one process generation; these tests give each PID one start time, and the
    /// generation tests below build their samples from published counters instead.
    fn s(t: u64, pid: u64, from_peer: u64, to_peer: u64) -> TrafficSample {
        TrafficSample {
            t,
            pid,
            proc_start: pid,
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

    /// A counters record as the unit publishes it. Two records with the same `pid` but different
    /// `proc_start` are two processes that held that PID at different times.
    fn c(t: u64, pid: u64, proc_start: u64, from_peer: u64, to_peer: u64) -> Value {
        json!({
            "counters_version": 1, "sampled_unix": t, "pid": pid, "proc_start": proc_start,
            "bytes_from_peer": from_peer, "bytes_to_peer": to_peer
        })
    }

    fn series(rows: &[Value]) -> Vec<TrafficSample> {
        rows.iter().filter_map(sample).collect()
    }

    /// A PID number alone does not say which process wrote the bytes, so a record with no start
    /// time contributes no sample. A reported `0` is a start time like any other — a process
    /// started within the first clock tick reports it — and `null` is a writer saying it does not
    /// know its own identity.
    #[test]
    fn a_counters_record_without_a_start_time_is_not_a_sample() {
        let no_start = json!({
            "counters_version": 1, "sampled_unix": 10, "pid": 7,
            "bytes_from_peer": 1, "bytes_to_peer": 1
        });
        assert!(
            sample(&no_start).is_none(),
            "a PID alone names no generation"
        );
        assert!(
            sample(&json!({
                "counters_version": 1, "sampled_unix": 10, "pid": 7, "proc_start": Value::Null,
                "bytes_from_peer": 1, "bytes_to_peer": 1
            }))
            .is_none(),
            "a writer that does not know its identity names no generation"
        );
        assert_eq!(
            sample(&c(10, 7, 0, 1, 1)).map(|s| s.proc_start),
            Some(0),
            "a zero start time is a real generation"
        );
        assert!(sample(&c(10, 7, 4242, 1, 1)).is_some());
    }

    /// The kernel can hand a stopped unit's PID to another process. The two generations are not one
    /// series, however close their counter readings are.
    #[test]
    fn a_reused_pid_starts_a_new_traffic_series() {
        let rows = [
            c(10, 7, 100, 0, 0),
            c(15, 7, 100, 10, 10),
            c(20, 7, 200, 20, 20),
            c(25, 7, 200, 30, 30),
        ];
        let s = series(&rows);
        let r = rates(&s);
        let times: Vec<u64> = r.iter().map(|x| x["t"].as_u64().unwrap()).collect();
        assert_eq!(
            times,
            [15, 25],
            "each generation's own window, never the boundary: {r:?}"
        );
        assert_eq!(r[1]["from_peer_bps"], 2.0);
    }

    /// An exchange needs both directions in one process's samples. Growth in one direction before a
    /// restart and in the other after it is not an exchange.
    #[test]
    fn an_exchange_cannot_span_two_generations_of_one_pid() {
        let rows = [
            c(10, 7, 100, 0, 0),
            c(15, 7, 100, 100, 0),
            c(20, 7, 200, 100, 50),
            c(25, 7, 200, 100, 50),
        ];
        assert_eq!(last_bidirectional(&series(&rows)), None);
        // Control: the same shape inside one generation is an exchange.
        let own = [
            c(10, 7, 100, 0, 0),
            c(15, 7, 100, 100, 0),
            c(20, 7, 100, 100, 50),
        ];
        assert_eq!(last_bidirectional(&series(&own)), Some(20));
    }

    /// Several generations can share the ring. Each contributes only its own windows and its own
    /// exchange; none is spliced to another.
    #[test]
    fn each_generation_in_the_ring_stays_isolated() {
        let rows = [
            c(10, 7, 100, 0, 0),
            c(15, 7, 100, 50, 50),
            c(20, 7, 200, 60, 60),
            c(25, 7, 200, 100, 100),
            c(30, 7, 300, 110, 110),
            c(35, 7, 300, 150, 150),
        ];
        let s = series(&rows);
        let r = rates(&s);
        let times: Vec<u64> = r.iter().map(|x| x["t"].as_u64().unwrap()).collect();
        assert_eq!(times, [15, 25, 35], "{r:?}");
        assert_eq!(last_bidirectional(&s), Some(35));
    }

    /// The ring is fixed-length, so a new generation can begin directly after the surviving tail of
    /// the old one. Adjacency is not identity.
    #[test]
    fn an_evicted_old_generation_cannot_pair_with_the_new_one() {
        let rows = [
            c(15, 7, 100, 0, 100),
            c(20, 7, 200, 100, 100),
            c(25, 7, 200, 100, 200),
        ];
        let s = series(&rows);
        assert_eq!(last_bidirectional(&s), None);
        let r = rates(&s);
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!(r[0]["t"], 25);
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("baft-observe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(dir: &Path, name: &str, v: Value) {
        std::fs::write(dir.join(name), v.to_string()).unwrap();
    }

    fn unix_now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    /// The kernel start time of a live process, as a writer publishes it.
    fn ticks(pid: u32) -> u64 {
        started_ticks(u64::from(pid)).expect("the kernel reports a start time")
    }

    /// A real, live process that is not this unit, used as a foreign writer.
    fn unrelated() -> std::process::Child {
        std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap()
    }

    /// A start time of `0` is a value the kernel reports, not a sentinel for "unknown": PID 1 on a
    /// fast-booting container host starts within the first clock tick. Identity is the field's
    /// presence plus the kernel's corroboration, so a zero is believed only when both the per-read
    /// snapshot and the kernel's current answer repeat it, and an absent or `null` field is refused
    /// whatever the owner says.
    #[test]
    fn a_zero_start_time_is_identity_when_the_kernel_repeats_it() {
        let owner = Owner {
            pid: 7,
            start: Some(0),
        };
        let zero = json!({"pid": 7, "proc_start": 0});
        assert!(judge(&zero, Some(&owner), Some(0)), "0 is a start time");
        // A zero is not a wildcard: the kernel's current answer must still repeat it.
        assert!(!judge(&zero, Some(&owner), Some(5)), "another start time");
        assert!(!judge(&zero, Some(&owner), None), "process is gone");
        assert!(!judge(&zero, None, Some(0)), "owner is unknown");
        // A zero owner cannot vouch for a record naming another generation, and a PID mismatch at
        // zero is still a mismatch.
        let nonzero = json!({"pid": 7, "proc_start": 5});
        assert!(!judge(&nonzero, Some(&owner), Some(5)));
        assert!(!judge(
            &json!({"pid": 8, "proc_start": 0}),
            Some(&owner),
            Some(0)
        ));
        // Missing and `null` are unknown identity, whatever the owner says.
        assert!(!judge(&json!({"pid": 7}), Some(&owner), Some(0)));
        assert!(!judge(
            &json!({"pid": 7, "proc_start": null}),
            Some(&owner),
            Some(0)
        ));
    }

    #[test]
    fn evidence_needs_a_known_owner_a_live_process_and_the_writers_start_time() {
        let d = scratch("owner");
        let me = std::process::id();
        let now = unix_now();
        write(
            &d,
            SESSION_FILE,
            json!({"state": "authorized", "pid": me, "proc_start": ticks(me), "since_unix": now}),
        );
        write(
            &d,
            COUNTERS_FILE,
            json!({"counters_version": 1, "pid": u32::MAX, "proc_start": 1, "sampled_unix": now}),
        );
        // Identity is the unit's own process: without that PID nothing is attributed, another PID is
        // refused, and the unit's own PID is accepted.
        assert!(read(&d, None).session.is_none(), "identity is unknown");
        assert!(read(&d, Some(me)).session.is_some());
        assert!(read(&d, Some(me + 1)).session.is_none(), "PID mismatch");
        assert!(
            read(&d, Some(me)).counters.is_none(),
            "dead writer must not count"
        );
        // No start time, no identity: a record written before this field existed cannot be tied to
        // the process holding the PID, and a record naming another start time belongs to another
        // process that held the same PID.
        write(
            &d,
            SESSION_FILE,
            json!({"state": "authorized", "pid": me, "since_unix": now}),
        );
        assert!(read(&d, Some(me)).session.is_none(), "no start time");
        write(
            &d,
            SESSION_FILE,
            json!({"state": "authorized", "pid": me, "proc_start": ticks(me) + 1, "since_unix": now}),
        );
        assert!(
            read(&d, Some(me)).session.is_none(),
            "another process's start time"
        );
        std::fs::write(d.join(SESSION_FILE), "x".repeat(5000)).unwrap();
        assert!(read(&d, Some(me)).session.is_none(), "oversized file");
        // A record caught half-written is not evidence: it must parse completely before any field
        // in it is believed, even when the prefix already names this unit's own process.
        std::fs::write(d.join(HEALTH_FILE), "{\"health_version\":1,\"pid\":").unwrap();
        assert!(read(&d, Some(me)).health.is_none(), "truncated JSON");
        std::fs::write(d.join(HEALTH_FILE), "").unwrap();
        assert!(read(&d, Some(me)).health.is_none(), "empty JSON");
        // The datagram plane's file is gated the same way: version, owner, start time.
        write(
            &d,
            UDP_FILE,
            json!({"udp_version": 1, "pid": me, "proc_start": ticks(me), "state": "serving",
                   "sampled_unix": now}),
        );
        assert!(read(&d, Some(me)).udp.is_some());
        assert!(read(&d, None).udp.is_none(), "identity is unknown");
        assert!(
            read(&d, Some(me + 1)).udp.is_none(),
            "another process's plane"
        );
        write(
            &d,
            UDP_FILE,
            json!({"udp_version": 2, "pid": me, "proc_start": ticks(me), "state": "serving",
                   "sampled_unix": now}),
        );
        assert!(read(&d, Some(me)).udp.is_none(), "unknown version");
        // One read judges every record against one start time, so a session and counters written by
        // two generations that happened to share a PID cannot both come back from one snapshot.
        write(
            &d,
            SESSION_FILE,
            json!({"state": "authorized", "pid": me, "proc_start": ticks(me) + 1,
                   "since_unix": now}),
        );
        write(
            &d,
            COUNTERS_FILE,
            json!({"counters_version": 1, "pid": me, "proc_start": ticks(me),
                   "sampled_unix": now, "bytes_from_peer": 1, "bytes_to_peer": 1}),
        );
        let mixed = read(&d, Some(me));
        assert!(
            mixed.session.is_none() && mixed.counters.is_some(),
            "one snapshot, one generation"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A second live process in the runtime directory is not this unit, and returning no identity at
    /// all is not permission to believe the newest live writer.
    #[test]
    fn a_foreign_live_process_cannot_publish_this_units_evidence() {
        let d = scratch("foreign");
        let me = std::process::id();
        let now = unix_now();
        let mut other = unrelated();
        let foreign = other.id();
        let start = ticks(foreign);
        write(
            &d,
            SESSION_FILE,
            json!({"state": "authorized", "peer_id": "iran", "pid": foreign, "proc_start": start,
                   "since_unix": now}),
        );
        write(
            &d,
            COUNTERS_FILE,
            json!({"counters_version": 1, "pid": foreign, "proc_start": start, "sampled_unix": now,
                   "bytes_from_peer": 900, "bytes_to_peer": 400}),
        );
        write(
            &d,
            HEALTH_FILE,
            json!({"health_version": 1, "pid": foreign, "proc_start": start, "sampled_unix": now,
                   "state": "healthy"}),
        );
        write(
            &d,
            UDP_FILE,
            json!({"udp_version": 1, "pid": foreign, "proc_start": start, "sampled_unix": now,
                   "state": "serving"}),
        );

        let e = read(&d, Some(me));
        assert!(
            e.session.is_none() && e.counters.is_none() && e.health.is_none() && e.udp.is_none(),
            "a live unrelated writer is not this unit"
        );
        let unknown = read(&d, None);
        assert!(
            unknown.session.is_none()
                && unknown.counters.is_none()
                && unknown.health.is_none()
                && unknown.udp.is_none(),
            "unknown identity attributes nothing"
        );

        // Mixed generations: a session from this unit beside counters, health and plane state from
        // the other process. Each record is judged against the process the reader was told about, so
        // neither PID can assemble a complete set from both.
        write(
            &d,
            SESSION_FILE,
            json!({"state": "authorized", "peer_id": "iran", "pid": me, "proc_start": ticks(me),
                   "since_unix": now}),
        );
        let mine = read(&d, Some(me));
        assert!(mine.session.is_some() && mine.counters.is_none() && mine.health.is_none());
        let theirs = read(&d, Some(foreign));
        assert!(
            theirs.session.is_none()
                && theirs.counters.is_some()
                && theirs.health.is_some()
                && theirs.udp.is_some()
        );
        other.kill().unwrap();
        let _ = other.wait();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The state a `SIGKILL`ed unit leaves once the kernel hands its PID to someone else: the record
    /// names a live process, but the start time in it belongs to the process that has gone.
    #[test]
    fn a_reused_pid_cannot_inherit_the_records_of_the_process_before_it() {
        let d = scratch("reused");
        let now = unix_now();
        let mut before = unrelated();
        let old_pid = before.id();
        let old_start = ticks(old_pid);
        // The unit is killed outright, so no shutdown code can remove its files...
        before.kill().unwrap();
        let _ = before.wait();
        // ...and the kernel hands the PID to a process that was not the unit.
        // Two spawns can share a clock tick; a new generation cannot.
        std::thread::sleep(std::time::Duration::from_millis(80));
        let mut after = unrelated();
        let new_pid = after.id();
        assert!(started_ticks(u64::from(new_pid)) > Some(old_start));
        // Its records, now carrying a live PID they do not belong to.
        write(
            &d,
            SESSION_FILE,
            json!({"state": "authorized", "peer_id": "iran", "pid": new_pid, "proc_start": old_start,
                   "since_unix": now}),
        );
        write(
            &d,
            COUNTERS_FILE,
            json!({"counters_version": 1, "pid": new_pid, "proc_start": old_start,
                   "sampled_unix": now}),
        );
        assert!(
            read(&d, Some(new_pid)).session.is_none(),
            "the start time is not the one the process holding the PID reports"
        );
        assert!(read(&d, Some(new_pid)).counters.is_none());
        // Control: the same PID writing its own start time is attributed to it.
        write(
            &d,
            SESSION_FILE,
            json!({"state": "authorized", "pid": new_pid, "proc_start": ticks(new_pid),
                   "since_unix": now}),
        );
        assert!(read(&d, Some(new_pid)).session.is_some());
        before.kill().unwrap();
        let _ = before.wait();
        after.kill().unwrap();
        let _ = after.wait();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_start_time_is_read_from_the_last_close_parenthesis_of_a_command_name() {
        // A command name may contain spaces and parentheses. Field 3 is the state, fields 4-21 follow
        // it and field 22 (the start time) is the twentieth token after the name.
        let mut fields = vec!["S".to_owned()];
        for field in 4..=21 {
            fields.push(field.to_string());
        }
        fields.push("4242".to_owned());
        let rest = fields.join(" ");
        // `(a) b (c)` closes at the last `)`, not at the one inside the name.
        assert_eq!(
            start_from_stat(&format!("1234 (a) b (c) {rest}")),
            Some(4242)
        );
        assert_eq!(start_from_stat(&format!("1234 (a b) {rest}")), Some(4242));
        assert_eq!(start_from_stat(&format!("1234 (plain) {rest}")), Some(4242));
        assert_eq!(start_from_stat("not a stat line"), None);
        assert_eq!(start_from_stat("12 (name) S 1 2"), None, "short line");
    }

    /// The kernel state and start time of a PID, read independently of the code under test.
    fn kernel(pid: u32) -> Option<(char, u64)> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rest = &stat[stat.rfind(')')? + 1..];
        let mut fields = rest.split_whitespace();
        let state = fields.next()?.chars().next()?;
        Some((state, fields.nth(18)?.parse().ok()?))
    }

    /// The owner the reader resolves is a snapshot taken *before* it opens the records. If the unit
    /// dies in that window and the kernel hands its PID to another process, the record's start time
    /// still matches the dead owner while the PID now names a live stranger. Identity is the process
    /// that holds the PID now, not the one the snapshot happened to see.
    #[test]
    fn a_stale_owner_snapshot_cannot_vouch_for_the_process_that_holds_the_pid_now() {
        let mut before = unrelated();
        let dead_start = ticks(before.id());
        before.kill().unwrap();
        let _ = before.wait();
        std::thread::sleep(std::time::Duration::from_millis(80));
        let mut after = unrelated();
        let pid = after.id();
        let live_start = ticks(pid);
        assert_ne!(
            live_start, dead_start,
            "a new generation has a new start time"
        );
        // Exactly what a snapshot taken just before the reuse leaves behind: the old generation's
        // start time beside a PID that a different, live process now holds.
        let record = json!({"state": "authorized", "pid": pid, "proc_start": dead_start,
                            "since_unix": unix_now()});
        assert!(
            !owned(
                &record,
                Some(&Owner {
                    pid,
                    start: Some(dead_start)
                })
            ),
            "a snapshot taken before the unit died must not vouch for whoever holds the PID"
        );
        // Control: the process that holds the PID publishing its own start time is attributed.
        let own = json!({"state": "authorized", "pid": pid, "proc_start": live_start,
                         "since_unix": unix_now()});
        assert!(owned(
            &own,
            Some(&Owner {
                pid,
                start: Some(live_start)
            })
        ));
        after.kill().unwrap();
        let _ = after.wait();
    }

    /// A killed unit is reaped by systemd almost at once, but not always before the reader looks.
    /// Until it is reaped it keeps a `/proc` entry of state `Z` and its start time, so liveness
    /// alone would let its last records describe a unit that is gone.
    #[test]
    fn a_killed_but_unreaped_writer_is_not_a_live_unit() {
        let d = scratch("zombie");
        let mut child = unrelated();
        let pid = child.id();
        write(
            &d,
            SESSION_FILE,
            json!({"state": "authorized", "peer_id": "iran", "pid": pid,
                   "proc_start": ticks(pid), "since_unix": unix_now()}),
        );
        assert!(
            read(&d, Some(pid)).session.is_some(),
            "control: a running unit"
        );
        child.kill().unwrap();
        // Do not reap it: the test process is its parent, so the kernel keeps the entry with state
        // `Z` until `wait`. That is the process the reader must refuse.
        for _ in 0..100 {
            if kernel(pid).is_some_and(|(state, _)| state == 'Z') {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            kernel(pid).map(|(state, _)| state),
            Some('Z'),
            "a zombie is unreaped"
        );
        assert!(
            read(&d, Some(pid)).session.is_none(),
            "a dead process is not the unit, however long its entry survives"
        );
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn failure_history_is_reported_with_its_time_and_claims_nothing_now() {
        let d = scratch("failure");
        write(
            &d,
            FAILURE_FILE,
            json!({"stage": "identity", "at_unix": 1, "pid": 1}),
        );
        let e = read(&d, None);
        assert_eq!(
            e.failure.as_ref().and_then(|f| f["stage"].as_str()),
            Some("identity"),
            "a failure from an earlier process is history, not a claim about now"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
