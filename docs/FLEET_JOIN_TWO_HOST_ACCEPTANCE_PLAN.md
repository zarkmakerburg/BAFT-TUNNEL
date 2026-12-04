# Fleet Join — two-host LAB acceptance plan (#445)

Status: **prepared, not executed.** No host was contacted, provisioned, modified or rebooted while
writing this plan. The run needs the owner's explicit authorization for one window on the two
registered LAB VMs (Hub in Iran, Member abroad).

This plan covers the stack in [PR #445](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/445):
Fleet CA initialization, Hub identity provisioning with a Join listener, the one-time Join offer,
pinned-leaf TLS 1.3 Join, operator fingerprint confirmation, CSR signing through the root helper,
bundle and Member-config publication, Agent restart, the first accepted mTLS report, and the
resulting `Enrolled`/Live state. It does not cover SSH enrollment (ADR-0051 Path B), remote update,
multi-hub or multi-node scaling, throughput, or an independent security review.

Every claim from the run is labelled:

| label | meaning |
| --- | --- |
| `LAB` | observed on the two hosts, inside this authorized window |
| `CI` | the exact-SHA workflow result |
| `local` | a runner-side test or harness |

A pass at one level is never reported as evidence at another. CI success is not real-host
validation, and a `LAB` gate that is not observed stays `UNKNOWN` — including the product's
`ready` state, which this run does not change.

## 0. Candidate and preconditions (gate 0)

1. **Pin the SHA.** The candidate is the `#445` head SHA at the moment of authorization. Record it
   in the run note. Do not build from a branch name on a host.
2. **One build for both hosts.** Build once on the runner from that SHA, record
   `sha256` of the binary, copy that exact file to both hosts and verify the digest **on each
   host**. A digest mismatch stops the run: a two-version pair is not acceptance evidence.
3. **Exact-head CI green** on the pinned SHA before the window opens, including the `panel-react`
   job (`check:dist`), which proves the committed `panel-react/dist` matches source.
4. **Hosts.** Use only the existing pair from the private environment
   (`baft-tunnel-fleet-lab-20261121`); addresses and keys stay in that environment. Confirm from
   the last read-only inventory that both are bare (`installed=no`, no `/etc/baft-tunnel`). A bare
   Host has no `/etc/baft-tunnel`, and step 1.1 refuses without it (rehearsed locally against this
   SHA: `Error: the /etc/baft-tunnel directory must already exist: No such file or directory`), so
   the run creates that directory first — root-owned, `0755`, not group/world-writable — and
   announces that write like every other one. `fleet ca init` and the §2.3 fingerprint both shell
   out to `/usr/bin/openssl`, so confirm `openssl` is installed on both hosts in the same
   inventory.
5. **Clock.** Record `date -u` on both hosts. Skew beyond ~60 s makes the 15-minute offer TTL and
   the certificate validity checks lie; fix it before the window, not during it.
6. **Units.** The installer ships `baft-tunnel-control-fleet@.path` / `.service`; confirm both are
   present on both hosts. Without them Hub provisioning answers `503 root Fleet helper is not
   installed` and Join cannot queue the Agent restart.
7. **No overlap.** No other LAB operation in flight; announce the workflow/ref, the pinned SHA and
   the read-only-vs-write scope on Issue #2 before the first write.
8. **Ports** (owner opens; this run changes no firewall, route, sysctl or `CAP_NET_ADMIN`):

| purpose | host | example | direction |
| --- | --- | --- | --- |
| Report listener (mandatory mTLS + CRL) | Hub | `0.0.0.0:18443` | Member → Hub |
| Join listener (one-time, pinned leaf) | Hub | `0.0.0.0:18444` | Member → Hub |
| Agent API (loopback only) | both | `127.0.0.1:18080` | local |
| Panel front end (optional) | Hub | `443` | operator |

A closed port is recorded as `BLOCKED_PORT`; it is not worked around on the host.

## 1. Fleet CA and Hub identity (gate 1, Hub only)

1. Initialize the CA — root only, explicit confirmation, refuses an existing path:

   ```
   sudo baft-tunnel fleet ca init --confirm --name "BAFT Fleet LAB CA"
   ```

   Expect `Fleet CA initialized at /etc/baft-tunnel/fleet-ca`. Record the directory mode (`0711`),
   `ca.key` (`0600`, root), `ca.crt` and `ca.crl` (`0644`), the CA certificate SHA-256 and
   `notAfter`, and the CRL `number` / `nextUpdate`. Rehearsed locally against this SHA (exit 0, in
   a private mount namespace): those four modes come out exactly as listed, and a second run
   refuses with `already exists; refusing to replace or reuse it`. The command prints only the CA,
   `ca.crt` and `ca.crl` paths; the SHA-256, `notAfter` and CRL fields come from the `openssl`
   reads above, not from the command's own output.

2. Provision the Hub identity **with the Join listener** from the panel: *Fleet* → *Fleet hub* →
   the provisioning form. Fill *Hub identifier* (`labhub`), *Certificate DNS name or IP*, *Listen
   address* (`0.0.0.0:18443`, the Report socket) and the optional *Join listen address*
   (`0.0.0.0:18444`), then submit.

   The certificate name must be the address the **Member actually dials** (`IP:…` or `DNS:…`): it
   becomes the offer's Join host *and* the Member's Report host. The form sends `join_listen` only
   when that field is filled; a blank field provisions a Hub with no Join socket, and every offer is
   then refused with `503 Fleet Join listener is not configured`. In this run a blank Join field is
   a **stop**, not a shortcut.

   Expect the card to report that the identity was created and that an Agent restart is required, a
   Fleet config at `/etc/baft-tunnel/fleet/<instance>.json` and a drop-in at
   `/etc/systemd/system/baft-tunnel-agent@<instance>.service.d/fleet-hub.conf`. The Hub private key
   is created inside the helper and never appears in the response; a refusal names the helper's
   reason and is recorded as-is.

3. Activate: `POST /v1/fleet/hub/restart`, or the card's *Activate by restarting Agent* button →
   `202`. Then:

   ```
   ss -lntp | grep -E ':18443|:18444'
   journalctl -u baft-tunnel-agent@<instance> -n 50 --no-pager
   ```

   Both sockets must be listening and the journal must show no Fleet error. Record the Hub
   certificate SHA-256 and `notAfter` (the pin the offer will carry).

Gate 1 passes only if both listeners are up and the Hub certificate is the one just issued.

## 2. Offer, Join and confirmation (gate 2)

1. Create the one-time offer on the Hub from the *Add server* card on the Fleet page (15-minute
   TTL): enter the node id (`labmember`, the *New server id* field) and press *Create one-time
   offer*. The card shows the `join_offer` **once** — a single line starting `BAFTFLEETJOIN1:` with
   a copy button — with the offer's id and expiry, and the offer appears in the list below with its
   id, its expiry (UTC) and its state. Record the id and the expiry in the run note; never record
   the code, its token or its nonce.

2. On the Member, run Join as root, feeding the offer on stdin (no argv, no file):

   ```
   read -rs OFFER          # paste the join_offer line
   printf '%s' "$OFFER" | sudo baft-tunnel fleet join --instance <instance>
   unset OFFER
   ```

   The Hub answers `retry` because the CSR is waiting for the operator, so this command exits
   non-zero with `Fleet Hub refused Join: retry`. That is the **expected** pending outcome: the
   transaction is committed at `/etc/baft-tunnel/fleet-member/<instance>/pending/` (offer, CSR and
   a locally generated key, all `0600`).

3. Compute the Member's public-key fingerprint exactly as the Hub does (SHA-256 over the CSR's
   SubjectPublicKeyInfo DER) and compare it with the Hub's `fingerprint` for that offer:

   ```
   sudo openssl req -in /etc/baft-tunnel/fleet-member/<instance>/pending/request.csr \
     -pubkey -noout | openssl pkey -pubin -outform der | sha256sum | cut -d' ' -f1
   ```

   The `sudo` is required: the pending directory is `0700` and `request.csr` is `0600`, both
   root-owned, so the `openssl` read run as the login user fails with `Permission denied`. The
   pipeline after it needs no privilege. It is also the exact derivation the Hub uses
   (`validate_node_csr`: `openssl req -pubkey` then `openssl pkey -pubin -outform DER`, SHA-256),
   so the two strings are comparable byte for byte.

   On the Hub, the *Add server* list shows the offer as *Needs your confirmation* together with the
   fingerprint the Agent derived from the validated CSR. The two strings must be identical; a
   mismatch is a **stop**, not something to retry around.

