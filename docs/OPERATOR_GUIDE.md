# Operator Guide

> **Current operator path (2026-11-11):** The signed RC.7 Direct workflow passed trusted two-host U7 acceptance in [run 43063199428](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/43063199428). For the supported end-user sequence, start with the [English quick start](quickstart.en.md) or [Persian quick start](quickstart.fa.md). This guide is the detailed reference for offline PKI, CRL operations, credentials, backup/update and recovery. Historical/developer-only sections are explicitly identified below; do not combine them with the installed Agent/menu workflow.

## U7-verified operating boundary

- Baseline: Ubuntu 22.04 / systemd 249, signed prerelease RC.7, x86_64.
- Accepted path: `tcp-tls` + Direct; serve on the reachable node, forward on the connecting node.
- Both hosts completed install, guided setup, Apply start, 64 KiB/2 MiB hash checks, diagnostics/status/traffic/audit, RC.5→RC.7 update, a 3600-second soak (264 rounds, zero failed probes, no restarts), process recovery, backup/restore, guarded update/rollback, certificate revocation refusal, uninstall and cleanup.
- `ready` remains Unknown by design. Ordinary product Diagnostics keeps `integrity` Unknown; LAB hash checks are separate evidence.
- U7 did not accept Reverse, Noise, BAFT, Stable or production deployment. The product does not modify firewall rules. A six-line unrelated address-set drift on the abroad LAB host remains open as S10.

## Interactive menu (Persian / English)

`sudo scripts/install.sh` with no arguments on a terminal, or `sudo baft-tunnel menu` after an
install, opens a menu with the BAFT-TUNNEL banner. Up/Down (or j/k) move, Enter selects, Esc (or
q) goes back, 1-9 jump. It offers: install/upgrade, register an instance with the agent, pair the
nodes (`setup init` / `setup join`, asking role, node names, ports and the peer IP, and comparing
the checksum you were read out of band; Persian digits, spaces and upper case are accepted),
configuration plan/validate/apply, tunnel start/stop/restart (`systemctl enable|disable --now`,
`restart`), status/logs/support bundle/CRL freshness, CRL renewal (tcp-tls), backup/restore,
update/rollback and uninstall. It only wraps those commands, shows each one before it runs and
prints the next step afterwards. `--lang fa|en`, `--plain` (numbered, automatic without a
terminal), `--dry-run` (print commands only) and `--destdir ROOT` (staging) are accepted. All
non-interactive flags of the scripts keep working unchanged. Installed copy:
`/usr/local/lib/baft-tunnel/scripts/menu.sh` (removed by uninstall, restored by rollback).
Test: `scripts/test-menu.sh BINARY` (run unprivileged).

> **Engine limitation:** the current menu's standalone **Pair the two nodes** action hardcodes `noise-tcp` (Experimental Direct). Do not use that shortcut for the supported `tcp-tls` path. For `tcp-tls` use the panel-managed Wizard and PKI flow below / in the quick starts. The menu remains the supported wrapper for install, lifecycle, status, backup, update, CRL and uninstall operations.

## Panel-managed tcp-tls enrollment (current D2 path)

This is the current installed-service path for the supported pre-release `tcp-tls` engine. It was accepted in the trusted two-host repeat [LAB run 42996224181](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42996224181) on the signed RC.7 candidate. The CA remains offline; the Agent never receives the node private key.

1. Install the signed package and register the local Agent on each host: `sudo scripts/install.sh --binary ./baft-tunnel --register NAME`. Open the local panel through SSH; never expose its loopback port publicly.
2. In the panel Wizard/PKI flow, enter the node's own DNS/IP certificate identity separately from the peer's certificate name. Generate or retrieve the CSR. The private key is generated on the node and remains there; only the public CSR is returned.
3. On the offline CA machine, issue the certificate using `scripts/pki/baft-pki.sh issue-node` with the exact node ID, CSR and requested DNS/IP SAN. The panel displays the corresponding command. Never move the CA key, database or passphrase to a node.
4. Return only the leaf certificate, CA certificate and current CRL to that node. Upload the three public files through the panel. The fixed root helper validates the PEM types, key match, chain, CRL signature/freshness/revocation, client/server EKUs, exact node URI SAN and exact DNS/IP SAN.
5. The node private key remains at the fixed `/etc/baft-tunnel/node.key` path (service-owned, mode 0600). Public credential sets are stored immutably under `/etc/baft-tunnel/pki/sets/<digest>/`; `/etc/baft-tunnel/pki/current` is switched atomically only after full validation. The Agent cannot read the private key.
6. Upload does not restart the tunnel service. Wait for the successful install receipt; then use the Wizard to complete Init/Join on both nodes, exchange only public bundles and compare checksums out of band. Review the plan before explicit Apply/Start.

