# Phase 0 — two-host real-server LAB

The active Phase 0 LAB uses one owner-configured Iran host and one owner-configured abroad host. Host addresses are stored only in the private GitHub Actions Environment; they are intentionally not copied into repository documentation.

## Required GitHub Environment

Create/use the private Actions Environment named `baft-tunnel-lab`.

Variables:
- `LAB_IRAN_HOST`
- `LAB_IRAN_SSH_USER`
- `LAB_IRAN_SSH_PORT`
- `LAB_ABROAD_HOST`
- `LAB_ABROAD_SSH_USER`
- `LAB_ABROAD_SSH_PORT`
- `LAB_TEST_PORTS`

Secrets:
- `LAB_SSH_PRIVATE_KEY` — dedicated LAB SSH private key.
- `LAB_SSH_KNOWN_HOSTS` — independently verified, pinned ED25519 host keys for both hosts.

Never put private keys, host-key material, or host addresses in repository files, workflow YAML, issues, or logs. Do not paste private keys into chat.

## Run the read-only preflight

1. Open **Actions → Phase 0 two-host LAB (manual, read-only preflight)**.
2. Select the `main` branch (the same workflow is present on the Phase 0 branch).
3. Select **Run workflow** and enter exactly `READ_ONLY_PREFLIGHT`.
4. Review both host reports and the Iran-to-abroad TCP port results.

The workflow is `.github/workflows/phase0-two-host-lab.yml`. It uses strict host-key verification and temporary runner credentials, removed in an `always()` cleanup step.

## Current host state — read-only inventory (2026-11-30)

The preflight answers only "can we reach the pair?". To answer "what is installed on it?" without installing anything, `lab/real-hosts/inventory-install-crl.sh` (workflow **LAB install inventory (manual, read-only)**, `.github/workflows/lab-install-inventory.yml`, confirmation token `READ_ONLY_INVENTORY`) reads unit files, service users, the names in the config directory, the CA/node certificate end dates and the CRL's `lastUpdate`/`nextUpdate`/`number` on each host. It writes nothing and never prints key material.

Run [46402920091](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46402920091) on `main` `d1fdfc480159b30ab9fac59ad7488add0d561334` (job `two-host-inventory`, success) printed:

```
LAB_INVENTORY side=iran   units=none installed=no agent_user=no conf=none ca_cert_end=absent node_cert_end=absent crl=absent crl_lastupdate=- crl_nextupdate=- crl_number=- now=2026-11-30T10:45:29Z
LAB_INVENTORY side=abroad units=none installed=no agent_user=no conf=none ca_cert_end=absent node_cert_end=absent crl=absent crl_lastupdate=- crl_nextupdate=- crl_number=- now=2026-11-30T10:45:30Z
LAB_INVENTORY_VERDICT both_hosts=reachable
```

Read it literally, and do not read more into it:

- **Reachability and identity hold.** Both hosts answered over SSH as `root` with `BatchMode` and the pinned `known_hosts`, so the pair is usable for LAB work.
- **Both hosts are bare.** There is no `baft-tunnel*.service` unit, no `baft-tunnel` or `baft-tunnel-agent` user, and no `/etc/baft-tunnel` directory, therefore no CA certificate, node certificate or CRL on either side. The hosts were reimaged or cleaned out after the earlier LAB campaigns.
- **This, and not "no such user", is why the read-only Doctor run [46400114379](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46400114379) stopped at `lab/trusted/phase1-doctor.sh:159`.** The Doctor inspects an installed pair, and there is no installed pair on these hosts today.
- **Consequences for claims.** Earlier LAB evidence that depended on installed units (U1 CRL push, U7 acceptance, soak, update/rollback) stays valid only as evidence about the hosts **as they were then**; it cannot be re-observed on the current pair without a fresh install. No CRL-expiry claim can be made now: there is no CRL, so the open CRL work is issuance and push after an install, not renewal of an existing one.
- **The next LAB step is therefore an install runbook**, not another Doctor dispatch: a pinned build (release artifact or an exact `main` SHA) installed on both hosts through the documented package path, then the inventory and the Doctor re-run to show the state the runbook is supposed to produce. That step was carried out the same day and is recorded in *Install the pair — runbook and evidence* below.

