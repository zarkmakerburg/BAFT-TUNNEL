# S5 current-main evidence refresh — 2026-12-01

## Status

**S5 remains OPEN / NOT SIGNED OFF.** This document updates the evidence inventory for the exact current `main` SHA. It is not an independent security review, owner risk acceptance, or production-readiness claim.

## Baseline and exact-SHA CI

- Repository: `zarkmakerburg/BAFT-TUNNEL`
- Reviewed baseline: `main` = `ea8bd09c1fa105355b494a716c5fc9f9eca1baf2`
- Exact-main workflow: [phase1-rust run 46592863741](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46592863741), push event on that exact SHA.
- Required main checks: **12/12 completed SUCCESS** at the time of this refresh.
- Rust job: [142454738760](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46592863741/job/142454738760). Steps included `cargo audit -D warnings`, `cargo deny check licenses sources`, formatting, `cargo test --locked --all-targets`, Clippy, release build and systemd/installer/PKI integration scripts.
- Test totals in the job log: **512 passed, 0 failed, 8 ignored**, plus **6 protocol tests passed, 0 failed**.
- Ubuntu 22.04 / systemd 249 job: [142454738423](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46592863741/job/142454738423) SUCCESS. It exercised real systemd on the GitHub-hosted runner, including control-directory migration, baseline service lifecycle, Agent lifecycle, panel pairing, and Pebble ACME validation/rollback. This is hosted-runner evidence, not the registered Iran/abroad two-host LAB.

## Static source-review scope

The previous `SECURITY_AUDIT_WHOLE_MAIN_2026-11-24.md` explicitly labels itself a **partial** audit, not a full source audit. Its §7 says these areas were not reviewed to audit depth: `src/tunnel.rs`, `src/handshake.rs`, `src/pki_helper.rs`, `src/setup.rs`, `src/pair_*.rs`, `src/fleet_*.rs`, `src/baft_engine.rs`, installer/update/backup/restore scripts, `panel/`, `panel-react/`, `lab/`, `fuzz/`, and the release workflow. The current continuation reviewed only the S5-relevant test/source paths described in this evidence file; it has not completed a whole-repository security audit.

The original `S5_EVIDENCE_PACKAGE_6c83e4e.md` is scoped to the `6c83e4e` Agent parser change and its fleet-listener residual, not the current whole repository. PR #576 was an AI-assisted static review of stale SHA `9f522c0`, with verdict INCONCLUSIVE; it is not independent human review and does not cover current `main`.

The final independent reviewer must review the exact final SHA and either inspect the above areas or explicitly document justified scope exclusions. Do not describe the previous audit or this continuation as a complete whole-main security audit.

## Dynamic evidence present on this SHA

The following tests were actually executed by the exact-SHA hosted CI job. These are local/in-process or loopback integration tests; they are not a substitute for the two-host LAB or an independent review.

### TLS 1.3 / mTLS / PKI

- `tls::tests::tls13_enforces_mtls_pins_identity_and_certificate_validity` passed. It creates test CA, leaf certificates and CRLs and performs TLS handshakes over Tokio duplex streams.
- Source assertions cover wrong peer fingerprints/pins, untrusted client and server CAs, expired client and server certificates, expired CRLs in both client and server roles, missing/malformed CRLs, a CRL from the wrong issuer, CRL reload on a subsequent connection, and fail-closed authentication.
- Handshake identity tests passed: `certificate_uri_san_must_match_enrolled_node_identity`, `certificate_without_node_uri_san_is_rejected`, and `certificate_with_multiple_node_uri_sans_is_rejected`.
- Revocation path tests passed, including `tunnel::tests::revoked_service_node_certificate_is_refused_end_to_end` and the Doctor's revoked-leaf checks. These use test PKI and local test networking, not the two registered hosts.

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

