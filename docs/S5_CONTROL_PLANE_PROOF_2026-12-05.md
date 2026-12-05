# S5 control-plane proof pass — 2026-12-05

**Status: S5 remains OPEN.** This document is a fix-and-prove pass by the implementing agent, not an
independent review. It adds evidence and two regression tests; it does not sign S5 off, closes no
gate that requires a reviewer outside the authors, and changes no Preview/Stable status.

| | |
| --- | --- |
| `main` at this pass | `46b0b18d96a3a2aa566bb3b9b56ea5c9fcc5709b` (fetched and confirmed at the start; unchanged from the previous session's merge) |
| Branch | `security/s5-control-plane-proof` |
| Scope | Agent authorization, enrollment/pairing secrets, PKI/CRL, fail-closed helper/Hub paths |
| Not touched | the upgrade/rollback lane, `transport.udp`, Reverse/UDP Reverse/Stream Resume status |
| Author | Codebuff agent (implementer). **Not** an independent reviewer. |

## 1. What was proved, and how

The pass read the real code paths rather than the ADRs, then added evidence where the property was
only asserted. Two regression tests were added; both were checked for *sensitivity* by breaking the
property they guard and confirming they fail (that scaffolding is not in the diff).

| proof | test | sensitivity check |
| --- | --- | --- |
| A Member certificate the Fleet CA has revoked cannot reach the running Hub's rules at all — the TLS handshake fails before any HTTP is exchanged — and the refused attempt leaves the inventory exactly as it was (row present, `last_seq` unchanged) | `tls::tests::revoked_member_is_refused_by_the_live_hub_and_the_inventory_is_unchanged` | revoking the *keeper* certificate instead makes the revoked Member reach the rules (`Ok(429)`) and the test fails (`a revoked Member must be refused before the Hub's rules run: Ok(429)`); the control assertion on the still-valid Member then also fails |
| an Agent API request without a valid bearer token is refused before any route runs: nothing is queued for the root helper and no desired state is written; the same requests with the token do reach their routes | `agent::tests::unauthorized_requests_never_reach_a_mutating_route` | disabling the token comparison (`if false && !constant_time_eq(…)`) makes the test fail, and the unauthorized provisioning request reaches the helper path (30 s wait) — i.e. the directory stays empty only because the request was refused |

The first test also covers the "rejected request still mutates state" question for the Hub: a refused
report cannot create a row (the handshake never completes) and cannot advance or delete an existing
one.

## 2. Findings

Severity is about the control-plane invariant, not about exploitability from the internet.

| id | severity | finding | file:line | reproduced | resolution |
| --- | --- | --- | --- | --- | --- |
| S5-CP-1 | **Medium** (evidence gap, not a code defect) | Revocation was proved only at the handshake level (`fleet_mtls_handshake` in `src/tls.rs`); nothing exercised the *running* `fleet_hub::serve` listener, so "a revoked member cannot reach the rules" and "a refused report changes nothing" were asserted by reading, not demonstrated. | `src/tls.rs:1541-1560` (old coverage); `src/fleet_hub.rs:283-341` (listener, untested with a CRL) | yes — new test fails when the wrong certificate is revoked | fixed by the new end-to-end test above |
| S5-CP-2 | **Medium** (evidence gap) | The Agent API's 401 path was tested for read routes (`/v1/status`); no test showed that an unauthorized *mutating* request (`/v1/fleet/hub/provision`, `/v1/fleet/hub/restart`, `/v1/tunnel/remove`, `PUT /v1/desired`) performs no side effect, e.g. queues a root-helper request. | `src/agent.rs:1005-1010` (token gate), `4590-4622` (provision route) | yes — new test fails when the gate is removed | fixed by the new HTTP-boundary test above |
| S5-CP-3 | Low (documented limitation, unchanged) | Revocation of an *already established* session is not immediate: `ReloadingAcceptor` re-evaluates new connections only, so a live session from a revoked certificate survives until it ends or the unit restarts. | `src/tls.rs:304-311` (documented), `ReloadingAcceptor::current` | n/a — by design | recorded, not changed; it is the documented contract and would need a session-kill path plus its own acceptance |
| S5-CP-4 | Low (OpenSSL invocation, unchanged) | `pair_ca::revoke` shells out to `openssl ca -revoke` with a temporary file named from `rand::random::<u64>()`; correctness depends on the CA database, which is the same file the helper owns root-only. | `src/pair_ca.rs` `revoke()` | no reproduction attempted | no change: the file is written `0600` in the CA directory (root-only) and OpenSSL refuses a serial it did not issue; the earlier redaction fix (#656) keeps stdout/stderr out of errors |

No Critical or High finding was found in the paths inspected. That is a statement about this pass,
not a claim that none exists: §4 lists what was not examined.

## 3. Invariants checked, with where they are enforced

| invariant | enforcement |
| --- | --- |
| The Agent API is loopback-only and bearer-token protected; the token is 32 bytes from `OsRng`, written `0600`, compared in constant time | `src/agent.rs:95-96` (loopback refusal), `61-66` (token), `1006` + `5240` (`constant_time_eq`) |
| The Unix control socket authorises by peer uid from `SO_PEERCRED`, failing closed when it is unavailable | `src/control_socket.rs:284-373` |
| Fleet node identity, serial and EKU come from the authenticated leaf, never from the report body; `anyExtendedKeyUsage` is refused; exactly one Fleet URI SAN and the matching DNS SAN are required | `src/fleet_hub.rs:57-116` (`peer_identity`), `src/fleet.rs:158-192` (`accept` uses `peer.node_id`) |
| A tunnel certificate is not a Fleet node, and a certificate with no Fleet EKU is refused | `src/fleet.rs:159-161` (`profile_allows`) with `src/fleet_hub.rs` tests |
| Replay and rate limits are per certificate serial; a new certificate resets the sequence deliberately | `src/fleet.rs:169-192` (`Replay`, `TooFast`, `MIN_REPORT_INTERVAL_S = 5`) |
| Enrollment tokens are stored hashed, compared in constant time, single-use, 15-minute TTL, three wrong attempts close the offer, and a failed CSR still consumes the token | `src/fleet_enroll.rs:112` (`ct_eq`), `184-240` (`submit`), `299-310`, `821` (tests) |
| Pairing tokens are compared in constant time and the offer expires | `src/pair_proto.rs:158`, `395` |
| CRL checking is mandatory for both TLS roles; an expired CRL, a CRL from the wrong issuer, an untrusted client and an expired client all fail closed; replaced material is reloaded per connection and unloadable material refuses connections | `src/tls.rs:381-390` (`server_config`), `289-300` (`client_config`), `304-365` (`ReloadingAcceptor`), tests at `683-800`, `1310-1360` |
| The root Fleet helper validates every field the unprivileged Agent can influence (`hub_name` as a node id, `dial_san` as a TLS name, `listen` as `ip:port` with a non-zero port) before touching the filesystem | `src/fleet_helper.rs:198-236` |
| Partial provisioning is rolled back: each failed write removes the files written before it, and `create_new` refuses reuse, so no half-configured Hub is left behind | `src/fleet_helper.rs:319-368` |
| The Fleet Hub has no control action: one route, report-only, bounded head/body, no chunked bodies, duplicate `Content-Length` and `Transfer-Encoding` refused | `src/fleet_hub.rs:19-31`, `195-283` |
| An Agent restart is refused unless the installed config carries the managed Hub credential or a valid Member config | `src/fleet_helper.rs:365-380` (`validate_restart_agent_config`) |

## 4. UNKNOWN / not verified here

- **Independent review.** S5's closing condition is a reviewer outside the authors and implementers.
  Nothing in this document satisfies it.
- **Two-host LAB key custody and revocation.** No run in this pass touched the registered hosts, so
  "a revoked certificate is refused by the deployed pair, with the CA key on the other host" is
  **UNKNOWN**. The evidence here is local, generated PKI.
- **Encrypted credential mode** (`systemd-creds` seal on the Hub key): unchanged, **UNKNOWN**.
- **Fleet-driven update, systemd upgrade carrying payload, power loss/disk-full**: **UNKNOWN**.
- **Revocation of a live session** (S5-CP-3): by design not immediate; not measured end to end.
- **The datagram plane's reverse topology** (`udp-carrier`, ADR-0058): its direction binding is
  enforced in the hello (`src/udp_relay.rs:1270`, reply at `1582`) and refused on mismatch, but it
  stays **Preview** and is out of scope for an S5 claim.

## 5. Reviewer commands

```bash
cargo +1.88.0 fmt --all -- --check
cargo +1.88.0 clippy --locked --all-targets -- -D warnings
cargo +1.88.0 test --locked --bin baft-tunnel revoked_member_is_refused_by_the_live_hub -- --nocapture
cargo +1.88.0 test --locked --bin baft-tunnel unauthorized_requests_never_reach_a_mutating_route -- --nocapture
# the existing revocation and CRL matrix
cargo +1.88.0 test --locked --bin baft-tunnel tls::tests -- --nocapture
```

The two new tests need `openssl` on `PATH` (the Fleet CA is created and the CRL regenerated with it),
the same requirement the existing CRL tests already have.
