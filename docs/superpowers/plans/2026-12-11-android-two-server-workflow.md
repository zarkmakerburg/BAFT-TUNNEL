# Linux and Android Two-Server Workflow Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver complete Linux and Android management of the same supported two-server deployment, including the phone-only path from SSH profiles to prepared Agents, installed engines, a recoverable paired tunnel and truthful lifecycle/diagnostic controls.
**Architecture:** Linux adapters and per-profile Android runtimes use one typed Rust management core in the existing Agent/helper boundary. Submitted two-node workflows and receipts are server-owned and discoverable; client coordinators reconcile them and keep local caches/drafts. Existing v1 APIs remain compatible. Backend scope, identity, ports and idempotency precede UI completion claims.
**Tech Stack:** Existing Kotlin/Compose, coroutines, JSch, Keystore-sealed storage; Rust Agent, setup/pairing/control helpers, systemd and the verified release/engine store. No generic privileged command API.
**Spec:** [ANDROID_USER_FIRST_SPEC.md](../../ANDROID_USER_FIRST_SPEC.md), including the pinned source/evidence matrix and acceptance IDs.
**Parity contract:** [LINUX_ANDROID_PARITY.md](../../LINUX_ANDROID_PARITY.md), required by the owner's 2026-12-11 clarification; PAR-01–PAR-14 apply in addition to the Android criteria.
**Status:** Proposed work, not completed implementation. Main baseline is `4616c3882660dcc79460e3e4195104723bacc060`; Android #755 baseline is `2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa`.

## Global Constraints

- Preserve #755's existing models, screens, tests and unrelated account/Fleet work. It is open overlapping work requiring reconciliation; no confirmed merge conflict is asserted. Keep the independent node-context fix based on current main reviewable separately.
- Begin from the latest integrated profile/session identity correction. The concurrent work owns `OperatorViewModel.kt`, core identity rules, `SessionStore.kt` and CI corrections. Read and integrate those changes; never replace them with a stale copy of #755.
- The spec's v2 routes are proposed and unavailable at the audited baseline. Add authenticated discovery and typed errors before any Android call to them. A legacy Agent gets an honest limited mode.
- Keep root Linux x86_64 as the initial supported automatic bootstrap path. Task 13 defines sudo/arm64 expansion; do not silently claim it in earlier tasks.
- Automatic preparation follows the user's Add and prepare action. First SSH fingerprint trust remains a clear in-app identity decision; mismatches are never auto-accepted.
- No change here authorizes a deployment, test on an unprovided host, security-policy change, release or maturity promotion. Existing engine maturity and Reverse Preview labels remain accurate.
- The managed-service/existing-service recommendation is separate from interface parity. No proxy core, panel, protocol or account model is selected by the parity clarification. Accepted service-module capabilities need both interface paths and their own lifecycle tests; transport-only work cannot claim complete fresh-server application provisioning.
- Every officially supported capability must have a Linux path and a usable Android path for equal role/platform/version. Terminal access inside the app is not parity. Use the existing Agent, helper, state and management listener; add no parallel backend, database or public management port.
- Existing Linux installations are adopted through trusted discovery and supported import plans, preserving identities/resources. Submitted workflows must be discoverable without the original phone's database. Compare live resource digests as well as revisions to detect manual Linux drift.
- Never infer Online from SSH, a stored response or an unauthenticated health check; never infer reachability from country. Preserve typed Unknown, stale, unsupported, authentication and operation-conflict outcomes.

## Review Focus

1. An awaited response or mutation cannot cross profile/connection generations.
2. A host helper cannot affect a sibling instance, shared credentials or an unrequested engine digest.
3. Three port roles and Direct/Reverse bindings match the reviewed plan on both hosts.
4. Pairing binds the right engine identity profile and selected peer before issuing credentials.
5. A lost response, repeated request or app restart cannot create a second operation or false success.
6. Tests establish actual behavior at the changed boundary; a build or screenshot does not establish real public data transfer.
7. Both interfaces discover and manage the same resources and can resume submitted work after losing the original client. No Android-only state is required to recover a deployment.
8. Equivalent operations share rules and receipts; stale concurrent or out-of-band edits produce explicit conflicts instead of overwrites.

---

## 1. File ownership and boundaries

Paths below are relative to the repository root. “Existing” refers to main or #755 as indicated; “new” files are planned. Add modules only for responsibilities that are not already covered by the integrated branch. If an in-flight correction introduces an equivalent module, extend it and record that exact substitution in the task receipt rather than duplicate it.

### Android

| Files | Ownership / change |
| --- | --- |
| `android/operator-app/app/src/main/java/io/baft/operator/ui/OperatorViewModel.kt`; `data/SessionStore.kt`; `core/ServerProfile.kt`; `core/ProfileEdits.kt` | Existing. Reconcile the independent identity fix first; retain stable profile IDs and credential invalidation. |
| `android/operator-app/app/src/main/java/io/baft/operator/data/ProfileRepository.kt` | Existing sealed profile storage; migrate name/country metadata without resetting IDs or pins. |
| `android/operator-app/app/src/main/java/io/baft/operator/core/NodeObservations.kt`; `data/NodeRepository.kt` | New independent observation/freshness reducer and bounded per-profile runtime repository. |
| `android/operator-app/app/src/main/java/io/baft/operator/agent/AgentApiClient.kt`; `core/AgentResult.kt` | Existing client plus new typed success/error transport boundary. Preserve legacy endpoint support. |
| `android/operator-app/app/src/main/java/io/baft/operator/agent/HostWorkflowApi.kt`; `core/HostWorkflow.kt` | New v2 client and typed contracts; no presentation or shell construction. |
| `android/operator-app/app/src/main/java/io/baft/operator/core/AgentInstaller.kt`; `ui/InstallFlow.kt`; `ssh/JschSshClient.kt`; `data/BootstrapCoordinator.kt` | Existing probe/SSH flow plus new automatic preparation coordinator. |
| `android/operator-app/app/src/main/java/io/baft/operator/core/Engines.kt`; `core/GeoTunnel.kt`; `core/TunnelManagement.kt`; `core/Diagnostics.kt` | #755 models. Keep useful parsers; separate capability, install state, desired tunnel and observed health. |
| `android/operator-app/app/src/main/java/io/baft/operator/data/TunnelOperationRepository.kt`; `data/TunnelCoordinator.kt` | New sealed local draft/cache and two-endpoint reconciliation of server-owned submitted workflows. |
| `android/operator-app/app/src/main/java/io/baft/operator/core/LocalForwardPlan.kt`; `core/ServerProfile.kt`; `data/AgentEndpointDiscovery.kt` | Existing forward/profile constraints plus new trusted per-instance loopback endpoint discovery; retain immutable node/credential binding. |
| `android/operator-app/app/src/main/java/io/baft/operator/ui/OperatorApp.kt`; `ui/ShellNav.kt`; `ui/Screens.kt` | Existing shell; reconcile #755 and delegate focused screens instead of growing one global state owner. |
| `android/operator-app/app/src/main/java/io/baft/operator/ui/DashboardScreen.kt`; `ui/ServerOnboardingScreen.kt`; `ui/EnginesScreen.kt`; `ui/TunnelWizardScreen.kt`; `ui/TunnelDetailScreen.kt` | New focused Compose screens, reusing #755 components when they already implement the same responsibility. |
| `android/operator-app/app/src/test/java/io/baft/operator/{core,data,agent}/…Test.kt` | Named unit tests in tasks below; existing #755 tests stay and gain regression cases. |
| `android/operator-app/app/src/androidTest/java/io/baft/operator/{UiRecreationInstrumentedTest,ManagementRbacInstrumentedTest,AuthSessionInstrumentedTest}.kt` | Existing instrumented coverage; add workflow/navigation cases without removing existing assertions. |
| `android/operator-app/app/src/androidTest/java/io/baft/operator/TwoServerWorkflowInstrumentedTest.kt` | New full UI flow with controlled Agent/SSH boundaries; real host evidence remains separate. |

