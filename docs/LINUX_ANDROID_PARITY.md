# Linux and Android: full management of the same deployment

**Status:** Required product outcome and proposed engineering contract; current implementation does not yet meet this contract.
**Owner clarification:** 2026-12-11. A Linux-first user and an Android-only user must both have all product capabilities, and a deployment started in either environment must remain manageable in the other.
**Baseline:** main `4616c3882660dcc79460e3e4195104723bacc060`; Android additions in #755 and the separate identity prerequisite in #761 must be reconciled before implementation.
**Related:** [Android workflow](ANDROID_USER_FIRST_SPEC.md), [implementation plan](superpowers/plans/2026-12-11-android-two-server-workflow.md), [unified product policy](architecture/unified-product-and-release-policy.md).

## 1. Product promise

BAFT-TUNNEL is one product with complete Linux and Android management paths. A user may install and operate through the Linux CLI/menu, through Android alone, or alternate between them. Switching interfaces does not create a new deployment, require reinstallation, regenerate working tunnel identities, or discard existing users, services or configuration.

Parity means the same supported operation, result, validation, authorization and recovery behavior for the same product/API version, server platform, engine and operator role. The interface may differ: a Linux command can accept flags and emit structured output, while Android presents understandable forms and progress. An embedded terminal, copied command, pasted token or external panel is not completion of the Android path. Conversely, an Android-only operation is a parity defect in the official Linux tools.

All existing official capabilities are in scope for the capability inventory, including advanced features; an implementation milestone can remain incomplete, but cannot call its omissions a permanent mobile limitation. Actual engine/platform limitations and Preview maturity remain the same in both interfaces. Device-specific presentation such as animation or a biometric unlock prompt is not a separate server-management capability.

This extends the existing one-product policy. Reuse the existing Agent, management transport, state layout, privileged helpers and release cycle. Do not add a parallel management daemon, backend, database or public management port to implement parity. Existing Web consumers of shared contracts must continue to pass their compatibility checks.

## 2. Capability coverage

The implementation must maintain an operation-level coverage manifest. These groups are the minimum review checklist; they do not replace the inventory of existing CLI, menu, Agent and Android operations.

| Capability group | Linux path | Android path | Shared completion condition |
| --- | --- | --- | --- |
| Fresh-server preparation | Verified installer plus CLI/menu setup | Add server with name and SSH credentials; automatic preparation | Same supported installation, identity and authenticated inventory. |
| Existing deployment | Discover/select an existing host and instance | Add server, discover and attach to existing installation | Existing resources remain intact; no mandatory reinstall or rekey. |
| Engines | Explain capabilities; install, verify and supported maintenance | Independent catalog, target chooser and the same actions | Same version/digest, dependency checks and operation receipts. |
| Tunnels | Create, list, start, stop, restart, edit and remove pairs/instances | Complete wizard and management screens | Same plans, ports, supported directions, identity checks and revisions. |
| Diagnostics and recovery | Structured status, reports, logs and resumable operations | Understandable status, reports, logs and recovery actions | Same server evidence; observation time and vantage point remain explicit. |
| Updates and backup/restore | Existing supported commands, with scoped plans | Equivalent reviewed in-app actions | Same artifact verification, ownership, secret protection and recovery rules. |
| Credentials, PKI and access | Supported credential/account/role lifecycle | Equivalent authorized account and credential controls | Same policy and audit boundary; secrets stay in their designated stores. |
| Fleet, policy and other advanced features | Preserve existing official operations | Corresponding usable in-app controls | Every supported operation has a mapped path and behavior evidence. |
| Destination-service modules | Manage a supported module or attach an existing service | Same module lifecycle or existing-service path | Same service configuration and account behavior where that module supports it. |

The previous managed-service recommendation remains a product proposal: the parity clarification does not select a proxy core, panel, protocol or account model. Whichever service module is accepted must satisfy both interfaces. Until a managed service is implemented, a tunnel to an existing service must be described as that narrower capability; it is not proof of complete fresh-server application provisioning. A server-management app also does not by itself implement a VPN client for the phone.

