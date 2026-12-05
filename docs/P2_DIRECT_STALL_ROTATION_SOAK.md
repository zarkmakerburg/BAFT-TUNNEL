# P2: Direct stall detection, rotation and soak (simulated path)

**Status:** implemented 2026-12-05 as **simulated** tests against `main`
`b5b8b50bb444df59eba02557c7b2c22ce5ef4075`, then **extended** on `main`
`9eca58727a43c496293b0fcd3e93c445f742a197` with a latency/jitter/reset impairment mode and two more
tests (§7). Every result here is labelled **SIMULATED** or **UNKNOWN**; none of it is LAB
acceptance, path measurement or a Preview promotion. Reverse, UDP Reverse and Stream Resume stay
**Preview**, and no Stable or Production-ready claim is made.

**Related:** [ADR-0049](ADR-0049-direct-session-rotation.md) (make-before-break rotation),
[ADR-0041](ADR-0041-transport-health-model.md) (health is not integrity),
[ADR-0039](ADR-0039-carrier-link-policy.md), [P2_UDP_PATH_SIMULATION.md](P2_UDP_PATH_SIMULATION.md)
(the datagram sibling), [REMAINING_WORK_PLAN.md](REMAINING_WORK_PLAN.md).

## 1. What was validated, and where

The Direct transport's stall detection and session rotation are exercised end to end through a
**userspace TCP relay on loopback** placed between the Direct dialer and the server. The relay can:

| Mode | Behaviour |
|---|---|
| forward | carry bytes immediately (the control mode) |
| stall | stop carrying bytes in both directions, with a small receive buffer so the sender's bytes stay unacknowledged |
| trickle | carry every byte, about 100 KiB/s per direction — slow, always progressing |
| impair | carry every byte with a fixed latency (3 ms) **plus a fresh 0-12 ms jitter draw per segment**, writing in 8 KiB pieces; `force_reset()` additionally tears down every carrier of the current generation at once, the observable effect of a path change (NAT rebinding, middlebox reset) |

Ordinary TCP sockets only: no `CAP_NET_ADMIN`, no `CAP_NET_RAW`, no `tc`/`netem`/`iptables`/`sysctl`,
no firewall, route or root helper change; the only socket option used is an unprivileged `SO_RCVBUF`
on the relay's own sockets.

| # | Test (`src/tunnel.rs`) | What it establishes | Label |
|---|---|---|---|
| 1 | `direct_stall_is_detected_within_the_documented_bound_and_a_slow_path_survives` | a black-holed Direct path is declared dead and redialed inside the documented end-to-end window, while a 100 KiB/s trickling path on the same server completes round trips for the same period and is never redialed | **SIMULATED** |
| 2 | `direct_rotation_and_stall_soak_is_bounded_and_payload_exact` | one stream open across several rotations loses, duplicates and reorders nothing; retired carrier connections are torn down; eight rotation cycles and two stall/recovery cycles complete with bounded descriptor, thread and memory growth | **SIMULATED** |
| 3 | `direct_adverse_path_soak_recovers_and_stays_bounded` (§7) | latency + jitter + six forced carrier resets: a 2 MiB single write returns byte-exact (SHA-256), every completed record is exact, 20 further records are served after the resets stop, one carrier remains and descriptors/tasks stay bounded | **SIMULATED** |
| 4 | `connections_queued_while_a_rotation_dials_are_served_and_the_drain_closes` (§7) | five connections opened while a rotation's replacement is dialing a frozen path are all served byte-exactly, and the retired carrier closes once their streams end instead of holding its whole drain budget | **SIMULATED** |

Test 2 runs in a **separate process** (the test re-executes itself with `BAFT_DIRECT_SOAK_CHILD=1`),
so `/proc/self/fd`, `/proc/self/task` and `/proc/self/statm` describe this work alone instead of a
test binary running dozens of tests in parallel. It prints its own summary line,
`DIRECT_SOAK_RESULT …`, which the parent surfaces in the CI log.

## 2. Stall detection: which bound was observed

`engine::TCP_USER_TIMEOUT` is 20 s, and `engine.rs` documents that a session with no progress is
declared dead within 30-45 s if the kernel bound does not fire first. The simulation reproduces the
second case, not the first:

- A userspace relay cannot **drop in-flight TCP segments**. When it stops carrying bytes it still
  acknowledges them into a bounded receive buffer, so the sender ends in a **zero-window
  (persist) state**, not in a retransmission-timeout state. Linux's `TCP_USER_TIMEOUT` is a bound on
  unacknowledged *transmitted* data and does not end a zero-window freeze; Yamux's fixed 30 s ping
  timeout does, and the forwarder then spends up to the 10 s stream-drain deadline before it redials.