The abbreviated `data/`, `core/`, `agent/`, `ssh/` and `ui/` paths in the task list all use the package root `android/operator-app/app/src/main/java/io/baft/operator/`. Unit test package root is `android/operator-app/app/src/test/java/io/baft/operator/`.

### Agent, contracts and evidence

| Files | Ownership / change |
| --- | --- |
| `src/agent.rs`; `src/operator_auth.rs`; `src/main.rs` | Existing router/authorization/module registration. Delegate v2 handlers; keep v1 shapes and role checks. |
| `src/host_api.rs`; `src/host_workflow.rs` | New typed v2 route parsing and shared scoped operations, discoverable workflow manifests, inventory, staging and reconciliation. |
| `src/main.rs`; `src/policy_cli.rs`; `scripts/menu.sh`; new `src/management_cli.rs` | Existing CLI/menu and thin-client precedent; a proposed typed adapter to the existing Agent/core, with no second backend. |
| New `src/installation_discovery.rs`; `src/import_plan.rs`; existing `scripts/install-agent-control.sh` | Supported existing-install discovery, loopback endpoint validation, registration/adoption and ownership/digest preconditions. |
| `src/operations.rs`; `src/setup_helper.rs`; `src/tunnel_helper.rs` | Existing durable ledger and typed privileged helpers; extend explicit instance/revision/resource scopes. |
| `src/setup.rs`; `src/config.rs`; `src/pair_flow.rs`; `src/pair_helper.rs`; `src/pair_proto.rs` | Existing planning/config/pairing. Add distinct ports, staging and engine/profile-bound pairing in the new contract. |
| `src/pair_ca.rs`; `src/pki_helper.rs`; `src/baft_engine.rs` | Existing identity/store integration; select correct profile before credentials are created. |
| `src/engine_install.rs`; `src/engine_store.rs`; `src/capabilities.rs` | New pinned acquisition/helper orchestration plus existing store and inventory contracts. |
| `src/geoip.rs`; `scripts/geoip-update.sh`; `scripts/quick-install.sh`; `scripts/install.sh` | Existing offline geo and verified bootstrap paths; targeted changes for managed provisioning and truthful platform support. |
| `contracts/host-v2/*.json`; `docs/ANDROID_OPERATOR_API_CONTRACT.md` | New canonical contract fixtures; reconcile the existing #755 API document into explicit existing/proposed/shipped sections. |
| `android/operator-app/app/build.gradle.kts` | Test-resource wiring to the canonical contract fixtures; no unnecessary runtime dependency. |
| `.github/workflows/android.yml`; `.github/workflows/android-emulator.yml` | Preserve current CI repair; add only required workflow evidence paths. |
| `docs/ANDROID_TWO_SERVER_ACCEPTANCE.md` | New implementation evidence document created in Task 14 with exact commit, artifacts, environment, cases and results. |
| New `contracts/management-capabilities.json`; `tests/management_parity.rs`; Android `CrossInterfaceWorkflowInstrumentedTest.kt` | Operation-level coverage manifest and cross-interface behavior evidence. Names are proposed; reuse integrated equivalents. |

## 2. Dependency order and intermediate outcomes

| Task | Depends on | Reviewable outcome |
| --- | --- | --- |
| 0 | Current independent fix | Reconciled baseline; profile/session identity regressions pass. |
| 1 | 0 | Versioned contract, role/error schema and shared fixtures. |
| 2 | 0, 1 | Per-node runtime and typed responses; truthful dashboard data boundary. |
| 3 | 1 | Scoped host manager, detailed inventory and discoverable server-owned workflows/operations. |
| 4 | 1, 3 | Real public ingress and three-port plans with direction-correct preflight. |
| 5 | 1, 3 | Pinned BAFT installation/repair operation and inventory evidence. |
| 6 | 3, 4, 5 | Engine-correct isolated pairing and recoverable staged activation. |
| 7 | 2, 3 | Automatic supported server preparation, country lookup and recovery. |
| 8 | 2, 5, 7 | Five-destination shell, independent nodes and standalone engines. |
| 9 | 2, 3, 4, 5, 6, 7 | Persistent two-node creation coordinator. |
| 10 | 8, 9 | Complete creation wizard with install-and-return behavior. |
| 11 | 3, 6, 9 | Multiple tunnels, reviewed edits, deletion and import. |
| 12 | 2, 3, 9, 11 | Scoped diagnostics, actionable errors and operation recovery. |
| 13 | 3, 4, 5, 7 | Separate sudo, arm64 and low-port support extensions, if shipping those capabilities. |
| 14 | 0–12, 15–17; 13 only for expanded platforms | Integrated two-interface evidence and accurately scoped release readiness. |
| 15 | 1, 3, 4, 5, 6, 12 | Linux adapter to the shared management core and equivalent operation receipts. |
| 16 | 2, 3, 7, 9, 11, 15 | Existing-install adoption, both-direction handoff and stale/drift conflict handling. |
| 17 | 8, 10, 12, 15, 16 | Complete official capability inventory and executable parity/compatibility coverage. |

