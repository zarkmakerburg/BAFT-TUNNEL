# BAFT-TUNNEL v0.6.1 — release notes

**Status: Stable, published 2026-12-08T19:32:33Z** from annotated tag `v0.6.1` on
`75c69b155b6c4be525ad69b34328cd6bbc991274`. `release.yml` published eight assets with
`isPrerelease=false`. Everything below the evidence heading is a result from a named run or command, and
each level (CI, LAB, signature) is kept separate from the others.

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

| Level | Result | Evidence |
|---|---|---|
| CI | **green on the exact candidate** `75c69b15` | `rust` job [147595821424](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48099837287/job/147595821424) — audit, licences, fmt, tests, clippy `-D warnings`, release build, installer/quick-install/menu/systemd checks — (16:07:52Z); `ubuntu-2204-baseline` job [147595821350](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48099837287/job/147595821350) (16:07:08Z); `lab-config` job [147595819967](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48099837348/job/147595819967) (15:58:43Z) |
| LAB, before publication | **pass, 9/9 rows** on a source build of the candidate | run [48140595396](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48140595396) — `udp-lab.yml` commit mode, `candidate_sha=75c69b15`: `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9`, `UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1 1` |
| LAB, published bytes | **pass, 9/9 rows** on the downloaded release | run [48145136650](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48145136650) — `release_tag=v0.6.1`: `SHA256SUMS` verified before install, the package's own installer on the runner and on both hosts, each host reporting `baft-tunnel 0.6.1` at `a7edd2c0…fc60` (`UDP_LAB_HOST_INSTALL … result=pass`), `UDP_LAB_VERSION_BINDING tag=v0.6.1 binary=0.6.1 basis=stable-tag-equals-binary`, `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9`, `UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1 1` |
| Signature | **verified outside CI** | on the downloaded release: `sha256sum -c SHA256SUMS` → OK for all six listed files; `cosign verify-blob --bundle SHA256SUMS.cosign.bundle --certificate-identity …/.github/workflows/release.yml@refs/tags/v0.6.1 --certificate-oidc-issuer https://token.actions.githubusercontent.com SHA256SUMS` → `Verified OK`, exit 0 |

Rows 0–8 in the published-bytes run (run 48145136650), as printed by the harness:

- **Row 0 — default config binds nothing:** `endpoint_listeners=0 entry_listeners=0 datagrams_replied=0 tcp_echo=1`.
- **Row 1 — user-to-destination delivery, byte-exact:** 64 / 512 / 1181 B datagrams, **20/20 byte-exact of 20 sent** each, `retried=0`, replies of the same lengths.
- **Row 2 — reply back to the originating socket:** `replies_byte_exact=true`.
- **Row 3 — TCP beside datagrams:** 8388608/8388608 bytes **byte-exact in 1.35 s** while 1181 B datagrams ran **50/50**.
- **Row 4 — above-ceiling datagram refused visibly:** 1300 B, `refused=true replied=false`, refusal log line present.
- **Row 5 — loss and jitter, endpoint-injected and labelled as such:** 100 sent, 20 lost, **80/80 byte-exact**, `rtt_stdev_ms=10.16`, `mode=endpoint-injected-drop-every-5-with-0-30ms-jitter`.
- **Row 6 — no UDP outside the tunnel:** `leak_to_target_from_non_loopback=0` (target port 18095, endpoint port 18301).
- **Row 7 — recovery after the serving node is cut:** `session … lost; reconnecting in 200 ms (no TCP fallback)`, `no_tcp_fallback=4`, then **20/20 byte-exact** 512 B datagrams on the fresh session.
- **Row 8 — the plane's published status under load:** `serve 212/212 forwarded`, `forward 215 received / 192 replied`, both `state=serving` with live pids and no address strings.
- **Real path (M3, no injection):** 200/200 byte-exact, `loss_pct=0.0`, `jitter_ms=1.08`, RTT mean **109.01 ms** (108.11–116.95) over one 200-datagram window.
- **Host state:** `UDP_LAB_HOST_CLEANUP side=iran|abroad result=pass listeners_tcp=3/3 listeners_udp=2/2 fw_rules=0 run_procs=0`, then `UDP_LAB_TMP_CLEANUP` and `UDP_LAB_TMP_CLEANUP_AFTER` `result=pass` on both hosts.

The pre-publication run (48140595396) printed the same nine-row verdict on the candidate source build, with 8 MiB of TCP byte-exact in 1.245 s and row 5 at `rtt_stdev_ms=9.89`.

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
