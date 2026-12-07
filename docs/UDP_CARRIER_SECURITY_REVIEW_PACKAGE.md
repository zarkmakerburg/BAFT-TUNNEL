# TP-U: archived security assessment package — UDP/datagram carrier

> **Owner decision 2026-12-07:** this package is retained as optional historical assessment material. Independent/external review and reviewer sign-off are not required gates. The applicable technical tests, threat analysis, LAB evidence and owner risk disposition are defined in [ADR-0046](ADR-0046-udp-datagram-carrier-design.md) and [SECURITY_ACCEPTANCE_POLICY.md](SECURITY_ACCEPTANCE_POLICY.md).

**Status:** Prepared 2026-11-29; **resolved by owner delegation the same day** — the open items are
now explicit decisions in [ADR-0046](ADR-0046-udp-datagram-carrier-design.md) decision 12, the
implementation is `src/udp_relay.rs`, and the acceptance harness is
`lab/real-hosts/udp-lab-stage.sh` with `.github/workflows/udp-lab.yml`. This is the input to **gate (b)** of
[ADR-0046](ADR-0046-udp-datagram-carrier-design.md) — "an independent security review of this design
and its threat model before anything beyond a prototype merges". **The review itself has not
happened.** This document is written by the implementer, so it is a *self*-review and explicitly does
not satisfy (b); its purpose is to make an independent reviewer's job bounded and checkable, and to
state up front which questions the repository cannot answer about itself.

Gate order (ADR-0046 decision 9): (a) dependency/licence — **delivered**;
(b) independent security review — **not performed; closed as an owner-delegated risk decision** ([ADR-0046](ADR-0046-udp-datagram-carrier-design.md) decision 14), this document stays its input; (c) fuzz + CI loopback — **delivered**;
(d) per-tuple benchmark — **delivered**; (e) two-host LAB — **delivered 2026-11-29**, see §7.1; (f) fail-closed/DoS write-up —
**delivered**. Product surface (config key, CLI verb, API route, panel control) stays forbidden until
(b) and (e) pass (decision 8). Owner decision 11 (2026-11-29) makes UDP a required product capability
and keeps this order unchanged.

## 1. Scope of what a reviewer must judge

In scope, and only this:

| Artifact | What it is |
|---|---|
| `src/udp_carrier.rs` (742 lines, feature `udp-carrier`) | The whole prototype: two bounded parsers, QUIC server/client configs, accept/connect, hello, datagram send/receive, and the tests |
| `Cargo.toml:28,35` + `Cargo.lock` | `quinn 0.11.12` (optional, non-default), `quinn-proto 0.11.19`, `quinn-udp 0.5.16`, `rustls 0.23.46`, `ring 0.17.14` |
| `fuzz/fuzz_targets/udp_datagram.rs` | Both parsers under libFuzzer |
| `src/udp_carrier_bench.rs` (test-only) | Loopback carrier comparison; no product code |
| `docs/TP-U_DEPENDENCY_AND_LICENCE_REVIEW.md` | Gate (a), amendments A1-A7 |
| `docs/TP-U_FAIL_CLOSED_AND_DOS.md` | Gate (f) behaviour table and unverified list |

Out of scope: any claim about performance, real paths, filtering, NAT rebinding or the Iran-to-abroad
path (gates (d)/(e) and their evidence labels), and the product surface that does not exist yet
(decision 8) — section 6 sketches it so the reviewer can reject it early rather than after it is built.

## 2. Assets and trust boundaries

1. **Peer identity.** The carrier's only trust anchor is one pinned certificate per side; there is no
   CA bundle, no system roots, no plaintext mode (`client_config`, `udp_carrier.rs:184`). A datagram
   can only arrive on a connection that completed the QUIC handshake, so the datagram plane inherits
   the stream plane's authentication — but note it does **not** yet inherit `tunnel.rs`'s
   *authorization* (tunnel id, direction, protocol version), because no product path wires it: the
   prototype authenticates a peer and stops there.
2. **The datagram frame.** `BUD1 | version | sequence(u64) | length(u16) | payload`
   (`encode_datagram`, `:51`; `decode_datagram`, `:70`), 15-byte header, payload capped at
   `MAX_DATAGRAM - header` and additionally at the peer's negotiated `max_datagram_size`.
