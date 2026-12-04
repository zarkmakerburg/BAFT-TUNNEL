# S5 status and closure checklist

**Status as of 2026-12-01: OPEN — no independent human sign-off is recorded.**

Current evidence refresh: [S5_CURRENT_MAIN_EVIDENCE_2026-12-01.md](S5_CURRENT_MAIN_EVIDENCE_2026-12-01.md).

> **2026-12-04 — composed v0.6.0 release-candidate tree (added by the compose verification).**
> The verification branch `verify/rc-plus-598` composes #600, #599, #597, #602 and this refresh on
> `release/v0.6.0-rc` `7700936`, on top of `verify/rc-plus-602` `635c730`. Its code paths are
> byte-identical to `635c730` (`git diff` outside `docs/` is empty). On that tree: Rust
> **692 passed / 0 failed / 8 ignored** (`cargo test --locked --bin baft-tunnel`, pinned 1.88.0),
> `fmt` clean, `clippy -D warnings` clean for default and `--features udp-carrier`, release build ok,
> the seven shell harnesses pass, the panel builds with **93 passed / 0 failed** and `check:dist` ok,
> and exact-head CI is **2/2** (`package-and-verify`, `lab-config`). That is local plus hosted-CI
> evidence for an unmerged composed branch: it is **not** a review of `main`, **not** two-host LAB
> evidence, and it does not move S5. `main` remains `cdf6667`. Every figure in the table below is the
> **2026-12-01** disposition for `ed9561a` and stays scoped to that date.

This document is the disposition record for S5. It is not a security review, not an approval and
not a production-readiness claim. It closes no finding and changes no code. The only thing it
settles is where S5 stands and what must happen before it can move.

