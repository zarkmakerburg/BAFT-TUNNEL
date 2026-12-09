# BAFT-TUNNEL operator app (Android)

Status: **first development slice**. There is no release, no published APK and no emulator or
real-device run yet. Every claim below is either a file in this tree or a command that ran in the
workspace on 2026-12-09; nothing else is claimed.

Architecture decision record: [ADR-0059](../docs/ADR-0059-android-multiserver-operator-app.md)
(PR #728, still a draft). The A0 library gate is [PR #731](../lab/android-a0/ssh-library-gate/).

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

| screen | state |
|---|---|
| Dashboard | connection phase, forwarded port, pinned host key, Agent status members, warnings |
| Servers | list, select, delete saved profiles |
| Add server | name, host, port, user, host key pin, private key, passphrase, Agent token, local port |
| Install BAFT | **not implemented** — the screen says so and sends nothing |
| Tunnels | tunnel state and warnings from `/v1/status`; no per-tunnel actions yet |
| Logs | redacted in-app log |
| Terminal | real SSH shell channel over the session; resize is wired but unproven on a device |
| Settings | fixed Agent endpoint, delete all local data |

Layer by layer:

- `core/` — pure Kotlin, no Android import, covered by JVM unit tests: profile model and codec,
  validation, host key pin parsing and matching, loopback forward plan, redaction, Agent status
  parser.
- `data/` — `KeystoreCipher` (AES-256-GCM in the Android Keystore) and `ProfileRepository`
  (one sealed file in the app's private directory; cloud backup and device transfer exclude it).
- `ssh/` — `JschSshClient`: pinned host key, `publickey` only, one loopback forward to
  `127.0.0.1:18080`, shell channel.
- `agent/` — `AgentApiClient`: `GET /v1/status` on the forwarded loopback port with the bearer
  token.

## Security controls in this slice

- No trust-on-first-use. `PinnedHostKeyRepository.check` returns `OK` only for the exact pinned
  key and `CHANGED` otherwise; `add` throws, so a key can never be learned at runtime.
- `StrictHostKeyChecking=yes`, `PreferredAuthentications=publickey`. No password path exists.
- The only forward the code can create is `127.0.0.1:<local port>` → `127.0.0.1:18080`
  (`LocalForwardPlan`); another target port is refused.
- Private key, passphrase and Agent token live only in the Keystore-sealed file. `ServerProfile`
  `toString` prints `<redacted>` for them.
- Every log line passes `Redaction` first (key material, `password=`, `Bearer …`).
- `allowBackup=false` plus an explicit `data_extraction_rules.xml` exclusion.

## Not implemented — do not claim these

Install, uninstall, update, tunnel create/edit/delete, service control, Agent token acquisition
(the token is pasted by the operator today), multi-tunnel list, SFTP, background service, Persian
and English localisation, dark theme, release signing and any published artifact.

## Gates

| gate | what it is | state |
|---|---|---|
| A1 | `.github/workflows/android.yml` job `android`: pinned Gradle 8.11.1 (wrapper checksum), pinned SDK, build, unit tests, lint, instrumented-test compile | the same commands pass locally; the workflow has not run yet |
| A2 | job `instrumented` on a self-hosted runner labelled `android-device`: `connectedDebugAndroidTest` on an emulator **and** on at least one real device | not run; the job exists and the test is written |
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
- `:app:assembleDebugAndroidTest` → instrumented-test APK compiled.
- A combined run of four tasks was killed by the workspace's 4 GB memory limit; the tasks pass
  one at a time. This is a workspace limit, not a build defect.
