# Release and signing

## Local staging (reproducible)

Before tagging, stage and verify the artifact package locally with `scripts/stage-release.sh`:

```
scripts/stage-release.sh [OUT_DIR] [TAG]
```

Environment variables:

- `SKIP_BUILD=1` — reuse `target/release/baft-tunnel` instead of rebuilding.
- `WITH_ENGINE=1` — also build and stage the pinned BAFT engine (requires Go).
- `WITH_SBOM=1` — also generate a CycloneDX SBOM (requires `cargo-cyclonedx`).
- `TAG` — release tag (default: `v<Cargo.toml version>`).

The script verifies the glibc floor (host-aware: `GLIBC_FLOOR=HOST_LIMIT` is reported on hosts
newer than Ubuntu 22.04; the 2.35 floor is enforced only when the host could have produced it),
the datagram-plane ALPN `baft-udp-datagram/1`, smoke-installs the package into a staging root,
generates `SHA256SUMS` and verifies every checksum. Two consecutive runs produce byte-identical
tarballs. CI runs this as `.github/workflows/stage-release.yml` on Ubuntu 22.04 and 24.04.

## Trigger (one line)

Create and push a version tag on a reviewed commit already contained in `main`:

```
git tag vX.Y.Z <reviewed-main-sha>
git push origin vX.Y.Z
```

The tag push starts the release workflow. To rerun it manually, select that existing
version tag as the workflow ref (or run `gh workflow run release.yml --ref vX.Y.Z`).
A tag containing `-`, e.g. `v0.1.0-rc.1`, is a pre-release. A tag without `-` is a Stable
release: it is cut only on a commit that already has a signed release candidate with
two-host LAB evidence, and only with the owner's explicit approval of the tag push. Stable
releases (v0.2.0 onward) ship with their known issues listed below; evidence levels (CI, VM,
LAB, Production) are never merged into one claim.

The workflow builds the Linux binary (Rust 1.88.0, `--locked --release --features udp-carrier`, ADR-0046
decision 18) and refuses to stage it unless the datagram plane's ALPN is present in both the bare binary and the
package-installed binary; it writes
`SHA256SUMS` and a CycloneDX SBOM, signs `SHA256SUMS` keylessly with cosign
(GitHub OIDC; **no private key exists anywhere**), self-verifies, then publishes.

The one-line install commands in `README.md` and both quickstarts pin `scripts/quick-install.sh` to a
release tag. The `lab-config` check runs `scripts/check-install-pins.sh`, which fails when a pinned tag
is missing from the remote or has no published release. curl retries a transient network failure itself
(timeout, refused connection, 408, 429 or 5xx); if it still fails, the check reports a warning instead of
failing the job. It also warns when a newer tag **has a published release**;
a tag without one, such as the burned `v0.6.0`, does not count. It refreshes nothing by itself: bump the
pin in the three documents when a release changes the installer. The script is in the `lab-config`
ShellCheck step, so a warning in it fails the job.

The release body is the curated file `docs/RELEASE_NOTES_<version>.md`, where `<version>` is the tag
without its leading `v`; a prerelease tag falls back to the base version's file (so `v0.6.0-rc.1`
would use `RELEASE_NOTES_0.6.0.md`). The workflow stops before building when that file is missing or
empty, so no release is published with an auto-generated changelog. The optional `notes` input of a
manual run replaces the file for that run only.

Assets per release: the bare binary, the install package
`baft-tunnel-TAG-linux-x86_64.tar.gz` (binary, `scripts/*.sh`, `scripts/pki/*.sh` without tests,
`systemd/`, `QUICKSTART.en.md`/`QUICKSTART.fa.md`), the pinned BAFT engine and licences, the
engine manifest, the SBOM, `SHA256SUMS` and its cosign bundle. Every file is listed in the signed
`SHA256SUMS`. Before publishing, the workflow extracts the package and runs its own
`scripts/install.sh --destdir` to prove it installs without the repository. Install steps:
[quickstart.en.md](quickstart.en.md) / [quickstart.fa.md](quickstart.fa.md).

## Verify (users)

Set `TAG` to the version being installed, then run:

```
TAG=vX.Y.Z
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.cosign.bundle \
  --certificate-identity "https://github.com/zarkmakerburg/BAFT-TUNNEL/.github/workflows/release.yml@refs/tags/$TAG" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
sha256sum -c --ignore-missing SHA256SUMS
```

The identity is pinned to the release workflow on a semantic-version tag only. Signatures
created by workflow runs on `main` or any branch do not verify. The release workflow itself
requires the selected tag to point to a commit already contained in `main` (SA-03).
Legacy releases signed from `refs/heads/main` are intentionally rejected by the hardened
installer and verifier; publish a new tag after this change is merged.

## v0.4.0 — released 2026-11-29 (Preview surface, dataset: datagram plane)

`v0.4.0` is the next release after `v0.3.1`. It ships two things a user of the published artifacts can use:
the **UDP datagram plane, compiled in and off by default** (`udp` config block, Direct only, `--features
udp-carrier` at build time), and the release-hygiene changes that make that true of the artifacts rather
than of a source build. Everything else on `main` between `v0.3.1` and this tag is documentation, the
`policy-pack` work that stays behind its own non-default feature, and LAB/harness work.

Evidence for this tag:

