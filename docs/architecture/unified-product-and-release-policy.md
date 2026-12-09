# Unified Product and Release Policy — BAFT-TUNNEL

Status: accepted policy for all new work. Date: 2026-12-09.
Scope: repository `zarkmakerburg/BAFT-TUNNEL` only.

## 1. One product

BAFT-TUNNEL is one product. It has one `main`, one release cycle and one
official product version.

The official parts of the product are:

1. Rust Tunnel Engine — the Rust core in `src/`.
2. Agent and Management API — the local Agent API in `src/agent.rs` and
   related modules. This API is published under `/v1/...`.
3. Web Management Panel — `panel-react/`. The Agent serves its committed
   `panel-react/dist/` output. There is no second panel.
4. Android Operator Application — `android/operator-app/`. There is no
   second Android app and no separate Android product.
5. Installer and Deployment — `scripts/` and `systemd/`.
6. Release, Versioning and Update System — `.github/workflows/release.yml`,
   `scripts/stage-release.sh` and this policy.
7. Documentation and Troubleshooting — `docs/`.

Android and Web are the two official interfaces of the same product. They are
not side projects and they do not release on their own.

Simple words used in this file:

- **Product version**: the one version number for the whole product, for
  example `BAFT-TUNNEL v0.6.2`. The tag name is `v0.6.2`.
- **API compatibility version**: the API contract version. Today this is
  `v1`, because all routes are under `/v1/...`. It changes only when the
  contract changes in a breaking way.
- **Main SHA**: the exact commit hash on `main`. A release record must name
  it. A short hash is not enough for a release record.
- **Release Manifest**: one JSON file in each release. It links every
  artifact to the product version and to the exact Main SHA.
- **Artifact**: a file in a release, for example the binary, the installer
  package, the panel build or the APK file.

## 2. One main and temporary branches

- `main` is the only permanent branch and the only source of a release.
- A feature branch is temporary. It may hold work for one component or for
  several components. It is deleted after its change is in `main`, under the
  normal repository rules.
- A release branch is allowed only to fix a released version. It uses the
  same product version and the same release rules. It is not a second main.
- No permanent Android branch and no permanent Web branch is allowed.
  Branches such as `android/operator-app-mvp`,
  `android/glass-ui-first-connect-confirm`,
  `feat/android-operator-management` and
  `feat/panel-management-integration` are temporary work branches for open
  pull requests. They are not permanent product lines.
- No branch is deleted without a check of its history, its pull request
  state and its unmerged changes.

## 3. One product version

- The product version comes from `Cargo.toml` (`version` of package
  `baft-tunnel`). A release tag `vX.Y.Z` must match that version. A
  prerelease tag `vX.Y.Z-rc.N` must name that base version. The release
  workflow already refuses a mismatch.
- The panel package (`panel-react/package.json`) and the Android package
  (`versionName` / `versionCode` in `android/operator-app/app/build.gradle.kts`)
  may keep internal module versions. Internal versions do not replace the
  product version. The Release Manifest and the release page must always
  show the product version.
- A release build of the Android app must set `versionName` to the product
  version and a `versionCode` that increases with each product version. The
  release pipeline checks this before it builds the APK. A developer build
  may still use a draft name locally, but a draft APK must never be
  published as a release asset.
- No component is published unless the product version and the API
  compatibility version are known and fit together.

## 4. Shared development cycle

Every feature is designed for the whole product:

- If a feature touches Fleet, Operations, Auth or Roles, the Agent API, the
  Web panel and the Android app are checked together.
- If a feature is for one interface only, it is developed in that interface.
  It still ships in the same product release cycle, with the same product
  version.
- Tests for a shared contract must prove the same behaviour in every
  interface that uses the contract.
- Documentation is updated in the same change.

Independent development of an interface does not mean independent release
of the product.

## 5. Release pipeline

One pipeline builds the whole release. `.github/workflows/release.yml` is
that pipeline. It runs only from a version tag on reviewed `main` history,
or in dry-run mode for a check. It must:

1. Read the product version and refuse a tag that does not match it.
2. Record the exact Main SHA. For a tag run this is the tagged commit. The
   workflow refuses a tag whose commit is not in `main`.
3. Build and test the Tunnel Engine and the Agent (Rust).
4. Test and build the Web panel from `panel-react/`. The committed `dist/`
   must match a fresh build.
5. Build and test the Android APK from `android/operator-app/`.
6. Build and validate the Installer package.
7. Check API compatibility of every component with the Agent of the same
   release.
8. Write the Release Manifest (section 6).
9. Put all artifacts in one official release and add every file to the
   signed `SHA256SUMS`.
10. Verify the signature before publish and publish only after all checks
    pass.

