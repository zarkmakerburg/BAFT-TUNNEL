# ADR-0058: UDP/datagram carrier — Reverse direction (design)

**Status:** Proposed 2026-12-04. Builds on ADR-0046 (UDP/datagram carrier design, accepted 2026-11-27) and ADR-0021 (connection topology and Reverse). Resolves the reverse-ingress gap recorded in ADR-0046 decision 15 and tracked in issue #244.

**Date:** 2026-12-04
**Related:** ADR-0046 (UDP/datagram carrier design), ADR-0021 (connection topology and Reverse), ADR-0039 (carrier link policy), ADR-0044 (engine-agnostic policy interface), issue [#244](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/244), ADR-0046 decision 15 (refusal, not silence).

## Context

ADR-0046 delivered the datagram plane for `direction=direct` only. A config that asks for `udp` on a Reverse tunnel is refused at validation with a named reason (ADR-0046 decision 15). The refusal is explicit and discoverable, but it leaves Reverse tunnels unable to carry datagrams — a gap that blocks any "UDP works in Reverse" claim and limits the Gaming/Trading benefit claims that depend on #244.

In Reverse mode the service node (behind NAT) initiates the outbound session to the public node. The public node owns the destination socket; the service node owns the user-facing socket. This is the inverse of Direct mode's symmetric socket ownership, and it requires splitting the datagram plane into a client-facing half and a target half.

This ADR defines the design for closing that gap without changing the Direct plane's contract, without introducing a TCP fallback, and without weakening any authentication or anti-amplification guarantee established by ADR-0046.

## Constraints (inherited from ADR-0046)

1. **Userspace and unprivileged.** Ordinary UDP sockets only. No raw sockets, no `CAP_NET_ADMIN`, no `CAP_NET_RAW` (ADR-0030).
2. **Same identity model.** Mutual TLS 1.3 against the configured CA with CRL enforcement and exact leaf-fingerprint pin. No plaintext mode (ADR-0046 decision 12.3).
3. **No hidden fallback.** A failed UDP path never becomes TCP silently; link policy (ADR-0039) decides switching and records the cause (ADR-0046 decision 6).
4. **Capability stays Unknown.** `transport.udp` and the engine's `datagram` capability stay `Unknown`/`Unsupported` until acceptance evidence exists (ADR-0046 decision 7).
5. **No selection surface before Preview.** No panel control, CLI verb, config key or API route selects the carrier until acceptance gates pass (ADR-0046 decision 8).
6. **QUIC is the implementation.** `quinn` + `rustls`, RFC 9221 datagrams beside QUIC streams, behind the non-default `udp-carrier` cargo feature (ADR-0046 decision 1).

## Carrier Design

### Reverse Topology

In Reverse mode, the tunnel session is initiated by the service node (behind NAT) toward the public node. The logical roles are:

| Role | Direct mode | Reverse mode |
|---|---|---|
| Session initiator | Either node | Service node (behind NAT) |
| User-facing socket owner | Entry node | Service node (entry) |
| Target socket owner | Exit node | Public node (exit) |
| QUIC endpoint (serve side) | Exit node | Public node (exit) |
| QUIC endpoint (forward side) | Entry node | Service node (entry) |

The key difference from Direct: in Reverse, the public node is the QUIC *serve* side (it owns the target socket and the QUIC endpoint), while the service node is the QUIC *forward* side (it owns the user-facing socket). The session is still initiated by the service node, so the QUIC handshake flows service→public, but the serve/forward socket ownership is swapped relative to Direct.

### Socket Split

The datagram plane must be split into two halves:

1. **Client-facing half** (`forward` side): owns the user-facing UDP socket. Receives datagrams from local clients, frames them, sends them over the QUIC session. Receives replies from the QUIC session, unframes them, delivers to clients.

2. **Target half** (`serve` side): owns the target UDP socket. Receives datagrams from the QUIC session, unframes them, sends to the target. Receives replies from the target, frames them, sends over the QUIC session.

In Direct mode, both halves run on different nodes that are peers. In Reverse mode, the halves run on different nodes where one (service) initiates the session. The split is the same; only the initiation direction changes.

### Session Initiation

The service node initiates the QUIC session to the public node's serve address. The handshake, authentication, and tunnel authorization proceed identically to Direct mode (ADR-0046 decisions 12.3, 12.7). The `reverse` flag in the control hello is set to `true` on both sides, and both sides verify the flag matches the configured direction (existing code: `hello.reverse == params.reverse`).

The QUIC endpoint on the public node listens on the configured serve address and accepts incoming sessions. The QUIC endpoint on the service node dials the public node's serve address. This is the same pattern as Reverse TCP (ADR-0021): the service node dials out, the public node listens.

### No Socket Binding on the Service Side for the Target

In Reverse mode, the service node does not bind a target socket. The target socket is on the public node. The service node binds only the user-facing socket. This means:

- `udp.listen` on the service node is the user-facing socket (receives client datagrams).
- `udp.target` on the public node is the destination socket (receives forwarded datagrams).
- `udp.remote` on the service node points to the public node's QUIC serve address.
- `udp.listen` on the public node is the QUIC serve address (accepts sessions).

### Configuration Validation

The current refusal in `validate_udp_plane` (config.rs) must be replaced with a mode-aware validation:

- `direction=direct`: existing validation (unchanged).
- `direction=reverse`: new validation path that checks:
  - `udp.listen` is a valid socket address (user-facing on service, QUIC serve on public).
  - `udp.target` is present and valid on the public node (destination).
  - `udp.remote` is present and valid on the service node (public node's QUIC address).
  - The engine is `tcp-tls` (same as Direct).
  - The build has `udp-carrier` feature (same as Direct).

The validation must reject configurations where both `listen` and `target` are on the same node (that would be Direct, not Reverse).

## Authentication

Authentication is identical to Direct mode and to Reverse TCP (ADR-0021, ADR-0046 decision 12.3):

1. **Mutual TLS 1.3** against the configured CA with CRL enforcement (including expiry).
2. **Exact leaf-fingerprint pin**: the peer's leaf certificate must equal the configured `peer_fingerprint` byte for byte after the handshake.
3. **Tunnel authorization hello**: carries tunnel id, direction, protocol generation, and both peer ids. Each side refuses a mismatch; both check the nonce echo (ADR-0046 decision 12.7).
4. **Direction flag**: `hello.reverse == params.reverse` must hold. A Reverse config cannot be replayed as Direct or vice versa.
5. **No plaintext mode.** A build or config that cannot satisfy authentication fails closed before a single datagram is forwarded.

The Reverse direction adds no new authentication surface: the same enrolled peer identity, pin, and URI SAN / Noise static-key model applies. The QUIC handshake flows service→public, and the public node's serve endpoint validates the service node's identity before accepting the session.

## Anti-Amplification and Replay Protection

### Anti-Amplification (inherited from ADR-0046 decision 12.4)

1. **No response larger than the triggering datagram before address validation.** QUIC's handshake (retry token) provides this; no application state exists before the handshake completes.
2. **No application state before handshake.** No flow map entry, no per-flow socket, no per-source allocation. The module answers only completed, authenticated sessions.
3. **Bounded per-peer state.** At most 8 live sessions, 8 concurrent handshakes, 2 concurrent handshakes per source address, 256 flows per session, 60 s idle expiry (ADR-0046 decision 12.5).
4. **Flood limit.** One token bucket per session (4096 datagrams/s, burst 512) on the serve side. Excess is dropped and counted (ADR-0046 decision 12.6).
5. **Listener drops unauthenticated datagrams without per-source allocation.** The QUIC endpoint answers only well-formed QUIC and drops everything else.

### Reverse-Specific Amplification Considerations

In Reverse mode, the public node is the QUIC serve side. An attacker who can send UDP packets to the public node's serve address could trigger QUIC handshakes. The existing anti-amplification measures (retry token, bounded state) apply unchanged. No new amplification vector is introduced because:

- The public node's serve endpoint is the same QUIC listener pattern used in Direct mode (exit side).
- The service node's forward endpoint dials out and does not accept unsolicited sessions.
- The reverse direction does not change the packet size ratio or the handshake cost.

### Replay Protection (inherited from ADR-0046 decision 12.2)

1. **Within a connection:** QUIC packet numbers and AEAD nonces prevent replay.
2. **Across connections:** fresh handshake keys per session.
3. **Tunnel authorization:** the control hello carries tunnel id, direction, protocol generation, and both peer ids. A session cannot be replayed into a different tunnel (ADR-0046 decision 12.7).
4. **Frame sequence numbers** are for loss accounting only, not replay defence.

No additional replay protection is needed for Reverse beyond what Direct already provides. The Reverse direction flag in the hello prevents a Direct session from being replayed as Reverse.

## MTU Handling

MTU handling is identical to Direct mode (ADR-0046 decisions 5, 12.8):

1. **Assumed minimum path MTU: 1200 bytes.**
2. **QUIC path-MTU discovery** where the dependency provides it; otherwise datagrams stay within 1200 bytes.
3. **Application-level ceiling: 1181 bytes payload** (19-byte header inside 1200-byte MTU).
4. **Oversized datagrams are refused, not truncated or fragmented.** A datagram above the ceiling is refused with a visible log line and counted as `dropped_oversize`. No conversion to a stream.
5. **No application fragmentation.** The application never fragments; QUIC handles path MTU internally.

Reverse mode does not change the MTU contract. The same 1200-byte assumption and 1181-byte ceiling apply to both directions. The NAT traversal in Reverse may introduce additional MTU constraints (e.g., NAT rebinding), but the application-level ceiling remains 1181 bytes.

## Loss and Ordering Semantics

Loss and ordering semantics are identical to Direct mode (ADR-0046 decision 5):

1. **Datagrams are unreliable and unordered.** No retransmission, no application reordering.
2. **Losses are counted, not hidden.** The plane reports loss without retransmitting.
3. **"No head-of-line blocking" is a property to measure, not a claim.** It must be verified by benchmark, not assumed.
4. **Cut and reconnect.** A lost session is reported, retried with bounded backoff (200 ms doubling to 5 s), and re-authenticated as a fresh session. No TCP fallback (ADR-0046 decision 12.9).

### Reverse-Specific Considerations

1. **NAT rebinding.** In Reverse mode, the service node is behind NAT. If the NAT mapping changes (rebinding), the QUIC session may break. The plane must detect this and reconnect with bounded backoff, re-authenticating as a fresh session. The existing reconnect logic (ADR-0046 decision 12.9) applies; NAT rebinding is an additional trigger for reconnect, not a new mechanism.
2. **Real-path loss/jitter.** The existing LAB measured injected loss/jitter (endpoint-injected). Real-path measurement on the Reverse topology is a separate acceptance item (ADR-0046 decision 16).
3. **PMTU on NAT paths.** NAT devices may impose additional MTU constraints. The 1200-byte assumption may be too optimistic for some NAT paths. QUIC path-MTU discovery handles this where available; otherwise the 1181-byte ceiling applies.

## Acceptance Gates

The Reverse direction must pass its own acceptance gates before any "UDP works in Reverse" claim:

| Gate | Description | Status |
|---|---|---|
| (a) Design | This ADR | Proposed |
| (b) Config validation | Replace refusal with mode-aware validation | Not started |
| (c) Implementation | Split socket ownership for Reverse; reuse QUIC handshake/auth | Not started |
| (d) Unit tests | Config validation, hello direction flag, socket split | Not started |
| (e) Fuzz target | Reuse existing datagram parser fuzz target (no new parser) | Not started |
| (f) Two-process loopback test | Reverse topology over loopback | Not started |
| (g) Two-host LAB | Real Reverse topology, Direct and Reverse separately, loss/jitter, NAT rebinding | Not started |
| (h) Status contract | `udp.json` and `/v1/status.udp` work in Reverse mode | Not started |

Gates (a)-(f) are repo-only. Gates (g) requires the registered LAB hosts.

## What This ADR Does Not Decide

1. **Performance claims.** No throughput, latency or "faster than TCP" claim may be made until the wired plane is benchmarked (ADR-0046 decision 17).
2. **Default-on.** The plane stays opt-in (`udp-carrier` feature, config-gated) regardless of direction (ADR-0046 decision 18).
3. **Stable promotion.** The plane stays Preview until all acceptance gates pass for both directions.
4. **NAT traversal strategy.** Whether to use STUN, hole punching, or rely on the Reverse tunnel's existing outbound initiation is left to implementation. The tunnel's Reverse mode already solves NAT traversal for TCP; the UDP plane reuses the same session.
5. **Concurrent Direct and Reverse on the same tunnel.** Not supported; a tunnel has one direction.

## Classification of Open Questions

| Question | Classification | Rationale |
|---|---|---|
| Does QUIC handshake work reliably through NAT in Reverse? | Must fix before release | Core functionality; untested |
| What happens on NAT rebinding mid-session? | Must fix before release | Affects reliability; needs LAB evidence |
| Is 1200-byte MTU sufficient for all NAT paths? | Safe to ship with documented limitation | QUIC PMTUD handles it where available; document assumption |
| Should the service node bind a QUIC listener for fallback? | Safe to ship with documented limitation | Not needed for Reverse; document as out of scope |
| Can the per-tuple benchmark be reused for Reverse? | Post-release improvement | Benchmark infrastructure exists; Reverse adds a new topology |
| Should Reverse UDP support concurrent datagram classes? | Post-release improvement | ADR-0044 maps profile rows to datagram classes; not in scope for this ADR |

## Risks to Measure, Not Assume

- NAT rebinding may break QUIC sessions mid-flight; reconnect behaviour must be measured, not assumed.
- Real-path loss/jitter on Reverse topology is unmeasured (ADR-0046 decision 16).
- PMTU black holes on NAT paths may cause silent datagram loss.
- The service node's user-facing socket is reachable only from the local network; external clients cannot reach it directly (by design, same as Reverse TCP).

## Consequences

1. **Config validation changes.** `validate_udp_plane` in `src/config.rs` must accept `direction=reverse` when all Reverse-specific checks pass.
2. **Socket ownership changes.** The serve side (public node) binds the target socket; the forward side (service node) binds the user-facing socket. No new socket types.
3. **No new authentication surface.** Reuses existing Reverse TCP authentication.
4. **No new anti-amplification surface.** Reuses existing QUIC handshake and bounded state.
5. **Status contract unchanged.** `udp.json` and `/v1/status.udp` work identically in both directions; `mode` field distinguishes serve/forward.
6. **Release notes must say "Direct only" until this ADR's acceptance gates pass.** No "UDP works in Reverse" claim before gate (g).

## References

- ADR-0046: UDP/datagram carrier design (accepted 2026-11-27)
- ADR-0021: Connection topology and Reverse
- ADR-0039: Carrier link policy
- ADR-0044: Engine-agnostic policy interface
- Issue #244: TP-U UDP/datagram carrier: prerequisite for Gaming/Trading benefit claims
- `src/udp_relay.rs`: wired datagram plane (Direct only)
- `src/config.rs`: `validate_udp_plane` (refusal site)
- `UDP_CARRIER_SECURITY_REVIEW_PACKAGE.md`: security review package