The manual CA issuance step is offline; this is not online enrollment. Uploading a certificate set does not itself start or restart a service. A failed validation leaves the previously active credential set unchanged.


> **Legacy manual flat-file workflow.** The following section is retained for developer/standalone CLI use. For an installed Agent-managed tcp-tls node, use the versioned panel enrollment procedure above; do not combine the legacy flat-file copy/chown steps with it.

## Legacy manual offline certificate bootstrap (standalone CLI)

This is a manual offline-CA workflow for the current TCP/TLS transport. It is not online enrollment and is not yet a production control plane.

1. On a dedicated offline administration machine, initialize the encrypted CA:
   `bash scripts/pki/baft-pki.sh init-ca ./offline-ca`
   OpenSSL prompts for the CA key passphrase. Keep the whole CA directory offline and back it up securely.
2. On each endpoint, generate its private key and CSR locally:
   `bash scripts/pki/baft-pki.sh new-node iran ./node-iran`
   Use the actual enrolled node ID. Keep `node.key` on that endpoint; transfer only `node.csr` to the offline CA.
3. On the offline CA, issue a node certificate with the endpoint's DNS name or IP address:
   `bash scripts/pki/baft-pki.sh issue-node ./offline-ca iran ./node-iran/node.csr ./issued-iran tunnel.iran.example.test 90`
   Repeat with the other node ID, CSR, and its own server name. The certificate contains both the exact `urn:baft-tunnel:node:<node-id>` URI SAN and the DNS/IP SAN required by `--server-name`. The CA does not copy CSR-requested extensions.
4. Return only `node.crt`, `ca.crt`, and `ca.crl` to the corresponding endpoint. Its private key remains where it was generated.
5. Verify the bundle before configuring the tunnel:
   `bash scripts/pki/baft-pki.sh verify-node ./offline-ca ./issued-iran/ca.crl ./issued-iran/node.crt iran tunnel.iran.example.test`
6. Install the service runtime's private-key copy with least privilege. The generated key remains mode `0600`; do not relax its permissions in the enrollment workspace. For a systemd installation, place the runtime copy under the root-owned, service-group-readable PKI directory:
   ```sh
      install -d -o root -g baft-tunnel -m 0750 /etc/baft-tunnel/pki
   install -o root -g baft-tunnel -m 0640 ./node-iran/node.key /etc/baft-tunnel/pki/node.key
   install -o root -g root -m 0644 ./issued-iran/node.crt /etc/baft-tunnel/pki/node.crt
   install -o root -g root -m 0644 ./issued-iran/ca.crt /etc/baft-tunnel/pki/ca.crt
   install -o root -g root -m 0644 ./issued-iran/ca.crl /etc/baft-tunnel/pki/ca.crl
   ```
   Configure the endpoint to use these installed paths. The private key is readable only by root and the dedicated `baft-tunnel` service group; never copy the offline CA key to the host.
7. Configure both endpoints with the same trusted CA, current CRL, expected peer node identity, tunnel ID, direction, and out-of-band leaf SHA-256 pin. The `--server-name` value must match the peer certificate's DNS/IP SAN.
8. To revoke a node, on the offline CA run:
   `bash scripts/pki/baft-pki.sh revoke-node ./offline-ca ./issued-iran/node.crt ./revoked`
   Deliver the new `ca.crl` to both peers and restart both endpoint processes. Verify that revoked peers are rejected before restoring traffic.

The CA key is encrypted and must never be copied to endpoints. Node private keys are currently unencrypted PEM files. The enrollment-generated key is mode `0600`; the separately installed systemd runtime copy is root-owned, group `baft-tunnel`, mode `0640`, with its parent directory root:`baft-tunnel` mode `0750`. This is a least-privilege filesystem arrangement, not encrypted-at-rest key storage. Encrypted node-key storage, OS keystore/HSM integration, online enrollment, automated CRL distribution, rotation, and safe overlapping pin rollover remain open acceptance work.

Run the isolated PKI regression suite with `bash scripts/pki/test.sh`. It creates and removes a temporary test CA; it does not touch the offline CA or LAB hosts.


