# S5 Independent Security Review — BAFT-TUNNEL

**Review date:** 2026-11-30  
**Repository:** `zarkmakerburg/BAFT-TUNNEL`  
**Reviewed ref:** `main`  
**Reviewed commit:** `9f522c0a023abaa3c54f37e0eefa038f918e7f4d`  
**Review type:** Independent, read-only source and architecture review (AI-assisted; not an external human penetration test or certification).  
**Verdict:** **INCONCLUSIVE — static review only; security acceptance remains open.**

## 1. Executive summary

This review inspected the current `main` source and security documentation at the exact commit above. It traced selected trust boundaries in the Agent API, tunnel admission and queue handling, authorization, TLS/CRL handling, Noise transport, and the published security/operational claims.

No Critical or High exploitable vulnerability was established from the inspected source. This is **not** a clean bill of health: the review did not execute the software, run a penetration test, exercise the two-host LAB, or validate release artifacts. The UDP datagram plane is explicitly Preview and has no independent security review; Reverse remains Preview. The project documentation also confirms that node private keys are unencrypted PEM files and CRL distribution is operator-controlled rather than centrally automated.

The preliminary S5 claims supplied earlier are not all supported by the current source:
- The alleged unbounded Reverse ingress wait is not substantiated by the inspected code: waiting ingress connections acquire a semaphore permit bounded by `options.max_streams`, the pending channel is bounded, and the wait is capped at 30 seconds in non-test builds.
- The claim that Noise IK has no forward secrecy is not accepted as a finding on the basis of the cited pattern name alone. It requires a protocol-level cryptographic analysis and tests; Noise is not the selected production TCP engine.
- The preflight TCP probe is authenticated by the Agent bearer token and accepts only literal IP addresses. It remains a privileged network-probing capability for a token holder, not an unauthenticated SSRF finding.
- The OpenSSL compatibility path uses a fixed absolute executable and argument construction without a shell. The surfaced stderr deserves minimization, but this review did not establish disclosure of private-key bytes.

## 2. Scope and evidence

### Inspected sources

- `AGENTS.md`, `PROJECT_PROFILE.md`
- `docs/THREAT_MODEL.md`
- `docs/SECURITY_GUIDE.md`
- `docs/ADR-0021-connection-topology-and-reverse.md`
- `docs/ADR-0045-security-review.md`
- `README.md`
- `src/agent.rs`
- `src/authorization.rs`
- `src/tls.rs`
- `src/tunnel.rs`
- `src/noise.rs`

The two files `THREAT_MODEL.md` and `SECURITY_ASSESSMENT.md` at repository root were not present; the active threat model is `docs/THREAT_MODEL.md`. No `docs/SECURITY_ASSESSMENT_S5.md` existed on the reviewed `main` when this review began.

### Evidence method

- Read-only GitHub source inspection at the exact reviewed commit.
- Traced selected source-to-sink paths and checked documented trust boundaries against implementation.
- Checked the branch metadata: `main` is protected and requires `rust`, `ubuntu-2204-baseline`, and `lab-config`.
- The GitHub commit-status lookup returned no status entries for this SHA in this review session. This is **not** evidence that checks passed or failed.
- No local commands, Rust tests, fuzzers, dependency audit, dynamic tests, exploit tests, or real-host operations were executed.

### Explicit exclusions

This is not a full line-by-line audit of every module, dependency, workflow, installer, React panel, Fleet component, or release artifact. It is not a two-host acceptance report. It does not establish production readiness.

## 3. Threat model and trust boundaries

### Assets

- Node TLS private keys, CA trust anchors, certificates and CRLs.
- Agent bearer token and privileged setup/PKI helper operations.
- Tunnel configuration, fixed forwarding destination, peer identity, tunnel identity and capabilities.
- Availability and integrity of forwarded TCP services.
- Release signing material, build provenance and published artifacts.
- Operational state and host resources managed by install, update, rollback and cleanup workflows.

### Principal trust boundaries

1. Browser/CLI to the loopback Agent API.
2. Agent to root-owned setup and PKI helpers.
3. Node to peer over TLS 1.3 mutual authentication (or the explicitly experimental Noise engine).
4. Tunnel listener to accepted unauthenticated network sockets.
5. Service process to filesystem, systemd and host networking.
6. Source/build/dependency pipeline to signed release artifacts.
7. Preview datagram/Reverse functionality to the production TCP security boundary.