4. Confirm on the Hub in the same card: type that fingerprint into *Fingerprint* and press
   *Confirm and sign*. The row moves to *Certificate issued* and, once the Member resumes, to
   *Awaiting first report*.

   A wrong fingerprint is refused (`422`, "fingerprint does not match the one the node reported")
   and leaves the offer untouched; a blank one is not accepted and does not consume the offer.

5. On the Member, resume the same transaction and receive the bundle:

   ```
   sudo baft-tunnel fleet join --instance <instance> --resume
   ```

   Expect `state=restart_queued report_pending=true`. The Member validates every PEM, the
   key/certificate match, the chain to the Fleet CA, the leaf profile and the Hub identity inside a
   private staging directory, publishes an immutable generation at
   `/etc/baft-tunnel/fleet-member/<instance>/generations/<sha256>/`, writes the Member section of
   `/etc/baft-tunnel/fleet/<instance>.json`, sends its transport ACK and queues an Agent restart.

6. Verify on the Member: generation directory `0750`, `member.crt`/`ca.crt`/`ca.crl`/`hub.crt`
   `0644`, `member.key` `0640`, certificate `notAfter` ≈ 30 days,
   `openssl verify -CAfile ca.crt member.crt` → `OK`, and the config's `member.hub_addr` is the
   **Report** address (`<hub>:18443`) — not the Join socket (`18444`). Record the Member
   certificate SHA-256 and the generation name.

