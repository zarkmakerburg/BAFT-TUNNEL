# P2: simulated UDP path impairment (loss/jitter, NAT rebinding, PMTU)

**Status:** implemented 2026-12-05 as **simulated** tests. Every row below is labelled
**SIMULATED** and none of it is LAB acceptance, real-path measurement or a Preview promotion.
`transport.udp` stays `Unknown`, no tuple becomes `measured`, and Reverse / UDP Reverse keep their
**Preview** status. The plane stays opt-in and Direct-only in this pass.

**Related:** [ADR-0046](ADR-0046-udp-datagram-carrier-design.md) decisions 5, 12.8, 13, 16;
[TP-U_FAIL_CLOSED_AND_DOS.md](TP-U_FAIL_CLOSED_AND_DOS.md);
[UDP_CARRIER_SECURITY_REVIEW_PACKAGE.md](UDP_CARRIER_SECURITY_REVIEW_PACKAGE.md) §7.1;
[REMAINING_WORK_PLAN.md](REMAINING_WORK_PLAN.md).

## 1. What this closes, and what it does not

ADR-0046 decision 16 recorded real-path loss and jitter as unmeasured and refused to convert the
LAB's endpoint-injected row 5 into a path claim. NAT rebinding and PMTU had no test at all. The
remaining question for those three was not "can the plane be measured on a real path" — that needs
the LAB pair — but "does the plane behave the way the design says it must when the path drops,
delays, rebinds or cannot carry a datagram". That question can be answered without privileges and
without the LAB, and it is answered here.

What this does **not** establish:

- It is not a measurement of any real path's loss, jitter or PMTU, and it is not the Iran↔abroad
  path. A relay on `127.0.0.1` has no queueing, no congestion, no CGNAT and no ICMP.
- It is not LAB acceptance for anything, Direct included. Gate (e)'s two-host run remains the only
  path evidence, and Reverse / UDP Reverse acceptance remains separate.
- It is not a performance claim and not evidence about head-of-line blocking.
- It does not change the product surface: no config key, CLI verb, API route or panel control is
  added, and the tests are compiled only with `--features udp-carrier`.

## 2. Harness design

The harness lives in `src/udp_relay.rs` under `#[cfg(test)]` and is not a product path. It is a
plain userspace UDP relay:

```
client socket ──► forward plane ──► [ simulated path: near socket | far socket ] ──► serve plane ──► echo target
```

Each direction passes through one relay task with three deterministic impairments and no randomness:

| Control | Effect | Why it is modelled this way |
|---|---|---|
| `drop_every = N` | drops one packet in every N in each direction | a fixed pattern makes a failing run reproducible; no RNG seed to record |
| `delay_every = N`, `delay` | sleeps before forwarding one packet in N | delaying some packets reorders the stream without reordering on the sender's behalf |
| `max_packet` | drops any UDP datagram larger than the limit | what a path whose MTU is below the sender's assumption does silently |
| `rebind()` | switches the far side to a second socket with a new source port | a NAT refreshing a mapping changes the source port; the client socket and the entry side's path do not change |

Constraints that make this usable in CI and acceptable to the owner's safeguard list: ordinary
unprivileged UDP sockets only, loopback only, no raw sockets, no `CAP_NET_ADMIN`, no `CAP_NET_RAW`,
no `tc`/`netem`/`iptables`/`sysctl`, no root helper, no firewall or route change, and no shared
resource outside the test's temporary directory.

Impairment is applied to **QUIC packets**, not to application frames, because that is what a real
path sees. The plane's control traffic (handshake, ACKs, path validation) is exposed to the same
loss and delay as its datagrams, which is what makes the rebind test meaningful. Application
datagrams are never retransmitted by QUIC, so their loss surfaces as loss.

## 3. Test matrix