## 3. Server-owned state and local preferences

The servers are authoritative for deployed resources. Android and Linux clients keep caches and drafts, then reconcile them with authenticated inventory. Neither client becomes a required permanently running coordinator for an already active tunnel.

| Data | Authority and switching behavior |
| --- | --- |
| Host/deployment/tunnel/service identity and resource ownership | Persist on servers. Match authenticated stable identities and reciprocal peer records; names, countries and IPs alone are insufficient. A host replaced at the same IP is a different identity until explicitly recovered. |
| Desired configuration, engine pins and resource manifests | Persist on the owning server with a revision and canonical digest. Both interfaces read and mutate the same records. |
| Canonical display name and country override | Versioned server metadata once registered with the Agent; Fleet membership is not required. The onboarding name seeds the canonical name for a fresh host; attaching to an existing host preserves its canonical metadata. Optional device-only aliases are labeled as local. |
| Workflow and operation records | Durable, discoverable on the involved hosts, with workflow/tunnel IDs, peer host/instance IDs, reviewed plan digests, stages, per-host receipts and authorized recovery actions. |
| Runtime and diagnostic observations | Timestamped observations with source/vantage and reason. Different clients may observe different reachability; shared configuration does not require pretending their online indicators are identical. |
| SSH pins, passwords, operator sessions and local unlock material | Stay in each client's protected store. A second interface authenticates independently to each host; discovery never copies another device's credentials. Server-side revocation remains enforced. |
| Unsubmitted drafts, ordering, theme and accessibility | Local unless deliberately saved as a server-side prepared workflow. A new device can recover submitted work, not an unsaved local form. |

Safe inventory must not expose private keys, raw secret-bearing configuration or credentials. Backup/restore is a separate authorized operation with its own protected artifact and restore plan, not an excuse to put secrets in discovery responses. Restoring onto a different host requires identity reconciliation rather than cloning a trusted host identity silently.

## 4. Adopting an installation made on Linux

After pinned SSH authentication, discover actual installation facts before deciding what to install. Resolve published Agent addresses and allowed per-instance configuration, validate that management endpoints are loopback addresses, then authenticate to the discovered instance. Port 18080 is a default, not proof that every existing Agent listens there. Do not probe arbitrary destinations from untrusted inventory or depend on an unrestricted port scan.

| Observed installation | Required behavior |
| --- | --- |
| Supported BAFT installation with a healthy Agent | Attach and read its instances, identities, versions and receipts. Preserve the existing token, keys, config, engine pins and service intent. |
| Supported BAFT config without management registration | Preview the narrowly scoped registration/metadata changes, reuse the existing config and identities, then register only the missing management components. |
| Legacy layout, `config.json`, custom config path or ambiguous instance ownership | Classify it explicitly. A supported importer prepares a reversible adoption plan and maps ownership; otherwise expose the observed condition without destructive guesswork. Retain working resources while the missing adapter is developed. |
| Third-party service already running | Attach/observe the target as an external service. Full lifecycle control requires a compatible service adapter and explicit adoption; an open port alone does not identify software or grant ownership. |
| Incompatible version, partial install, unreadable probe or unknown schema | Explain the specific condition and offer the supported upgrade/repair/import path. Unknown is never treated as absence, and a newer schema is never overwritten with an older one. |

An adoption preview states whether a restart is necessary and what will change. Discovery itself is read-only. Missing peer access leaves the local instance visible and the pair incomplete; it does not justify manufacturing a peer match. Duplicate local profiles for the same authenticated host are associated deliberately rather than creating duplicate remote installations.

## 5. Switching interfaces and concurrent changes

Every official mutation goes through a shared typed Rust management core and its existing scoped helper/ledger boundary. The CLI/menu may use an authenticated local Agent adapter; Android uses pinned SSH forwarding to that Agent. Bootstrap and supported offline repair are explicit adapters to the same validation and ownership rules when the Agent is unavailable. Do not implement two independent shell orchestration engines.

