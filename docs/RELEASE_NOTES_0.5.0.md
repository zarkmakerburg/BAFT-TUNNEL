# BAFT-TUNNEL v0.5.0 — Preview

**This is not production-ready.** `v0.4.0` remains the previous release. `v0.5.0` makes the **opt-in UDP datagram
plane observable**: an operator who enables it can now see, from the product, whether it is listening, serving or
dropping datagrams, instead of having to read a per-session log line (ADR-0046 decision 19).

Install is unchanged: download the release assets, verify `SHA256SUMS` (and its cosign bundle), then follow
[`QUICKSTART.en.md`](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/quickstart.en.md) /
[`QUICKSTART.fa.md`](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/quickstart.fa.md).

## What is new

**The datagram plane publishes its own status (`udp.json`, `GET /v1/status` → `udp`, panel card).** A running plane
writes `udp.json` into its instance `RUNTIME_DIRECTORY` every 5 s and once on shutdown, carrying only numbers and
state words:

```json
{"udp_version": 1, "pid": 12345, "mode": "serve", "state": "serving",
 "sessions_active": 1, "sessions_total": 1, "received": 212, "forwarded": 212, "replied": 0,
 "dropped_rate": 0, "dropped_malformed": 0, "dropped_oversize": 0, "dropped_no_session": 0,
 "refused_flows": 0, "last_activity_unix": 1796000000, "max_datagram": 1200, "max_payload": 1181}
```

- The file holds **no addresses, payload bytes, identities or error text**, and a reader drops it when the writing pid
  is gone, so a stopped unit cannot leave a stale "serving" behind.
- `GET /v1/status` reports it as `configured` / `available` / `state`. `not-configured` (no `udp` block) and `unknown`
  (configured, but the unit says nothing — older binary, no `RUNTIME_DIRECTORY`, or no write yet) stay **distinct**:
  neither is ever rendered as "off", and neither is ever rendered as working.
- The panel's Overview shows the state pill, received/replied datagrams and active sessions in Persian and English, and
  shows `not configured` / `unavailable` instead of a fabricated `0`.
- Per-session log lines keep their fields and now print that session's own delta, while `udp.json` carries the process
  total, so earlier LAB evidence keeps its meaning.

The plane itself is unchanged: still Preview, `udp` config block only, Direct only (refused on Reverse), and the
default build still binds no datagram socket and opens no QUIC endpoint.

## Dependencies

`cargo audit -D warnings` was red on `main` for a new advisory and is fixed here. RustSec published RUSTSEC-2026-0620
(curve25519-dalek, AVX-512 scalar multiplication) on 2026-11-29; it arrived through `snow 0.9.6`, whose Noise DH is
X25519. The advisory's affected path is AVX-512 Edwards/Ristretto multiplication, which needs a nightly build and an
AVX-512IFMA CPU, and it states the x-only multiplication used by X25519 is unaffected; the product and the release
workflow are pinned to stable 1.88, where that backend is not compiled at all. No 4.x fix exists (patched is 5.1.0, and
snow 0.9.6/0.10.0 both require `^4.1.3`), so [`.cargo/audit.toml`](../.cargo/audit.toml) records the single ignore
with this reasoning and its exit condition: delete it when snow depends on curve25519-dalek >= 5.1.0.

## Evidence behind this release

LAB acceptance run
[46295076602](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46295076602) on `main` `9b61b53`:
`UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9 carrier=quic-datagrams
tcp_carrier=same-tunnel default_config=no-datagram-plane status_file=udp.json`,
`UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1 1`, artifact `udp-lab-evidence-46295076602`
(evidence sha256 `1b7cf0839e7c4d3777edee3406e130d2c5206b27b8aed6eefb53ff2d5ad3e7a1`).

| Row | Measured on the two LAB hosts |
|---|---|
| 0 | default config: `endpoint_listeners=0`, `entry_listeners=0`, `datagrams_replied=0`, `tcp_echo=1` |
| 1 | 64 B, 512 B, 1181 B datagrams: **20/20 byte-exact each**, zero retries |
| 2 | replies **byte-exact** back to the originating client socket |
| 3 | **8 MiB TCP 8388608/8388608 byte-exact in 1.986 s** through the same tunnel, beside 1181 B datagrams **50/50** |
| 4 | a **1300 B datagram refused**, no reply, product log `refusing a datagram of 1300 bytes ... above the 1181-byte payload ceiling of a 1200-byte MTU` |
| 5 | 100 datagrams under endpoint-injected 20 % loss: **80 received, 80 byte-exact**, `loss_pct=20.0`, `rtt_stdev_ms=12.02` |
| 6 | `leak_to_target_from_non_loopback=0`; the destination port was only ever reached over loopback |
| 7 | serving node cut: log `session ... lost; reconnecting in 200 ms (no TCP fallback)`, then 512 B **20/20 byte-exact** on a fresh session |
| 8 | **new this release** — `udp.json` under live traffic, both sides launched with `RUNTIME_DIRECTORY`: serve `state=serving mode=serve sessions_total=1 received=212 forwarded=212 pid_is_live_process=true address_strings=[] pass=true`; forward `state=serving mode=forward sessions_total=1 received=215 replied=192 pid_is_live_process=true address_strings=[] pass=true` |
| — | both hosts left clean: listeners `3/3` TCP and `2/2` UDP against their own pre-start baseline, `fw_rules=0`, `run_procs=0`, temp dirs cleaned |