### Relevant adversaries

Unauthenticated network scanners, on-path attackers, a local unprivileged process, a compromised Agent token, a compromised node/service account, malicious or compromised build dependencies, and an operator making an unsafe configuration or cleanup choice.

The threat model in `docs/THREAT_MODEL.md` correctly distinguishes authentication from authorization, requires bounded framing and queues, disables TLS early data, and states that it is not a security certification.

## 4. Findings

### S5-01 — Node private keys are not encrypted at rest

**Severity:** Medium (operational custody risk; impact depends on host compromise and filesystem access)  
**Status:** Confirmed design limitation; remediation/acceptance decision remains open.  
**Evidence:** `docs/SECURITY_GUIDE.md`, Phase 1 offline PKI handling. It explicitly states that node private keys are unencrypted PEM files and that restrictive ownership/permissions are a temporary custody baseline, not encryption at rest or HSM integration.

**Security property:** Theft of a node's private key should not be possible merely through access to a broad service group or a filesystem backup.

**Attack path:** A local attacker who obtains read access to the key file (for example through compromise of the service account, a privileged backup, or a separate local file-read vulnerability) can copy the key and potentially impersonate that node until certificate revocation and enforcement take effect.

**Existing mitigations:** The guide documents root/service-group ownership, mode `0640`, a root-owned parent directory with mode `0750`, and an offline CA. These controls reduce exposure but do not encrypt the key.

**Recommendation:** Decide and document the supported custody model for the Ubuntu 22.04 baseline. Options include a carefully managed host key store/HSM where available, or retaining file-based keys with explicit threat acceptance, strict backup controls, host hardening, monitoring and tested rapid revocation. Do not claim encrypted-at-rest protection while the baseline uses plaintext PEM.

**Required verification:** Inspect actual installed ownership/modes on both LAB hosts; verify backup/archive handling; test that the dedicated service identity can read only its own key and unrelated users cannot.

### S5-02 — CRL distribution remains operator-controlled; established sessions are not proven to terminate on revocation

**Severity:** Medium operational residual risk; not established as a bypass of new-handshake revocation.  
**Status:** Confirmed operational limitation; closure requires a defined revocation SLA and evidence.  
**Evidence:** `docs/SECURITY_GUIDE.md` states that CRL generation is offline, push/activation is operator-controlled, there is no distributed transaction, and the update is applied to one running local instance. `src/tls.rs` builds TLS verifiers with CRLs and includes a reloading acceptor for new server-side TLS configurations.

**Security property:** A revoked node must be prevented from establishing new authenticated sessions promptly, and operators must understand whether existing sessions survive revocation.

**Risk:** A delay between CA revocation and installation of the updated CRL leaves the old trust state active. Even after a new CRL is loaded, an already-established TLS session is not automatically re-authenticated by the handshake verifier. The review did not find evidence that active sessions are forcibly terminated on revocation.

**Recommendation:** Define a maximum revocation propagation time and an explicit response for active sessions. Preserve fail-closed behavior for stale/invalid CRLs. Consider a tested operator workflow for coordinated push and session draining/termination; automatic distribution is not mandatory if a documented and measured manual SLA is accepted.

**Required verification:** Two-host test: revoke a peer, apply the new CRL on both sides, verify new handshakes fail, and record whether existing sessions are drained or terminated and within what time.

### S5-03 — Agent preflight grants a bearer-token holder a bounded outbound TCP probe

**Severity:** Low (privileged capability; accepted only under the current local-admin token model)  
**Status:** Confirmed behavior; threat-model and operator disclosure required.  
**Evidence:** `src/agent.rs`: the API request is checked against the Agent bearer token using `constant_time_eq`; `preflight` calls `probe_peer`; `probe_peer` accepts only a literal IP address and performs one TCP connect with `PEER_PROBE_TIMEOUT`.

**Security property:** An untrusted remote party must not be able to use the Agent as a network pivot or scan arbitrary destinations.

**Attack path:** A party that has already obtained the Agent bearer token can ask the local Agent to attempt a TCP connection to a caller-supplied literal IP and tunnel port. The request is bounded by a short timeout and does not send application data. This is not an unauthenticated network path, and DNS rebinding is reduced by rejecting non-IP host strings.