Gate 2 passes only when the offer reaches `awaiting-first-report` on the Hub and the Member holds a
published
generation plus a Member config with the Report address.

## 3. Report, enrollment and freshness (gate 3)

1. After the queued restart, the Member dials the Hub outbound over mandatory mTLS every 30 s.
2. On the Hub, `GET /v1/fleet/enroll` moves the offer to `enrolled`, and `GET /v1/fleet/nodes`
   shows `labmember` with `freshness: live`, its version and its instances. Record the time of the
   first accepted report.
3. The panel Fleet page must show the same node as Live with its instance name — read-only
   observation; the page is not the source of truth for the gate.
4. **Freshness check.** Stop the Member's Agent, wait past three report intervals (~90 s), and
   confirm the Hub/panel turn the node `stale` and its measured fields `unknown` — never the last
   value. Restart, and confirm `live` again with a newer `age_s`.

Gate 3 passes only if the first report is accepted, `enrolled` is reached and the stale/restore
transition is observed with timestamps.

## 4. Negative acceptance (gate 4, bounded)

Each must **refuse**; record the exact status/error string:

- wrong Hub pin in a hand-made offer → TLS verification fails before any CSR is sent;
- expired offer (past 15 minutes) → refused at connect or at the Hub, no delivery;
- wrong token or node id → `400 invalid enrollment request`, counted against the per-IP/global
  failure budget; three failures in 60 s from one address stop being served;
- confirm with a wrong fingerprint → `422`, offer not closed and not signed;
- confirm with a blank fingerprint → refused without consuming the offer;
- a second Join with an already-consumed offer → refused;
- a revoked Member: revoke that leaf in the Hub CA, regenerate the CRL, and confirm the Hub
  rejects the next report (mandatory CRL enforcement) instead of silently accepting it.

