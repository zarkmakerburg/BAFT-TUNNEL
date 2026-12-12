# Changelog

Versions are SemVer on the product's own surface. Evidence levels are stated per entry and never merged:
**CI** (hosted workflow), **LAB** (the two registered hosts), **Production** (a user's real deployment). Nothing
here is a production-readiness claim; `ready` stays Unknown unless independently verified.

## v0.6.2-rc.1 — 2026-12-09 (Release Candidate, not published)

### Added

- **Unified product release governance (Engine, Agent, Web Panel, Android, Installer, Documentation).**
  The manifest records the Cargo product version, internal panel version and built APK version.
  An unsigned rehearsal checks the APK metadata and recomputes the manifest after download.
  Publishing requires a tagged build and the Android release signing key.
- **Agent and API:** operator accounts, sessions and roles (viewer, operator, administrator, owner)
  on the existing Agent API (`/v1/auth/login`, `/v1/auth/renew`, `/v1/auth/logout`, `/v1/auth/whoami`,
  `/v1/operators*`), and the durable operations ledger (`GET /v1/operations`, `GET /v1/operations/{id}`)
  with idempotent lifecycle writes. No parallel backend, no new database.
- **Android Operator:** the management client for the same Agent API — login, session renewal and
  storage, whoami and role view, operations with filter and pagination, fleet nodes, enrollment state,
  operator accounts, and 401/403 handling. Liquid-glass UI, Persian RTL and English LTR, light and
  dark themes, first-connect host-key confirmation, password sign-in.
- **Web Panel:** sign-in with session renewal, role-aware navigation, Operations and Operators pages
  with filter and pagination, Fleet view, separate loading, empty, error and success states, Persian
  RTL and English LTR, light and dark themes.

### Fixed

- The Android operator scopes sessions to the selected node and includes engine and diagnostic views.
- The panel distinguishes certificate issuance from enrollment and blocks stale offer actions.
- Rust and Android validate shared read-only host and engine inventory documents. No live v2
  route is enabled by these contracts.
- Session resumption now enforces the stream limit across redemptions.
- Node certificate generation refuses dangling output symlinks.

### Known limits

- The release APK needs the `ANDROID_RELEASE_*` signing secrets, which are not set in this
  workspace; no release-signed APK exists for this candidate yet. The debug APK is a CI artifact
  only and is never a release asset.
- No Android device or emulator run and no browser visual run were made for this candidate; the
  device gate stays manual. No live two-client run against one Agent on a real host was made.
- The package version is now `0.6.2`. A successful unsigned rehearsal does not establish signed
  candidate or two-host LAB acceptance.

### Evidence

- Integrated tree tested locally on 2026-12-09: Rust tests, panel tests (146), panel typecheck,
  panel build and dist check, compatibility gate, and a loopback HTTP smoke test of the Agent
  (login, whoami, operators, operations, renew, fleet nodes, logout, wrong-password rejection).
- Android unit tests run in CI on the Android branches; no device run.

## v0.6.1 — 2026-12-08 (Stable, published)

### Changed

- **The product version is `0.6.1`.** `v0.6.0` is a burned tag name — an immutable lightweight tag at
  `48255eb` with no release — so the first Stable release of the 0.6 line carries the next patch number.
  Nothing in the product surface changes between `v0.6.0-rc.1` and `v0.6.1`: this is a tag-name
  correction, **not** a code fix, and it is recorded that way rather than described as a bug fix.
- **The Prometheus `baft_tunnel_info` metric now reports the crate version instead of a copy.**
  `src/agent.rs` hardcoded `version="0.6.0"`, so the metric would have kept advertising the previous
  version after any bump — the same drift that made the stale tag look current. It now reads
  `env!("CARGO_PKG_VERSION")`, like every other version surface in the agent.

### Notes

- `v0.6.0` is not moved, deleted or re-tagged, and no tag ruleset was modified; the tag keeps its own
  history and is documented as never released.
- Preview/experimental status is unchanged: the datagram plane stays opt-in, off by default and Direct
  only; Reverse, the BAFT engine and stream resume stay Preview.

### Evidence

- Tag: annotated `v0.6.1` on `main` `75c69b155b6c4be525ad69b34328cd6bbc991274` (squash merge of #725, head
  `544923a` reviewed with all three required checks green).
- CI on that exact SHA: `rust`, `ubuntu-2204-baseline` and `lab-config` green (jobs 147595821424,
  147595821350, 147595819967).
- LAB, both runs `result=pass` with `UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1 1`: commit mode on the candidate
  (run [48140595396](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48140595396)) and `release_tag`
  mode on the published bytes with the installer on both hosts, `baft-tunnel 0.6.1`, `cmp`-identical
  (run [48145136650](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48145136650)). Both hosts clean.
- Release: `release.yml` run [48142543303](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48142543303)
  published eight assets, `prerelease=false`, 2026-12-08T19:32:33Z; `sha256sum -c SHA256SUMS` OK and an
  independent `cosign verify-blob` returned `Verified OK`.
- Full record: [docs/RELEASE_NOTES_0.6.1.md](docs/RELEASE_NOTES_0.6.1.md) and [docs/RELEASE.md](docs/RELEASE.md).

## Unreleased — future-dated evidence hardening (2026-12-05)

### Changed

- **Future-dated evidence is no longer treated as current.** Agent surfaces (`udp_status`, `traffic`,
  tunnel `data_path`/`counters_age`/`last_bidirectional`, in-product integrity probe) now report
  `unknown`/not-live when a sample is stamped ahead of the reader's clock, instead of a saturating
  age of zero that made a stale/future document look maximally fresh. Fleet reports such nodes as
  `future` (not live). `transport_health::RttEstimator::fresh` returns `None` for future stamps.
  The same guard was applied to latent surfaces `target_guard::LookupGate` (cache TTL and per-hour
  budget window) and `resume_registry` (drop stamp).

### Evidence

- Branch: `fix/future-evidence-agent-surfaces` @ `058a9d0dfc24562c310a50ec8cc1736c65d4664c`.
- `cargo build` ✅; default tests 676 passed/0 failed/8 ignored; udp-carrier 701 passed/0 failed/8 ignored;
  `cargo fmt --all --check` ✅; `cargo clippy --locked --all-targets` ✅ (default + udp-carrier);
  `cargo audit -D warnings` ✅ exit 0.
- Regression tests: `a_future_datagram_sample_is_unknown_not_a_served_plane`,
  `a_future_report_is_not_live`, `future_stamped_cache_is_not_treated_as_current`,
  `a_future_dropped_stamp_is_not_trusted_as_a_drop`.
- Issue #2 checkpoints: 7432432533, 7432505163.

## v0.5.0 — 2026-11-29

Preview release on top of `v0.4.0`. The opt-in datagram plane becomes **observable**: an operator who
enables it can now see, from the product, whether it is listening, serving or dropping datagrams —
before this, its counters existed only in a per-session log line (ADR-0046 decision 19).

### Added

- **Datagram plane status (`udp.json`, `GET /v1/status` → `udp`, panel card).** A running plane publishes
  its state (`starting`/`listening`/`serving`/`stopped`), mode, active and total sessions, per-reason drop
  counters (`dropped_rate`, `dropped_malformed`, `dropped_oversize`, `dropped_no_session`, `refused_flows`),
  received/forwarded/replied datagram counts, last-activity time and the enforced datagram/payload ceilings,
  every 5 s and once on shutdown. The file holds no addresses, payload, identities or error text and is
  dropped when its writing pid is gone. `GET /v1/status` reports it as `configured`/`available`/`state`
  with `not-configured` and `unknown` kept distinct — a configured plane whose unit says nothing is unknown,
  never "off" and never "working". The panel's Overview shows the state pill, received/replied datagrams
  and active sessions, in Persian and English, and shows `not configured`/`unavailable` instead of `0`.
- **Per-session log lines keep their fields and now print that session's own delta** while `udp.json`
  carries the process total, so existing LAB evidence keeps its meaning.

### Dependencies

- **`cargo audit -D warnings` was red on `main` for a new advisory and is fixed here.** RustSec published
  RUSTSEC-2026-0620 (curve25519-dalek, AVX-512 scalar multiplication) on 2026-11-29; it arrived in the
  lockfile through `snow 0.9.6`, whose Noise DH is X25519. The advisory's affected path is AVX-512
  Edwards/Ristretto multiplication, which needs a nightly build and an AVX-512IFMA CPU, and it states that
  the x-only multiplication used by X25519 is unaffected; the product and the release workflow are pinned
  to stable 1.88, where that backend is not compiled at all, and the nightly fuzz jobs' only use of the
  crate is the same X25519 DH. No 4.x fix exists (patched is 5.1.0, and
  snow 0.9.6/0.10.0 both require `^4.1.3`), so `.cargo/audit.toml` records the single ignore with this
  reasoning and its exit condition: delete it when snow depends on curve25519-dalek >= 5.1.0.

### Evidence

- **LAB, two registered hosts:** run [46295076602](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46295076602) on
  `main` `9b61b53` printed `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 8 6 7 rows_expected=9 carrier=quic-datagrams
  tcp_carrier=same-tunnel default_config=no-datagram-plane status_file=udp.json` and
  `UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1 1`, artifact `udp-lab-evidence-46295076602` (sha256 `1b7cf083…a7a1`).
  Rows 0-7 are the `v0.4.0` acceptance unchanged (default config binds no datagram socket; 64/512/1181 B byte-exact
  with byte-exact replies; 8 MiB TCP 8388608/8388608 in 1.986 s beside 1181 B datagrams 50/50; a 1300 B datagram
  refused; 80/80 byte-exact under endpoint-injected 20 % loss; no non-loopback reach to the destination port; cut and
  reconnect in 200 ms with no TCP fallback). **Row 8 is this release's row:** with both sides launched under
  `RUNTIME_DIRECTORY`, `serve` read `state=serving sessions_total=1 received=212 forwarded=212` and `forward` read
  `state=serving received=215 replied=192`, each with `pid_is_live_process=true` and no address strings. Hosts left
  clean: `3/3` TCP, `2/2` UDP against their own baseline, `fw_rules=0`, `run_procs=0`.
- **LAB, the published tarball installed on both hosts (post-release audit):** run
  [46305412216](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46305412216) on `main` `5f97087` with
  `release_tag=v0.5.0` downloads this release, checks `SHA256SUMS`, then ships the package to both hosts and
  installs it there with the package's own `scripts/install.sh --destdir <run>/install-root/<side>`. Each host
  printed `UDP_LAB_HOST_INSTALL side=iran|abroad result=pass installed_version=baft-tunnel_0.5.0
  sha256=786a4898bc951782edd95a6a0925f8a1151af3a33834dd0ff81d9121e5981872`, the installed path had to be
  byte-identical (`cmp`) to the binary the rows then ran, and the same nine rows passed
  (`UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1 1`). Both hosts clean afterwards (`3/3` TCP, `2/2` UDP, `fw_rules=0`,
  `run_procs=0`) and `UDP_LAB_TMP_CLEANUP` `pass` on both; artifact `udp-lab-evidence-46305412216` (sha256
  `db66a2c7575ff394aa475e57ca6659815bddb05e3dad2e72e43025b29d1c9bb6`).
- **LAB, artifact-level acceptance:** run [46298707974](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46298707974)
  in `release_tag` mode passed the same nine rows against the downloaded release (source-build step skipped).
- **CI:** the same `main` SHA's hosted checks are green, including `cargo +1.88.0 audit -D warnings` with the single
  documented ignore above.

### Unchanged and still not claimed

- `transport.udp` stays Unknown, no engine tuple becomes `measured`, and no throughput or real-path loss
  claim is made. The plane is still Preview, Direct only, opt-in, and needs its own `udp` block. Reverse
  datagrams (#244), real-path loss/jitter, NAT rebinding/PMTU and the per-tuple benchmark remain open.
- The default build still contains no datagram plane, and `release.yml` keeps failing a release whose
  binaries lack the plane's ALPN.

## v0.4.0 — 2026-11-29

Preview release. Stable `v0.3.1` remains the previous release; this one adds an **opt-in** datagram plane and
ships it compiled into the published artifacts, **off and inert** unless a config asks for it.

### Added

- **UDP datagram plane (Preview, `udp` config block, Direct only).** A tunnel can now carry UDP datagrams on
  their own datagram path — per-datagram boundaries and lengths preserved, authenticated with the tunnel's own
  identity (CA chain, CRL, pinned peer leaf), never converted into the TCP stream and never falling back to TCP
  when the session drops. `serve` owns the QUIC endpoint and the destination, `forward` owns the user-facing UDP
  socket; a datagram above the 1181-byte payload ceiling of the 1200-byte MTU is refused visibly, not truncated.
  The plane is compiled into the released binary (`--features udp-carrier` at build time) so an operator can opt
  in from a downloaded artifact, and it stays off unless the config carries an `udp` block (ADR-0046 decisions 11,
  13, 14-18).
- Evidence: LAB run [46237098861](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46237098861) on `main`
  `74e3b76`, `UDP_LAB_RESULT result=pass rows=1 2 3 4 5 6 7`. Recorded numbers, per row: 64 B, 512 B and 1181 B
  datagrams **20/20 byte-exact each** with replies byte-exact to the originating socket; **8 MiB TCP
  (8388608/8388608 byte-exact) in 1.698 s through the same tunnel** while 1181 B datagrams ran **50/50**; a 1300 B
  datagram **refused** with no reply and the product's own log line; 100 datagrams under **endpoint-injected** 20 %
  loss arriving **80/80 byte-exact** (`rtt_stdev_ms=12.32`) with no retransmission; **no datagram to the
  destination port from anything but loopback** (`leak_to_target_from_non_loopback=0`); a cut that logged
  `session ... lost; reconnecting in 200 ms (no TCP fallback)` then **20/20 byte-exact** after restart; both hosts
  left clean (listeners `3/3` TCP and `2/2` UDP against their own baseline, `fw_rules=0`, `run_procs=0`).
- Artifact-level acceptance of the published release: run
  [46241465251](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46241465251) on `main` `e0cac6c`,
  `UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1`, `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 6 7`. Row 0 (default config):
  `endpoint_listeners=0`, `entry_listeners=0`, `datagrams_replied=0`, `tcp_echo=1`. Rows 1-3: 64/512/1181 B
  datagrams 20/20 byte-exact; TCP 8388608/8388608 in 1.548 s with 50/50 datagrams. Row 4: 1300 B refused, no reply,
  product log line present. Row 5: 100 sent / 80 received / 80 byte-exact, `loss_pct=20.0`, `rtt_stdev_ms=10.32`
  (endpoint-injected). Row 6: `leak_to_target_from_non_loopback=0`. Row 7: reconnect 200 ms, no TCP fallback, then
  20/20 byte-exact. Hosts `iran nex6189702212-6899112`, `abroad nex6189702212-9362774`: 3/3 TCP and 2/2 UDP
  listeners and `fw_rules=0` before/after, `run_procs=0`, temp dirs cleaned.
- Published `SHA256SUMS` cosign signature verified locally: `cosign verify-blob SHA256SUMS --bundle
  SHA256SUMS.cosign.bundle --certificate-identity
  "https://github.com/zarkmakerburg/BAFT-TUNNEL/.github/workflows/release.yml@refs/tags/v0.4.0"
  --certificate-oidc-issuer https://token.actions.githubusercontent.com` → `Verified OK`, exit status `0`.

### Changed

- Release artifacts now build with `--features udp-carrier` and the release workflow fails if the plane is missing
  from the staged binary or from the package-installed binary. The default `cargo build` (no features) still
  contains no plane and binds nothing; the `udp-carrier` CI job keeps asserting that.

### Not in this release, and why

- **No independent security review of the datagram plane.** Gate (b) is an owner-delegated risk decision
  (ADR-0046 decision 14), so no "reviewed", "audited" or "production-ready" wording applies to it.
- **No UDP in Reverse.** A Reverse tunnel with a `udp` block is refused at validation, not silently narrowed
  (decision 15).
- **Real-path loss and jitter unmeasured.** The 20 % loss and 12.32 ms spread above are injected at the echo
  endpoint; the Iran↔abroad path's own loss is not measured (decision 16).
- **No performance claim.** The only benchmark of a datagram carrier in this repository measured the prototype on
  loopback: 1.5-1.9× slower at the median and 0.62-0.75× the TCP carrier's echo throughput, i.e. **no benefit
  shown**. The plane that ships has not been benchmarked per tuple (decision 17).
- **The Adaptive Traffic Policy Pack** stays behind its own non-default feature and is not part of this release's
  surface.

## v0.3.1 — 2026-11-26

Stable. Same commit as `v0.3.1-rc.2`; evidence level hosted CI only (`rust`, `ubuntu-2204-baseline`, `lab-config`
green on the tagged commit), two-host LAB suspended by owner order at the time, S5 sign-off still open. Details and
known issues: [docs/RELEASE.md](docs/RELEASE.md).

## v0.3.0 — 2026-11-18

Stable. See [docs/RELEASE.md](docs/RELEASE.md) and [docs/STABLE_0.3.0_EVIDENCE.md](docs/STABLE_0.3.0_EVIDENCE.md).

## v0.2.0 — 2026-11-05

Stable, signed. See [docs/STABLE_0.2.0_EVIDENCE.md](docs/STABLE_0.2.0_EVIDENCE.md).
