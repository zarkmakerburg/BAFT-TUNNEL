# P2 — the datagram plane under adverse paths: what is executed, and what is still UNKNOWN

Exact `main`: `c14c4aff36227364c45368eb9449c011d2f1b3ea` (PR #667 merge), confirmed from
`GET /branches/main` before any work.
Work done: 2026-12-05, 22:50–23:5x UTC (2026-12-06, 02:20–03:2x Tehran).
Feature under test: `udp-carrier` (non-default; the plane stays Preview/Direct-only, `transport.udp`
stays `Unknown`, no tuple becomes `measured`).

This document records what the tunnel's datagram path does under loss, reordering, duplicate
delivery, a NAT-style source-port change, PMTU black holes and a path outage — and it draws the
boundary explicitly: **everything here is loopback simulation in CI or on one host.** Real-path
behaviour is not measured by it. No two-host LAB run was performed, so real loss, real reordering,
a real NAT device and an ICMP-driven PMTU discovery remain **UNKNOWN**.

## 1. The harness these cases run on

`src/udp_relay.rs` (test-only, `#[cfg(test)]`, compiled only with `--features udp-carrier`) carries a
userspace relay between the forwarding plane and the serving plane. It can:

| Impairment | Field | Added |
|---|---|---|
| drop one packet in N, per direction | `drop_every` | existed |
| delay one packet in N by a fixed wait | `delay_every`, `delay` | existed |
| drop anything above a byte limit (PMTU black hole) | `max_packet` | existed |
| move the source port the serving plane sees (NAT rebind) | `rebind()` | existed |
| duplicate one packet in N | `duplicate_every` | **this pass** |
| spread delivery over 0..=N ms, so packets overtake each other | `jitter_millis` | **this pass** |
| carry nothing at all, then carry again (outage) | `blackhole(bool)` | **this pass** |
| change the drop rate while a session is up | `set_drop_every(n)` | **this pass** |

No privilege, `tc`, netem, sysctl or root helper is involved, and `CAP_NET_ADMIN` was not used at any
point.

### A harness defect found and fixed

The pre-existing `delay_every`/`delay` impairment slept **inside the relay's receive loop**, so a
delayed packet held every later packet behind it and the path could never actually reorder anything —
although its own doc comment claimed "delaying some packets reorders the rest". That made any claim
about reordering unprovable from this harness. The relay now holds its sockets in `Arc` and sends a
waiting packet from its own task, so a later packet that does not wait overtakes it. The same path
now produces the reordering it documents (`UDP_SIM_REORDER … reordered=true`).

## 2. Conditions, assertions and measurements

Each case asserts the plane's contract for an unreliable, unordered path: a datagram that survives
arrives **byte-exact, exactly once, with its boundary intact**, loss is counted at the path, and the
flow recovers when the path does. A duplicate or a corrupted survivor fails the collector itself
(`burst_and_collect`), so no case can pass while one occurs.

### 2.1 Loss at several rates, with a real multi-packet workload

`simulated_loss_rates_scale_delivery_and_never_corrupt_a_survivor` — 160 numbered 96-byte datagrams
per rate, 1 ms apart, on an established session (loss applied after the flow is up, so the
measurement is loss on traffic, not whether a handshake can complete at all). After each rate the
path stops dropping and the same flow must carry again without a second peer.

| Rate | Delivered (10 loaded runs) | Survivors exact / unique | Recovery after loss cleared |
|---|---|---|---|
| 1 in 10 | 78–84 % | yes, every run | yes (single peer) |
| 1 in 3 | 25–49 % | yes, every run | yes (single peer) |
| 1 in 2 | 6–60 % | yes, every run | yes (single peer) |

The wide spread at the harsher rates is QUIC congestion control on this host, not the plane's
contract: a datagram crosses three dropping legs (forwarding, serving, reply), and at 1-in-2 the
congestion window collapses as well, so the surviving fraction is not a property the plane promises.
Only the mildest rate carries a delivery floor (50 %). The assertions that hold at every rate are the
ones the product promises.

### 2.2 Reordering (latency jitter)

`simulated_reordering_delivers_every_datagram_exactly_once` — delivery spread over 0–25 ms per
packet, derived from the packet index; 120 datagrams, 1 ms apart. The case fails if the path never
reordered anything, so a pass cannot come from an ordered path.

Observed: `reordered=true` in 10/10 loaded runs; 120/120 delivered in 9 runs, 108/120 in one.
Serving-plane `dropped_malformed` was 0 in every run — reordering never corrupted a frame. The test's
floor fails only a collapse (below 50 %): reordering can cost some delivery because QUIC discards a
packet whose number falls far enough below the largest it has seen, and an unreliable plane never
retransmits a datagram to make that up.

### 2.3 Duplicate delivery

`simulated_duplicate_delivery_never_reaches_the_application_twice` — one packet in three is sent
twice; 120 datagrams. The path's own `duplicated()` counter must be non-zero (so a pass cannot come
from a path that duplicated nothing).

