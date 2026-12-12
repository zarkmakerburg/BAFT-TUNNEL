# Reverse (tcp-tls) acceptance before public display in the Wizard

Scope: Reverse with the `tcp-tls` engine, currently Preview (ADR-0021 Amendment 1). `noise-tcp` Reverse stays disabled; the `baft` engine does not support Reverse. This is a separate gate from P0-4 (core data path, run 42525790470), which is not repeated.

## Acceptance criteria

All must pass on the two shared LAB hosts, on an exact `main` SHA, with run evidence. Stage: `lab/real-hosts/reverse-accept-stage.sh` (`reverse_accept=<soak seconds>`).

| # | Criterion | Check |
|---|-----------|-------|
| R1 | Installed product path | Clean install, `setup init/join --direction reverse`, generated configs describe Reverse (public node: listen + ingress; service node: target + remote), Apply start through the non-root local agent into hardened `baft-tunnel@` units running as `baft-tunnel` |
| R2 | Outbound-only | Service node has no listener on the tunnel port and holds an outbound connection to the public node |
| R3 | Integrity | 64 KiB and 2 MiB echo through the user ingress match |
| R4 | Observability | `/v1/diagnostics`, `/v1/status`, `/v1/traffic` on both nodes agree with the measured traffic; tiers secure_channel, identity, authorization, session, data_path pass; receipt does not claim `ready` |
| R5 | Stability | Soak (`reverse_accept` seconds, target 1800): 0 failed probes, 0 unit restarts, bounded fd and RSS growth |
| R6 | Reconnect | SIGKILL of each node and stop + Apply restart of each node recover within 90 s |
| R7 | Backup/restore | `backup.sh`, simulated loss, `restore.sh`: content, owners and modes identical (non-root key ownership survives), tunnel works after restart |
| R8 | Update/rollback | `update.sh` to a new digest keeps the tunnel; a binary that fails at start is rolled back automatically and the tunnel recovers |
| R9 | Revocation | Revoked service-node certificate is refused; diagnostics attribute it to the secure channel. Code-level evidence: `tunnel::tests::revoked_service_node_certificate_is_refused_end_to_end` — it revokes the service-node certificate through `pair_ca::revoke`, then asserts the next real TLS handshake is refused and attributed to `secure_channel` (Linux CI, needs `openssl`). That is not a two-host LAB result: **the live LAB run for R9 is still outstanding.** |
| R10 | Cleanup | Uninstall leaves no BAFT-TUNNEL resources; listeners and unit files unchanged; firewall drift is reported, never hidden |

Not covered (stated limits): cross-version update in this two-host gate (the upgrade path itself now has hosted evidence from the released `v0.3.0` to the current build, PR #440; running it here needs the shared LAB hosts), multi-hour soak, hostile network paths beyond P0-4 R3, other operating systems.

## Verdict

Accepted for display as **Preview** on 2026-11-09. **Not Stable.**

LAB run: [42619848756](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42619848756), main `8fde7db`, clean install of a local build (binary sha256 `8fbbf657...2dc5b`) on both shared LAB hosts through the hardened non-root units and the local agent.

| Criterion | Result |
|---|---|
| Setup `--direction reverse`, Apply start (public node first, then service node) | applied on both; `non_root=1`; `outbound_only=1` (service node has no listener) |
| Data integrity | 64 KiB and 2 MiB echo sha256 match, before and after update |
| Stability | 1800 s, 138 rounds, 0 failed probes, max probe 4 s, fd 12→12 / 10→10, RSS +108 kB each, 0 restarts |
| Reconnect | service SIGKILL 4 s, public SIGKILL 4 s, stop + Apply restart 3 s each |
| Diagnostics, status, traffic | both nodes: secure_channel, identity, authorization, session, data_path `pass`; state `carrying_traffic`; counters equal both ways; integrity `unknown` by design |
| Backup / restore | owners and modes identical, recovery 3 s |
| Update | guarded update ok (3 s); failing binary rolled back (3 s) |
| Revocation | revoked service certificate refused; tiers `secure_channel` and `session` `fail` |
| Uninstall | clean; listeners and units unchanged |
| `secure_channel stage failed` counter | public/service 0/0 after soak and 0/0 after update (this run only) |

### Owner finding: counters 486 / 524

Cause: the local agent samples the tunnel port every 5 s with a bare TCP connect that closes without data, and the server logged each one as a failed secure channel (about 17k per day of uptime, so hundreds per soak). Not a tunnel fault. Fixed in PR #125 (a connection that closes before sending a byte is not a handshake attempt). The harness now counts per run and asserts 0/0, which the evidence run above shows. The service node always had 0.

### Defects found and fixed on the way

- #125: agent probe noise (above).
- #129: `data_path` stayed `unknown` when a short echo straddled two 5 s sampling windows (run 42604383181 failed on this). Growth in both directions within 10 s now counts.
- #126, #127: LAB harness SSH retry and stale-host cleanup (harness only).

### What may be shown

- **Preview**: Reverse with `tcp-tls`, in the Wizard and capability contract, labelled Preview.
- **Not allowed**: Stable; "Ready" (the receipt reports `ready=unknown` by design, so no Ready state may be claimed); production-ready; any Reverse for `noise-tcp` (stays disabled) or `baft` (no Reverse).

### Still open (why not Stable)

- No multi-hour soak (1800 s here, 1200 s in R3).
- No cross-version update inside this two-host gate (`cross_version_update=0`). The hosted `ubuntu-2204-baseline` drill does upgrade from the released `v0.3.0` to the current build with config and key digests unchanged and a verified rollback (PR #440). That is CI evidence, not a two-host LAB result, so the marker stays 0.
- Single LAB pair; no real packet-loss run in this gate (covered in R3).
- Unrelated firewall drift on the abroad host during the run (3 lines of an nft set, not BAFT-TUNNEL rules; `baft_fw_rules=0`).
- Wizard role labels: fixed. In Reverse the Wizard now says "Public node (receives users)" for `serve` and "Service node (dials out)" for `forward`, labels the public node's port as the user-facing port, and shows Reverse as Preview (never Stable or Ready).

## ADR-0037 re-acceptance with integrity probes (2026-11-16)

Trusted run 43937260711 (`phase1-trusted-reverse-lab.yml`, candidate `3757bdcb9d52`, binary sha256 `9d1a43cd7ca09e1196d2a864448cd0fc7d78ed24621ad5cc878a38228e9c8916`): PASS, including
`integrity_probe_public=pass integrity_probe_service=pass`, soak 1800 s (138 rounds, 0 failed, max 4 s), fd/RSS flat, 0 restarts,
backup/restore, update and automatic rollback, revocation refused, uninstall clean. Verdict unchanged: **Preview**, not Stable.
Open: multi-hour soak, cross-version update in the two-host gate (hosted upgrade path proven in PR #440), `receipt_ready=unknown` by design.

## Extended Reverse acceptance

The manual Reverse workflow accepts 60 to 7200 seconds in canonical decimal form.
Use 7200 for an uninterrupted two-hour run. The default remains 600 seconds.
Duration validation precedes the credential-bearing job. Its 180-minute timeout
reserves one hour for installation, recovery checks and cleanup at maximum soak.
Record the exact candidate, probe failures, resource deltas, restarts and cleanup
outcome. A longer timeout alone provides no acceptance evidence.