Tasks 2 and 3 can proceed in parallel after fixture agreement. Tasks 4 and 5 can proceed in parallel while respecting shared-file ownership. A partial UI slice may ship only with its actual capability boundary; completing Task 8 is not completion of the two-server workflow.

Tasks 15–17 retain their appended numbers to preserve earlier references; they execute before final release-evidence Task 14. They are required for the owner's full Linux/Android parity goal, not optional platform enhancements.

## 3. Tasks

### Task 0 — Reconcile main, #755 and the identity prerequisite

**Files:** Existing ViewModel/core/profile/session files, #755's 18-file scope, current Android CI correction.
**Consumes:** Main `4616c388…`, #755 `2fe3a3f5…`, and the independent node-context fix.
**Produces:** A reviewable integrated baseline with the original #755 changes preserved.

- [ ] Record current branch SHAs and changed-file lists. Compare #755's model/screen additions against the independent fix before choosing a merge/cherry-pick order; do not overwrite files wholesale.
- [ ] Establish behavioral regression tests for delayed Agent replies, switching profiles during SSH/trust/install, same-ID credential edits, removed profiles and two profiles with different tokens. Reuse the in-flight fix's tests and abstractions.
- [ ] Run the relevant tests before integration and after resolving each semantic overlap. A captured context includes immutable profile ID, connection generation, SSH identity, Agent endpoint and credential scope; “currently selected profile” is never used to complete old work.
- [ ] Confirm original account/session logout, Fleet, diagnostics and tunnel-management behavior remains reachable. Keep #755 unchanged remotely while preparing the integration branch.
- [ ] Commit the reconciliation separately: `fix(android): preserve node context across asynchronous work`. Record what is inherited versus newly changed.

**Acceptance:** ID-01; prerequisite for every later task.

### Task 1 — Define and fixture the proposed host contract

**Files:** New `src/host_api.rs`, `core/HostWorkflow.kt`, `core/AgentResult.kt`, `contracts/host-v2/`; existing API contract document, authorization map and Gradle test resources.
**Produces:** Shared schemas `HostInventory`, `DesiredTunnel`, `PreparedTunnel`, `HostWorkflow`, `HostOperation`, `HostApiError`, supported import plans and typed request envelopes.

- [ ] Add canonical JSON fixtures: inventory with bundled/absent/unknown engines; direct and reverse three-port plans; partial and interrupted operations; 401/403; unsupported version; idempotency conflict; BAFT profile mismatch. Rust and Kotlin tests must read the same fixture files. Configure Kotlin unit-test resources from repository `contracts/`.
- [ ] Define each proposed route from spec section 9, its method, version and role. Viewer reads; Operator diagnostics; Administrator prepare/commit/manage/install; Owner pairing. Root owner tokens retain their existing meaning.
- [ ] Define response semantics: 200 for reads/replayed terminal results, 202 for accepted work with operation ID, 401/403 for identity/role, 409 for revision/key/body/state conflict, 422 for invalid fields, 429 with retry information, and explicit unsupported route/version handling. No null-as-success fallback.
- [ ] Add `host_api::tests::rejects_unknown_fields_and_unsupported_version` and `HostContractTest` cases before production parsing. Run `cargo test --locked host_api::tests` and `./gradlew testDebugUnitTest --tests "io.baft.operator.core.HostContractTest"` from the Android project. Observe the absent parser/behavior failure, then implement.
- [ ] Set exact operation states to `accepted/running/succeeded/failed/interrupted/partial/aborted` and explicit named stages. Define 8–64-character idempotency keys, target/body-digest binding, expected configuration revisions and per-host receipts.
- [ ] Add parity-contract fixtures for paginated operation/workflow discovery, safe submitted manifests, custom loopback Agent endpoints, metadata revisions, adoption plans, live config/resource drift and cross-client continuation claims. Per-action authorization is preserved through workflow APIs; Owner-only pairing remains Owner-only.
- [ ] Document the v1 compatibility behavior and mark v2 unavailable until implemented. Commit: `feat(contract): define scoped two-server host workflow`.

**Acceptance:** API-01; contract portions of TW-02, TW-03, TW-05, TW-06, TM-01.

### Task 2 — Build per-node runtime, freshness and typed API results

**Files:** `core/NodeObservations.kt`, `data/NodeRepository.kt`, `agent/AgentApiClient.kt`, `agent/HostWorkflowApi.kt`, corrected ViewModel/SessionStore boundary.
**Consumes:** `NodeContext` or equivalent integrated identity handle; contract fixtures.
**Produces:** `observe(profileId)`, `refresh(profileId)` and scoped client handles; typed `AgentResult<T>` with observation time/source.

- [ ] Write `NodeObservationsTest` and `NodeRepositoryTest` using a fake clock and delayed transports: new failure after old success, 90-second expiry, process-restart stale state, 401/403 separation, two simultaneous nodes, reselected/removed profile and changed credentials.
- [ ] Run the new tests and confirm failures at the current global/null/error behavior. Implement an independent runtime map keyed by stable profile ID, with generation checks inherited from Task 0.
- [ ] Replace new #755 catch-all null results with typed HTTP/network/parse/unsupported outcomes. Unknown schema version is not parsed as a valid empty catalog. Preserve prior successful observations separately from the latest attempt.
- [ ] Implement the proposed foreground schedule (30 seconds, maximum two concurrent probes, 90-second freshness), cancellation on background and visible refresh. Inject scheduling/clock policy rather than hard-code it in composables.
- [ ] Use dynamically allocated local loopback forwards per active node; remote Agent targets remain validated loopback endpoints. Do not share one selected token/client across the pair.
- [ ] Run `./gradlew testDebugUnitTest --tests "io.baft.operator.core.NodeObservationsTest" --tests "io.baft.operator.data.NodeRepositoryTest"`. Commit: `feat(android): track independent fresh node observations`.