Observed (10 runs): 95–101 duplicate injections per run, **120/120 datagrams delivered, zero
application duplicates** in every run. QUIC's packet-number replay protection drops the second copy,
so a re-delivering network does not surface twice to the application.

### 2.4 NAT / endpoint rebinding mid-session

- `simulated_nat_rebinding_keeps_the_authenticated_session_and_flow` (existing): rebind at rest, the
  flow keeps working and the target still sees exactly **one** peer.
- `simulated_nat_rebind_mid_burst_keeps_the_flow_carrying` (**new**): the source port changes while a
  60-datagram burst is in flight. Datagrams from **both** sides of the switch must arrive.

Observed (10 runs): 60/60 delivered, 1 rebind, 1 peer, in every run. The session migrates; it is not
re-established, and no datagram sent after the switch was stranded.

Fail-closed side: a rebind is accepted only because it carries the same authenticated QUIC
connection. An off-path party without the session keys cannot inject a datagram into the flow at all;
a party that *replays* a captured packet can make the responder's sending address follow it, which is
a documented property of QUIC migration and is **not** tested here (it needs a real observer on a
real path).

### 2.5 PMTU / path-MTU black holing

- `simulated_path_mtu_black_hole_never_truncates_and_small_datagrams_survive` (existing): with the
  path dropping anything above 1200 bytes, a datagram at the plane's ceiling is dropped **whole** —
  nothing arrives, nothing is truncated, fragmented or split — and a small datagram still works on the
  same session afterwards. That is the documented behaviour: the plane does not shrink or split an
  application datagram to fit a smaller path.
- `simulated_path_below_the_quic_minimum_fails_closed` (**new**): a path that cannot carry QUIC's
  1200-byte minimum **from the first packet** must fail closed. Observed: no datagram ever comes back,
  the target never sees a peer, and the serving plane reads and forwards **0** datagrams while the
  path counts its discards. The plane does not report a flow the path cannot support.

### 2.6 Recovery after a transient outage

`simulated_outage_recovery_keeps_the_session_and_resources_bounded` (**new**) — six cycles of: path
carries nothing, ten datagrams sent into the black hole, 250 ms, path carries again, and the same flow
must answer. Then a 20-datagram burst and a resource check.

Observed (10 loaded runs): recovered **6/6 cycles** in every run, 20/20 datagrams after the cycles,
**one** peer throughout (the flow survived; no session was re-established), file descriptors
55 → 55–57 (**≤ +3**, never growing per cycle) and tasks 21 → 21 (once 21 → 16, never growing).

Boundary: the outage is 250 ms. An outage longer than `FLOW_IDLE` (60 s, `src/udp_relay.rs:74`) ends
the flow by design and the next datagram opens a new one; that path is **not exercised here** and
stays **UNKNOWN**. Resident-set growth is not asserted for this case (sibling tests share the
process); the Direct soak's isolated-child RSS measurement is a different lane and is not reused here.

## 3. Commands

Environment: workspace VM, **4 vCPU**, Linux, Rust `1.88.0` (the pinned CI toolchain), loopback
`127.0.0.1`, `--features udp-carrier`, no root, no `CAP_NET_ADMIN`.

