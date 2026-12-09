# ADR-0061: operator accounts, sessions and roles on the existing Agent API

Status: **Proposed** (2026-12-09). Design plus the first implementation. It authorizes no merge,
release, deployment or real-host operation. Builds on ADR-0060 (one management API), ADR-0024
(audit), ADR-0033 (panel HTTPS), ADR-0059 (Android operator app).

## Context

ADR-0060 keeps the management API as the existing Agent API. That API had exactly one credential:
the agent token, a 64-hex secret in `agent.token` (mode 0600, never overwritten), compared in
constant time on every request. A caller either had that token — and with it every route — or had
nothing. Every audit line named `api_token` plus a domain-separated fingerprint of that token.

Two consequences blocked the unified platform:

- a second person could not manage a node without holding the same root secret, and no action
  could be attributed to a person;
- the browser and the Android app had no way to hold a credential that can be revoked, expires,
  and carries a smaller authority than the root token.

The mission asks for four roles (owner, administrator, operator, viewer) with server-side
enforcement, login/logout, expiry, revocation, renewal and audit. It also rules out a second
authentication system.

## Decision

### 1. One credential check, two credential kinds

`Authorization: Bearer <value>` stays the only header. `agent.rs` resolves it once:

| Presented value | Result |
|---|---|
| the agent token (constant-time compare) | `Credential::AgentToken` — role owner, as before |
| `btops_<id16>_<secret64>` that matches a live session | `Credential::Session { operator, role, … }` |
| anything else | `401 {"error":"unauthorized","reason":…}` |

No other header, cookie or portal exists. The token keeps the exact authority it had before this
ADR, so every existing client, test and break-glass procedure keeps working, and a node with no
operator accounts behaves as it did before.

Session tokens carry a fixed prefix so they can never be confused with the agent token, and their
secret is random (`OsRng`, 32 bytes). Only `SHA-256(secret)` is stored.

### 2. Sessions

- Store: `<state_dir>/operators.json`, version 1, mode 0600, atomic replace, at most 256 KiB,
  bounded to 32 accounts and 128 sessions (revoked and expired records are dropped first).
- Lifetime: 12 h. Renewal extends it to `now + 12 h`, never past a hard limit of 7 days from
  login. `POST /v1/auth/renew` also rotates the secret, so a copied old token stops working.
- Revocation: `logout` sets `revoked_unix` on the session; disabling an account revokes all of its
  sessions; `POST /v1/operators/revoke` revokes an account's sessions without disabling it.
- Authentication failures: one answer, `401 {"error":"invalid credentials"}`, for an unknown
  account, a wrong password and a disabled account. The PBKDF2 work is done even when the account
  does not exist, so timing does not reveal it. After 5 failures the account is locked for 60 s,
  doubling to at most 15 min; the reply is `429` with `retry_after_s`.
- Password storage: PBKDF2-HMAC-SHA256, 210 000 iterations, 16-byte random salt per account.
  HMAC and PBKDF2 are implemented on `sha2`, already a dependency, and checked against the
  published PBKDF2-HMAC-SHA256 vectors and RFC 4231 case 2.
- Nothing secret is written: no password, no session secret, no password hash in a log or in a
  response. The token appears once, in the login/renew response, and nowhere else.

### 3. Roles

Ordered: `viewer < operator < administrator < owner`.

| Role | May do |
|---|---|
| viewer | read every read route: status, history, traffic, diagnostics, audit, operations, fleet nodes, desired, engines, support, update |
| operator | viewer, plus `POST /v1/verify`, `/v1/probe/run`, `/v1/diagnostics` |
| administrator | operator, plus tunnel lifecycle/edit/remove, setup plan/preflight/apply/bundle, `PUT /v1/desired`, `POST /v1/probe/consent` |
| owner | administrator, plus policies and certificates (`/v1/policy/apply`, `/v1/pki/*`), pairing approval, Fleet membership and hub provisioning, and operator accounts (`/v1/operators*`) |

The decision is one function, `operator_auth::required_role(method, path)` plus `permits`. A path
that is not classified is refused (`403`), so a route added later stays closed to sessions until
someone classifies it. The role is read from the account record on every request and never copied
into the session, so a role change applies at the next request. The last enabled owner cannot be
demoted or disabled, so a node never loses its only account manager.

