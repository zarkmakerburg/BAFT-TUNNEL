# Readiness and integrity contract

Rule: no API field, panel text, receipt or report claims more than the evidence it holds. Missing evidence is `unknown`, never `pass`. Nothing in the agent or panel says "ready".

## Five levels (each needs its own evidence)

| Level | Meaning | Evidence | Who can establish it | Where it shows |
|---|---|---|---|---|
| 1. Session authenticated | The peer completed the secure channel, certificate or Noise key pin, identity and authorization handshake. | The unit wrote `session.json` after the handshake (`authorized_session: observed`, peer id, since). | Agent (reads the unit's file; accepted only from the unit's main PID, and not while that PID is unknown: the record is then `not_observed` on status and the diagnostics `session` tier is `unknown`, while the unit tier keeps whatever systemd reported) | `GET /v1/status` `tunnel.tiers.authorized_session`; diagnostics tiers `secure_channel`, `identity`, `authorization`, `session`; state `session_authorized` |
| 2. Transport connected | A TCP connection to the peer endpoint works, or an authorized session exists. | Active connect probe when no session exists (never says who answered), or the session itself. | Agent | diagnostics `tcp_reachability`; `listener` tier. TCP reachability alone never means a working tunnel |
| 3. Data path verified | Relayed payload grew in both directions within 60 s, and no relayed stream has failed since that growth. | Unit counters (`counters.json`): bytes to and from the peer, plus `streams_failed`, `last_stream_failure_unix` and `last_stream_failure_kind`. Excludes TLS/Noise overhead. | Agent (counters only; it never reads payload) | diagnostics `data_path` (`fail`, with the failure kind and time, when the newest stream failure is newer than the newest bidirectional growth); `GET /v1/traffic`; state `carrying_traffic` |
| 4. End-to-end integrity verified | A fresh 64 KiB payload sent by the in-product probe arrives unchanged at the authenticated peer. | Protocol-v2 IntegrityProbe on the active authenticated session; explicit user action; 60-second freshness window. | Tunnel unit responder, initiated by the Agent over the per-instance UDS | In-product result is Pass only while fresh; history remains visible after expiry. LAB 64 KiB/2 MiB evidence remains separately recorded |
| 5. Operational receipt ready | An Apply receipt may say the node is ready for production use. | Would need level 4 for this apply, plus owner-defined release criteria. Not implemented. | Nobody yet | Apply receipt `ready: "unknown"` always; `session` is `observed` or `unknown` |

Levels are not cumulative claims: a higher level never follows from a lower one. `session_authorized` does not imply `carrying_traffic`; `carrying_traffic` does not imply integrity.

## API and panel rules

- `tunnel.state` is one of `carrying_traffic`, `session_authorized`, `running_no_session`, `down`, `unknown`. Never `ready`.
- Level 3 is evidence about the session that is published *now*: relayed growth older than `session.json`'s `since_unix`, or observed only by a sample interval that began at or before it, never verifies it (a carrier cut keeps the unit and its counters), and `since_unix` is that session's own start — a session that outlives a peer keeps it.
- Diagnostics highest_passed_tier may reach integrity only after a successful fresh in-product probe. The verified field describes observed data-path verification; it is not production readiness. Apply receipt ready remains Unknown.
- Without unit evidence (no instance, unreadable runtime files, wrong PID) the unit and session tiers are `unknown`. `listener_accepting` is a separate, weaker fact.
- Counters older than three sampling intervals are `fresh: false`; no rate and no data-path claim is invented across a process restart. The agent keeps no counters of a process it no longer reads, so a restarted unit's session starts with no growth of its own.
- Apply receipt `ready` is `"unknown"` in every outcome. `session: observed` means the unit recorded an authorized session after start, not that bytes flow. The LAB stages assert a receipt claiming ready fails the run.
- The panel renders only values the API returned. A failed or missing endpoint shows Unknown or Unavailable.

## Process identity of runtime evidence

Every runtime record the agent reads (`session.json`, `counters.json`, `health.json`, `udp.json`) is
accepted only when it can be tied to this unit's own process:

1. **The unit's main PID must be known.** It comes from systemd (`MainPID`). A stopped unit, an
   unreachable systemd, or an agent started without `--instance` reports no PID, and then none of
   the four records is evidence: the session tier is `not_observed`, `data_path` is `unknown`, and
   the traffic and datagram surfaces are `unknown`.
2. **The record's `pid` must be that main PID, and the kernel must report that PID as a live
   process now.** A zombie (`Z`) or dead (`X`) entry is a process that has ended but not been
   reaped; it is not the unit, and its last records are not evidence.
3. **The record's `proc_start` must be that process's start time as the kernel reports it now.**
   Every writer publishes `proc_start`, its own field 22 of `/proc/<pid>/stat` in clock ticks since
   boot, and the reader compares it with the same field read from the live process. The field is
   read after the last `)` of the stat line, because a command name may itself contain spaces and
   parentheses.

   The comparison is numeric, and `0` is a legitimate value: a process started within the first
   clock tick after boot reports `0` for field 22, which is what PID 1 looks like on a fast-booting
   container or VM host. Identity is therefore the field's *presence* together with the kernel's
   corroboration, never a non-zero sentinel. A writer that cannot read `/proc` publishes `null`,
   and an absent or `null` field is refused whole.

   The agent resolves the unit's identity once per read, so every record in one snapshot is judged
   against one generation, and it also asks the kernel for the record's own PID when it accepts the
   record. The snapshot alone is not sufficient: a unit killed between the lookup and the record
   checks leaves its records behind, and once the kernel has handed its PID to another process the
   record still names the dead generation's start time while the PID names a live stranger. A PID
   can be reused; a start time cannot repeat while the machine is up.