## Baseline node-key credential delivery (Ubuntu 22.04 / systemd 249+)

Ubuntu 22.04 with systemd 249 is the default supported baseline. Use standard systemd service credentials for this baseline; do not upgrade the OS or systemd to use BAFT-TUNNEL.

1. Create a root-only source directory and install the node key there:
   ```sh
   install -d -o root -g root -m 0700 /etc/baft-tunnel/credentials/INSTANCE
   install -o root -g root -m 0600 ./node.key /etc/baft-tunnel/credentials/INSTANCE/node-key
   ```
2. Create `/etc/systemd/system/baft-tunnel@INSTANCE.service.d/credentials.conf`:
   ```ini
   [Service]
   LoadCredential=node-key:/etc/baft-tunnel/credentials/INSTANCE/node-key
   ```
3. In the instance JSON, remove `key` and set `key_credential` to `node-key`. Never set both fields.
4. Run `systemctl daemon-reload`, then start only the explicitly selected instance. `apply` validates the config and resolves the credential inside the service context (systemd 249 hides `/run/credentials` from `ExecStartPre`, so the unit has no pre-start validation); manual validation outside that context is expected to fail closed.
5. Verify service health and that the source remains root:root 0600 under a root:root 0700 directory. Do not copy the staged credential out of `CREDENTIALS_DIRECTORY` or log its contents.

This baseline uses plaintext source material protected by root-only filesystem permissions. It is **not encrypted at rest**. Full-disk encryption and host access controls are still recommended. Root compromise or offline disk access without disk encryption can expose the source key. The service receives a scoped credential, but the Rustls process still holds key material in memory.

Automated alternative to steps 1-2: `sudo scripts/install.sh --instance INSTANCE --node-key ./node.key` creates the directory, key file and drop-in with the exact ownership and modes above (it refuses symlinks, replaces a different existing key only with `--replace-credential`, and keeps the previous key in a root-only backup). `scripts/uninstall.sh` keeps credentials and configuration unless `--purge-config --yes` is given.

## Optional encrypted credential delivery (systemd 250+)

On hosts that independently support systemd 250+ and `systemd-creds`, operators may explicitly select `LoadCredentialEncrypted=` as an enhanced option. Follow the encrypted provisioning procedure below. Confirm the actual systemd version and `systemd-creds encrypt` capability; distribution labels alone are not sufficient. If encrypted mode is selected and unavailable, startup must fail closed. Never silently fall back to standard credentials or a filesystem key.

## Encrypted node-key delivery (systemd 250+; opt-in)

The application supports a key_credential JSON source. This mode must be paired with systemd encrypted credential delivery; it is not enabled by the shared unit by default.

1. Confirm the host actually supports the feature: systemd --version must report 250 or newer, and systemd-creds --help must expose encrypt. Ubuntu 22.04 / systemd 249 LAB hosts do not qualify.
2. As root, create a protected credential store and encrypt the node key using systemd's automatic TPM2/host key selection (never null-key mode):
      install -d -o root -g root -m 0700 /etc/credstore.encrypted/baft-tunnel
      systemd-creds encrypt --name=node-key --with-key=auto ./node.key /etc/credstore.encrypted/baft-tunnel/INSTANCE-node-key
      chown root:root /etc/credstore.encrypted/baft-tunnel/INSTANCE-node-key
      chmod 0600 /etc/credstore.encrypted/baft-tunnel/INSTANCE-node-key
   Replace INSTANCE with the exact systemd instance name. Auto mode prefers TPM2 when available and follows systemd's documented host-key fallback; never use --with-key=null.
3. Create /etc/systemd/system/baft-tunnel@INSTANCE.service.d/credentials.conf with:
      [Service]
      LoadCredentialEncrypted=node-key:/etc/credstore.encrypted/baft-tunnel/INSTANCE-node-key
4. In the instance JSON, remove key and set key_credential to node-key; see examples/forward-systemd-credential.json. Never set both fields.
5. Run systemctl daemon-reload, then start only the explicitly selected instance. Its `apply` validation runs in the service context where systemd supplies CREDENTIALS_DIRECTORY; manual validation outside that context is expected to fail closed.
6. Confirm the unit's credential is loaded and the tunnel starts. Do not copy decrypted credentials out of the service credential directory or log their contents.