**Acceptance:** ID-01, NS-01, NS-02, NS-03, API-01.

### Task 3 — Implement scoped host inventory and durable operation execution

**Files:** `src/host_api.rs`, new `src/host_workflow.rs`, existing Agent/router/operations/setup and tunnel helpers.
**Consumes:** Validated host/instance/operation envelopes.
**Produces:** `HostInventory`, `prepare`, server-owned workflow manifests and scoped operation discovery/lookup/manage infrastructure.

- [ ] Add `host_workflow::tests` with a fake privileged helper and temporary managed roots. Verify instance A cannot edit/remove B; malformed names/path traversal/symlinks escape no managed root; differing body under one key conflicts; interrupted work is not success.
- [ ] Run `cargo test --locked host_workflow::tests` before implementation. Add stable persisted host ID, read-only detailed inventory and validated instance IDs. Do not derive identity from display name, IP or country.
- [ ] Add a typed helper allowlist that validates target, expected revision, command, paths and resource manifest independently of the HTTP process. Keep v1 bound-instance routes intact.
- [ ] Use separate credential/staging directories for new instances. Preserve existing root-level legacy layouts during discovery/import. Remove only resources explicitly owned by the instance/revision; refuse ambiguous shared ownership.
- [ ] Persist key/body/target/operation records before dispatch. Reconcile receipts after restart and expose lookup in both setup/configured modes. Serialize conflicting mutations on an instance and engine store; separate instances can progress independently where safe.
- [ ] Persist safe workflow participant/plan/step references in the existing Agent state; list workflows and operations with authorization, bounded pagination and explicit incomplete peer records. A new client must discover pending work without a locally known ID. Test lost local state, Agent restart and a one-sided manifest write.
- [ ] Compare expected revision and observed live config/resource digest under the same mutation boundary. Add explicit stale/drift outcomes for manual file or service-unit changes and overlapping CLI/Android actions. Continuation claims cannot bypass an unfinished helper or make a partial pair atomic.
- [ ] Extend inventory with config revision, supported engine/direction/ports, safe peer identities and time-qualified runtime facts. Redact tokens/key material; never load secret configuration into an API response.
- [ ] Add strict public-address query validation for offline geo lookup on `GET /v2/host`; missing database gives a structured Unknown result with attribution/reason.
- [ ] Run scoped tests and existing helper/operations tests. Commit: `feat(agent): add isolated host workflow operations`.

**Acceptance:** TM-01, TW-06, API-01; foundation for GEO-01.

### Task 4 — Make the three-port topology real

**Files:** `src/setup.rs`, `src/config.rs`, `src/host_workflow.rs`, Agent preflight and setup helper; shared plan fixtures.
**Consumes:** `DesiredTunnel` with entry/service roles and explicit `user_ingress/transport_listener/service_target`.
**Produces:** Validated canonical plans and precise bind/target configuration.

- [ ] Add `setup::tests` cases named `direct_three_port_public_ingress` and `reverse_three_port_public_ingress`. Assert exact generated sockets on both nodes; direct user ingress is on forward, reverse user ingress is on serve.
- [ ] Test that different semantic ports can have the same number on different hosts, while a conflicting wildcard/interface bind on one host is rejected. Check missing service, unavailable address and a port acquired after preflight.
- [ ] Test `service_target_port_80_needs_no_listener_privilege`: a high-port public/transport plan may dial an existing loopback service on 80. Test `public_port_443_requires_advertised_bind_capability`: the initial plan rejects low listener ports even if Android sends one.
- [ ] Run the cases red before changing generation. Retain legacy v1 `service_port` behavior; new v2 plans require the explicit fields and version.
- [ ] Correct preflight to follow direction and role, not role alone. A failed TCP connection is not proof that a bind is free; use a real scoped bind check and recheck on apply. Do not report a not-yet-created remote listener as proof of an impossible route.
- [ ] Bind public ingress only because the reviewed v2 plan explicitly requests it. Use IPv4 in the initial advertised contract; unsupported IPv6 remains unsupported/unknown until tested.
- [ ] Validate engine/direction intersection server-side, including rejecting noise-tcp Reverse and BAFT Reverse in this workflow. Keep tcp-tls Reverse Preview.
- [ ] Run `cargo test --locked setup::tests` and fixture tests. Commit: `feat(setup): plan distinct public transport and service ports`.

**Acceptance:** TW-01, TW-02, TW-03, TW-04.

### Task 5 — Add verified BAFT installation and truthful inventory

**Files:** New `src/engine_install.rs`; existing engine store/capabilities/host helper, installer hooks and manifest.
**Consumes:** Fixed engine ID plus server-approved compatible product release/digest; an idempotent operation envelope.
**Produces:** A verified installation receipt and independent install-state inventory.

- [ ] Add `engine_install::tests` for a compatible artifact, corrupt digest, failed release signature, unsupported architecture, timeout, duplicate request, already installed digest and a different digest used by a sibling tunnel.
- [ ] Run `cargo test --locked engine_install::tests` red. Implement canonical release acquisition with the existing verification policy; choose the installed product's compatible manifest, not an arbitrary latest URL.
- [ ] Delegate verified local publication to `engine_store::install`, then verify the on-disk current release and expected pin. A download or command exit alone cannot produce Installed.
- [ ] Refuse a pointer/digest change that would invalidate existing pinned instances. Initial install and same-digest repair are supported; a multi-tunnel update/rollback requires an explicit separate reviewed plan.
- [ ] Expose bundled/installed/absent/incompatible/unsupported/verification-failed/unknown states. Keep engine capability separate from installation and pairing availability.
- [ ] Ensure install failures preserve the prior usable release and produce a durable receipt. Run tests and existing store tests. Commit: `feat(agent): install pinned BAFT engine with durable receipts`.

**Acceptance:** EN-01, EN-02, EN-03, TM-01, PL-01.

### Task 6 — Generalize pairing with isolated, engine-correct identity

**Files:** `src/pair_flow.rs`, `src/pair_helper.rs`, `src/pair_proto.rs`, `src/pair_ca.rs`, `src/pki_helper.rs`, `src/baft_engine.rs`, `src/host_workflow.rs`.
**Consumes:** Prepared plan digest, exact engine/protocol/direction, selected peer identity and operation envelope.
**Produces:** Staged paired credentials/configuration and recoverable commit receipts.

