# S5 current-main evidence refresh — 2026-12-01

> **Superseded acceptance rule (owner decision 2026-12-07):** This is a historical evidence inventory. Independent reviewer sign-off is no longer required to close S5 or accept a release. The evidence gaps and technical risks below remain relevant until tested or dispositioned by the owner under [SECURITY_ACCEPTANCE_POLICY.md](SECURITY_ACCEPTANCE_POLICY.md).

## Status

**Historical status at the time of this inventory:** S5 was marked OPEN / NOT SIGNED OFF. This document updates the evidence inventory for the then-current `main` SHA. It is not a complete security audit or production-readiness claim. The missing reviewer sign-off is not a current gate.

## Baseline and exact-SHA CI

- Repository: `zarkmakerburg/BAFT-TUNNEL`
- Reviewed baseline: `main` = `ed9561ac2c7fa787a51ad0ac2fba4d4d69a36601`. This is a docs-only evidence commit on top of code SHA `ea8bd09c1fa105355b494a716c5fc9f9eca1baf2`; no production source changed between those two commits.
- Exact-main workflow: [phase1-rust run 46605787375](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46605787375), push event on the exact `ed9561` SHA.
- Observed exact-main check-runs: **22/22 completed SUCCESS** on the current `main` SHA.
- Rust job: [142498098745](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46605787375/job/142498098745). Steps included dependency audit/license checks, formatting, `cargo test --locked --all-targets`, Clippy, release build, installer/credential/rollback checks, and systemd/PKI integration scripts.
- Test totals in the exact-SHA job log: **512 passed, 0 failed, 8 ignored**, plus **6 protocol tests passed, 0 failed**.
- The eight ignored tests were: Agent nginx differential (requires a real nginx binary), GeoIP real-file, five policy-baseline measurement experiments, and live CheckHost TLS. Ignored tests are not PASS evidence.
- Ubuntu 22.04 / systemd 249 job: [142498098847](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46605787375/job/142498098847) SUCCESS. It exercised real systemd 249 on the GitHub-hosted runner, including control-directory migration, baseline service lifecycle, Agent lifecycle, panel pairing, and Pebble ACME validation/rollback. This is hosted-runner evidence, not the registered Iran/abroad two-host LAB.

## Static source-review scope

The previous `SECURITY_AUDIT_WHOLE_MAIN_2026-11-24.md` explicitly labels itself a **partial** audit, not a full source audit. Its §7 says these areas were not reviewed to audit depth: `src/tunnel.rs`, `src/handshake.rs`, `src/pki_helper.rs`, `src/setup.rs`, `src/pair_*.rs`, `src/fleet_*.rs`, `src/baft_engine.rs`, installer/update/backup/restore scripts, `panel/`, `panel-react/`, `lab/`, `fuzz/`, and the release workflow. The current continuation reviewed only the S5-relevant test/source paths described in this evidence file; it has not completed a whole-repository security audit.

The original `S5_EVIDENCE_PACKAGE_6c83e4e.md` is scoped to the `6c83e4e` Agent parser change and its fleet-listener residual, not the current whole repository. PR #576 was an AI-assisted static review of stale SHA `9f522c0`, with verdict INCONCLUSIVE; it is not independent human review and does not cover current `main`.

The owner must decide whether the listed gaps require further tests or may be accepted as documented residual risks. Do not describe the previous audit or this continuation as a complete whole-main security audit.

## Dynamic evidence present on this SHA

The following tests were actually executed by the exact-SHA hosted CI job. These are local/in-process or loopback integration tests; they are not a substitute for the two-host LAB where real-host evidence is required.

### TLS 1.3 / mTLS / PKI

- `tls::tests::tls13_enforces_mtls_pins_identity_and_certificate_validity` passed. It creates test CA, leaf certificates and CRLs and performs TLS handshakes over Tokio duplex streams.
- Source assertions cover wrong peer fingerprints/pins, untrusted client and server CAs, expired client and server certificates, expired CRLs in both client and server roles, missing/malformed CRLs, a CRL from the wrong issuer, CRL reload on a subsequent connection, and fail-closed authentication.
- Handshake identity tests passed: `certificate_uri_san_must_match_enrolled_node_identity`, `certificate_without_node_uri_san_is_rejected`, and `certificate_with_multiple_node_uri_sans_is_rejected`.
- Revocation path tests passed, including `tunnel::tests::revoked_service_node_certificate_is_refused_end_to_end` and the Doctor's revoked-leaf checks. These use test PKI and local test networking, not the two registered hosts.