No host was modified by this inventory: the remote block only reads.

## Install the pair — runbook and evidence (2026-11-30)

The pair was installed from one pinned build, inspected, diagnosed with the read-only Doctor, and then removed again through the documented uninstall. This section is the order that produced those runs plus the exact output each one printed. It is LAB evidence for "one SHA installs on both hosts and the documented uninstall empties them again" — not a product release, a production deployment, or a throughput/latency claim.

### What one install does

Workflow **LAB install pair (manual, pinned build)** (`.github/workflows/lab-install-pair.yml`, `mode=install`, confirmation `INSTALL_PAIR`, optional `candidate_sha`) runs `lab/real-hosts/install-pair-stage.sh`:

1. Builds the candidate from the exact `candidate_sha` on a runner and records its digest.
2. Generates a throwaway LAB PKI **on the runner**: CA 365 days, entry and exit node certificates 90 days, CRL 30 days with number `0x1000`. The CA key never leaves the runner; only `node.key`, `node.crt`, `ca.crt` and `ca.crl` are copied to a host.
3. Copies the binary and the operator package (product `scripts/`, `systemd/`) to each host, verifies the binary `sha256` **on that host**, and runs the product's own installer:
   `scripts/install.sh --binary … --instance labpair --node-key … --register labpair --agent-listen 127.0.0.1:18085`
4. Puts the PKI and configuration at the documented installed layout — `/etc/baft-tunnel/pki/{node.crt,ca.crt,ca.crl}` (`root:root 0644`), `/etc/baft-tunnel/labpair.json` (`root:baft-tunnel 0640`), credential `/etc/baft-tunnel/credentials/labpair/node-key` (`root:root 0600`) — asserts those modes, and deletes the staging copy of the node key.
5. Validates with the product *before* any unit starts: `baft-tunnel config validate --config /etc/baft-tunnel/labpair.json` with `CREDENTIALS_DIRECTORY=/etc/baft-tunnel/credentials/labpair`, exactly as the unit resolves it. A bad config fails here with the parser's message instead of a silent restart loop.
6. Starts abroad (serve) first, then iran (forward), waits for the listeners, and runs the product's `baft-tunnel doctor … --network --json` against the installed instance on both sides.
7. Reads the state back with the same read-only inventory harness, then stops the pair — units stay installed and enabled — so the read-only Doctor workflow, which refuses to run beside a running installation, can run next.

Iran is the forward/entry node and abroad the serve/exit node. Ports default to tunnel `18443`, local `18090`, target `18091`, agent `18085` (loopback); `INSTALL_PAIR_*` variables override them. The instance name is `labpair`, so every unit is `baft-tunnel@labpair*` / `baft-tunnel-control-*@labpair*`.

### Evidence

| step | run | what it printed |
| --- | --- | --- |
| install from `ec4cd06f9d0bed14ca49703d2c59b5ef3a3df81e` | [46462759842](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46462759842) (`lab` job success, job 142004184921) | `INSTALL_PAIR_CANDIDATE`, `INSTALL_BINARY_VERIFIED` on both sides, `CONFIG_VALIDATED` on both sides, `LISTEN_OK`, `UNIT_OK`, `PAIR_STOPPED` on both sides |
| installed-state inventory (read-only) | [46463713166](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46463713166) (job 142006642335) | the `installed=yes` line quoted below |
| read-only Doctor, phase 1 | [46479947474](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46479947474) (job 142065528420) on `ef97e967cb272518663627261149784546c09f4a` | `DC_ACCEPTANCE=PASS`, quoted below |
| uninstall (documented path) | [46480935695](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46480935695) (`lab` job 142067881549) | `UNINSTALL_DONE` on both sides, `INSTALL_PAIR_RESULT=pass-uninstalled` |
| empty-state inventory (read-only, standalone) | [46481847206](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46481847206) (job 142071059469) | `installed=no … crl=absent` on both sides, quoted below |