`GET /v1/auth/whoami` reports the identity, the role and coarse `permissions`
(`read`/`operate`/`manage`/`accounts`/`security`). A client uses them to hide what it cannot do.
They are not a control: the server decides each request itself.

**Limits, not decoration:** the UI restrictions in `panel-react` and the Android app remain
usability only. A session token that calls a route directly gets the same `403` the UI would hide.

### 4. API additions (additive; no route renamed or retyped)

| Route | Method | Body / query | Answer |
|---|---|---|---|
| `/v1/auth/login` | POST | `{operator, password}` | `200 {kind, session, operator, role, expires_unix}`, `401`, `429` |
| `/v1/auth/whoami` | GET | — | `200 {kind, operator, role, permissions, may_approve_privileged, …}` |
| `/v1/auth/logout` | POST | — | `200 {revoked}`, `400` for the agent token |
| `/v1/auth/renew` | POST | — | `200 {session, expires_unix}`, rotates the secret |
| `/v1/operators` | GET | — | `200 {operators:[{operator, role, disabled, active_sessions, locked, created_unix}]}` |
| `/v1/operators` | POST | `{operator, role, password}` | `201`, `409` duplicate, `422` bad role/name/password |
| `/v1/operators/role` | POST | `{operator, role}` | `200`, `404`, `409` last owner |
| `/v1/operators/disable` | POST | `{operator, disabled}` | `200`, revokes sessions when disabled |
| `/v1/operators/revoke` | POST | `{operator}` | `200 {revoked_sessions}` |

`/v1/operations` gains `limit`, `offset`, `kind`, `state`, `target`, `since`, `until`; an invalid
value is `400` with the reason, not silently ignored. Records now carry `duration_s`, and detail
and result strings are redacted (`token=…`, `password: …`, `Authorization: Bearer …`) on write and
again on read, because a record written by an older build may predate the write-path redaction.

### 5. Audit

Two kinds of line now share `audit.log` (rotation unchanged, one previous generation):

- producer lines (`put_desired`, lifecycle, …) as before;
- one `api.request` line per session-backed request, with `actor {kind:"operator", operator, role}`,
  `resource "METHOD /path"` and `result "allowed" | "denied"`, plus `detail "HTTP <status>"`. A
  denied request is recorded for the agent token too.

`auth.login` (`accepted`/`rejected`/`locked`), `auth.logout`, `auth.renew` and
`operator.create|role|disable|revoke` are recorded as their own actions. A rejected login records
the attempted name only when it is a well-formed operator name; a password is never recorded.

Known limitation, recorded for the next slice: the producer lines still name the agent-token actor
because their functions do not receive the request identity yet. The requirement "the audit names
the operator and the operation" is met by the `api.request` line, which names both; folding the
identity into the producer lines is a refactor of `tunnel_lifecycle`, `tunnel_manage`,
`setup_apply` and `policy_apply` and belongs in its own reviewable change.

### 6. What is deliberately not here

- No new service, database, cookie, JWT, OIDC provider or second port. Sessions are a bounded file
  in the state directory the agent already owns; nothing listens anywhere new.
- No remote identity provider: an operator account is local to the node, like the token.
- `GET /v1/metrics` still needs the agent token. It is scraped by Prometheus over loopback, is not
  used by either client, and giving a viewer a metrics credential would widen one read path for no
  client benefit. Recorded as a known asymmetry.
- Android and `panel-react` pages are not in this change. They are the next slices and will call
  these contracts.

## Consequences

- Several people can manage one node without sharing the root token, and every request a session
  makes is attributed to a person.
- A node that wants roles must create accounts: `POST /v1/operators` with the agent token, once.
  With no accounts the node behaves exactly as before.
- The session store is one more file to back up with the state directory; it holds no recoverable
  secret (salt and PBKDF2 output only).
- A locked or disabled owner can be recovered with the agent token, which is the break-glass path
  and cannot be locked by password guessing.

## Evidence (2026-12-09, branch `feat/operator-sessions`, base `d258e3a`)

- Locally tested: `cargo test --bin baft-tunnel` (see the PR for the count), `cargo clippy
  --all-targets` clean, `cargo fmt --check` clean.
- Not tested: no device, no browser session, no real host. CI is the authoritative run.
