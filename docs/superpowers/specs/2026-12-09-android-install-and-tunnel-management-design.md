# Android operator app: install guidance and tunnel management (short design)

Status: approved by the owner on 2026-12-09.
Decisions: approach B (create a tunnel is the next slice); the token is pasted by the operator and
the app never reads it from the server; the decision is recorded by amending ADR-0059 on PR #728.
Date: 2026-12-09. Scope: the Android operator app only. No Rust change, no server change.

## Why

The operator connected from the phone and the first-connection key pin worked. The next log line is
`agent status failed: agent did not answer on the forward`, because BAFT is not installed on that
server, so nothing listens on `127.0.0.1:18080`. The operator now wants two things from the phone:
show the signed install command to run as administrator, and then manage the tunnels that the
installed Agent controls.

## Verified starting point

- Branch `android/glass-ui-first-connect-confirm` at `7fd0a95`; PR #733 (draft) targets
  `android/operator-app-mvp`; PR #732 (draft) targets `main`.
- CI on `7fd0a95`: android run
  [48311818508](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/48311818508) success,
  plus codspeed, phase0 (2 runs) and Same-SHA verification (2 runs), all success.
- The app already has: sealed profile store, password sign-in, pinned host key with first-connection
  confirmation, loopback forward to `127.0.0.1:18080`, `GET /v1/status` with a pasted token, terminal
  over the same session, copyable log.
- The app does not have: any installer text or action, any tunnel screen, any tunnel API call.

## What the source says (contract to build against)

Read from `src/agent.rs`, `scripts/quick-install.sh` and the ADRs. Nothing here is assumed.

| Route | Body / answer |
|---|---|
| `GET /v1/health` | `{"ok":true}`, no token |
| any other route | needs `Authorization: Bearer <token>`; missing or wrong token → `401 {"error":"unauthorized"}` |
| `GET /v1/status` | `agent`, `version`, `engine`, `listener_accepting`, `tunnel{state}`, `warnings` |
| `GET /v1/host/tunnels` | `{"tunnels":[{"instance","current","configured","agent_listen","active","sub","enabled"}],"total","truncated"}` — one row per systemd instance |
| `POST /v1/tunnel/lifecycle` | `{"action":"start"\|"stop"\|"restart","confirm":true,"idempotency_key":"8-64 of A-Za-z0-9-_"}` → receipt `{result, replayed, …}`; acts only on the instance the Agent is bound to; `409` when the Agent was started without `--instance` |
| `POST /v1/tunnel/edit` | `{"confirm":true,"idempotency_key":…,"peer_host":"IP","backup_peer_hosts":["IP"]}` → receipt `{result: applied\|refused\|rolled_back}`; forward (dialing) instance only; loopback and unspecified addresses refused |
| `POST /v1/tunnel/remove` | `{"confirm":true,"confirm_name":"<instance>","idempotency_key":…}` → receipt; the name must be typed again; config moves to a root-only backup and the Agent returns to setup mode |
| `POST /v1/setup/plan`, `/v1/setup/apply` | create a new instance from a plan plus the peer `bundle` and `checksum`; local stages are `init` then `join` |
| installer | `scripts/quick-install.sh` verifies the signed release with cosign (ADR-0034) and needs root; `--register NAME` also installs the panel Agent on `127.0.0.1:18080`; it prints `sudo cat /var/lib/baft-tunnel-agent/token` |

Two limits fall out of this: an Agent controls one instance (its own), and creating a tunnel needs a
bundle file produced on the peer host.

## Goals

1. An Install screen that shows the exact signed command, a copy button, the token command and a
   verify action. The app never runs the installer and never asks for root.
2. A Tunnels screen backed by the real API: list, start/stop/restart, edit peer addresses, remove
   with the name typed again.
3. Honest states everywhere: no success without a 200 receipt, no secret in any log.
4. Tests for the new logic, and a green `android` run.

## Non-goals

- Running `sudo`, the installer, or any shell command for install. No root password is collected.
- Create a tunnel (setup plan + apply with a peer bundle). Separate slice, see the approaches.
- Changing the Agent, the Rust engine, the release pipeline, or any server.
- SFTP, fleet control, panel HTTPS, install rollback or update.

## Anti-goals