- [ ] Add `host_workflow::tests::pairing_binds_engine_profile_and_plan`: tcp-tls uses the BAFT-TUNNEL identity profile, BAFT uses the BAFT URI profile, Noise uses its supported public-key exchange. Refuse cross-engine/profile material.
- [ ] Add cases for wrong peer fingerprint, expired offer, wrong nonce, repeated offer/accept/approve, changed plan digest, already-owned credential directories and restart after one side prepares.
- [ ] Run relevant pair/PKI tests red. Extend the new pairing protocol/version rather than sending unrecognized fields to the existing v1 bodies. Bind engine, protocol, direction, role, plan digest and peer identity into authenticated pairing material.
- [ ] Generate private keys locally on each server. Stage in isolated instance directories; exchange only supported public bundle/approval material. Reuse explicit PKI profiles and existing validators.
- [ ] Keep progress lookup available after setup transitions to configured mode. Separate prepared identity/configuration from activation so Android can collect both sides' preparation before commit.
- [ ] Commit only the expected local revision; record partial/uncertain outcomes when the peer is not yet committed. Abort cleans only this operation's staged resources; it cannot remove an existing active tunnel.
- [ ] Run `cargo test --locked pair_flow::tests`, `cargo test --locked pki_helper::tests` and scoped host-workflow tests. Commit: `feat(pairing): bind engine identity to recoverable instance setup`.

**Acceptance:** TW-02, TW-05, TW-06, TW-07, TM-01.

### Task 7 — Finish automatic server onboarding and country metadata

**Files:** `core/AgentInstaller.kt`, `ui/InstallFlow.kt`, new `data/BootstrapCoordinator.kt`, profile repository/model, SSH adapter; geo/installer provisioning.
**Consumes:** Captured profile context and Add and prepare intent.
**Produces:** A saved named node, verified/recoverable Agent preparation and sourced country suggestion.

- [ ] Write `AgentBootstrapTest` cases for root fresh host, healthy Agent reuse, stopped/broken service, empty/partial probe, unsupported OS/arch, fingerprint mismatch, failed signature, invalid token and SSH loss after installation.
- [ ] Make probe Unknown explicit before automatic behavior. Run tests red, then implement the staged coordinator using the corrected context boundary and verified installer.
- [ ] Ask display name visibly, default root/22 and expose key/username options under Advanced. Use one first-contact fingerprint step; no manual token paste or external shell on the supported path.
- [ ] Probe and authenticate supported existing Agent endpoints through trusted loopback discovery. Preserve a Linux-created deployment and canonical metadata. Do not assume 18080, overwrite legacy paths or rerun setup against an existing identity; Task 16 supplies the supported adoption flow.
- [ ] Fetch/seal the token without logging it. Require an authenticated response before Online. Resume by probing and consulting receipts, including when the last installer response was lost.
- [ ] Provision/refresh the offline country database through a bounded supported installer/update action. Query the validated public SSH IP using the new host contract; preserve Unknown if unavailable. Store source/time separately from the editable manual override.
- [ ] Add `ServerMetadataTest` for Persian names, blank rejection, profile migration preserving IDs/pins, country override/clear and no topology changes from country edits.
- [ ] Run `./gradlew testDebugUnitTest --tests "io.baft.operator.data.AgentBootstrapTest" --tests "io.baft.operator.core.ServerMetadataTest"`. Commit: `feat(android): prepare named servers during onboarding`.

**Acceptance:** ON-01, ON-02, ON-03, GEO-01, PL-01.

### Task 8 — Reconcile navigation, dashboard and engine screens

**Files:** Existing shell/screens; new focused Dashboard/ServerOnboarding/Engines screens; #755 engine and diagnostic presentation components.
**Consumes:** Independent node repository and discovered engine/install contracts.
**Produces:** Dashboard/Servers/Engines/Tunnels/More with no dependency on a selected server for catalog browsing.

- [ ] Add navigation/instrumentation assertions: five or fewer top destinations, two saved profiles render two nodes without Fleet, catalog opens with no selected profile, account/Fleet paths remain reachable.
- [ ] Render name/IP/country suggestion and independent latest state/time. Online is pulsing green, unreachable dark red, stale/Unknown neutral; reduced motion uses steady indicators and every state has text.
- [ ] Render engine purpose, maturity, supported directions/platform and each target's install facts. Bundle tcp-tls/noise-tcp with Agent; BAFT opens the target chooser.
- [ ] Wire install/repair to Task 5 receipts, showing per-server outcomes. Leave unsupported update/remove controls absent or explicitly unavailable; do not infer these from existing store primitives.
- [ ] Verify accessibility labels, Persian text/RTL placement, small-screen layout and return navigation. Reuse the #755 screen work; do not replace unrelated functionality.
- [ ] Run the relevant Compose tests plus `./gradlew lintDebug assembleDebug`. Commit: `feat(android): add independent nodes and engine destination`.

**Acceptance:** UX-01, NS-01, NS-02, NS-03, EN-01, EN-02, EN-03.

### Task 9 — Implement the persistent two-node coordinator

**Files:** New `data/TunnelOperationRepository.kt`, `data/TunnelCoordinator.kt`; `core/HostWorkflow.kt`, v2 client and server workflow contract from Task 3.
**Consumes:** Immutable draft revision and two captured node contexts.
**Produces:** `start(draft)`, `resume(workflowId)`, `retryFailedSide(workflowId)` and `abortPrepared(workflowId)` with per-node state.