Consequences:

- A second live process writing in the runtime directory cannot publish a session, counters, health
  or plane state for this unit.
- Records from different process generations cannot be combined into one claim: each record is
  judged against the same main PID and the same start time, so a mixed set never forms one
  authorized session or one observed data path.
- A record that is missing, malformed, truncated, oversized, or written before `proc_start`
  existed is refused whole; no field of it is partially believed, even when its prefix already
  names this unit's own process.
- `last_failure.json` is history, not a claim about now. It keeps its stage and time even from an
  earlier process, and every consumer reports it with that time.
- Unknown identity fails closed. Nothing becomes `verified`, `carrying_traffic` or `pass` because a
  process happened to be alive in the directory.

### Threat boundary of this rule

Trusted inputs are the kernel's `/proc` view (PID, state, start time), systemd's `MainPID` answer,
and the identity of the user the unit runs as.

- **systemd is trusted for `MainPID`.** If systemd itself names an unrelated live process as the
  unit's main PID, that process is accepted. `MainPID` is derived from the unit's cgroup, so this
  needs systemd (or the `systemctl` binary the agent executes) to be wrong or replaced — a
  root-level compromise, outside this mechanism. A separate cgroup-membership check would read the
  same systemd-controlled view and risk refusing legitimate evidence on a differently configured
  host, so it is not part of this rule.
- **A process running as the unit's user is inside the boundary.** It can read the unit's start
  time and write in its runtime directory, and it can signal the unit. These rules prevent
  accidental, foreign and cross-generation attribution; they are not a defence against an attacker
  who already holds that account.
- **A record is history, not a heartbeat about the reader.** `counters.json` and `health.json` are
  additionally bounded by their own freshness checks; `last_failure.json` is unattributed history
  with its own `at_unix`. A stopped process's session record cannot by itself make a stopped unit
  look running, because the unit tier comes from systemd and the other tiers need their own fresh
  evidence.
- **The traffic series is keyed by process generation.** The in-memory samples used for the
  data-path claim carry the writer's `pid` and `proc_start`, and only samples written by the
  process the live `counters.json` describes are used: a rate needs consecutive samples of one
  generation, and a bidirectional exchange must be seen in one generation's samples. A restart —
  including a reused PID — starts an empty series, so the previous generation's exchange cannot
  establish the new process's data path or `carrying_traffic`. The persisted one-minute history
  applies the same rule to counter deltas. A counters record whose `proc_start` is missing
  contributes no sample at all.
- **`policy.json` follows rules 2 and 3 too.** It carries `pid` and the writer's `proc_start`, and
  within its freshness window it is accepted only while the kernel reports that PID as a live
  process with that start time; a PID that does not match the reported `MainPID`, a reused PID, a
  killed-but-unreaped writer, and a snapshot written before the field existed are all `unknown`
  (`no_running_evidence`). It describes the policy row the unit resolved and explicitly
  unavailable metrics; it still cannot establish session authorization, health or a data path.
- **The runtime directory is `/run` (tmpfs).** Records do not survive a reboot, so start-time reuse
  across boots is not reachable in the supported deployment.

Compatibility: `proc_start` is an additive field on all five runtime records (`session.json`,
`counters.json`, `health.json`, `udp.json`, `policy.json`); no version number changes and no existing
field moves. Readers ignore the file when the field is absent, so an agent of this
version reading records written by an older unit reports those tiers as `unknown` until the unit
restarts on this build — the conservative direction, and the tunnel itself is unaffected: Direct
TCP/TLS operation, the listener and the carried traffic do not depend on these rules. Old agents
ignore the new field and keep reading these files as before, so a mixed-version pair during an
upgrade loses no transport behaviour.

Migration and rollback need no script: the four records are rewritten by the running unit (counters
and health every interval, session on the next authorized session), so a restart of the unit on the
new build is sufficient, and nothing is deleted. Rolling the agent back restores the previous
reading immediately (liveness-only for the four records, PID-only for `policy.json`); the field
stays in the files and is ignored. A unit that keeps
running an older build under a newer agent simply reads `unknown` on the identity-gated tiers until
it restarts — it is never reported as healthy on stale evidence.

## Verification status (what has actually been run)

- Unit tests cover Unknown without a recent probe and expiry back to Unknown after 60 seconds; Apply receipt ready remains Unknown.
- Mocked-API browser run: `scripts/panel-qa/p1-ops.js`.
- Real agent and real tunnel, local, no LAB hosts: `scripts/panel-qa/p1-real-agent.js` against `baft-tunnel agent` with a real noise-tcp serve and forward pair and a real echo service. This is not a LAB or two-host result.
- Real two-host LAB: owned by the Reverse and Direct Operations acceptance stages (see PHASE1_IMPLEMENTATION_STATUS.md for run URLs). Not claimed here.

## Data-path attribution

- `counters.json` is one set of byte counters for the whole unit process, so it is evidence about a particular session only while that unit holds exactly one authorized session **and** the growth is not older than that session's published `since_unix` — `session_status::write` restamps `since_unix` whenever the set of sessions changes, so growth from before it may be a departed peer's. With two or more (the pairing flow holds one per peer), the counters cannot say which session relayed the growth: `tunnel.state` stays `session_authorized`, the `data_path` tier reports `unknown` with the session count and the growth time it refused, and diagnostics keep `verified: false`. The raw growth time stays published, so a reader sees what exists and why it proves nothing about the session `session.json` names.
