# S5 status and closure checklist

**Historical status as of 2026-12-01:** S5 was marked OPEN pending reviewer sign-off. **Owner decision 2026-12-07:** reviewer sign-off is no longer an acceptance requirement; technical findings and evidence gaps remain tracked.

Current evidence refresh: [S5_CURRENT_MAIN_EVIDENCE_2026-12-01.md](S5_CURRENT_MAIN_EVIDENCE_2026-12-01.md).

This document is the disposition record for S5. It is not a security review, not an approval and
not a production-readiness claim. It closes no finding and changes no code. The only thing it
settles is where S5 stands and what must happen before it can move.

| | |
|---|---|
| Repository | `zarkmakerburg/BAFT-TUNNEL` |
| `main` at this disposition | `ed9561ac2c7fa787a51ad0ac2fba4d4d69a36601` (current exact SHA; docs-only evidence refresh on top of #595) |
| Exact-SHA CI on `main` | Current SHA `ed9561a`: 22/22 check-runs SUCCESS ([run 46605787375](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46605787375)). This is a docs-only follow-up to code SHA `ea8bd09`; Rust job 512 passed + 8 ignored, plus 6 protocol tests passed. |
| Prepared by | Prior disposition: Codebuff agent; current refresh: ChatGPT AI agent. This is a technical evidence inventory, not a certification. |
| Two-host LAB | Latest read-only inventory run 46481847206 (SHA `ef97e96`) found both hosts reachable but uninstalled, with no CA/cert/CRL; no current-SHA S5 key-custody or revocation run |
| Evidence level | Source/doc reconciliation + exact-current-main hosted CI on `ed9561a` (code tree unchanged from `ea8bd09`). 512 Rust tests and 6 protocol tests passed; 8 tests ignored. Full S5 matrix and two-host S5 LAB remain incomplete |
| S5 status after this document | Historical OPEN disposition; current reviewer gate superseded by owner decision 2026-12-07. Technical findings/evidence gaps remain tracked. |

## 1. Current disposition rule

S5 is a technical security evidence and residual-risk tracking area, not an independent-review gate. The owner decision of 2026-12-07 removes any requirement for an external reviewer, reviewer signature or independent human sign-off. The historical requirements cited in earlier S5 packages and Issue #543 are superseded by [SECURITY_ACCEPTANCE_POLICY.md](SECURITY_ACCEPTANCE_POLICY.md).

A green CI run is not a substitute for relevant negative tests, fuzzing, two-host LAB evidence or explicit owner risk decisions. Missing evidence remains UNKNOWN / NOT VERIFIED. This document does not mark any unrun test as PASS or claim a complete security audit.

## 2. Earlier agent-actionable findings: fixed or explicitly accepted

The findings in the table below were fixed or accepted in the earlier reviewed baseline. Their
commit and test names were verified in the tree at `880effe`; current exact-main CI re-ran the
suite on `ed9561a` (a docs-only follow-up to code SHA `ea8bd09`) with 512 passed, 8 ignored, and
6 protocol tests passed. This table does **not** disposition the newer #594/#595 systemd scan
findings listed immediately below; those remain open candidates.

| Finding | Disposition | Fix / evidence |
|---|---|---|
| Agent HTTP request framing: transfer coding, duplicate or malformed `Content-Length`, missing/ambiguous `Host` | Fixed | PR #433, commit `6c83e4e`; tests `agent::tests::ambiguous_body_framing_is_refused`, `agent::tests::host_is_required_and_unambiguous`; package [S5_EVIDENCE_PACKAGE_6c83e4e.md](S5_EVIDENCE_PACKAGE_6c83e4e.md) |
| Fleet hub framing residual: lenient `Content-Length`, whitespace between header name and colon, head-cap overshoot, duplicate `Host` | Fixed | PR #439, commit `ffbc367`; tests `fleet_hub::tests::content_length_must_be_plain_digits_without_header_whitespace`, `fleet_hub::tests::host_must_appear_exactly_once_without_control_bytes`, `fleet_hub::tests::head_cap_is_enforced_at_the_boundary_without_overshoot` |
| Whitespace between a header field name and the colon (S5-AUD-01) | Fixed | PR #446, commit `4de83dd`; plus a `read_request` fuzz target and seed corpus |
| Instance isolation (shared account; group + exact systemd cgroup; PID-based cgroup read) | Accepted by design | [SECURITY_AUDIT_INSTANCE_ISOLATION_ADDENDUM.md](SECURITY_AUDIT_INSTANCE_ISOLATION_ADDENDUM.md) S5-D1/D2 |
| Whole-`main` audit Info items (manage-group invariant, unauthenticated health/assets, TLS reload metadata, live sessions after a CRL change) | Accepted / documented, no Critical or High finding | [SECURITY_AUDIT_WHOLE_MAIN_2026-11-24.md](SECURITY_AUDIT_WHOLE_MAIN_2026-11-24.md) §5 |
| Earlier P0/P1 assessment SA-01..SA-10 | Fixed or accepted as recorded | [SECURITY_ASSESSMENT.md](SECURITY_ASSESSMENT.md) |

No Critical or High finding is open from the earlier reviews. This statement is limited to their reviewed source and does not certify the current code SHA. Current-main #594/#595 systemd policy scanning has candidate policy-ownership, precedence, enumeration, and non-UTF-8 filename findings described in the evidence refresh. It also omits higher-priority `system.control`, transient and generator roots listed by systemd v249's system-unit search path. PR #596 is not merged and is not a fix on `main`; PR #602 stages the expanded shared resolver and tests but remains unverified by exact-head CI. The prior whole-main source audit was partial, not a full audit; its explicit scope exclusions are listed in the current evidence refresh.

A separate **PKI workflow-recovery residual** is also recorded in the evidence refresh: the root helper can replay a durable receipt for the same request ID and identical digest, but the React wizard creates a new ID on each attempt and the Agent has no standalone receipt lookup route. The PKI helper's 65 s timeout maps to its own 503; the generic 80 s route-timeout message about reading a receipt is not the normal PKI timeout path. This is an observability/recovery gap, not evidence of private-key export or a privilege-boundary bypass; it should be explicitly dispositioned by the reviewer.

## 3. What remains, and who must do it

| # | Item | Owner | Why an agent cannot finish it |
|---|---|---|---|
| 1 | **Owner disposition of residual risks**: record which technical gaps need tests and which risks are accepted | Owner | These are product and risk-acceptance decisions, not code-only fixes |
| 2 | Complete dynamic evidence on the final reviewed SHA: negative TLS/mTLS, Agent abuse, bounded-load/queue tests and fuzz | Can be agent work if separately scoped | Exact-current-main CI (`ed9561a`) covers substantial TLS/mTLS, PKI, Agent loopback and queue cases. PR #599 adds connection saturation/recovery and nginx differential coverage (head `6c8546b`, 9/16 checks SUCCESS, three in progress, four queued); PR #600 adds stale-CRL replay coverage (head `15c1a5b`, 14/14 exact-head checks SUCCESS, unmerged); PR #602 carries the shared systemd resolver fix and regression tests (head `08d0d33`, 0/15 completed, queued). None is current-main evidence until merged and re-run on the resulting SHA. Current-main fuzz is still missing. See the evidence refresh |
| 3 | LAB evidence (owner-authorized): key ownership/modes and backup handling on both hosts; CRL propagation and active-session behaviour after revocation | Owner authorization + agent execution | Latest inventory found both hosts bare; a new install/revocation run is required and remains separately gated |
| 4 | UDP datagram-plane technical acceptance | Owner authorization + engineering | Fuzz, loopback, benchmark and applicable two-host evidence remain separate technical gates; no reviewer signature is required ([ADR-0046](ADR-0046-udp-datagram-carrier-design.md)) |
| 5 | Reverse two-host acceptance and security tests | Owner authorization | Reverse stays Preview until its own acceptance is recorded ([REVERSE_ACCEPTANCE.md](REVERSE_ACCEPTANCE.md)) |
| 6 | **Owner decisions**: node-key custody model (plaintext PEM accepted with controls, or a key store/HSM); CRL propagation SLA and active-session policy; preflight probe target scope; OpenSSL stderr minimisation | Owner | These are product/risk-acceptance decisions, not code-only fixes |

The assessments that raised items 6 are recorded in
[SECURITY_GUIDE.md](SECURITY_GUIDE.md) and the review inputs below. They remain residual risks
until an owner decision or fix is recorded.

## 4. Disposition of PR #576

PR #576 (`docs(security): add S5 independent source review`, head `1890d3e`, base `9f522c0`) was
**closed as superseded** on 2026-12-01. Reasons, in order:

1. It is an **AI-assisted static review**, explicitly "not an external human security
   certification"; its own verdict is **INCONCLUSIVE — static review only; security acceptance
   remains open**.
2. It reviewed `9f522c0`, which is not current `main` (`880effe` at closure); merging a review of a
   stale SHA as if it were current would be misleading.
3. Every actionable point it raises is already tracked: plaintext node-key custody and
   operator-controlled CRL propagation are the existing residual risks in
   [SECURITY_GUIDE.md](SECURITY_GUIDE.md); the Agent preflight probe is the accepted
   token-holder capability (SA-07); the OpenSSL stderr item is a hardening opportunity under item
   6 above.
4. Its re-evaluation of five preliminary claims is useful and is preserved in the PR: the alleged
   unbounded Reverse ingress queue, Noise-IK forward secrecy, "UDP authorization means UDP is
   absent", unauthenticated preflight SSRF and OpenSSL command injection were **not substantiated
   as filed**. None becomes a finding on the strength of the pattern name or inference alone.

The PR remains readable at <https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/576>. Closing it did
not discard code or a finding; it removed a stale draft that could not close S5.

## 5. Closure checklist

S5 technical work may be reported complete only when every applicable box has linked evidence:

- [ ] The exact candidate SHA is recorded and all claimed test results are from that SHA (not an ancestor).
- [ ] All Critical/High findings are fixed; every Medium/Low/Info item is fixed or explicitly
      accepted by the owner with a written rationale.
- [ ] Complete dynamic negative-test matrix on the final reviewed SHA. Exact-current-main CI has partial dynamic coverage (TLS/mTLS, Agent API and queue cases); Agent 16-connection saturation, nginx differential, and current-SHA fuzz remain outstanding until PR #599 and fuzz evidence complete. Systemd resolver regression tests in PR #602 are also pending. See [current-main evidence](S5_CURRENT_MAIN_EVIDENCE_2026-12-01.md).
- [ ] The owner has recorded the node-key custody decision and the CRL propagation/active-session
      decision.
- [ ] LAB evidence for key custody and revocation is recorded, or the absence is explicitly
      accepted with its risk.
- [ ] UDP and Reverse keep their separate gates; neither is silently folded into S5.
- [ ] Issue #2 carries the owner disposition, exact SHA, date, technical findings and evidence
      links. No reviewer statement is required.

## 6. What this document does not claim

- It does not claim a complete independent audit occurred or that any unrun test passed.
- It does not claim the product is secure or production-ready.
- It does not claim the full dynamic S5 matrix or current-SHA two-host S5 acceptance was performed. Some exact-SHA hosted CI integration tests did execute; their scope and limits are recorded in [current-main evidence](S5_CURRENT_MAIN_EVIDENCE_2026-12-01.md).
- It does not promote Reverse, the UDP datagram plane or the BAFT engine out of Preview.
- It does not change code, configuration, certificates, CRLs, workflows or hosts.

**Current answer to "is S5 settled?":** technical remediation and evidence work remains **partly open**: current-main systemd scan candidates, dynamic test coverage and two-host LAB evidence must be verified or explicitly dispositioned by the owner. Missing independent reviewer sign-off is not a blocker. S5 technical status must not be reported PASS until applicable items are actually completed or accepted.

---

## Addendum 2026-12-05 — #602 merged (fail-closed systemd resolver)

- PR #602 (fix(policy): share fail-closed systemd unit resolver) was marked ready for review
  and squash-merged into `main` on 2026-12-05.
- New main SHA: `4369b0d410082cab85fbb19b73ffd0d04548591e`.
- Merged change set: adds `src/systemd_units.rs` (shared resolver), wires `src/tunnel_helper.rs`
  and `src/policy_status.rs` to it, expands `SYSTEMD_UNIT_ROOTS` to the full systemd v249
  search path, propagates directory-open and iterator errors (fail-closed), preserves raw
  non-UTF-8 filenames, scopes external scans to Enable/Disable (Select/Reset bypass), and
  adds regression + integration tests.
- Exact-SHA CI on `4369b0d`: 12/12 check-runs SUCCESS, including required `rust`,
  `ubuntu-2204-baseline`, `lab-config`. Local pre-merge verification: 692 unit tests + 6
  protocol tests passed on the merged tree.
- This satisfies the S5 fail-closed systemd resolver technical criterion (source + tests +
  exact-SHA CI). It does NOT close all S5 technical work: owner risk decisions,
  two-host LAB evidence, dynamic matrix (saturation/nginx/fuzz), and UDP/Reverse separate
  technical gates remain to be completed or dispositioned. No reviewer statement is required.

Evidence: PR https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/602,
merge commit `4369b0d410082cab85fbb19b73ffd0d04548591e`.


---

## Addendum 2026-12-05 — #656 merged (PKI helper OpenSSL stdout/stderr redaction)

- PR #656 (fix(pki): redact OpenSSL stdout/stderr from helper errors) was squash-merged
  into `main` on 2026-12-05.
- New main SHA: `21f0ad1924a6da01cbfad47abe3da0dbd772f5d6`.
- Merged change set: `src/pki_helper.rs::run_openssl` no longer includes OpenSSL
  stdout/stderr in its error message, preventing diagnostic/path details from reaching
  callers of the PKI helper. Regression test
  `pki_helper::tests::openssl_failure_does_not_leak_stderr_or_stdout` verifies the
  failure message is status-only and does not leak command output.
- Exact-SHA CI on `21f0ad1`: 12/12 check-runs SUCCESS, including required `rust`,
  `ubuntu-2204-baseline`, `lab-config`. Local verification: targeted test passed;
  `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings` clean.
- This satisfies the S5 "OpenSSL stderr minimisation" hardening item (Low/Info, item 6
  in section 3). It does NOT close all S5 technical work: owner risk
  decisions, two-host LAB evidence, dynamic matrix (saturation/nginx/fuzz), and UDP/Reverse
  technical gates remain outstanding. No reviewer statement is required.
