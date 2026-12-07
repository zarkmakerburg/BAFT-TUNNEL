# BAFT-TUNNEL v0.6.0 — release notes (not yet published)

**Status: NOT PUBLISHED.** There is no `v0.6.0` release, no signed artifact and no `SHA256SUMS` for
`v0.6.0` yet. Publication is **gated and blocked** pending explicit human approval to run the release
workflow (see [Release gate](#release-gate) below). Until that approval is given and the workflow has
produced a signed, verified release, `v0.5.0` remains the latest published release and the only one that
should be downloaded.

A `v0.6.0` tag exists on the remote, pointing at the version-bump commit (`48255eb`, now contained in
`main` through PR #709). A tag alone publishes nothing: the release workflow has not completed for it.

## What v0.6.0 changes

The product surface is unchanged from `v0.5.0`. `v0.6.0` is the release cut on top of the M06 mission
work: the four LAB acceptance arms were completed on the two registered hosts, and `Cargo.toml` was
bumped from `0.5.0` to `0.6.0` (PR #709) so a Stable tag can be cut from a reviewed `main` commit.

The datagram plane keeps every constraint it had in `v0.5.0`: **opt-in, off by default, Direct only**
(refused on Reverse), compiled behind `--features udp-carrier` (ADR-0046 decisions 14-19).

## Evidence, by category

The categories below are deliberately separate. They are not interchangeable and are never merged into a
single "verified" claim.

### 1. CI

- `rust`, `ubuntu-2204-baseline` and `lab-config` were green on PR #709's head SHA `48255eb`, the same
  SHA the required checks gate on. This is CI evidence only: it shows the tree builds and its contract
  checks pass, not that the product works on a real path.
- The release workflow (`release.yml`) has **not** run to completion for `v0.6.0`. Its earlier
  attempts failed before any build step, for two reasons unrelated to the product: the tagged commit was
  not yet an ancestor of `main` (run 47786756792), and a stray branch of the same name shadowed the tag
  ref (runs 47787065866, 47787329726). Both causes were removed afterwards (PR #709 merged; stray branch
  deleted) — but no release run has been made since, by design: see [Release gate](#release-gate).

### 2. Local test runs (this workspace, not a host)

- `scripts/stage-release.sh . v0.6.0` ran to completion locally: binary built with `udp-carrier`, glibc
  floor check reported, the datagram-plane ALPN `baft-udp-datagram/1` present in the bare and installed
  binary, package built, smoke install into a staging root passed, `SHA256SUMS` generated and every
  checksum verified.
- That is **reproducibility evidence for the staging path**, not acceptance evidence for the release.
  It was produced on a build machine, not on the Iran↔abroad path, and it does not substitute for the
  signed release CI will produce.

### 3. Simulation

- **None is used as evidence anywhere in this document.** No loopback, VM, harness-injected or simulated
  topology result is offered as a LAB or path witness for `v0.6.0`.

### 4. Real LAB runs (two registered hosts, `baft-tunnel-lab`)

All four arms ran through the official workflow on the private `baft-tunnel-lab` environment, against
`main` `0ed8c53`, with pinned host keys, the shared concurrency group and guaranteed cleanup.

| Arm | Run | Verdict as printed by the run |
|---|---|---|
| pair | [47775281267](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47775281267) | pairing fingerprints match (`f927-fca0-63e8`), config shape as expected (`tcp-tls`/`direct`, `rotation_default_secs=10`), tampered-code probe refused (`rc=1`, `leftovers=0`), 64 KiB and 2 MiB transfers byte-exact, `PAIR_ROTATION_EVENTS=2`, kill -9 recovery transfer byte-exact, cleanup pass on both hosts |
| UDP Direct | [47776450120](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47776450120) | rows 0-8 pass: default config opens no datagram socket; 20/20 byte-exact at 64 B / 512 B / 1181 B; 8 MiB TCP beside 50/50 datagrams; 1300 B refused; `no_tcp_fallback=4` on the cut; `udp.json` serving; cleanup pass on both hosts |
| multilink | [47779493924](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47779493924) | `MLF_ACCEPTANCE=PASS failover_to_backup=1 recover_secs=5 switches=1 restarts=0` |
| transport-health | [47777926404](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47777926404) | `TH_ACCEPTANCE=PASS rtt_sampled=1 pid_matches=1 under_load_iran=healthy under_load_abroad=healthy`; RTT 108.34 ms, jitter 11.74 ms on the abroad side under load |

Pre-state and post-state of both hosts were recorded by the read-only inventory run
[47781177863](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47781177863):
`TWO-HOST PREFLIGHT COMPLETE: Iran and abroad hosts inspected; one Iran-to-abroad path checked; no remote
state changed. Both hosts clean, no leftover units.` No manual SSH, no firewall/route/sysctl change, no
reboot and no Fleet Join was involved.

**What these runs do not show.** Row 5's 20 % loss and the jitter figure are **injected at the endpoint**
(ADR-0046 decision 16). They are labelled as injected wherever they appear and are **not** measured
path loss or path jitter on the Iran↔abroad link, and they must not be cited as such. No throughput or
performance claim is made for the datagram plane (decision 17). `transport.udp` stays **Unknown**.

### 5. Independent audit

- **None.** No independent security review of the datagram plane has been performed (ADR-0046 decision 14). The M06 work does not claim an audit. Independent reviewer sign-off is not required; technical acceptance evidence and owner risk disposition remain mandatory.

## Residual risks (known, unresolved)

| Item | State |
|---|---|
| S5 technical security status | Findings/evidence gaps remain tracked; independent reviewer sign-off is not a gate. See [SECURITY_ACCEPTANCE_POLICY.md](SECURITY_ACCEPTANCE_POLICY.md). |
| Reverse-direction UDP (#244), NAT rebinding, PMTU | **Not accepted.** Design only (ADR-0058); none is implemented, measured or claimed. A Reverse tunnel with a `udp` block is refused at validation. |
| Fleet Join fingerprint mismatch | **Left untouched.** The separate Fleet Join environment was not run, not repaired, and its secret was not altered, because the host fingerprint does not match. It stays a separate environment outside this release. |
| Permission conflicts | Documented on Issue #2 and held for the owner's decision; not resolved by this release. |

## Release gate

Stable publication requires all three, and the third is missing:

1. A signed release candidate produced by `release.yml` from a `v*` tag on a reviewed `main` commit
   (`Cargo.toml` is at `0.6.0`; the tag exists).
2. Two-host LAB evidence — present, listed above.
3. **Explicit human approval to trigger the release workflow** — **not given**. The gate is therefore
   **blocked**, and no release run was triggered, re-run or dispatched while preparing these notes.

When approval is given, the workflow builds with Rust 1.88.0 `--locked --release --features udp-carrier`,
writes `SHA256SUMS` and a CycloneDX SBOM, signs `SHA256SUMS` keylessly with cosign via GitHub OIDC,
self-verifies, and publishes. Only then do release assets and their digests exist to be recorded here.

## Assets

**None yet.** No `v0.6.0` artifact, `SHA256SUMS`, SBOM or cosign bundle has been produced or published,
so this document deliberately lists no digests. Digests will be added from the downloaded files, not
from release metadata, when and if the release is published.

Release procedure: [RELEASE.md](RELEASE.md). Changelog: [../CHANGELOG.md](../CHANGELOG.md).