3. **Non-UTF-8 `.conf` names are silently skipped.** Both current main and PR #596 convert a drop-in `file_name()` to UTF-8 with `to_str()` and continue when conversion fails. systemd v249's `src/basic/conf-files.c` filters by raw `dirent.d_name` suffix bytes (`endswith(de->d_name, suffix)`) and de-duplicates raw names; it does not require UTF-8. Therefore a valid Linux filename with arbitrary bytes followed by `.conf` can be loaded by systemd but omitted by the helper/status resolver. This is a **candidate Low/Medium input-coverage and policy-ownership issue**, source-confirmed but not dynamically reproduced. Reference: [systemd v249 conf-files.c](https://raw.githubusercontent.com/systemd/systemd/v249/src/basic/conf-files.c). The S5 regression branch now includes a raw-byte filename test.

## Pending S5 test-only PRs (not counted as evidence yet)

- [PR #599](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/599), head `6331ea95db3ecdfc72392e8105982e1f853760e1`: adds Agent 16-connection saturation coverage and enables the real-nginx HTTP framing differential in `phase1-rust`. Exact-head CI is pending; the earlier head had a formatting-only failure, which was corrected before this head. Count neither test until the current head's CI passes.
- [PR #600](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/600), head `f09a5366e446c9f8a3a7d36fda9084ad20251fa3`: adds a valid-but-stale CRL-number replay test to the disposable systemd activation script. Exact-head CI is pending; count it only after the current head's Rust/systemd test passes.
- Both PRs are test/CI changes only and are not part of the current `main` code baseline. They remain draft and unmerged.

## Remaining S5 gates

1. **Independent human reviewer:** no qualified independent reviewer is named and no signed review exists. An agent cannot fill this role.
2. **Complete dynamic matrix:** exact-SHA hosted CI covers substantial TLS/mTLS, PKI, Agent loopback HTTP and queue behavior, but Agent 16-connection saturation and current-SHA fuzz are missing. Any additional test must run against the final reviewed SHA.
3. **Two-host S5 LAB:** key custody/permissions/backup handling and CRL propagation/active-session revocation remain untested on the registered pair. The last inventory showed both hosts bare.
4. **Owner risk decisions remain open:**
   - Node-key custody: the guide documents an unencrypted node PEM plus systemd encrypted-credential delivery and strict service permissions. CI's credential test warns that the host's `/var/lib/systemd/credential.secret` is not on encrypted media; the actual LAB disk-encryption state is unknown. Decide whether this baseline is accepted or encrypted storage/HSM is required.
   - CRL propagation SLA and active-session policy: `apply-crl.sh` defaults to restarting the service (cutting existing sessions); `--no-restart` leaves the process/session alive while new connections use the new CRL. The prior security assessment calls this Info/accepted-by-design, but final owner confirmation is still required.
   - Agent preflight probe target scope: `probe_peer` makes one no-payload TCP connect to any literal IP and selected tunnel port; prior `SECURITY_ASSESSMENT.md` marks the token-holder/admin scope as SA-07 accepted. Reconfirm that acceptance for the final threat model.
   - OpenSSL stderr minimisation: `pki_helper::run_openssl` includes full stderr and stdout in returned errors; decide whether this diagnostic detail is acceptable or should be redacted.
5. **Separate gates:** UDP datagram-plane independent review and Reverse acceptance remain separate; neither is closed by this evidence refresh.
6. **Documentation and final SHA:** this refresh is based on `ea8bd09`. Any later merge/fix changes the final SHA and requires the relevant checks and reviewer scope to be refreshed.

## Verdict

- Exact-main hosted CI: **PASS** for the checks and tests listed above.
- Dynamic S5 coverage: **PARTIAL** — meaningful negative tests ran on the exact SHA, but the full requested matrix is not complete.
- Two-host S5 LAB: **NOT RUN on the current reviewed SHA; key-custody/revocation evidence absent.**
- Independent human security sign-off: **ABSENT**.
- S5: **OPEN / NOT SIGNED OFF**.
- No production-readiness claim is made.