- [ ] Write `TunnelCoordinatorTest` with two independently delayed fake Agents. Cases: double-tap, response lost after mutation, process death, connection generation change, one-node install failure, expired pairing proof, one-side commit success and body/key conflict.
- [ ] Persist submitted workflow/operation IDs, desired plan digest, immutable step keys and per-host receipts on the involved servers before dependent mutations; keep a sealed local cache. Unsubmitted drafts stay local. Seal sensitive transient pairing material with expiry; never include it in display/export logs or general discovery responses.
- [ ] Implement dependency-aware stages: refresh both → verify/install dependencies → prepare both → exchange and verify identities → commit sides → observe/diagnose. Do not expose arbitrary shell work.
- [ ] Reconcile remote operation status before retry. Reuse server-recorded step keys and immutable host/instance targets. A new client establishes fresh local profiles, connection generations and sessions after authenticating those same server identities; it does not need the original client's NodeContext. Changing a draft creates a new reviewed revision and invalidates old preparation.
- [ ] On a fresh authenticated client, discover submitted workflows and reconstruct continuation from server receipts. Reauthenticate independently to both hosts; never transfer another client's SSH/session secrets. If a client-dependent next step has not run, report awaiting continuation. Add a lost-device case where the local repository is empty.
- [ ] Detect identical authenticated host IDs and refuse the two-host flow even if profile IDs or IPs differ. Treat capabilities as an intersection across both endpoints.
- [ ] Return partial states with per-node receipts and supported cleanup/resume actions. Do not convert “configured on both” into “Verified” without the advertised evidence.
- [ ] Run `./gradlew testDebugUnitTest --tests "io.baft.operator.data.TunnelCoordinatorTest"`. Commit: `feat(android): coordinate durable two-node tunnel setup`.

**Acceptance:** TW-01, TW-05, TW-06, TW-07, ID-01; server-discovery portions of PAR-04, PAR-05, PAR-12.

### Task 10 — Complete the two-server wizard

**Files:** New `ui/TunnelWizardScreen.kt`; #755 `core/GeoTunnel.kt`; shared review components and navigation.
**Consumes:** Draft state, capability intersection and coordinator actions.
**Produces:** A complete, reviewable Servers → Direction → Engine → Ports → Review → Progress flow.

- [ ] Write `TunnelWizardTest` for country suggestion versus explicit roles, server swapping, unsupported Reverse, separate ports, capability changes, changed draft invalidating review and install-and-return retaining every choice.
- [ ] Replace ambiguous source/destination-only presentation with Entry/Service labels and actual dial/listen roles. Never claim country proves reachability.
- [ ] Show installed engines prominently; missing engines link to Install and continue; disabled platform/direction gives the server's reason. Returning from installation refreshes both catalogs.
- [ ] Render public user bind, interserver endpoint and destination service target explicitly in review. Missing application listener has in-app detection and remediation without pretending a proxy has been provisioned.
- [ ] Show per-node real stages and partial outcomes. Back navigation preserves draft; leaving the page does not detach an active operation from its saved target.
- [ ] Add the successful root/tcp-tls Direct flow to `TwoServerWorkflowInstrumentedTest` with controlled transport, then failure/return cases. Run unit tests and `connectedDebugAndroidTest` on the maintained emulator job.
- [ ] Commit: `feat(android): guide reviewed two-server tunnel creation`.

**Acceptance:** TW-01, TW-02, TW-03, TW-04, TW-06, TW-07, EN-02.

### Task 11 — Add multiple tunnels, edits, deletion and import

**Files:** Host workflow/helper/inventory, `data/TunnelCoordinator.kt`, `core/TunnelManagement.kt`, new `ui/TunnelDetailScreen.kt`, operation repository.
**Consumes:** Stable tunnel/instance IDs, expected revisions and per-side receipts.
**Produces:** Scoped management, revision/replacement flow and identity-based import.

- [ ] Add backend tests with two instances sharing one host: start/stop/remove/edit A leaves B's config, credentials, engine pin and process intent unchanged. Test concurrent conflicting operations and stale revisions.
- [ ] Add `TunnelManagementCoordinatorTest` cases for delete A success/B timeout, retry only B, app restart mid-removal, profile removal while remote work remains and imported shared credentials.
- [ ] Implement pair actions with a concrete two-endpoint review. Rename only metadata. Peer/port edits prepare a new revision; engine/direction changes reuse replacement preparation and explicit cutover/rollback.
- [ ] On edit failure record which revision each endpoint runs; verify rollback rather than reporting it from a request submission. Do not silently remove a working old revision when replacement preparation fails.
- [ ] Import safe public inventory. Match tunnel ID plus reciprocal peer identities/engine/direction; ambiguous legacy instances stay unpaired and unchanged until a valid association is selected.
- [ ] Separate Remove saved server, Delete tunnel and Uninstall Agent. Do not offer Agent uninstall without its own implemented dependency-aware contract. Keep remote/pending work visible when local access is removed.
- [ ] Run scoped backend and Kotlin management tests plus existing #755 management tests. Commit: `feat(tunnels): manage isolated pairs and recover partial removal`.

**Acceptance:** TM-01, TM-02, TM-03, TM-04, TW-06.

### Task 12 — Connect diagnostics and actionable recovery

**Files:** Scoped diagnostic routes, `core/Diagnostics.kt`, v2 client/repository and tunnel/server detail UI; existing instrumented RBAC tests.
**Consumes:** Selected node/instance context and typed error/stage evidence.
**Produces:** Fresh scoped diagnostic reports and symptom-to-action recovery.

- [ ] Add `DiagnosticsFreshnessTest`: old verified timestamp plus new failed run remains failed; missing report is unknown; BAFT unsupported integrity is not pass; setup conflict differs from network loss.
- [ ] Test v2 roles and errors at the real Agent boundary: Viewer read, Operator diagnostic execution, Administrator management, Owner pairing; 401/403 must survive client/repository/UI layers.
- [ ] Route checks to the selected instance. Show TCP, secure channel, identity, session/data-path and supported integrity evidence with source/time and next action.
- [ ] Add direct recovery links to reconnect, credential refresh through SSH, install/repair, port editing, pairing resume and pending deletion. Use operation receipts before repeating a write.
- [ ] Redact exports and installer/diagnostic logs; assert tokens, passwords, private-key blocks and one-time codes are absent. Keep provider firewall status Unknown without observed evidence.
- [ ] Run scoped backend tests, `./gradlew testDebugUnitTest --tests "io.baft.operator.core.DiagnosticsFreshnessTest"` and updated RBAC/session instrumentation. Commit: `feat(android): explain scoped diagnostics and recovery actions`.

**Acceptance:** DG-01, API-01, ON-03, TW-07, TM-03.

### Task 13 — Extend sudo, arm64 and privileged-port support explicitly

**Files:** SSH privileged execution adapter, bootstrap coordinator/probe, installer platform selection, engine manifest/store platform checks, release artifact jobs; `src/host_workflow.rs`, `src/setup_helper.rs`, `src/setup.rs` and managed systemd unit/drop-in generation for low-port listeners.
**Consumes:** Completed root x86_64 path and signed per-platform artifact availability.
**Produces:** Separately advertised and tested platform/privilege capabilities, including optional public/transport ports 80/443. This task is not implied complete by the base delivery.