### PKI receipt recovery — operational residual

- The root PKI helper stores durable per-instance receipts keyed by `request_id` and request digest. Re-submitting the **same** request ID and identical payload replays the stored receipt; reusing that ID with different content is refused.
- `SystemPkiClient` waits up to 65 s. If that wait expires, `pki_csr_action` returns its PKI-specific 503 (`root PKI helper failed`). The generic Agent 80 s handler timeout has a different 503 message that advises reading an operation receipt; it is not the normal PKI helper-timeout path.
- The Agent exposes no separate receipt lookup route, and the React wizard generates a fresh request ID for each attempt. Thus the UI does not currently use the helper's same-ID idempotent replay after an ambiguous timeout/disconnect.
- This is a **workflow recovery/observability residual**, not evidence of private-key export, installed-key loss or a privilege-boundary bypass. Recommended follow-up: retain the same request ID and identical payload for retries, or expose a narrowly scoped authenticated receipt lookup bound to the Agent instance. This item is not a current-main security exploit and should be dispositioned explicitly in the reviewer handoff.

### Agent HTTP abuse / framing

The Agent tests use a real loopback TCP listener running `serve()`, not only a pure parser helper. Passed tests include:

- `host_is_required_and_unambiguous`
- `ambiguous_body_framing_is_refused`
- `malformed_field_lines_are_refused`
- `malformed_field_line_closes_a_long_lived_connection`
- `trailing_bytes_are_never_parsed_as_a_second_request`
- `a_trickling_client_is_dropped_within_one_io_timeout`

The nginx differential test `nginx_differential_on_a_whitespace_te_header` was **ignored** in this Rust job because a real nginx binary was not provided to that test. The separate Ubuntu 22.04 job installed nginx for panel HTTPS tests; that does not establish that the differential Agent parser test ran.

### Queue and resource bounds

- Direct queue wait/recovery tests passed, including `a_connection_queued_behind_a_lost_session_is_closed_not_left_waiting`, `a_queued_direct_connection_is_closed_once_the_wait_bound_passes`, and `a_queued_direct_connection_is_served_when_a_session_attaches_in_time`.
- The Agent has `MAX_CONNECTIONS = 16` and rejects excess accepts when no semaphore permit is available. No explicit saturation test for the 16-connection Agent limit was found in the current test suite. Therefore bounded queue behavior is partially covered; a concurrent load/saturation test remains outstanding.

### Systemd key custody and CRL activation

- The exact-SHA Rust job also ran `scripts/pki/test-systemd-credential-runtime.sh` on systemd 255. It reported `BAFT_SYSTEMD_CREDENTIAL_RUNTIME=PASS`: encrypted credential delivery, service-scoped read-only credential mode 0400/0440, runtime TLS-key parsing, restart redelivery, and fail-closed behavior outside service context.
- **Important limit:** the same log warns: `/var/lib/systemd/credential.secret` is not located on encrypted media, “using anyway.” Therefore the test proves systemd credential delivery and service scoping, not encryption-at-rest of the host's credential-encryption key. The registered LAB hosts' disk-encryption state has not been inspected.
- The exact-SHA job also ran `scripts/pki/test-crl-activation-systemd.sh` on systemd 255 and reported `BAFT_CRL_SYSTEMD_ACTIVATION=PASS`: successful restart, one-shot restart failure, atomic rollback/service recovery, root-only lock/backup, and `--no-restart` activation. This is a single-host disposable systemd test, not two-host CRL distribution.
- That script did not yet test a lower-number, still-valid CRL replay. Draft PR #600 adds that test and is awaiting exact-head CI; it is not part of the reviewed code SHA.

## Fuzz evidence

The latest observed `fuzz-smoke` scheduled run before this refresh was [46458759324](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46458759324) on SHA `c8611e08453f50ec9be3319e578ea3dd86a2065e`, not the current `ea8bd09` SHA. It is historical context only and does not count as exact-SHA fuzz evidence for this review. No current-SHA fuzz run was found in the main check set.

