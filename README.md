<div align="center">

# BAFT-TUNNEL

### Secure server-to-server connectivity. Direct or Reverse.

A security-first, Linux-native tunnel platform built around authenticated connections, explicit authorization, and predictable operations.

<br />

**Public repository · AGPL-3.0-only core and web panels · Rust core · TCP + TLS 1.3 · Direct / Reverse**

<img alt="release" src="https://img.shields.io/badge/release-v0.5.0-blue">
<img alt="status" src="https://img.shields.io/badge/status-not%20production--ready-red">
<img alt="UDP datagram plane" src="https://img.shields.io/badge/UDP%20datagram%20plane-preview%20%C2%B7%20opt--in%20%C2%B7%20Direct%20only-yellow">

<a href="https://app.codspeed.io/zarkmakerburg/BAFT-TUNNEL?utm_source=badge"><img src="https://img.shields.io/endpoint?url=https://codspeed.io/badge.json" alt="CodSpeed"/></a>

</div>

---

## What is BAFT-TUNNEL?

BAFT-TUNNEL connects Linux servers across networks where inbound reachability cannot be assumed. It is designed to support two connection paths:

- **Direct** — one endpoint establishes a connection to the other endpoint's reachable listener.
- **Reverse** — an endpoint behind NAT or a restrictive firewall initiates an outbound connection; logical forwarding streams travel back over that authenticated connection.

Both modes share the same security-focused transport foundation. They are connection modes, not separate cryptographic protocols.

The project is independent: no BAFT source code, Git history, credentials, release keys, or deployment state are imported.

## Project status

