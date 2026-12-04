# Readiness and integrity contract

Rule: no API field, panel text, receipt or report claims more than the evidence it holds. Missing evidence is `unknown`, never `pass`. Nothing in the agent or panel says "ready".

## Five levels (each needs its own evidence)

| Level | Meaning | Evidence | Who can establish it | Where it shows |
|---|---|---|---|---|
| 1. Session authenticated | The peer completed the secure channel, certificate or Noise key pin, identity and authorization handshake. | The unit wrote `session.json` after the handshake (`authorized_session: observed`, peer id, since). | Agent (reads the unit's file; accepted only from the unit's main PID) | `GET /v1/status` `tunnel.tiers.authorized_session`; diagnostics tiers `secure_channel`, `identity`, `authorization`, `session`; state `session_authorized` |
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
2. **The record's `pid` must be that main PID, and that process must be alive.**
3. **The record's `proc_start` must be that process's start time as the kernel reports it now.**
   Every writer publishes `proc_start`, its own field 22 of `/proc/<pid>/stat` in clock ticks since
   boot, and the reader compares it with the same field read from the live process. A PID can be
   reused; a start time cannot repeat while the machine is up, so a record left behind by a killed
   process is refused when the kernel has handed its PID to someone else.

Consequences:

- A second live process writing in the runtime directory cannot publish a session, counters, health
  or plane state for this unit.
- Records from different process generations cannot be combined into one claim: each record is
  judged against the same main PID and the same start time, so a mixed set never forms one
  authorized session or one observed data path.
- `last_failure.json` is history, not a claim about now. It keeps its stage and time even from an
  earlier process, and every consumer reports it with that time.
- Unknown identity fails closed. Nothing becomes `verified`, `carrying_traffic` or `pass` because a
  process happened to be alive in the directory.

Compatibility: `proc_start` is an additive field on all four records; no version number changes and
no existing field moves. Readers ignore the file when the field is absent, so an agent of this
version reading records written by an older unit reports those tiers as `unknown` until the unit
restarts on this build — the conservative direction, and the tunnel itself is unaffected: Direct
TCP/TLS operation, the listener and the carried traffic do not depend on these rules. Old agents
ignore the new field and keep reading these files as before, so a mixed-version pair during an
upgrade loses no transport behaviour.

## Verification status (what has actually been run)

- Unit tests cover Unknown without a recent probe and expiry back to Unknown after 60 seconds; Apply receipt ready remains Unknown.
- Mocked-API browser run: `scripts/panel-qa/p1-ops.js`.
- Real agent and real tunnel, local, no LAB hosts: `scripts/panel-qa/p1-real-agent.js` against `baft-tunnel agent` with a real noise-tcp serve and forward pair and a real echo service. This is not a LAB or two-host result.
- Real two-host LAB: owned by the Reverse and Direct Operations acceptance stages (see PHASE1_IMPLEMENTATION_STATUS.md for run URLs). Not claimed here.

## Data-path attribution

- `counters.json` is one set of byte counters for the whole unit process, so it is evidence about a particular session only while that unit holds exactly one authorized session **and** the growth is not older than that session's published `since_unix` — `session_status::write` restamps `since_unix` whenever the set of sessions changes, so growth from before it may be a departed peer's. With two or more (the pairing flow holds one per peer), the counters cannot say which session relayed the growth: `tunnel.state` stays `session_authorized`, the `data_path` tier reports `unknown` with the session count and the growth time it refused, and diagnostics keep `verified: false`. The raw growth time stays published, so a reader sees what exists and why it proves nothing about the session `session.json` names.