## Two-host LAB state

The latest verified read-only inventory is [run 46481847206](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46481847206), workflow-dispatch on SHA `ef97e967cb272518663627261149784546c09f4a`, completed 2026-11-30 18:13 UTC. Its inventory job reported:

```
LAB_INVENTORY side=iran units=none installed=no agent_user=no conf=none ca_cert_end=absent node_cert_end=absent crl=absent crl_lastupdate=- crl_nextupdate=- crl_number=-
LAB_INVENTORY side=abroad units=none installed=no agent_user=no conf=none ca_cert_end=absent node_cert_end=absent crl=absent crl_lastupdate=- crl_nextupdate=- crl_number=-
LAB_INVENTORY_VERDICT both_hosts=reachable
```

Read literally: both hosts were reachable, but the pair was uninstalled and no CA, node certificate or CRL existed on either host at that time. There was therefore no existing LAB CRL to renew. The earlier install/Doctor/uninstall sequence in `docs/PHASE0_TWO_HOST_LAB.md` proves that the documented workflow could install and remove a pinned test pair; it does not provide current-SHA S5 key-custody or revocation evidence.

No current two-host S5 test of key ownership/modes/backup handling, CRL propagation, or active-session behavior after revocation is recorded. A new install and revocation run would change the registered LAB hosts and remains a separately gated operation.

## New current-main review items — #594/#595 systemd policy scan

The current-main delta after the previous S5 disposition includes PR #594 (systemd unit/drop-in resolution in `src/tunnel_helper.rs`) and PR #595 (the matching read-only status scan in `src/policy_status.rs`).

Two source-level behaviors need correction and exact-SHA regression evidence:

1. **Cross-root same-name precedence can hide an effective operator switch.** Both current-main scans iterate instance drop-ins across all roots before template drop-ins, and de-duplicate by filename. systemd.unit(5) specifies that an instantiated unit reads instance drop-ins followed by template drop-ins, while higher-priority roots (`/etc`, then `/run`, then `/usr/lib`) take precedence for same-named files; different names are merged lexicographically. With `/etc/systemd/system/baft-tunnel@.service.d/20-shared.conf` and `/usr/lib/systemd/system/baft-tunnel@edge.service.d/20-shared.conf`, the current instance-outer scan can mark the lower-priority vendor filename as seen first and skip the higher-priority `/etc` template file. If the higher-priority template file sets the switch and the lower vendor instance file does not, the helper can miss the effective switch and write its managed override. The inverse content arrangement can cause a false refusal. This is a **candidate Medium policy-ownership finding**, source-confirmed but not yet dynamically reproduced. Reference: [systemd 249 unit precedence](https://www.freedesktop.org/software/systemd/man/249/systemd.unit.html).

2. **Enumeration failures are not fail-closed on current main.** `src/tunnel_helper.rs::switch_in_drop_ins` skips a failed `read_dir` and uses `entries.flatten()`; `src/policy_status.rs` also uses `entries.flatten()`. A directory-open error can be treated as absence by the write helper, and an individual iterator error can be silently dropped by either scan. The status path may therefore omit a source without marking the scan unknown. These are **source-level findings**, not reproduced runtime exploits. The existing unreadable-file test does not cover directory-open or iterator errors.

PR #596 proposes a shared resolver with root-outer precedence and propagates both `read_dir` and iterator errors, but it is OPEN / unmerged and is not part of current `main`. Its unconditional pre-dispatch scan also makes Select/Reset fail when unrelated systemd enumeration fails; those profile-only actions should not require switch discovery. PR #596 has no direct regression test for directory/iterator errors. Do not count it as a main fix until an updated PR passes exact-head CI and is reviewed on the resulting SHA.

4. **The resolver omits higher-priority systemd search-path roots.** Current `SYSTEMD_UNIT_ROOTS` begins at `/etc/systemd/system`, but systemd v249's documented system-unit path begins with `/etc/systemd/system.control`, `/run/systemd/system.control`, `/run/systemd/transient` and `/run/systemd/generator.early`, then persistent and vendor roots, with `/run/systemd/generator.late` at the end. A drop-in in one of these omitted roots can be effective in systemd while invisible to the helper/status scan. This is a **candidate Medium policy-ownership/status-integrity issue**, source-confirmed by the v249 manual but not dynamically reproduced. The active resolver branch now includes these roots and adds a disposable `systemd.control` precedence test. Reference: [systemd v249 system-unit search path](https://www.freedesktop.org/software/systemd/man/249/systemd.unit.html).

3. **Non-UTF-8 `.conf` names are silently skipped.** Both current main and PR #596 convert a drop-in `file_name()` to UTF-8 with `to_str()` and continue when conversion fails. systemd v249's `src/basic/conf-files.c` filters by raw `dirent.d_name` suffix bytes (`endswith(de->d_name, suffix)`) and de-duplicates raw names; it does not require UTF-8. Therefore a valid Linux filename with arbitrary bytes followed by `.conf` can be loaded by systemd but omitted by the helper/status resolver. This is a **candidate Low/Medium input-coverage and policy-ownership issue**, source-confirmed but not dynamically reproduced. Reference: [systemd v249 conf-files.c](https://raw.githubusercontent.com/systemd/systemd/v249/src/basic/conf-files.c). The S5 regression branch now includes a raw-byte filename test.

## Pending S5 PRs (not counted as evidence yet)

- [PR #596](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/596), head `ced69c48b520cc81bacf26310cba23ec053cb980`: shared systemd resolver reference patch, 17/17 checks SUCCESS. It is based on `ea8bd09`, not current `main`; it remains open/unmerged, lacks direct error-path tests, and still scans unconditionally before Select/Reset.
- [PR #598](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/598), head `e88f3e78c79aa92b7e77f4adbfdf70598b3a3c23`: Draft S5 status/evidence refresh and closure plan; 0/13 checks completed at this poll. Docs only.
- [PR #599](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/599), head `6c8546bdbef5c5d781d129e8f9943c8d2501772a`: Agent 16-connection saturation, bounded permit-recovery retry, and real-nginx HTTP framing differential. At this poll 6/16 checks SUCCESS, two in progress and eight queued. No saturation/nginx/fuzz PASS is claimed until the exact head completes.
- [PR #600](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/600), head `15c1a5b0b6effcb4ba14858e4b6879da5c0a3835`: valid-but-stale CRL-number replay test in the disposable systemd activation script; **14/14 checks SUCCESS**. The exact-head Ubuntu 24.04/systemd 255 job emitted `BAFT_CRL_SYSTEMD_ACTIVATION=PASS`, including stale replay refusal and unchanged live CRL fingerprint/service PID. The script requires systemd 250+, so it is intentionally not run on the Ubuntu 22.04/systemd 249 baseline. It remains open/unmerged and is not current-main evidence.
- [PR #602](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/602), head `08d0d33dfa4739456192a33d13ef50482e6955f2`: shared fail-closed resolver and regression tests. The initial test-only head `ffe786a` produced the expected RED (three failures: ENOTDIR, cross-root collision, non-UTF-8 filename). The current branch adds `src/systemd_units.rs`, wires helper and status to it, includes system.control/transient/generator roots, propagates directory and iterator errors, scopes scans to Enable/Disable, and adds actual systemd 249 integration checks. Exact-head CI is 0/15 completed and queued; no GREEN result is claimed. Open/unmerged, not current-main evidence.
- All listed PRs are open/unmerged. PR-head CI is not evidence on current `main` and none is a fix on current `main` until merged and reviewed on the resulting exact SHA.

## Remaining S5 gates

1. **Owner disposition:** decide which remaining technical gaps require new tests and which residual risks are accepted; no independent reviewer or signature is required.
2. **Complete dynamic matrix:** exact-SHA hosted CI covers substantial TLS/mTLS, PKI, Agent loopback HTTP and queue behavior, but Agent 16-connection saturation and current-SHA fuzz are missing. Any additional test must run against the final reviewed SHA.
3. **Two-host S5 LAB:** key custody/permissions/backup handling and CRL propagation/active-session revocation remain untested on the registered pair. The last inventory showed both hosts bare.
4. **Owner risk decisions remain open:**
   - Node-key custody: the guide documents an unencrypted node PEM plus systemd encrypted-credential delivery and strict service permissions. CI's credential test warns that the host's `/var/lib/systemd/credential.secret` is not on encrypted media; the actual LAB disk-encryption state is unknown. Decide whether this baseline is accepted or encrypted storage/HSM is required.
   - CRL propagation SLA and active-session policy: `apply-crl.sh` defaults to restarting the service (cutting existing sessions); `--no-restart` leaves the process/session alive while new connections use the new CRL. The prior security assessment calls this Info/accepted-by-design, but final owner confirmation is still required.
   - Agent preflight probe target scope: `probe_peer` makes one no-payload TCP connect to any literal IP and selected tunnel port; prior `SECURITY_ASSESSMENT.md` marks the token-holder/admin scope as SA-07 accepted. Reconfirm that acceptance for the final threat model.
   - OpenSSL stderr minimisation: `pki_helper::run_openssl` includes full stderr and stdout in returned errors; decide whether this diagnostic detail is acceptable or should be redacted.
5. **Separate technical gates:** UDP datagram-plane tests/benchmark and Reverse acceptance remain separate; neither is closed by this evidence refresh. Reviewer sign-off is not a gate.
6. **Documentation and final SHA:** this refresh is based on `ea8bd09`. Any later merge/fix changes the final SHA and requires the relevant checks and reviewer scope to be refreshed.

## Owner decision recommendations (NOT accepted on the owner's behalf)

The following are technical recommendations to make the remaining decisions concrete. They do not record owner acceptance; each remains PENDING until the owner confirms or changes it.

| Decision | Source facts verified | Recommended disposition |
|---|---|---|
| Node-key custody | The Security Guide documents unencrypted node PEM at rest with root:service-group ownership and mode 0640; systemd credential delivery narrows runtime access. The systemd 255 test warns that `/var/lib/systemd/credential.secret` is not on encrypted media; the registered LAB hosts' disk-encryption and backup state are unknown. | Do not describe this as encrypted-at-rest custody. Accept only as a documented Preview/LAB baseline with explicit residual risk; require verified encrypted disks/backups or a stronger custody mechanism before Production. Owner must choose. |
| CRL propagation and active sessions | `apply-crl.sh apply` defaults to restarting the selected service and rolls back on failed activation. `--no-restart` leaves existing sessions alive; new connections/reconnects use the updated CRL. Distribution to both peers remains operator-controlled with no distributed transaction. | For a revocation requiring immediate cutoff, use the default restart on both peers. Define an owner-selected maximum propagation SLA and verify both peers' CRL number/validity. Do not treat `--no-restart` as immediate revocation. |
| Agent preflight probe scope | `probe_peer` accepts only a literal IP, makes one TCP connect to the requested tunnel port, sends no payload, and has a 3-second timeout. The Agent API is loopback-bound and token-authenticated; the token-holder is the local administrator. SA-07 was previously accepted on that basis. | Retain SA-07 as accepted-by-design with the exact scope above, unless the owner wants an explicit egress allowlist. No DNS resolution or arbitrary payload is performed. |
| OpenSSL stderr minimisation | `pki_helper::run_openssl` includes stdout/stderr text in returned errors. Source inspection found diagnostics/path details, not a path that intentionally returns private-key bytes; the receipt/API is available only to the local Agent token-holder. | Track as Low/Info hardening: return a generic public error and keep bounded diagnostics in a root-restricted log if needed. Not a gate blocker unless a reviewer identifies sensitive output in the actual command set. |

## Verdict

- Exact-main hosted CI: **PASS** for the checks and tests listed above.
- Dynamic S5 coverage: **PARTIAL** — meaningful negative tests ran on the exact SHA, but the full requested matrix is not complete.
- Two-host S5 LAB: **NOT RUN on the current reviewed SHA; key-custody/revocation evidence absent.**
- Historical independent human security sign-off: **ABSENT**; it is not required under the owner decision of 2026-12-07.
- S5 technical findings/evidence gaps: **TRACKED**; each remains subject to applicable tests, LAB evidence and owner risk disposition.
- No production-readiness claim is made.