3. **The control hello.** `BUH1 | version | id_len | peer_id | nonce(16)` (`encode_hello` `:113`,
   `decode_hello` `:128`), read with a 128-byte bound (`MAX_HELLO`, `:23`), peer-id charset validated
   (`validate_peer_id`, `:98`), and the reply must echo the caller's nonce (`send_hello`, `:221`) so a
   recorded reply cannot be replayed at a fresh caller.
4. **Boundaries the reviewer should treat as hostile:** everything arriving on the UDP socket before
   the handshake; every datagram frame after it; the hello stream; and the peer process itself.

## 3. Properties ADR-0046 requires, and the honest status of each

| # | Required property (ADR decision) | Status | Where it stands |
|---|---|---|---|
| 1 | No response larger than the triggering datagram before address validation (decision 4) | **Delegated, unverified** | The module sets no retry/token policy and no custom anti-amplification logic; whatever exists is `quinn`'s default. Nothing in-repo tests it. **The reviewer must establish what `quinn 0.11.12` does by default and whether it is sufficient**, because this is the property that decides whether a listener is safe to expose. |
| 2 | A retry token "or equivalent" (decision 4) | **Not configured** | No `use_retry`-style switch is set anywhere in the module; `quinn-proto 0.11.19` exposes no such setter in the reviewed version, so the equivalent must come from endpoint configuration or an explicit decision that the default suffices. |
| 3 | Bounded per-peer state and handshake concurrency (decision 4) | **Not implemented** | There is no accept loop: `accept` (`:200`) completes one connection per call. A product listener needs a concurrency bound and per-source accounting; designing it now would invent the surface decision 8 defers, so it is a **precondition of the wiring PR**, not of this prototype. |
| 4 | A listener that answers only well-formed QUIC and drops the rest without exhaustible per-source allocation (decision 4) | **Delegated to `quinn`, unverified** | Same evidence as row 1; the module adds no per-source allocation before the handshake. |
| 5 | Parser fuzz target (decision 4/9c) | **Delivered** | `fuzz/fuzz_targets/udp_datagram.rs`, smoke-run in CI (`fuzz-smoke`, `udp-datagram` job). |
| 6 | Both parsers refuse malformed input without crashing, per message, session survives | **Tested** | `…::malformed_and_oversize_datagrams_fail_closed_per_message` (`:597`), `…::datagram_and_hello_round_trip_and_refuse_malformed_input` (`:309`). |
| 7 | Authentication fail-closed; no plaintext mode | **Tested** | `…::handshake_failure_is_fail_closed` (`:527`). |
| 8 | Session close fails reads rather than hanging | **Tested** | `…::closed_session_fails_reads_instead_of_hanging` (`:556`). |
| 9 | Loss is visible, never repaired behind the caller's back | **Tested** | `…::datagram_loss_is_not_retransmitted` (`:695`). |
| 10 | No hidden TCP fallback (decision 6) | **Structural** | The module contains no other carrier; nothing to fall back to. |
| 11 | No application fragmentation; 1200-byte path assumption (decision 5) | **Tested at the send path** | `send_datagram` (`:272`) refuses above `MAX_DATAGRAM` and above the negotiated size; `quinn` handles path MTU. Nothing measures PMTU discovery on a real path (gate (e)). |
| 12 | Application-level flood control on an established session | **Gap, documented** | No rate limit; each datagram costs a bounded parse plus a ≤1185-byte copy, and the caller's receive loop is unbounded (gate (f) table). A product listener must bound it **and** define back-pressure semantics; today it would be an unbounded fan-in. |
| 13 | Per-endpoint connection/memory cap | **Gap, documented** | 256 KiB send + 256 KiB receive datagram buffers and a 20 s idle timeout per connection (`transport_config`, `:153`); no endpoint-wide cap. |
| 14 | Identity same as the TCP engines, and authorization unchanged in `tunnel.rs` (decision 3) | **Not wired** | Borrowed certificate pinning only. The production path must reuse `handshake`/`authorization` so tunnel id, direction and protocol version are enforced exactly as for TCP; the wiring PR is where that is proved. |

Rows 1-4 and 12-14 are the substance of the review. Rows 5-11 are already pinned by tests and are
included so the reviewer can spend its time on the open ones.

