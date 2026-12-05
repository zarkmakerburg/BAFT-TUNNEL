# P2: Direct stall detection, rotation and soak (simulated path)

**Status:** implemented 2026-12-05 as **simulated** tests against `main`
`b5b8b50bb444df59eba02557c7b2c22ce5ef4075` (before this change). Every result here is labelled
**SIMULATED** or **UNKNOWN**; none of it is LAB acceptance, path measurement or a Preview
promotion. Reverse, UDP Reverse and Stream Resume stay **Preview**, and no Stable or
Production-ready claim is made.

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

Ordinary TCP sockets only: no `CAP_NET_ADMIN`, no `CAP_NET_RAW`, no `tc`/`netem`/`iptables`/`sysctl`,
no firewall, route or root helper change; the only socket option used is an unprivileged `SO_RCVBUF`
on the relay's own sockets.

| # | Test (`src/tunnel.rs`) | What it establishes | Label |
|---|---|---|---|
| 1 | `direct_stall_is_detected_within_the_documented_bound_and_a_slow_path_survives` | a black-holed Direct path is declared dead and redialed inside the documented end-to-end window, while a 100 KiB/s trickling path on the same server completes round trips for the same period and is never redialed | **SIMULATED** |
| 2 | `direct_rotation_and_stall_soak_is_bounded_and_payload_exact` | one stream open across several rotations loses, duplicates and reorders nothing; retired carrier connections are torn down; eight rotation cycles and two stall/recovery cycles complete with bounded descriptor, thread and memory growth | **SIMULATED** |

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
```

The first takes about 42 s and the second about 96 s, both because they wait through the documented
detection window. They bind loopback ports only, create one temporary directory per server, and need
no privileges. A regression in stall detection, in rotation payload integrity, in retired-carrier
teardown or in descriptor/thread/memory growth fails these tests in the ordinary `rust` CI job.

The soak's isolated child can be inspected directly:

```console
BAFT_DIRECT_SOAK_CHILD=1 target/debug/deps/baft_tunnel-* --exact tunnel::tests::direct_rotation_and_stall_soak_is_bounded_and_payload_exact --nocapture
```