Before changing an existing resource, compare the caller's expected revision **and the currently observed configuration/resource digest**. An API-only counter cannot detect a manual Linux file edit. Reject stale or drifted writes with a structured conflict, preserve the user's draft, and offer refresh/compare/review. A raw root edit outside the product cannot be prevented by an app; it must be detected and reconciled before managed writes continue.

Serialize conflicting writes on each managed resource. Use the same idempotency and immutable body/target binding in both clients. A second client that resumes a submitted workflow reuses its server-recorded step IDs and receipts. If an old client returns later, its stale step or lease cannot race a conflicting continuation. Lease expiry permits reconciliation; it is not evidence that an in-flight helper stopped.

Both endpoints retain discoverable safe workflow manifests, with per-host outcomes and peer references. Initial submission and cross-host recording may fail partway; discovery must show that partial state honestly. The pair is not a distributed atomic transaction. Resume reconciles each host before continuing. Expired pairing proofs are regenerated only through the authorized protocol without silently replacing an already active identity.

Stopping or losing a client does not stop an established tunnel. Accepted host work is owned by the server and its durable ledger. If a later cross-host step still needs a client, show the workflow as awaiting continuation; do not promise that all orchestration continues unattended. A new authenticated Linux client or phone can find and resume it without the original device's local database.

## 6. Proposed contract additions

These extend the **proposed**, unimplemented host contract in the Android specification. Exact field names must be fixed in shared fixtures before production callers are added.

| Proposed surface | Required behavior |
| --- | --- |
| `GET /v2/host` | Stable identity, canonical metadata/revisions, detailed safe resources, versions/capabilities and validated instance management addresses. |
| `GET /v2/host/operations` and `GET /v2/host/workflows` | Bounded, paginated, authorization-filtered discovery by host/tunnel/workflow/status; recovery must work without a locally remembered operation ID. Include explicit truncation/cursor semantics. |
| `GET /v2/host/workflows/{workflow_id}` | Safe plan references, participating host/instance identities, step IDs, receipts, conflict/lease information and recovery actions. Only fresh checks establish current health. |
| `POST /v2/host/workflows/{workflow_id}/prepare` | Persist a typed reviewed manifest and expected resources before side effects. Idempotent body/target binding; a partial peer write remains partial. |
| `POST /v2/host/workflows/{workflow_id}/manage` | Typed claim/renew/release/resume/abort coordination. Roles come from the underlying action; this route cannot bypass Owner-only pairing. No secret forwarding or arbitrary shell. |
| `POST /v2/host/metadata` | Authorized canonical name/country-override update with expected metadata revision; optional client aliases stay local. |
| `POST /v2/host/imports/prepare` and `/commit` | Supported adoption plan, ownership/digest preconditions, backup/rollback references and durable outcome. Allowlisted resources only. |

Use the existing management listener and operation storage. The privileged helper must revalidate identity, scope, digest/revision, plan and ownership independently of either interface. Existing routes remain compatible; any v2 release migration must update the product compatibility manifest and all affected official clients in the same release.

## 7. Current source facts and implementation gaps

At the pinned baseline, Linux and Android already share installation resources. The Linux menu delegates lifecycle actions directly to systemd/config commands [S1], while the installed Agent supports per-instance listener overrides and preserves existing shared tokens/state [S2]. The host inventory is currently a bounded read-only list of instance names, configured/unit state and filtered loopback addresses [S3]. Configuration changes can trigger an Agent reload [S4].

The existing policy CLI is already a thin client of the local Agent, with server/helper-owned validation and returned receipts [S6]; use that pattern for shared management. Android's current forward planner explicitly refuses remote Agent ports other than 18080 [S7]. Supported Linux installations with another loopback Agent port therefore need trusted endpoint discovery and an updated forward contract before adoption can be claimed.