| Item | Record |
|---|---|
| Acceptance (pre-tag, from source) | run [46237098861](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46237098861) on `main` `74e3b76`, `UDP_LAB_RESULT result=pass rows=1 2 3 4 5 6 7` |
| Artifact-level acceptance (from this release) | `.github/workflows/udp-lab.yml` in `release_tag` mode: downloads this release, verifies `SHA256SUMS`, installs it with the package's own installer, runs row 0 (default config: no datagram socket) and rows 1-8 (opt-in, with row 8 reading the plane's published `udp.json` under traffic). Run id recorded in [Issue #2](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/2) |
| Gate decisions | ADR-0046 decisions 14 (no independent review; risk accepted for a Preview, opt-in plane), 15 (Direct only), 16 (injected loss is labelled), 17 (no performance claim), 18 (plane inside the artifact, runtime inert) |
| Required checks | `rust`, `ubuntu-2204-baseline` and `lab-config` green on the tagged commit (enforced by `release.yml` for a stable tag) |

Release notes: [RELEASE_NOTES_0.4.0.md](RELEASE_NOTES_0.4.0.md). Changelog: [../CHANGELOG.md](../CHANGELOG.md).

**The policy pack is not part of this release's surface.** It stays behind the non-default `policy-pack`
feature; its profiles have two-host measurements (run [46150559605](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46150559605)
and the four repeats that followed) but the pack remains off by default and is not advertised here.

## v0.5.0 — released 2026-11-29 (Preview surface, dataset: datagram-plane observability)

`v0.5.0` is the release after `v0.4.0` (tag `v0.5.0` → `aa6cb4321823267c800c7b7e44a87753017764c8`, annotated,
marked `latest`, not a prerelease). Its one product change is that the opt-in datagram plane becomes
**observable from the product**: `udp.json` in the instance `RUNTIME_DIRECTORY`, the `udp` member of
`GET /v1/status` and the panel's Overview card (ADR-0046 decision 19). Everything else on `main` between
`v0.4.0` and this tag is that feature's tests/docs, the RUSTSEC-2026-0620 audit fix and LAB/harness work.

Evidence for this tag:

| Item | Record |
|---|---|
| Acceptance (pre-tag, from source) | run [46295076602](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46295076602) on `main` `9b61b53`, `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9 ... status_file=udp.json`, `UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1 1` |
| Artifact-level acceptance (from this release) | `.github/workflows/udp-lab.yml` in `release_tag` mode on `v0.5.0`: downloads this release, verifies `SHA256SUMS`, installs it with the package's own installer (build step skipped), and runs rows 0-8 — run [46298707974](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46298707974), `result=pass`, same nine-row verdict |
| Signature | `cosign verify-blob SHA256SUMS --bundle SHA256SUMS.cosign.bundle --certificate-identity ".../release.yml@refs/tags/v0.5.0"` → `Verified OK`, exit 0 (cosign v2.5.3); `sha256sum -c` over the downloaded assets → all `OK` |
| Install | the package's `scripts/install.sh --binary ... --baft-engine ... --destdir ...` → `baft-tunnel 0.5.0`, engine digest `e4f04837…3647` verified as `current`, datagram ALPN `baft-udp-datagram/1` present in the installed binary |
| Install on both LAB hosts (post-release audit) | run [46305412216](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46305412216) on `main` `5f97087` in `release_tag` mode ships this release's tarball to both hosts and installs it there with the package's own `scripts/install.sh --destdir <run>/install-root/<side>`: `UDP_LAB_HOST_INSTALL side=iran result=pass installed_version=baft-tunnel_0.5.0 sha256=786a4898…1872` and the same line for `side=abroad`, with the installed path required to be byte-identical (`cmp`) to the binary the rows then ran. The same nine rows passed, both hosts were left clean (`3/3` TCP, `2/2` UDP, `fw_rules=0`, `run_procs=0`) and both run directories were removed (`UDP_LAB_TMP_CLEANUP pass`). |
| Gate decisions | ADR-0046 decisions 14 (no independent review; risk accepted for a Preview, opt-in plane), 15 (Direct only), 16 (injected loss is labelled), 17 (no performance claim), 18 (plane inside the artifact, runtime inert), 19 (status surface, row 8) |
| Required checks | `rust`, `ubuntu-2204-baseline` and `lab-config` green on the tagged commit `aa6cb43` (enforced by `release.yml` for a stable tag) |

### Assets of `v0.5.0` (sha256 computed from the downloaded files)

Eight assets, and every digest below was recomputed on 2026-11-29 from the files downloaded from the
release page — not copied from the release metadata — and each one equals the `SHA256SUMS` line and the
`digest` GitHub stores for the asset:

| Asset | sha256 |
|---|---|
| `baft-tunnel-v0.5.0-linux-x86_64` | `786a4898bc951782edd95a6a0925f8a1151af3a33834dd0ff81d9121e5981872` |
| `baft-tunnel-v0.5.0-linux-x86_64.tar.gz` | `b2845765919c57f60e74e24a4d6a91a2567724f69f6a737c1053af0505cf48d2` |
| `baft-engine-v0.5.0-linux-amd64` | `e4f04837253f83b7e52bca29bd93f0e4b2bd627325a75dee37d93b1057513647` |
| `baft-engine-v0.5.0-licenses.tar.gz` | `2e1e5f82f3a47c1cf95dac132e53f55fa06900950a7f37b88a767d1d12f4eb63` |
| `engine-manifest-v0.5.0.json` | `b0a664d6d43599a5585f023a86ea7583b55c366407b29ce736453062fb344c3a` | `baft-tunnel-v0.5.0.sbom.cdx.json` | `e256c42a120e8297ee367e1681439aa64c90c79dad66c856326495a45da8db42` |
| `SHA256SUMS` | `b643ff88b56f139b23fb2f0167d625f9df5b6a134f36e4de414bf195cfc74ef3` |
| `SHA256SUMS.cosign.bundle` | `37a4276dbf1b5c84c3a1e96d815e56184fda0d30da124d38a238bc927ae41680` |

Release notes: [RELEASE_NOTES_0.5.0.md](RELEASE_NOTES_0.5.0.md). Changelog: [../CHANGELOG.md](../CHANGELOG.md).

## v0.6.0 — `v0.6.0-rc.1` prerelease published; Stable `v0.6.0` NOT PUBLISHED

> **Superseded 2026-12-08 — kept as history.** `v0.6.0` will never be released: the tag name is burned
> by an immutable lightweight tag at `48255eb`, and the owner chose not to move it or weaken the tag
> ruleset. The corrective Stable release is **`v0.6.1`** (see the section below). Everything in this
> block about `v0.6.0` remains accurate as a record of why the number was retired.

`v0.6.0` is the release after `v0.5.0`. The product surface is unchanged: `Cargo.toml` was bumped to
`0.6.0` (PR #709) so a Stable tag can be cut from a reviewed `main` commit, and the M06 mission completed
the four two-host LAB arms. **Published:** the signed prerelease **`v0.6.0-rc.1`** — annotated tag `09c95f7c…` dereferencing to
`dff3effea4c6d3bf4d8c901cf607c9e446b6c110`, `isPrerelease=true`, published 2026-12-07T18:29:40Z, eight
assets. **Not published:** Stable `v0.6.0`. No Stable artifact, `SHA256SUMS`, SBOM or GitHub release
exists, and `v0.5.0` remains the latest non-prerelease release.

Gate status: **Stable blocked; prerelease published.** Stable publication needs the tag ruleset change and
the owner's explicit approval to run the release workflow (both blockers below). The prerelease was tagged
and published on 2026-12-07 and is the download to use for testing.

| Item | Record |
|---|---|
| Status | **Stable not published**; prerelease `v0.6.0-rc.1` published and independently verified (below) |
| Acceptance (pre-tag, from source) | four arms on `main` `0ed8c53`: pair [47775281267](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47775281267), UDP Direct [47776450120](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47776450120), multilink [47779493924](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47779493924), transport-health [47777926404](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47777926404) |
| Host state before/after | read-only inventory [47781177863](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47781177863): `TWO-HOST PREFLIGHT COMPLETE`, no remote state changed, both hosts clean, no leftover units |
| Two-host LAB reachability (2026-12-08) | read-only preflight [48057336045](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48057336045) on `main` `dff3eff`: SSH succeeded to both hosts, both report `Ubuntu 22.04.4 LTS`, kernel `5.15.0-112-generic`, `x86_64`, systemd, with `systemctl`/`nft`/`ss`/`python3`/`tc` present, `PREFLIGHT_REMOTE=ok` on both sides. **SSH reachability is not tunnel evidence.** |
| Iran→abroad TCP cause (2026-12-08) | read-only diagnosis [48058868281](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48058868281) on `dff3eff`: the abroad host's only listeners are `0.0.0.0:22`/`[::]:22` (sshd) and `127.0.0.53:53` (systemd-resolved); nothing is bound on 443, 8443, 2053 or 18300, and no `baft-tunnel*` unit is running on either host. The four `connection-refused` results in 48057336045 (RTT 104.7–126.1 ms) are therefore a **no-listener RST, not a filtered or blocked path** — a full round trip completed on every port. Nothing needs to be opened to test; the tunnel simply has to be started by the test itself. |
| Artifact-level acceptance (from this release) | run [48069389959](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48069389959) on `main` `ae33b91a` with `udp-lab.yml` in `release_tag` mode on `v0.6.0-rc.1`: the published assets are downloaded, checked against `SHA256SUMS`, installed with the package's own installer on the runner and on both LAB hosts, and rows 0-8 run on those bytes — `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9` (details below). The four two-host M06 arms above and commit-mode run [47839763140](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47839763140) on `c7618164` remain pre-tag source builds |
| Signature | `v0.6.0-rc.1`: `SHA256SUMS` signed by `release.yml@refs/tags/v0.6.0-rc.1`, independently verified 2026-12-07 (`Verified OK`). Stable `v0.6.0`: none |
| Local staging | `scripts/stage-release.sh . v0.6.0` completed locally (build with `udp-carrier`, glibc floor, ALPN `baft-udp-datagram/1`, `SHA256SUMS` verified, smoke install). Staging-path evidence only; not acceptance evidence and not a substitute for the signed build |
| Required checks | `rust`, `ubuntu-2204-baseline` and `lab-config` green on `dff3eff` (links in the verification table below); `release.yml` enforces the three checks on a Stable tag |
| Gate decisions | ADR-0046 decisions 14-19 unchanged: no independent review, Direct only, injected loss labelled, no performance claim, plane inside the artifact but inert at runtime |

**Evidence levels stay separate.** CI (the required checks), local staging, and the two-host LAB runs above
are three different things; no simulated or loopback result is offered as path evidence. Row 5's 20 % loss
and the transport-health jitter figure are **endpoint-injected** (decision 16) and are not measured
Iran↔abroad path loss or jitter. There is no independent audit of the datagram plane (decision 14, S5 open).

The three `release.yml` runs recorded for this version (47786756792, 47787065866, 47787329726) all failed
before any build: the tagged commit was not yet an ancestor of `main` in the first, and a stray branch of
the same name shadowed the tag ref in the others. Both causes were removed afterwards (PR #709 merged,
branch deleted). This history is superseded for the prerelease: `v0.6.0-rc.1` was tagged on `dff3eff` and
published successfully on 2026-12-07 (runs 47890460006 and 47890503075). Stable is stopped by the two
blockers below, not by a failing run.

### Independent verification of `v0.6.0-rc.1` (2026-12-07)

Run outside CI on the downloaded release assets:

```
TAG=v0.6.0-rc.1
sha256sum -c SHA256SUMS
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.cosign.bundle \
  --certificate-identity "https://github.com/zarkmakerburg/BAFT-TUNNEL/.github/workflows/release.yml@refs/tags/$TAG" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

| Check | Result |
|---|---|
| Asset download | all eight assets fetched from the release page; sizes match the release metadata |
| `sha256sum -c SHA256SUMS` | **all six listed artifacts OK, exit 0**. `SHA256SUMS` is not listed in itself; it is covered by the signature |
| `cosign verify-blob` | **`Verified OK`, exit 0**, cosign v3.1.6, independent of the release workflow |
| Certificate | Fulcio leaf issued by `sigstore-intermediate`, validity 2026-12-07T18:29:33Z–18:39:33Z, SAN `URI:https://github.com/zarkmakerburg/BAFT-TUNNEL/.github/workflows/release.yml@refs/tags/v0.6.0-rc.1` |
| Rekor | transparency log index `4288359870` in the bundle |
| Recorded digests | `SHA256SUMS` `c96043ec5e494948dc78556f29e6f99b44481ff8d8277bdb45638006d7440a6e`; `SHA256SUMS.cosign.bundle` `45d21211edcf0d62babcd4da97e8f278ff17ce82fbd0d34e6f9d11c989340ee4` |
| Engine pin | `engine-manifest-v0.6.0-rc.1.json` pins `artifact_sha256 = e4f04837253f83b7e52bca29bd93f0e4b2bd627325a75dee37d93b1057513647`, the digest `SHA256SUMS` records for `baft-engine-v0.6.0-rc.1-linux-amd64` |
| Tag | annotated tag object `09c95f7c6278906eb826d4e8b89ee4baf4045e68` dereferences to commit `dff3eff`; release `target_commitish` is `dff3eff` |
| Install smoke (staging) | the package tarball's own `scripts/install.sh --binary … --baft-engine … --destdir … --systemd-version 249` exited 0, staged the binary, `baft-tunnel@.service` and the engine store, and installed engine `e4f04837…3647` as `current`; the staged and installed binaries are byte-identical (`f2a581dc1a0c7b0ad3191066975fcfc6e7f24b95d61dc51a8f51dd1df2fd4ea3`) |
| Version / ALPN of the published package | bare asset and installed `/usr/local/bin/baft-tunnel` both print **`baft-tunnel 0.6.0`** (exit 0), and `baft-udp-datagram/1` is present in both binaries (1 occurrence each). The bare asset downloads without an exec bit; it was copied and `chmod 0755` before running |
| Required checks on `dff3eff` | `rust` [job 146870283746](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47888015015/job/146870283746) and `ubuntu-2204-baseline` [job 146870284375](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47888015015/job/146870284375) in run [47888015015](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47888015015); `lab-config` run [47894427198](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47894427198) |

This confirms provenance of `SHA256SUMS`, integrity of the six listed artifacts, and that the published package
installs into a scratch root and reports `0.6.0` with the datagram ALPN compiled in. It is **not** a two-host
acceptance run of the published package and adds no LAB or production evidence. Local staging
(`scripts/stage-release.sh`, `SHA256SUMS` verified, ALPN `baft-udp-datagram/1` present) remains
staging-path evidence only. Gate decisions ADR-0046 14–19 are unchanged: no independent security review,
Direct only, injected loss labelled, no performance claim, plane present in the artifact but inert at runtime.
The board entry for this verification is [Issue #2, 2026-12-08](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/2#issuecomment-7510652732).

### Two-host acceptance of the published `v0.6.0-rc.1` bytes (2026-12-08)

Run [48069389959](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48069389959) — `.github/workflows/udp-lab.yml`,
`confirm=RUN_LAB_UDP`, `release_tag=v0.6.0-rc.1`, dispatched on `main` at `ae33b91a` after it was announced on
[Issue #2](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/2#issuecomment-7518297054). Job `accept` ran 6 m 56 s and
**passed every row**. This closes the artifact-level acceptance that the earlier record listed as not tested.

| Check | Result |
|---|---|
| Source of the bytes | `UDP_LAB_SOURCE kind=release tag=v0.6.0-rc.1 sha=dff3effea4c6d3bf4d8c901cf607c9e446b6c110` — the published release, not a source build; the build step was skipped |
| Integrity | `sha256sum -c --ignore-missing SHA256SUMS` inside the release download, exit 0 |
| Tag ↔ binary version | `UDP_LAB_VERSION_BINDING tag=v0.6.0-rc.1 binary=0.6.0 basis=prerelease-tag-reports-base-version`. A prerelease tag names `Cargo.toml`'s base version, so the harness takes the expected version from the digest-verified bytes and records the binding instead of assuming the tag string (PR #722) |
| Install on both hosts | `UDP_LAB_HOST_INSTALL side=iran result=pass installed_version=baft-tunnel_0.6.0 sha256=f2a581dc1a0c7b0ad3191066975fcfc6e7f24b95d61dc51a8f51dd1df2fd4ea3` and the same line for `side=abroad` — the package's own installer into a scratch `--destdir`, byte-identical (`cmp`) to the binary the rows ran. That digest is the published `baft-tunnel-v0.6.0-rc.1-linux-x86_64` |
| Rows | `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9 carrier=quic-datagrams tcp_carrier=same-tunnel default_config=no-datagram-plane status_file=udp.json` |
| Row 0 (inert by default) | `UDP_LAB_ROW0_DEFAULT endpoint_listeners=0 entry_listeners=0 datagrams_replied=0 tcp_echo=1` |
| Rows 1-3 | byte-exact at 64/512/1181 B (20/20 each), replies on the originating client socket, 8 MiB TCP through the same tunnel (`bytes_received=8388608`), 50 concurrent 1181 B datagrams |
| Row 4 | 1300 B refused visibly (`refused=true`, `replied=false`), refusal log line present |
| Row 5 | endpoint-injected loss: 100 sent / 80 received / 80 byte-exact, `loss_pct=20.0`, `rtt_stdev_ms=10.47` — **injected at the echo endpoint**, not path loss |
| Row 6 | no datagram outside the tunnel (`leak_to_target_from_non_loopback=0`) |
| Row 7 | recovery after the serving node is cut: 512 B byte-exact 20/20 after restart, `no_tcp_fallback=4` |
| Row 8 | `udp.json` under live traffic: both sides `published=true`, `state=serving`, `pid_is_live_process=true`, positive counters (forward `received=215 replied=192`, serve `received=212 forwarded=212`), `address_strings=[]` |
| Hosts after | `UDP_LAB_HOST_CLEANUP side=iran` and `side=abroad` `result=pass listeners_tcp=3/3 listeners_udp=2/2 fw_rules=0 run_procs=0`; `UDP_LAB_TMP_CLEANUP` and `_AFTER` pass on both sides |
| Real path (M3) | `UDP_LAB_REAL_PATH {sent:200, received:200, byte_exact:200, loss_pct:0.0, jitter_ms:1.3, rtt_mean_ms:104.52, injection:"none"}` — not endpoint-injected; one 200-datagram window on this path |

Evidence level: **LAB**, this host pair and this window only. A pass here measures the **prerelease** bytes; it is
not Stable-release evidence, not a production or throughput claim, and it changes no ADR-0046 decision — reverse
direction, NAT rebinding and PMTU stay open, and row 5's loss stays endpoint-injected.

### Stable `v0.6.0` — release gates (verified 2026-12-08 on `dff3eff`)

| Gate | Status | Evidence |
|---|---|---|
| Rust tests and build | PASS (CI) | `rust` job 146870283746 on `dff3eff`; the local run recorded on `dff3eff` earlier printed 711 passed / 0 failed / 8 ignored and was not re-run in this session |
| Formatting and Clippy | PASS (local, earlier run) | `cargo fmt --check` and Clippy with warnings denied were clean on `dff3eff`; the toolchain is not present in the agent workspace now, so this is not re-run evidence |
| Ubuntu 22.04 baseline | PASS (CI) | `ubuntu-2204-baseline` job 146870284375 on `dff3eff` |
| Panel tests, typecheck, build | PASS (CI) | `panel-react` and `panel-ui` green on `dff3eff` and again on `55edb34` |
| Installer and install | PASS (staging + both LAB hosts) | package `scripts/install.sh --destdir` runs inside the release workflow; the `v0.6.0-rc.1` install smoke above ran the published package's own installer, and run 48069389959 installed that package on both LAB hosts into a scratch `--destdir` (`UDP_LAB_HOST_INSTALL` pass on both sides, byte-identical to the published binary). This is an install of the rc artifact, not of a build of `dff3eff` |
| `lab-config` | PASS (CI) | run 47894427198 on `dff3eff` |
| SHA256 and signature | PASS | `v0.6.0-rc.1`: `sha256sum -c` all OK, `cosign verify-blob` `Verified OK` (2026-12-07/08) |
| Version and metadata consistency | PASS | published package prints `baft-tunnel 0.6.0`; `Cargo.toml` on `main` is `0.6.0`; engine manifest pins `e4f04837…3647` |
| Smoke test | PASS (staging) | installed binary runs, reports `0.6.0`, and carries ALPN `baft-udp-datagram/1` |
| Two-host LAB availability | PASS (reachability only) | run 48057336045: both hosts Ubuntu 22.04.4 LTS, baseline tools present |
| Two-host acceptance of the published `v0.6.0-rc.1` bytes | PASS (LAB, 2026-12-08) | run [48069389959](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48069389959) in `release_tag` mode: rows 0-8 pass on the SHA256-verified, installer-installed bytes, both hosts reporting `baft-tunnel 0.6.0` with digest `f2a581dc…4ea3`; see the acceptance section above |
| Stable tag on the reviewed head | **BLOCKED** | `v0.6.0` is immutably fixed at `48255eb`; re-pointing it needs an owner ruleset change |
| Owner approval of the Stable tag push | **BLOCKED** | required by the tag policy above; no such approval is recorded |

ADR-0058 (Reverse UDP) is **not** a `v0.6.0` gate. Its eight acceptance gates cover a Preview feature that this release still refuses at validation; see the ADR for the gate table. No gate in this table is a Reverse UDP claim.

### Stable `v0.6.0` — blockers

| Blocker | Detail |
|---|---|
| Immutable tag | `v0.6.0` is a lightweight tag at `48255ebb06565baaeabb5a1bfc08dbd53b5898c0`. The active `v-tags-immutable` ruleset (`deletion`, `update`, `non_fast_forward`, **no bypass actors**, `current_user_can_bypass: never`) refuses to delete or move it. This is **worse than a red workflow**: `48255eb` *is* an ancestor of `main` (15 commits behind `dff3eff`) and also carries `Cargo.toml` `version = "0.6.0"`, so both guards in `release.yml` — ancestry in `main` and tag/`Cargo.toml` version match — would pass, and a Stable run on that tag would publish successfully from a commit 15 behind the reviewed head, before the `#719` licence resolution and before every verification recorded here. Publishing from the stale tag is therefore not an acceptable workaround, and re-pointing the tag is owner-only |
| Fleet Join LAB | The **dedicated Fleet Join** preflight is still failing: run [47891671062](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47891671062) (`baft-tunnel-fleet-lab-20261121`) stops in `two-host-preflight` with `REMOTE HOST IDENTIFICATION HAS CHANGED!`. This is a different environment from the Phase 0 LAB: `baft-tunnel-lab` is healthy (run 48057336045 above). Fleet Join is not part of this release's surface; its pinned key needs an owner refresh and a host-key change review |
| LAB housekeeping (observation only) | The same read-only pass shows the two hosts are **not** symmetric: Iran is bare (`RUN_DIR_ABSENT`, no `baft-tunnel` user, no stale `/opt` bases), while abroad still carries the `baft-tunnel`/`baft-tunnel-agent` users, `/run/baft-tunnel/{control,manage}` and six leftover `/opt/baft-th-lab-<runid>` directories from runs on 2026-12-06/07. Nothing is running, so this changes no result; it is recorded, not cleaned, because removing it is a state change needing owner authorization |

**Update 2026-12-08 — resolved by decision, not by touching the tag.** The owner selected Option B: the
Stable release of the 0.6 line is **`v0.6.1`** from the reviewed head, and `v0.6.0` is retired unreleased.
No tag was moved, deleted or re-created and no tag ruleset was changed. See the `v0.6.1` section below
and PR #724 for the compared alternatives. Until `v0.6.1` publishes, `v0.5.0` remains the latest
non-prerelease release.

### Tag promotion steps (owner-gated) — NOT TAKEN

> **Not taken (2026-12-08).** The owner chose not to promote this tag: steps 2 and 3 below would have
> required changing the `v-tags-immutable` ruleset, which is the protection this repository relies on.
> The procedure is kept for history and is **not** the path used for the 0.6 line; the corrective release
> is cut as `v0.6.1` on a new annotated tag with no protection change. Do not execute these steps for
> `v0.6.0`.

Steps 2 and 3 change protection configuration and an immutable tag. The agent did not perform either: both are owner-only under this repository's rules.

1. Confirm `main` is `dff3effea4c6d3bf4d8c901cf607c9e446b6c110` and the three required checks are green on it (links above).
2. Change the `v-tags-immutable` ruleset: add a bypass actor for the owner account, or temporarily disable it. Record who changed it; step 6 restores it. Without this, step 3 is refused and nothing else runs. **Owner action.**
   Before doing it, confirm what the stale tag would otherwise ship: `git merge-base --is-ancestor 48255eb origin/main` succeeds and `Cargo.toml` there says `0.6.0`, so a release run on the existing tag would *publish*, not fail — which is why the tag must be replaced rather than reused.
3. With tag-push rights, replace the stale tag with an annotated tag on the reviewed commit:
   ```
   git fetch origin --tags
   git tag -d v0.6.0
   git push origin :refs/tags/v0.6.0
   git tag -a v0.6.0 dff3effea4c6d3bf4d8c901cf607c9e446b6c110 -m "BAFT-TUNNEL v0.6.0"
   git push origin refs/tags/v0.6.0
   ```
   Then check `git rev-list -n1 v0.6.0` is `dff3eff` and `git merge-base --is-ancestor v0.6.0 origin/main` succeeds (SA-03). Keep the tag name free of any same-named branch: a shadowing branch caused two of the three failed `release.yml` runs recorded earlier for this version.
4. The tag push starts `release.yml`. To run it manually, use `v0.6.0` as the workflow ref (`gh workflow run release.yml --ref v0.6.0`). It refuses to publish unless the required checks on the tagged SHA are green and the ALPN check passes on both the bare and package-installed binary.
5. Verify the published bytes exactly as for the prerelease, with `TAG=v0.6.0`, then confirm the release is **not** a prerelease and its tag dereferences to `dff3eff`.
6. Restore `v-tags-immutable` to its pre-promotion state (no bypass actors) and record the change.
7. Update this file, [PRODUCT_ROADMAP.md](PRODUCT_ROADMAP.md) and Issue #2 with the run ids, tag object, digests and verification output.

Release notes: [RELEASE_NOTES_0.6.0.md](RELEASE_NOTES_0.6.0.md). Changelog: [../CHANGELOG.md](../CHANGELOG.md).

## v0.6.1 — Stable release (prepared 2026-12-08)

**Status: published Stable, 2026-12-08T19:32:33Z** (release id 474232988, annotated tag `v0.6.1` on `75c69b155b6c4be525ad69b34328cd6bbc991274`). This section records what ships and the gate it must pass; the acceptance,
publication and verification results are recorded under *Publication record* below. Nothing
here is claimed as a passed gate before it has run.

`v0.6.1` is the first Stable release of the 0.6 line. It carries the **same product code** as the
LAB-accepted prerelease `v0.6.0-rc.1` (`dff3effea4c6d3bf4d8c901cf607c9e446b6c110`); the only differences
are the version string and the source expression of one metric. It is **not** a bug-fix release and is not
described as one.

| Item | Record |
|---|---|
| Status | release candidate; acceptance and publication recorded in the follow-up PR |
| Why `v0.6.1` and not `v0.6.0` | `v0.6.0` is an immutable lightweight tag at `48255eb` with no release. It cannot be moved or deleted (`v-tags-immutable`, no bypass actors), and `48255eb` is 18 commits behind `main`, missing `/v1/metrics` (#718) and the `serde_json` 1.0.157 bump for RUSTSEC-2026-0649/RUSTSEC-2026-0650 (#711). Reusing it would have required weakening the tag ruleset, so the number is retired instead |
| Version bump | `Cargo.toml` `0.6.0` → `0.6.1` and the `baft-tunnel` entry in `Cargo.lock`. `panel-react/package.json` keeps its independent `0.1.0`, and `release/engine-manifest.json` keeps the pinned engine version — neither is the product version |
| Metric consistency | `src/agent.rs` printed a hardcoded `version="0.6.0"` in `baft_tunnel_info`; it now uses `env!("CARGO_PKG_VERSION")` like the rest of the agent, so the artifact cannot advertise a stale version again |
| Product code | identical to `dff3eff` apart from those two lines; no feature, refactor or post-release roadmap work |
| Tag | a new **annotated** tag `v0.6.1` on the release-candidate commit of `main`; `v0.6.0` and `v0.6.0-rc.1` are untouched |
| Required checks | `rust`, `ubuntu-2204-baseline` and `lab-config` green on the exact release-candidate SHA |
| Acceptance | a fresh `.github/workflows/udp-lab.yml` `release_tag` run **on the published `v0.6.1` bytes**: `SHA256SUMS` verified, the package's own installer on both LAB hosts, rows 0-8, hosts left clean |
| Signature | cosign keyless, identity `…/.github/workflows/release.yml@refs/tags/v0.6.1`, independently verified where tooling permits |
| Evidence levels | CI, LAB and signature checks stay separate; a green CI run is not LAB proof and LAB is not a production claim |

### Publication record (2026-12-08)

| Item | Record |
|---|---|
| Version-bump PR | [#725](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/725), reviewed head `544923a86d7eda3092a39f1b991399219ed5502e`, three required checks green on that exact head before a squash merge |
| Merge commit / `main` | `75c69b155b6c4be525ad69b34328cd6bbc991274` |
| Required checks on the candidate | `rust` job [147595821424](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48099837287/job/147595821424) success 16:07:52Z; `ubuntu-2204-baseline` job [147595821350](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48099837287/job/147595821350) success 16:07:08Z; `lab-config` job [147595819967](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48099837348/job/147595819967) success 15:58:43Z |
| Tag | annotated tag object `0253f013c89982556aa1ffbef045097f880dd69e` → commit `75c69b15…`; `v0.6.0` (`48255eb`, lightweight) and `v0.6.0-rc.1` (tag object `09c95f7c…`) unchanged |
| LAB, before publication | run [48140595396](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48140595396), commit mode on `candidate_sha=75c69b15` — `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9` |
| LAB, published bytes | run [48145136650](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48145136650), `release_tag=v0.6.1` — `SHA256SUMS` verified, installer on the runner and both hosts (`baft-tunnel 0.6.1`, `a7edd2c0…fc60`), `UDP_LAB_VERSION_BINDING … basis=stable-tag-equals-binary`, `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9`, both hosts clean |
| Publication | `release.yml` run [48142543303](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48142543303) (build success 19:35:55Z); eight assets, `draft=false`, `prerelease=false` |
| Checksums | `SHA256SUMS` (`sha256 ff9c3448…0df7`) verified locally with `sha256sum -c` → OK for all six listed files |
| Signature | independent `cosign verify-blob` on the downloaded `SHA256SUMS` → `Verified OK` (exit 0) with the `…/release.yml@refs/tags/v0.6.1` identity and the GitHub OIDC issuer |
| Rulesets | `v-tags-immutable` (27302115) and `v-stable-tags-admin-create` (27302116) unchanged: `bypass_actors` as before, `updated_at` 2026-11-15 |

Per-row numbers: [RELEASE_NOTES_0.6.1.md](RELEASE_NOTES_0.6.1.md). Evidence levels stay separate: the CI
run is not LAB proof, the LAB run is not a production claim, and the signature covers the checksum file,
not a build attestation of the hosts.

### Why `v0.6.0` is not reused

- The tag is protected by `v-tags-immutable` (`deletion`, `update`, `non_fast_forward`, **no bypass
  actors**, `current_user_can_bypass: never`). Moving it needs a ruleset change, which this repository
  deliberately keeps owner-only and which this release does not make.
- The commit it points at is not the reviewed head and is missing a security-advisory dependency bump and
  a shipped endpoint, so publishing from it would have been worse than a failed release.
- `v-stable-tags-admin-create` already allows a **new** Stable tag name, so no protection has to be
  relaxed to cut `v0.6.1`.

Release notes: [RELEASE_NOTES_0.6.1.md](RELEASE_NOTES_0.6.1.md). Changelog: [../CHANGELOG.md](../CHANGELOG.md).

## Known issues (Stable)

### v0.6.0 (Stable not published; `v0.6.0-rc.1` prerelease published)

- **Stable not published.** No `v0.6.0` asset, checksum or signature exists; do not cite `v0.6.0` as Stable or installable. The signed prerelease `v0.6.0-rc.1` is downloadable for testing and verified as recorded above.
- **The published prerelease is accepted on the two-host LAB, and is still a prerelease.** Run 48069389959 measured the `v0.6.0-rc.1` bytes end to end (rows 0-8 pass). Row 5's loss is still endpoint-injected, the real-path figures come from one 200-datagram window, and nothing here covers reverse-direction datagrams, NAT rebinding or PMTU — so this is LAB evidence for those bytes, not a Stable or production claim.
- **S5 technical evidence gaps and residual risks remain tracked.** Independent reviewer sign-off is not required under [SECURITY_ACCEPTANCE_POLICY.md](SECURITY_ACCEPTANCE_POLICY.md); no audit claim is made where no audit occurred.
- **Reverse UDP / NAT rebinding / PMTU are not accepted** ([#244](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/244), ADR-0058): the design is still Proposed (PR #650 draft); config validation and loopback reverse-topology tests exist, but the two-host LAB gate and the real-path NAT rebinding and PMTU measurements are open.
- **Fleet Join was left untouched** — the two-host preflight fails on an SSH host-key mismatch against the pinned `LAB_SSH_KNOWN_HOSTS`, so it did not run and no secret was altered; it stays a separate environment outside this release.
- **Permission conflicts** are documented on [Issue #2](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/2) and held for the owner's decision.

### v0.5.0 (released 29 November 2026)

- **Preview surface, no production-readiness claim.** The plane still ships opt-in and off, reverse-direction
  datagrams (#244), real-path loss/NAT/PMTU, persisted counters across restarts and the independent review
  (decision 14) remain open, and `udp.json` is last-writer-wins status rather than an audit log.

### v0.4.0 (released 29 November 2026)

- **Preview surface, no production-readiness claim.** The datagram plane ships opt-in and off; `ready` stays
  Unknown; the release notes carry the same wording as ADR-0046 decisions 14-18.
- **No independent security review** of the datagram plane (decision 14, accepted residual risk).
- **Direct only.** A Reverse tunnel with a `udp` block is refused at validation (decision 15).
- **Loss/jitter evidence is endpoint-injected** (row 5: 100 sent / 80 received / 80 byte-exact,
  `loss_pct=20.0`, `rtt_stdev_ms=12.32`), not measured on the Iran↔abroad path (decision 16).
- **No performance claim** for the plane; the only carrier benchmark measured the prototype on loopback and showed
  no benefit (decision 17).
- The historical S5 audit has no independent human sign-off; that absence is not a release gate under [SECURITY_ACCEPTANCE_POLICY.md](SECURITY_ACCEPTANCE_POLICY.md). Technical evidence gaps and residual risks remain documented.

### v0.3.1 (Stable, released 26 November 2026)

- **Evidence level for this tag: hosted CI only.** It was cut from reviewed `main` whose required
  checks (`rust`, `ubuntu-2204-baseline`, `lab-config`) were green on the tagged commit. The
  two-host Iran/Turkey LAB remains **suspended by owner order**, so no new two-host LAB acceptance
  is claimed for `v0.3.1`. The N-1 upgrade drill (`v0.3.0` to the current build) runs inside the
  hosted `ubuntu-2204-baseline` job (PR #440) and is not a substitute for two-host evidence.
- **S5 technical status:** S5-AUD-01 (whitespace between a header field name and the colon) is fixed
  and merged in PR #446, together with a `read_request` fuzz target and its seed corpus. The
  whole-`main` audit remains partial and its documented evidence gaps/residual risks remain tracked.
  The owner removed independent reviewer sign-off as an acceptance requirement on 2026-12-07;
  this does not convert unrun tests into PASS or claim that a complete audit occurred.
- Aged Direct flows without `session_rotate_secs` are unchanged from the v0.3.0 known item; rotation
  stays opt-in and 10 s is the tested setting.
- Reverse, the BAFT engine and stream resume remain **Preview**; `ready` and ordinary diagnostics
  `integrity` remain Unknown by design.
- Fleet CA / Join / Pairing (PR #445) is **not** part of this release. It stays open with its own
  acceptance gates and no two-host LAB.
- **Independent verification record (2026-11-26, outside CI).** The published assets of `v0.3.1`
  were downloaded from the release page and checked locally, not trusted from the workflow log:
  `sha256sum -c SHA256SUMS` reported `OK` for all six listed artifacts, and
  `cosign verify-blob SHA256SUMS --bundle SHA256SUMS.cosign.bundle --certificate-identity
  https://github.com/zarkmakerburg/BAFT-TUNNEL/.github/workflows/release.yml@refs/tags/v0.3.1
  --certificate-oidc-issuer https://token.actions.githubusercontent.com` printed `Verified OK`
  with exit status 0. `SHA256SUMS` and `SHA256SUMS.cosign.bundle` are the two remaining assets.
  This confirms provenance of the bytes published for this tag; it does not replace the missing
  two-host LAB acceptance or the S5 review.
- The GitHub release page for `v0.3.1` now carries the same evidence level and known-issue list in
  its body, so the release page alone is not more optimistic than this document.

### v0.2.2

- **Long 2 MiB flows on the Iran LAB path (LAB evidence, cause not fully proven).** In the
  rc.2 to rc.3 upgrade soaks (workflow runs 43897433228 and 43910396414, 16 November 2026),
  probes were intact until about 15:37 UTC and then repeatedly returned truncated payloads
  (for example 704377 of 2097289 bytes) from about 16:00 UTC. The working explanation is that the
  Iran network path throttles flows older than roughly 15 to 20 seconds; paired raw TCP/TLS
  controls outside the tunnel are tracked in the roadmap. It is not yet proven that the product
  is unaffected. Optional Direct session rotation (ADR-0049, off by default) is the planned
  mitigation; LAB results are listed under v0.3.0-rc.4 below.
- The `CertificateRevoked` lines in those logs follow the failure and belong to the end-of-run
  revocation checks; they were not shown to be the cause of the truncated payloads.
- Reverse `tcp-tls` and the BAFT engine remain Preview; `ready` and ordinary `integrity`
  remain Unknown by design.

### v0.3.0 (Stable, released 18 November 2026)

- The same aged-flow limit as rc.4 applies to default configurations (session rotation off). Enable `session_rotate_secs` for Iran-to-abroad Direct sessions; see rc.4 below.
- Reverse, BAFT engine and stream resume remain Preview.

### v0.3.0-rc.4 (prerelease)

- **Aged Direct flows without rotation (LAB evidence).** The v0.2.2 to rc.4 upgrade LAB without
  rotation (run 44257587909, 18 November 2026) passed signature checks, upgrade and rollback
  preflight, the cross-version restart and the 0.3.0 feature checks, then returned 589716 of
  2097289 bytes on the first post-upgrade 2 MiB probe, the same signature as v0.2.2; the soak did
  not run. Direct session rotation (ADR-0049, `session_rotate_secs`, off by default) avoids it in
  LAB: the same upgrade with rotation at 10 s (run 44271619864) completed the one-hour soak with
  278 rounds, 0 failed probes, 0 restarts and flat fd/RSS, and the tcp-tls and Noise-TCP rotation
  probes passed (runs 44269675131 and 44266349971, off 0 of 3, on 3 of 3). Rotation is opt-in,
  so default configurations still show the limit until it is enabled.
- Evidence is LAB on the Iran path for Direct only. Reverse, BAFT and stream resume (protocol v3,
  default off, Preview; chaos LAB run 44283746412) are not covered by these results.

### v0.3.1-rc.1 (prerelease, not Stable)

- Tag `v0.3.1-rc.1` (`4c2a5bc`). Prerelease channel only; the README one-line install still pins `v0.3.0`.
- Doctor: LAB PASS, one run ([44351670022](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/44351670022)).
- Upgrade LAB `v0.3.0` to `v0.3.1-rc.1` with session rotation 10 s (1 h soak): LAB PASS, one run ([44368821156](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/44368821156)).
- Upgrade LAB with rotation 30 s: FAIL ([44353076174](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/44353076174)). 3 of 243 two-megabyte probes were cut mid-transfer (34-38 s, connection reset on the draining session); 0 restarts, flat fd and memory. Not accepted as a path outage. Rotation is opt-in and 10 s is the tested setting.
- Pairing LAB for this tag is not recorded. Do not claim it until it is.
- Fleet is not enabled for remote management; enrollment confirm/sign is not yet tested end-to-end (see roadmap §9.9).

## Notes

- **v0.3.1 release train (2026-11-26).** `main` carried five merged PRs (#442, #443, #444, #441,
  #446) plus the docs record in #447. The signed prerelease `v0.3.1-rc.2` and the Stable tag
  `v0.3.1` point at the same commit `3b8bcde7cdcde64000aa199173437f511d3731b5`, so the Stable
  binary is the rc binary; both releases carry the eight signed assets. The checklist file
  [STABLE_TAG_CHECKLIST.md](STABLE_TAG_CHECKLIST.md) records the v0.2.2/v0.3.0 procedure that this
  train follows; the deviations are the evidence level (hosted CI, no two-host LAB) and the
  owner-directed waiver of the independent review for S5, both recorded above.
- Keyless signing records the repo/workflow identity in the public Sigstore
  transparency log (Rekor). If that metadata must stay private, switch to
  minisign with the key stored only as an Environment secret.
- The release workflow must exist on the default branch. Manual runs must select an existing
  version tag; the tag commit must be contained in `main`.

## Installer trust root (offline verification)

`quick-install.sh` verifies the release signature online first. When the Sigstore TUF CDN is unreachable, for example from Iran, it verifies the same bundle with the same pins against the Sigstore trust root pinned in the script (ADR-0034). Refresh that pin with `scripts/sigstore/refresh-trust.sh --update` whenever Sigstore rotates keys, and before the Fulcio chain expires; `--check` prints the date. Review the diff and ship it in the next release.
