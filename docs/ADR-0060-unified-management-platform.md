# ADR-0060: one management API for the Android operator app and the web dashboard

Status: **Proposed** (2026-12-09). Design only; it authorizes no merge, release, deployment or
real-host operation. Builds on ADR-0045 (Fleet hub role), ADR-0051 (add server, SSH enrollment
gates), ADR-0053 (remote update), ADR-0033 (panel HTTPS), ADR-0023 (root control helper),
ADR-0034 (offline signature verification), ADR-0059 (Android multi-server operator app).

## Context

Two clients now need the same BAFT-TUNNEL operations: the Android operator app (`android/`) and
the web panel (`panel/` classic and `panel-react/`). The Agent already exposes the operators'
routes: status, desired state, tunnel list/lifecycle/edit/remove, setup plan/preflight/apply,
pairing, PKI, diagnostics, history, traffic, metrics, update notice, audit, and the Fleet
enrollment and inventory routes. The Fleet hub role, the member reporter, the join flow and the
`fleet-node` identity already exist in `src/fleet_*.rs`.

What does not exist: durable operation records, typed fleet jobs (ADR-0045 F3), role-based
authorization, and remote installation from a client (ADR-0051 Path B is designed, not built).

## Decision

### 1. The management API is the existing Agent API, extended

No new service, no new database, no second trust anchor. The same `baft-tunnel-agent` process
serves the operator API on loopback (bearer token, `401` on a wrong token) and, in the `hub`
role, the Fleet inventory. The two clients call the same routes and read the same facts.

Rejected: a separate Rust control-plane service with its own store and accounts. It would add a
new credential store, a new migration and backup duty, and a second place where authorization
can be wrong, before the single-owner need is proven (ADR-0045 already rejected this). Rejected:
two independent management layers, one per client.

### 2. Web dashboard = the existing React panel, extended

`panel-react/` already has ten routes (overview, tunnels, servers, fleet, monitoring, setup,
diagnostics, activity, agent, settings), English/Persian, RTL and the agent's HTTPS front end
(ADR-0033). The dashboard is that panel with new pages (operations, updates) and, when typed
jobs exist, Fleet actions. No new frontend stack, no browser-held SSH credential, no Agent token
in browser storage beyond the current ADR-0033 model.

### 3. Android is extended, not replaced

The app keeps its SSH transport, host-key pinning and glass UI. It reads the same routes through
a loopback forward. It does not implement private business logic that the panel lacks.

### 4. Durable operations

Every long action is recorded on the node that runs it: `id`, `kind`, target instance,
`idempotency_key`, state (`queued`, `running`, `succeeded`, `failed`, `cancelled`,
`interrupted`), timestamps, bounded result and bounded error. The record is written before the
work starts and updated when it ends, in `<state_dir>/operations.json` (bounded size and count,
0600, atomic replace).

Rules:

1. A replay with the same `idempotency_key` returns the recorded operation and runs nothing.
2. A record that is not final when the process restarts becomes `interrupted`, never "succeeded".
   The caller sees an unknown outcome and gets the reason.
3. The client can submit, close, reconnect and read the state later. The work belongs to the
   node, not to the app session or the browser tab.
4. An operation record carries no token, password, key material or report body content.
5. This is an operation ledger, not a job queue: it does not make the data plane depend on the
   management plane, and a missing or corrupt file degrades to "no records", never to a failed
   tunnel.

### 5. Installation stays explicitly approved

Path A (pasted signed one-line command) remains the default and the only form enabled now. Path B
(SSH from the app or the panel) stays off by default behind every ADR-0051 gate: a fixed,
allow-listed command sequence; the signed installer only; no stored root or sudo password; host
key pinned and never bypassed; short-lived credential in memory only; explicit confirmation with
the release tag and the privilege step shown; result verified through the real Agent API, never
inferred from the SSH exit code. A release is installed only after its signature verifies
offline against the pinned root (ADR-0034).

### 6. Authorization grows at the hub, not in each client

Today: one bearer token per Agent, constant-time compared. Staged next, at the hub only: named
operators with roles (`viewer`, `operator`, `admin`), per-route checks, an audit line for every
privileged action, and short-lived session tokens. Clients never enforce authorization on their
own and never see another operator's token. Until that stage exists, the panel and the app are
single-operator tools and the docs say so.

### 7. No new inbound ports on managed nodes

Members keep opening outbound connections only (ADR-0045). The Android app reaches an Agent
through its SSH forward. The hub listener is the only new inbound port and stays mutual-TLS,
CA-pinned, CRL-checked and Preview.

## Consequences

- Both clients stay thin and consistent: one contract, one set of facts, one place to fix.
- Operations become observable after a disconnect, which the current API cannot do.
- The hub keeps no database. Fleet state stays in memory in this slice; durable hub inventory is
  a separate decision (ADR-0045 F5 territory).
- Single-token authorization remains a known limit until the roles stage lands; this ADR does not
  claim it is fixed.
- No typed fleet job (start/stop/update on another node) is enabled by this ADR. ADR-0045 F-1
  and F-3 remain prerequisites.

## Decision log

- 2026-12-09: proposed with the stage-0 plan
  (`docs/superpowers/plans/2026-12-09-unified-management-platform-stage0.md`). Operations storage
  is the first implemented slice; nothing else in this ADR is implemented yet.
