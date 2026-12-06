# P1: a CRL the runtime refuses is now reported with its cause, not as a bare `unknown`

**Scope:** `src/agent.rs` (`/v1/security`, `GET /v1/status` `warnings`), `src/security_cli.rs` (`baft-tunnel security`), tests only elsewhere.
**Level of evidence:** local unit and integration tests on one Linux host, plus hosted CI. **No LAB, no independent review, no release.**
**Date:** 2026-12-06. **Base `main`:** `0dce29d6edfb3ac473ef838e6cbe8d3329b5036b`.
**Follows:** [P1_CRL_ENFORCEMENT_TRUTH.md](P1_CRL_ENFORCEMENT_TRUTH.md), whose merge made a duplicate-issuer CRL bundle fail closed at load.

## 1. The gap

The carriers build their certificate verifier from the CRL file, so while that file does not load, **every new
connection is refused** (TCP carrier, datagram plane, Fleet listeners — all of them use `tls::revocation_lists`).
The two operator read surfaces said much less than that:

| surface | before | after |
|---|---|---|
| `GET /v1/security` | `crl_state: "unknown"`, `crl_seconds_remaining: null` — indistinguishable from "no CRL configured" or an older agent | plus `crl_error: "<the loader's reason>"` and `crl_next: "<the fitting remedy>"`, both `null` when the file loads |
| `GET /v1/status` `warnings[0]` | `severity: "warning"`, text `"the CRL lifetime could not be read"`, next `"renew it … push it"` | `severity: "error"`, text says the node **refuses every new connection** and quotes the reason; next is the agent's remedy for that cause |
| `baft-tunnel security` | printed the state, then `"make the CRL readable by the agent to learn its state"` | prints the agent's reason as the detail and the agent's `crl_next` as the next step |

The misdirection was concrete: after the previous merge, an installed file with two lists from one CA
is refused at load. The panel and the CLI told the operator the lifetime "could not be read" and to
`renew-crl` + `push-crl.sh` — but renewing and pushing reproduces the same duplicate-issuer shape, so
following the advice leaves the node refusing connections with the same error. `doctor` (`crl.expiry`
UNKNOWN with the chain) and `config validate`'s warning already carried the chain; the agent's status
and the terminal view did not.

`crl_state` keeps its vocabulary — the contract other readers depend on — and `seconds` stays `null`
rather than an invented number. Nothing about expiry ranking changed.

## 2. What changed

* `agent::crl_reading` reads the lifetime through the same `tls::crl_seconds_remaining` the carriers use,
  returning the first line of the error chain when it fails; `security()` publishes `crl_error` and
  `crl_next`.
* `agent::crl_remedy` is the single place the remedy is chosen: a duplicate-issuer bundle gets
  "replace the CRL file with one list per issuer …", anything else keeps the renewal advice. The status
  warning and `/v1/security` call it, so they cannot disagree (asserted).
* `crl_warning` raises the unreadable case to `error` and states the consequence and the cause.
* `security_cli::Finding` carries the published reason and remedy; the render puts the reason under the
  component and prefers the agent's `crl_next` over its own generic line. The command still owns no
  rule: an unpublished state is `unknown`, exit 2, exactly as before.

## 3. Evidence

`agent::tests::an_unusable_crl_is_reported_with_its_reason_not_a_bare_unknown` builds a real pair CA
with the product's own helper (`pair_ca::create`, real OpenSSL CA database), asserts the readable file
gives `crl_state: "ok"`, `crl_error: null`, `crl_next: null` and **no** warning, then concatenates the
list with itself and asserts:

```
crl_state            = "unknown"          (unchanged vocabulary)
crl_seconds_remaining = null              (nothing invented)
crl_error            contains "two CRLs from the same issuer"
crl_next             contains "one list per issuer"
warnings[0].id        = "crl"
warnings[0].severity  = "error"
warnings[0].text      contains "refuses every new connection" and "same issuer"
warnings[0].next     == /v1/security's crl_next
```

`security_cli::tests::a_refused_crl_prints_the_agents_reason_and_remedy_instead_of_a_generic_line`
feeds the same published object shape and asserts the reason is rendered, the agent's remedy wins, the
generic "make the CRL readable" line is absent, and the level/exit code stay the agent's (`unknown`,
exit 2).

**Sensitivity, measured:** with `crl_reading` forced to the old `(None, None)` the agent test fails
immediately — `a refused CRL must publish its reason, got {"crl_error":null,…}` — and the file was
restored byte-identical (`diff -q` clean) before the passing run. The pre-existing
`agent::tests::security_audit_and_engines_endpoints` (a configured CRL path that does not exist) still
passes unchanged: it reads `unknown` and a `next` mentioning `renew-crl`, which is still what a missing
file gets.

## 4. Commands

```sh
export PATH=$HOME/.cargo/bin:$PATH
cargo fmt --check
cargo test --locked --bin baft-tunnel -- agent::tests::an_unusable_crl_is_reported_with_its_reason_not_a_bare_unknown --exact --nocapture
cargo test --locked --bin baft-tunnel -- security_cli:: --nocapture
cargo test --locked --bin baft-tunnel -- agent::tests::security_audit_and_engines_endpoints --exact
```

## 5. What is proven, and what is not

**Proven at this level:** for a real duplicate-issuer CRL file, both agent surfaces report an error with
the loader's own reason and a remedy that fits the cause, and the terminal command prints them instead
of "make the CRL readable"; a readable CRL still reports `ok` with no reason and no warning.

**UNKNOWN, with the reason:** the panel was not rendered against this warning here — that gap was closed
by [P1_CRL_PANEL_RENDER.md](P1_CRL_PANEL_RENDER.md), which found the panel was not merely unrendered but
re-deriving CRL state and would have dropped an `error`-severity entry; no real installed node was upgraded and observed
failing closed — the certificate and CRL material here is generated per test; nothing was measured on
the two-host LAB, so this is not LAB evidence and `transport.udp`/`transport.tcp-tls` state is
unchanged; no independent review. The wording of the two new fields (`crl_error`, `crl_next`) was
additive and, at the time of this pass, not covered by any published contract — that gap is closed by
[CRL_FAILURE_OPERATOR_CONTRACT.md](CRL_FAILURE_OPERATOR_CONTRACT.md) and
`contracts/crl_failure_surface.json`, which the agent compiles in.
