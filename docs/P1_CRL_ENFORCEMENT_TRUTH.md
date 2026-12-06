# P1: the runtime now refuses a CRL bundle it cannot honour — and both of the datagram plane's fail-closed refusals are exercised

**Scope:** `src/tls.rs` (`revocation_lists`), `src/udp_relay.rs` (tests only), `.github/workflows/phase1-rust.yml`.
**Level of evidence:** local unit and loopback simulation on one Linux host (Ubuntu, non-root, no
`CAP_NET_ADMIN`), plus hosted CI. **No LAB run and no independent review.** No release, tag or deploy.
**Date:** 2026-12-06. **Base `main`:** `ed6023d490b82dc838038549a5e6e59d4ac40b29`.
**Follows:** [P1_UDP_CRL_FRESHNESS.md](P1_UDP_CRL_FRESHNESS.md) (the `--no-restart` CRL reload), whose §4
listed two of the three items below as UNKNOWN.

## 1. What was found

`tls::revocation_lists` reads every PEM CRL in a file and hands the whole set to rustls with
`with_crls`. The server and client verifiers keep **one** CRL per issuer, and the one they keep is
whichever arrived first: a file holding two lists from the same CA builds a perfectly good verifier
that enforces **one** of them.

So the natural operator action "add the newer list" — `cat installed.crl fresh.crl > ca.crl` — produced
a plane that looked like it was enforcing the fresh list and was not. The exact failure: a bundle of
`[list that revokes nobody, list that revokes this leaf]` **accepted** the revoked leaf. Measured on
loopback before the change, with the product's own PKI helper:

```
a serving plane enforcing a bundle bundle-clean-first carried a datagram for the leaf one of its
lists revokes: a list in the bundle was silently dropped
test result: FAILED. 0 passed; 1 failed   (0.17 s)
```

`scripts/pki/apply-crl.sh` already refuses that shape ("has two CRLs from the same issuer") and
requires one list per configured CA, so the supported install path never produced it. Nothing enforced
the same invariant in the **runtime**, which is what consumes the file: a hand-installed file, a
restored backup, a bundle copied from a CA host, or a script that concatenates instead of replacing
could all put one on disk, and the plane would then enforce less than the file says.

## 2. What changed

`revocation_lists` now parses the issuer of every list it read and **refuses a file with two lists from
one issuer**, naming the issuer and pointing at the helper's rule. Refusing is the only sound answer:
the revocation semantics of two lists from one CA is the union of their entries, and a union cannot be
expressed by handing two signed CRLs to a verifier that stores one — re-signing a merged list needs the
CA key, which is (correctly) not on the node.

Fail closed is also the shape the product already chose everywhere else on this path: an unreadable or
expired CRL refuses handshakes, `apply-crl.sh` refuses the bundle, and the datagram plane refuses new
handshakes while its material does not load.

| | Before | After |
|---|---|---|
| File with two lists from one issuer | accepted; one list silently ignored | refused at load, message names the issuer and the rule |
| File with one list per issuer (CA rotation) | accepted | accepted — asserted, so the guard does not over-refuse |
| Serving plane started on the bad bundle | served, enforcing one list | does not start; the bound port is free again |
| TCP carrier / fleet / `doctor` reading the same file | same silent drop | same refusal, because the guard is in the one loader they all use |

No CRL policy, expiry rule, pin, ALPN, timeout or default changed; no counter, field or status shape
changed.

## 3. The two refusals that had never run

`P1_UDP_CRL_FRESHNESS.md` §4 recorded that the forwarding half's fail-closed path was **not exercised
by a test**: the live-push case corrupts only the serving plane's file (the test deliberately gives the
forwarding half its own copy, so a refusal is attributable to one half), and nothing drove the
forwarding half with material that does not load. Both of its refusals are now measured:

* `simulated_forwarding_half_refuses_to_dial_while_its_crl_does_not_load` — a running forwarding plane
  whose own CRL changes to something unreadable **does not dial**: no session, nothing read by the
  serving plane (`received_while_refused=0`), no peer at the target (`peers_while_refused=0`). Correct
  the file and the same process dials again and carries (`recovered_without_restart=1`, `peers=1`).
* `forward_refuses_to_start_while_its_crl_does_not_load` — the same half started on unreadable material
  returns an error naming the revocation list, and the listener address it bound is free afterwards, so
  nothing is left half-running (`start_refused=1 listener_released=1`).

## 4. Evidence

Printed by the cases (all four lines are pinned in the `udp-carrier` CI step, with the test names, so a
filter that matches nothing cannot pass):

