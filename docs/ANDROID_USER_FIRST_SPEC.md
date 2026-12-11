# Android: a complete two-server workflow

**Status:** Product specification and proposed engineering contract; not an implementation or release claim.
**Date:** 2026-12-11.
**Source baseline:** main [4616c3882660dcc79460e3e4195104723bacc060](https://github.com/zarkmakerburg/BAFT-TUNNEL/commit/4616c3882660dcc79460e3e4195104723bacc060), plus Android [PR #755](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/755) at [2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa](https://github.com/zarkmakerburg/BAFT-TUNNEL/commit/2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa).
**Implementation plan:** [Android two-server workflow](superpowers/plans/2026-12-11-android-two-server-workflow.md).
**Cross-interface requirement:** [Full Linux and Android management](LINUX_ANDROID_PARITY.md), added from the owner's 2026-12-11 clarification.

## 1. Product outcome

A person with the app and SSH access to two supported servers can add both servers, prepare their Agents, choose an engine, create a tunnel, understand its actual condition, and manage or recover it inside the app. The supported happy path requires no terminal, copied Agent token, manually transferred certificate, or external installation tool.

The user supplies a recognizable display name, an IP address and password for each server. SSH port 22 and username root are defaults; username, port and key authentication are available under Advanced. First contact includes one clear in-app SSH fingerprint trust step. The app then prepares the Agent automatically and verifies authenticated access.

Two added servers appear as two dashboard nodes, independently of Fleet enrollment. Engines have their own destination. Choosing BAFT asks which saved server to install it on. Creating a tunnel starts with two saved servers and presents human roles, direction, compatible engines and ports before one concrete creation action.

The app must distinguish recorded configuration, running processes, authenticated Agent access, a connected tunnel, and verified data transfer. A country flag is descriptive information, not proof of network reachability.

### Full Linux and Android capability parity

Linux-first and Android-only users must have every official supported product capability for the same role, platform and product/API version. A Linux installation is discoverable and manageable in Android, and an Android-created deployment is manageable from the Linux CLI/menu. Neither direction requires reinstalling, regenerating working identities or exporting the first client's private database. An embedded terminal or a copied Linux command does not complete an in-app workflow.

The [parity contract](LINUX_ANDROID_PARITY.md) defines shared server-owned identities, configuration revisions/digests, canonical metadata and discoverable workflow receipts. The two interfaces use the same typed Agent/helper management core and existing transport/state. Client credentials, unsent drafts and device preferences remain local. Advanced official features are part of the coverage inventory; temporary missing paths remain explicit implementation work, not a permanent reduced mobile edition.

### Supported starting scope

The existing bootstrap and external BAFT engine support Linux x86_64 with root SSH access. This specification completes that path first. Sudo users and arm64 require the separate implementation work in section 9; they must not be enabled by changing a label. A reachable SSH service, suitable server networking and an application service at the selected destination are inputs to a usable tunnel. When one is missing, the app identifies the missing condition and preserves the setup for correction.

**Destination-service boundary:** the recommended product path combines managed provisioning of a supported service with reuse of an existing service. The owner's parity clarification requires equivalent Linux and Android paths for whichever service capabilities enter the official product; it does not select a proxy core, panel, protocol or account model. The current transport work includes service detection and editable target/remediation. Provisioning needs a separately specified service module, lifecycle and acceptance cases before either interface can claim complete fresh-server application setup. This module boundary does not block the identity, shared-state or transport work.

## 2. Navigation and product language

There are at most five top-level destinations. Details, creation flows and expert tools are nested within them.

| Destination | Persian label | Responsibility |
| --- | --- | --- |
| Dashboard | داشبورد | Every saved server, recent tunnel health, pending work and actionable failures. |
| Servers | سرورها | Add, rename, connect, recover, import from and remove saved server profiles. |
| Engines | انجین‌ها | Browse engine purposes and capabilities; select target servers for installation or maintenance. Optional subtitle: موتور اتصال. |
| Tunnels | تونل‌ها | Create, inspect, edit, stop, start, delete and recover paired tunnels. |
| More | بیشتر | Settings, accounts, activity, release information, redacted diagnostics export and expert tools. |

An engine catalog can be browsed without a selected server. Selecting a server changes the installation facts shown for that server, not the catalog's identity or navigation. Existing Operator account and Fleet features remain accessible under More or server details. Moving them must preserve their behavior and tests from #755 and the base app.

Names are first-class: the add form includes a visible, editable suggested name such as “Server 1”; blank names are rejected. Names can contain Persian and are presentation metadata. Stable profile IDs, host identities and tunnel instance IDs never derive from a display name. All status colors have text and accessible descriptions; reduced-motion settings disable the online pulse.

## 3. Adding and preparing a server

The primary button is **Add and prepare server / افزودن و آماده‌سازی سرور**. Its nearby description says the app will connect and install or reuse the Agent. This action authorizes the displayed preparation; a second generic install confirmation is not part of the supported happy path.

The sequence is:

1. Validate the name, IP, SSH port and authentication fields; create a stable local profile ID and seal credentials.
2. Connect over SSH. Display and persist a new host fingerprint after the user's first trust decision. A changed fingerprint blocks the connection and offers an explicit identity-recovery flow; never silently replace it.
3. Read account privilege, OS, architecture, service and installation facts. Missing or malformed probe output means Unknown. It is not evidence that installation is absent.
4. Reuse a healthy Agent, discovering its validated per-instance loopback address instead of assuming port 18080. Discover supported existing configs and instances before installation. If the service is installed but stopped or broken, present the observed condition and offer its scoped repair/start action. Install automatically only when absence and platform support are established. Agent-less and legacy configurations use the reviewed adoption path in the parity contract; they are not a fresh-install signal.
5. Run the supported verified installer, with bounded, redacted stage output. Retrieve the token over the pinned SSH session and seal it locally. No token-paste screen is required on this path.
6. Check the service, loopback HTTP health and an authenticated Agent request. Health alone does not establish Online. Store the response against the captured profile and connection generation.
7. Refresh capabilities, inventory and country information. Show the server immediately with its actual state even if one optional lookup is unavailable.

A failed step offers Retry, Edit connection details and View details without losing the saved name or prior successful stages. Retry first observes the server and any durable operation receipt; it does not blindly reinstall. Leaving a screen or rotating the device does not change the operation target.

Attaching to a Linux-created deployment preserves its keys, engine pins, configuration and canonical names. New local connection profiles authenticate independently. Missing access to the other endpoint leaves the pair partially discovered rather than assigning a peer by name or country.

### Country inference

Attempt country lookup from the validated public SSH address using an explicitly supported offline database path. Store country code, source and observation time separately from the user's override. Use a normalized ISO country code for flags; absent data, private addresses and invalid results produce **Unknown / نامشخص**.

The current Agent's `/v1/geo` looks up its outbound interface address and a configured peer with an optional offline DB-IP database; it does not establish the country of the public SSH address. The new workflow therefore needs address-aware lookup and managed database provisioning, or a validated offline lookup implementation in the app. The implementation plan selects the server-side offline database path. No public IP is silently submitted to an unrelated online geolocation service. Users can edit or clear an override at any time. An override wins for display but never changes routing or security decisions.

## 4. Dashboard and independent node state

Each saved profile has its own connection, credential scope, Agent observations, installation progress, catalog, diagnostics and last-attempt timestamps. A single global selected server must not own these facts. An asynchronous result is accepted only for the same stable profile ID and connection generation that started it; changed credentials or host pins invalidate older work.

**Proposed UI defaults:** poll saved nodes every 30 seconds while the dashboard is foregrounded, with at most two probes in flight and a 90-second freshness window. These are tunable product defaults, not existing behavior or a network guarantee. Use an injectable clock and monotonic elapsed time while running. After process restart, stored live observations start stale until refreshed. Backgrounding stops the foreground polling schedule; elapsed observations still expire.

| Evidence | Display | Visual treatment |
| --- | --- | --- |
| A recent authenticated Agent response | Online / آنلاین | Pulsing green, or steady green with reduced motion. |
| Setup mode answered authentically | Online · setup needed | Green reachability indicator plus explicit setup-needed label. |
| A recent connection attempt failed | Unreachable / در دسترس نیست | Dark red with last attempt and reason. This describes the app's observation, not proof the host is powered off. |
| A recent 401 response | Authentication required | Distinct text and recovery action; no online pulse. |
| A 403 response | Permission required | Preserve connection facts and explain the denied operation. |
| Probe incomplete, never checked, unsupported payload or expired evidence | Unknown or Stale / نامشخص or نیازمند بررسی | Neutral; last successful time may remain visible as historical information. |
| Connection or preparation in progress | Connecting, Checking or Installing | Progress by named stage. No fabricated percentage. |

New failure evidence takes precedence over an old successful response. SSH connectivity alone is not Online. Node Online does not imply tunnel health. The tunnel card has separate states such as Configured, Starting, Connected, Verified, Degraded, Stopped and Unknown, each backed by its own observations and times.

## 5. Independent, modular engines

Every engine card explains its purpose in plain language, maturity, supported directions, platform, installation state and the reason an action is unavailable. The installed engine is prominent on a server and in the tunnel wizard. Unknown inventory must not be rendered as “not installed.”

| Engine | Verified baseline capability | Product presentation |
| --- | --- | --- |
| tcp-tls | Built into BAFT-TUNNEL; Direct supported; Reverse is Preview. | General TLS tunnel. “Included with Agent”; no separate fake download action. |
| noise-tcp | Built in; experimental; Direct only. | Noise-based tunnel; experimental badge and explicit direction limit. |
| baft | Separate pinned engine; Preview; Direct only; Linux amd64 store support. | BAFT engine description, version/digest verification and target-server chooser. Reverse unavailable with the real reason. |

Tap BAFT → engine detail → **Install on server / نصب روی سرور** → choose one or more eligible saved servers. Show each server's independent readiness. The app connects, installs missing Agent prerequisites if the original preparation flow needs recovery, installs the exact compatible engine artifact, verifies the installed digest and refreshes inventory. An installation request never accepts a user-supplied shell command or arbitrary binary URL.

The server owns capability and installation truth. The current `guided_setup.available` flag is not a general “installed” boolean and does not mean the Android automatic pairing path supports that engine. New inventory must distinguish bundled, verified installed, absent, incompatible, unsupported platform, verification failed and unknown.

During tunnel creation, an engine missing on either endpoint is greyed but has **Install and continue / نصب و ادامه** where installation is supported. The draft survives this detour. An unavailable direction or platform is disabled with its reason, not disguised as an installable dependency.

Installing or repairing an engine must preserve configurations already pinned to a different digest. The first delivery supports install, verify and repair of a requested compatible digest. Update, rollback and removal are exposed only with backend capability and reference checks; an engine used by another tunnel cannot be removed silently. Existing store primitives alone are not evidence of a safe multi-tunnel upgrade workflow.

## 6. Two-server tunnel creation

### Human roles and actual direction

Start with **Create tunnel / ساخت تونل** and select two different saved servers. Reject two profiles that resolve to the same authenticated host identity for this two-host flow. Show display name, IP, country suggestion and fresh state for each.

Use **User entry / ورودی کاربران** and **Service server / سرور سرویس** as the main role labels. The person can swap them. An Iran/non-Iran country pair may suggest Iran as entry, but the suggestion is editable and labeled as a country-based suggestion. Unknown or equal countries do not cause a fabricated topology decision.

| Direction | Entry server | Service server | Transport requirement |
| --- | --- | --- | --- |
| Direct | `forward`; accepts user connections and dials the peer | `serve`; listens for the tunnel and connects to its service | Entry must reach the service server's tunnel listener. |
| Reverse | `serve`; listens for the tunnel and accepts user connections | `forward`; dials entry and connects to its own service | Service server must reach entry's tunnel listener. |

Reverse is offered only when both discovered engines and the new orchestration contract support it; the current eligible engine is tcp-tls with a Preview label. A probe cannot prove a proposed listener is unreachable merely because no listener has been created yet. Distinguish “not yet testable” from an observed failure, and check actual reachability after staged preparation.

### Wizard sequence

1. **Servers and roles:** choose endpoints, names and entry/service roles.
2. **Direction:** explain which server must accept the interserver connection; show the compatible options and actual reachability evidence.
3. **Engine:** intersect both servers' capabilities, supported direction and orchestration capability. Offer missing-engine installation without resetting the draft.
4. **Ports:** ask for the public user port and interserver transport port. Also show the destination service port explicitly, defaulting to the user port only as an editable suggestion.
5. **Check and review:** show the exact endpoints, public bind exposure, service target, engine, direction and any required installation. Validate both plans and display concrete blocking failures.
6. **Create:** perform the recoverable two-node operation. Show per-node stages, then the observed configuration, process, connection and data-path results.

### Port contract

These are three semantic fields, not three names for the legacy `service_port`:

| Field | Meaning | Required validation |
| --- | --- | --- |
| `user_ingress` | Entry address/bind and public user port | Explicit public IPv4 bind for the first delivery; no claim of public access from a loopback listener. Probe the actual binding scope. |
| `transport_listener` | Address and interserver port on whichever node is `serve` | Listener ownership, collision and peer reachability; never infer a public address from a private outbound interface address. |
| `service_target` | Service address and port on the service server | First delivery uses a local loopback service target; check service availability and show the destination clearly. |

The fields can share a number when they are on different hosts or nonconflicting sockets. Reject actual bind conflicts, including wildcard versus specific-interface collisions. For the supported initial path, user/transport ports remain 1024–65535, matching the existing setup restriction. Later support for common public ports such as 80/443 requires a separately advertised privileged-bind capability and tested service-unit configuration; a UI-only relaxation is insufficient. The proposed v2 local service target accepts ports 1–65535 because connecting to an existing service is distinct from binding a privileged listener. Keep the Agent unprivileged; any low-port grant is narrowly scoped to the tunnel service that needs it.

The existing setup generator binds user ingress to `127.0.0.1` and uses one `service_port` for entry and target. Public binding and separate port fields are therefore backend changes, not wording changes in Android. Preflight must understand direction, check the proper host/role, and repeat necessary checks when applying to handle races. Firewall state remains Unknown unless observed through an implemented, permitted mechanism.

### Pairing, readiness and recovery

Private identity keys stay on their servers. The app coordinates public bundles and one-time pairing proof over pinned, authenticated channels. The backend binds the engine, identity profile, endpoints, direction and desired-plan digest into the pairing transaction. Approval verifies that the offered peer is the chosen other server; a nonce by itself is not an identity match.

Persist a workflow ID, per-node operation IDs, immutable desired plan and stage receipts before issuing a mutation. Reuse the same idempotency key after a timeout or app restart. The two hosts cannot be treated as one atomic database: if one side succeeds and the other fails, show both outcomes and offer Resume, Retry failed side, or Remove created side. Never declare completion from one successful API response.

Creation can end at **Configured; verification pending** if evidence is insufficient. **Verified** requires supported data-path evidence with a timestamp. BAFT traffic counters and end-to-end status are currently Unknown; the app cannot invent them. An existing application service is checked, not silently replaced by a different workload.

## 7. Tunnel management, import and troubleshooting

The list groups a managed pair under one stable server-recorded tunnel ID, regardless of its originating interface, and shows both endpoint instances, engine, direction, public entry, service target, operation state and freshness. Several tunnels can share a server without sharing mutable configuration or credential directories.

| Action | Required behavior |
| --- | --- |
| Start / Stop / Restart | Target the selected instance on the intended node(s); show per-node outcomes and retry only the unfinished operation. Unrelated tunnels keep their prior state. |
| Rename | Update display metadata without changing host identity, instance or credentials. |
| Edit peer or ports | Produce a new two-node plan revision, preflight it, display its concrete change and apply with receipts/rollback. A change invalidates old review and verification. |
| Change engine or direction | Reuse the wizard as a replacement/reconfiguration flow with explicit cutover and rollback; do not rewrite identity material under a running configuration. |
| Delete tunnel | Review the two endpoints and names, remove only the selected pair's resources, retain partial-success receipts and offer retry on the failed side. Show “removed on A; pending on B” when appropriate. |
| Remove saved server | Remove local profile access after explaining attached/pending items. It is a different action from uninstalling Agent or deleting remote tunnels. |
| Uninstall Agent | Separate explicit maintenance action, advertised only when an implemented backend can check dependencies and report affected management access. Not a side effect of removing a profile. |
| Import existing tunnel | Discover public inventory, display unpaired instances, and attach only when tunnel/peer identities and configuration agree. Never pair records merely because names or countries resemble one another. |
| Recover after reconnect or app restart | Reconcile durable operations and remote inventory before repeating mutations; retain unresolved work even if a screen or profile selection changes. |

Shared canonical names and country overrides use versioned server metadata; optional personal aliases are explicitly local. Every edit checks both the expected revision and live resource digest under the shared operation boundary, including drift from manual Linux edits. A stale draft receives a conflict and a refresh/review path. Supported official CLI/menu actions use the same validation, receipts and resource ownership as Android.

Diagnostics start with the user's symptom and a targeted test: SSH/Agent access, permissions, engine verification, correct listener/service port, peer reachability, secure channel, identity, session, data path or supported integrity verification. Show the latest test time, observed evidence and a direct action such as Retry connection, Refresh token through SSH, Install engine, Edit port or Resume setup.

Saved diagnostic reports remain historical until refreshed. A prior `verified_unix` does not make a new run successful. Unsupported tests display Unsupported, not Failed or Passed. Exports redact passwords, tokens, private keys, one-time codes and authentication headers. A local check cannot certify a cloud provider firewall; display the exact unreachable port without claiming it was opened.

## 8. Audited existing contracts and missing work

These are source facts at the pinned baseline, not promises inferred from screen names.

| Capability | Existing implementation | Missing for this specification |
| --- | --- | --- |
| SSH trust and bootstrap | Strict host-key checking, sealed profile storage and a root installer flow already exist. The install runs from a separate confirmation flow. [A1] [A2] | Automatic onboarding orchestration, Unknown probe handling, per-profile targeting and reliable restart recovery. |
| Independent server state | #755 still has selected-server/global connection, Agent, engine and diagnostic state. [A3] | Stable profile/connection-generation ownership first; independent observations and bounded sessions. |
| Engine discovery | `GET /v1/engines`, contract version 1, with dynamic BAFT store checks. [B1] [B2] | Explicit per-host installation states and a privileged, pinned artifact installation operation. |
| Engine installation | `engine_store::install/check/verify_current/resolve_for_launch/rollback` and installer `--baft-engine` support verified local artifacts. [B3] | Acquisition matched to the installed product, API/helper operation, durable receipts and in-use digest checks. No install API currently exists. |
| Host tunnel inventory | `GET /v1/host/tunnels` returns instance/current/configured/agent_listen/active/sub/enabled; sibling addresses are loopback-filtered. [B4] | Detailed safe inventory, identity and explicit multi-instance mutation scope. Optional rich Kotlin fields are not server-published facts. |
| Current-instance management | `POST /v1/tunnel/lifecycle` takes action/confirm/idempotency_key. Edit takes peer_host/backups; remove takes confirm_name. [B5] | Arbitrary selected-instance control, pair-level coordination, port edits and revision/cutover handling. |
| Setup | `/v1/setup/plan`, `preflight` and `apply` exist; apply is scoped to the Agent's own instance/config directory. [B6] | Host manager, per-instance isolation, separate ports, public ingress and direction-correct preflight. |
| Automatic pairing | `/v1/pair/offer`, `accept`, `approve` and `status` exist in setup mode. Bodies deny unknown fields. Pair plans hardcode tcp-tls. [B7] | Engine-aware identity, durable idempotency, selected-instance addressing and status surviving the configured-mode transition. Adding engine fields to today's body is invalid. |
| Identity profiles | The current pairing CA uses `urn:baft-tunnel:node:`; BAFT requires `urn:baft:node:`. PKI helper already has explicit profiles. [B8] | Correct profile selection/binding before certificate issuance; tested BAFT orchestration. |
| Public user traffic | Generated user listeners are loopback; one service port also supplies the target. [B9] | Explicit public ingress and independent service target fields through config, pairing, validation and tests. |
| Country | Optional offline DB-IP lookup reports local/peer country or Unknown. [B10] | Public-SSH-address lookup, database provisioning/refresh, source/time and editable overrides. |
| Diagnostics | `GET/POST /v1/diagnostics` and `POST /v1/verify` exist for configured instances; setup returns conflict. [B11] | Per-instance routing, fresh reports, typed error propagation and coordinated pair diagnostics. |
| Android wizard | #755 adds draft/pair request models and catalog/diagnostic screens. Its new API read methods collapse exceptions to null. [A4] [A5] | Actual two-session coordinator, persistence, full request methods, error distinctions and reviewed UI flow. |

### Existing request and authorization details

All Agent traffic stays on a local SSH forward to a loopback Agent address. `GET /v1/health` is unauthenticated; it is not a readiness or identity test. Other relevant routes require the owner token or an authorized operator session.

| Existing route | Request / scope | Minimum role |
| --- | --- | --- |
| `GET /v1/status`, `engines`, `host/tunnels`, `geo`, `operations` | Read current Agent/host observations | Viewer |
| `POST /v1/pair/offer` | `name, service_port, tunnel_port?, host?, direction?, confirm`; setup mode | Owner |
| `POST /v1/pair/accept` | `code, confirm, location?`; setup mode | Owner |
| `POST /v1/pair/approve` | `approve, nonce`; setup mode | Owner |
| `GET /v1/pair/status` | Pair progress only while setup routes are active | Viewer |
| `POST /v1/setup/plan` or `preflight` | Engine, role, direction, identities, legacy ports, peer/config/instance fields | Administrator |
| `POST /v1/setup/apply` | `stage, confirm, idempotency_key, plan, bundle?, checksum?` | Administrator |
| `POST /v1/tunnel/lifecycle`, `edit` or `remove` | Current-instance bodies described above | Administrator |
| `GET /v1/diagnostics` | Stored report; not fresh merely because it was returned | Viewer |
| `POST /v1/diagnostics` | Run checks for the current instance | Operator |
| `POST /v1/verify` | `idempotency_key` only; explicit supported integrity operation | Operator |

Role mapping is defined in [B12]. Existing idempotency keys are 8–64 characters from letters, digits, underscore and hyphen. The new workflow must retain compatible key validation.

## 9. Required new backend contract

**Everything in this section is proposed. These routes and schemas do not exist at the audited baseline.** Implement and test the Agent/helper contract before connecting corresponding write actions in Android. Existing v1 consumers continue to work; a missing v2 contract leaves the app in an honest compatibility mode with supported v1 reads and current-instance actions.

### Proposed versioned host surface

| Proposed route | Typed responsibility |
| --- | --- |
| `GET /v2/host` | Contract version, stable host ID, platform, operation capabilities, detailed instances and verified engine inventory. Optional validated `address` query supplies the public SSH IP for offline country lookup. |
| `POST /v2/host/engines/{engine}/install` | Install/repair a server-approved compatible release/digest; confirm + durable idempotency key. No arbitrary URL, shell or path. |
| `POST /v2/host/tunnels/{instance}/prepare` | Validate and stage a new or revised `DesiredTunnel`; return immutable plan digest, instance scope and observations. |
| `POST /v2/host/tunnels/{instance}/pair` | Typed offer/accept/approve actions bound to a prepared plan, engine identity profile and workflow; Owner authorization. |
| `POST /v2/host/tunnels/{instance}/commit` | Activate a prepared, mutually identified revision; compare the plan/config revision and return an operation receipt. |
| `POST /v2/host/tunnels/{instance}/manage` | Allowlisted start/stop/restart/remove/abort-preparation actions with target and expected revision. Reconfiguration uses prepare/pair-if-needed/commit. |
| `GET/POST /v2/host/tunnels/{instance}/diagnostics` | Read or run a scoped report; POST distinguishes normal checks from explicitly requested supported integrity verification. |
| `GET /v2/host/operations/{operation_id}` | Durable operation detail, including interrupted/partial outcomes, available in setup and configured modes. |

The [parity contract, section 6](LINUX_ANDROID_PARITY.md#6-proposed-contract-additions) also requires bounded operation/workflow discovery, server-recorded workflow manifests, metadata revisions and explicit adoption preparation/commit. Looking up a locally remembered operation ID alone is insufficient: a fresh phone or Linux client must be able to find submitted work after the original client's local data is lost.

The host surface is still served over the existing management listener and pinned SSH loopback forward. It must use a narrow privileged helper and explicit resource scopes, not give the HTTP process general root or shell rights. Reuse existing setup, engine-store, operation-ledger and control-helper primitives where they fit. Linux adapters call the same typed management core; no parallel management service, state database or public management port is introduced.

The contract records:

- `DesiredTunnel`: workflow ID, tunnel ID, display name, expected configuration revision, two stable host/node identities, engine/protocol/direction, instance, entry/service role, explicit public peer address, `user_ingress`, `transport_listener` and `service_target`.
- `PreparedTunnel`: canonical desired-plan digest, server-generated operation ID, required engine digest, identity profile, local staged-resource manifest and current preflight observations. Changed draft values invalidate preparation.
- `HostOperation`: immutable target/command/body digest, idempotency key, state, named stage, timestamps, safe evidence, resource receipt and recovery actions. Same key + same body replays; same key + different body conflicts. Reboots and uncertain responses never become success by default.
- `HostInventory`: safe instance details with config revision, engine/direction/ports/peer identities, reachability timestamps and verified installation facts. No tokens, private keys or full secret-bearing configuration.
- `HostWorkflow`: server-owned safe plan references, participant identities, immutable step keys, per-host receipts and authorized continuation state, discoverable independently of the original client. Each host remains authoritative for its own resources; partial peer recording and client-dependent pending steps remain explicit.

New instances use distinct validated instance IDs and separate credential/staging directories beneath managed roots. Preserve existing legacy paths when importing; do not migrate or delete a shared credential directory just because one instance is removed. A root helper validates all names, paths, roles, supported engine/direction combinations, plan digests and expected revisions independently of Android.

### Identity and platform prerequisites

The first engineering change is the ViewModel/session identity correction already in progress: bind every response, credential, pending trust decision and mutation to its original profile/connection generation. The new coordinator must be built on that corrected boundary.

For root x86_64 bootstrap, retain release signature and artifact-digest verification before installation; a signature failure is a blocking installation failure. For non-root support, add a typed privileged executor that detects usable sudo, supports a securely supplied sudo password when needed, and never writes secrets to command arguments, logs or stored command text. Do not infer root privilege from a successful ordinary SSH connection.

For arm64, publish and verify signed product and engine artifacts with the correct platform manifests; add installer selection, CI coverage and real supported-host evidence. The current external BAFT manifest/store is Linux amd64 only. The app may support a subset of engines on a new architecture only when the discovered contract reports that subset accurately.

## 10. Acceptance criteria

These are behavioral acceptance criteria for the finished feature. They are not claims that the current branch passes.

| ID | Required observable outcome |
| --- | --- |
| UX-01 | Exactly five or fewer top-level destinations; Engines is usable without first selecting a server. Existing account/Fleet tools remain reachable. |
| ON-01 | Adding each supported fresh server with name + IP + password completes trusted SSH, verified Agent preparation, token retrieval and authenticated status inside the app. |
| ON-02 | Existing running Agent is reused; stopped/broken/Unknown probes do not trigger blind reinstall. Retry reconciles actual state. |
| ON-03 | First fingerprint trust is one explicit in-app step; mismatch blocks; passwords/tokens/keys never appear in UI logs or exports. |
| ID-01 | Switching, editing or removing profiles while requests are delayed never attributes a response or mutation to another server. Rotating credentials invalidates old work. |
| NS-01 | Two saved profiles produce two dashboard nodes without Fleet enrollment; one node's failure or install progress does not change the other's state. |
| NS-02 | Fresh authenticated success is green; recent unreachable is dark red; unknown/stale is neutral; 401/403 are distinguished. Cached success cannot override a new failure. |
| NS-03 | TTL expiry, backgrounding and app restart remove the online claim appropriately. Status includes time/text and respects reduced motion. |
| GEO-01 | Valid available offline country lookup creates an editable suggestion; missing/private/invalid results stay Unknown. Override changes no topology or reachability fact. |
| EN-01 | Engine detail gives purpose, maturity, direction, platform and per-server installation facts; bundled engines are labeled included. |
| EN-02 | BAFT installation asks for targets, checks signatures/digests and platform, records receipts and resumes the retained tunnel draft. |
| EN-03 | Missing, unsupported, incompatible and unknown are distinct; neither failed verification nor an absent contract is shown as installed. Existing pinned tunnels survive install/repair. |
| TW-01 | Two distinct authenticated host identities are selected; editable entry/service roles and Direct/Reverse mapping match the actual generated topology. |
| TW-02 | Unsupported engine/direction combinations are rejected by Android and the backend; tcp-tls Reverse remains Preview. |
| TW-03 | Public user port, transport port and service target are explicit independent fields; generated binds/targets match review on both nodes. |
| TW-04 | Port collisions, bind races, missing service and real reachability/identity failures block the relevant stage with a recoverable explanation. |
| TW-05 | Correct engine identity profile is bound before key/certificate creation; private keys stay on the servers; mismatched peer or approval proof is refused. |
| TW-06 | Double-tap, lost response, app death and reconnect replay the same operation safely; changed bodies conflict; draft edits invalidate the reviewed plan. |
| TW-07 | Partial pair success is visible per endpoint with Resume/Retry/Cleanup; no one-sided success is labeled a completed verified tunnel. |
| TM-01 | Two or more tunnels on one server have isolated configuration/credentials/operations; actions on one leave sibling resources unchanged. |
| TM-02 | Edits produce a reviewed revision or replacement; failure records rollback/partial outcome; old verification is invalidated. |
| TM-03 | Pair deletion reports both outcomes and retries only unfinished work. Removing a profile does not silently delete tunnels or uninstall Agent. |
| TM-04 | Imported legacy instances remain intact; pairing requires matching identities and configuration; ambiguous records remain unpaired. |
| DG-01 | Diagnostic freshness and tier evidence are visible; historical verification is not reused as current success; unsupported integrity/BAFT evidence stays Unknown or Unsupported. |
| API-01 | 401, 403, unsupported route/version, conflict, rate limit, malformed body, timeout and network loss remain distinguishable across backend, repository and UI. |
| PL-01 | Root x86_64 supported path passes; unsupported sudo/architecture cases are explained before mutation. Sudo/arm64 ship only with their own signed artifacts and acceptance evidence. |
| PL-02 | Public 80/443 remain unavailable until the discovered low-port capability is implemented and tested. Grant only required listener privilege, keep Agent unprivileged, and verify collision, denial and rollback behavior. |
| REL-01 | Contract fixtures, backend behavior tests, Android unit/lint/build and app-recreation tests pass; real two-host results demonstrate the specific advertised combinations. |

Release evidence must distinguish emulator/fake-Agent tests, real-host results and pre-existing engine acceptance. Do not claim the full workflow from a successful APK build or a screenshot. The implementation plan maps these IDs to concrete work and evidence.

Full product completion additionally requires **PAR-01–PAR-14** in the [Linux/Android parity contract](LINUX_ANDROID_PARITY.md#8-acceptance-criteria): both creation directions, independent adoption, cross-interface continuation, concurrency/drift handling, complete capability coverage and same-release evidence. The Android-only criteria above are not a substitute for those cases.

## Source references

- **[A1]** [SSH pinning and loopback forwarding](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/android/operator-app/app/src/main/java/io/baft/operator/ssh/JschSshClient.kt#L190-L250).
- **[A2]** [Agent probe and installer commands](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/android/operator-app/app/src/main/java/io/baft/operator/core/AgentInstaller.kt#L7-L107), [PR install orchestration](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa/android/operator-app/app/src/main/java/io/baft/operator/ui/OperatorViewModel.kt#L643-L800).
- **[A3]** [Selected/global ViewModel state](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa/android/operator-app/app/src/main/java/io/baft/operator/ui/OperatorViewModel.kt#L135-L185), [connect path](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa/android/operator-app/app/src/main/java/io/baft/operator/ui/OperatorViewModel.kt#L281-L325).
- **[A4]** [Pair request and wizard models](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa/android/operator-app/app/src/main/java/io/baft/operator/core/GeoTunnel.kt#L49-L161), [new API reads](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa/android/operator-app/app/src/main/java/io/baft/operator/agent/AgentApiClient.kt#L62-L98).
- **[A5]** [PR API contract and stated gaps](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa/docs/ANDROID_OPERATOR_API_CONTRACT.md), [host tunnel model](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/2fe3a3f5adb6b450cd0872d96b2bc973fce62aaa/android/operator-app/app/src/main/java/io/baft/operator/core/TunnelManagement.kt#L13-L35).
- **[B1]** [Engine capabilities and direction model](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/capabilities.rs#L14-L145).
- **[B2]** [Dynamic BAFT engine-store check](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L4433-L4452).
- **[B3]** [Platform and store verification](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/engine_store.rs#L23-L145), [local engine installer hook](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/scripts/install.sh#L378-L385), [pinned manifest](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/release/engine-manifest.json).
- **[B4]** [Host tunnel inventory](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L5466-L5525).
- **[B5]** [Current-instance lifecycle](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L3250-L3364), [edit/remove bodies and flow](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L3366-L3528).
- **[B6]** [Plan/preflight contract](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L1910-L2261), [apply and instance gate](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L2453-L2554).
- **[B7]** [Pair request bodies and routing](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L1582-L1738), [hardcoded engine in pair plan](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/pair_flow.rs#L171-L198).
- **[B8]** [Pair CA identity prefix](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/pair_ca.rs#L20-L28), [BAFT identity URI](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/baft_engine.rs#L83-L105), [PKI identity profiles](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/pki_helper.rs#L58-L86).
- **[B9]** [Setup request and generated sockets](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/setup.rs#L58-L80), [bind/target generation](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/setup.rs#L136-L256).
- **[B10]** [Offline country lookup and outbound-address behavior](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/geoip.rs#L89-L146).
- **[B11]** [Diagnostics read and run](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L5553-L5905), [integrity request body](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L4122-L4126).
- **[B12]** [Route authorization roles](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/operator_auth.rs#L82-L159), [bootstrap platform restriction](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/scripts/quick-install.sh#L190-L205).