| | |
|---|---|
| Repository | `zarkmakerburg/BAFT-TUNNEL` |
| `main` at this disposition | `ed9561ac2c7fa787a51ad0ac2fba4d4d69a36601` (the exact SHA on 2026-12-01; docs-only evidence refresh on top of #595) |
| Exact-SHA CI on `main` | The 2026-12-01 SHA `ed9561a`: 22/22 check-runs SUCCESS ([run 46605787375](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46605787375)). This is a docs-only follow-up to code SHA `ea8bd09`; Rust job 512 passed + 8 ignored, plus 6 protocol tests passed. |
| Prepared by | Prior disposition: Codebuff agent; current refresh: ChatGPT AI agent. Neither is an independent human reviewer. |
| Two-host LAB | Latest read-only inventory run 46481847206 (SHA `ef97e96`) found both hosts reachable but uninstalled, with no CA/cert/CRL; no current-SHA S5 key-custody or revocation run |
| Evidence level | Source/doc reconciliation + the 2026-12-01 exact-SHA hosted CI on `ed9561a` (code tree unchanged from `ea8bd09`). 512 Rust tests and 6 protocol tests passed; 8 tests ignored. Full S5 matrix and two-host S5 LAB remain incomplete |
| S5 status after this document | **OPEN** |

## 1. Why S5 cannot be closed here

S5 is the project's independent security-review gate. The repository's own rules make the closing
act human-only:

- [S5_EVIDENCE_PACKAGE_6c83e4e.md](S5_EVIDENCE_PACKAGE_6c83e4e.md) §1 and §7: only a reviewer
  outside the authors and implementers may sign off; an agent must not fill the form in.
- [Issue #543](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/543) M5: the agent may prepare
  materials and remediate findings but cannot self-approve, invent a reviewer or declare
  Production readiness; S5 stays OPEN until evidence is recorded.
- [DEVELOPMENT_PRIORITY_PLAN.md](DEVELOPMENT_PRIORITY_PLAN.md): a real, independent reviewer and a
  signed report are the completion criterion.

An earlier owner waiver for independent review at **Phase 1 acceptance** is scoped to that milestone; it does not waive the separate Issue #543 M5 S5 human-review/sign-off requirement.

A green CI run is not a security review. This disposition therefore does not mark S5 complete.

## 2. Earlier agent-actionable findings: fixed or explicitly accepted

The findings in the table below were fixed or accepted in the earlier reviewed baseline. Their
commit and test names were verified in the tree at `880effe`; the 2026-12-01 exact-SHA CI re-ran the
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

No Critical or High finding is open from the earlier reviews. This statement is limited to their reviewed source and does not certify the current code SHA. Current-main #594/#595 systemd policy scanning has candidate policy-ownership, precedence, enumeration, and non-UTF-8 filename findings described in the evidence refresh. It also omits higher-priority `system.control`, transient and generator roots listed by systemd v249's system-unit search path. PR #596 is not merged and is not a fix on `main`; PR #602 stages the expanded shared resolver and tests, is unmerged, and is composed on the v0.6.0 RC verification branch with green exact-head CI there (local plus hosted-CI evidence for that branch, not a review of `main`). The prior whole-main source audit was partial, not a full audit; its explicit scope exclusions are listed in the current evidence refresh.

A separate **PKI workflow-recovery residual** is also recorded in the evidence refresh: the root helper can replay a durable receipt for the same request ID and identical digest, but the React wizard creates a new ID on each attempt and the Agent has no standalone receipt lookup route. The PKI helper's 65 s timeout maps to its own 503; the generic 80 s route-timeout message about reading a receipt is not the normal PKI timeout path. This is an observability/recovery gap, not evidence of private-key export or a privilege-boundary bypass; it should be explicitly dispositioned by the reviewer.

## 3. What remains, and who must do it

| # | Item | Owner | Why an agent cannot finish it |
|---|---|---|---|
| 1 | **Independent human reviewer**: named person, independence statement, reviewed SHA, scope, date, signed result | Owner | The rules require someone outside the authors/implementers; an agent cannot be that person or invent one |
| 2 | Complete dynamic evidence on the final reviewed SHA: negative TLS/mTLS, Agent abuse, bounded-load/queue tests and fuzz | Can be agent work if separately scoped | The 2026-12-01 exact-SHA CI (`ed9561a`) covers substantial TLS/mTLS, PKI, Agent loopback and queue cases. PR #599 adds connection saturation/recovery and nginx differential coverage (head `9e461ed`, composed on the v0.6.0 RC verification branch, exact-head CI 2/2 there); PR #600 adds stale-CRL replay coverage (head `15c1a5b`, 14/14 exact-head checks SUCCESS, unmerged); PR #602 carries the shared systemd resolver fix and regression tests (head `5f38954`, composed on the same branch, exact-head CI 2/2 there; its systemd-249 shell check is CI-only). None is current-main evidence until merged and re-run on the resulting SHA, and as of 2026-12-04 none is merged. Current-main fuzz is still missing. See the evidence refresh |
| 3 | LAB evidence (owner-authorized): key ownership/modes and backup handling on both hosts; CRL propagation and active-session behaviour after revocation | Owner authorization + agent execution | Latest inventory found both hosts bare; a new install/revocation run is required and remains separately gated |
| 4 | Dedicated UDP datagram-plane security review | Owner / independent reviewer | Separate Preview gate; the plane has no independent review ([UDP_CARRIER_SECURITY_REVIEW_PACKAGE.md](UDP_CARRIER_SECURITY_REVIEW_PACKAGE.md)) |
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

S5 may move to CLOSED only when every box has linked evidence:

- [ ] A reviewer outside the authors and implementers is named, with the independence basis stated.
- [ ] The exact reviewed SHA is recorded, and it is the final post-fix SHA (not an ancestor).
- [ ] All Critical/High findings are fixed; every Medium/Low/Info item is fixed or explicitly
      accepted by the owner with a written rationale.
- [ ] Complete dynamic negative-test matrix on the final reviewed SHA. Exact-current-main CI has partial dynamic coverage (TLS/mTLS, Agent API and queue cases); Agent 16-connection saturation, nginx differential, and current-SHA fuzz remain outstanding until PR #599 and fuzz evidence complete. Systemd resolver regression tests in PR #602 are also pending. See [current-main evidence](S5_CURRENT_MAIN_EVIDENCE_2026-12-01.md).
- [ ] The owner has recorded the node-key custody decision and the CRL propagation/active-session
      decision.
- [ ] LAB evidence for key custody and revocation is recorded, or the absence is explicitly
      accepted with its risk.
- [ ] UDP and Reverse keep their separate gates; neither is silently folded into S5.
- [ ] The signed reviewer statement is appended to the S5 record (the form in
      [S5_EVIDENCE_PACKAGE_6c83e4e.md](S5_EVIDENCE_PACKAGE_6c83e4e.md) §7 or a successor).
- [ ] Issue #2 and Issue #543 carry the closure entry with the reviewer, SHA, date and evidence
      links.

## 6. What this document does not claim

- It does not claim S5 is closed, passed or independently reviewed.
- It does not claim the product is secure or production-ready.
- It does not claim the full dynamic S5 matrix or current-SHA two-host S5 acceptance was performed. Some exact-SHA hosted CI integration tests did execute; their scope and limits are recorded in [current-main evidence](S5_CURRENT_MAIN_EVIDENCE_2026-12-01.md).
- It does not promote Reverse, the UDP datagram plane or the BAFT engine out of Preview.
- It does not change code, configuration, certificates, CRLs, workflows or hosts.

**Current answer to "is S5 settled?":** agent-side remediation and evidence work is **not yet settled**: current-main #594/#595 systemd scan candidates remain open, dynamic test PRs are pending, and owner/LAB/reviewer gates remain open. S5 stays **OPEN** until all technical items are dispositioned and an independent human reviewer signs off on the final SHA.