Those are useful foundations, but do not establish full parity: the inventory does not publish the complete safe topology/identity/revision record required here; many official management paths do not share an operation receipt; and new clients cannot reconstruct the proposed two-host workflow from the old inventory. Current-instance v1 actions and the proposed arbitrary-instance v2 contract must remain clearly distinguished. The Android coordinator's local repository becomes a cache of server-owned submitted work, not its sole owner.

## 8. Acceptance criteria

These are required outcomes for implementation and release review, not test results for this documentation change.

| ID | Required evidence |
| --- | --- |
| PAR-01 | Every official supported operation is in a capability manifest with Linux, Android, authorization, shared handler and behavioral evidence. A missing in-app control or an Android-only official operation blocks a full-parity claim. |
| PAR-02 | Linux creates a supported two-host deployment; Android discovers it, edits it and diagnoses it; Linux reads the new revision and manages/removes the same selected resource. No reinstall, rekey or unrelated resource changes. |
| PAR-03 | Android alone bootstraps two supported fresh hosts and creates a tunnel; Linux discovers and manages that same deployment; Android refresh shows the changes. No manual terminal/token/config transfer in the phone-only path. |
| PAR-04 | A second independently authenticated client can discover and resume a partially completed workflow after the original device and its local state are unavailable. Lost responses reuse recorded step keys; no duplicate instance or false success. |
| PAR-05 | Concurrent CLI/Android edits to one revision yield one accepted change and a structured stale/conflict result. A late original client cannot commit a superseded plan or overwrite a resumed workflow. |
| PAR-06 | A manual configuration/resource change outside the API is detected by digest/ownership checks before a managed write. Invalid/unknown config remains intact and is reported with an actionable reason. |
| PAR-07 | Registered instances with custom loopback Agent ports, supported unregistered configs and supported legacy layouts are discovered/adopted through their explicit path; no assumed 18080 or blanket reinstall. |
| PAR-08 | Read-only discovery/third-party attachment changes no config bytes, keys, tokens, engine pins or unit intent. Supported adoption changes only its reviewed resources and records necessary restart/rollback outcomes. |
| PAR-09 | Canonical names and metadata propagate through server revisions; device-only aliases remain labeled local. Reusing an IP, duplicate profiles or matching names cannot transfer host identity or credential grants. |
| PAR-10 | Equivalent operator roles receive equivalent authorization decisions in both official interfaces. Independent sessions remain isolated; revoking one device/session does not revoke unrelated authorized sessions. No stronger tunnel-session revocation horizon is inferred. |
| PAR-11 | Mismatched client/Agent/engine versions and unsupported platforms/directions produce the same truthful capability limits. Shared API changes retain existing Web/client compatibility and the unified product release gates. |
| PAR-12 | Active tunnels survive closing either client. Accepted host operations remain discoverable after Agent restart; pending client-dependent cross-host stages are labeled awaiting continuation and can resume from either interface. |
| PAR-13 | Each supported update, backup/restore, credential/PKI, policy, Fleet and service-module operation has a usable parity path with dependency and sibling-isolation checks. Missing adapters remain tracked work, not a completed parity row. |
| PAR-14 | Release evidence includes both complete journey directions and handoff/conflict/recovery cases on exact recorded artifacts. Mock/emulator evidence and authorized real-host evidence are labeled separately. |

## Source references

- **[S1]** [Linux menu lifecycle/configuration/status](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/scripts/menu.sh#L735-L779).
- **[S2]** [Registration, per-instance listen override and token preservation](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/scripts/install-agent-control.sh#L295-L329).
- **[S3]** [Current host inventory contract](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L5466-L5525).
- **[S4]** [Configuration digest and Agent reload behavior](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/agent.rs#L396-L425).
- **[S5]** [Accepted unified product and release policy](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/docs/architecture/unified-product-and-release-policy.md).
- **[S6]** [Existing thin policy CLI contract](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/src/policy_cli.rs#L1-L19).
- **[S7]** [Current Android remote Agent port restriction](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/4616c3882660dcc79460e3e4195104723bacc060/android/operator-app/app/src/main/java/io/baft/operator/core/LocalForwardPlan.kt#L3-L30).
