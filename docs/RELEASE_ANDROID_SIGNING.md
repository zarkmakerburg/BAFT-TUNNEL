# Android release signing key — create, store and verify

`release.yml` publishes an Android APK only when four repository secrets exist. This page is the
exact recipe for the owner to create that key and register it safely. Until all four secrets exist,
the release step stops with `ANDROID_RELEASE_KEYSTORE secret is not set`, and no APK is published.
A debug APK is never used as a release artifact.

## 1. What the four secrets are

| Secret | What it holds | Format |
|---|---|---|
| `ANDROID_RELEASE_KEYSTORE` | The keystore file itself | base64 of the whole file, no line breaks |
| `ANDROID_RELEASE_KEY_ALIAS` | The alias inside that keystore | plain text, for example `baft-operator` |
| `ANDROID_RELEASE_STORE_PASSWORD` | Keystore password | plain text |
| `ANDROID_RELEASE_KEY_PASSWORD` | Key password | plain text |

The build runs `:app:assembleRelease` without signing credentials. It reads the APK back with
`aapt` to check the application ID, release mode, product version and version code. On an existing
release tag only, a separate step decodes the keystore into a temporary file with owner-only
permissions and removes it on exit. `apksigner` reads passwords from the environment, signs the
APK, verifies it and prints the public certificate fingerprint. A dry run skips this step.

## 2. Create the key on a machine you control

Do this offline or on a machine that is not a shared CI runner. The keystore is the identity of
every future release: a new key cannot update an APK that an old key signed.

```bash
keytool -genkeypair \
  -keystore baft-operator-release.jks \
  -alias baft-operator \
  -keyalg RSA -keysize 4096 -validity 10000 \
  -dname "CN=BAFT Operator, O=BAFT, C=IR" \
  -storetype PKCS12
```

- Use a long random password (32+ characters) and store it in a password manager.
  For this keytool PKCS12 recipe the key and store use the same password. Set both password
  secrets to that password. For an existing keystore use its actual store and key passwords.
- Keep `baft-operator-release.jks` and both passwords out of the repository, out of chat and out of
  any log. Do not commit it and do not paste it into an issue or a pull request.
- Back it up offline in two separate places. Losing it means every installed copy cannot be
  updated by a release built with a new key.

## 3. Record the certificate fingerprint

```bash
keytool -list -v -keystore baft-operator-release.jks -alias baft-operator
```

Record the `SHA256:` line (colon separated). This is the fingerprint a user compares against the
one printed by `apksigner verify --print-certs` for a downloaded APK. It is public information;
it is safe to put it in the release notes.

## 4. Register the secrets in GitHub

1. Encode the keystore without line breaks:
   ```bash
   base64 -w0 baft-operator-release.jks > baft-operator-release.b64
   ```
2. In the repository: **Settings → Secrets and variables → Actions → New repository secret** and
   add the four names from the table above. Paste the content of the `.b64` file into
   `ANDROID_RELEASE_KEYSTORE` and nothing else.
3. Delete the `.b64` file after the upload (`shred -u` on Linux) and keep the `.jks` only in the
   offline backup.
4. Verify only that the names exist — the values are never readable again:
   ```bash
   gh secret list --repo zarkmakerburg/BAFT-TUNNEL
   ```
   The four `ANDROID_RELEASE_*` names must appear. The command shows names and update times, never
   values.

Do not put any of these values in a workflow file, a script, a repository variable, a build log or
a chat message. `release.yml` reads them only from `secrets.*`.

## 5. What the release run then proves

On the tag run, the log must contain:

- `Android release: versionName=<version> versionCode=<n>` built from `Cargo.toml`;
- the `apksigner verify --verbose` block with `Verifies` and the v2/v3 scheme lines;
- `android APK staged: … sha256=<hash>`.

Record in the release notes: the tag, the Main SHA, the APK SHA-256 and the certificate
`SHA256:` fingerprint from step 3. A user can then check a download with:

```bash
apksigner verify --print-certs baft-operator-<tag>-android.apk
sha256sum baft-operator-<tag>-android.apk
```

## 6. Rotation

- The certificate fingerprint changes only if a new key is created; an update signed by a new key
  is refused by Android on devices that already have the app.
- Rotating the **passwords** without changing the key is safe: re-encode the same `.jks`, update
  the two password secrets, and run the release again.
- Do not delete the old key while any published version is signed with it.

## 7. Preflight

Check the four secret names before creating an immutable tag. Name checks alone cannot
validate the key or its passwords. Compare the public fingerprint with the recorded release
certificate before distributing the APK. Unsigned rehearsal artifacts cannot update an app.