**Existing mitigations:** Loopback-only Agent, bearer-token authentication, constant-time comparison, literal-IP parsing and a three-second probe timeout.

**Recommendation:** Keep this endpoint explicitly classified as a privileged diagnostic capability. Consider limiting probe targets to the paired peer address or requiring a one-time operator-approved preflight plan. Do not expose it through an unauthenticated route.

**Required verification:** Negative test without token; test rejection of hostnames, malformed addresses and duplicate/ambiguous request fields; verify rate/resource limits under repeated authorized calls.

### S5-04 — OpenSSL compatibility path returns subprocess stderr in an error

**Severity:** Informational / Low pending log-path verification  
**Status:** Hardening opportunity; no private-key disclosure demonstrated.  
**Evidence:** `src/tls.rs` invokes `/usr/bin/openssl` using fixed subcommands and argument arrays (no shell), but includes the subprocess stderr in an error when conversion fails.

**Risk:** Diagnostic text may reveal local paths, OpenSSL/provider details or other host metadata if the error is propagated to user-visible logs. The inspected code does not establish that private-key bytes are included in stderr.

**Recommendation:** Prefer a stable generic error for user-facing logs and retain only sanitized diagnostic context at an appropriately restricted debug level. Never include key contents or raw environment data.

**Required verification:** Force malformed legacy-key inputs and inspect all resulting Agent, service and journal output for sensitive material.

## 5. Preliminary claims re-evaluated

| Earlier claim | Current review result | Reason |
|---|---|---|
| Reverse ingress can accumulate an unbounded waiting queue (SEC-S5-01) | **Not substantiated by inspected code** | The ingress waiter path acquires a semaphore permit sized from `options.max_streams`; the wait is capped at 30 seconds and the pending channel is bounded. Validate limits with stress tests before closing operationally. |
| Noise IK necessarily lacks forward secrecy (SEC-S5-02) | **Not accepted as a finding** | Pattern-name reasoning alone is insufficient. A protocol-specific cryptographic analysis is required. Noise remains an experimental/non-primary engine; production TCP uses TLS 1.3. |
| No UDP authorization means UDP is fully absent (SEC-S5-03) | **Incorrect inference** | The inspected stream-capability enum is not a complete audit of the separate datagram plane. README marks the datagram plane opt-in/Preview and explicitly says it has no independent security review. |
| Preflight is arbitrary unauthenticated SSRF (SEC-S5-04) | **Not substantiated** | The Agent checks the bearer token before routing; the probe accepts literal IP addresses and is time-bounded. A token holder still has a privileged probe capability. |
| OpenSSL subprocess proves command injection (SEC-S5-05) | **Not substantiated** | Fixed absolute executable and argument-array invocation; no shell interpolation is visible. Error-output minimization remains advisable. |

## 6. Architecture and control observations

### TLS / mTLS / CRL

The inspected TLS code configures TLS 1.3 only, attaches CRL-aware certificate verifiers for client and server roles, and explicitly disables early data. The project documentation describes URI SAN identity and leaf-certificate pinning. This review did not execute negative certificate tests at the reviewed SHA and therefore does not independently prove every identity, EKU, pin-rotation or revocation edge case.

### Authorization

`src/authorization.rs` uses a closed capability enum and rejects unsupported protocol versions, duplicate capabilities, missing TCP forwarding capability, mismatched authenticated peer, tunnel, direction, and protocol-v3 Reverse. This is a useful least-capability design. The review did not validate every call site that supplies the authenticated peer identity.

### Connection admission and queue bounds

`src/tunnel.rs` defines bounded session and pending-handshake semaphores, a per-IP pending-handshake cap, stream limits, handshake deadlines and idle timeouts. Reverse ingress waiters acquire a semaphore permit derived from configured `max_streams`; the wait is time-bounded. This contradicts the earlier claim of an obviously unbounded queue, but resource ceilings still need adversarial load tests.

### Noise

The inspected implementation fixes the suite to `Noise_IK_25519_ChaChaPoly_BLAKE2s`, bounds handshake and transport records, pins the expected remote static key and binds a caller-supplied prologue. A full cryptographic review of pattern security, key lifecycle, prologue construction and downgrade boundaries was outside this source pass. Do not promote Noise from Experimental based on this review.

### UDP datagram plane and Reverse

