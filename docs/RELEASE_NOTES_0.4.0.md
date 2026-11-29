# BAFT-TUNNEL v0.4.0 — Preview

**This is not production-ready.** `v0.3.1` remains the previous release. `v0.4.0` adds an **opt-in UDP datagram
plane** and ships it compiled into the published artifacts, off and inert unless a configuration asks for it.

Install is unchanged: download the release assets, verify `SHA256SUMS` (and its cosign bundle), then follow
[`QUICKSTART.en.md`](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/quickstart.en.md) /
[`QUICKSTART.fa.md`](https://github.com/zarkmakerburg/BAFT-TUNNEL/blob/main/docs/quickstart.fa.md).

## What is new

**UDP datagrams through the tunnel (Preview, Direct only, off by default).** Add an `udp` block to a `serve` and a
`forward` config and the tunnel carries UDP on its own datagram path: each datagram keeps its boundary and length,
it is authenticated with the tunnel's existing identity (CA chain, CRL, pinned peer leaf), it never becomes part of
the TCP stream, and a lost session is re-established as a new QUIC session instead of falling back to TCP.

- `serve`: `"udp": {"listen": "0.0.0.0:18301", "target": "127.0.0.1:18095"}`
- `forward`: `"udp": {"listen": "127.0.0.1:18090", "remote": "<exit-host>:18301"}`

With no `udp` block the binary behaves exactly as before: **no datagram socket is bound and no QUIC endpoint is
opened**. The plane is compiled into this release so it can be enabled without rebuilding, and it is refused
outright on a Reverse tunnel rather than accepted and narrowed.

## Evidence behind this release

LAB acceptance run
[46237098861](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46237098861) on `main` `74e3b76`:
`UDP_LAB_RESULT result=pass rows=1 2 3 4 5 6 7 carrier=quic-datagrams tcp_carrier=same-tunnel`, artifact
`udp-lab-evidence-46237098861` (sha256 `1dae7a4a1fce59701ed4a96f272a96d5ec6852a71cdb2530c5603daa5c5c9041`).

| Row | Measured on the two LAB hosts |
|---|---|
| 1 | 64 B, 512 B, 1181 B datagrams: **20/20 byte-exact each**, zero retries |
| 2 | replies **byte-exact** back to the originating client socket |
| 3 | **8 MiB TCP 8388608/8388608 byte-exact in 1.698 s** through the same tunnel, beside 1181 B datagrams **50/50** |
| 4 | a **1300 B datagram refused**, no reply, product log `refusing a datagram of 1300 bytes ... above the 1181-byte payload ceiling of a 1200-byte MTU` |
| 5 | 100 datagrams under endpoint-injected 20 % loss: **80 received, 80 byte-exact**, `loss_pct=20.0`, `rtt_stdev_ms=12.32` |
| 6 | `leak_to_target_from_non_loopback=0`; the destination port was only ever reached over loopback |
| 7 | serving node cut: log `session ... lost; reconnecting in 200 ms (no TCP fallback)`, then 512 B **20/20 byte-exact** on a fresh session |
| — | both hosts left clean: listeners `3/3` TCP and `2/2` UDP against their own pre-start baseline, `fw_rules=0`, `run_procs=0` |

The published artifacts themselves were re-verified after tagging: the release binary and package were
downloaded from this release, checked against `SHA256SUMS` (and its cosign bundle, `cosign verify-blob` exit 0),
installed with the package's own installer, and run through the same rows — row 0 with the default configuration to
prove no datagram socket exists, rows 1-7 with the opt-in configuration. Artifact-level acceptance run
[46241465251](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46241465251) on `main` `e0cac6c`, verdict
`UDP_LAB_ROWS_VERDICT 1 1 1 1 1 1 1 1` and `UDP_LAB_RESULT result=pass rows=0 1 2 3 4 5 6 7`.

| Row | Measured on the two LAB hosts (artifact-level run 46241465251) |
|---|---|
| 0 | default config: `endpoint_listeners=0`, `entry_listeners=0`, `datagrams_replied=0`, `tcp_echo=1` |
| 1-3 | 64 B, 512 B, 1181 B datagrams **20/20 byte-exact each**; **8 MiB TCP 8388608/8388608 byte-exact in 1.548 s** through the same tunnel, beside 1181 B datagrams **50/50** |
| 4 | a **1300 B datagram refused**, no reply, product log line present |
| 5 | 100 sent / 80 received / 80 byte-exact, `loss_pct=20.0`, `rtt_stdev_ms=10.32` (endpoint-injected) |
| 6 | `leak_to_target_from_non_loopback=0` |
| 7 | reconnect **200 ms**, no TCP fallback, then 512 B **20/20 byte-exact** |
| — | hosts `iran nex6189702212-6899112`, `abroad nex6189702212-9362774`: listeners `3/3` TCP and `2/2` UDP, `fw_rules=0` before and after, `run_procs=0`, temp dirs cleaned |

Cosign verification (exact command, exit status): `cosign verify-blob SHA256SUMS --bundle SHA256SUMS.cosign.bundle --certificate-identity "https://github.com/zarkmakerburg/BAFT-TUNNEL/.github/workflows/release.yml@refs/tags/v0.4.0" --certificate-oidc-issuer https://token.actions.githubusercontent.com` → `Verified OK`, exit status `0`.

## What this release does **not** claim

- **No independent security review** of the datagram plane. The review gate is an owner-delegated risk decision
  (ADR-0046 decision 14); nothing here is "reviewed", "audited" or "production-ready".
- **No UDP in Reverse.** `udp` on a Reverse tunnel is refused by validation (decision 15).
- **No real-path loss/jitter measurement.** Row 5's 20 % loss and 12.32 ms spread are injected at the echo endpoint,
  not on the Iran↔abroad path (decision 16).
- **No performance claim.** The only datagram-carrier benchmark in the repository measured the prototype on
  loopback (1.5-1.9× slower at the median, 0.62-0.75× the TCP carrier's echo throughput: no benefit shown). The
  plane that ships was not benchmarked per tuple (decision 17).
- **No change to the default data path.** Without a `udp` block, behaviour and configuration are those of `v0.3.1`.

## Known issues

- S5 and the whole-`main` audit still have **no independent human sign-off** (unchanged from `v0.3.1`).
- Reverse, the BAFT engine and stream resume remain **Preview**; `ready` and ordinary diagnostics `integrity`
  remain Unknown by design.
- Aged Direct flows without `session_rotate_secs` behave as in `v0.3.0`; rotation stays opt-in.
- The released binary now links a QUIC stack (`quinn`/`rustls`/`ring`) even for operators who never enable the
  datagram plane — the cost of "opt in without a rebuild" (ADR-0046 decision 18).