<sub>Updated: 6 December 2026 · source baseline: `main` at `0f77f0da` (PR #679 squash merge) · roadmap: [docs/PRODUCT_ROADMAP.md](docs/PRODUCT_ROADMAP.md)</sub>

> **`v0.5.0` released 29 November 2026 (annotated tag on `aa6cb43`, latest, not a prerelease); the datagram
> plane is Preview and the product is not production-ready.** Its one product change is that the opt-in UDP
> datagram plane becomes **observable**: `udp.json` in the instance `RUNTIME_DIRECTORY`, the `udp` member of
> `GET /v1/status`, and the panel's Overview card (ADR-0046 decision 19). A configured plane whose unit says
> nothing reads `unknown` — never `off`, never `working` — and `transport.udp` stays `Unknown`. Evidence: LAB run
> [46295076602](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46295076602) on `main` `9b61b53` passed
> all nine rows; the release's own artifacts were then installed and measured in `release_tag` mode (run
> [46298707974](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46298707974), same nine rows), and an
> independent audit of this tag recomputed all eight asset digests, `cosign verify-blob` → `Verified OK`, and
> installed the published tarball on both LAB hosts through its own installer before the pass — see
> [Issue #2](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/2) and [docs/RELEASE.md](docs/RELEASE.md).
>
> **What it does not claim:** the datagram plane has not had a third-party security review (ADR-0046 decision 14); this is a disclosed residual risk, not an acceptance gate under [SECURITY_ACCEPTANCE_POLICY.md](docs/SECURITY_ACCEPTANCE_POLICY.md). UDP
> in Reverse (15), no real-path loss/jitter (16), no performance claim (17). Full text:
> [docs/RELEASE_NOTES_0.5.0.md](docs/RELEASE_NOTES_0.5.0.md) and [CHANGELOG.md](CHANGELOG.md).

> **Stable `v0.3.1` released 26 November 2026 (signed, `latest`); not production-ready.** It ships the same commit as the signed prerelease `v0.3.1-rc.2`. Evidence for this tag is **hosted CI only**: `rust`, `ubuntu-2204-baseline` and `lab-config` were green on the tagged commit. The two-host Iran/Turkey LAB is suspended by owner order, so no two-host LAB acceptance is claimed for `v0.3.1`.
>
> **Remaining blockers after this release:** the two-host LAB acceptance (suspended by owner order) and the technical S5 evidence gaps tracked in the [security acceptance policy](docs/SECURITY_ACCEPTANCE_POLICY.md). Independent reviewer sign-off is not required. The published `v0.3.1` bytes themselves were verified outside CI — `sha256sum -c SHA256SUMS` returned `OK` for all six listed artifacts and `cosign verify-blob` returned `Verified OK` — and the release page lists the known issues. See [docs/REMAINING_WORK_PLAN.md](docs/REMAINING_WORK_PLAN.md) for the closed/open split.
>
> **S5 technical findings and evidence gaps remain tracked.** The owner has removed independent reviewer sign-off as an acceptance requirement; green CI is still not a substitute for the applicable negative tests, fuzzing or LAB evidence. See [docs/SECURITY_ACCEPTANCE_POLICY.md](docs/SECURITY_ACCEPTANCE_POLICY.md) and [docs/RELEASE.md](docs/RELEASE.md).
>
> **Previous Stable `v0.3.0` released 18 November 2026 (signed); not production-ready.** Earlier milestone: trusted U7 acceptance passed on the signed RC.7 package in [run 43063199428](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/43063199428): both LAB hosts completed setup, Direct traffic integrity, 3600-second soak, backup/restore, update/rollback, revocation and uninstall. U8 operator documentation was completed and merged in [PR #165](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/165) (merge `52a2825254f8254386f71af7220c7cb244200fc2`). B1 structured localized evidence is merged on `main` (`311b706`, with the duplicate `diag.next.*` key fix in `62d7ee6`). B2 integrity probe ("Test tunnel") is implemented under [ADR-0028](docs/ADR-0028-authenticated-integrity-probe.md) and accepted for Direct on trusted two-host run [43407066796](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/43407066796). Protocol v2 is the default (O1, #268).

- **`tcp-tls` Direct:** supported pre-release path with real two-host integrity, recovery, revocation, operations, and bounded soak/loss evidence.
- **`tcp-tls` Reverse:** real outbound-only data path with recovery and impairment evidence; remains **Preview**, not Stable.
- **`noise-tcp`:** Experimental Direct only. Reverse is not accepted or offered.
- **BAFT engine:** separate, pinned Go process; **Preview, Direct only**. It is visible in the catalogue but guided setup cannot yet configure it.
- **Panel PKI (D2):** panel → local Agent → root helper → isolated offline CA → certificate/CA/CRL import → pairing → Start passed the trusted two-host repeat ([run 42996224181](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42996224181)). This is Direct evidence and does not imply Stable readiness.
- **CRL renewal/push (U1):** a 30-day CRL was renewed offline, pushed and activated on both LAB nodes, and tunnel recovery/integrity passed ([run 42656507521](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42656507521), product-code SHA `8be7437`, an ancestor of current main).
- Apply receipts report observed effects; `ready` remains **Unknown** by design. The panel and Agent are local to each host. Fleet report transport is Preview and default off; there is no central control plane or online enrollment yet.
- U7 scope is Direct only; `ready` and ordinary diagnostics `integrity` remain Unknown. An unrelated six-line firewall/address-set drift on the abroad LAB host remains open as S10; no BAFT-TUNNEL firewall rules were present. Stable `v0.3.1` is released; production deployment has not occurred. The owner has removed independent pre-stable review/sign-off as a required gate. Technical security testing and owner disposition of residual risks remain required. LAB soak is capped at one hour.

| Area | Current state |
|---|---|
| Runtime | Rust, Tokio, rustls TLS 1.3, Yamux; fixed destinations and bounded sessions/streams |
| Supported baseline | Ubuntu 22.04 LTS / systemd 249 |
| Direct `tcp-tls` | Supported pre-release; real two-host evidence |
| Reverse `tcp-tls` | Preview; outbound-only data path, not Stable |
| `noise-tcp` | Experimental Direct only |
| BAFT engine | Separate pinned process; Preview Direct only; not configurable in Wizard |
| PKI | Offline CA, certificate issuance/revocation, multi-CA/CRL overlap, operator CRL renewal and SSH push |
| Agent / panel | Per-host loopback Agent. React panel is the default at `/` (decision [ADR-0054](docs/ADR-0054-react-local-agent-panel.md), merged in [PR #350](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/350)); the classic static JavaScript panel stays at `/classic` for one release. Persian RTL and English LTR |
| Control plane / Fleet | Report transport LAB PASS (one run, [44338843969](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/44338843969), throwaway openssl PKI). Enrollment ([#384](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/384)) and operator API ([#388](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/388)) on `main`; Add-server UI ([#393](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/393)) confirm/sign untested; root signer helper is in draft [#394](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/394), not on `main`. SSH enrollment and remote update not enabled |
| Release | `v0.5.0` (29 November 2026, latest, not a prerelease; datagram plane opt-in and Preview); last Stable-by-maturity `v0.3.1` (signed); Reverse, BAFT engine and stream resume remain Preview |

Project record: [HQ control board](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/2).

## Quick install (Ubuntu 22.04, x86_64)

One line installs the latest published release on the stable channel (currently `v0.5.0`). The script is pinned to a release tag, not `main`, resolves the newest non-prerelease release unless you pass `--tag`, and before it extracts or runs anything it verifies the release's keyless Sigstore signature and SHA-256 checksums and stops if either check fails. It installs the panel agent only; no tunnel is started, and the datagram plane inside the package stays off until a config enables it. For an older or exact version, add `--tag vX.Y.Z`; a prerelease needs `--channel prerelease`.

```bash
curl -fsSL https://raw.githubusercontent.com/zarkmakerburg/BAFT-TUNNEL/v0.5.0/scripts/quick-install.sh | sudo bash -s -- --register t1
```

`t1` is your instance name (letters, digits, `_`, `-`). To inspect the script first, download it, read it, then run it:

```bash
curl -fsSL -o quick-install.sh https://raw.githubusercontent.com/zarkmakerburg/BAFT-TUNNEL/v0.5.0/scripts/quick-install.sh
less quick-install.sh
sudo bash quick-install.sh --register t1
```

Add `--verify-only` to check the signed release without installing, `--tag vX.Y.Z` to pin another release, or `--channel prerelease` for Preview builds (Reverse and the BAFT engine are Preview). This is a CI/sandbox-verified install path; it is not a production-readiness claim.

### Automatic tunnel (pairing; no files to copy)

Available from `v0.3.0` (ADR-0050, Preview): install on both servers with the command above, then create the tunnel from the panel (Create tunnel on the first server, Connect with the code on the second), or from the shell:

```bash
# first server (accepts the connection): prints a one-time code, then asks you to approve the other server
curl -fsSL .../scripts/quick-install.sh | sudo bash -s -- --channel prerelease --offer mytunnel --service-port 8080
# second server: paste the code
curl -fsSL .../scripts/quick-install.sh | sudo bash -s -- --channel prerelease --pair 'BAFT1-...'
```

Both servers show the same short key fingerprint; approve only if they match. The code is single-use and expires in 15 minutes. Open the tunnel port (default TCP 8443) on the first server's firewall yourself; BAFT-TUNNEL never changes firewall rules. Without a terminal `--offer` refuses to run unless you add `--auto-approve`. Direct `tcp-tls` only for now; the panel asks whether each server is in Iran or abroad (`--location iran|abroad` on the shell); an Iran server that dials out gets a 10 s session rotation default. Reverse is designed in ADR-0050 Addendum 2 and not implemented yet. Evidence: LAB PASS on one run for pairing ([44224936582](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/44224936582)); see [roadmap §9.7](docs/PRODUCT_ROADMAP.md) for the rest.

### HTTPS panel (domain or IP)

Add `--domain` or `--ip` and the installer sets up an HTTPS front end (nginx) on the host and prints the link and the login token in a framed block at the end. Without either flag it asks on the terminal (empty answer = SSH tunnel only; `--no-https` skips the question). The panel itself stays non-root and loopback-only (ADR-0033).

```bash
# domain: Let's Encrypt certificate, auto-renewed (ports 80 and 443 must be reachable)
curl -fsSL .../scripts/quick-install.sh | sudo bash -s -- --register t1 --domain panel.example.com --email you@example.com
# IP: certificate from a CA generated on the host; the browser warns until you trust/pin the CA fingerprint that is printed
curl -fsSL .../scripts/quick-install.sh | sudo bash -s -- --register t1 --ip 203.0.113.10
```

If HTTPS setup fails it is rolled back and the panel stays loopback-only; it never falls back to plain HTTP. After installation the interactive menu opens on a terminal (`--no-menu` to skip, or run `sudo baft-tunnel menu` later). HTTPS is available from the first release that ships `scripts/panel-https.sh`.

**نصب یک‌خطی (فارسی):** دستور بالا آخرین نسخه پایدار امضاشده را نصب می‌کند. اسکریپت به تگ نسخه قفل شده (نه `main`) و پیش از هر اجرا امضای Sigstore و SHA-256 را بررسی می‌کند. برای بررسی قبل از اجرا، اسکریپت را دانلود کنید و بخوانید (دستورهای بالا)، یا با `--verify-only` فقط راستی‌آزمایی کنید. `t1` نام دلخواه نمونه است.

### Build and install from source

A checkout of this repository (an unreleased commit, or a release tag) installs with the same script. It needs the Rust toolchain pinned in `rust-toolchain.toml` (1.88) and a C toolchain; `panel-react/dist` is committed, so Node is only needed after changing `panel-react/src` (`npm ci && npm run build`, then commit `dist`).

```bash
cargo build --release
sudo scripts/install.sh --binary target/release/baft-tunnel --register t1
sudo baft-tunnel menu        # or open the panel: ssh -L 18080:127.0.0.1:18080 HOST
```

To rehearse it without touching the host, add `--destdir /tmp/root` (staging: no user, ownership, systemd or Agent-token changes). Upgrade an existing install with `sudo scripts/update.sh --binary target/release/baft-tunnel`; remove it with `sudo scripts/uninstall.sh --stop`, which keeps configuration and keys unless `--purge-config --yes` is given. The PKI, automatic pairing and Fleet commands call `/usr/bin/openssl`, so hosts that use them need `openssl` installed.

**ساخت و نصب از سورس (فارسی):** مخزن را با `cargo build --release` بسازید و با `sudo scripts/install.sh --binary target/release/baft-tunnel --register t1` نصب کنید. برای آزمایش بدون تغییر میزبان، `--destdir /tmp/root` را اضافه کنید (فقط فایل؛ بدون کاربر، مالکیت، systemd یا توکن). ارتقا با `sudo scripts/update.sh --binary target/release/baft-tunnel` و حذف با `sudo scripts/uninstall.sh --stop` انجام می‌شود؛ پیکربندی و کلیدها بدون `--purge-config --yes` می‌مانند. دستورهای PKI، جفت‌سازی خودکار و Fleet به `/usr/bin/openssl` نیاز دارند.

## Local engine inventory

Run `baft-tunnel engine inventory --store /path/to/engine-store --host-id node-1`
with the same store used by `engine install`. The host ID is an operator-supplied
label. The command writes a host-v2 JSON report to stdout without launching an
engine or changing the store. A successful command means the report is valid.
Check `engines.baft.state` before selecting BAFT.

- `installed_verified` means the current artifact matches the bundled SHA-256 pin.
- `incompatible` means the stored release verifies against its own manifest but differs from the pin.
- `absent` means there is no current installation at the selected path.
- `verification_failed`, `unsupported_platform` and `unknown` are unavailable states.

The report covers the selected store only. Standalone binaries, running processes,
certificate health and end-to-end connectivity require separate checks.

## Security model

Security is part of the transport design, not an optional add-on.

- TLS 1.3 mutual authentication for the current TCP data plane.
- Explicit peer identity, tunnel identity, direction, and capability authorization.
- No plaintext fallback or silent downgrade.
- Revocation-aware certificate validation using CA-signed CRLs.
- Bounded frames, sessions, streams, queues, and connection deadlines.
- Fixed forwarding destinations; a remote peer cannot select arbitrary targets.
- No forwarded-payload logging.
- Least-privilege service execution and hardened systemd defaults.

On the Ubuntu 22.04 / systemd 249 baseline, the node key source is a root-only PEM file delivered to the service with `LoadCredential=`; this is service-scoped access, not encryption at rest. `LoadCredentialEncrypted=` is an opt-in path for systemd 250+ and is not required by the baseline. Offline CA issuance, 30-day CRL renewal and operator-initiated SSH push/activation are implemented and have two-host evidence; distribution is not centrally automated. Online enrollment and central control-plane work remain deferred. A P0+P1 security assessment found no Critical or High issue in its reviewed scope. A full independent pre-stable security review has not been performed and is not required; technical security testing and owner disposition of residual risks remain required under [docs/SECURITY_ACCEPTANCE_POLICY.md](docs/SECURITY_ACCEPTANCE_POLICY.md). This project does not claim to be undetectable or to provide censorship-proof connectivity.

## Technology

| Layer | Technology |
|---|---|
| Core, agent, API, CLI | Rust |
| Async runtime | Tokio |
| Secure transport | rustls · TLS 1.3 |
| Multiplexing | Yamux |
| Alternative engine | Noise IK over TCP (`noise-tcp`, Experimental) |
| HTTP/API | Small loopback HTTP server on Tokio (no framework) |
| Web interface | Plain JavaScript, no build step; Persian-first RTL with English |
| Persistence | JSON files in the state directory |

QUIC is a planned optional transport, not part of the current data plane.

## Verified LAB evidence

All runs used the configured Iran and abroad LAB hosts with temporary files and processes only; cleanup passed. Each result is tied to one commit and one workflow run.

| Run | Commit | Result |
|---|---|---|
| [42506805986](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42506805986) (Reverse, `tcp-tls`) | `2d8cd5e` | PASS: outbound-only service node, 64 KiB and 2 MiB integrity (SHA-256 matched), reconnect after restarting either node, busy port refused, wrong identity refused, wrong pin refused, revoked certificate refused, recovery after refusals; Direct and revocation checks also passed |
| [42504156305](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42504156305) (BAFT engine) | `2d8cd5e` | PASS: Direct and BAFT's own reverse path with 2 MiB integrity, unauthorized identity, wrong pin, revoked client and revoked listener refused, bad binary hash refused to start, hardened systemd 249 units (`NoNewPrivileges`, `MemoryDenyWriteExecute`), listener-unit recovery and engine SIGKILL recovery |
| [42996224181](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42996224181) (trusted D2 PKI repeat) | immutable signed RC.7 candidate | PASS: installed Agent + panel, offline CA ceremony, CSR/certificate/CA/CRL import, pairing, Start and tunnel checks; `host_drift=none` |
| [42656507521](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42656507521) (U1 CRL renewal/push) | `8be7437` (ancestor of current main) | PASS: offline 30-day CRL renewal, SSH push and activation on both nodes, CRL number `0x1002→0x1003`, 2 MiB recovery/integrity, short and replayed CRLs refused |
| [43063199428](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/43063199428) (trusted U7 integrated MVP acceptance) | `1219f547` | **PASS:** release-tag, signed-asset verification and real two-host acceptance all completed successfully. See the U7 acceptance record in the roadmap and HQ Issue #2. |

Earlier "Reverse" LAB results (before 8 November 2026) tested a label only, not a reverse data path, and are **not** evidence for the current Reverse implementation (see [ADR-0021](docs/ADR-0021-connection-topology-and-reverse.md)).

These are bounded LAB results, not a production-readiness certification or a long-duration reliability claim. The project does not require a multi-hour soak; any soak is capped at 60 minutes. `noise-tcp` Reverse is untested and unavailable.

## Engineering principles

1. **Verify before declaring healthy.** Missing or stale telemetry is unknown, never healthy.
2. **Plan before applying.** Mutations should be previewed, authorized, recorded, and recoverable.
3. **Authenticate, then authorize.** A valid certificate alone does not grant tunnel access.
4. **Fail closed.** Invalid identity, policy, revocation data, or protocol framing must not silently weaken security.
5. **Keep operations understandable.** Safe defaults and guided workflows should make routine setup approachable without hiding risk.
6. **Prove the environment.** Simulation, mock tests, and real-host LAB results are reported separately.

## Roadmap

The authoritative phase model and delivery order are maintained in [docs/PRODUCT_ROADMAP.md](docs/PRODUCT_ROADMAP.md). U7 signed-RC.7 MVP acceptance passed; U8 operator guides are merged. B1 is merged (`311b706`, `62d7ee6`). B2 (Direct integrity probe) is accepted; B3–B6 follow in roadmap order. Later Fleet/control-plane and additional transport work remains gated; do not infer that a planned item is shipped from this README.

## Repository guide

- [Architecture and component boundaries](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/ARCHITECTURE.md)
- [Threat model](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/THREAT_MODEL.md)
- [Security guide](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/SECURITY_GUIDE.md)
- [Phase 1 implementation status and acceptance gaps](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/PHASE1_IMPLEMENTATION_STATUS.md)
- [Operator guide](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/OPERATOR_GUIDE.md) (interactive install menu: `sudo scripts/install.sh` or `sudo baft-tunnel menu`, Persian/English)
- [Real-host LAB setup](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/REAL_HOSTS_LAB.md)
- [Connection topology and Reverse (ADR-0021)](docs/ADR-0021-connection-topology-and-reverse.md)
- [React local Agent panel (ADR-0054)](docs/ADR-0054-react-local-agent-panel.md)
- [Product roadmap](docs/PRODUCT_ROADMAP.md)
- [HQ control board](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/2)
- [Engineering guardrails](docs/ENGINEERING_GUARDRAILS.md)
- [Product UX and installer acceptance](docs/PRODUCT_UX_ACCEPTANCE.md)
- [Phase 0 two-host LAB instructions](docs/PHASE0_TWO_HOST_LAB.md)
- [Phase 0 evidence history](docs/PHASE0_EXIT_EVIDENCE.md)

## Repository access and use

The BAFT-TUNNEL project-owned Rust core, web panels, and corresponding source and supporting build, test, installation and documentation files are licensed under the [GNU Affero General Public License, version 3 only](LICENSE) (SPDX: `AGPL-3.0-only`). See [NOTICE](NOTICE) for the scope and third-party exceptions.

The owner approved this change on 26 December 2026. Earlier proprietary releases are not retroactively relicensed by this decision. The Android operator application under `android/` is outside the scope of this grant; third-party code, fonts, and separately distributed engines retain their respective licences. No licence is granted for BAFT-One or any private repository by this change.

If you distribute covered binaries, comply with the AGPL's source and notice requirements. Users interacting remotely with a modified covered program must have the source opportunity required by section 13. See [the licensing record and release checklist](docs/LICENSING_METADATA.md).

---

<div align="center">

**BAFT-TUNNEL** · Built for secure, verifiable connectivity.

<sub>Development status is documented honestly: implemented, tested, planned, and production-ready are different states.</sub>

</div>
