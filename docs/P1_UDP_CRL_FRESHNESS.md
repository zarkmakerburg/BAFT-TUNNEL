# A pushed CRL now reaches the datagram plane without a restart

**Evidence level: LOCAL SIMULATION + CI (hosted runner). Not LAB, not Stable, not Production, not
independently reviewed.**

Scope: finding **P1-R2** from [P2_REVOCATION_FRESHNESS.md](P2_REVOCATION_FRESHNESS.md) §3 — the
datagram plane built its `WebPkiClientVerifier` once in `serve` and kept it for the process's life, so
`apply-crl.sh apply … --no-restart` and `push-crl.sh --no-restart` reached the TCP carrier (S8, which
reloads its four files per accepted connection) and **not** the datagram plane. On a node that had the
datagram plane enabled, an operator could activate a refreshed CRL, see the TCP side refuse the revoked
peer, and still have the datagram plane accept new handshakes from that leaf until the unit restarted.
Nothing said so at the operator surface.

This is a product change with a property, not a documentation change: the datagram plane now follows
its files, and the boundary that remains (an *established* session is not re-evaluated) is asserted
rather than assumed.

## 0. The properties, as the plane now behaves

| Property | Behaviour | Where it is asserted |
|---|---|---|
| A CRL pushed onto a running serving plane | Applies to handshakes that **start after** the plane notices the file (one 250 ms tick), with no restart and no reconfiguration. | `udp_relay::tests::simulated_crl_pushed_under_a_live_flow_applies_to_new_handshakes_without_a_restart` |
| The session established before the push | **Still carries byte-exact**, with the same single peer per flow. Live sessions are not re-evaluated, exactly as on the TCP carrier. | same test (`UDP_SIM_REVOKED_LIVE … carried_after_push=1`) |
| Changed material that does **not** load | New handshakes are refused outright (the endpoint is given no server configuration), never checked against the stale list. | same test (`broken_crl_refused_new_handshake=1`) |
| A corrected push | New handshakes are accepted again, without a restart. | same test (`restored_crl_carried_new_handshake=1`) |
| The forwarding half | Re-reads the same files when it dials, so it stops dialing a peer the refreshed list revokes, and refuses to dial at all while its material does not load. | the same reloader; both of its refusals are now exercised by `simulated_forwarding_half_refuses_to_dial_while_its_crl_does_not_load` and `forward_refuses_to_start_while_its_crl_does_not_load` (second pass, [P1_CRL_ENFORCEMENT_TRUTH.md](P1_CRL_ENFORCEMENT_TRUTH.md)) |

## 1. What changed

Two things, both in `src/udp_relay.rs`:

1. **The material follows its files.** `PkiFiles` (the CA, CRL, certificate and key paths),
   `Reloader<T>` (rebuilds `quinn::ServerConfig` / `quinn::ClientConfig` when a stamp changes; a
   changed file that does not build is remembered as `Err`, not as the previous material) and
   `spawn_pki_follower` (a 250 ms tick that applies the rebuilt server configuration through
   `Endpoint::set_server_config`). The forward plane rebuilds its client configuration at each dial
   instead. The stamp is the same one the TCP listener uses — inode, length and mtime — so a file
   replaced atomically (`mv`) and one rewritten in place (`push-crl.sh`'s copy) are both noticed.
2. **Fail closed on unreadable material.** When the changed files do not load, the follower calls
   `set_server_config(None)`: per `quinn-proto`, an Initial that arrives with no server configuration
   gets a stateless reset instead of a handshake, so the plane refuses rather than judging a peer
   against a list that is no longer on disk. On the forward half the same condition refuses the dial
   and counts the datagram as `dropped_no_session`, with the reason logged.

No default, ceiling, timeout, ALPN, hello, protocol version or configured CRL policy changed. The
reload cadence (250 ms) is new and documented here rather than being sold as immediate: a handshake
that arrives inside that window still uses the material it arrived with, which is the same class of
window the TCP acceptor has between "file replaced" and "next accepted connection".

## 2. What was measured

Local, loopback, one host, `--features udp-carrier`, 3 of 3 iterations (the third printed the same
lines; the loop below is from the first):

```
UDP_SIM_REVOKED_PUSH_LIVE broken_crl_refused_new_handshake=1
UDP_SIM_REVOKED_PUSH_LIVE restored_crl_carried_new_handshake=1
UDP_SIM_REVOKED_LIVE pushed=1 carried_after_push=1 peers=2
UDP_SIM_REVOKED_PUSH_LIVE refused_new_handshake=1 received_before=5 received_after=5 peers=2
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 754 filtered out
```

Reading the sequence, in the order the test performs it:

1. a pair with a real per-pair CA carries a datagram (control that the leaf is acceptable);
2. the serving plane's CRL file is **corrupted in place** — a replaced file that does not parse — and
   a *fresh* forwarding plane presenting the still-acceptable leaf never establishes over 5 s while
   the serving plane reads **none** of its datagrams. This is the discriminating half: a plane that
   kept the stale list would have carried it, and the mutation below shows exactly that;
3. the clean list is copied back and a fresh forwarding plane's datagram is echoed again, so a
   corrected push needs no restart either, and the refusals that follow are attributable to the
   revocation and not to the corruption;
4. the CRL is replaced in place with one that lists the entry leaf's serial — `push-crl.sh --no-restart`
   — the plane is given its reload tick, and the flow that was live through the push still echoes
   byte-exact (`carried_after_push=1`) with the peer count recorded **before** the push and compared
   after it (`peers=2 peers_before=2`: the original flow plus the recovered plane from step 3, neither
   replaced nor duplicated by the push or its reload);
5. a *second* fresh forwarding plane with that now-revoked leaf sends for 10 s and **never** gets a
   datagram back, while the serving plane's received counter is identical before and after
   (`received_before=5 received_after=5`): no session, no flow, no peer.

The peer count is asserted as "the same as before the push" rather than as a constant, so the assertion
says what it means: a CRL push, and the reload it triggers, does not replace or duplicate the peers
that were already carrying.

### 2.1 Sensitivity: two mutations, both caught, both restored byte-identical

| Mutation | Result |
|---|---|
| `spawn_pki_follower` call removed (the pre-fix behaviour) | `panicked …: a plane whose CRL revokes this leaf carried 96 bytes for a fresh handshake after the push, without a restart` — 0.33 s |
| follower keeps the stale configuration on `Err` (`Err(_) => {}`) | `panicked …: a plane with an unreadable CRL carried a fresh handshake: changed material that does not load must fail closed` — 1.17 s |

Both files were restored and compared with `cmp` (`RESTORED_IDENTICAL`); the mutations are not in the
change.

### 2.2 Before/after: the first CI attempt failed on the step's own grep, not on the test

The first push of this change (`948c5af`) failed the `udp-carrier` job at attempt 1, step 7, exit 1 —
after all **32** relay tests had passed:

```
test udp_relay::tests::simulated_crl_pushed_under_a_live_flow_applies_to_new_handshakes_without_a_restart ... ok
test result: ok. 32 passed; 0 failed; 0 ignored; 0 measured; 723 filtered out; finished in 37.79s
##[error]Process completed with exit code 1.
```

The failing command was my own `grep -q 'UDP_SIM_REVOKED_LIVE pushed=1 carried_after_push=1 peers=1'`:
the test prints `peers=2`, because the case now also carries a datagram through the *recovered* plane
before the push, and the assertion it makes is "unchanged by the push", not "always 1". The gate was
wrong, not the behaviour — so the grep now matches `peers=` and three more lines were added for the
properties this pass introduced, rather than the value being pinned back to a constant the test does not
assert. This is recorded because a green re-run is not the evidence: the evidence is a fresh attempt 1 on
a new head with a gate that checks what the test actually proves.

### 2.4 After the merge: the six findings the automated review left, and their disposition

CodeRabbit reviewed the merged commit and left six comments. Five were real and are fixed in the
follow-up change; one is a coverage claim that is now stated honestly instead.

| Finding | Verdict | Fix |
|---|---|---|
| **Major / CWE-367:** `Reloader::new` built the material **before** reading the file stamps, so a push completing between the two stored new stamps beside old material and `current()` then saw no change — the stale verifier survived until a later change or a restart | Real | Stamp first, then build. A push in that window now leaves older stamps, so the next check rebuilds |
| **Major:** the forward plane's `continue` after a failed `current()` skipped the mapping-expiry sweep at the bottom of the loop, so repeated failed reloads plus traffic could pin quiet mappings until the 256-flow cap | Real | The failure branch no longer `continue`s: it refuses the dial, counts, backs off, and falls through to the same sweep as every other arm |
| **Minor:** a failed reload in the forward plane was logged but not published, so `udp.json` could report `listening` with no failure while every dial was refused | Real | `plane.record_failure(Stage::SecureChannel)` before the backoff, as the handshake path already does |
| **Minor:** the forwarding-half row claimed the broken-material case exercised the dial refusal; it corrupts only the serving plane's file | Real (documentation) | Row says the path is **not** exercised by a test; §4 lists it as UNKNOWN |
| **Minor:** the peer count was recorded **after** the push, so "unchanged by the push" was not what the test measured | Real | `peers_before` is recorded before the push and compared after the reload tick and the live echo |
| **Minor:** the original-flow echo ran before the reload tick, so a reload that dropped live sessions could still pass | Real | The tick is waited out **before** the echo; the echo now proves the session survived the reload |

Each of these is the reviewer naming a place where the change's own evidence was weaker than its claim;
none is a licence to loosen a test. The two Major findings are recorded here rather than in a changelog
because they changed what the code does, and a reader of this record should know the first version of it
shipped with a TOCTOU window of its own.

### 2.3 Not broken by the change

`simulated_revoked_client_certificate_is_refused_by_the_datagram_plane` (3.48 s),
`datagrams_forge_end_to_end_over_real_sockets` (1.03 s),
`simulated_path_below_the_quic_minimum_fails_closed` (3.21 s) and
`simulated_reverse_direction_mismatch_is_refused` (3.48 s) all pass on the changed tree, as do
`cargo fmt --check`, `cargo clippy --locked --all-targets --features udp-carrier -- -D warnings`
(clean) and the default-feature `cargo build --locked`.

## 3. Commands

```bash
export PATH=$HOME/.cargo/bin:$PATH   # Rust 1.88.0, pinned by the workflow

cargo test --locked --features udp-carrier --bin baft-tunnel -- \
  udp_relay::tests::simulated_crl_pushed_under_a_live_flow_applies_to_new_handshakes_without_a_restart \
  --exact --nocapture
cargo test --locked --features udp-carrier --bin baft-tunnel -- \
  udp_relay::tests::simulated_revoked_client_certificate_is_refused_by_the_datagram_plane --exact
cargo fmt --check
cargo clippy --locked --all-targets --features udp-carrier -- -D warnings
cargo build --locked
```

CI: the `udp-carrier` job of `phase1-rust.yml` already runs the whole `udp_relay` module and tees it to
`udp-relay-tests.log`; its grep list now names the new test and greps each property it measures
(`UDP_SIM_REVOKED_LIVE pushed=1 carried_after_push=1 peers=`,
`UDP_SIM_REVOKED_PUSH_LIVE refused_new_handshake=1`, `broken_crl_refused_new_handshake=1` and
`restored_crl_carried_new_handshake=1`), so a renamed or skipped case fails the step instead of passing
behind `test result: ok`.

Environment: Linux, loopback only, no `CAP_NET_ADMIN`, no privileged network change, no root, Rust
1.88.0. The test takes ~30 s because it spends 10 s proving a handshake *never* arrives and 5 s proving
the same for unreadable material; those windows are the assertion, not a wait for something to happen.

## 4. Boundaries

- **Established sessions are still not re-evaluated.** A revocation that must cut a live datagram flow
  off still needs the default restart; `--no-restart` now means "new handshakes use the new list" on
  **both** planes, which is what the TCP carrier already meant. This is P1-R1's horizon, unchanged.
- **A 250 ms application window** exists between a file replaced on disk and the plane's next tick. It
  is documented, not hidden; the test waits one tick before asking its question so the question is
  "what does a handshake arriving after the push get" rather than "what does one racing the tick get".
- **Loopback only, one host, no LAB.** No real path, no real operator push over SSH, no systemd unit,
  no second host. `transport.udp` stays `Unknown`, the plane stays opt-in and **Preview**, and no tuple
  becomes `measured`.
- **Closed in the second pass** ([P1_CRL_ENFORCEMENT_TRUTH.md](P1_CRL_ENFORCEMENT_TRUTH.md)): the
  forwarding plane's two refusals are now driven with broken material and with recovery, and the CRL
  bundle case is settled — one list per issuer loads, **two lists from one issuer are refused**, because
  the verifier keeps one per issuer and the other was silently dropped (that was found, fixed and
  measured at that level).
- **UNKNOWN, with the reason:** a push delivered
  by `push-crl.sh` over SSH to a node whose unit is managed by systemd (the ordering between `apply-crl.sh --no-restart` and this tick is untested on a
  real unit); encrypted credential mode; the
  datagram plane under a live push while flows are heavy (the test pushes with two flows carrying). No
  independent review: the change is unreviewed by anyone other than its author, so P1-R2 is **fixed and
  evidenced locally**, not "reviewed closed".