If encrypted delivery is selected but the host, encrypted credential file, credential ID, or service-manager delivery is unavailable, startup must fail. Do not fall back to a plaintext key path or LoadCredential=. Systemd's selected host and/or TPM2 key binds the credential to the host OS and/or TPM device; this is not a claim of TPM non-exportable signing. The Rustls TLS stack still consumes the decrypted key in process memory. The Ubuntu 22.04 baseline uses standard LoadCredential=; the optional encrypted mode is not required for baseline support.

## Remaining operator work and limits

The accepted U7 run now proves the installed Agent/service lifecycle, Apply start, diagnostics, backup/restore, guarded update/rollback, revocation refusal, uninstall and cleanup on the two shared Ubuntu 22.04 LAB hosts. This does not complete Stable readiness. Still open: full CA/pin rollover on real hosts, firewall-drift attribution (S10), formal accessibility and physical-phone validation, bounded hardening, and the independent pre-stable review (S5; paused by the owner on 2026-11-11, re-authorized on 2026-11-24). No soak longer than 3600 seconds is planned.


## Controlled service shutdown

The `serve` and `forward` runtime handles SIGTERM (systemd stop) and Ctrl-C. It stops accepting new peer/local connections, signals the active Yamux session to close with GOAWAY, and waits for session cleanup up to the configured 20-second shutdown deadline. If the deadline expires, remaining session tasks are aborted so systemd is not left waiting indefinitely. Active forwarded TCP streams are closed with their Yamux session; they are not migrated or transparently resumed. Clients may reconnect and establish new streams after the service starts again.

For systemd, use `systemctl stop baft-tunnel@INSTANCE`; the unit's `TimeoutStopSec=20s` bounds the same shutdown window. Do not use SIGKILL for routine stops.

## Guarded offline CRL update (ADR-0015)

CRLs are still issued only on the offline CA. Transfer only the signed `ca.crl` to both nodes through the approved operator channel. Do not copy the CA key, CA database, or passphrase.

1. On each node, validate the candidate without changing files or services:
   `bash scripts/pki/apply-crl.sh check /etc/baft-tunnel/pki/ca.crt /etc/baft-tunnel/pki/ca.crl ./candidate/ca.crl`
2. Confirm both nodes report the same candidate CRL number and SHA-256 fingerprint. The check rejects malformed PEM/trailing data, invalid signature or issuer, missing CRL Number, equal/lower CRL Number, and expired/not-yet-valid candidates.
3. As root, activate one already-running instance at a time:
   `bash scripts/pki/apply-crl.sh apply /etc/baft-tunnel/pki/ca.crt /etc/baft-tunnel/pki/ca.crl ./candidate/ca.crl iran`
   The helper serializes local updates with a per-CRL lock, revalidates the staged bytes, keeps a root-only rollback copy, atomically replaces the live CRL, restarts the selected instance, and checks that it is active. It refuses to start or enable a stopped instance. If restart/active verification fails, it restores the previous CRL and attempts recovery.
4. If any activation fails, stop the rollout. Restore the prior CRL on every node already updated and verify recovery. A rollback restores the old trust state and may re-admit a revoked certificate; it is an explicit availability recovery, not a security-neutral operation.
5. After both nodes activate, verify rejection of the revoked identity and reconnection of the intended peer. There is no distributed transaction; interruption during the rollout is expected. The helper never contacts the other node or distributes files.

The `apply-crl.sh` helper performs guarded activation on one node. The separate `push-crl.sh` wrapper distributes an offline-signed CRL over strict SSH and invokes node-side validation/activation; it was accepted on real two-host LAB in [run 42656507521](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42656507521). CA bundle/per-CA CRL and dual-pin rollover primitives are implemented and unit/mock tested, but the complete CA+pin rollover sequence has not been run end-to-end on real LAB hosts. Run `bash scripts/pki/test-apply-crl.sh` for isolated temporary-CA validation; on disposable systemd 250+ use `bash scripts/pki/test-crl-activation-systemd.sh` for transient-service activation/rollback. These tests do not touch a live CA or production service.

## CA rollover naming (ADR-0017 B1)

During a CA rollover the trust bundle holds the old and the new CA, each with its own CRL. CRLs are matched to their CA by subject name, so create the replacement CA with a different name: `bash scripts/pki/baft-pki.sh init-ca ./offline-ca-2 "BAFT-TUNNEL Private CA 2026-11"`. A node also accepts up to two comma-separated `peer_fingerprint` pins while certificates are replaced. If a CRL for one CA in the bundle is missing or expired, certificates from that CA are rejected (fail closed).

