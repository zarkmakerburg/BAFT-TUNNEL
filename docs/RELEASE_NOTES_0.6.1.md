# BAFT-TUNNEL v0.6.1 — release notes

**Status: Stable release candidate. Not published at the time of this commit.**
The publication record — run ids, digests and the independent signature check — is added to this file and
to [RELEASE.md](RELEASE.md) after the artifact exists. Nothing below is a result claim.

## Why `0.6.1` and not `0.6.0`

`v0.6.0` is a **burned tag name**: an immutable, lightweight tag on `48255eb`, a commit 18 behind `main`
that never produced a release. It cannot be moved or deleted — the `v-tags-immutable` ruleset refuses both
with no bypass actors — and it is missing two changes the accepted candidate already contains, the
`/v1/metrics` endpoint (#718) and the `serde_json` 1.0.157 bump for RUSTSEC-2026-0649 / RUSTSEC-2026-0650
(#711). Freeing that name would have required weakening the tag protection.

So the number is retired and the first Stable release of the 0.6 line carries the next patch number.
**This is a tag-name correction, not a code fix**; there is no bug and no behaviour change to describe.

## What ships

The same product surface as `v0.6.0-rc.1`, which passed the two-host LAB acceptance on 2026-12-08:

- **No new feature.** The 0.6 line's content is the M06 work that the prerelease already carried; `v0.6.1`
  re-publishes it under a releasable version.
- **The datagram plane keeps every constraint.** Opt-in, off by default, Direct only (refused on Reverse),
  compiled in behind `--features udp-carrier` (ADR-0046 decisions 14–19).
- **One internal consistency change.** The Prometheus `baft_tunnel_info` metric reported a hardcoded
  `version="0.6.0"`; it now reports `CARGO_PKG_VERSION`. Without that, the Stable artifact would have
  advertised the retired version — the same drift that made the stale tag look current.

## What does not change

- Preview and experimental status is unchanged: Reverse, the BAFT engine and stream resume stay Preview;
  the datagram plane stays Preview and inert without a `udp` block.
- No ADR decision changes; no acceptance criterion is relaxed.
- `v0.6.0` and `v0.6.0-rc.1` keep their history untouched. No tag was moved, deleted or re-created, and no
  tag ruleset was edited.

## Evidence (levels kept separate)

| Level | What it will show | Where |
|---|---|---|
| CI | `rust` (audit, licences, fmt, tests, clippy `-D warnings`, release build, installer/quick-install/menu/systemd checks), `ubuntu-2204-baseline`, `lab-config` green on the exact release-candidate SHA | follow-up documentation PR |
| LAB | `udp-lab.yml` in `release_tag` mode on the **published `v0.6.1` bytes**: `SHA256SUMS` verified before install, the package's own installer on both registered hosts, rows 0–8, byte identity with the published binary, hosts left clean | same |
| Signature | `sha256sum -c SHA256SUMS` and `cosign verify-blob` with the `…/release.yml@refs/tags/v0.6.1` identity, run outside CI | same |

A pass at one level says nothing about the others. Green CI is not LAB evidence, LAB is not production
readiness, and no throughput or path claim is made anywhere in this release.

## Known issues

- **The plane is still Preview and opt-in.** No independent security review exists (ADR-0046 decision 14);
  that is a disclosed residual risk, not a passed gate.
- **Row 5's loss is endpoint-injected** (decision 16) and the real-path figures come from one
  200-datagram window. Reverse-direction datagrams, NAT rebinding and PMTU are not accepted
  ([#244](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/244), ADR-0058 stays Proposed).
- **`v0.6.0` is not installable and never will be.** Do not cite it as a release or install it; there is no
  asset, checksum or signature for it. Use `v0.6.1`, or `v0.6.0-rc.1` for testing the prerelease.
- **Fleet Join is untouched** — its preflight fails on an SSH host-key mismatch against the pinned
  `LAB_SSH_KNOWN_HOSTS` in `baft-tunnel-fleet-lab-20261121`; it is a separate environment and not part of
  this release's surface.

## Install

Download the assets, verify the signature and checksums, then follow
[quickstart.en.md](quickstart.en.md) / [quickstart.fa.md](quickstart.fa.md):

```
TAG=v0.6.1
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.cosign.bundle \
  --certificate-identity "https://github.com/zarkmakerburg/BAFT-TUNNEL/.github/workflows/release.yml@refs/tags/$TAG" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
sha256sum -c --ignore-missing SHA256SUMS
```
