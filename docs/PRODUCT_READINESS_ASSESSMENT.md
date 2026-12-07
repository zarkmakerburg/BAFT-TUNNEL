# Product Readiness Assessment — BAFT-TUNNEL

**Document status:** Read-only assessment, no code changes.  
**Date:** 2026-12-07  
**Base SHA:** `7adf5bdc2dce939074b7c38a15bdeaa7ce66fcba` (main, verified via `git ls-remote`)  
**Evidence level:** Source review + CI evidence + documented LAB runs. No new tests, LAB runs, or code changes were performed for this document.

---

## 1. Purpose and scope

This document assesses the product-readiness of BAFT-TUNNEL as of the base SHA above. It covers:

- Existing capabilities mapped to real user needs (install, connect, monitor, recover, debug)
- Weaknesses and defects found in each area, with file:line or doc evidence
- Clear separation between real defects and the 12 NOT-STARTED future capabilities (see `docs/FUTURE_CAPABILITIES_BACKLOG.md`)
- License conflict status (panel-react AGPL vs proprietary core)
- ADR-0058 / Reverse UDP / NAT rebinding / PMTU status
- Fleet Join two-host LAB status
- M3 reverse-topology measurement status
- S5 status under the new policy (PR #715)
- A short practical path to a usable version

**All 12 future capabilities remain NOT STARTED. No capability was implemented, no product code was changed, and no gate is claimed PASS without live evidence.**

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

1. **No Prometheus/OpenTelemetry export:** No metrics export endpoint exists. The 12-capability backlog lists this as Capability 1 (NOT STARTED). Evidence: code search found no prometheus/opentelemetry/metrics export in `src/`.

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

2. **Panel-react license conflict:** The operator panel's license field says AGPL-3.0-only while the core says proprietary. This creates a distribution ambiguity. See §4.

3. **No formal API versioning:** The agent API has no formal version negotiation. Capability 11 in the backlog (NOT STARTED). Evidence: code search found no API version negotiation.

---

## 3. Real defects vs 12 NOT-STARTED future capabilities

### 3.1 Real defects (existing code, needs fixing)

| # | Defect | Evidence | Severity |
|---|---|---|---|
| D1 | License metadata inconsistency: `panel-react/package.json` says `AGPL-3.0-only`, `Cargo.toml` says `LicenseRef-Proprietary`, README says all rights reserved | `docs/LICENSING_METADATA.md`; `panel-react/package.json:6`; `Cargo.toml:7`; `README.md` (licence section) | Distribution risk (not a code bug) |
| D2 | IPv6 unverified for all engines; catalog reports `"unknown"` | `src/capabilities.rs` (all engines); test `unverified_capabilities_are_unknown_and_baft_is_preview_direct_only` | Unverified capability |
| D3 | BAFT engine traffic counters and end-to-end status unknown | `src/capabilities.rs` (baft limits) | Unverified capability |
| D4 | S5 independent security review OPEN, no human sign-off | `docs/S5_STATUS.md`; `docs/SECURITY_AUDIT_PRE_STABLE.md` | Security gate open |
| D5 | ADR-0058 Reverse UDP: all 8 gates OPEN, no implementation | `docs/ADR-0058` (draft); Issue #2/#543 comments | Design only |
| D6 | NAT rebinding: unverified, must-fix-before-release per ADR-0058 | `docs/ADR-0058` | Unverified |
| D7 | PMTU: unverified, safe-to-ship-with-limitation per ADR-0058 | `docs/ADR-0058` | Unverified |
| D8 | Fleet Join two-host LAB not run (fingerprint mismatch) | `docs/LAB_AGENT_ACCESS.md` §3; `docs/FLEET_JOIN_LAB_ACCESS_PREFLIGHT.md` | Deferred |
| D9 | M3 reverse-topology measurement not performed (Direct only) | `docs/M3_REAL_PATH_MEASUREMENT.md`; LAB run 47839763140 | Not performed |
| D10 | Aged-flow throttling on default config (rotation opt-in) | `docs/RELEASE.md` (v0.3.1 known issues) | Known limitation |
| D11 | Stream resume Preview (default off) | `README.md` | Known limitation |
| D12 | CRL updates out-of-band (require peer restart) | `docs/PHASE1_IMPLEMENTATION_STATUS.md` | Known limitation |
| D13 | Panel-react dist staleness risk | `README.md` (build from source section) | Developer risk |

### 3.2 The 12 NOT-STARTED future capabilities (separate from defects)

These are documented in `docs/FUTURE_CAPABILITIES_BACKLOG.md` and are **not** defects — they are planned enhancements that have never been implemented. None of them should be confused with the real defects above.

| # | Capability | Priority | Complexity | Status |
|---|---|---|---|---|
| 1 | Prometheus/OpenTelemetry Metrics Export | P1 | Medium | NOT STARTED |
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

**Status: OPEN — owner decision required. No file has been changed.**

### Evidence

| Place | Declared licence | Source |
|---|---|---|
| `Cargo.toml` (product crate) | `LicenseRef-Proprietary` (with `publish = false`) | `Cargo.toml:7` |
| Repository root | No `LICENSE` file | `ls LICENSE*` → nothing |
| `README.md` (licence section) | "no open-source license is granted: all rights are reserved" | `README.md` (repository access section) |
| `panel-react/package.json` | `AGPL-3.0-only` (with `"private": true`) | `panel-react/package.json:6` |

### Why this is a real inconsistency

`AGPL-3.0-only` is a copyleft licence that grants redistribution and demands a source offer. "All rights reserved" grants nothing and forbids redistribution. Both statements currently describe the same shipped bytes (the React panel's compiled output is embedded in the binary via `include_str!` in `src/agent.rs`).

### Options (owner decides; agent does not pick)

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

**Status: ALL GATES OPEN. No implementation. Design document only.**

### Evidence

- ADR-0058 is a draft PR (#650, head `dd1f481`). All 8 gates are OPEN.
- No code implementation found for Reverse UDP, NAT rebinding, or PMTU.
- A Reverse tunnel with a `udp` block is still refused at validation (Direct only, per ADR-0046 decision 15).

### Gate status (verified)

| Gate | Status | Evidence |
|---|---|---|
| Reverse UDP design | Draft only | PR #650 (draft) |
| NAT rebinding | UNVERIFIED | No LAB evidence; must-fix-before-release per ADR-0058 |
| PMTU | UNVERIFIED | No LAB evidence; safe-to-ship-with-limitation per ADR-0058 |
| Reverse UDP implementation | NOT STARTED | No code in `src/` |
| Reverse UDP LAB evidence | NONE | No two-host LAB run |

### What is verified

- UDP datagram plane works for Direct (v0.4.0/v0.5.0, opt-in, Preview)
- UDP Reverse topology is refused at validation (ADR-0046 decision 15)
- Simulated NAT rebinding tests exist in `src/udp_relay.rs` tests (simulation, not path evidence)

### What is NOT verified

- No real-path NAT rebinding measurement
- No real-path PMTU measurement
- No Reverse UDP data path on real hosts
- No independent security review of the datagram plane (ADR-0046 decision 14, S5 open)

---

## 6. Fleet Join two-host LAB status

**Status: DEFERRED. CI green, two-host LAB gates not run.**

### Evidence

- Fleet Join PR #445 merged 2026-12-04. CI green (584 tests).
- Dedicated Fleet Join LAB preflight completed successfully (run 44915734466, SHA `ec68e6d4`). Inventory only: Iran Ubuntu 24.04.4, abroad Ubuntu 22.04.4, `nft` not present abroad.
- OS version mismatch (Iran 24.04 vs abroad 22.04) must be resolved against Ubuntu 22.04 acceptance baseline.
- Fleet Join uses a separate environment (`baft-tunnel-fleet-lab-20261121`), not the established `baft-tunnel-lab`.
- Fingerprint mismatch prevents execution; no Fleet Join Secret was altered.

### What is verified

- Read-only preflight: SSH inventory and reachability only
- No package, service, filesystem, firewall, routing, sysctl, tunnel, or reboot changes made

### What is NOT verified

- No two-host Fleet Join acceptance run
- No enrollment confirm/sign end-to-end test
- No root signer helper on main (draft PR #394)
- No SSH enrollment or remote update enabled

### Blocker

Requires freshly provisioned disposable Ubuntu 22.04 hosts (or equivalently isolated systemd-capable environment) with reviewed state boundary and separate task-specific owner authorization. LAB is suspended.

---

## 7. M3 reverse-topology measurement status

**Status: NOT PERFORMED. Direct only.**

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
- No M3 measurement on the reverse path

---

## 8. S5 status under new policy (PR #715)

**Status: OPEN. Independent reviewer no longer mandatory (PR #715). Technical gates remain.**

### Evidence

- PR #715 (docs: remove independent reviewer sign-off gate) is open, all 17 CI checks green, mergeable, not draft.
- PR #715 implements owner decision (2026-12-07): independent/external reviewer approval no longer mandatory gate for S5, Phase 1, feature acceptance, Stable promotion, or release.
- Technical gates remain mandatory: CI, tests, fuzz, LAB where needed, Critical/High findings.
- Previous audit records retained as history, not as mandatory future gates.
- S5 status document: `docs/S5_STATUS.md` (OPEN, no independent human sign-off recorded).
- Security audit: `docs/SECURITY_AUDIT_PRE_STABLE.md` (no Critical/High/Medium in audited components, but "not audited" list was large).

### What changed under new policy

- Independent reviewer sign-off is no longer a mandatory gate
- S5 should be re-assessed under new `SECURITY_ACCEPTANCE_POLICY.md` (in PR #715)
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

1. **Merge PR #715** (independent reviewer gate removal) — CI green, mergeable. Requires owner authorization.
2. **Decide license conflict** (panel-react AGPL vs proprietary core) — three options documented in `docs/LICENSING_METADATA.md`. Recommendation: Option A.
3. **Authorize LAB window** for Fleet Join acceptance and ADR-0058 Reverse UDP gates (LAB is suspended).

### Phase B: Close technical gates (engineering)

4. **Re-assess S5 under new policy** — verify all Critical/High findings resolved, technical gates satisfied per `SECURITY_ACCEPTANCE_POLICY.md`.
5. **Run ADR-0058 Reverse UDP gates** — implement and test Reverse UDP, NAT rebinding, PMTU. All 8 gates must pass.
6. **Run Fleet Join two-host LAB** — on freshly provisioned disposable Ubuntu 22.04 hosts.
7. **Perform M3 reverse-topology measurement** — abroad→Iran path measurement.
8. **Close aged-flow throttling** — either make session rotation default-on or document the limitation clearly.

### Phase C: First usable version

9. **Cut v0.6.0 release** — requires signed release candidate, two-host LAB evidence, and owner approval. Gate is currently blocked on owner approval (no publish).
10. **Implement Capability 1 (Prometheus/OpenTelemetry Metrics Export)** — highest product value, medium complexity, low security risk. Transforms black box into operable system.

### What "usable" means (not "production-ready")

- Direct tcp-tls: supported pre-release with real two-host evidence
- Reverse tcp-tls: Preview with real two-host evidence
- Datagram plane: Preview, opt-in, Direct only
- BAFT engine: Preview, Direct only
- S5: OPEN (no independent review, but no longer mandatory gate)
- No production deploy claim

---

## 10. What was verified for this assessment

- Main SHA: `7adf5bdc2dce939074b7c38a15bdeaa7ce66fcba` (verified via `git ls-remote`)
- PR #715: open, mergeable, not draft, 17 CI checks green (rust, ubuntu-2204-baseline, lab-config all success)
- PR #716: open, 14 CI checks (rust and ubuntu-2204-baseline still pending at time of assessment)
- License metadata: verified via `docs/LICENSING_METADATA.md` and direct file reads (`Cargo.toml:7`, `panel-react/package.json:6`)
- Capability catalog: verified via `src/capabilities.rs` (IPv6 "unknown" for all engines)
- S5 status: verified via `docs/S5_STATUS.md` (OPEN)
- ADR-0058: verified via Issue #2/#543 comments (all 8 gates OPEN)
- Fleet Join: verified via `docs/LAB_AGENT_ACCESS.md` §3 (preflight only, no acceptance)
- M3: verified via LAB run 47839763140 (Direct only)
- No new tests, LAB runs, or code changes were performed
- No gate is claimed PASS without live evidence

---

## 11. Blockers requiring owner decision

1. **PR #715 merge authorization** — CI green, mergeable. Worker mission prohibits merge. Owner must authorize.
2. **License conflict** — three options documented. Owner must choose.
3. **LAB access** — LAB is suspended. Owner must authorize a window for Fleet Join acceptance and ADR-0058 Reverse UDP gates.
4. **v0.6.0 release approval** — gate is blocked on owner's explicit approval to run the release workflow.
5. **S5 re-assessment** — needs to be performed under new policy (PR #715), but technical gates need verification.

---

## 12. Changes made

- Created `docs/PRODUCT_READINESS_ASSESSMENT.md` (this document)
- Branch: `docs/product-readiness-assessment-20261207`
- No product code changes, no merge, no tag, no release, no deploy, no host changes
- All 12 future capabilities remain NOT STARTED
- PR #715 and PR #716 status re-verified live

---

*This document is a read-only assessment. It does not implement any capability, fix any defect, or claim any gate PASS without live evidence. All findings cite code, doc, or test evidence.*