The project README states that the datagram plane is opt-in and Preview, that it has no independent security review, and that UDP in Reverse is not supported. This review does not authorize either feature for Stable or production use. A dedicated datagram threat model and independent implementation review are required before promotion.

### Fleet control plane

`docs/ADR-0045-security-review.md` is explicitly a design review of a proposed Fleet control-plane ADR and states that no code existed for that scope at the time of that review. Its findings must not be represented as vulnerabilities in the current data plane without tracing an implemented code path. They remain design acceptance requirements if/when the relevant Fleet control plane is implemented or enabled.

### Repository controls

The GitHub branch metadata reports `main` as protected with required checks `rust`, `ubuntu-2204-baseline`, and `lab-config`. The current review session did not obtain status entries for the reviewed SHA, so no CI pass is claimed.

## 7. Tests and verification not performed

The following were **not run by this review**:
- `cargo test`, `cargo clippy`, `cargo fmt`, `cargo audit`, `cargo deny`.
- Fuzzing or parser/resource-exhaustion tests.
- Dynamic TLS/mTLS negative tests at this SHA.
- Replay, certificate rotation, CRL propagation and active-session revocation tests.
- Agent API abuse tests on a live host.
- Reverse/UDP adversarial network tests.
- Real two-host LAB install, tunnel integrity, recovery, update/rollback or cleanup.
- Independent verification of release signatures and published artifact contents.

Prior CI/LAB runs mentioned in repository documentation are historical evidence tied to their own commit/run IDs; they are not silently carried forward as proof for this reviewed SHA.

## 8. Required follow-up before S5 closure

1. Run the required CI checks on the reviewed or a later exact SHA and attach run IDs.
2. Execute dynamic negative TLS tests: wrong CA, wrong SAN/peer identity, wrong pin, expired certificate, revoked certificate, stale/malformed CRL, and protocol/capability mismatch.
3. Execute Agent tests: unauthenticated preflight denial, malformed Host rejection, literal-IP-only probe, rate/resource limits, and sanitized error logging.
4. Execute bounded-load tests for pending handshakes, per-IP caps, ingress waiters, queue saturation, session loss and recovery.
5. Conduct a dedicated UDP datagram-plane security review, including replay, spoofing, packet-size/fragmentation, PMTU, amplification, resource quotas, authorization binding and shutdown/rekey behavior.
6. Conduct the separately gated real two-host Reverse acceptance and security tests; keep Preview status until complete.
7. Verify key file ownership/modes and backup custody on both LAB hosts; record the accepted at-rest key protection model.
8. Define and test the CRL revocation propagation SLA, including behavior of already-established sessions.
9. Re-run this review against the exact post-fix SHA and obtain a separate human security reviewer for any claim of independent external sign-off.

## 9. Final verdict

**INCONCLUSIVE — static source review only.**

Within the inspected scope, this review did not establish a Critical or High exploitable vulnerability. It did identify confirmed residual risks around plaintext node-key storage and operator-controlled CRL propagation, plus lower-severity hardening items in the Agent preflight and OpenSSL error path.

This verdict does **not** mean the project is secure, production-ready, or independently penetration-tested. S5 remains OPEN. The UDP datagram plane and Reverse must remain Preview and outside Stable/production claims until their dedicated gates pass. A final PASS requires fresh exact-SHA evidence for the tests above and independent human sign-off.

---

## Appendix A — Exact source anchors

- Agent bearer-token check: `src/agent.rs` around line 910.
- Agent preflight dispatch and peer probe: `src/agent.rs` around lines 1399–1700.
- Peer probe literal-IP check and timeout: `src/agent.rs` around lines 1655–1700.
- Tunnel session and pending-handshake limits: `src/tunnel.rs` around lines 28–37 and 614–615.
- Reverse ingress wait bound: `src/tunnel.rs` around lines 57–66 and 525–540.
- Ingress waiter semaphore: `src/tunnel.rs` around lines 580–620.
- Closed capability set and authorization: `src/authorization.rs` around lines 32–180.
- TLS 1.3, CRL and early-data configuration: `src/tls.rs` around lines 289–380.
- Legacy OpenSSL invocation: `src/tls.rs` around lines 246–275.
- Node key custody and CRL operational model: `docs/SECURITY_GUIDE.md`, Phase 1 offline PKI handling.
- Threat boundaries and explicit limitations: `docs/THREAT_MODEL.md`.