## CRL freshness report (ADR-0017 A1)

`bash scripts/pki/crl-status.sh /etc/baft-tunnel/ca.crl [WARN_HOURS]` prints one line per CRL in the file (issuer, CRL number, nextUpdate, hours remaining) and exits 1 if any CRL is under WARN_HOURS (default 72) or expired. It only reports; it never fetches or changes anything. Re-issue CRLs weekly with a validity of at least 14 days, push them to each node, and run this check from cron or a systemd timer you own.

## Weekly CRL renewal

Peers refuse every connection once the CRL has expired (both TLS roles fail closed). CAs created by `init-ca` issue CRLs valid for 30 days; CAs created before this change issued 7-day CRLs, and `renew-crl` fixes that without touching the CA configuration.

1. Offline, on the CA host: `bash scripts/pki/baft-pki.sh renew-crl ./offline-ca ./crl-$(date +%F) [DAYS]` (default 30, allowed 2–90). It signs a new CRL from the CA database, so every earlier revocation stays listed and the CRL number increases. It writes `ca.crl` and `ca.crt` to an empty output directory and never copies the CA key.
2. `bash scripts/pki/crl-status.sh ./crl-$(date +%F)/ca.crl` must print `OK`.
3. Distribute with `push-crl.sh` (next section), or with `apply-crl.sh apply` on each node. Activation restarts the instance, so active connections drop once.
4. The agent reports the CRL state in `GET /v1/security` (`crl_state`: `ok`, `renew_soon` under 7 days, `renew_now` under 72 hours, `expired`, `unknown`) and as a `crl` entry in `GET /v1/status` `warnings`; the panel shows a warning from 7 days. `baft-tunnel config validate` prints a warning from 7 days. When the CRL file cannot be loaded at all — unparseable, a list without `nextUpdate`, or a bundle with two lists from one issuer — the carriers refuse every new connection, and the state is `unknown` **with the cause**: `GET /v1/security` adds `crl_error` (the loader's reason) and `crl_next` (the fitting remedy), the `crl` warning is an `error` naming both, and `baft-tunnel security` prints them. The panel renders those same strings: its warnings list shows the agent's `error` entry (with its reason and next action), and the Servers card's CRL row carries a refused pill with `crl_error` and `crl_next` instead of a lifetime it does not have. For the duplicate-issuer shape the remedy is to replace the file with one list per issuer, not to renew it — renewing reproduces the same bundle. The exact meaning, shape and permitted values of `crl_error`, `crl_next` and the warning severities — and the panel mapping they must render through — are published in [CRL_FAILURE_OPERATOR_CONTRACT.md](CRL_FAILURE_OPERATOR_CONTRACT.md) (machine-readable: `contracts/crl_failure_surface.json`), which the agent compiles in and the tests enforce. See also [P1_CRL_OPERATOR_SURFACE.md](P1_CRL_OPERATOR_SURFACE.md) and [P1_CRL_PANEL_RENDER.md](P1_CRL_PANEL_RENDER.md).

## Activating a CRL bundle during CA rollover (ADR-0017 B1)

`apply-crl.sh` accepts a bundle of 1–4 CA certificates as `CA_CERT` and a bundle with one CRL per CA as the CRL files. The candidate must contain a CRL for every configured CA, each signed by that CA, each with a CRL number greater than the installed CRL of the same issuer, and none expired; a CRL from an unconfigured CA, a duplicate issuer, or a CA bundle with two identical subjects is rejected. A CA that has no installed CRL yet (the new CA) is allowed. Removing the old CA is a separate, explicit step: pass the CA bundle without it and a candidate without its CRL.

The runtime enforces the same rule the helper does: a CRL file with **one list per issuer** is loaded, and a file with **two lists from the same issuer** is refused at load (the endpoint's TLS verifier keeps one list per issuer, so the other would be silently dropped — a bundle of [unrevoked, revoked] would look applied while the revocation was ignored). `push-crl.sh` and `apply-crl.sh` already reject that shape, so the supported path never produces it; a hand-assembled file that does will make new handshakes fail closed until it is replaced with one list per issuer. See [P1_CRL_ENFORCEMENT_TRUTH.md](P1_CRL_ENFORCEMENT_TRUTH.md).

## Pushing a CRL to nodes (ADR-0017 A1)

`bash scripts/pki/push-crl.sh --crl ./ca.crl --host root@NODE1 --host root@NODE2:2222 --remote-ca /etc/baft-tunnel/ca.crt --remote-crl /etc/baft-tunnel/ca.crl --instance NAME [--sudo] [--known-hosts FILE] [--key FILE]` copies the offline-signed CRL (or CRL bundle) to a private staging directory on each node and runs that node's `apply-crl.sh apply`, so signature, CRL number, expiry and rollback are all decided on the node. Nodes are handled one at a time and the run stops at the first failure; the failed node is rolled back by `apply-crl.sh`, nodes already activated stay activated. SSH uses `BatchMode` and `StrictHostKeyChecking=yes`. The helper refuses a CRL with under 72 hours left (`crl-status.sh`). `--dry-run` prints the plan and contacts nothing. Nodes never fetch CRLs and the CA key never leaves the offline CA. Test: `bash scripts/pki/test-push-crl.sh` (mock SSH/SCP). Real two-host evidence: LAB run [42656507521](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/42656507521) on `main` `8be7437` (Direct ops stage, `crl_push=1`): `renew-crl` 30 days, `push-crl.sh` to both installed nodes (CRL number 0x1002→0x1003, tunnel back in 2 s with 2 MiB integrity), a 2-day CRL and a replayed CRL refused, agent `crl_state=ok` on both nodes, cleanup and uninstall passed.

## CA / pin rollover sequence (ADR-0017 B1)

1. Offline: create the new CA with a different name (`init-ca`), issue its CRL.
2. Per node, one at a time: push the CA bundle (old + new) and the bundle CRL (old CRL + new CRL) with `push-crl.sh`; verify the tunnel still works.
3. Offline: issue new node certificates from the new CA; install them; set `peer_fingerprint` to `OLD_PIN,NEW_PIN` on the peer (maximum two pins).
4. Verify handshakes with the new certificates in both directions.
5. After your stated deadline: set a single new pin, then remove the old CA and its CRL (separate explicit step). Each step can be reverted by restoring the previous files and pins.
6. If the old CA key may be compromised, do NOT use the overlap: replace everything at once (flag day) and check pins out of band.

Status: the CA bundle, per-CA CRLs, dual pins, bundle activation and the push helper are implemented and unit/mock tested; the full sequence has not yet been run on the real LAB hosts.

> **Historical/developer workflow — not the supported installed-service quick start.** It describes the earlier manual setup/init/join/apply flow and should not be combined with the registered Agent/menu path above.

## Guided setup (P3-001) — historical manual flow

Two hosts, no hand-written JSON. On each host, the commands are `setup init` and `setup join`; a third, `setup plan`, previews without writing anything.

1. `baft-tunnel setup plan --engine noise-tcp --role forward --direction direct --node-id iran --peer-id abroad --tunnel-id demo --service-port 8080 --peer-host PEER_IP` shows the configuration and files. Nothing is written.
2. `setup init` (same arguments) on both hosts. The serving host uses `--role serve` and no `--peer-host`. With `noise-tcp` it creates the node key (mode 0600, never overwritten, never exported). With `tcp-tls` it expects the `baft-pki.sh` output already in `--dir` (`node.key`, `node.crt`, `ca.crt`, `ca.crl`), checks that key, certificate, CA and CRL fit together, that the certificate belongs to this node, that `node.key` is private and that the CRL has at least 24 hours left. It then writes a public bundle (`bundle.json`) and prints a checksum.
3. Copy each bundle to the other host and compare the printed checksums over a channel you trust (for example read them aloud or send them in another messenger).
4. `setup join --bundle PEER_BUNDLE --checksum CHECKSUM_FROM_PEER` on each host verifies the bundle (checksum, engine, direction, tunnel id, ports, identities, opposite roles) and writes `config.json`. Existing files are never overwritten.
5. Review with `baft-tunnel config plan --config /etc/baft-tunnel/config.json`, then start the service as usual.

The bundle holds only public material (Noise public key or certificate pin, ids, ports, and for `tcp-tls` serving nodes the certificate name). It never contains a private key.


## Installed agent service and tunnel lifecycle (U2, U3)
One step per host, as root: `sudo scripts/install.sh --binary ./baft-tunnel --register NAME` installs the binary, the tunnel template, the agent service `baft-tunnel-agent@NAME` (its own user `baft-tunnel-agent`, loopback `127.0.0.1:18080`; change with `--agent-listen 127.0.0.1:PORT`), the API token `/var/lib/baft-tunnel-agent/token` and the control helper. Then `sudo baft-tunnel setup init ... --instance NAME` and `sudo baft-tunnel setup join ...`: run as root they hand `node.noise`/`node.key` to `baft-tunnel:baft-tunnel` (mode 0600) and make `NAME.json`, the pairing state and the public PKI files group `baft-tunnel` readable, so no `chown`/`chgrp` is needed. The agent starts by itself as soon as `NAME.json` exists, and after every reboot. Open the panel (`ssh -L 18080:127.0.0.1:18080 HOST`, token: `sudo cat /var/lib/baft-tunnel-agent/token`), Tunnels: **Start** starts the tunnel and enables it at boot, **Stop** stops it and disables it at boot, **Restart** restarts it; each asks for confirmation, is verified and leaves a receipt (never "ready"). **Run diagnostics** shows each tier and one next action. `scripts/uninstall.sh --stop` also removes the agent units. The manual `setpriv` commands below remain for development.

> **Historical/developer note.** The following manually launched Agent example predates the registered per-instance Agent service. For current operation, use the installed Agent and menu described above.

## Local status API (read-only, P3-002 A1) — historical manual flow
```
install -d -o baft-tunnel -g baft-tunnel -m 0700 /var/lib/baft-tunnel/agent
AS="setpriv --reuid=baft-tunnel --regid=baft-tunnel --init-groups"
$AS baft-tunnel agent-token --out /var/lib/baft-tunnel/agent/token
$AS baft-tunnel agent --config /etc/baft-tunnel/NAME.json --token-file /var/lib/baft-tunnel/agent/token
curl -H "Authorization: Bearer $(cat /var/lib/baft-tunnel/agent/token)" http://127.0.0.1:18080/v1/status
```
The agent runs as the unprivileged `baft-tunnel` user and refuses to start as root unless `--allow-root` is given (not recommended: Apply would then create files as root). The tunnel unit cannot read `/var/lib/baft-tunnel`, so a compromised tunnel process cannot read the agent token. Requests whose `Host` is not `127.0.0.1`, `localhost` or `[::1]` (any port) are refused (DNS-rebinding defence). See `docs/SECURITY_ASSESSMENT.md`.

Loopback only; the output is the redacted support report plus `listener_accepting`. The agent does not start or change a tunnel.

Desired state (A2): add `--state-dir /var/lib/baft-tunnel/agent` (must exist). `PUT /v1/desired` with a JSON config validates it and stores `desired.json`; every attempt is logged in `audit.log` (hash and result only). The agent never applies it: review it, then run `baft-tunnel apply --config ... --confirm`.

Operations diagnostics checks TCP reachability, secure channel, identity, authorization, session and data path as separate tiers. The explicit Test tunnel action runs a protocol-v2 64 KiB integrity probe through the active authenticated session; a pass is fresh for 60 seconds only, and Apply ready remains Unknown.

Automation only: `BAFT_PKI_PASSFILE=/path/to/file` makes `baft-pki.sh` read the CA passphrase from a file instead of prompting (used by the LAB stage with an ephemeral CA). Operators should leave it unset.

> **Historical implementation note.** The panel now exposes the installed tunnel lifecycle and diagnostics; follow the current quick starts rather than this earlier description.

## Local panel and wizard (P4-001) — historical note
Start the agent as above and open `http://127.0.0.1:18080/` (from another machine use an SSH tunnel: `ssh -L 18080:127.0.0.1:18080 host`). Paste the token from the token file. The panel shows status and the stored desired state; the wizard (engine, direct/reverse, role, one service port) prints the exact `setup init`, `setup join` and `apply` commands for that host. The panel never creates keys or starts a tunnel itself.

## Datagram plane status (UDP, opt-in; Preview)
When a tunnel's config carries a `udp` block, the running unit publishes its own status to
`/run/baft-tunnel/<instance>/udp.json`, and both the local agent and the panel read it. Nothing else is
needed: the file is written every 5 seconds and once on shutdown, and it is ignored when its `pid` no
longer belongs to the running process.

Read it from the API (token required) or the panel's Overview card:

```bash
curl -s -H "Authorization: Bearer $(cat /var/lib/baft-tunnel/agent/token)" \
  http://127.0.0.1:18080/v1/status | jq .udp
```

`state` is `listening` (bound, no authorized session yet), `serving` (at least one session), `starting`
or `stopped`. `received`, `forwarded` and `replied` are datagrams, not bytes, and `dropped_*` keeps each
reason separate (`dropped_oversize` means a datagram above this build's 1181-byte payload ceiling,
`dropped_no_session` means it arrived before a session was up). `age_s` is how old the published sample is;
a sample older than three publish intervals is not treated as current — the object reads `state: unknown`
with a `reason` and its counters are withheld, so a frozen file cannot pass for a plane that is running.
`not_applicable` names the counters this node's `mode` cannot move at all — `dropped_no_session` on a
`serve` node, `dropped_rate` on a `forward` node — so a `0` there means "not possible here", not "did not
happen"; a mode this build does not recognise lists nothing rather than guessing.

`publisher` describes the writer, not the plane: `running` while the task rewrites the file, `stopped`
after a clean shutdown, and `dead` if it ended unexpectedly. `failed_writes_total` counts writes that did
not happen — the journal names the first failure and reminds about once a minute — and the next sample
that does get written reports the gap. A `dead` publisher is reported as `state: unknown` at once, and a
sample whose `age_s` keeps growing is equally stale whatever it last said: neither is evidence of what
the plane is doing now.

Every **serve** session also prints one line to the unit's stderr when it ends
(`journalctl -u baft-tunnel@NAME`; the numbers below are an example, not a measurement):

```
UDP_CARRIER_SESSION session=3 received=212 forwarded=205 replied=198 dropped_rate=0 dropped_malformed=0 dropped_oversize=2 refused_flows=1
```

The numbers are that session's own deltas, not the plane's totals, so the file and the line answer
different questions. The line carries `dropped_oversize` because an oversized reply is discarded inside
that session's own reply loop; it deliberately does **not** carry `dropped_no_session`, because a serving
plane cannot move that counter (`not_applicable`) and a zero there would say nothing. A **forward** node
prints no per-session line at all — it has no session log loop — so on a forwarding node every counter is
read from `udp.json` only.

Three honest readings, and no fourth: `state: not-configured` means this node's config has no `udp` block
(a file left by an earlier config is ignored); `state: unknown` means the plane is configured but published
nothing — the unit is stopped, older, or built without the plane — or its last sample is older than three
publish intervals because the publisher stopped; and the published state itself. The file
holds no addresses, payload, identities or error text, and the counters say nothing about throughput or
loss on the internet path.

## Upgrade and rollback
1. Stop the instance: `systemctl stop baft-tunnel@NAME`. Config and credentials are not touched by an upgrade.
2. `scripts/install.sh --binary ./baft-tunnel` and note the printed `Backup:` directory.
3. `systemctl daemon-reload && systemctl restart baft-tunnel@NAME`; check `systemctl is-active baft-tunnel@NAME` and the status API/panel.
4. To roll back: `scripts/rollback.sh BACKUP_DIR`, then restart the instance. Rollback restores the previous binary and unit only; it does not start or restart anything itself.
The CI job `ubuntu-2204-baseline` runs exactly this sequence from the previous pre-release on Ubuntu 22.04 / systemd 249.

> **Superseded manual ownership instructions.** The current registered Agent and root-helper workflow owns the installed-service setup. Do not run the manual chown/chgrp sequence below as an additional step; use the current menu/quick-start path.

## Guided setup as an installed service (`--instance`) — superseded
`setup init ... --instance NAME` writes `NAME.json` (the file `baft-tunnel@NAME` reads) instead of `config.json`. With the default `--dir /etc/baft-tunnel` the sequence per host is: `scripts/install.sh --binary ./baft-tunnel`, `baft-tunnel setup init ... --instance NAME`, `baft-tunnel setup join ...`, `chown baft-tunnel:baft-tunnel /etc/baft-tunnel/node.noise` (or `node.key` for tcp-tls), `chgrp baft-tunnel /etc/baft-tunnel/NAME.json` (setup writes it root:root 0640 and the unit reads it as `baft-tunnel`), then start: `systemctl enable --now baft-tunnel@NAME`, or Apply `start` through the local agent after `scripts/install-agent-control.sh --instance NAME`. `scripts/uninstall.sh` also removes the control helper units, its tmpfiles entry and `/run/baft-tunnel/control`. The key stays mode 0600 and is owned by the service user; the wizard prints these commands when an instance name is given. This path uses a key file, not `LoadCredential=`; credential delivery for setup-generated keys is a later step.
