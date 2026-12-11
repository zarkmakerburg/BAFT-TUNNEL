# BAFT-TUNNEL operator app (Android)

Status: **development**. The screen and security descriptions below describe the current source;
the dated workspace results at the end are historical evidence, not results for the current head.
The Android and hosted-emulator workflows provide commit-specific build and test evidence.
Physical-device and real-host SSH acceptance remain separate gates.

Architecture background: [PR #728](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/728).
The A0 library gate is
[PR #731](../lab/android-a0/ssh-library-gate/).

## A0 decision — accepted by the owner on 2026-12-09

`com.github.mwiede:jsch` is the primary SSH client. SSHJ stays the documented fallback, with its
A0 result kept in `lab/android-a0/ssh-library-gate/`.

Facts checked before the dependency is fixed in the build:

| item | value | how it was checked |
|---|---|---|
| version | `2.28.9` (released 2026-12-02) | Maven Central directory listing, `jsch-2.28.9.jar` downloaded |
| coordinates | `com.github.mwiede:jsch:2.28.9` | `pom.xml` of the artifact |
| archive size | 719,007 bytes (702 KiB), 465 entries | the downloaded jar |
| licence | Revised BSD (`LICENSE.txt`), BSD (`LICENSE.JZlib.txt`), ISC (`LICENSE.jBCrypt.txt`); no copyleft | `pom.xml` `<licenses>` and the licence files |
| runtime dependencies | none | `pom.xml` has no `dependencies` |
| bytecode | base classes are Java 8 (major 52); extra classes under `META-INF/versions/15` (`Ed25519`, `EdDSA`); one multi-release jar | class-file versions and entry names of the jar |
| Android platform use | 39 references to `java.nio.file`, 16 to `java.time`, none to `java.awt` | constant-pool scan of all classes |
| minimum Java | Java 8 (upstream FAQ) | upstream `Readme.md` |

### The Android limits this creates (read this before fixing the version)

Upstream states the limits plainly:

- `ssh-ed25519` and `ssh-ed448` need **Java 15 or later**, or Bouncy Castle (`bcprov-jdk18on`);
- `curve25519-sha256` and `curve448-sha512` need **Java 11 or later**, or Bouncy Castle;
- `chacha20-poly1305@openssh.com` needs Bouncy Castle.

Android has no Java 15 and no Bouncy Castle in the platform. So the "no transitive dependency"
advantage of JSch is **conditional**: on a device without Ed25519 support in the platform provider,
a server with an Ed25519 host key cannot be reached. Most current servers use Ed25519.

Consequences, stated instead of hidden:

1. The A0 harness measured `ed25519-user-auth` and `hostkey-pin-accept` on **JDK 21**, which has
   native Ed25519. It does **not** prove the same on Android. This is a gap in the A0 evidence.
2. Gate A2 (below) must include one Ed25519 handshake on the lowest API level the app supports
   before the SSH milestone is called complete.
3. If that handshake fails, the fix is `org.bouncycastle:bcprov-jdk18on` (Bouncy Castle licence),
   not a weaker algorithm list. `ssh-rsa`/SHA-1 is never enabled.

### Provisional minimum API level

`minSdk = 26` is **provisional**, taken from the library scan (`java.nio.file` and `java.time` both
arrive in API 26), not from a device result. Gate A3 below decides it.

## What this slice does

The app opens on a sign-in screen, then uses a bottom bar of six tabs. Surfaces are translucent
"liquid glass" cards over a slowly moving gradient. The theme is light, dark or system, the language
is English or Persian, both can be changed in Settings, and both are remembered on the device.
Persian also switches the layout to right-to-left.

| screen | state |
|---|---|
| Sign in | server address, SSH port, user name, password; "Advanced" holds profile name, host key pin, Agent token, private key, passphrase, local forward port |
| Add server | the same form, reached from Servers |
| Home | connection phase, local forward, pinned host key, Agent status tiles, warnings |
| Servers | list, select, delete saved profiles |
| Terminal | real SSH shell channel over the session; resize is wired but unproven on a device |
| Logs | redacted in-app log; "Copy" puts the whole list on the clipboard and the text can be selected |
| Settings | theme (system/light/dark), language (English/Persian), fixed Agent endpoint, delete all local data |
| Install BAFT | check the selected SSH target; explicitly confirm the signed installer; read and seal its Agent token; verify `/v1/health` then authenticated `/v1/status`; manual commands and token entry remain available |
| Tunnels | the host list from `/v1/host/tunnels`; start, stop and restart, peer-address edit and remove for the instance the Agent controls |
| Management | operator sign-in, renewal and logout; operations, Fleet and account/security screens |
| Engines | the selected Agent's discovered catalog, reached from Settings; maturity and guided availability come from that document |
| Diagnostics | the selected Agent's stored report and explicit Run action, reached from Settings |

After connecting, the app reads status, engines, diagnostics and country data for that node. Missing
feature documents remain unknown; a country result does not establish reachability. Selecting or
removing a node, editing its SSH endpoint/user/pin or forward port, and reconnecting clear that
connection's evidence. Old HTTP and SSH workers drain before a replacement connection may open.
Late feature reads and diagnostics results cannot populate the replacement node's state; an
interrupted diagnostics write is logged as having an unknown host outcome.

Feature authentication, unsupported-route, setup and server failures retain their HTTP status and
Agent explanation. Only the Agent's explicit "no diagnostics stored" response is treated as an
absent report. A lost or invalid diagnostics response, or a server error, leaves the run unconfirmed.
The app clears the previous report and asks the operator to read the stored report before retrying.
An older stored report reply cannot replace the result or error of a newer run, and reads do not
start during a run.

Display names, metadata and credentials can be edited without replacing the same live node.
Already admitted requests retain their captured credentials; later requests use the saved values.
Saving an installer token preserves the latest name, country override and tags for its original
node. This is a single active connection, not independent runtimes for all saved nodes.

Layer by layer:

- `core/` — pure Kotlin, no Android import, covered by JVM unit tests: profile model and codec,
  validation, host key pin parsing and matching, loopback forward plan, redaction, Agent status
  parser.
- `data/` — `KeystoreCipher` (AES-256-GCM in the Android Keystore), `ProfileRepository`
  and node-bound `SessionStore`; cloud backup and device transfer exclude these secrets.
- `ssh/` — `JschSshClient`: pinned host key, password and/or public-key authentication, one loopback forward to
  `127.0.0.1:18080`, shell channel.
- `agent/` — `AgentApiClient`: `GET /v1/status` on the forwarded loopback port with the bearer
  token.

## Security controls in this slice

- Sign-in accepts a password, a private key, or both. A password alone is enough. 
  `PreferredAuthentications` is `password` when the profile has no key, and `publickey,password`
  when it has one.
- The first connection to a server with no pin stops after the key exchange, before any
  authentication, and shows the SHA-256 fingerprint. No credential is sent in that step. The
  connection continues only after the operator confirms the fingerprint; the pin is then stored,
  and every later handshake must match it.
- `PinnedHostKeyRepository.check` returns `OK` only for the exact pinned key and `CHANGED`
  otherwise; `add` throws, so a key can never be learned at runtime.
- `PinnedHostKeyRepository.getHostKey` answers a known-host lookup with an empty list, including the
  null key type JSch 2.28.9 sends from `send_kexinit()`. The pin decides the handshake; that lookup
  never does. `PinnedHostKeyRepositoryTest` calls it with a null type, so the crash cannot return.
- `StrictHostKeyChecking=yes`. `ssh-rsa`/SHA-1 is never enabled.
- The only forward the code can create is `127.0.0.1:<local port>` → `127.0.0.1:18080`
  (`LocalForwardPlan`); another target port is refused.
- Password, private key, passphrase and Agent token live only in the Keystore-sealed file.
  `ServerProfile` `toString` prints `<redacted>` for them.
- The Install screen can run the signed installer over the approved SSH session after explicit
  confirmation, using a checked instance name. No install is claimed until the Agent answers.
- The Agent token is read after installation or pasted by the operator and sealed like the password. A refused token is shown
  as a refused token, never as an uninstalled Agent, and the token never reaches a log line.
- Start, stop, restart, peer edit and remove send `"confirm": true` only after an in-app
  confirmation, one action at a time, each with a fresh idempotency key. Remove also needs the
  instance name typed again.
- Those actions act on the one instance the Agent was started with (`--instance`). The other rows
  from `/v1/host/tunnels` are read-only in this app.
- Every log line passes `Redaction` first (key material, `password=`, `Bearer …`).
- `allowBackup=false` plus an explicit `data_extraction_rules.xml` exclusion.

## Not implemented — do not claim these

Uninstall, update, tunnel create (the setup plan and apply flow with a peer bundle), service
control beyond start, stop and restart, fleet enrollment/control, SFTP, background service,
biometric unlock, release signing and any published artifact. Emulator tests do not establish
physical-device behavior or a real-host SSH result.

## Gates

| gate | what it is | state |
|---|---|---|
| A1 | `.github/workflows/android.yml` job `android`: pinned Gradle 8.11.1 (wrapper checksum), pinned SDK, build, unit tests, lint, instrumented-test compile | verify the workflow result for the exact head; the dated local results below are historical |
| A2 | hosted `.github/workflows/android-emulator.yml` plus job `instrumented` on a self-hosted runner labelled `android-device` | emulator and physical-device evidence are distinct; a hosted pass does not close the device/real-SSH gate |
| A3 | minimum API level, decided from A2 results | open; 26 is provisional |

`android` is path-filtered and is **not** one of the three required checks for `main`
(`docs/MERGE_POLICY.md`). A2 and A3 are not claimed until a run names the device and the API level.

## Build and test locally

```bash
export JAVA_HOME=/path/to/jdk21
export ANDROID_HOME=/path/to/android-sdk     # platform 35, build-tools 35.0.0
./gradlew :app:assembleDebug :app:testDebugUnitTest :app:lintDebug :app:assembleDebugAndroidTest
```

`local.properties` (with `sdk.dir=`) is ignored by git.

## Evidence from this workspace (2026-12-09)

- Toolchain: Temurin JDK 21.0.13.1, Gradle 8.11.1, AGP 8.7.3, Kotlin 2.1.0, compileSdk 35,
  Android SDK platform 35 and build-tools 35.0.0.
- `:app:assembleDebug` → `app-debug.apk`, 10,157,456 bytes.
- `:app:testDebugUnitTest` → **34 tests, 0 failures, 0 skipped**.
- `:app:lintDebug` → no error; one warning (`RedundantLabel`) was fixed.

After install guidance and tunnel management (same day, same toolchain):

- `:app:testDebugUnitTest` → **68 tests, 0 failures, 0 skipped** (11 model cases, 10 Agent-client
  cases against a local loopback server, 4 for the pinned repository, plus the earlier suites).
- `:app:assembleDebug`, `:app:lintDebug` and `:app:assembleDebugAndroidTest` → all pass.
- The tunnel screens and the dialog copy were not viewed on a device or emulator: there is no
  emulator on this VM and no physical device.

After the first-connect fix (same day, same toolchain):

- `:app:testDebugUnitTest` → **47 tests, 0 failures, 0 skipped**. The four new cases are in
  `PinnedHostKeyRepositoryTest`; one calls `getHostKey(host, null)` and `getHostKey(null, null)`.
- Logs screen: "Copy" writes the whole redacted list to the clipboard and the text is selectable,
  in English and in Persian.

After the glass UI change (same day, same toolchain):

- `:app:assembleDebug` → `app-debug.apk`, 10,482,044 bytes, with the adaptive launcher icon.
- `:app:testDebugUnitTest` → **43 tests, 0 failures, 0 skipped**.
- `:app:lintDebug` → no error, 27 warnings (dependency and plugin version notices, and one
  `ComposableNaming` notice for the `LiquidBackdrop` wrapper).
- `:app:assembleDebugAndroidTest` → instrumented-test APK compiled.
- A combined run of four tasks was killed by the workspace's 4 GB memory limit; the tasks pass
  one at a time. This is a workspace limit, not a build defect.