| # | Test (`src/udp_relay.rs`) | Impairment | Assertion | Label |
|---|---|---|---|---|
| 1 | `simulated_loss_and_jitter_preserve_surviving_datagrams_exactly` | drop 1 in 3, delay 1 in 4 by 8 ms, both directions | every surviving datagram is byte-exact at its own length; no sequence arrives twice (no retransmission or duplication); some datagrams are lost and some arrive; the serving plane forwarded no more than it read | **SIMULATED** |
| 2 | `simulated_nat_rebinding_keeps_the_authenticated_session_and_flow` | clean path; one rebind after the flow is established | the same client keeps receiving echoes after the source port changes; the target sees exactly one peer address, so the session and its flow were migrated rather than re-established | **SIMULATED** |
| 3 | `simulated_path_mtu_black_hole_never_truncates_and_small_datagrams_survive` | after the session is up, drop every datagram above 1200 bytes | the 1181-byte-payload (1200-byte frame) datagram is dropped whole and never arrives in truncated or fragmented form; a 64-byte datagram still succeeds afterwards on the same session | **SIMULATED** |

Reported from the last local run (2026-12-05, `cargo test --locked --features udp-carrier`):

- Test 1 carried **77 of 120** datagrams (`drop_every = 3` per direction) with every survivor
  byte-exact, no duplicate sequence, and `received=77 forwarded=77 replied=77` in the serving
  plane's own session line. The number is a property of the simulated pattern, not a loss figure
  for any path.
- Tests 2 and 3 passed as asserted; test 3's ceiling datagram was dropped by the 1200-byte path
  while the 64-byte datagrams before and after it were carried on the same session.

## 4. Why the PMTU case is the interesting one

The plane's frame is `MAX_DATAGRAM = 1200` bytes: 19 bytes of header plus `MAX_PAYLOAD = 1181`
bytes. That 1200-byte frame is not a 1200-byte UDP datagram: QUIC adds a short header and an AEAD
tag, and the DATAGRAM frame adds its own type and length, so the datagram on the wire is strictly
larger than the frame. (Arithmetic, not a measurement of `quinn`'s exact encoding.) A path with a
1200-byte MTU therefore drops the largest application datagram while carrying small ones — which
test 3 demonstrates — and the plane does not shrink, split or truncate the payload to fit. The
IPv6 minimum MTU of 1280 bytes leaves 1232 bytes of UDP payload, so the ceiling frame's headroom is
small: paths with a smaller MTU, or with additional encapsulation, are expected to black-hole the
largest datagrams. That is recorded here as a residual risk, not as a defect the simulated run
proves, and the fix (a smaller ceiling, or a per-path ceiling negotiated from the measured MTU) is a
protocol decision rather than a test.

## 5. Residual risks this does not retire

- **Real NAT behaviour.** A CGNAT may rewrite ports, time out a mapping faster than the QUIC idle
  timeout, or drop the old mapping asymmetrically. The simulated rebind changes one source port
  once; it does not model mapping timeout, port preservation, or a rebind while a large transfer is
  mid-flight.
- **Real PMTU.** Routers that drop ICMP "fragmentation needed", tunnel overheads and paths below
  1280 bytes are not modelled. DPLPMTUD behaviour on a real path is unmeasured.
- **Real loss and jitter.** Queueing, congestion, burst loss and radio jitter are absent from a
  loopback relay, so no delay or loss distribution may be quoted from these tests.
- **Reverse and UDP Reverse.** These tests exercise `direction=direct`. Reverse datagram acceptance
  remains its own gate and both stay **Preview**.
- **Ordering under a live session.** Test 1 sees reordering but does not quantify it; the plane's
  contract is "unordered and not reordered by us", not a measured reordering distribution.

Real-path evidence for these rows needs the registered two-host LAB pair and a run recorded with
hosts, commands, logs and digests; until then the rows above are **UNKNOWN** at path level and
**SIMULATED** at behaviour level.

## 6. Reproduction

```console
cargo test --locked --features udp-carrier udp_relay::tests::simulated -- --nocapture --test-threads=1
```

The tests bind only loopback ephemeral ports, need no privileges, write only a temporary directory
per test, and remove it on completion. They are part of the `udp-carrier` CI job's test set, so a
regression in loss, rebind or ceiling behaviour fails the ordinary build rather than a LAB run.