If a required component fails, the whole release stops. A test is never
deleted, weakened or skipped to make the pipeline green.

`scripts/release/make-release-manifest.sh` writes the Release Manifest. It
reads the product version from `Cargo.toml`, the API compatibility version
from the Agent routes, and the SHA-256 hash of each artifact. It refuses to
run when a required artifact is missing.

`scripts/release/check-compatibility.sh` checks that the product version,
the panel version record, the Android `versionName` and the API
compatibility version fit together. The release pipeline runs it before
it builds anything.

## 6. Release Manifest

The manifest file name is `release-manifest-<tag>.json`. It contains at
least:

- `product_version` and `product_name`
- `main_sha` (full 40-character hash)
- `tag`
- `api_compatibility_version` (today: `v1`)
- `build_timestamp` (UTC, ISO format)
- `ci_run_id` and `ci_run_attempt`
- `components` — one entry per component with `name`, `version`, `source`
  (path in the repository), `artifact` (file name in the release) and
  `sha256`. Components: `tunnel-engine`, `agent`, `web-panel`,
  `android-app`, `installer`, `baft-engine`.
- `signature_verification` — how `SHA256SUMS` was verified before publish.

The manifest proves which product version and which Main commit each
artifact belongs to. For the APK it proves the exact file: the release page
shows the APK next to its SHA-256 hash from the manifest and from
`SHA256SUMS`.

## 7. API compatibility policy

- Android and Web must work with the Agent and API of the same product
  version.
- CI checks these contracts: API route tests in Rust, panel view-model
  tests, Android unit tests for the management client, auth and role
  rules, Fleet routes, the operations ledger, and installer plus Agent
  integration.
- A breaking API change needs a new API compatibility version and a
  migration note. Components of one release must never mix two API
  compatibility versions.
- UI hiding is not security. The Agent decides on every request.

## 8. Android release rules

- The APK is built in the main release pipeline, from the tagged Main
  commit.
- Its `versionName` is the product version. Its `versionCode` increases
  with the product version; the pipeline derives it from the product
  version (see section 5).
- The APK is attached to the official BAFT-TUNNEL release. Its SHA-256 is
  in the Release Manifest and in `SHA256SUMS`.
- The APK signature is checked in the pipeline (`apksigner verify` when
  the Android tools are present). A release APK must use the release
  signing key, never the debug key. Until a release key exists, the
  pipeline publishes no APK and the release record says so. A debug APK is
  a CI test artifact only; it is not a release asset.
- Android changes are listed in the one product CHANGELOG.
- The official release page links the Android download.

## 9. Web panel release rules

- The panel is built in the main release pipeline from `panel-react/`.
- Its build is inside the installer package and the Agent serves it. The
  panel version and build hash are recorded in the Release Manifest.
- The panel uses the same API compatibility version as the Agent of the
  same release. The compatibility check in section 5 proves it.
- There is no separate panel release cycle.

## 10. Pull request rules for the current stack

Open pull requests keep their own history and responsibility. A pull
request must not carry unrelated changes from another component. The
merge order for the current stack is:

1. #732 — Android operator app skeleton (base `main`).
2. #733 — Android glass UI (base #732 branch).
3. #734 — Agent operations ledger (base `main`).
4. #735 — Agent operator sessions and roles (base `main`; includes #734
   history, so merge #734 first or rely on the dependency note in #735).
5. #736 — Web panel management (base `main`; depends on #735).
6. #737 — Android management (base #733 branch; depends on #735).

Details and the clean-branch plan are in
`docs/architecture/pr-stack-map-2026-12-09.md`. No valid change is lost in
that plan: every commit is kept, only mixed branches are made clean.

## 11. Forbidden actions

- A separate Android product or a separate Web product.
- A separate `main` for an app.
- A separate, incompatible version line.
- A parallel backend, Management API, database or service.
- A new inbound port.
- A full rewrite of the current architecture.
- Removal of current Tunnel or Fleet features.
- Fake data in a real path.
- Go in the Rust core. The BAFT engine stays a separate pinned process.
- A change on a real server without explicit owner approval.

## 12. Release gates

A release needs all of these on the exact tagged Main SHA:

- `rust`, `ubuntu-2204-baseline` and `lab-config` green (already required
  by `release.yml` for a Stable tag).
- Panel tests, typecheck and committed-dist check green.
- Android unit tests green and the release APK built and verified.
- Compatibility check green (`scripts/release/check-compatibility.sh`).
- Release Manifest written and complete.
- `SHA256SUMS` generated, signed and self-verified.

Merge, tag, release, deploy and real-host work stay behind their own
explicit owner gates. This policy grants none of them.
