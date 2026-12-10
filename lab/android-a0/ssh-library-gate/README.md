# Android A0 — SSH library gate (SSHJ vs mwiede/JSch)

Gate A0 of ADR-0059 ([PR #728](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/728)): pick the SSH client
library for the Android operator app **with evidence** before any app code is written.

This directory is a JVM lab harness. It is not product code, it is not part of the Rust
workspace, and no CI job runs it.

## What the harness does

`A0Gate` starts two Apache MINA SSHD servers on `127.0.0.1` with ephemeral ports:

| server | host key | signature algorithms offered |
|---|---|---|
| `ed25519_seed` | one seeded Ed25519 key | server default |
| `rsa` | one seeded RSA-3072 key | **only** `rsa-sha2-512`, `rsa-sha2-256` |

Key material comes from `ssh-keygen`, so the files are real OpenSSH format, not synthetic:

- `host_ed25519`, `host_rsa` — server host keys;
- `other_ed25519` — a different key used as a wrong pin;
- `user_ed25519`, `user_rsa` — user keys, listed in `authorized_keys`;
- `user_ed25519_enc` — an Ed25519 key whose private half is bcrypt-encrypted with `a0-passphrase`.

Each library is then driven through the same checks against the same servers. Every line
printed by the harness is one claim:

```
A0 <library> <check> PASS|FAIL|N/A <detail>
```

Exit code is 0 only when no check failed.

## Latest local result

Run on 2026-12-09 in this workspace: Ubuntu 24.04, Temurin JDK 21.0.13.1, Maven 3.9.9,
`sshj 0.40.0`, `com.github.mwiede:jsch 0.2.25`, `sshd-core 2.18.0`.

```
A0 SUMMARY pass=18 fail=0 not_applicable=4
```

| check | sshj | jsch | what it proves |
|---|---|---|---|
| `hostkey-pin-accept` | PASS | PASS | an OpenSSH `known_hosts` entry with the seeded key is accepted |
| `hostkey-pin-reject` | PASS | PASS | a `known_hosts` entry with a different key is refused, so a changed host key fails closed |
| `ed25519-user-auth` | PASS | PASS | Ed25519 host key + Ed25519 user key authenticate |
| `rsa-sha2-auth` | PASS | PASS | with the server offering only `rsa-sha2-512/256`, an RSA host key still connects (no `ssh-rsa`/SHA-1 fallback) |
| `encrypted-key-accept` | PASS | PASS | a bcrypt-encrypted OpenSSH key opens with its passphrase |
| `encrypted-key-wrong-pass` | PASS | PASS | a wrong passphrase is refused |
| `pty-alloc` | PASS | PASS | a 100x40 PTY request is accepted and a command runs under it |
| `local-forward` | PASS | PASS | bytes go through `direct-tcpip` to a local echo server and come back byte-exact |
| `forward-cancel-cleanup` | PASS | PASS | closing the session closes the local listener |
| `pty-size-report` | N/A | N/A | see gaps |
| `pty-live-resize` | N/A | N/A | see gaps |

Detail of the refusals recorded in the run: sshj raises
`TransportException: could not verify 'ssh-ed25519' host key with fingerprint 9c:2b:55:92:…`;
JSch raises `JSchChangedHostKeyException: hostkey has been changed: [127.0.0.1]:<port>`.
Both refuse a wrong passphrase (`KeyDecryptionFailedException` in sshj, `userauth fail` in JSch).

## Dependency and licence evidence

`mvn dependency:tree` (full output in `evidence/dependency-tree.txt`):

```
com.hierynomus:sshj:0.40.0            Apache-2.0        553 KB
+- org.slf4j:slf4j-api:2.0.17         MIT
+- org.bouncycastle:bcprov-jdk18on    Bouncy Castle Licence
+- org.bouncycastle:bcpkix-jdk18on    Bouncy Castle Licence
|  \- org.bouncycastle:bcutil-jdk18on Bouncy Castle Licence
\- com.hierynomus:asn-one:0.6.0       Apache-2.0

com.github.mwiede:jsch:0.2.25         BSD-3-Clause + ISC 560 KB
(no runtime dependency)
```

The SBOM is generated with CycloneDX (`evidence/a0-sbom.json`, 11 components) and the licence
count is written to `evidence/a0-licenses.txt`. `sshd-core`, `sshd-common`, `slf4j-simple` and
the `jcl-over-slf4j 1.7.36` bridge are **test-server** dependencies; none of them is proposed
for the app.

## Not covered (stated, not implied)

- **No Android.** Nothing here runs on an emulator or a device, so Android Keystore, the
  app's coroutine cancellation, backgrounding, device lock and process death are untested.
- **No real `sshd`.** The server is Apache MINA SSHD, in-process. `stty size` cannot report a
  size because that server does not attach a tty to the child process, hence
  `pty-size-report = N/A`.
- **No live resize.** Neither public client API exposed a window-change call in this run
  (`allocatePTY`/`setPtyType` set the size before the channel opens). This must be confirmed
  against upstream documentation before the terminal milestone; a terminal without resize is
  not acceptable for the app.
- **Cancellation is shallow.** `forward-cancel-cleanup` closes a healthy session, it does not
  kill a transfer mid-flight or prove that no thread or socket leaks under cancellation.
- **No performance, no battery, no network-roaming evidence.**
- **Minimum Android API level is not decided by this run.** It follows from the app build and
  the emulator run, not from a JVM test.

## Recommendation for the A0 decision

Both candidates passed every check that could be executed here, so capability does not decide
it. The differences that did show up:

- **mwiede/JSch**: one 560 KB jar, no transitive dependency, BSD-3-Clause/ISC. Nothing extra
  enters the APK.
- **SSHJ**: 553 KB jar plus BouncyCastle (`bcprov`, `bcpkix`, `bcutil`, about 8 MB) and
  `asn-one`; Apache-2.0 plus the Bouncy Castle licence.

Proposed: **start the Android app on `com.github.mwiede:jsch`**, keep SSHJ as the documented
fallback, and re-run this gate on the emulator with the Keystore-backed key path before the
SSH connection milestone is called complete. The owner still decides; this PR only proposes.

## Run it

```bash
export JAVA_HOME=/path/to/jdk21
./run-a0.sh /tmp/a0work        # work dir holds the generated keys and evidence
```

Requirements: JDK 21+, Maven 3.9+, `ssh-keygen`, `python3`. The harness binds only to
`127.0.0.1` and needs no root, no network and no server.
