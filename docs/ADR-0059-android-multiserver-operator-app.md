# ADR-0059: Android multi-server operator application

Status: **Proposed** (2026-12-09). Product direction approved by the owner in the current HQ session; implementation is staged behind this ADR and its security acceptance. This ADR does not authorize a server connection, installation, host mutation, merge, APK publication, or release.

**Update 2026-12-09 — first-connect host-key confirmation replaces the pre-entry pin, and sign-in accepts a password.** The first app build required the operator to type the host-key pin before the first connection. That made a first login impossible without out-of-band work, so the flow is now: the first connection stops after the key exchange, before any authentication, and the app shows the observed `SHA256:` fingerprint; the pin is stored only after the operator taps "Trust and connect", and every later handshake must match it. Sign-in also accepts a password (with a private key optional), and the Agent token is optional. See §Connection and trust model, steps 1–2, and §Where the stages stand. Nothing in this update weakens a control: `StrictHostKeyChecking=yes` stays, `add()` still throws, and `ssh-rsa`/SHA-1 is still never enabled.

**Update 2026-12-09 — the A0 *library selection* is accepted; A0 acceptance is not complete.** The owner accepted `com.github.mwiede:jsch` as the primary SSH client and SSHJ as the documented fallback, on the evidence in [PR #731](../lab/android-a0/ssh-library-gate/) and §SSH-library evidence below. The device half of A0 (the same cases on an emulator and a physical device, including Ed25519 without Bouncy Castle) is still open, so no Android compatibility is claimed. First app code is [PR #732](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/732).

## Context

The owner selected an Android application that can manage multiple independent BAFT-TUNNEL servers, install BAFT-TUNNEL over SSH, manage each installed node, and provide a full SSH terminal behind a separate authentication gate.

The current product has a per-host Agent HTTP API bound to loopback (default `127.0.0.1:18080`) and protected by a bearer token. There is no central control plane that the mobile app can depend on. The Agent is deliberately not a public remote API. The existing operator guide already uses SSH local forwarding to reach the loopback panel/API.

The existing SSH enrollment design in ADR-0051 (Path B) is a separate server-side panel feature and remains disabled until its own threat analysis, negative tests, and staged acceptance pass. This ADR defines a direct Android operator client; it does not silently enable ADR-0051 Path B or change its gates. ADR-0053 typed Fleet jobs remain distinct from a human-operated SSH terminal.

## Decision

Build **BAFT-TUNNEL Mobile** as a native Android application in an isolated `android/` subproject of this repository.

- Language/UI: Kotlin + Jetpack Compose.
- The app manages multiple independent server profiles locally on the device. There is no mandatory cloud account, hosted broker, central database, or new control-plane service.
- Each server profile has its own hostname/address, SSH port and username, pinned SSH host-key fingerprint, SSH credential reference, Agent endpoint, and encrypted Agent token.
- The app communicates with the installed Agent only through an SSH local port forward to the remote loopback address. The remote Agent remains loopback-only; no new public management listener or firewall opening is introduced.
- The app offers a separate interactive SSH terminal (PTY). The terminal is explicitly operator-invoked and protected by a separate app-lock/biometric-or-device-credential gate. Management actions never use the terminal as an implicit command-execution channel.

## Connection and trust model

1. The operator enters the server address, SSH port and login user, then signs in with a password, a private key, or both. A password alone is enough; the key is optional. The password is used for the SSH authentication only and is stored in the Keystore-sealed profile, not in plain text.
2. On first connection, the app displays the SSH host-key fingerprint and requires explicit comparison/confirmation through a trusted out-of-band source (for example, the provider console). No silent acceptance or `StrictHostKeyChecking=no` equivalent is allowed. A changed key blocks the connection until re-verified. The app does this in three steps: the first attempt negotiates the key exchange and then stops with a `HostKeyNotPinned` result, so no credential is sent; the app shows the observed `SHA256:` fingerprint in a dialog; the pin is written only after the operator taps "Trust and connect", and the connection then retries with `StrictHostKeyChecking=yes` against the stored pin. A pin can also be set in advance (a `known_hosts` line or an `SHA256:` fingerprint); when one is set, no confirmation is offered and a different key is refused. There is no code path that learns a key and authenticates in the same step.
3. SSH authentication uses the selected host-specific key. Passwords and sudo passwords, if supported, are transient inputs only and are never persisted.
4. After installation, the app opens an SSH local forward bound only to device loopback, mapping a temporary local port to the server's Agent loopback port. It sends the Agent bearer token only inside that SSH-protected channel.
5. The installed token is `/var/lib/baft-tunnel-agent/token`, owned by `baft-tunnel-agent` with mode `0600`; the operator guide explicitly requires root to read it. A normal SSH login must therefore be treated as unable to read the token. The first implementation may retrieve it only through an explicit, interactive privilege-escalation step (for example, a narrowly scoped `sudo cat` initiated by the operator, with any sudo prompt handled transiently), or let the operator enter/paste the token obtained through a trusted out-of-band path. Never assume passwordless sudo, persist a sudo password, silently grant a new sudo rule, change token ownership/mode, or add a token-disclosure helper without a separate security-reviewed design. The token must not be printed into general terminal history, placed in a URL or command-line argument, or written to logs; capture must be direct to a protected in-memory field and the encrypted per-server vault. If safe capture cannot be guaranteed, keep the server in SSH-only state and report that Agent pairing is incomplete.
6. The SSH forward and API session close on disconnect, app lock, timeout, or server-profile removal.

### Credential storage

- Use Android Keystore to protect a non-exportable wrapping key (AES-GCM where supported by the selected Android API baseline).
- Imported OpenSSH private-key bytes are encrypted with that key before being written to app-private storage. Do not claim that arbitrary imported OpenSSH keys are themselves stored as non-exportable Android Keystore keys.
- Prefer a generated device key when interoperable with the server's authorized-key workflow; the supported SSH key formats and algorithms require a compatibility/security spike before selection.
- Never sync credentials to a cloud service. An encrypted export/restore format may be added later, but plaintext export is prohibited.
- Biometric/device-credential gating is required before unwrapping credentials for the terminal and sensitive operations.

## Installation workflow

The installation wizard is a fixed, allow-listed workflow, not a general remote shell:

1. Verify SSH host identity and authenticate.
2. Run a read-only preflight for OS, architecture, systemd availability, disk space, existing BAFT-TUNNEL installation, and required privileges.
3. Show the detected target, selected release channel/tag, package version, and exact actions before execution.
4. Install only an official BAFT-TUNNEL release using the repository's existing signed-release verification and installer contract. The target must verify the release signature and SHA-256 before extracting or executing package content. The mobile client must not replace signature verification with HTTPS-only trust.
5. Register the local Agent on loopback only. Do not enable a public listener, change firewall/routes/sysctl, request `CAP_NET_ADMIN`, or start a tunnel as an unannounced side effect.
6. Read back the installed version and Agent status; report each step and any partial state truthfully. Failure must stop safely and preserve pre-existing user data/configuration.

The first implementation must reuse the existing installer and signing trust. If an offline/SFTP artifact-transfer path is needed for hosts that cannot reach GitHub, it must be designed as a separate verified staging mode; never execute an unverified file uploaded by the phone.

### Current installer compatibility boundary

At the v0.6.1 baseline, `scripts/quick-install.sh` explicitly accepts Linux `x86_64/amd64` only, and the published BAFT-TUNNEL release binary/archive are `linux-x86_64`. The mobile preflight must therefore refuse installation on ARM/aarch64, other Linux architectures, and non-Linux targets rather than presenting them as supported. A future architecture becomes installable only after BAFT-TUNNEL publishes a matching signed artifact and the installer/CI acceptance covers it. The quick installer supports a fixed `--register NAME --no-https --no-menu` path for a stable install; registration places the Agent in setup mode and does not pair or start a tunnel. The app must display this as **installed / setup not paired**, never as a connected tunnel. Pairing remains a separately gated follow-up workflow.

## Server management surface

The first usable version may manage each server independently through the existing local Agent API:

- server inventory and connection freshness;
- truthful status, version, health, resource and traffic views only where the API supplies them;
- tunnel/instance lifecycle actions already supported by the Agent;
- configuration validation and explicit apply where supported;
- logs, diagnostics and support bundles;
- backup/restore and update/rollback only where the current Agent/CLI contract is complete and the action has explicit confirmation.

Unknown, stale, unavailable, Preview and Experimental states must remain distinct. No fabricated metrics or inferred readiness. No bulk destructive action or update-all operation.

Cross-server pairing and a guided tunnel-creation workflow are a later work package. Before implementation, map the existing pairing/setup API and trust contract; do not invent a mobile-only pairing protocol or imply that a server is paired merely because SSH succeeds.

## SSH terminal boundary

- Provide an interactive SSH PTY in a separate screen and session manager.
- Require a distinct terminal unlock step (biometric or device credential) even if the management dashboard is already open.
- Require explicit user action to enter the terminal; never run user-entered terminal commands from a management button or background task.
- Commands run as the configured SSH user. Privilege escalation is operator-initiated in the terminal and follows the server's sudo policy.
- Do not store SSH passwords or sudo passwords. Do not copy terminal contents to analytics or telemetry. Terminal history is off by default; if later added, it must be opt-in and stored per server.
- Closing the terminal, locking the app, or losing the SSH connection terminates the PTY and clears transient secrets.

This is a direct, human-operated SSH session. It does not weaken ADR-0053's rule that Fleet remote operations use typed, bounded jobs rather than arbitrary shell commands.

## Security requirements and explicit non-goals

- No public Agent listener, no public API token, no plaintext management transport, no automatic firewall or route changes, and no `CAP_NET_ADMIN`.
- No arbitrary command in the installation or management execution path; only the explicitly separated terminal accepts operator-entered shell commands.
- No password, private key, Agent token, sudo secret, or command output containing secrets in logs, crash reports, analytics, clipboard, or notifications.
- Host-key pinning is mandatory and host-key rotation requires explicit re-verification.
- Server profiles and credentials are isolated; removing one server must not affect another.
- No unattended install/update, scheduled task execution, bulk update, or cross-server fan-out in the first version.
- No central control plane, cloud sync, remote shell proxy, third-party SSH gateway, or reliance on another project/server.
- BAFT-TUNNEL remains Rust core; the Android client does not move Go into the core and does not alter the no-`CAP_NET_ADMIN` decision.

## Staged implementation and acceptance

| Stage | Deliverable | Acceptance evidence |
|---|---|---|
| A0 | Threat model and dependency spike | Supported Android baseline; reviewed SSH library and key formats; host-key pinning design; Keystore wrapping test; no unresolved Critical/High findings |
| A1 | Android project skeleton and CI | Reproducible debug build, lint, unit tests, dependency/SBOM audit; no signing or publication |
| A2 | Multi-server vault and SSH connection | Add/edit/remove profiles; first-connect fingerprint confirmation and changed-key refusal; password and key authentication; encrypted credential-at-rest tests; independent credentials per host |
| A3 | Signed install wizard | Preflight tests; exact fixed installer invocation; bad signature/hash, unsupported OS/arch, sudo denial, timeout and partial-install tests; no tunnel auto-start |
| A4 | Agent bridge and dashboard | SSH-forward-only API access; token redaction and encrypted storage tests; stale/disconnect behavior; no direct public Agent reachability |
| A5 | BAFT controls and SSH terminal | API-to-UI lifecycle tests; terminal separate lock; PTY teardown; no secret persistence; explicit confirmation for disruptive actions |
| A6 | Device acceptance and APK artifact | Tests on emulator and a physical Android device; install/upgrade/recovery checks on disposable test servers; reproducible signed APK build. Publication remains a separate owner gate |

The first release is an operator tool for multiple independent nodes, not a Fleet control plane. Real-host testing must use an explicitly registered test host and task-specific owner authorization; the existing LAB pair is not implicitly authorized for mobile testing.

Where the stages stand on 2026-12-09: A0 has its library selection but not its device half; A1 is delivered in [PR #732](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/732) as a path-filtered `android` CI job (pinned Gradle and SDK, debug build, 34 JVM unit tests, lint, instrumented-test compile) plus a manual `instrumented` job for the device gate; A2 is in progress there — profiles, host-key pinning with first-connect confirmation, password or key authentication, Keystore-sealed storage and the loopback forward exist (43 JVM unit tests), while the edit path, the changed-key and first-connect tests on a device, one real password sign-in against a live server, and the credential-at-rest test outside the JVM are not done; A3-A6 are not started. The minimum API level is `minSdk = 26` **provisionally**, from the library scan, and stays open until A2/A6 run on devices.

## SSH-library evidence and the A0 selection (2026-12-09)

**Decision (owner, 2026-12-09):** `com.github.mwiede:jsch` is the primary SSH client for the app; SSHJ stays the documented fallback. Capability did not decide it — both candidates passed every check the JVM harness could run — weight and transitive dependencies did.

Facts verified for the pinned artifact before it was written into the build:

| item | value | source |
|---|---|---|
| version | `2.28.9`, released 2026-12-02 | Maven Central listing; `jsch-2.28.9.jar` downloaded |
| coordinates | `com.github.mwiede:jsch:2.28.9` | artifact `pom.xml` |
| archive | 719,007 bytes, 465 entries | downloaded jar |
| licence | Revised BSD, BSD (`LICENSE.JZlib.txt`), ISC (`LICENSE.jBCrypt.txt`); no copyleft | `pom.xml` `<licenses>` and the licence files |
| runtime dependencies | none | `pom.xml` |
| bytecode | Java 8 base (major 52) plus `META-INF/versions/15` entries for Ed25519/EdDSA in one multi-release jar | class-file versions and entry names |
| Android platform use | 39 references to `java.nio.file`, 16 to `java.time`, none to `java.awt` | constant-pool scan |

**The limit that came with the decision.** Upstream states that `ssh-ed25519` and `ssh-ed448` require Java 15 or Bouncy Castle, `curve25519-sha256`/`curve448-sha512` require Java 11 or Bouncy Castle, and `chacha20-poly1305@openssh.com` requires Bouncy Castle. Android provides neither Java 15 nor Bouncy Castle. The JVM harness (below) ran on JDK 21, which has native Ed25519, so it does **not** prove an Ed25519 handshake on Android. If the device run fails there, the fix is `org.bouncycastle:bcprov-jdk18on` (Bouncy Castle licence), never a weaker algorithm list: `ssh-rsa`/SHA-1 stays disabled.

The harness in [PR #731](../lab/android-a0/ssh-library-gate/) ran both libraries against two in-process Apache MINA SSHD servers over real `ssh-keygen` material and reported 18 PASS, 0 FAIL, 4 N/A: pinned host key accepted, a different key refused, Ed25519 authentication, RSA-SHA2 authentication, bcrypt-encrypted key accepted and a wrong passphrase refused, PTY allocation, loopback forward byte-exact, and forward cleanup. PTY size reporting and live resize are N/A (the MINA server attaches no tty; neither public API was shown to send a window-change in that run). These results are JVM results, not Android results.

The table of source-level evidence that preceded the decision follows. Its SSHJ row names 0.41.2; the harness measured **0.40.0**, so the measured identifier is recorded here and the evidence is not overstated.

## Initial SSH-library evidence (source review, superseded by the selection above)

The following source-level evidence narrows the A0 spike but does not establish Android suitability or select a dependency:

| Candidate | Verified upstream evidence | Android-specific risks / unknowns |
|---|---|---|
| SSHJ 0.41.2 | Upstream README at tag `v0.41.2` states Java 8+; lists local/remote port forwarding and supported host/user key families including Ed25519 and RSA-SHA2; project license is Apache-2.0. Release `v0.41.2` was published 2026-10-12. | Android Ed25519 issue #1032 (opened 2026-02-18, closed 2026-02-20) was resolved by the reporter correcting their app's Bouncy Castle provider registration, not by evidence that every Android/Conscrypt combination works. Must test provider order and key encoding on supported Android versions. Interactive PTY, keyboard-interactive and local-forward lifecycle must be proven in the prototype. |
| mwiede/JSch 2.28.9 | Upstream release `jsch-2.28.9` was published 2026-12-02; changelog includes negotiated host-key algorithm enforcement and revoked/wildcard known_hosts handling. Its POM configures Java 8 base bytecode and a multi-release JAR, but the project build selects a JDK 25 toolchain. | The inspected release metadata does not establish Android runtime support. Multi-release class loading, Android D8/R8 behavior, optional native/JNA dependencies, crypto-provider behavior, and PTY/forwarding behavior need an Android build/device spike. JDK 25 is an upstream build-toolchain requirement, not proof that Android runtime requires Java 25. |

A0 must compare both on the same emulator and physical device, using the same test SSH server and fixtures. Required cases include pinned host-key SHA-256 verification, changed/revoked host-key refusal, Ed25519 and RSA-SHA2 authentication, encrypted OpenSSH private keys, keyboard-interactive/sudo prompts, PTY resize/close, loopback-only local forwarding, cancellation, app background/lock teardown, and log/secret redaction. Include license and transitive dependency/SBOM review. Keep the library choice open until all required cases pass on the selected minimum Android API.

## Open decisions before implementation

1. ~~Select and audit an Android-compatible SSH library~~ **Selected 2026-12-09:** mwiede/JSch 2.28.9, SSHJ fallback (see §SSH-library evidence). Still open under A0: the same cases on an emulator and a physical device, including Ed25519 without Bouncy Castle, D8/R8 handling of the multi-release jar, and PTY resize/close.
2. Set the minimum Android API level based on the selected SSH and Keystore implementation; do not claim arbitrary imported keys are hardware-backed.
3. Define a safe, fixed way to retrieve the existing Agent token for users whose SSH account requires interactive sudo, without persisting the sudo password.
4. Validate the exact release bundle and installer flow for both internet-reachable and restricted-connectivity servers.
5. Decide whether cross-server pairing is included in the first public APK or follows after the existing setup/pairing API is mapped and tested.

## Rollout rule

Implementation proceeds in small PRs from a dedicated branch. Required repository CI must pass on each exact final PR head. Android-specific checks are added to CI before app code is accepted. No merge, APK publication, release, production deployment, or real-host operation is authorized by this ADR or by HQ activation alone.

## Amendment 2026-12-09: install guidance and tunnel management (owner-approved)

An operator connected from the phone with the pinned-key flow and reached a server where BAFT was
not installed, so `/v1/status` could not answer. The design is
`docs/superpowers/specs/2026-12-09-android-install-and-tunnel-management-design.md` on
`android/glass-ui-first-connect-confirm`; this section records the decisions.

1. **The app does not install.** The Install screen shows the signed `scripts/quick-install.sh`
   line for a checked instance name (`^[A-Za-z0-9][A-Za-z0-9_-]{0,62}$`) plus
   `--agent-listen 127.0.0.1:18080`, and the token line `sudo cat
   /var/lib/baft-tunnel-agent/token`. The administrator runs both. The app runs no privileged
   command, sends no install request and collects no root password. Signature verification stays
   inside the installer (ADR-0034).
2. **Open decision 3 is closed:** the Agent token is pasted by the operator and sealed with the
   password. The app never reads it from the server, so no interactive sudo is needed and no sudo
   password is stored. The verify action reads `/v1/health` (no token) and then `/v1/status` (token),
   so a refused token is reported as a refused token, not as an uninstalled Agent.
3. **Tunnel control is bounded by the Agent.** `GET /v1/host/tunnels` lists every instance in
   `/etc/baft-tunnel`, but `POST /v1/tunnel/lifecycle|edit|remove` act only on the instance the Agent
   was started with (`--instance`, ADR-0055). The app marks that row `current`, offers the actions
   only there, and treats the other rows as read-only.
4. **Confirmations.** Every action carries `"confirm": true` only after an in-app confirmation and a
   fresh 8-64 character idempotency key. Remove also repeats the typed instance name. The app never
   deletes a tunnel on disconnect, backgrounding or app close.
5. **Create is not in this slice.** `POST /v1/setup/plan` and `/v1/setup/apply` need a peer bundle
   and an `init` then `join` order. It follows as its own slice with its own tests.
6. **States are the Agent's.** Nothing is shown as applied without a receipt from the Agent. A
   timeout is shown as not confirmed, because the action may have happened.

The device gates in this ADR are unchanged: no emulator and no physical device have run these
screens yet.