- Measured, locally, on the branch: detection (the dialer opening a new connection) at
  **41.5 s** and **41.4 s** in two runs; the documented end-to-end window is 30-45 s. The test
  asserts the event happens no earlier than the 20 s kernel bound and no later than 50 s.
- The **20 s kernel bound itself is UNKNOWN in simulation**: it needs a path that drops packets,
  i.e. the two-host LAB or a privileged `netem` rule — and privileged network manipulation is
  forbidden by the mission. No document here claims the 20 s bound was observed.

The false-positive control is measured at the same instant: the trickling tunnel keeps completing
round trips while the stalled one is being detected, and its path is never redialed
(`accepted == 1`), i.e. a slow-but-progressing link is not torn down.

## 3. Rotation: make-before-break, payload and teardown

- **Payload:** one stream stays open while the rotating tunnel replaces its session every second.
  Eighty 512-byte records, each numbered and self-checking, are written and echoed; every record
  returns exactly once and in order. Because a duplicated or dropped byte in a TCP stream shifts
  every later record, this pins "no silent drop, no duplication" for the stream that survives the
  rotation. (ADR-0049 only guarantees in-flight streams survive; a *new* stream is what benefits
  from a fresh path.)
- **Teardown:** after the long-lived stream ends, the retired carriers must close. The relay counts
  accepted and closed connections; the test waits for the live count to return to exactly one and
  fails otherwise. Leaked `drain_rotated_session` tasks or sockets would keep it above one.
- **New connections after rotation:** eight cycles each wait for a rotation and then prove the new
  session carries a fresh 64 KiB round trip.

## 4. Soak numbers

One local run of test 2 (SIMULATED, `cargo test --locked`, Linux, debug build):

```
DIRECT_SOAK_RESULT rotations=88 rotation_cycles=8 stall_cycles=2 fd_baseline=27 fd_final=30
fd_growth=3 task_baseline=6 task_final=6 task_growth=0 rss_baseline_kib=53300
rss_final_kib=58308 rss_growth_kib=5008
```

Growth bounds asserted by the test: descriptors `+8`, tasks `+8`, resident memory `+96 MiB`. The
observed growth is inside them, the thread count did not move, and the live-carrier count returned to
one. These are debug-build loopback numbers and say nothing about production memory behaviour, real
paths or long-running (hour-scale) sessions.

## 5. What this does not establish (UNKNOWN)

- **The 20 s kernel `TCP_USER_TIMEOUT` path.** Needs dropped packets; not reproducible unprivileged
  (see §2).
- **Real-path stalls.** A middlebox that black-holes one flow while new flows work is the failure
  ADR-0049 was written for; the simulator stops a userspace relay, which is a different mechanism
  and has no congestion control, shaping or path queueing.
- **Real rotation benefit and cost.** No throughput, latency or shaper-avoidance number is measured
  or claimed; ADR-0049's LAB evidence is unchanged and is not extended by this document.
- **Hour-scale soak, production fd/memory, multi-link failover interleaved with rotation, the
  `baft` engine, Reverse, UDP Reverse and Stream Resume.** Not exercised here.
- **Anything on a real two-host pair.** This is not LAB acceptance for Direct, rotation or stall
  detection; it is a deterministic regression test for the code's own behaviour.

## 6. Reproduction

```console
cargo test --locked -- --exact tunnel::tests::direct_stall_is_detected_within_the_documented_bound_and_a_slow_path_survives --nocapture
cargo test --locked -- --exact tunnel::tests::direct_rotation_and_stall_soak_is_bounded_and_payload_exact --nocapture
cargo test --locked -- --exact tunnel::tests::direct_adverse_path_soak_recovers_and_stays_bounded --nocapture
cargo test --locked -- --exact tunnel::tests::connections_queued_while_a_rotation_dials_are_served_and_the_drain_closes --nocapture
```

The first takes about 42 s and the second about 96 s, both because they wait through the documented
detection window. They bind loopback ports only, create one temporary directory per server, and need
no privileges. A regression in stall detection, in rotation payload integrity, in retired-carrier
teardown or in descriptor/thread/memory growth fails these tests in the ordinary `rust` CI job.

The soak's isolated child can be inspected directly:

```console
BAFT_DIRECT_SOAK_CHILD=1 target/debug/deps/baft_tunnel-* --exact tunnel::tests::direct_rotation_and_stall_soak_is_bounded_and_payload_exact --nocapture
BAFT_DIRECT_ADVERSE_CHILD=1 target/debug/deps/baft_tunnel-* --exact tunnel::tests::direct_adverse_path_soak_recovers_and_stays_bounded --nocapture
```