Earlier Doctor dispatches against the same installed pair failed at 46464336996, 46469428519 and 46475420769; the two diagnostic fixes they produced are PR #579 (the preflight stops loading unit names; `systemctl list-units --all` reads memory without loading) and PR #580 (the Doctor's ephemeral units are named `baft-dc-lab-<instance>.service` / `baft-dc-lab-agent-<instance>.service` instead of instantiating the installed `baft-tunnel@.service` template). The passing run above is after both.

The install run confirmed one binary on both sides and a validated config before any start:

```
INSTALL_PAIR_CANDIDATE sha=ec4cd06f9d0bed14ca49703d2c59b5ef3a3df81e binary_sha256=a9f86deddde7b4ed5cdcc4ce23b3f74304998975fa96ab7f1294c089de54ddc0 instance=labpair
PKI_CA_END=Nov 30 16:32:38 2027 GMT
PKI_ENTRY_END=Feb 28 16:32:38 2027 GMT
PKI_EXIT_END=Feb 28 16:32:38 2027 GMT
PKI_CRL lastUpdate=Nov 30 16:32:38 2026 GMT nextUpdate=Dec 30 16:32:38 2026 GMT crlNumber=0x1000
INSTALL_BINARY_VERIFIED side=iran sha256=a9f86deddde7b4ed5cdcc4ce23b3f74304998975fa96ab7f1294c089de54ddc0
```

The run then walked the rest of its contract on both hosts (`CONFIG_VALIDATED`, `INSTALL_DONE`, `LISTEN_OK` on ports 18443 and 18090, `UNIT_OK`, `PAIR_STOPPED`) and reached the script's success branch, `INSTALL_PAIR_STATE=installed-stopped` / `INSTALL_PAIR_RESULT=pass`. Those labels are printed only on that branch, which the `lab` job's green conclusion confirms it took; the log above is the part quoted verbatim from the run, and the installed-state read below is what independently shows the result.

The inventory harness then read the installed state back — units present, agent user present, configuration present, real certificate and CRL dates (`46463713166`):

```
LAB_INVENTORY side=iran   units=baft-tunnel-agent@.service,baft-tunnel-control-disable@.service,…,baft-tunnel@.service installed=yes agent_user=yes conf=credentials,labpair.json,pki ca_cert_end=Nov 30 16:32:38 2027 GMT node_cert_end=Feb 28 16:32:38 2027 GMT crl=present crl_lastupdate=Nov 30 16:32:38 2026 GMT crl_nextupdate=Dec 30 16:32:38 2026 GMT crl_number=0x1000
LAB_INVENTORY side=abroad units=… same …
LAB_INVENTORY_VERDICT both_hosts=reachable
```

Both sides reported the same certificate and CRL values as the install printed, with a `nextUpdate` in the future relative to the run, so this is a read of real files rather than a cached or defaulted value. The uninstall run's own "inventory before uninstall" block ([46480935695](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46480935695), `now=2026-11-30T18:08:29Z`) printed the identical installed line on both sides, including the full unit list — `baft-tunnel-agent@.service` plus the nine `baft-tunnel-control-*@.service` templates and `baft-tunnel@.service`.

The read-only Doctor then exercised that installed pair (`46479947474`, SHA `ef97e967cb272518663627261149784546c09f4a`): every phase-1 check `PASS` on both sides (`config.parse`, `config.validate`, `node.identity`, `key.permissions`, `tls.ca`, `tls.crl`, `tls.cert`; four checks are declared not-checked by the harness), reachability `PASS` while the injected tunnel is up and `FAIL` with `rc=1` once it is stopped, and:

```
DC_ACCEPTANCE=PASS config_checks=1 reach_pass_when_up=1 reach_fail_when_down=1 read_only=1
DC_LAB_SUMMARY candidate_sha=ef97e967cb272518663627261149784546c09f4a binary_sha256=a9f86deddde7b4ed5cdcc4ce23b3f74304998975fa96ab7f1294c089de54ddc0
```

The binary digest is the one the install recorded, so the Doctor diagnosed the installed build and not a rebuild.

### Uninstall — back to the empty state

The documented reverse is `mode=uninstall` with confirmation `UNINSTALL_PAIR`: stop the units, run the product's `uninstall.sh --stop --purge-config --yes`, remove the two service accounts, then read the state with the same harness. Run [46480935695](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46480935695):