- [ ] Add privilege tests for passwordless sudo, password-required sudo, denied sudo, changed sudo policy and sensitive-output handling. Implement a narrow executor; a sudo password is supplied securely on stdin, never concatenated into a command.
- [ ] Ensure cancellation/failure leaves receipt-backed recoverable state. Reuse host pin and credential-generation boundaries; a successful SSH login alone grants no assumed administrative power.
- [ ] Add arm64 product artifacts and applicable engine artifacts to signed release/manifests, installer selection and store platform mapping. If BAFT has no supported arm64 artifact, advertise only the engines actually supported there.
- [ ] Run install/signature/digest/platform tests and authorized supported-host acceptance. Record exact architecture and privilege path; do not substitute an emulator's architecture for server evidence.
- [ ] For low-port listeners, add `low_port_capability_is_scoped_to_tunnel_unit`, `low_port_denial_preserves_previous_revision` and `occupied_443_is_not_reported_free`. Implement a narrow per-tunnel service-unit grant such as `CAP_NET_BIND_SERVICE` only after validating the exact launcher/engine behavior; do not run the whole Agent as root or grant network-administration capability.
- [ ] Advertise low-port support per tested engine/platform only. Validate 80/443 at plan and apply, record the unit change in the resource receipt, and remove/restore that grant on deletion or rollback. Check Direct and Reverse placement on the correct listener node.
- [ ] Run a supported-host low-port bind/data-path check and verify the Agent remains unprivileged. Until this passes, retain the 1024–65535 listener boundary with a concrete reason and a usable high-port suggestion.
- [ ] Commit each independently reviewable capability separately; retain an explicit unsupported reason until its full path passes.

**Acceptance:** PL-01, PL-02; ON-01/EN-02 for each newly advertised platform.

### Task 14 — Verify the integrated workflow and record release evidence

**Files:** Existing CI workflows, new `docs/ANDROID_TWO_SERVER_ACCEPTANCE.md`; targeted fixture/unit/instrumentation additions only where an uncovered failure remains.

- [ ] Run `cargo fmt --all -- --check`, `cargo test --locked` and `cargo test --locked --features udp-carrier` for backend changes. The release feature is named `udp-carrier`; do not invent a `udp` feature.
- [ ] From `android/operator-app` run `./gradlew testDebugUnitTest lintDebug assembleDebug`. Run `connectedDebugAndroidTest` through the maintained emulator fixture, keeping the Agent/app tied to the same exact commit.
- [ ] Verify UI recreation and process-death recovery, two independent endpoints, selection changes while waiting, install-and-return, stale/Unknown states, account/Fleet preservation, multiple tunnel isolation and partial delete/retry.
- [ ] In the authorized two-host acceptance environment, record fresh supported bootstrap, direct tcp-tls public user ingress to a known service target, tcp-tls Reverse Preview, engine installation/verification, engine-specific pairing and each advertised engine's real data transfer. Unproven combinations stay unavailable or accurately labeled.
- [ ] Use distinct actual user/transport/service ports in at least one run. Verify from a user-side vantage point, not only via loopback on a server. Record an occupied port, unreachable peer, wrong identity and one-side failure/recovery case.
- [ ] Capture app/Agent commit SHA, binary and APK digests, release/engine manifest pins, Android API/device environment, host OS/architecture, tested capabilities, redacted receipts/reports and result timestamps. Label emulator, fake-transport, physical-device and real-host evidence separately.
- [ ] Run the two complete journey directions: Linux create → fresh Android adoption/edit → Linux diagnose/manage, and Android-only preparation/create → Linux adoption/edit → Android refresh. Include original-client loss, one-sided completion, concurrent edits, manual config drift and custom existing Agent ports. Preserve identities and sibling resources.
- [ ] Attach the operation-level parity manifest and require evidence for PAR-01–PAR-14. Check affected Web/CLI/Android compatibility in the same product release. A missing official-feature path is recorded unfinished and blocks a full-parity claim.
- [ ] Update the spec/contract implementation-status sections only for demonstrated capabilities. Do not promote Reverse/BAFT maturity or claim destination-service provisioning before its specific module and acceptance are implemented.
- [ ] Review final scope against #755 and the independent fix. Stop redundant testing once concrete risks and existing gates are satisfied. Commit the evidence and prepare the normal release review; this plan alone does not publish a release or production deploy.

**Acceptance:** REL-01 and final cross-check of all applicable criteria.

### Task 15 — Add Linux adapters to the shared management core

**Files:** `src/main.rs`, existing `src/policy_cli.rs` as a thin-client precedent, new `src/management_cli.rs`, shared `src/host_workflow.rs`/helper boundary, `scripts/menu.sh`, contract fixtures.
**Produces:** Official Linux operations with the same server-owned validation, state, authorization and receipts used by Android.

- [ ] Inventory existing CLI/menu writes and their resource effects before replacing calls. Preserve working commands/options and record migration behavior; do not remove features to make parity easier.
- [ ] Add behavioral cases for create/prepare/commit, selected-instance lifecycle, engine installation, diagnostics and operation lookup through the Linux adapter against the same test Agent used by API tests. Compare canonical plans, error codes and receipts with equivalent Android fixture requests.
- [ ] Implement a typed local-Agent adapter and shared core entry points. Reuse existing management transport/state. Bootstrap or Agent-unavailable repair uses a narrowly scoped adapter with the same validation and receipts; no raw-command HTTP endpoint.
- [ ] Route official menu mutations through the shared boundary incrementally; direct systemctl/file paths must not silently bypass revisions or leave operation history incomplete. Keep raw out-of-band root changes detectable as drift.
- [ ] Preserve role/action checks, secret redaction, immutable targets and idempotency keys. Provide understandable interactive output plus a structured result for scripts. Test that structured output does not include tokens or private configuration.
- [ ] Run scoped Rust/installer regressions and shared contract cases. Commit separately: `feat(cli): share host management operations with Android`.

**Acceptance:** PAR-01, PAR-02, PAR-03, PAR-05, PAR-10, PAR-12; prerequisites for PAR-13.

