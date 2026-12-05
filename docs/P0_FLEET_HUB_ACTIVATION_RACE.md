# P0: the Fleet Hub systemd gate is deterministic — two races, both fixed at the cause

**Status:** fix merged; the step passes on repeated runs of the same SHA (evidence table below).
**Scope:** `.github/workflows/phase1-rust.yml` step "Validate Fleet Hub provisioning and per-instance
LoadCredential on real systemd", `scripts/pki/test-fleet-hub-provision-systemd.sh`,
`systemd/control/baft-tunnel-control-fleet@.service`, `scripts/test-install.sh`.
**Not in scope:** nothing here is LAB acceptance, a path measurement, a Stable/Production claim, or a
change of state for Reverse / UDP Reverse / Stream Resume (all stay Preview).

## Symptom

`ubuntu-2204-baseline` is a mandatory gate. Its Fleet Hub step failed on attempt 1 of the PR #660 head
run (`d1587fe`, job `145711800316`, step 14: `14:52:03Z` → `14:52:41Z`) and passed on attempt 2 of the
same SHA (step 14: 3.3 s). The 38 s duration is the test's own 120 × 0.25 s wait loop exhausting
(~34 s) plus setup and cleanup — not a fast assertion failure. Nothing in the PR under test touched
Fleet, so the step was nondeterministic.

## How the cause was found

1. The failing attempt's log is not reachable (the run archive returns the latest attempt only), so the
   test's own failure diagnostics were routed into a GitHub annotation
   (`::error title=...`) and a scratch branch ran the test 100 times per job to sample the failure.
2. Sample 16 of run [47538848462](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47538848462)
   reproduced it with a decisive one-line summary:

   ```
   fleet Hub systemd test: systemd did not deliver fleet-hub-key
     (agent before=41328 now=41328 state=active/running helper=inactive/dead control=[] restart_http=202
      body={"state":"restart_queued"})
   ```

   The Agent answered `202 restart_queued`, its MainPID never changed, the root helper's last run ended
   successfully, and the control directory was empty — the request had been accepted and then vanished.
3. That run's journal showed the provisioning helper finishing in the same second the restart request
   was published, and **no second helper run at all**:

   ```
   16:03:33 baft-tunnel[41328]: Agent API listening on 127.0.0.1:18117
   16:03:34 baft-tunnel[41360]: fleet helper for fh7add904b: state=done      <- provision
   16:03:34 systemd[1]: baft-tunnel-control-fleet@fh7add904b.service: Deactivated successfully.
   16:03:34 systemd[1]: Finished Fleet identity and control helper ...        <- stop-post runs here
   ```

## Root cause 1 — the helper deleted a request it never consumed

`provision_hub`, the Hub activation restart and node signing all share **one** request name,
`/run/baft-tunnel/control/%i.fleet`. The helper consumes exactly the file it reads and unlinks it at
read time (`src/fleet_helper.rs:434-436`). The unit also carried

```
ExecStopPost=/usr/bin/rm -f /run/baft-tunnel/control/%i.fleet     # systemd/control/baft-tunnel-control-fleet@.service:11
```

which deletes *whatever* file has that name when the unit stops. The Agent publishes the activation
request as soon as the provisioning result appears (the panel does the same: provision, then activate),
so when the provisioning run was still finishing, its stop-post removed the freshly published
activation request. The path unit never had a request to hand to the helper, the Agent kept its old
process, and the Hub never bound its listener — with the API having answered `202`.

This is a product defect, not only a test artifact: an operator who activates the Hub right after
provisioning can have that action silently dropped.

**Fix:** remove the stop-post (`systemd/control/baft-tunnel-control-fleet@.service`). The helper already
unlinks the request it read, error or not, so a crashed run cannot wedge the path unit; the stop-post's
only remaining effect was deleting other requests. The same stop-post pattern stays on the
`start`/`stop`/`enable`/`disable`/`setup`/`pki`/`pair` helpers because those request names are
per-verb — a run only ever deletes a duplicate of its own action, never a different operation.

**Regression guards:** `scripts/test-install.sh` (staged, unprivileged) and
`scripts/pki/test-fleet-hub-provision-systemd.sh` (real systemd) both refuse an installed Fleet helper
whose stop-post references `%i.fleet`.

## Root cause 2 — the client-certificate assertion raced the TLS 1.3 alert

Step 5 proved "the Hub rejects a client without a certificate" with
`openssl s_client … -verify_return_error </dev/null` and then grepped its output for
`certificate required`. Under TLS 1.3 the server sends `CertificateRequest`, the client answers with
an empty certificate, and the server's fatal alert can arrive *after* the client considers the
handshake complete. `s_client` with stdin closed exits at that point, so both its exit status and its
output depend on scheduling: run [47540654817](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47540654817)
sample 23 failed with `Hub accepted a client without a certificate` while the Hub was in fact
rejecting the client.

