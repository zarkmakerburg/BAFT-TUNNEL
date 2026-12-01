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

## New current-main review item — #595 policy status scan

The current-main delta after the previous S5 disposition includes commit `ea8bd09` / PR #595, which expanded `src/policy_status.rs` to scan ordered systemd roots and drop-ins.

Source-level follow-up: the current implementation uses `entries.flatten()` on a `ReadDir` iterator. An iterator error after opening a drop-in directory can be silently discarded without setting the scan's unreadable flag, potentially omitting a source from the status view. This is a **candidate Low status-integrity finding**, not a reproduced exploit or proven runtime defect. The existing `an_unreadable_source_is_unknown_not_absent` test covers an unreadable file, not a `ReadDir` iterator error.

PR #596 proposes a shared resolver that propagates enumeration errors, but it is OPEN / unmerged and is not part of the reviewed `main` SHA. Its own review still needs to address action-specific scan scope (Select/Reset) and regression tests. Do not count PR #596 as a fix on `main` until merged and re-reviewed on the resulting exact SHA.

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