### Task 16 — Discover, adopt and hand off existing deployments

**Files:** New `src/installation_discovery.rs`, `src/import_plan.rs`, existing setup/registration/helper code, `data/AgentEndpointDiscovery.kt`, `core/LocalForwardPlan.kt`, onboarding and tunnel repositories.
**Produces:** Supported Linux ↔ Android adoption and recoverable continuation without original-client exports.

- [ ] Add fixtures for registered named instances, custom loopback Agent ports, supported unregistered configs, legacy `config.json`/custom paths, unknown schemas, duplicate host profiles and a new identity at an old IP. Verify read-only discovery changes no bytes, keys, tokens, pins or unit intent.
- [ ] Distinguish attach, scoped management registration and full supported adoption. Prepare an ownership/digest-bound change plan; preserve existing config and shared credentials, show required restart, and implement rollback/recovery only for resources actually changed. Third-party observe/attach does not acquire lifecycle ownership.
- [ ] Replace the fixed remote 18080 restriction only with a validated discovered Agent endpoint bound to the immutable SSH/host/instance context. Add `AgentEndpointDiscoveryTest` and forward-plan rejection cases for non-loopback, invalid/mismatched identity, wrong instance and unknown discovery output.
- [ ] Implement shared canonical metadata and optional explicit local aliases. Import reciprocal peer/tunnel identities; keep unmatched or unreachable sides partially discovered instead of inventing a match.
- [ ] Execute both interface directions plus lost-original-device recovery using server-discovered operation/workflow records. Ensure a returning stale client cannot race the new continuation, and secrets/session grants are established independently.
- [ ] Add actual configuration-file and service-resource drift cases, stale revision conflicts and two separate session/role checks. Do not infer a stronger established-tunnel revocation horizon from operator-session tests.
- [ ] Run scoped import/helper/API and Android tests; record supported layouts versus missing adapters. Commit: `feat(management): adopt and resume deployments across interfaces`.

**Acceptance:** PAR-02–PAR-12, TM-04, ON-02, ID-01.

### Task 17 — Close capability coverage and prove parity

**Files:** New `contracts/management-capabilities.json`, `tests/management_parity.rs`, Android `CrossInterfaceWorkflowInstrumentedTest.kt`, existing affected feature screens/CLI adapters and unified release checks.
**Produces:** An exhaustive official-operation coverage map and executable evidence, with remaining gaps explicit.

- [ ] Enumerate actual CLI, menu, Agent and Android capabilities at the integrated commit, including update/backup/restore, PKI/credentials, accounts/roles, Fleet and policy. Each row records capability/version, role, Linux entry point, Android flow, shared handler and test/evidence reference.
- [ ] Close missing official-operation paths with scoped implementation tasks before marking their rows complete. Android terminal access, a generic support-bundle button or a shell command in help text cannot substitute for the corresponding managed action.
- [ ] For any accepted destination-service module, add both lifecycle paths and accounts/configuration semantics it actually supports. A provider/protocol choice and its tests are separate work; do not infer an implemented panel or provisioning system from an engine catalog.
- [ ] Exercise same-release parity with actual Linux adapter requests and Android UI behavior against controlled Agent boundaries: equivalent plans, conflicts, permission denials, sibling isolation and resumable failures. Add pagination/recovery cases so an older operation outside the first page remains findable.
- [ ] Check that new shared contracts preserve affected existing Web behavior and official product/API version compatibility. A client/Agent version mismatch yields accurate supported/unsupported actions, not guessed fields.
- [ ] Record the remaining real-host journeys for Task 14. Passing fake/fixture tests alone cannot close PAR-14 or claim full fresh-server provisioning. Commit: `test(management): cover Linux and Android capability parity`.

**Acceptance:** PAR-01, PAR-10, PAR-11, PAR-13 and test-level evidence for PAR-14.

## 4. Acceptance coverage and handoff

| Spec criteria | Implementation tasks | Evidence boundary |
| --- | --- | --- |
| UX-01 | 8, 14 | Real Compose navigation, preserved existing feature paths. |
| ON-01–03 | 0, 7, 12, 13, 14 | Bootstrap/credential behavior, signed artifact failures, real supported-host path. |
| ID-01 | 0, 2, 9, 14 | Delayed-result, edited-profile and two-endpoint tests. |
| NS-01–03 | 2, 8, 14 | Injectable-clock freshness and independent UI state. |
| GEO-01 | 3, 7, 8 | Offline lookup, source/time, Unknown and override behavior. |
| EN-01–03 | 5, 8, 9, 10, 14 | Verified installation receipts and actual compatible catalog. |
| TW-01–07 | 1, 3, 4, 6, 9, 10, 14 | Topology/identity/idempotency tests plus public two-host traffic. |
| TM-01–04 | 3, 5, 6, 11, 14 | Sibling isolation, imported legacy preservation, partial/revision recovery. |
| DG-01 / API-01 | 1, 2, 12, 14 | Typed contract/error fixtures, real Agent RBAC and fresh evidence. |
| PL-01 / PL-02 | 4, 5, 7, 13, 14 | Explicit root/x86 and high-port scope; separate sudo/arm64 and scoped low-port evidence. |
| REL-01 | 14 | Exact-commit integrated CI and scoped real-host acceptance report. |
| PAR-01 / PAR-13 | 15, 17, 14 | Exhaustive official-operation coverage; every supported feature has usable Linux and Android paths. |
| PAR-02–03 / PAR-07–09 | 3, 7, 11, 16, 14 | Existing-install adoption, canonical metadata and both complete interface-switching journeys. |
| PAR-04–06 / PAR-12 | 1, 3, 9, 15, 16, 14 | Discoverable server-owned workflows, lost-device recovery, concurrent edits and live resource drift. |
| PAR-10–11 / PAR-14 | 1, 15, 16, 17, 14 | Independent authentication, role parity, same-product compatibility and exact-artifact evidence. |

The plan is ready for task-by-task execution after the in-flight identity correction is integrated. Full Linux/Android parity is a required product outcome; Tasks 15–17 and PAR-01–PAR-14 cannot be waived by shipping an Android-only slice. The service-module choice remains a separate capability specification with both-interface acceptance and does not delay the shared-state/transport foundation. Record necessary task adjustments with source evidence; do not weaken an acceptance condition by relabeling an unimplemented capability.
