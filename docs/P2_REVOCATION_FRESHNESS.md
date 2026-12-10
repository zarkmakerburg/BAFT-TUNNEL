# Revocation and authorization freshness: what a revoked peer can still do

**Evidence level: LOCAL SIMULATION + CI (hosted runner). Not LAB, not Stable, not Production, not
independently reviewed.**

**Current interpretation (2026-12-11):** the measurements below retain their recorded baselines.
The behaviour summary includes the later P1-R2 reload fix; P1-R1 remains an open owner decision.
Acceptance follows [SECURITY_ACCEPTANCE_POLICY.md](SECURITY_ACCEPTANCE_POLICY.md): independent
reviewer sign-off is not a gate, while technical evidence and residual-risk disposition remain required.

Scope: on `main` `b64ab8566d9ff4d32ba3a76b89918f888f83e55d` (the PR #669 squash merge), establish by
execution — not by reading code — what happens to a session's authorization in three situations:

1. a peer is revoked **mid-session**;
2. a revoked peer tries a **fresh establishment**;
3. a credential that was valid under the **previous** authorization set is **replayed** after it.

Everything below is loopback on one Linux host with the product's own PKI helpers (`pair_ca`), its own
TLS `serve`, its own forwarding supervisor and its own datagram plane. No CA service, no external
process and no LAB host is needed for the properties measured here, so none of them is reported
UNKNOWN for that reason.

## 0. The properties, stated as the product behaves

| Case | Behaviour | Where the test lives |
|---|---|---|
| Revocation mid-session (Direct/TLS) | **The live session is not re-evaluated.** It keeps carrying byte-exact on the credential it presented at handshake, indefinitely; there is no time bound. Every *new* establishment is refused. | `tunnel::tests::revoked_peer_keeps_carrying_on_the_live_direct_session_and_the_next_establishment_is_refused` |
| Revocation mid-flow (datagram) | The established flow keeps carrying (a live session is not re-evaluated), and a CRL pushed onto a **running** plane applies to handshakes that start after the plane observes and loads it, without a restart — fixed after this pass measured the gap; see [P1_UDP_CRL_FRESHNESS.md](P1_UDP_CRL_FRESHNESS.md). | `udp_relay::tests::simulated_crl_pushed_under_a_live_flow_applies_to_new_handshakes_without_a_restart` |
| Revoked peer, fresh establishment | Refused on both planes, with no usable session or forwarded bytes. The Direct/TLS diagnostic tier depends on alert timing; see §2.1 and P1-R3. | the first name above (Direct/TLS) and `udp_relay::tests::simulated_revoked_client_certificate_is_refused_by_the_datagram_plane` (datagram) |
| Stale credential replay | A credential saved before revocation cannot establish a new session after it. Refusal is deterministic; its Direct/TLS diagnostic tier is not. | `tunnel::tests::credentials_saved_before_a_revocation_cannot_be_replayed_after_it` |

Both planes verify peer certificates **at handshake time** and do not re-evaluate established
sessions. The TCP tunnel multiplexes forwarded connections as streams on one session, so opening a
new stream does not perform another certificate check. For new handshakes, the TCP acceptor checks
its PKI files per accepted connection; the datagram serving plane polls its files on a 250 ms
cadence and rebuilds its server configuration when they change, refusing new handshakes if the changed
material does not load. Its forwarding half checks the files when it dials. This cadence is not a
hard real-time revocation bound: handshakes already started use their existing configuration, and
established sessions retain the P1-R1 boundary. The former process-lifetime datagram verifier was
P1-R2, fixed in [P1_UDP_CRL_FRESHNESS.md](P1_UDP_CRL_FRESHNESS.md).

## 1. What was measured

### 1.1 Revocation applied to an already-established Direct/TLS session

Real per-pair CA (OpenSSL database, `pair_ca::create`), two leaves (`public-node`, `service-node`), the
product's `serve` on a prebound listener with a loopback echo target, and a forwarding supervisor that
dials it over TLS 1.3 with mutual authentication and the CA's CRL. Then:

1. a 64 KiB+3 payload is echoed byte-exact through the live session (the control that the credential
   was valid);
2. `pair_ca::revoke` revokes the service leaf in the CA database and rewrites `ca.crl` — the same file
   the running `serve` was started with;
3. the **same** session echoes a second 64 KiB+3 payload byte-exact;
4. a new `connect_peer` with the same leaf is attempted.

Observed, 3 of 3 iterations under four-core saturation:

```
REVOCATION_LIVE_SESSION result=carried streams=2 payload_bytes=131078
REVOCATION_NEXT_ESTABLISHMENT result=refused stage=secure_channel alert=revoked
test result: ok. 1 passed; 0 failed
```

Step 4's refusal is asserted as *the establishment failing*, twice (a second attempt is refused too),
with the same material that established a session a moment earlier: nothing else about the two
attempts differs except the CRL, so the failure is the revocation. Which *tier* the failure is filed
under is deliberately **not** asserted — see §2.1, where asserting it was the first version's bug.
Because `connect_peer` returns `Err`, no yamux session exists and no application byte can be carried
on one.

### 1.2 A revoked peer's next establishment, the datagram plane

Already covered by the previous pass and still green in this lane:
`simulated_revoked_client_certificate_is_refused_by_the_datagram_plane` — same CA, same leaves, only
the CRL differs between the two runs; the clean CRL carries, the revoking CRL yields `received=0` at
the serving plane and no peer at the target.

### 1.3 A CRL pushed under a live datagram flow

The serving plane is given the clean CRL path, a flow is established and carries, then the *same file*
is replaced in place with a CRL that lists the entry leaf's serial — what `push-crl.sh` does to a
running node. The flow carries again, and a plane started on the revoked list refuses the leaf.

Observed at the time of this pass, 3 of 3 iterations under four-core saturation:

```
UDP_SIM_REVOKED_LIVE pushed=1 carried_after_push=1 peers=1
UDP_SIM_REVOKED_RESTART refused_received=0
```

The first line is the boundary that remains true after the fix below: a CRL push must not replace or
duplicate the flow's peer, and an **established** session is not re-evaluated. What this pass also
measured, and what the fix closed, is that the still-running plane went on **accepting new handshakes**
from the revoked leaf until it was restarted — the CRL push never reached its verifier. That is
[P1_UDP_CRL_FRESHNESS.md](P1_UDP_CRL_FRESHNESS.md): the plane now follows its files (a 250 ms tick,
fail closed while changed material does not load), so the same push refuses a fresh handshake with no
restart while the live flow keeps carrying.

### 1.4 Stale-credential replay

The service credential (certificate + key) is copied to a second directory **before** any revocation,
a session is established and carries a record with it, the certification is then revoked, and a fresh
establishment is attempted with the **saved** files against the same, still-running serving node.

```
REVOCATION_REPLAY result=refused error=authorization stage failed: Broken pipe (os error 32)
REVOCATION_REPLAY_RETRY result=refused error=...
test result: ok. 2 passed; 0 failed
```

A control run with the **saved** material before the revocation establishes a session and carries a
record, so the only variable between the two attempts is the authorization set. That a credential valid
under the old set cannot resume on it does not depend on the client's own CRL: the serving side re-reads
its material for the new connection.

## 2.1 Before/after: the first version of this test asserted a timing-dependent label

The first release of `revoked_peer_keeps_carrying_…` (merged as `b3738ef`, run
[47593541675](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47593541675)) failed on the
merge commit in `Run focused Rust tests`:

```
assertion `left == right` failed: the refusal must be attributed to the secure_channel tier,
  got: authorization stage failed: Broken pipe (os error 32)
  left: Some(Authorization)
 right: Some(SecureChannel)
```

It passed on the PR head and on three loaded local runs, which is what made the cause visible: the
server's fatal alert in TLS 1.3 can arrive **after** the client has called the handshake done, so the
client either reads the alert (the product files that as `secure_channel`) or fails writing its
protocol hello into the already-closed socket (filed as `authorization`, `Broken pipe`). The refusal
itself is deterministic; its **tier label is not**, and asserting the label made a correct refusal look
like a defect.

After: the test asserts the deterministic property — the same material establishes a session before the
revocation and cannot establish one after it, and a second attempt is refused as well — and the tier
label is printed, not asserted. 8 of 8 loaded local runs then passed, each printing four `result=refused`
lines. No timeout, tolerance or product behaviour changed; the removed assertion was this pass's own, and
the observation it produced is recorded as **P1-R3** below rather than discarded.

## 2. Commands

```bash
export PATH=$HOME/.cargo/bin:$PATH   # Rust 1.88.0, pinned by the workflow

# both Direct/TLS cases, as CI runs them (name-pinned, output shown)
cargo test --locked -- tunnel::tests::revoked_peer_keeps_carrying_on_the_live_direct_session_and_the_next_establishment_is_refused --exact --nocapture
cargo test --locked -- tunnel::tests::credentials_saved_before_a_revocation_cannot_be_replayed_after_it --exact --nocapture

# the datagram cases (feature-gated lane)
cargo test --locked --features udp-carrier --bin baft-tunnel simulated_crl_pushed_under_a_live_flow -- --nocapture
cargo test --locked --features udp-carrier --bin baft-tunnel simulated_revoked_client_certificate_is_refused_by_the_datagram_plane -- --nocapture

# the whole shipped suite
cargo test --locked --all-targets
cargo clippy --locked --all-targets --features udp-carrier -- -D warnings
```

Environment: Linux, loopback only, no `CAP_NET_ADMIN`, no privileged network change, `openssl` present
(the product's own PKI helper shells out to it), Rust 1.88.0. Iterations: 3 loaded runs of each new case
with one `yes` per core (all green), plus the CI attempt-1 run; `cargo test --all-targets` = **702
passed, 0 failed** locally.

CI pins: the `rust` job runs both Direct names with `--exact` in a dedicated step and greps
`<name> ... ok` plus the three measurement lines; the `udp-carrier` step greps the new datagram name by
name. A renamed or filtered-out test therefore fails the step instead of leaving the property
unexercised behind `test result: ok. 0 passed`.

## 3. Findings and boundaries

**P1-R1 (Medium, open — owner decision).** A revoked peer's established session is not re-evaluated and
has **no time bound**: on a stable path the session lives until it fails, is rotated, the peer leaves or
the unit restarts. The next establishment is refused within one acceptor reload (the acceptor re-stamps
its four files per accepted connection), so the exposure is "the life of a live session", not "forever".
Closing it at the cause needs a product decision — options are (a) re-validate the peer leaf against the
CRL at each new *stream* on a session (fail closed at the next authorization point, leaving in-flight
streams alone), (b) cap session age and force a re-handshake, or (c) keep handshake-only authorization
and rely on restart. None of these is implemented here; this document does not claim one.

**P1-R2 (Low, fixed and evidenced locally; technical disposition remains open).** The datagram plane's verifier was
built at `serve` start, so a CRL push did not apply until the plane restarted: `--no-restart` reached
the TCP carrier and silently not this plane. The plane now follows its files (a 250 ms tick rebuilding
`quinn::ServerConfig`, fail closed while changed material does not load) and its forwarding half
re-reads them when it dials; an established session is still not re-evaluated, which is P1-R1's
horizon. Record, measurements and the two mutations that prove the test discriminates:
[P1_UDP_CRL_FRESHNESS.md](P1_UDP_CRL_FRESHNESS.md).

**P1-R3 (Low, diagnostics, recorded).** A peer's revocation refusal is filed under `secure_channel`
when the client sees the TLS alert, and under `authorization` (`Broken pipe`) when the alert lands after
the handshake completed, so the same refusal is reported under two tiers. The connection is refused
either way (the merge-run evidence is run `47593541675`); only the operator-facing attribution varies.

**UNKNOWN, with the reason:** a live re-establish against a *restarted external* service is not
exercised — the Direct harness starts `serve` in-process, so "restart the peer under an open session" is
not something this fixture can do without changing what is being measured; the next-establishment
refusal is measured against a still-running server with refreshed material instead, which is the
stronger case. Also UNKNOWN: revocation of a peer that is *offline at the moment of revocation* on a
real path; CRL expiry behaviour beyond `config::warn_if_crl_expiring`'s warnings (the refusal itself is
rustls's `enforce_revocation_expiration` and is covered by the same verifier); Fleet member revocation
under a live Hub session (the S5 record's Hub test covers the report path, not a live stream); and every
two-host LAB condition — **no LAB run was performed**, `transport.udp` stays `Unknown`, and Reverse /
UDP Reverse / Stream Resume stay **Preview**.