Gate 4 is evidence per check, not a single aggregate "pass". Only the Hub is written; the Member is
read.

## 5. Teardown (gate 5)

1. Stop the Member Agent, then remove `/etc/baft-tunnel/fleet-member/<instance>` and the Member
   section (or the file) from `/etc/baft-tunnel/fleet/<instance>.json`; restart and confirm no
   outbound report and no Fleet listener.
2. On the Hub, stop the Agent; remove the Fleet config, the `fleet-hub.conf` drop-in, the
   `/etc/baft-tunnel/fleet-hub/<instance>` identity and — because this is a disposable LAB — the
   Fleet CA directory. Deleting the CA is the expected end state: every leaf it issued becomes
   unusable, which is what a disposable pair should leave behind.
3. Re-run the read-only inventory harness and record its `LAB_INVENTORY_VERDICT` line as the final
   state. If the pair was installed from a package for this run, remove it through the documented
   uninstall path instead of by hand.

## 6. What the run note must contain

- pinned SHA, CI conclusion on that SHA, binary `sha256` verified on both hosts;
- CA certificate SHA-256 / `notAfter`, CRL `number` / `nextUpdate`;
- Hub certificate SHA-256, the offer's id, its expiry (UTC) and its node id, the states it passed
  through with times, and the public-key fingerprint;
- Member certificate SHA-256, generation name, `hub_addr`, file modes;
- state transitions with timestamps: `offered → submitted → issued → awaiting_report → enrolled`;
- first accepted report time, `nodes` JSON, panel state, stale/restore observation;
- every negative check with its exact refusal;
- teardown inventory line;
- a per-gate `PASS` / `FAIL` / `UNKNOWN` with its evidence label, and the list of gates not run.

## 7. Stop rules and timebox

Stop, record and do not improvise if: a binary digest differs between hosts; a required port is
closed; the Agent API or the helper is unavailable; an offer expires mid-flow; the Hub refuses the
Member certificate; the fingerprint does not match; or any step would need a firewall, route,
sysctl or credential change. Timebox the window to 60 minutes — the offer TTL is 15 minutes, so
steps 2.3–2.5 must fit inside it.

## 8. What this run does not prove

Throughput or latency; high availability or multi-node scale; revocation propagation to an already
running Member beyond the single check above; SSH enrollment (Path B, still disabled); remote
configuration or update; installer/upgrade paths; independent security review. Fleet stays
**Preview** and `ready` stays `Unknown` after a green run.

## 9. Panel coverage used by this plan

1. **The Hub form sends the optional Join listener.** It sends `join_listen` when the field is
   filled and omits it when blank; a blank field provisions a Hub with no Join socket, so offers are
   refused. Step 1.2 therefore treats a blank Join field as a stop.
2. **The Add-server card shows the one-time code and the derived fingerprint.** It renders
   `join_offer` once (instead of the `token`/`nonce` fields the offer response no longer returns),
   shows the CSR-derived `fingerprint` on an offer awaiting confirmation, and labels the states the
   confirm flow passes through (`signing`, `issued-unconfirmed`, `awaiting-first-report`). The panel
   tests and `check:dist` pin this, and gate 0.3 requires the exact-SHA panel job green.
3. **The card shows the offer id and its expiry.** The one-time banner and every listed row render
   the offer's `id` and its `expires` as `YYYY-MM-DD HH:MM UTC`, the form §6 records; an offer
   without a usable `expires` renders no time rather than a guessed one. There is no live
   countdown, so an expiry crossed while the page stays open changes the row only on the next 5 s
   refresh. Post-release improvement.
4. **The offer now carries the Report endpoint separately from the Join endpoint.** The Member
   config previously used the one-time Join socket as its report address, which cannot serve
   `POST /v1/fleet/report`; the offer is version 2 and a version 1 code is refused. Covered by
   tests in this change.