```
UNINSTALL_DONE side=iran
UNINSTALL_DONE side=abroad
--- inventory after uninstall (must show the empty state) ---
LAB_INVENTORY side=iran   units=none installed=no agent_user=no conf=none ca_cert_end=absent node_cert_end=absent crl=absent crl_lastupdate=- crl_nextupdate=- crl_number=-
LAB_INVENTORY side=abroad units=none installed=no agent_user=no conf=none ca_cert_end=absent node_cert_end=absent crl=absent crl_lastupdate=- crl_nextupdate=- crl_number=-
LAB_INVENTORY_VERDICT both_hosts=reachable
INSTALL_PAIR_STATE=empty
INSTALL_PAIR_RESULT=pass-uninstalled
```

A separate read-only inventory run ([46481847206](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46481847206)) then confirmed the same empty state without any install/uninstall code in the same job, so the result is not an artefact of the uninstall script's own bookkeeping.

### What this proves, and what it does not

- **Proved.** One pinned SHA installs on both hosts through the product's installer; the config validates with the product's own validator before start; the PKI and CRL on disk are real and unexpired; the agent user, unit files and configuration are in the documented places with the documented modes; the read-only Doctor passes phase 1 against that installed pair, including a reachability check that flips to `FAIL` when the tunnel is stopped; and the documented uninstall returns both hosts to the empty state that the initial inventory recorded.
- **Not proved.** No traffic was pushed through the pair after this install: there is no throughput, latency, soak, reconnect or update/rollback result here. The install run leaves the pair stopped on purpose, so "installed" in this document means installed and enabled, not serving. The PKI is throwaway LAB material generated on a runner; nothing here is a production certificate, and no CRL was pushed to a peer.
- **Next LAB step.** With the pair empty again, the open work is CRL issuance and push on a fresh install, then traffic-level acceptance — not another bare-host preflight.

## Re-pin host keys after an address change

`LAB_IRAN_HOST` / `LAB_ABROAD_HOST` and `LAB_SSH_KNOWN_HOSTS` are independent secrets. Changing only the addresses leaves the pinned `known_hosts` pointing at the old ones, and every real-host workflow then fails closed at the first SSH call with `No ED25519 host key is known for … and you have requested strict checking`. That is the intended behaviour; do not add `accept-new` or relax `StrictHostKeyChecking` to get past it.

Re-pin with the operator-run helper (local machine, never CI):

1. `lab/real-hosts/re-pin-host-keys.sh --iran <iran-address> --abroad <abroad-address> --expect-iran SHA256:… --expect-abroad SHA256:…`
2. Copy both fingerprints from the provider console for the independent check. A mismatch means the address now resolves to a different machine; stop and investigate.
3. Paste the produced (mode `0600`) file into the `baft-tunnel-lab` Environment secret `LAB_SSH_KNOWN_HOSTS`.
4. Re-run the read-only preflight.

The helper prints fingerprints only; the known_hosts lines are written to a private file and printed only with an explicit `--print-known-hosts`. Its contract test is `lab/real-hosts/test-re-pin-host-keys.sh` (real `ssh-keygen` key material, `ssh-keyscan` mocked, no network).

## Safety and evidence limits

The preflight reads OS/kernel/architecture/tool availability and performs TCP connection probes from Iran to abroad on configured ports. It does not install software, write persistent remote files, alter firewall/routing, restart services, or reboot either host.

The original real-host preflight is recorded in [GitHub Actions run 42221903167](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42221903167). Both hosts reported Ubuntu 22.04.x and the expected baseline tools. Probes on ports 443, 8443, 2053 and 18300 reported host-reachable/no-listener. This proves only read-only SSH inspection and observed TCP reachability at that time; it does not prove a tunnel listener or application traffic.

The later Phase 1 Direct/Reverse tunnel test is separate evidence and is recorded in the HQ board and PR #3. Do not describe a read-only preflight as tunnel E2E.

No firewall, route, sysctl, systemd service, persistent file or reboot operation is authorized by this workflow.