```
UDP_SIM_FORWARD_PKI refused_to_dial=1 received_while_refused=0 peers_while_refused=0 recovered_without_restart=1 peers=1
UDP_SIM_FORWARD_PKI start_refused=1 listener_released=1
UDP_SIM_CRL_BUNDLE clean-first=refused
UDP_SIM_CRL_BUNDLE revoked-first=refused
UDP_SIM_CRL_BUNDLE two_issuers=accepted duplicate_issuer=refused
```

The guard itself also has a default-build unit test, `tls::tests::a_crl_file_with_two_lists_from_one_issuer_is_refused`,
so the property is covered without the `udp-carrier` feature: it builds two throwaway CAs with the
module's existing `make_ca` helper, requires the duplicate-issuer file to be refused with that message,
and requires `[ca-one.crl, ca-two.crl]` to load as two lists.

**Sensitivity, measured rather than asserted:** the first version of the bundle case asserted "the plane
must not carry the revoked leaf" and failed against the pre-fix tree in **0.17 s** — that is the
finding in §1. With the guard in place the same case passes and reports the three lines above. For the
forwarding half, disabling the reload (`if false && state.0 != stamps`) makes
`simulated_forwarding_half_refuses_to_dial_while_its_crl_does_not_load` fail in **0.16 s** with "the
forwarding half dialed with material it could not read"; restored byte-identical, it passes in 6.55 s.

Not broken by the change (run after it): `cargo test --locked --bin baft-tunnel -- tls::` 6/6,
`doctor::` 16/16, `baft_engine::` 18/18, `revocation` 5/5 without the feature; and with
`--features udp-carrier` the three new cases plus the neighbouring CRL and path cases.

## 5. Commands

```sh
export PATH=$HOME/.cargo/bin:$PATH
cargo fmt --check
cargo clippy --locked --all-targets --features udp-carrier -- -D warnings
# the three new cases, named exactly (a wrong filter prints "0 passed" and still says ok)
cargo test --locked --features udp-carrier --bin baft-tunnel -- \
  udp_relay::tests::simulated_forwarding_half_refuses_to_dial_while_its_crl_does_not_load --exact --nocapture
cargo test --locked --features udp-carrier --bin baft-tunnel -- \
  udp_relay::tests::forward_refuses_to_start_while_its_crl_does_not_load --exact --nocapture
cargo test --locked --features udp-carrier --bin baft-tunnel -- \
  udp_relay::tests::a_bundle_with_two_lists_from_one_issuer_is_refused_instead_of_silently_honouring_one --exact --nocapture
cargo test --locked --bin baft-tunnel -- \
  tls::tests::a_crl_file_with_two_lists_from_one_issuer_is_refused --exact --nocapture
```

Iterations: the forwarding-half case three times (6.55 s, 6.55 s and 6.48 s across the
mutation/restore cycle), the start-refusal case twice (0.01 s each), the bundle case three times — once
against the unfixed tree, where it failed in 0.17 s, and twice after the guard — and the TLS unit test
twice. `cargo fmt --check` and `cargo clippy --locked --all-targets --features udp-carrier -- -D
warnings` clean on the head that was merged.

## 6. What is proven, and what is not

**Proven, at the level named:** a CRL file with two lists from one issuer is refused by the loader in the
default build; the datagram plane does not start on such a file and leaves no listener behind; a
forwarding plane does not dial while its own material does not load and recovers when the file is
corrected, with no restart of either plane; a bundle of two different issuers still loads as two lists.

**UNKNOWN, with the reason:**

- The TCP carrier's own refusal path with a duplicate-issuer bundle is **not** separately exercised; it
  uses the same `revocation_lists` guard (`tls.rs` server and client config builders), and the
  `tls::` unit test covers the loader, but no test drives a live `ReloadingAcceptor` through that
  failure. It is reasoned, not measured.
- `push-crl.sh`/`apply-crl.sh` against a systemd-managed node over SSH: still untested; this change
  touches neither script.
- An operator whose installed file already is a duplicate-issuer bundle will find the node refusing new
  handshakes after the upgrade until the file is replaced with one list per issuer. That is the intended
  fail-closed behaviour, but it is a **breaking** change for that (previously fail-open) file, and no
  upgrade note in this repository has been read by a second person.
- `transport.udp` stays `Unknown`; no tuple becomes `measured`; the plane stays opt-in and **Preview**.
- No LAB run, no independent review: this record is one author's evidence.
