# Stage 0 — unified BAFT-TUNNEL management platform: verified state and roadmap

Date: 2026-12-09. Base verified: `origin/main` `ae33b91`, branch `feat/operations-tracking`.
This plan answers the mission's stage-0 questions from the code and the ADRs, not from earlier
reports. Design decision: [ADR-0060](../../ADR-0060-unified-management-platform.md).

## 1. Existing components (reuse, do not rebuild)

| Area | What exists | Where |
|---|---|---|
| Tunnel engine | Rust TCP/UDP carrier, TLS 1.3 mutual auth, pinning, CRL, Yamux, resume, policy pack | `src/tunnel.rs`, `src/tls.rs`, `src/udp_*.rs`, `src/policy*.rs` |
| Agent API | Bearer-token HTTP on loopback, `401` on a wrong token, `404` for unknown paths | `src/agent.rs` `route()` |
| Tunnel operations | `GET /v1/host/tunnels`, `POST /v1/tunnel/lifecycle|edit|remove` with `confirm` and `idempotency_key` | `src/agent.rs` |
| Setup and pairing | `setup/plan|preflight|apply|bundle`, `pair/offer|accept|status|approve`, root helpers | `src/setup*.rs`, `src/pair_*.rs` |
| Installer | Signed `scripts/quick-install.sh` with offline cosign verification (ADR-0034) | `scripts/` |
| Diagnostics and history | `/v1/status|diagnostics|history|traffic|metrics|audit|support`, 24 h persisted history | `src/agent.rs`, `src/history_store.rs` |
| Fleet | Hub listener, member reporter, join flow, `fleet-node`/`fleet-hub` identity, enrollment state machine, `GET /v1/fleet/nodes`, enroll offer/confirm/deny | `src/fleet*.rs` |
| Web panel | `panel-react/` (React + TS + Vite, 10 routes, en/fa, RTL, HTTPS front end) and classic `panel/` | `panel-react/`, `panel/` |
| Android app | Glass UI, password sign-in, host-key pin, loopback forward, status/logs, install guidance, tunnel list + lifecycle/edit/remove | `android/operator-app/` |
| Releases | Signed tags, `release.yml`, `SHA256SUMS`, cosign identity checks | `.github/workflows/` |

## 2. Missing components (this mission's work)

1. **Durable operation records** — no `/v1/operations` route and no store. *(first slice, below)*
2. **Operation producers** — lifecycle, edit, remove, setup apply and later updates do not record
   anything, so a client that disconnects loses the outcome.
3. **Typed fleet jobs** (ADR-0045 F3 / ADR-0053 `node.update`) — designed, not implemented.
4. **Roles and operator accounts** — one bearer token, no viewer/operator/admin split, no session
   tokens for the browser.
5. **Remote installation** (ADR-0051 Path B) — designed with H1–H4 gates, not built.
6. **Android**: server list, fleet view, monitoring charts, live logs from a real stream, update
   check, real installation steps. Only one server profile and one instance today.
7. **Web dashboard as a fleet view**: the panel shows fleet inventory read-only; there are no
   operations or update pages, and no hub-mode authentication story.
8. **Metrics**: CPU, memory and network throughput per node are not in the API. RTT and tunnel
   state are, and an unavailable metric is reported as such.

## 3. Required API changes (versioned, additive only)

| Route | Method | Purpose | Notes |
|---|---|---|---|
| `/v1/operations` | GET | List recent operations, newest first, `limit` bounded | no secrets in bodies |
| `/v1/operations/{id}` | GET | One operation and its final result | `404` unknown id |
| `/v1/operations` | POST (later) | Start an operation with `kind`, `target`, `idempotency_key` | only for allow-listed kinds |
| `/v1/fleet/jobs` | POST (later) | Typed job to a member (F3) | needs ADR-0045 F-1/F-3 |
| `/v1/monitoring/host` | GET (later) | CPU, memory, throughput as measured or `unavailable` | never a fake zero |
| `/v1/auth/*` | (later) | operator sessions and roles | hub only, short-lived |

Existing route shapes are not renamed or retyped. New fields are additive.

## 4. Security risks and their controls

| Risk | Control |
|---|---|
| Client runs privileged install (Path B) | ADR-0051 H1–H4: fixed command list, signed bundle only, pinned host key, memory-only secret, one run at a time, audit without secrets |
| One token, no roles | Documented limit; roles stage at the hub; every privileged route needs `confirm` today |
| Operation ledger leaks data | Bounded fields, no tokens or keys, no report body, 0600 file, atomic replace |
| Operation shows success after a crash | Non-final records become `interrupted` on load |
| Hub as SPOF | Data plane never calls the hub (already true); local panel is break-glass |
| Browser holds Agent token | Keep ADR-0033 model; no token in `localStorage` for new pages; Path B credentials never reach JavaScript |
| Public agent ports | Loopback + SSH forward; members connect outbound only |

## 5. Stages

| Stage | Scope | Gate |
|---|---|---|
| 0 | This plan + ADR-0060 | Docs CI |
| 1a | Operation store + `/v1/operations` routes + tests | `cargo test`, `fmt`, `clippy` |
| 1b | Record lifecycle/edit/remove as operations; restart marks `interrupted` | tests incl. crash case |
| 2 | Android: operations page, server list, monitoring from real routes | JVM tests, lint, APK |
| 3 | Web: operations page, fleet refresh, update page | typecheck, tests, build |
| 4 | Roles and session tokens on the Agent API | negative auth tests |
| 5 | Typed fleet jobs (ADR-0045 F-1/F-3) | replay/expiry/rollback tests |
| 6 | Remote installation (Path B), default off | ADR-0051 H1–H4 container tests |
| 7 | LAB validation on the two registered hosts | explicit approval window |

## 5a. Slice 1b status (2026-12-09, branch `feat/operator-sessions`, base `d258e3a`)

- Sessions, roles, account routes, per-request audit and the operations filter/page work are
  implemented on the Agent API ([ADR-0061](../../ADR-0061-operator-sessions-and-roles.md)).
- Still open in 1b: operator identity inside the producer audit lines, the Android screens, the
  `panel-react` pages, typed Fleet jobs and the remote installation gate.
- API shape for the clients: `POST /v1/auth/login`, `GET /v1/auth/whoami`, `POST /v1/auth/logout`,
  `POST /v1/auth/renew`, `GET|POST /v1/operators*`, and `GET /v1/operations?limit&offset&kind
  &state&target&since&until`.

## 6. Blockers

- No Rust toolchain in this workspace by default; one is installed for verification, and CI is
  the authoritative check (`rust`, `ubuntu-2204-baseline`).
- Device gate: no Android emulator or phone here, so instrumented tests cannot run.
- Real-host work needs the `baft-tunnel-lab` environment and an approved window.
- Typed jobs and remote update need the independent review ADR-0045 and ADR-0053 ask for.
