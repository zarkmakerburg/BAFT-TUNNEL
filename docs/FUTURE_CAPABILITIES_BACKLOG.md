# Future Capabilities Backlog — BAFT-TUNNEL

**Date:** 2026-12-07
**Base SHA:** `7adf5bdc2dce939074b7c38a15bdeaa7ce66fcba`
**Status:** All 12 capabilities are **NOT STARTED**. None has been implemented, tested, or verified.
**Owner decision (2026-12-07):** Independent/external reviewer sign-off is no longer a mandatory gate (PR #715). Technical gates (CI, tests, fuzz, LAB where needed, Critical/High findings) remain mandatory.

---

## How to read this document

- **Status** is one of: `NOT STARTED`, `IN PROGRESS`, `BLOCKED`, `DONE`.
- **Evidence level** for each capability: `None` (no code, no tests, no docs beyond brainstorming).
- **Existing similar capability** lists what already exists in the codebase that overlaps.
- **Acceptance criteria** are measurable and must be satisfied before status changes to `DONE`.
- No capability may be marked `DONE` without live evidence at the exact SHA.

---

## Priority ranking (by product value × feasibility)

| Priority | # | Capability | Value | Complexity | Security Risk | Depends On |
|---|---|---|---|---|---|---|
| P1 | 1 | Prometheus / OpenTelemetry Metrics Export | Very High | Medium | Low | Traffic counters (exists) |
| P1 | 4 | Config Drift Detection and Reconciliation | High | Medium | Low | Desired state validation (exists) |
| P2 | 2 | Automated Rollback on Integrity-Probe Failure | High | Medium-High | Medium | Integrity probe (exists), rollback (exists) |
| P2 | 6 | Webhook / Tunnel Event Notifications | High | Low-Medium | Low-Medium | Audit log (exists) |
| P3 | 3 | Zero-Downtime Certificate Rotation | High | High | High | PKI/CRL (exists), cert issuance (missing) |
| P3 | 5 | Multi-Path Bonding and Path Diversity | High | High | Medium | Multi-link failover (partial) |
| P4 | 7 | IPv6 Dual-Stack | Medium | Medium | Low | Capability catalog marks `unknown` |
| P4 | 11 | Formal Agent API Contract Versioning | Medium | Low-Medium | Low | API routes (exist) |
| P5 | 8 | Traffic Mirroring / Debug Tap | Medium | Medium | Medium | Relay code (exists) |
| P5 | 9 | Bandwidth Accounting and Usage Quotas | Medium | Medium | Low | Traffic counters (exists) |
| P6 | 10 | Tunnel Health Prediction / Anomaly Detection | Medium-Low | High | Low | Health counters (partial) |
| P6 | 12 | Energy-Efficient Idle Polling | Low-Medium | Low-Medium | Low | Adaptive controller (partial) |

---

## Capability 1: Prometheus / OpenTelemetry Metrics Export

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
No metrics export endpoint exists. Traffic counters (`/v1/traffic`) are in-memory for 1 hour. No Prometheus, OpenTelemetry, or any external metrics format is implemented. The only observability surface is the local panel.

### Product value
Very high. This is the single biggest gap between "works" and "operable in production." Operators need to integrate BAFT-TUNNEL into existing monitoring stacks (Grafana, Datadog, Prometheus). Without this, the product is a black box to any operator not staring at the local panel.

### Complexity
Medium. Requires: (a) a `/metrics` endpoint (Prometheus text format) or OTLP push, (b) mapping existing counters to metric names/types, (c) authentication (reuse existing API token), (d) documentation.

### Security risk
Low. Read-only endpoint. Risk: information leakage if unauthenticated. Mitigation: require existing API token.

### Dependencies
- Traffic counters exist (`/v1/traffic`, PR #109).
- Audit log exists (structured events).
- Status tiers exist (`/v1/diagnostics`).

### Existing similar capabilities
- `/v1/traffic` — in-memory counters, 1-hour window, panel-only.
- `/v1/status` — includes `udp` member with counters.
- `/v1/diagnostics` — tiered health checks.

### Acceptance criteria
1. `/metrics` endpoint returns valid Prometheus text format (or OTLP push configurable).
2. All existing counters (TCP bytes, UDP datagrams, sessions, errors) are exported with correct types (counter, gauge).
3. Endpoint requires authentication (existing API token).
4. CI test verifies format validity and metric presence.
5. Documentation updated with scrape configuration example.

---

## Capability 2: Automated Rollback on Integrity-Probe Failure

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
Rollback exists as a manual/guarded operation (`apply` with restart-verify and rollback). The integrity probe (B2) detects corruption but does not trigger automatic rollback. Operator must notice and act.

### Product value
High. Cuts MTTR from "operator notices" to "seconds." Especially valuable for Iran↔abroad paths where operator access may be intermittent.

### Complexity
Medium-High. Requires: (a) transient error classification (don't rollback on single probe failure), (b) valid snapshot verification before rollback, (c) rollback loop prevention (cooldown, max attempts), (d) recovery path after rollback, (e) audit trail.

### Security risk
Medium. Automatic rollback could be triggered by an attacker who can cause probe failures. Mitigation: require N consecutive failures, rate-limit, log all triggers.

### Dependencies
- Integrity probe (B2, merged, REAL-LAB passed).
- Rollback mechanism (exists, ADR-0025).
- Apply restart-verify (exists).

### Existing similar capabilities
- Guarded update with automatic rollback (ADR-0025, exists).
- Integrity probe (B2, exists).
- Policy pack fail-safe (TP-4.2, exists, simulated).

### Acceptance criteria
1. N consecutive integrity-probe failures trigger automatic rollback (N configurable, default 3).
2. Transient failures (single probe miss) do NOT trigger rollback.
3. Rollback uses the last known-good snapshot (verified digest match).
4. Rollback loop prevention: max 1 rollback per 10 minutes, cooldown after rollback.
5. Audit log records trigger reason, snapshot used, and result.
6. CI tests: probe failure → rollback, transient failure → no rollback, rollback loop → cooldown.
7. LAB test: induced corruption → automatic rollback → service restored.

---

## Capability 3: Zero-Downtime Certificate Rotation

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
CRL push is manual (`renew-crl` CLI). Certificate expiry or compromise requires operator intervention. No automated issuance, overlap period, or hot-swap exists.

### Product value
High. Eliminates the most common operational emergency (cert expiry). Critical for a product whose value proposition is "trusted connectivity."

### Complexity
High. Requires: (a) new cert issuance (CA signing), (b) overlap period where both old and new certs are accepted, (c) controlled swap (atomic config update), (d) revocation of old cert via CRL, (e) rollback if new cert fails.

### Security risk
High. Cert rotation touches PKI. Risk: acceptance of invalid certs, race conditions during overlap. Mitigation: strict validation, atomic swap, audit trail, rollback.

### Dependencies
- PKI/CRL infrastructure (exists).
- Offline CA (exists).
- CRL push (exists, manual).
- Cert issuance flow (missing — this is the gap).

### Existing similar capabilities
- CRL renewal (30-day, exists, manual).
- CRL push (exists, manual).
- Cert pinning (exists).

### Acceptance criteria
1. New cert issued and signed by existing CA.
2. Overlap period: both old and new certs accepted for configurable duration (default 1 hour).
3. Atomic swap: config updated to new cert, service restarted without dropping tunnel (or with minimal interruption).
4. Old cert revoked via CRL after overlap period.
5. Rollback: if new cert fails validation, revert to old cert.
6. Audit log records rotation event with cert fingerprints.
7. CI tests: issuance, overlap acceptance, swap, revocation, rollback.
8. LAB test: rotation under traffic → zero dropped connections.

**Important note:** CRL is a revocation tool, not an issuance/distribution channel. This capability requires a new issuance flow, not just CRL changes.

---

## Capability 4: Config Drift Detection and Reconciliation

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
The Agent validates desired state on Apply. If a config file is manually edited or corrupted, the system only notices on next Apply. No periodic drift check exists.

### Product value
High. Catches silent misconfiguration before it causes an outage. Critical for a product whose value proposition is "trusted connectivity."

### Complexity
Medium. Requires: (a) periodic comparison of on-disk config to desired state, (b) divergence report (which fields differ), (c) optional auto-reconciliation (with confirmation), (d) audit trail.

### Security risk
Low. Read-only comparison. Auto-reconciliation requires the same authorization as Apply.

### Dependencies
- Desired state validation (exists).
- Apply idempotency (exists).
- Audit log (exists).

### Existing similar capabilities
- Desired state validation (exists, on-Apply).
- Preflight (exists, pre-Apply).
- Diagnostics tiers (exists).

### Acceptance criteria
1. Periodic drift check (configurable interval, default 5 minutes).
2. Divergence report: field-level diff between on-disk and desired.
3. Auto-reconciliation optional (requires explicit enable, same auth as Apply).
4. Audit log records drift detection and reconciliation events.
5. CI tests: drift detected, reconciliation applied, no-drift case.
6. Panel shows drift status (Unknown if no check yet).

---

## Capability 5: Multi-Path Bonding and Path Diversity

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
Multi-link failover exists (`backup_remotes` in dial path, ADR-0039). Link switches are logged. LAB PASS on one run (primary relay stopped, backup carried data). Failback is not LAB-tested.

### Product value
High. On Iran↔abroad paths, degradation is common. Bonding multiple paths would dramatically improve reliability.

### Complexity
High. Requires: (a) failover evaluation before bonding (per mission note), (b) path health monitoring, (c) bonding protocol (split traffic across paths), (d) reassembly, (e) fallback to single path.

### Security risk
Medium. Multiple paths increase attack surface. Risk: path injection, MITM on secondary path. Mitigation: same TLS/mTLS on all paths, cert pinning per path.

### Dependencies
- Multi-link failover (partial, ADR-0039).
- Policy pack scheduler (exists, off by default).
- Path health monitoring (missing).

### Existing similar capabilities
- `backup_remotes` (exists, ADR-0039).
- Link switch logging (exists).
- Policy pack scheduler (exists, off by default).

### Acceptance criteria (failover first, then bonding)
**Phase A (failover, separate evaluation):**
1. Failback LAB-tested (primary recovers, traffic returns).
2. Multiple runs (not just one) with consistent results.
3. Failover latency measured and documented.

**Phase B (bonding):**
4. Traffic split across N paths with reassembly.
5. Per-path health monitoring with automatic path removal.
6. Bonding overhead measured (CPU, latency, throughput).
7. LAB test: path failure → bonding continues on remaining paths.

**Important note:** Per mission instructions, evaluate multi-path failover separately before attempting real bonding.

---

## Capability 6: Webhook / Tunnel Event Notifications

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
No notification mechanism exists. The panel has in-app notifications derived from real data, but no external delivery. The audit log captures events but has no push channel.

### Product value
High. Operators need to know when a tunnel goes down, a cert is about to expire, or an integrity probe fails — without polling the panel. Especially valuable for Iran↔abroad where operator access may be intermittent.

### Complexity
Low-Medium. Requires: (a) webhook config (URL, optional secret), (b) event filter (which events trigger notification), (c) delivery with retry, (d) audit trail.

### Security risk
Low-Medium. Webhook URL could be used for SSRF. Mitigation: validate URL (no internal IPs), optional HMAC signature, rate limiting.

### Dependencies
- Audit log (exists, structured events).
- Status tiers (exists).
- Integrity probe (exists).

### Existing similar capabilities
- In-app notifications (panel, exists).
- Audit log (exists, structured events).
- Diagnostics tiers (exists).

### Acceptance criteria
1. Configurable webhook URL with optional HMAC secret.
2. Events: tunnel down, cert expiry (7 days), integrity probe failure, drift detected, rollback triggered.
3. Delivery with retry (3 attempts, exponential backoff).
4. SSRF protection: no internal/private IP targets.
5. Audit log records notification delivery and result.
6. CI tests: delivery, retry, SSRF block, HMAC verification.

---

## Capability 7: IPv6 Dual-Stack

**Status:** NOT STARTED
**Evidence level:** None (capability catalog reports `"ipv6": "unknown"`)

### Current real status
The capability catalog explicitly marks `"ipv6": "unknown"` for all engines. Systemd units allow `AF_INET6`. The tunnel code uses `std::net::IpAddr` which supports both. But no end-to-end IPv6 evidence exists. Target guard handles IPv6 ranges. Session status parses IPv6 socket addresses.

### Product value
Medium. IPv6 is increasingly default on modern networks. Some Iran↔abroad paths may be IPv6-preferred. Required for "production-ready" claims.

### Complexity
Medium. Requires: (a) verify listener binds IPv6 (or dual-stack), (b) verify peer connection over IPv6, (c) verify target guard for IPv6, (d) LAB test on IPv6-capable hosts.

### Security risk
Low. Same security model as IPv4. Risk: IPv4-mapped IPv6 bypass (already handled in target_guard).

### Dependencies
- Systemd units (already allow AF_INET6).
- Target guard (already handles IPv6).
- LAB hosts with IPv6 connectivity (unknown if available).

### Existing similar capabilities
- IPv4 support (exists, proven).
- Target guard IPv6 handling (exists).
- Systemd AF_INET6 (exists).

### Acceptance criteria
1. Listener binds dual-stack (or separate IPv6 socket).
2. Peer connection established over IPv6.
3. Target guard correctly blocks private/loopback IPv6.
4. Capability catalog updated from `"unknown"` to `"supported"` with evidence.
5. CI tests: IPv6 connection, target guard.
6. LAB test on IPv6-capable hosts (if available).

**Important note:** Per mission instructions, first verify with code and test evidence. Do not confirm IPv4-only claim without verification. The code already has IPv6 handling; the gap is evidence, not necessarily implementation.

---

## Capability 8: Traffic Mirroring / Debug Tap

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
No traffic mirroring or packet capture capability exists. The relay code handles streams but has no tap/mirror hook.

### Product value
Medium. Enables debugging without disrupting the main data path. Valuable for policy-pack throughput diagnosis and tunnel misbehavior investigation.

### Complexity
Medium. Requires: (a) mirror hook in relay (copy packets to a secondary channel), (b) local capture file or interface, (c) rate limiting (don't overwhelm), (d) security (no sensitive data in mirror).

### Security risk
Medium. Traffic mirror could expose sensitive data. Mitigation: opt-in only, local-only (no remote mirror), audit trail, automatic expiry.

### Dependencies
- Relay code (exists).
- Stream handling (exists).

### Existing similar capabilities
- Diagnostics tiers (exists, health checks).
- Traffic counters (exists, aggregate only).

### Acceptance criteria
1. Opt-in mirror (disabled by default).
2. Mirror to local file or loopback interface only (no remote).
3. Rate-limited (configurable, default 10% of traffic).
4. Automatic expiry (mirror stops after configurable duration).
5. Audit log records mirror start/stop.
6. CI tests: mirror captures, rate limit, expiry, no-remote.

---

## Capability 9: Bandwidth Accounting and Usage Quotas

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
Traffic counters exist (`/v1/traffic`) but are in-memory for 1 hour. No per-tunnel accounting, no quota enforcement, no persistence.

### Product value
Medium. Enables fair-use policies and cost attribution for shared or multi-tenant nodes. Required for any "managed service" use case.

### Complexity
Medium. Requires: (a) persistent per-tunnel byte counters, (b) configurable soft/hard limits, (c) enforcement (throttle or block when hard limit reached), (d) reset schedule (daily/monthly), (e) reporting.

### Security risk
Low. Quota enforcement is a policy, not a security boundary. Risk: bypass via counter reset. Mitigation: persistent storage, audit trail.

### Dependencies
- Traffic counters (exists).
- Persistent storage (D1/R2 if hosted, local file otherwise).

### Existing similar capabilities
- `/v1/traffic` (exists, in-memory, 1-hour).
- Policy pack (exists, off by default, throughput shaping).

### Acceptance criteria
1. Per-tunnel byte counters persisted across restarts.
2. Configurable soft limit (warning) and hard limit (block).
3. Hard limit enforcement: new connections refused when exceeded.
4. Reset schedule configurable (daily, weekly, monthly).
5. Reporting: current usage, limit, reset time.
6. CI tests: counter persistence, limit enforcement, reset.

---

## Capability 10: Tunnel Health Prediction / Anomaly Detection

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
Health is binary (up/down). Diagnostics tiers provide point-in-time checks. No trend analysis, no prediction, no anomaly detection.

### Product value
Medium-Low. Transforms product from reactive to proactive. Valuable for long-running tunnels where degradation precedes failure.

### Complexity
High. Requires: (a) time-series data collection (RTT, jitter, probe success rate, byte throughput), (b) statistical model (moving average, threshold, or lightweight ML), (c) alert trigger, (d) false-positive management.

### Security risk
Low. Prediction is advisory, not a security boundary.

### Dependencies
- Traffic counters (exists).
- Diagnostics tiers (exists).
- Metrics export (Capability 1, recommended first).

### Existing similar capabilities
- Diagnostics tiers (exists).
- Integrity probe (exists).
- Adaptive controller (TP-4.1, exists, simulated).

### Acceptance criteria
1. Time-series collection of health metrics (configurable window).
2. Anomaly detection: configurable threshold (e.g., RTT p95 > 2× baseline).
3. Alert trigger: webhook or in-app notification (Capability 6).
4. False-positive rate documented and tested.
5. CI tests: anomaly detected, no false positive on normal variance.

---

## Capability 11: Formal Agent API Contract Versioning

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
API routes use `/v1/` prefix. No versioning guarantee, no deprecation policy, no contract document (OpenAPI or similar). The capabilities catalog is versioned (`CONTRACT_VERSION = 1`) but this is for engine capabilities, not the API.

### Product value
Medium. Enables ecosystem growth (third-party tools, panel integrations). Prevents silent breakage as the product evolves.

### Complexity
Low-Medium. Requires: (a) OpenAPI spec (or similar) for all `/v1/` routes, (b) versioning policy (semver for API), (c) deprecation headers, (d) contract tests.

### Security risk
Low. Documentation and testing, no runtime change.

### Dependencies
- API routes (exist, ~30+ endpoints).
- Capabilities catalog (exists, versioned).

### Existing similar capabilities
- `/v1/engines` capabilities catalog (exists, `CONTRACT_VERSION`).
- Panel integration (exists, uses API).

### Acceptance criteria
1. OpenAPI 3.x spec covering all `/v1/` routes.
2. Versioning policy documented (breaking change = major version bump).
3. Deprecation headers on endpoints scheduled for removal.
4. Contract tests: spec matches implementation (request/response shapes).
5. CI test: spec validation.

---

## Capability 12: Energy-Efficient Idle Polling

**Status:** NOT STARTED
**Evidence level:** None

### Current real status
The Agent polls continuously. The adaptive controller (TP-4.1) has a 1 Hz sampling loop but only when `policy.adaptive` is enabled. No idle detection or adaptive polling for the control plane.

### Product value
Low-Medium. Reduces CPU and power on idle tunnels. Valuable for edge or low-power deployments.

### Complexity
Low-Medium. Requires: (a) idle detection (no traffic for N seconds), (b) adaptive polling interval (longer when idle), (c) wake on activity, (d) configurable thresholds.

### Security risk
Low. Polling efficiency, not a security boundary.

### Dependencies
- Adaptive controller (TP-4.1, exists, simulated).
- Traffic counters (exists, for idle detection).

### Existing similar capabilities
- Adaptive controller (TP-4.1, exists, off by default).
- Traffic counters (exists).

### Acceptance criteria
1. Idle detection: no traffic for configurable duration (default 60s).
2. Adaptive polling: interval increases when idle (e.g., 1s → 5s → 30s).
3. Wake on activity: immediate return to active polling.
4. Configurable thresholds.
5. CI tests: idle detection, adaptive interval, wake on activity.
6. CPU measurement before/after on idle tunnel.

---

## Summary table: NOT STARTED capabilities

| # | Capability | Priority | Complexity | Security Risk | Depends On |
|---|---|---|---|---|---|
| 1 | Prometheus / OpenTelemetry Metrics Export | P1 | Medium | Low | Traffic counters |
| 2 | Automated Rollback on Integrity-Probe Failure | P2 | Medium-High | Medium | Integrity probe, rollback |
| 3 | Zero-Downtime Certificate Rotation | P3 | High | High | PKI/CRL, cert issuance (missing) |
| 4 | Config Drift Detection and Reconciliation | P1 | Medium | Low | Desired state validation |
| 5 | Multi-Path Bonding and Path Diversity | P3 | High | Medium | Multi-link failover (partial) |
| 6 | Webhook / Tunnel Event Notifications | P2 | Low-Medium | Low-Medium | Audit log |
| 7 | IPv6 Dual-Stack | P4 | Medium | Low | Code has IPv6, evidence missing |
| 8 | Traffic Mirroring / Debug Tap | P5 | Medium | Medium | Relay code |
| 9 | Bandwidth Accounting and Usage Quotas | P5 | Medium | Low | Traffic counters |
| 10 | Tunnel Health Prediction / Anomaly Detection | P6 | High | Low | Health counters (partial) |
| 11 | Formal Agent API Contract Versioning | P4 | Low-Medium | Low | API routes |
| 12 | Energy-Efficient Idle Polling | P6 | Low-Medium | Low | Adaptive controller (partial) |

## Cross-cutting gaps (not in the 12, but blocking product readiness)

1. **S5 technical gates** — Owner removed independent reviewer as mandatory gate (PR #715). Technical gates (CI, tests, fuzz, LAB, Critical/High findings) remain mandatory. S5 status should be re-assessed under new policy.
2. **ADR-0058 Reverse UDP** — All 8 gates OPEN. Design only, no implementation. NAT rebinding and PMTU explicitly unverified.
3. **Fleet Join (#445)** — CI green, two-host LAB gates NOT RUN (LAB suspended). Deferred.
4. **License conflict** — panel-react AGPL-3.0 vs Rust core proprietary. Owner decision needed.
5. **M3 Reverse topology measurement** — Direct topology measured (LAB run 47839763140). Reverse topology not yet measured (ADR-0046 decision 16).
6. **S5 review under new policy** — PR #715 changes the acceptance policy. S5 should be re-evaluated: are all Critical/High findings resolved? Are technical gates satisfied? This is not a "PASS" claim but a re-assessment.

## Recommended next action (single, highest product value)

**Execute Capability 1 (Prometheus / OpenTelemetry Metrics Export) as the first implementation.**

Rationale: It has the highest product value (transforms black box into operable system), medium complexity, low security risk, and clear dependencies (traffic counters already exist). It unblocks every other observability-dependent capability (6, 10) and provides the foundation for production adoption. It should be implemented as a small PR with tests, behind no feature flag (read-only endpoint), with CI green on the same SHA.