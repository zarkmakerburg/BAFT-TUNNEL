# Changelog

Versions are SemVer on the product's own surface. Evidence levels are stated per entry and never merged:
**CI** (hosted workflow), **LAB** (the two registered hosts), **Production** (a user's real deployment). Nothing
here is a production-readiness claim; `ready` stays Unknown unless independently verified.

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
