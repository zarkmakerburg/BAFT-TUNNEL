# Product Readiness Assessment — BAFT-TUNNEL

**Document status:** Read-only assessment, no code changes.  
**Date:** 2026-12-07  
**Base SHA:** `dff3effea4c6d3bf4d8c901cf607c9e446b6c110` (main, verified live; the `v0.6.0-rc.1` tag points here)  
**Evidence level:** Source review + CI evidence + documented LAB runs, plus the 2026-12-07 release-mission verification on `dff3eff` (local test/lint/build results, hosted check runs and release runs, recorded in §1.1). No new LAB run and no product code change were made for this revision.

---

## 1. Purpose and scope

This document assesses the product-readiness of BAFT-TUNNEL as of the base SHA above. It covers:

- Existing capabilities mapped to real user needs (install, connect, monitor, recover, debug)
- Weaknesses and defects found in each area, with file:line or doc evidence
- Clear separation between real defects and the 12 future capabilities (11 not started; capability 1 partially delivered — see `docs/FUTURE_CAPABILITIES_BACKLOG.md`)
- License conflict status (resolved 2026-12-07: Option A, PR #719)
- ADR-0058 / Reverse UDP / NAT rebinding / PMTU status
- Fleet Join two-host LAB status
- M3 reverse-topology measurement status
- S5 status under the new policy (PR #715)
- A short practical path to a usable version

**Eleven of the 12 future capabilities remain NOT STARTED. Capability 1 has a merged Prometheus text endpoint (PR #718) verified by tests only — no scrape, no OpenTelemetry export and no LAB evidence. No product code was changed for this assessment, and no gate is claimed PASS without live evidence.**

---

## 1.1 Release-mission status at this revision (2026-12-07)

Every row is a separate evidence level; a green row in one does not upgrade another.

| Item | Status | Evidence |
|---|---|---|
| `main` SHA | **Verified** | `dff3effea4c6d3bf4d8c901cf607c9e446b6c110` (squash merge of #719); unchanged by this mission |
| Rust tests, default features | **PASS (local)** | `cargo test --all-targets`: 711 passed, 0 failed, 8 ignored |
| Datagram-plane tests | **PASS (local, loopback/simulated)** | `udp_carrier` 7 passed, `udp_relay` 35 passed with `--features udp-carrier` |
| Formatting and lints | **PASS (local)** | `cargo fmt --check`; `cargo clippy --all-targets` clean, default and `udp-carrier` |
| Release build with `udp-carrier` | **PASS (local)** | `cargo build --release --features udp-carrier` |
| Panel (`panel-react`) | **PASS (local)** | `tsc --noEmit`, `npm run build`, 126/126 tests, committed `dist` matches a fresh build |
| Release staging | **PASS (local)** | `scripts/stage-release.sh`: `SHA256SUMS` generated and verified, smoke install OK, ALPN present; `scripts/test-install.sh` OK |
| `lab-config` on `dff3eff` | **PASS (hosted CI)** | run [47894427198](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47894427198) |
| `rust` / `ubuntu-2204-baseline` on `dff3eff` | **PASS (hosted CI)** | `rust` job [146870283746](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47888015015/job/146870283746) and `ubuntu-2204-baseline` job [146870284375](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47888015015/job/146870284375), both `success`, in run [47888015015](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47888015015). The local suite listed above is additional evidence, not a substitute |
| Prerelease `v0.6.0-rc.1` | **Published (prerelease)** | Tag on `dff3eff`; `tag-prerelease.yml` run [47890460006](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47890460006); `release.yml` run [47890503075](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47890503075), eight assets, `isPrerelease=true` |
| Independent signature verification of published assets | **PASS** | `cosign verify-blob` on the published `SHA256SUMS` → `Verified OK`, exit 0, identity `release.yml@refs/tags/v0.6.0-rc.1`, issuer `token.actions.githubusercontent.com`; `sha256sum -c SHA256SUMS` → all six artifacts OK. Recorded in `docs/RELEASE.md` |
| Stable `v0.6.0` | **BLOCKED — not published** | The existing lightweight `v0.6.0` tag at `48255ebb06565baaeabb5a1bfc08dbd53b5898c0` cannot be moved: the `v-tags-immutable` ruleset is active with no bypass actors |
| Fleet Join two-host LAB | **BLOCKED** | Preflight run [47891671062](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47891671062) failed on SSH host-key mismatch (`LAB_SSH_KNOWN_HOSTS` in environment `baft-tunnel-fleet-lab-20261121`) |
| ADR-0058 Reverse UDP | **(b), (c), (d), (f) code/loopback; (a), (e), (g), (h) open** | See §5 |
| NAT rebinding / PMTU / M3 reverse topology | **Simulation/loopback only** | No real-path measurement exists |
| Production deployment | **Not attempted** | No target or credentials supplied; none authorized |

---

## 2. Existing capabilities mapped to real user needs

### 2.1 Install and setup

| Capability | User need | Evidence | Status |
|---|---|---|---|
| One-line install from signed release | Install without building from source | `README.md` (quick install section); `scripts/quick-install.sh` | Shipped (v0.5.0) |
| Install from source | Build and install on custom hosts | `README.md` (build from source); `scripts/install.sh` | Shipped |
| Staged install (`--destdir`) | Rehearse without host mutation | `scripts/install.sh --destdir` | Shipped, CI-tested (`rust` job) |
| Upgrade (`update.sh`) | Upgrade existing install safely | `scripts/update.sh` | Shipped, CI-tested |
| Uninstall (`uninstall.sh`) | Remove without losing config/keys | `scripts/uninstall.sh` | Shipped, CI-tested |
| HTTPS panel via domain or IP | Browser access to panel | `scripts/panel-https.sh`; `README.md` HTTPS section | Shipped, CI-tested |
| Interactive menu | Post-install configuration | `sudo baft-tunnel menu` | Shipped, CI-tested |
| Doctor diagnostics | Read-only config checks | `src/doctor.rs:1`; `src/main.rs:171` (Doctor command) | Shipped |
| Security CLI | Operator security checks | `src/security_cli.rs:6` | Shipped |

**Weaknesses in install/setup:**

1. **Panel-react build dependency:** `panel-react/dist` is committed, so Node is only needed after changing `panel-react/src`. If `dist` is stale, the panel served by the binary is stale. CI checks this (`git diff --exit-code -- panel-react/dist` in `panel-react` job of `phase1-rust.yml`), but a developer who forgets to rebuild `dist` after editing `src` will ship stale assets. Evidence: `README.md` ("`panel-react/dist` is committed, so Node is only needed after changing `panel-react/src`").

2. **BAFT engine not configurable in Wizard:** BAFT engine is visible in the catalogue but guided setup cannot configure it. Evidence: `README.md` ("BAFT engine: separate, pinned Go process; Preview, Direct only; not configurable in Wizard").

3. **No online enrollment:** Enrollment is offline only (ADR-0014). Online enrollment/control-plane is deferred. Evidence: `docs/PHASE1_IMPLEMENTATION_STATUS.md` ("Online enrollment, a public endpoint, and a network-accessible signer are deferred to a later phase").

### 2.2 Connection (TCP/TLS)

| Capability | User need | Evidence | Status |
|---|---|---|---|
| Direct tcp-tls | Connect across reachable endpoints | `src/capabilities.rs` (tcp-tls: stable, direct+reverse); LAB run 42506805986 | Shipped, real LAB evidence |
| Reverse tcp-tls | Connect from behind NAT/firewall | `docs/ADR-0021`; LAB run 42506805986 | Preview, real LAB evidence |
| noise-tcp Direct | Alternative transport | `src/capabilities.rs` (noise-tcp: experimental, direct only); LAB run 42552860541 | Experimental, real LAB evidence |
| Auto-pairing | Pair servers without copying files | `README.md` (automatic tunnel section); LAB run 44224936582 | Preview, one LAB run |
| Session rotation | Avoid aged-flow throttling on Iran path | `docs/ADR-0049`; LAB run 44271619864 | Opt-in, 10 s tested |
| BAFT engine | Alternative Go-based engine | `docs/BAFT_ENGINE_ACCEPTANCE.md`; LAB run 42504156305 | Preview, Direct only |

**Weaknesses in connection:**

1. **Reverse is Preview, not Stable:** Reverse tcp-tls has real two-host evidence but remains Preview. Evidence: `src/capabilities.rs` (`reverse: {state: "preview"}`); `README.md` ("Reverse `tcp-tls`: Preview; outbound-only data path, not Stable").

2. **noise-tcp Reverse unavailable:** No real data path evidence for noise-tcp Reverse. Evidence: `src/capabilities.rs` (`noise_tcp: reverse: {state: "unavailable"}`).

3. **Aged-flow throttling on default config:** Default configurations (session rotation off) show the 15-20 s flow truncation limit on the Iran path. Rotation is opt-in. Evidence: `docs/RELEASE.md` ("Aged Direct flows without rotation... default configurations still show the limit until it is enabled").

4. **IPv6 unverified:** All three engines report `"ipv6": "unknown"` in the capability catalog. No IPv6 LAB evidence exists. Evidence: `src/capabilities.rs` (all engines have `"ipv6": "unknown"`); test `unverified_capabilities_are_unknown_and_baft_is_preview_direct_only` asserts this.

5. **BAFT engine traffic counters unknown:** BAFT engine reports `"traffic_counters": "unknown"` and `"end_to_end_status": "unknown"`. Evidence: `src/capabilities.rs` (baft limits).

### 2.3 Monitoring and observability

| Capability | User need | Evidence | Status |
|---|---|---|---|
| `/v1/status` endpoint | Check tunnel health | `src/agent.rs:1039` (`GET /v1/status`) | Shipped |
| `/v1/traffic` endpoint | Check traffic counters | `src/agent.rs:1040` (`GET /v1/traffic`) | Shipped |
| `/v1/health` endpoint | Liveness check | `src/agent.rs:6348` | Shipped |
| UDP status surface | Observe datagram plane | `docs/PRODUCT_ROADMAP.md` (v0.5.0) | Shipped (Preview) |
| Transport health | Measure path quality | `docs/PRODUCT_ROADMAP.md` (transport-health LAB) | Shipped (LAB evidence) |
| Policy status | Adaptive policy visibility | `src/policy_status.rs` | Shipped (behind feature flag) |
| Fleet report | Remote status reporting | `src/fleet_report.rs` | Preview, default off |

**Weaknesses in monitoring:**

1. **Metrics export is Prometheus-only:** `GET /v1/metrics` (PR #718) serves Prometheus text format and is covered by unit tests, but there is no OpenTelemetry export, no scrape configuration and no LAB evidence. Evidence: `src/agent.rs`; Capability 1 in §3.2.

2. **Traffic counters are in-memory, 1-hour only:** Traffic counters at `/v1/traffic` are not persisted across restarts. Evidence: `docs/PRODUCT_ROADMAP.md` references in-memory counters.

3. **`ready` stays Unknown by design:** The system does not claim readiness; `ready` remains Unknown unless independently verified. Evidence: `README.md` ("Apply receipts report observed effects; `ready` remains Unknown by design").

4. **UDP counters are not_applicable-aware:** PR #621 added `not_applicable` field to distinguish counters the node's mode cannot move. This is a recent improvement but the status surface is still last-writer-wins, not an audit log. Evidence: `docs/RELEASE.md` ("`udp.json` is last-writer-wins status rather than an audit log").

### 2.4 Recovery and reconnect

| Capability | User need | Evidence | Status |
|---|---|---|---|
| Automatic reconnect | Recover from connection loss | `src/tunnel.rs` (reconnect supervisor) | Shipped |
| Integrity probe ("Test tunnel") | Verify tunnel works | `src/integrity_probe.rs`; LAB run 43407066796 | Shipped, B2 accepted |
| Revocation freshness | Detect revoked peers | `docs/P2_REVOCATION_FRESHNESS.md` | Shipped |
| Guarded update/rollback | Safe updates | `docs/P2_UPGRADE_ROLLBACK_LIFECYCLE.md` | Shipped |
| CRL push/activation | Update revocation lists | `scripts/pki/apply-crl.sh`; LAB run 42656507521 | Shipped |
| Stream resume | Resume interrupted transfers | Protocol v3, default off, Preview | Preview only |

**Weaknesses in recovery:**

1. **Stream resume is Preview:** Protocol v3 stream resume is default off and Preview. Evidence: `README.md` ("stream resume remain Preview").

2. **CRL updates require peer restart (out-of-band):** CRL updates are supplied out of band; restart both peers to apply. Automated CRL distribution/refresh remains open. Evidence: `docs/PHASE1_IMPLEMENTATION_STATUS.md` ("Automated CRL publication/distribution, CRL refresh coordination, safe CA/pin rollover... remain open").

3. **No automated rollback on integrity-probe failure:** Rollback exists (ADR-0025) but is not automatically triggered by integrity-probe failure. Capability 2 in the backlog (NOT STARTED). Evidence: code search found no auto-rollback on probe failure.

### 2.5 Debugging

| Capability | User need | Evidence | Status |
|---|---|---|---|
| Support bundle (redacted) | Collect diagnostics | `src/agent.rs` (support bundle) | Shipped |
| Diagnostics history | Track past runs | `src/history_store.rs` | Shipped |
| Panel diagnostics | Visual diagnostics | `panel/` (classic panel) | Shipped |
| React panel | Modern panel UI | `panel-react/` (default at `/`) | Shipped |
| CRL status report | Check CRL freshness | `scripts/pki/crl-status.sh` | Shipped |
| Security CLI | Security-focused checks | `src/security_cli.rs` | Shipped |

**Weaknesses in debugging:**

1. **No traffic mirroring/debug tap:** No debug tap exists for capturing tunnel traffic. Capability 8 in the backlog (NOT STARTED). Evidence: code search found no mirror/tap/debug capture in `src/`.

2. ~~Panel-react license conflict~~ **Resolved 2026-12-07:** the panel package now declares `LicenseRef-Proprietary`, matching the core (PR #719, `dff3eff`). See §4.

3. **No formal API versioning:** The agent API has no formal version negotiation. Capability 11 in the backlog (NOT STARTED). Evidence: code search found no API version negotiation.

---

## 3. Real defects vs the 12 future capabilities

### 3.1 Real defects (existing code, needs fixing)

| # | Defect | Evidence | Severity |
|---|---|---|---|
| D1 | ~~License metadata inconsistency~~ **Resolved 2026-12-07** — Option A merged in PR #719 (`dff3eff`): `panel-react/package.json` now declares `LicenseRef-Proprietary`, matching `Cargo.toml` and the README | `docs/LICENSING_METADATA.md`; `panel-react/package.json`; `Cargo.toml:7`; `README.md` (licence section) | Closed (no distribution ambiguity remains) |
| D2 | IPv6 unverified for all engines; catalog reports `"unknown"` | `src/capabilities.rs` (all engines); test `unverified_capabilities_are_unknown_and_baft_is_preview_direct_only` | Unverified capability |
| D3 | BAFT engine traffic counters and end-to-end status unknown | `src/capabilities.rs` (baft limits) | Unverified capability |
| D4 | S5 technical findings/evidence gaps OPEN; the independent-reviewer gate was removed by the owner and PR #715 is merged (`dff3eff`) | `docs/S5_STATUS.md`; `docs/SECURITY_ACCEPTANCE_POLICY.md` | Technical evidence gate open; reviewer sign-off not required |
| D5 | ADR-0058 Reverse UDP: design still Proposed; config validation and loopback implementation exist, two-host LAB and design acceptance open | `docs/ADR-0058` (draft); PR #650 (draft); `src/config.rs`; `src/udp_relay.rs` tests | Partially implemented, not accepted |
| D6 | NAT rebinding: unverified, must-fix-before-release per ADR-0058 | `docs/ADR-0058` | Unverified |
| D7 | PMTU: unverified, safe-to-ship-with-limitation per ADR-0058 | `docs/ADR-0058` | Unverified |
| D8 | Fleet Join two-host LAB not run — the preflight now fails on an SSH host-key mismatch (run 47891671062), not on a fingerprint comparison | `docs/LAB_AGENT_ACCESS.md` §3; `docs/FLEET_JOIN_LAB_ACCESS_PREFLIGHT.md` | Blocked on owner secret refresh |
| D9 | M3 reverse-topology measurement not performed; only the Direct-path run and simulated reverse-topology tests exist | `docs/M3_REAL_PATH_MEASUREMENT.md`; LAB run 47839763140; `udp_relay` simulated reverse tests | Not performed on a real reverse path |
| D10 | Aged-flow throttling on default config (rotation opt-in) | `docs/RELEASE.md` (v0.3.1 known issues) | Known limitation |
| D11 | Stream resume Preview (default off) | `README.md` | Known limitation |
| D12 | CRL updates out-of-band (require peer restart) | `docs/PHASE1_IMPLEMENTATION_STATUS.md` | Known limitation |
| D13 | Panel-react dist staleness risk | `README.md` (build from source section) | Developer risk |

### 3.2 The 12 future capabilities (separate from defects)

These are documented in `docs/FUTURE_CAPABILITIES_BACKLOG.md` and are **not** defects. Eleven of them have never been implemented; capability 1 now has a merged Prometheus endpoint (tests only). None of them should be confused with the real defects above.

| # | Capability | Priority | Complexity | Status |
|---|---|---|---|---|
| 1 | Prometheus/OpenTelemetry Metrics Export | P1 | Medium | **PARTIALLY DELIVERED** — Prometheus text endpoint `GET /v1/metrics` merged in PR #718 (`dff3eff`), tests only; no scrape/LAB evidence, no OpenTelemetry export |
| 2 | Automated Rollback on Integrity-Probe Failure | P2 | Medium-High | NOT STARTED |
| 3 | Zero-Downtime Certificate Rotation | P3 | High | NOT STARTED |
| 4 | Config Drift Detection and Reconciliation | P1 | Medium | NOT STARTED |
| 5 | Multi-Path Bonding and Path Diversity | P3 | High | NOT STARTED |
| 6 | Webhook/Tunnel Event Notifications | P2 | Low-Medium | NOT STARTED |
| 7 | IPv6 Dual-Stack | P4 | Medium | NOT STARTED (code has IPv6, evidence missing) |
| 8 | Traffic Mirroring/Debug Tap | P5 | Medium | NOT STARTED |
| 9 | Bandwidth Accounting and Usage Quotas | P5 | Medium | NOT STARTED |
| 10 | Tunnel Health Prediction/Anomaly Detection | P6 | High | NOT STARTED |
| 11 | Formal Agent API Contract Versioning | P4 | Low-Medium | NOT STARTED |
| 12 | Energy-Efficient Idle Polling | P6 | Low-Medium | NOT STARTED |

**Note:** Capability 7 (IPv6) is related to defect D2 (IPv6 unverified) but is broader — it includes implementing and testing IPv6 support, not just verifying existing code. The defect is that the capability catalog says "unknown"; the capability is the full implementation and evidence.

---

## 4. License conflict status

**Status: RESOLVED 2026-12-07 — Option A implemented in PR #719 (merge `dff3eff`). No further owner decision is needed.**

### Evidence

| Place | Declared licence | Source |
|---|---|---|
| `Cargo.toml` (product crate) | `LicenseRef-Proprietary` (with `publish = false`) | `Cargo.toml:7` |
| Repository root | No `LICENSE` file | `ls LICENSE*` → nothing |
| `README.md` (licence section) | "no open-source license is granted: all rights are reserved" | `README.md` (repository access section) |
| `panel-react/package.json` | `LicenseRef-Proprietary` (with `"private": true`) — changed from `AGPL-3.0-only` by PR #719 | `panel-react/package.json:6` |

### Why this was a real inconsistency (historical)

`AGPL-3.0-only` is a copyleft licence that grants redistribution and demands a source offer. "All rights reserved" grants nothing and forbids redistribution. Both statements described the same shipped bytes (the React panel's compiled output is embedded in the binary via `include_str!` in `src/agent.rs`); PR #719 removed the contradiction by setting the panel package to `LicenseRef-Proprietary`.

### Options considered (historical; the owner chose A)

| # | Option | Effect |
|---|---|---|
| A | Set `panel-react/package.json` to the core's licence (`UNLICENSED` or `LicenseRef-Proprietary`) | One licence statement for the whole product; matches README |
| B | Keep `AGPL-3.0-only` and honour it: add licence text, source offer for committed `dist` and panel source | Honest copyleft compliance for the panel |
| C | Ship the panel as a separate AGPL package served from disk instead of embedding it | Keeps core proprietary and panel AGPL without mixing |

**Recommendation (advisory only):** Option A, because the panel is the owner's own code and the README already states all rights reserved. This is the smallest change and removes the contradiction.

**Full analysis:** `docs/LICENSING_METADATA.md` (5 options table, re-check commands, baseline SHA `dbdd453`).

**Blocker:** Owner must record a decision before any file's `license` field is edited.

---

## 5. ADR-0058 / Reverse UDP / NAT rebinding / PMTU status

**Status: PARTIALLY IMPLEMENTED — DESIGN STILL PROPOSED. Config validation and Reverse topology code exist and pass their loopback tests; design acceptance, the two-host LAB gate and the Reverse status contract remain open. No Reverse-datagram claim is made.**

### Evidence (verified 2026-12-07 on `dff3eff`)

- ADR-0058 is still a draft PR (#650, head `dd1f481`); its status is Proposed.
- `validate_udp_plane` now permits `direction = reverse`, while `validate_udp_serve` / `validate_udp_forward` enforce the mode-specific field split; unit tests cover the accepted and refused shapes.
- The Reverse topology carries datagrams on loopback: `udp_reverse_topology_end_to_end_over_real_sockets` (real sockets) and `simulated_reverse_topology_carries_datagrams_under_loss_jitter_and_duplicates` pass in the `udp_relay` suite.
- No real two-host Reverse run exists, and no real-path NAT rebinding or PMTU measurement exists.

### Gate status (ADR-0058, eight gates)

| Gate | Status | Evidence |
|---|---|---|
| (a) Design accepted | **OPEN** | PR #650 draft; ADR status Proposed |
| (b) Config validation | **PASS (code)** | `validate_udp_plane` / `validate_udp_serve` / `validate_udp_forward`; unit tests |
| (c) Implementation | **PASS (code)** | Reverse socket-ownership paths present; hello direction flag checked |
| (d) Unit tests | **PASS** | `udp_relay` suite, 35 tests with `udp-carrier` |
| (e) Fuzz re-run | **NOT RE-RUN** | The parser is unchanged and reuses the existing target; no fresh fuzz run this mission |
| (f) Two-process loopback | **PASS** | `udp_reverse_topology_end_to_end_over_real_sockets` |
| (g) Two-host LAB | **BLOCKED** | Preflight run 47891671062 fails on an SSH host-key mismatch; no Reverse LAB row exists |
| (h) Reverse status contract | **NOT VERIFIED** | `udp.json` / `/v1/status.udp` in Reverse mode has not been exercised |

### What is verified

- UDP datagram plane works for Direct (shipped opt-in in v0.4.0/v0.5.0, Preview)
- UDP Reverse topology works over loopback and under simulation
- Simulated NAT rebinding and PMTU tests exist in `src/udp_relay.rs` (simulation, not path evidence)

### What is NOT verified

- No real-path NAT rebinding measurement
- No real-path PMTU measurement
- No Reverse UDP data path on real hosts
- No acceptance of the ADR-0058 design, no fuzz re-run, no Reverse status-contract check
- No independent security review of the datagram plane (ADR-0046 decision 14)

---

## 6. Fleet Join two-host LAB status

**Status: BLOCKED. CI green; the two-host preflight fails on an SSH host-key mismatch.**

### Evidence

- Fleet Join PR #445 merged 2026-12-04. CI green (584 tests).
- Dedicated Fleet Join LAB preflight completed successfully (run 44915734466, SHA `ec68e6d4`). Inventory only: Iran Ubuntu 24.04.4, abroad Ubuntu 22.04.4, `nft` not present abroad.
- OS version mismatch (Iran 24.04 vs abroad 22.04) must be resolved against Ubuntu 22.04 acceptance baseline.
- Fleet Join uses a separate environment (`baft-tunnel-fleet-lab-20261121`), not the established `baft-tunnel-lab`.
- 2026-12-07: the same environment's preflight fails on SSH host-key verification (run 47891671062); no Fleet Join secret was altered.

### What is verified

- Read-only preflight: SSH inventory and reachability only
- No package, service, filesystem, firewall, routing, sysctl, tunnel, or reboot changes made

### What is NOT verified

- No two-host Fleet Join acceptance run
- No enrollment confirm/sign end-to-end test
- No root signer helper on main (draft PR #394)
- No SSH enrollment or remote update enabled

### Blocker (updated 2026-12-07)

The preflight now reaches the hosts and fails at host-key verification: run [47891671062](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47891671062) reported `REMOTE HOST IDENTIFICATION HAS CHANGED!` for the ED25519 key pinned in the `LAB_SSH_KNOWN_HOSTS` secret of environment `baft-tunnel-fleet-lab-20261121` (fingerprint `SHA256:n0ZVx2ej9JUFzE/ohJwrjzPTVIvlAhCJeWzvNSku9Cc`). The owner must refresh that secret and confirm the host key change is legitimate — a changed host key is also a security signal — before the two-host Fleet Join acceptance can run. The Ubuntu 22.04 baseline mismatch (Iran 24.04 vs abroad 22.04) and the task-specific owner authorization carried from the earlier assessment still apply.

---

## 7. M3 reverse-topology measurement status

**Status: NOT PERFORMED ON THE REVERSE PATH. The Direct-path measurement exists; reverse topology has loopback/simulated evidence only.**

### Evidence

- LAB run 47839763140: M3 real-path measurement, 200/200 received, 0% loss, jitter 2.37 ms, RTT 104.53–119.82 ms, cleanup pass both hosts.
- This measurement was performed on the Direct path only (Iran→abroad).
- No reverse-topology measurement (abroad→Iran) has been performed.
- ADR-0046 decision 16: injected loss/jitter is not path evidence.

### What is verified

- Direct path: 200/200 received, 0% loss, 2.37 ms jitter, RTT 104.53–119.82 ms
- Cleanup pass on both hosts

### What is NOT verified

- No reverse-topology (abroad→Iran) measurement
- No real-path loss/jitter on the reverse direction
- No M3 measurement on the reverse path (reverse topology has only loopback/simulated tests)

---

## 8. S5 status under new policy (PR #715)

**Status: OPEN on technical evidence. PR #715 is merged (`dff3eff`); independent reviewer sign-off is no longer a gate.**

### Evidence

- PR #715 (docs: remove independent reviewer sign-off gate) was merged in `dff3eff` with `rust`, `ubuntu-2204-baseline` and `lab-config` green on its head.
- PR #715 implements owner decision (2026-12-07): independent/external reviewer approval no longer mandatory gate for S5, Phase 1, feature acceptance, Stable promotion, or release.
- Technical gates remain mandatory: CI, tests, fuzz, LAB where needed, Critical/High findings.
- Previous audit records retained as history, not as mandatory future gates.
- S5 status document: `docs/S5_STATUS.md` (OPEN, no independent human sign-off recorded).
- Security audit: `docs/SECURITY_AUDIT_PRE_STABLE.md` (no Critical/High/Medium in audited components, but "not audited" list was large).

### What changed under new policy

- Independent reviewer sign-off is no longer a mandatory gate
- S5 must be re-assessed under new `SECURITY_ACCEPTANCE_POLICY.md` (merged in `dff3eff`)
- Technical gates remain: CI, tests, fuzz, LAB where needed, Critical/High findings

### What remains open

- S5 re-assessment under new policy has not been performed
- No independent human sign-off exists (still, but no longer mandatory)
- Technical gates need verification per new policy
- The `not audited` components in `SECURITY_AUDIT_PRE_STABLE.md` were later covered in passes 4-5, but the audit is still source-review level, not an independent review

---

## 9. Short practical path to a usable version

This is an ordered, evidence-based path. No dates are fabricated. Each step depends on the previous.

### Phase A: Resolve blocking owner decisions (owner only)

1. ~~Merge PR #715~~ **Done** — merged at `dff3eff` with all three required checks green.
2. ~~Decide license conflict~~ **Done** — Option A, PR #719 (`dff3eff`).
3. **Unblock release and LAB (owner only):** modify the `v-tags-immutable` ruleset (or add a bypass actor) so the stale `v0.6.0` tag at `48255eb` can be replaced by one at `dff3eff`; refresh `LAB_SSH_KNOWN_HOSTS` in `baft-tunnel-fleet-lab-20261121` after confirming the host key change is legitimate; authorize a LAB window for Fleet Join acceptance and ADR-0058 gate (g).

### Phase B: Close technical gates (engineering)

4. **Re-assess S5 under new policy** — verify all Critical/High findings resolved, technical gates satisfied per `SECURITY_ACCEPTANCE_POLICY.md`.
5. **Close the remaining ADR-0058 gates** — (a) design acceptance, (e) a fresh fuzz run, (g) the two-host Reverse rows and (h) the Reverse status contract. The implementation and loopback tests already exist.
6. **Run Fleet Join two-host LAB** — after the pinned host key is refreshed, on hosts matching the Ubuntu 22.04 baseline.
7. **Perform M3 reverse-topology measurement** — abroad→Iran path measurement.
8. **Close aged-flow throttling** — either make session rotation default-on or document the limitation clearly.

### Phase C: First usable version

9. **Publish stable `v0.6.0`** — `v0.6.0-rc.1` is already published from `dff3eff`; what remains is the tag-ruleset change (owner), the tag push and `release.yml` with owner authorization. The ADR-0058 and LAB items above remain open and are not part of the shipped Direct-only surface.
10. ~~Implement Capability 1 metrics export~~ **Prometheus endpoint delivered** in PR #718 (`GET /v1/metrics`); OpenTelemetry export, scrape configuration and LAB evidence remain future work.

### What "usable" means (not "production-ready")

- Direct tcp-tls: supported pre-release with real two-host evidence
- Reverse tcp-tls: Preview with real two-host evidence
- Datagram plane: Preview, opt-in, Direct only
- BAFT engine: Preview, Direct only
- S5: OPEN (no independent review, but no longer mandatory gate)
- No production deploy claim

---

## 10. What was verified for this assessment

- Main SHA: `dff3effea4c6d3bf4d8c901cf607c9e446b6c110` (verified live; `v0.6.0-rc.1` tag on it)
- PR #715: merged in `dff3eff`; its head carried `rust`, `ubuntu-2204-baseline` and `lab-config` green
- PR #716, #717, #718 and #719: merged before this revision; no other PR was merged by this mission
- Local verification on `dff3eff`: `cargo test --all-targets` 711 passed / 0 failed / 8 ignored; `udp_carrier` 7 and `udp_relay` 35 passed with `--features udp-carrier`; fmt and clippy clean; release build with `udp-carrier` OK; panel-react 126 tests, typecheck, build and `dist` check pass; `stage-release.sh` verified `SHA256SUMS`
- All three required checks are green on `dff3eff`: `rust` and `ubuntu-2204-baseline` in run 47888015015 (jobs 146870283746 and 146870284375), `lab-config` in run 47894427198
- The published `v0.6.0-rc.1` assets were downloaded and independently verified on 2026-12-07: `sha256sum -c SHA256SUMS` OK for all six listed artifacts, `cosign verify-blob` → `Verified OK` with the tag-scoped workflow identity
- Prerelease `v0.6.0-rc.1` published (eight assets, `isPrerelease=true`) via runs 47890460006 and 47890503075
- Stable `v0.6.0` not published: the `v-tags-immutable` ruleset blocks moving the tag at `48255eb`
- Fleet Join preflight failed on an SSH host-key mismatch (run 47891671062)
- License metadata: verified via `docs/LICENSING_METADATA.md` and direct file reads (`Cargo.toml:7`, `panel-react/package.json:6`)
- Capability catalog: verified via `src/capabilities.rs` (IPv6 "unknown" for all engines)
- S5 status: verified via `docs/S5_STATUS.md` (OPEN)
- ADR-0058: verified via Issue #2/#543 comments (all 8 gates OPEN)
- Fleet Join: verified via `docs/LAB_AGENT_ACCESS.md` §3 (preflight only, no acceptance)
- M3: verified via LAB run 47839763140 (Direct only)
- No product code change was made for this revision; the mission's results were local test/lint/build runs, hosted check and release runs, and repository inspection. No LAB run was performed
- No gate is claimed PASS without live evidence

---

## 11. Blockers requiring owner decision

1. **Immutable `v0.6.0` tag** — the `v-tags-immutable` ruleset (no bypass actors) prevents deleting or moving the lightweight tag at `48255eb`; the owner must change the ruleset, then re-create the tag at `dff3eff`.
2. **LAB host key** — `LAB_SSH_KNOWN_HOSTS` in environment `baft-tunnel-fleet-lab-20261121` no longer matches the host key; the owner must refresh it and confirm the change is legitimate.
3. **LAB window** — Fleet Join acceptance and ADR-0058 gate (g) need owner authorization once items 1 and 2 are cleared.
4. **Stable release authorization** — `release.yml` on the corrected tag needs explicit owner authorization; the prerelease is already published.
5. **S5 technical re-assessment** — must be performed under `SECURITY_ACCEPTANCE_POLICY.md`; no reviewer sign-off is required.

---

## 12. Changes made

- Revised `docs/PRODUCT_READINESS_ASSESSMENT.md` with the 2026-12-07 release-mission status (base SHA `dff3eff`, local verification, RC publication, Stable blockers) and corrected the licence, ADR-0058, Fleet Join, M3, S5 and capability-1 sections
- Revised `docs/PRODUCT_ROADMAP.md` status snapshot and added the 2026-12-07 update
- No product code changes, no merge, no tag, no release, no deploy, no host changes
- No post-0.6.0 implementation was started: eleven of the 12 future capabilities remain NOT STARTED, and capability 1 has a merged Prometheus endpoint (tests only)

---

*This document is a read-only assessment. It does not implement any capability, fix any defect, or claim any gate PASS without live evidence. All findings cite code, doc, or test evidence.*