The run before it, [46292945761](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46292945761) on `821819c`,
measured the same rows but the stage's verdict parser never received row 8 (it was printed rather than appended to the
file the verdict reads), so it printed eight values and failed; the count guard caught the wiring gap, [PR
#535](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/535) fixed it and the run above is the passing one. Row 8's
data in that earlier run was `serve 212/212`, `forward 215/192`, both `serving`, both `pass`.

The published artifacts themselves were then measured: the `release_tag` mode of the same workflow downloads this
release, checks it against `SHA256SUMS`, installs it with the package's own installer and runs the same rows. Run
[46298707974](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46298707974) on tag `v0.5.0` (source build
step skipped, `Download and install the released artifact under test` succeeded) printed
`UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1 1` and `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9`,
with row 8 reading `udp.json` on both sides through the released binary, and both hosts clean afterwards. Artifact
`udp-lab-evidence-46298707974`, evidence sha256 `adc478ceefa9052e306ac097191da7b7a8af65501fed34c84607c9321a5a3b1e`.

After the release, the same stage grew a host-install phase and was run against this tag again: run
[46305412216](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46305412216) on `main` `5f97087` ships the
published tarball to **both LAB hosts**, installs it on each with the package's own
`scripts/install.sh --destdir <run>/install-root/<side>` into a scratch directory, and requires the installed path to
report the released version and be byte-identical (`cmp`) to the binary the rows run. Each host printed
`UDP_LAB_HOST_INSTALL side=iran|abroad result=pass installed_version=baft-tunnel_0.5.0
sha256=786a4898bc951782edd95a6a0925f8a1151af3a33834dd0ff81d9121e5981872 installer=package-installer-destdir
scratch=run-dir`; the nine rows then passed on those installed bytes (`UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1 1`),
both hosts were left clean (`3/3` TCP, `2/2` UDP, `fw_rules=0`, `run_procs=0`) and both run directories were removed
(`UDP_LAB_TMP_CLEANUP pass`). Artifact `udp-lab-evidence-46305412216`, evidence sha256
`db66a2c7575ff394aa475e57ca6659815bddb05e3dad2e72e43025b29d1c9bb6`. Nothing was installed outside the run
directory: `--destdir` is the installer's staging mode, so no user, unit, ownership or firewall change was made.

The stage that produced that run was taken from the dispatched commit (`5f97087`) rather than from this tag's tree,
which predates the host-install phase; the product under test is still this tag's released binary, downloaded from
the release and checked against `SHA256SUMS`, so no newer harness changes what was measured.

Verification done on the downloaded release: `cosign verify-blob SHA256SUMS --bundle SHA256SUMS.cosign.bundle
--certificate-identity "https://github.com/zarkmakerburg/BAFT-TUNNEL/.github/workflows/release.yml@refs/tags/v0.5.0"
--certificate-oidc-issuer https://token.actions.githubusercontent.com` → `Verified OK`, exit status `0`;
`sha256sum -c --ignore-missing SHA256SUMS` → every file `OK`; `scripts/install.sh --binary ... --baft-engine ...
--destdir ...` installed the package with its engine digest verified as `current`, and the installed binary reports
`baft-tunnel 0.5.0` with `baft-udp-datagram/1` present.

## Assets and their sha256

Eight assets. Every digest below was recomputed from the downloaded files (not read from the release page), and each
equals both its `SHA256SUMS` line and the digest GitHub reports for the asset:

| Asset | sha256 |
|---|---|
| `baft-tunnel-v0.5.0-linux-x86_64` | `786a4898bc951782edd95a6a0925f8a1151af3a33834dd0ff81d9121e5981872` |
| `baft-tunnel-v0.5.0-linux-x86_64.tar.gz` | `b2845765919c57f60e74e24a4d6a91a2567724f69f6a737c1053af0505cf48d2` |
| `baft-engine-v0.5.0-linux-amd64` | `e4f04837253f83b7e52bca29bd93f0e4b2bd627325a75dee37d93b1057513647` |
| `baft-engine-v0.5.0-licenses.tar.gz` | `2e1e5f82f3a47c1cf95dac132e53f55fa06900950a7f37b88a767d1d12f4eb63` |
| `engine-manifest-v0.5.0.json` | `b0a664d6d43599a5585f023a86ea7583b55c366407b29ce736453062fb344c3a` |
| `baft-tunnel-v0.5.0.sbom.cdx.json` | `e256c42a120e8297ee367e1681439aa64c90c79dad66c856326495a45da8db42` |
| `SHA256SUMS` | `b643ff88b56f139b23fb2f0167d625f9df5b6a134f36e4de414bf195cfc74ef3` |
| `SHA256SUMS.cosign.bundle` | `37a4276dbf1b5c84c3a1e96d815e56184fda0d30da124d38a238bc927ae41680` |

## What this release does not claim

- `transport.udp` stays **Unknown**, no engine tuple becomes `measured`, and no throughput or real-path loss claim is
  made. Row 5's loss is still injected at the endpoint (decision 16) and the plane still has no per-tuple benchmark
  against the TCP carrier (decision 17), so it may not be cited as path or performance evidence.
- Reverse-direction datagrams ([#244](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/244)), NAT rebinding/PMTU,
  persisted counters across restarts, and the independent security review (decision 14) remain open. The plane stays
  Preview, Direct only and opt-in, and no default-on path exists.
- `udp.json` is a status file, not an audit log: it is last-writer-wins, replaced every 5 s, and carries no history.
