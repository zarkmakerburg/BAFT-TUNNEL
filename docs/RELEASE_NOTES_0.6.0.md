# BAFT-TUNNEL v0.6.0 — release candidate (NOT tagged, NOT published)

**Status: release-candidate record, composed locally. Nothing here is a release.**
No tag exists for `v0.6.0`, no artifact is published, and no commit of this record is on `main`.
It is written against the composed tree described below, so the owner can decide the merge and
release order from one place.

- Release it would follow: `v0.5.0` (tag `aa6cb4321823267c800c7b7e44a87753017764c8`, 2026-11-29, Preview).
- `main` when this record was written: `cdf6667fe011b2da6604154a9da0d9138ecc4805` (2026-12-04).
- Composed tree: `verify/m06-plus-445` @ `da3e863ec62d3e5a476b0925eb78b5273de8ff19`
  = `verify/m06-chain` @ `4c3f4b13aa82cd44c3d345e02fa69b5bc41a1969` (eight chain PRs over `cdf6667`,
  plus one fixtures commit) merged with `hq/fleet-stack-integration` (`41b81b2681e3`, PR #445).
- Diff over `v0.5.0`: **205 non-merge commits, 25 merged PRs, 140 files, +23,385 / −1,010**
  (measured on this tree; the number includes this record and the benchmark change).

## What this release would ship

### 1. Evidence is tied to the process that wrote it (M06 identity chain)

`GET /v1/status`, `GET /v1/traffic`, `POST /v1/diagnostics` and the panel no longer credit a record to
"whatever process is alive". `session.json`, `counters.json`, `health.json`, `udp.json` and
`policy.json` are accepted only from the unit's main PID with the kernel start time the record names,
and the kernel's *current* answer for that PID must agree. A stopped unit, an unknown main PID, a
recycled PID, a record written before the field existed, or a zero start time told apart from an
unknown one all fail closed to `not_observed` / `unknown` instead of a passing tier. Traffic samples,
rates and exchanges are formed only from one generation, a peer that left does not hand its bytes to
a survivor, shared unit counters cannot verify one of several sessions, and a relayed stream failure
is now its own evidence (a cut transfer reads `fail`, never `carrying` or verified).

Chain: #645 `d1739ef`, #646 `dba0b4c`, #647 `fd273f8`, #648 `b7eb633`, #640 `32918b5`, #642 `2335b24`,
#644 `57c99ca`. Merge order and the two integration decisions are recorded in the Issue #2 checkpoint.

### 2. Fleet CA / Join / Pairing stack (PR #445)

The CA, Join, Pairing, enrollment and report slices integrate on top of that chain with no conflict
and no panel-artefact drift (51 files, +10,065 / −382 on its own). Fleet stays **Preview** and its
acceptance gates stay open; this release candidate makes the stack landable, not accepted.

### 3. Datagram plane: a per-tuple record an operator or reviewer can read

The prototype loopback benchmark (`src/udp_carrier_bench.rs`, `udp-carrier` feature, test-only) now
writes one labelled record per tuple: p50/p95/p99, mean, jitter, standard deviation, throughput, echo
loss, the process CPU the measured phase used, and process RSS peak/after with the peak's source.
Every tuple says `evidence_level: local-loopback`, and the run fails if any of those fields is
missing. This closes the evidence gap recorded for gate (d) without turning loopback numbers into a
performance claim: real-path loss, path jitter, NAT rebinding/PMTU, head-of-line blocking under
competing bulk traffic, delivered goodput and the wired plane's benchmark (ADR-0046 decision 17) stay
open.

## Evidence

| Level | What | Result |
|---|---|---|
| Local | `cargo fmt --check`; `cargo clippy --locked --all-targets -- -D warnings` (default and `--features udp-carrier`) | clean |
| Local | `cargo test --locked --bin baft-tunnel` on the composed tree | **677 passed / 0 failed / 8 ignored** |
| Local | `cargo test --release --locked --features udp-carrier udp_carrier_bench` | 3 passed, artifact written with every tuple labelled |
| Local | `cargo build --release --locked` | ok |
| Local | `test-install`, `test-backup-update`, `test-agent-control-migration`, `test-uninstall-systemd-inventory`, `pki/test-apply-crl`, `test-crl-status`, `test-push-crl` | all PASS |
| Local | Panel build, `check:dist`, and serving from the release binary: `/` 200, `/next` 200, `app.js` 200 377,065 B, `app.css` 200 46,849 B, `/classic` 200, `/v1/status` 200 with token / 401 without | PASS |
| CI (hosted) | `lab-config`, `package-and-verify` on `4c3f4b1` and on `da3e863` | 2/2 success each |
| LAB (real two hosts) | Transport-health heavy-loss run `47068530739` on `main` `27aa66e` | PASS for TCP transport health only |
| LAB (real two hosts) | The composed tree / Fleet stack | **UNKNOWN — NOT RUN** |

On the compose verification branch `verify/rc-plus-600-599` (#600 and #599 merged on top of this tree)
the same suite runs **678 passed / 0 failed / 8 ignored** — #599 adds one test and neither PR changes
production behavior; everything else in this table still holds there. `verify/rc-plus-597` adds #597 on top of
that branch: Rust stays at 678 (the PR is panel and docs only), the panel runs **93 passed / 0 failed**
(84 + 8 enrollment + 1 doc-claim check) and serves a rebuilt bundle (`app.js` 387,749 B); every gate in
this table was re-run there and passed. `verify/rc-plus-602` then adds #602 (the shared fail-closed
systemd resolver): Rust runs **692 passed / 0 failed / 8 ignored** (+14 resolver and policy tests) and the
same seven harnesses pass; #602's own `scripts/pki/test-systemd-dropin-precedence.sh` needs systemd 249, so it
is CI-only evidence here — this host has no `systemd` binary, and the script exits 127 rather than hanging.

`verify/rc-plus-638-643-641-639` closes the rest of the open M06 evidence-identity queue: #639
(future/expired counters cannot prove a data path), #641 (a session's own start bounds its growth), #643
(a restarted unit does not inherit the previous process's exchange) and #638 (the dated M06 P0 audit,
plus `docs/ARCHITECTURE.md` reconciled with the shipped tree). Two conflicts were resolved by keeping both
sides' rules: #639's `recent()` now sits beside #647's `live_start()` in `src/observe.rs` (its older
`alive(pid)` helper is not carried, because the kernel start-time identity supersedes it), and
`src/session_status.rs` writes both #647's `proc_start` and #641's `since_unix: since`. #641's and #643's
tests were written against a tree without #647/#648, so their `TrafficSample`, `session.json` and
`counters.json` fixtures now carry the `proc_start` generation the composed tree verifies; no assertion was
changed. On that branch Rust runs **697 passed / 0 failed / 8 ignored** (+5: one #639 unit test, one #639
agent test, two #641 tests and one #643 test), `cargo fmt --check`, clippy and `cargo build --release` are
clean, and the non-docs diff against `34966a3` is exactly `src/agent.rs`, `src/observe.rs` and
`src/session_status.rs` — no other code path changed.

Running the `phase1-rust` matrix locally on `1bd42c0` found one real defect in the interactive menu
(`scripts/menu.sh`, unchanged since `main`): when Esc and the next key reached the pty in the same read —
which happens whenever a redraw is slower than the typist — the key reader swallowed the second byte as an
unknown escape sequence, so an `Esc` then `q` lost the `q` and the menu blocked waiting for input that had
already arrived. Reproduced deterministically (`printf '\033q'` under `script`: exit 124, no `Bye.`), and
fixed at the root: `read_key` sets a global `KEY` instead of echoing from a subshell (so a pending byte can
survive between calls) and keeps a byte that follows Esc but is not part of an escape sequence. `Esc`
followed by a real sequence (`[A`/`[B`/`OA`/`OB`) still moves the selection. `scripts/test-menu.sh` gained a
pty case that sends `Esc` and `q` in one write, which fails on the old reader and passes now; the whole
harness prints `BAFT_MENU_TEST=PASS`.

CI and local results are not LAB evidence. No host was contacted for this record.

## Known limitations (unchanged claims)

- `ready` stays **Unknown** by design; no Stable or production-readiness claim is made, and Reverse,
  BAFT and the datagram plane stay **Preview**.
- Fleet CA/Join/Pairing has no two-host acceptance run; its gates in `docs/FLEET_JOIN_TWO_HOST_ACCEPTANCE_PLAN.md` stay open.
- S5 (independent security review of the whole of `main`) is **OPEN**: no reviewer outside the authors
  and implementers has signed off. Green CI is not a substitute.
- UDP: Direct only, opt-in, non-default build; no reverse direction, no real-path loss/jitter or
  NAT rebinding/PMTU evidence, no performance claim.
- The policy pack stays behind its non-default feature with `simulated` evidence only.

## Blockers for a `v0.6.0` tag — classification

| Item | Class | Evidence behind the class |
|---|---|---|
| Merge the eight chain PRs + the fixtures commit + #445 | must fix (owner gate) | Composed tree `da3e863` merges cleanly and passes 677 tests + all harnesses; the merge itself is authorised only by the owner, and `main` is protected |
| Exact-head CI matrix on the final PR head (including `phase1-rust`'s 8 jobs) | must fix (CI) | Verification branches get only push-triggered jobs (2/2); the full matrix requires a pull request |
| S5 independent human sign-off | must fix (owner/human gate) | No reviewer outside the implementers exists; an agent cannot close it |
| Two-host LAB acceptance for the Fleet stack and the composed tree | must fix (LAB gate) | Last LAB run `47068530739` is TCP transport health on `main` `27aa66e`; nothing on this tree was run on hardware |
| UDP reverse direction, real-path loss/jitter, NAT rebinding/PMTU, wired-plane benchmark | safe to ship with documented limitation | The plane is Preview, opt-in, Direct-only and makes no performance claim; ADR-0046 decisions 15–17 already ship it with those limits |
| Per-tuple loopback record (gate d) | **done in this record** | New fields + assertions in `src/udp_carrier_bench.rs`; 3 tests pass; artifact inspected |
| Policy-pack profiles' remaining LAB criteria | safe to ship with documented limitation | Off by default, `simulated` evidence, no claim |
| #597 (React PKI enrollment) and #598–#602 | post release | Not in this tree; they need rebase + fresh CI, and #597 needs React-browser evidence |

## Release checklist (RC → tag)

- [ ] Merge order: #645 → #646 → #647 → #648 → #640 → #642 → #644 → #649, then the fixtures commit
      (exactly `4c3f4b1`), then #445. Every step compiles; #640/#642 do not without the fixtures commit.
- [ ] Full `phase1-rust` matrix green on the final `main` PR head, not only push jobs.
- [ ] Two-host LAB window: Fleet Join acceptance, plus one transport-health pass on the final SHA.
- [ ] S5 sign-off on the final exact SHA by a reviewer outside the implementers.
- [ ] `Cargo.toml` version bump to `0.6.0` and a `CHANGELOG`/release-notes entry (owner-side at tag time).
- [ ] Signed `v0.6.0-rc.1` from a reviewed `main`; `release.yml` builds `--features udp-carrier` and
      verifies the datagram marker in both the bare and installed binaries.
- [ ] Verify published assets outside CI (`sha256sum -c`, `cosign verify-blob`) before Stable.
- [ ] Update `docs/RELEASE.md`, `docs/PRODUCT_ROADMAP.md` and Issue #2 with the tag, run IDs and limits.

Nothing in this file authorises a merge, tag, release or deployment.