## 4. Questions the reviewer is asked to answer

1. Is `quinn 0.11.12`'s default server behaviour sufficient for rows 1-2 and 4 — that is, would the
   prototype as merged be exposed to a trivial reflection/amplification or spoofed-source flood if a
   listener were added verbatim? If not, name the configuration change (retry, token, handshake
   limits, header size) rather than a redesign.
2. Are the frame and hello parsers free of panics, unbounded allocation and length-confusion on
   adversarial input, given `decode_datagram`/`decode_hello` and the fuzz corpus? (The fuzz target
   exists; its coverage depth is the reviewer's to judge.)
3. Does the nonce echo in `send_hello` (`:221`) actually bind the control plane, or can a reply be
   replayed/reflected in a way the current check misses? Is the nonce a security control at all, or
   merely liveness?
4. Is the datagram plane's lack of replay protection acceptable **given** that it is unreliable and
   unordered by design (ADR decision 5) and that the sequence number is informational? State the
   residual risk in concrete terms (what an observer or on-path attacker can inject or reorder), and
   say whether the shipped carrier must add a per-datagram authentication tag or whether QUIC's
   per-packet AEAD plus the tunnel's own payload protection is the intended boundary. **The owner's
   decision 11 says "authentication and encryption follow the tunnel's security model", so this
   question decides whether the tunnel's payload protection is required before the carrier ships.**
5. What must the *wiring* PR prove before a listener exists (bounded accept, per-source accounting,
   flood limits, MTU behaviour, connection caps), and which of those must be in the same PR rather
   than a follow-up?
6. Is the 1200-byte cap and the "no application fragmentation" stance consistent with the owner's
   acceptance list in section 7 (multiple datagram sizes, IPv6 minimum MTU), or does the first
   product version need an explicit answer for payloads above it?

## 5. What this package is not

- Not a review, an audit, a penetration test or a sign-off. It is a scope statement plus the
  implementer's own reading; the owner uses the evidence and limitations in section 3 to disposition the remaining risks; external reviewer confirmation is not required.
- Not a product claim: `transport.udp` stays `Unknown`, `datagram` stays `Unsupported`, the default
  build still contains zero `quinn` packages, and the tunnel carries no datagram (measured
  2026-11-29, ADR-0046 decision 11.5).
- Not a performance statement: gate (d)'s loopback run measured UDP 1.5-1.9× slower at the median
  with 0.62-0.75× echo throughput, so no benefit is shown and none is claimed.

## 6. What the wiring PR will look like (for early rejection, not yet built)

Constraints it must satisfy: decision 8 (nothing before (b) and (e)), decision 11.2 (own datagram
path, boundaries preserved, no UDP-over-TCP-stream), decision 11.3 (LAB criteria), and the existing
config discipline (`deny_unknown_fields`, explicit validation, no default change).

1. New optional config members on top of the existing modes: a `udp` object with `listen` (forward
   side) or `target` (serve side), plus `max_datagram` and idle/eviction bounds. Absent means today's
   exact behaviour; no default build change and no new dependency (the feature stays non-default).
2. The datagram session is established with the same certificate/identity files, the same
   `server_name`/pin validation and the same tunnel id/direction authorization as the TCP engines —
   reusing `handshake`/`authorization`, not a parallel identity path.
3. A bounded accept loop (handshake concurrency cap, per-source accounting, flood limit, connection
   cap) and a per-client UDP mapping with idle expiry on the forward side, so a datagram flow cannot
   exhaust the process; the numbers are chosen before the run and recorded.
4. Exact per-datagram accounting in the logs and in the LAB evidence: sent, received, dropped at the
   frame layer, dropped at the mapping layer, and the tuple's datagram-size histogram.
5. Refusal paths: `udp` with the feature not compiled is a config error at validate time, never a
   silent TCP fallback.

## 7. Gate (e) acceptance checklist (from owner decision 11.3)

Two hosts, one at a time, cleaned up, Direct first and Reverse separately (ADR decision 9e), each row
recorded with Run ID, SHA, binary and artifact hashes:

1. **Send and receive:** a UDP payload from the near side arrives byte-exact at a real echo target on
   the far side.
2. **Reply path:** the reply returns to the originating near-side socket, byte-exact.
3. **Concurrent TCP and UDP:** a bulk TCP flow and the datagram flow at the same time; both complete,
   neither starves, and the TCP arm's numbers are reported next to the UDP arm's.
4. **Datagram sizes:** several sizes including small (64 B), a DNS-like 512 B, a QUIC-like 1200 B and
   one above the 1200-byte cap — the last one must be refused visibly, not silently fragmented.
5. **Loss and jitter:** impaired path (loss and delay variation), with loss counted at both ends and
   no retransmission.
6. **No leak outside the tunnel:** capture or socket accounting on both hosts proving no datagram
   reaches the target port except through the tunnel, and that no plaintext UDP is emitted where it
   should not be.
7. **Disconnect/reconnect:** kill the carrier mid-flow, confirm failure is visible and no silent TCP
   substitution, then confirm a fresh session recovers and the mapping expires cleanly.
8. **Host hygiene:** `listeners=3`, `FW_DRIFT=none baft_fw_rules=0` before; `HOST_CLEANUP=PASS` and
   `E2E_REMOTE_TMP_CLEANUP=pass` on both hosts after.

Failure of any row leaves gate (e) open and the product answer at "does not carry UDP".

## 8. Reproduction of the current state

```console
# the prototype's own evidence, unchanged by this document
cargo test --locked --features udp-carrier udp_carrier::tests::
cargo test --locked -- --list | grep -c udp_carrier        # 0 without the feature
cargo tree --locked -e normal --prefix none | grep -c '^quinn v'   # 0 in the default graph

# the measured product answer (2026-11-29): no datagram path at all
ss -lun | grep -E ':(PORT_A|PORT_B) '                      # empty: the tunnel binds TCP only
```

## 7.1 Gate (e) result (2026-11-29)

Run [46237098861](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46237098861) on `main`
`74e3b76ca1d9a1c26cb94b18bb1dcccb6c30d50a`, with the binary built from that SHA with `--features udp-carrier`;
artifact `udp-lab-evidence-46237098861`, sha256 `1dae7a4a1fce59701ed4a96f272a96d5ec6852a71cdb2530c5603daa5c5c9041`.
Every row of the checklist above passed on the registered pair in one serialized run:

| # | Row | Result |
|---|---|---|
| 1 | Send and receive | 64 B, 512 B, 1181 B — 20/20 byte-exact each, 0 retries |
| 2 | Reply path | `replies_byte_exact=true` |
| 3 | Concurrent TCP and UDP | TCP 8388608/8388608 byte-exact in 1.698 s; 1181 B datagrams 50/50 byte-exact at the same time |
| 4 | Datagram sizes | 1300 B refused, no reply, product log line `refusing a datagram of 1300 bytes ... above the 1181-byte payload ceiling` |
| 5 | Loss and jitter | 100 sent / 80 received / 80 byte-exact, `loss_pct=20.0`, `rtt_stdev_ms=12.32` — **injected at the endpoint**, not the path |
| 6 | No leak outside the tunnel | `leak_to_target_from_non_loopback=0`; only loopback sockets to the destination port |
| 7 | Disconnect/reconnect | `session to 95.182.94.102:18301 lost; reconnecting in 200 ms (no TCP fallback)`; 20/20 byte-exact on a fresh session |
| 8 | Host hygiene | both hosts `pass`: listeners 3/3 TCP, 2/2 UDP vs their own baseline, `fw_rules=0`, `run_procs=0`, temp cleanup `pass` |

Limits of this result, stated the same way the rest of this document states its unknowns: one path, one window,
`direction=direct`, loss/jitter injected at the endpoint, no NAT rebinding or PMTU probe, session counters logged
but not persisted, and gate (b) is the owner-delegated decision 12 rather than an independent review.

## 7.2 Decisions that carry this package into `v0.4.0` (2026-11-29)

ADR-0046 decisions 14-18 settle, as owner-delegated decisions, what this document left open: the
missing independent review (14), the Direct-only gap (15), endpoint-injected rather than path loss (16),
the wired plane's unmeasured benchmark (17) and the artifact/feature split (18). Their combined effect on
this package: every "open" row above is either delivered or a **recorded risk accepted for a Preview,
opt-in plane**, and no row becomes a claim a reviewer would have made. The release notes carry the same
wording, so the release page cannot be more optimistic than this file.