## 7. Extension on `9eca587`: latency, jitter, resets and the rotation handover

The simulator gained a fourth mode (`impair`: constant 3 ms latency, a fresh 0-12 ms jitter draw per
8 KiB segment, writes split into small pieces) and a generation counter that `force_reset()` bumps to
close every carrier of the current generation at once. Two tests were added; both are **SIMULATED**.

**`direct_adverse_path_soak_recovers_and_stays_bounded`** (isolated child, ~13 s locally):

- one 2 MiB single write through the impaired path is compared by SHA-256 and must be byte-exact;
- six forced carrier resets: a stream on the old carrier may end, but must end cleanly — a completed
  record that came back altered fails the test;
- after the resets stop, at least 20 further 4 KiB records must be served exactly;
- one carrier must remain and descriptor/task/RSS growth must stay inside the same bounds as test 2.

Observed locally (debug build, loopback):

```
DIRECT_ADVERSE_RESULT resets=6 records_after_resets=20 fd_baseline=21 fd_final=27 fd_growth=6
task_baseline=6 task_final=6 task_growth=0 rss_baseline_kib=46724 rss_final_kib=52976 rss_growth_kib=6252
```

Sensitivity of the payload guard: a scaffold run that compared against a copy of the payload with one
flipped byte failed with `a 2 MiB write came back truncated or altered`, so the digest assertion is
live over the whole 2 MiB rather than vacuous. (Scaffolding is not part of the change.)

**`connections_queued_while_a_rotation_dials_are_served_and_the_drain_closes`** (~4 s locally): the
path is frozen so the next rotation's replacement dial cannot finish its handshake; five connections
opened in that window must each complete a byte-exact echo, and once they end exactly one carrier must
remain. It also measured the drain ceiling: with those streams still open the retired carrier stayed
connected (`live == 2`) for over 12 s, and returned to one as soon as they were closed.

### Findings

| id | severity | finding | file:line | reproduced | disposition |
|---|---|---|---|---|---|
| P2-D1 | Low | `close_unserved_local` runs after **every** session turn, including a clean rotation that already has an authenticated replacement. A local connection queued in the instant between the rotate signal and that call is reset instead of being served by the replacement — the make-before-break window is not fully closed. | `src/tunnel.rs:1785` (`supervise_forward`) | **no** — the draining session keeps receiving from the queue while the replacement dials, so the window is sub-millisecond and did not open under the harness (five queued clients are all served). Reproducing it deterministically needs an injected scheduler. | recorded, **not fixed**: the 3-line candidate (skip the close when `outcome.is_ok() && replacement.is_some()`) is written down but unproven, and an unproven behaviour change does not belong in this pass. |
| P2-D2 | Low (design) | A rotated-out session keeps its carrier open while a stream it accepted *before* handover is still alive; the budget is `ROTATE_DRAIN_TIMEOUT` (120 s) against `STREAM_DRAIN_TIMEOUT` (10 s). | `src/tunnel.rs:50`, `1298-1319` (`drain_rotated_session`) | observed (`live == 2` for >12 s with an open stream, back to 1 once it closed) | recorded, unchanged: this is make-before-break working as designed; the long budget only delays carrier release for a stream whose client has gone quiet. |

No defect was found in stall detection, in rotation payload integrity or in the reset/recovery path:
those paths behave as documented and the new tests pin them.

### What the impairment mode still cannot establish (UNKNOWN)

- **Real packet loss.** A userspace TCP relay cannot drop an in-flight segment; it can only stop
  carrying (which the earlier stall mode covers) or reset the carrier (which `force_reset` covers).
  Loss that leads to retransmission and a 20 s `TCP_USER_TIMEOUT` event needs a packet-level shaper —
  the two-host LAB, or privileged netem, which the mission forbids.
- **Reordering.** A byte stream cannot be reordered without corrupting it; reordering is a
  packet-level property and is **UNKNOWN** here.
- **PMTU / oversized datagram behaviour.** The 2 MiB write proves framing and reassembly integrity,
  not path MTU discovery. A real black hole (ICMP "fragmentation needed" suppressed) is **UNKNOWN**.
- **Real NAT rebinding.** `force_reset` emulates an abrupt path change, not a 5-tuple change on a live
  session; the real behaviour is **UNKNOWN** until the LAB records it.
- **Hour-scale soak, production RSS, the `baft` engine, multi-link failover interleaved with rotation,
  Reverse, UDP Reverse and Stream Resume.** Not exercised. Nothing in this document is LAB
  acceptance, and no transport tuple becomes `measured` because of it.