**Fix:** the step now proves the property instead of watching a client's exit code. It verifies the
Hub's chain against the Fleet CA, completes the handshake, then requires that the connection carries no
application data: a refused handshake, a failed write/read, or an empty read all pass; any served bytes
fail. Hostname verification is off because the Hub certificate names the Hub, not the test's dial
address — `openssl s_client` did not check it either.

## Evidence

| what | run | result |
| --- | --- | --- |
| origin of the report (PR #660 head, attempt 1) | job `145711800316` of run 47532241206 | step 14 failed in 38 s; attempt 2 green in 3.3 s |
| root cause 1 reproduced | [47538848462](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47538848462) | sample 16 failed, annotation above |
| root cause 2 reproduced | [47540654817](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47540654817) | sample 23 failed on the s_client assertion |
| post-fix sampling, 100 samples per job | [47542836647](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47542836647) (step 348 s), [47542835640](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47542835640) (step 775 s) | 0 failures in 200 samples, against 2 in ~60 before |

### The delivered step, five runs on one unchanged SHA

The fix merged as `49ffe3c` from head `168ed8266e49c6adb352938e9e4670e39f17e98c` (PR #661).
The workflow step is a single run again (the 100-sample loop was reproduction
scaffolding). Five separate workflow runs on that exact head, each with its own runner, all
reported step 14 green:

| run | event | step 14 | step 14 duration | run conclusion |
| --- | --- | --- | --- | --- |
| [47545121816](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47545121816) | pull_request | success | 3 s | success |
| [47545127038](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47545127038) | workflow_dispatch | success | 7 s | success |
| [47545134456](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47545134456) | workflow_dispatch | success | 7 s | success |
| [47545134588](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47545134588) | workflow_dispatch | success | 5 s | success |
| [47545126903](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47545126903) | workflow_dispatch | success | 6 s | success (attempt 2, see below) |

The merge commit `49ffe3c` itself ran the same gate: phase1-rust
[47548095163](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47548095163) is `success` with
step 14 green (all eight jobs green).

**Unrelated flake observed, not fixed and not masked:** attempt 1 of run 47545126903 failed the `rust`
job in `Run focused Rust tests` on two timing-sensitive tunnel tests from the Direct/Reverse lane
(`tunnel::tests::direct_stall_is_detected_within_the_documented_bound_and_a_slow_path_survives`,
"one dial per established tunnel" left 2 right 1, and
`tunnel::tests::reverse_tunnel_carries_user_traffic_to_the_dialing_service_node_and_recovers`), which
passed in the other four concurrent runs and in attempt 2. They are outside this change; the failed
job was rerun and the two tests are recorded here as a pre-existing sensitivity under concurrent load,
not as part of the Fleet fix.

Only the failures above are attributed to the two causes. The two `ubuntu-2204-baseline` runs of the
same scratch branch that failed on my own first version of the TLS check
([47541788993](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47541788993),
[47541789057](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47541789057)) were a bug in the
new assertion (hostname verification against a Hub certificate that names the Hub) and were fixed
before the evidence runs.

No retry, sleep, skip, `continue-on-error` or weakened assertion was added anywhere; the step's
assertions were tightened (the Fleet helper invariant, and a client-certificate check that cannot pass
on timing).

## Reproduce it

Failing mode 1, on a host with systemd (root, disposable VM — this test refuses an existing install):

```bash
# Twice in a row exercises the provisioning -> activation sequence the panel uses.
sudo bash scripts/pki/test-fleet-hub-provision-systemd.sh "$PWD/target/release/baft-tunnel"
```

The gate itself, exactly as CI runs it (Ubuntu 22.04, systemd 249):

```bash
sudo timeout 300 bash scripts/pki/test-fleet-hub-provision-systemd.sh "$GITHUB_WORKSPACE/target/release/baft-tunnel"
```

Static invariant, no root and no systemd (also part of the `rust` job):

```bash
bash scripts/test-install.sh
grep -c '^ExecStopPost=.*/control/%i\.fleet' systemd/control/baft-tunnel-control-fleet@.service   # must be 0
```

Sample the step repeatedly on a scratch branch (not for merge): wrap the step's command in
`for i in $(seq 1 100); do …; done` and read `::error` annotations when a sample fails.

## Residual risk

- The evidence is hosted-CI (Ubuntu 22.04, systemd 249) and a scratch branch's repetition of the same
  step; it is not a two-host LAB run and says nothing about Fleet behaviour across hosts.
- The path unit's retrigger semantics (a request surviving a helper run is handed over once the unit
  deactivates) are exercised by the fixed step but not asserted separately; the 100-sample runs are the
  evidence that the surviving request is consumed.
- Two-host LAB Fleet acceptance, encrypted credential mode and Fleet-driven update remain **UNKNOWN**.