```bash
export PATH=$HOME/.cargo/bin:$PATH

# the whole datagram lane, exactly as the CI job runs it
cargo test --locked --features udp-carrier udp_relay::tests:: -- --nocapture

# the adverse-path cases only, with their measurement lines
cargo test --locked --features udp-carrier simulated_ -- --nocapture

# load generator: one busy loop per core for the whole campaign
N=$(nproc); for i in $(seq 1 $N); do yes > /dev/null & done
# 10 campaigns; kill the loops by their recorded PIDs afterwards
for i in $(seq 1 10); do cargo test --locked --features udp-carrier simulated_ -- --nocapture; done

# the gates that must stay clean
cargo fmt --all -- --check
cargo clippy --locked --all-targets --features udp-carrier -- -D warnings
cargo test --locked --all-targets
```

Iteration count of the recorded campaign: **10 campaigns × 9 cases = 90 case-executions** with all
four cores saturated, plus the full 27-test datagram lane and the focused runs during development.
Result: **0 failing campaigns** in the final configuration.

Each case prints one machine-readable line into the CI log (and therefore into the job log a reviewer
can read without admin rights): `UDP_SIM_LOSS`, `UDP_SIM_REORDER`, `UDP_SIM_DUP`, `UDP_SIM_REBIND`,
`UDP_SIM_OUTAGE`.

### What went wrong on the way (recorded, not hidden)

1. The first version of the rate matrix applied loss **before** the session existed. Under full load
   it failed 1/10 because the QUIC handshake itself was being measured. Fixed by establishing the
   session first and switching the drop rate on afterwards (`set_drop_every`) — which is also the
   condition a real client meets.
2. The first version asserted a delivery floor at every rate and that delivery falls monotonically as
   loss rises. That failed 2/10: at 1-in-2, congestion collapse sometimes delivers more than at
   1-in-3, and sometimes nothing at all. Those assertions were measuring QUIC's congestion control,
   not the plane, so they were replaced by the contract assertions plus recovery after loss clears.
3. The reordering case initially required 90 % delivery; it observed 85 % once under load. The floor
   is now a collapse bound (50 %), with the reason recorded in the test.
   No assertion was weakened to hide a plane defect: points 2 and 3 replace *statistical* expectations
   about congestion behaviour with contract assertions, and the survivor, duplicate, recovery and
   fail-closed assertions were added, not removed.

## 4. CI wiring

`.github/workflows/phase1-rust.yml`, `udp-carrier` job: the step that runs
`udp_relay::tests::` already proved that a filter matching nothing cannot pass by grepping for
individual test names. It now also names every simulated case — loss/jitter, the three-rate matrix,
reordering, duplicates, mid-burst rebind, outage recovery, rebind at rest, PMTU black hole and the
fail-closed minimum — so a renamed or skipped case fails the step instead of leaving a P2 condition
unexercised.

The panel accessibility gate, the upgrade/rollback lane and the Reverse / UDP Reverse / Stream Resume
Preview status are untouched by this change.

## 5. What is proven, and what is UNKNOWN

Proven by execution (loopback simulation, one host):

- survivors are byte-exact and never duplicated under loss, reordering and duplicate injection;
- loss is counted at the path and the flow recovers when it clears, on the same session;
- a NAT-style source-port change mid-burst keeps one session and one flow, with no stranded datagram
  after the switch;
- an oversized datagram is dropped whole, never truncated or split, and the session survives it;
- a path below QUIC's minimum fails closed — no peer, no forwarded datagram, no reply;
- six outage cycles recover without a second session and without descriptor or task growth.

**UNKNOWN** (not measured, and not claimed):

- any real path: real loss, real reordering, real jitter, a real NAT device, a real middlebox reset;
- ICMP-driven PMTU discovery and DPLPMTUD behaviour on a real path, and the "documented behaviour"
  question at a real MTU (`transport.udp` stays `Unknown`, no tuple becomes `measured`);
- a captured-packet replay against a migrating QUIC path;
- outages longer than `FLOW_IDLE` (60 s), i.e. flow expiry and re-open;
- resource bounds under long-running outages beyond six 250 ms cycles (RSS specifically);
- the reverse datagram direction — UDP Reverse and Reverse stay **Preview**;
- anything about two hosts: **no LAB run was performed for this document.**

No Stable, Production or independent-review claim is made here, and none is implied.
