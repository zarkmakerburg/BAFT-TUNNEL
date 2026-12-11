# Android Operator — API contract and gaps

Date: 2026-12-10. Scope: Android Operator app (`android/operator-app/`) talking to the Agent API
(`src/agent.rs`) over the SSH loopback forward. This document records the contracts the app depends on,
their auth, and the gaps that block the two-Node tunnel workflow. It is the prerequisite for the
Node pairing and tunnel lifecycle slice.

## Transport and auth

- All Agent calls go to `http://127.0.0.1:<forwardedPort>` over the SSH forward. The forward target is
  always `127.0.0.1:18080` on the server. No other address is used.
- `GET /v1/health` needs no token. Every other route needs `Authorization: Bearer <token>`.
- Two credentials exist and must never be confused:
  - The Agent token (root owner). Stored in the Keystore-sealed profile. Full access.
  - An Operator session (`btops_…`), issued by `POST /v1/auth/login`. Role: viewer/operator/administrator/owner.
- `SSH connected` is never `Node online`. `Agent installed` is never `Agent authenticated`. `config saved`
  is never `tunnel running`. `command succeeded` is never `verified`.

## Routes used by the Android app

| Method | Path | Auth | Purpose |
|---|---|---|---|
| GET | /v1/health | none | port answers |
| GET | /v1/status | token/session | agent version, engine, listener, tunnel state, warnings |
| GET | /v1/host/tunnels | token/session | systemd instances on the host |
| GET | /v1/engines | token/session | discovered engine catalog (contract_version, agent_version, platform, engines) |
| GET | /v1/geo | token/session | local + peer country only (never an address) |
| GET | /v1/diagnostics | token/session | stored diagnostic report |
| POST | /v1/diagnostics | token/session | run the diagnostic tiers |
| POST | /v1/tunnel/lifecycle | token/session | start/stop/restart (confirm + idempotency_key) |
| POST | /v1/tunnel/edit | token/session | change peer host/backups |
| POST | /v1/tunnel/remove | token/session | remove (confirm_name) |
| GET | /v1/operations | token/session | durable operation ledger |
| GET | /v1/fleet/nodes | token/session | enrolled nodes + offers |
| POST | /v1/fleet/enroll/offer | token/session | open an enrollment offer |
| GET | /v1/fleet/enroll | token/session | list offers |
| POST | /v1/fleet/enroll/confirm | token/session | confirm an offer |
| POST | /v1/fleet/enroll/deny | token/session | cancel an offer |
| POST | /v1/auth/login | none (body) | operator session |
| POST | /v1/auth/renew | session | rotate session |
| POST | /v1/auth/logout | session | revoke session |
| GET | /v1/auth/whoami | token/session | identity + permissions |

## Schemas the app parses (tolerant, unknown fields ignored)

- `AgentStatusReport`: agent, version, engine, listener_accepting, tunnel, warnings.
- `HostTunnel`: instance, current, configured, agent_listen, active, sub, enabled, plus forward-compatible
  engine, service_port, tunnel_port, direction, peer, traffic, health (all null until the Agent publishes them).
- `EnginesCatalog` / `EngineInfo`: contract_version, agent_version, platform, engines with status, directions,
  security, transport, identity, platform, evidence, guided_setup, reverse, limits.
- `GeoReport`: local/peer { country, source, reason }, attribution.
- `DiagnosticsReport`: diagnostics_version, at_unix, engine, unit, tiers, highest_passed_tier, verified,
  verified_unix, next_action.
- `OperationPage` / `OperationRecord`: id, kind, target, idempotency_key, state, started/updated/duration,
  detail, result.
- `FleetList` / `FleetNode`: node_id, freshness, age_s, version, update, instances, plus forward-compatible
  display_name, country, ip, installed_engines, tunnel_count.
- `SessionGrant`, `Identity`, `OperatorAccount`, `ManagementAnswer`.

## Error handling

- HTTP 401 → unauthorized (token refused / session expired/revoked/disabled).
- HTTP 403 → forbidden (role).
- HTTP 422 → invalid request body.
- HTTP 409 → setup pending or state conflict.
- HTTP 429 → locked (retry_after_s).
- HTTP 503 → no store / service unavailable.
- Network failure → Agent did not answer on the forward (never treated as success).
- A body without the required member (tunnels/engines/tiers/operations/nodes) is not parsed → null → UI shows "unknown".

## Gaps blocking the two-Node tunnel workflow

1. **Engine install API**: only the BAFT store check exists (`guided_setup.requires`). There is no install API.
   The Engines section stays a catalog; installation claims are not made.
2. **Fleet node richness**: `GET /v1/fleet/nodes` reports node_id, freshness, age, version, update, instances only.
   Display name, country, IP, installed engines and tunnel counts are not published. The Android app keeps them null.
3. **Host tunnel richness**: `GET /v1/host/tunnels` reports instance, current, configured, agent_listen, active, sub,
   enabled. Engine, ports, direction, peer, traffic and health are not published. The Android app keeps them null.
4. **GeoIP**: `GET /v1/geo` uses an optional offline DB-IP file on the server. No online lookup. Unknown country
   stays unknown; the operator can set a manual override in the profile.
5. **Two-Node tunnel creation**: needs the pairing flow (offer/accept/approve) wired into Android plus both endpoints'
   capabilities and diagnostics. The Android wizard state model exists (`TunnelDraft`, `WizardStep`) but end-to-end
   data-plane verification is not proven by this slice.
6. **Operator owner provisioning**: initial owner account creation is not documented in code. See
   `src/operator_auth.rs` and the Agent's state directory. No default credentials are created.
7. **Durable operations**: the ledger exists and survives; interrupted operations read as `interrupted` (never success).
   The app queries `/v1/operations`; progress is a stage, never a fabricated percentage.
8. **Firewall**: status stays Unknown by design (ADR-0030, no CAP_NET_ADMIN).

## Android-side rules enforced by this slice

- Unknown/missing/null/invalid payloads parse to null, never to a fabricated default.
- Unsupported API versions / auth failures / timeouts / Agent unavailable are surfaced, never hidden.
- Node state distinguishes Connecting, Installing, Authenticating (AUTH_FAILED), Registering, Online, Offline,
  Unreachable, Agent Error (AUTH_FAILED/UNREACHABLE), and Unknown.
- A node/tunnel row without its required id/instance is dropped, never shown as a fake entry.
- Country unknown stays unknown; manual override persists in `ServerProfile.countryOverride`.
- Operation `interrupted` is never success.
