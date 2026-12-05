# P2: upgrade and rollback of an installed node

**Status:** implemented 2026-12-05 against `main` `03049e0cfe81af3e88e597ef51d4e4e78ba52111`
(before this change). Results here are labelled **SIMULATED** (staged node roots on loopback)
or **UNKNOWN**. Nothing in this document is two-host LAB acceptance, and no Stable or
Production-ready claim is made. Reverse, UDP Reverse and Stream Resume stay **Preview**.

**Related:** [ADR-0025](ADR-0025-backup-restore-update-rollback.md) (guarded update with automatic
rollback), [ADR-0013](ADR-0013-node-key-custody.md) (key custody),
[ADR-0016](ADR-0016-ubuntu-2204-systemd-compatibility.md) (baseline credentials),
[OPERATOR_GUIDE.md](OPERATOR_GUIDE.md), [REMAINING_WORK_PLAN.md](REMAINING_WORK_PLAN.md).

## 1. What is actually being upgraded

An installed Direct node is: `/usr/local/bin/baft-tunnel`, the template
`/etc/systemd/system/baft-tunnel@.service`, the operator scripts under
`/usr/local/lib/baft-tunnel`, and the node's data (`/etc/baft-tunnel`: config, `pki/`, `credentials/`,
CRL; `/var/lib/baft-tunnel`). `update.sh` is a data backup (`backup.sh`), then `install.sh`
(which keeps the previous binary/unit/lib as a rollback backup), then a restart and a health
window, then `rollback.sh` automatically if the new build does not stay up (ADR-0025).

Between the previous shipped release (`v0.3.0`) and this tree, **there is no data-layout
migration to perform**: `git diff v0.3.0 -- scripts/install.sh scripts/update.sh scripts/rollback.sh
systemd/baft-tunnel@.service` is empty, and the only added units are the Fleet/control helpers. The
identity, trust and enrollment files are the same paths with the same formats, and neither the
update nor the rollback writes them. The one real layout migration in this area — the agent
control request-directory boundary — is a separate path (`install-agent-control.sh
--upgrade-boundary`, covered on real systemd by `scripts/pki/test-agent-service-lifecycle.sh`).

That is a finding in itself: the upgrade is a binary/unit/scripts swap, so what has to be proven is
that the swap really leaves identity and trust alone and that an interruption cannot strand the
node.

## 2. The drill

`scripts/test-upgrade-identity-cycle.sh CURRENT_BIN [PREVIOUS_BIN [PREVIOUS_SCRIPTS_DIR]]`

Runs entirely in a temporary directory with `install.sh --destdir`: no root, no systemd, no
privileged network change, no firewall or route touch. Two nodes ("abroad" serving, "iran"
forwarding) each get their own staged root, a real CA, per-node certificates with
`urn:baft-tunnel:node:<id>` SANs, a CRL, a `LoadCredential`-style credential and the real
`apply --config … --confirm` command the unit runs, with the key delivered through
`CREDENTIALS_DIRECTORY` exactly as systemd delivers it. A loopback echo target and a 128 KiB
self-checking payload give the application-level round trip; both configs pin the peer's
SHA-256 certificate fingerprint, so a round trip can only succeed with the original identities.

When `PREVIOUS_BIN`/`PREVIOUS_SCRIPTS_DIR` are given (CI: the `v0.3.0` worktree), the N-1 node is
**installed by that release's own installer**, then upgraded with this tree's `update.sh`.

| Arm | Assertion |
|---|---|
| N-1 → current | `UPDATE_OK`, installed binary is the current one, and both nodes serve the same byte-exact round trip afterwards |
| identity/trust | config, `pki/`, `credentials/` and the credential drop-in keep the same digest across every arm; certificate fingerprint and node keys are byte-identical at the end |
| rollback | `rollback.sh` restores the previous binary, the node serves the same round trip, and the state digest is unchanged |
| three cycles | upgrade → rollback → upgrade, each with a round trip, digests stable after each step |
| interruption | `update.sh` killed with SIGKILL at 0.15/0.35/0.7/1.4 s; the installed binary must be a **complete** old or new build (never truncated or missing), the operator scripts must still be installed, config/PKI/key must be unchanged, the node must still serve the round trip, and the documented recovery (rerun `update.sh`) must report `UPDATE_OK` and keep serving |
| damaged binary | a truncated installed binary is repaired from the update's own binary backup and the node serves the round trip again |

## 3. Result

**SIMULATED** (staged roots, process-level, loopback; local run on this workspace and the
`ubuntu-2204-baseline` CI job):

```
upgrade-identity-cycle: current=aefbd4f2c973 previous=1dd3d0577e4b …
   round trip exact: before-upgrade (131072 bytes)
   round trip exact: after-upgrade (131072 bytes)
   round trip exact: rollback-1 … rollback-3, upgrade-1 … upgrade-3 (131072 bytes each)
   round trip exact: interrupted-0.15 … interrupted-1.4, recovered-0.15 … recovered-1.4
   round trip exact: damaged-binary-recovered (131072 bytes)
UPGRADE_IDENTITY_CYCLE_RESULT cycles=3 interruptions=4 upgrade_s=1 payload_bytes=131072
identity_unchanged=1 trust_unchanged=1 state_digest_unchanged=1
BAFT_UPGRADE_IDENTITY_CYCLE=PASS previous='baft-tunnel 0.3.0'
```

Local wall time ≈ 21-27 s. The previous release in that run is the real `v0.3.0` tag built with
`cargo build --locked --release` in a worktree, not a same-code substitute.

**No product defect was found.** The first runs failed on the drill itself (PEM vs DER fingerprint,
a mismatched tunnel id in the fixture, a running image refusing `truncate`), each fixed in the
drill; the installer's binary/unit/drop-in writes are already temp-file + rename, which is why the
killed runs always left a complete build.

## 4. What this does not establish (UNKNOWN)

- **A real systemd upgrade with a live tunnel.** This drill starts the same `apply` command the
  unit runs, but it is not a unit. The `ubuntu-2204-baseline` job's
  `scripts/pki/test-systemd-baseline-lifecycle.sh` covers the actual unit, `LoadCredential=`,
  restart and port-open after a cross-version upgrade and rollback; it still does not carry
  application payload through the upgraded unit.
- **Two-host LAB upgrade with traffic.** No real WAN path, no two machines, no live stream across
  the upgrade window. LAB acceptance for upgrade/rollback remains open.
- **Power loss / disk full / kernel crash during an upgrade.** SIGKILL of the update process is
  the strongest interruption this environment can produce; a truncated on-disk binary is covered
  only as a recovery drill, not as a state the installer is known to create.
- **Encrypted credential mode, the `baft` engine store, Reverse/UDP Reverse nodes.** Not exercised
  by this drill.
- **Remote / Fleet-driven update** (ADR-0025 item 4, ADR-0053). Not implemented; UNKNOWN.
- **Hour-scale behaviour, real node counts, real certificate lifetimes.** Not measured.

## 5. Reproduction

```console
git worktree add /tmp/baft-v030 v0.3.0
(cd /tmp/baft-v030 && cargo build --locked --release)
cargo build --locked --release
bash scripts/test-upgrade-identity-cycle.sh \
  target/release/baft-tunnel \
  /tmp/baft-v030/target/release/baft-tunnel \
  /tmp/baft-v030/scripts
```

Without the last two arguments the drill runs one build against itself and prints that it is
layout-only. `KEEP_TMP=1` keeps the staged roots and per-process logs; a failing run keeps them
automatically. CI runs the three-argument form in `ubuntu-2204-baseline`.