- A "verify" that reports ready without a `200` from the Agent.
- A tunnel row shown as running when the receipt or `/v1/host/tunnels` says otherwise.
- The token or password reaching the log, a crash report, or a screenshot of the form.

## Approaches

- **A. Install text only, tunnels read-only.** Small, but it leaves the operator unable to start,
  stop or remove a tunnel, so it does not meet the request.
- **B. Install guidance, plus full control of the current instance: list, start/stop/restart, edit,
  remove. (Recommended, this build.)** It covers the daily work, uses only routes that exist and
  are tested in the Agent, and keeps the risky create flow out until its bundle handoff is designed.
- **C. B plus create (setup plan + apply) in the same build.** Complete on paper, but create needs a
  bundle from the peer host, an init/join order and a plan review step. It would double the slice and
  hold back the useful part.

Pick: **B**.

## Design

Navigation keeps six tabs: Home, Servers, Tunnels, Terminal, Logs, Settings. The Tunnels tab replaces
the current "not implemented" Tunnels screen; it is not a seventh tab.

**Install screen** (Settings → Install, and a "Not installed?" button on Home when the Agent does
not answer):

- Instance name field, checked against `^[A-Za-z0-9][A-Za-z0-9_-]{0,62}$`.
- Command, built from the checked name:
  `curl -fsSL https://raw.githubusercontent.com/zarkmakerburg/BAFT-TUNNEL/main/scripts/quick-install.sh | sudo bash -s -- --register <name> --agent-listen 127.0.0.1:18080`
  with a copy button and one line: run this as the server administrator.
- Token step: `sudo cat /var/lib/baft-tunnel-agent/token`, then paste into the profile (saved in the
  sealed store, masked after save, never logged).
- Verify: `GET /v1/health` through the forward, then `GET /v1/status` with the token. Four results
  are shown: unreachable, token refused, Agent in setup mode, ready.

**Tunnels screen:**

- Reads `/v1/host/tunnels` through the forward. Each row: instance name, `active`, `enabled`, `sub`,
  `agent_listen`, and a "current" badge for the instance the Agent controls.
- Start, stop and restart are offered only for the current instance, each with a confirm dialog.
  The receipt text and `replayed` flag are shown.
- Edit: a form with the peer address and up to three backup addresses; the other fields are sent
  unchanged in meaning (the Agent keeps ports, keys and identities). Server refusals are shown as is.
- Remove: only for the current instance, and the name must be typed again before the button enables.
  A removed instance is never removed as a side effect of disconnect or app close.
- A refresh button, and the time of the last successful read. Every successful action refreshes the
  list instead of guessing a new state.

**Rules that apply to every call:** address is `127.0.0.1:<forwarded port>` only; `idempotency_key`
is a fresh 32-character key per action; `confirm` is always `true` in the body because the operator
confirmed in the app; a `401` reads "token refused", `409` shows the Agent's own message, `422` marks
the field, and an Agent timeout is shown as "not confirmed — read the receipt", which is the text the
Agent sends.

**Files:** new `core/TunnelModels.kt` (parse list and receipts), new methods on `AgentApiClient`,
rewritten `InstallScreen` and `TunnelsScreen` in `ui/Screens.kt`, new strings in `ui/i18n/Strings.kt`
(both languages), state and actions in `OperatorViewModel.kt`, README update. No new dependency.

## Tests

- Parsing: `/v1/host/tunnels` list, one receipt, one refusal, one rollback, using the JSON shapes
  from the Rust tests.
- Request bodies: lifecycle, edit and remove bodies carry `confirm:true`, a valid key and, for
  remove, `confirm_name`.
- Errors: `401`, `409` (no instance), `422` (bad address), timeout text.
- Strings: both languages complete (the data class already forces this at compile time).
- The existing 47 JVM tests stay green; `assembleDebug`, `lintDebug` and the instrumented-test
  compile pass.
- Device checks stay pending: there is no emulator and no device on this VM.

## What stays open for the owner

1. Approve approach B, or ask for C (create in the same slice).
2. Token entry: paste only (my proposal), or also a "read the token from the server" action that
   runs `cat` over the SSH session when the login is root.
3. Record this in a new `docs/ADR-0060-android-install-and-tunnel-management.md` on this branch, or
   amend ADR-0059 on PR #728.
