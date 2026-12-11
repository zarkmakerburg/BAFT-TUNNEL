# Proposed host-v2 route policy — Task 1B

Status: **proposal, unavailable at runtime**. This is the machine-readable route/role
inventory for [PR #760](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/760),
Android specification section 9 and Linux/Android parity section 6. It is not
a route matcher, dispatcher, authorization middleware, or new management listener.

`route-policy.json` contains the 17 method/template pairs proposed in those documents.
Read routes require Viewer, diagnostic execution Operator, scoped administrative
mutations Administrator, and tunnel pairing Owner. Metadata and adoption mutations
are conservatively Administrator proposals; workflow preparation may record a
reviewed manifest, not execute an Owner-only action. The existing Rust `Role` type
and order remain authoritative.

## Workflow continuation is not an authorization shortcut

`workflow_manage` is deliberately tagged `server_owned_step` and has **no** static
minimum role. The future handler must authenticate the caller, resolve the persisted
workflow and exact step/action from server-owned state, verify target/ownership,
revision, lease and recovery scope, and apply the underlying action's current
authorization at the effect boundary. Unrecognized or unresolved state denies the
request. Do not accept an asserted minimum role, step type, action authority or
resource identity from a client as authority. A claim, renewal, release, resume or
abort must not weaken the role required by the affected operation. Owner-only pairing
remains Owner-only. Even an Owner must pass scope and state checks.

All read views require resource-level filtering, including lists, pagination,
operation details and workflow manifests. No secrets in inventory or receipts.
A static role is a necessary lower bound, never complete permission.
HTTP method, canonical path, identifier grammar, query parsing and actual privileged
helper authorization still need implementation and negative tests. Unknown methods,
routes, invalid identifiers, missing authorization or stale authority must fail
closed. The existing v1 session-role classifier and root-token semantics are not
modified; these proposed v2 paths remain unclassified. No runtime feature advertised.

## Verification

`cargo test --locked host_route_policy::tests` checks strict fixture decoding,
complete distinct method/template pairs, minimum-role classification, the dynamic
workflow restriction and unchanged v1 session-role classification. This is an
executable **contract** gate only; no runtime authorization or host safety claim.
The policy module is compiled only for tests, until actual route implementation.
No dependency or workflow changes. The full Task 1 model and request/receipt
contracts remain outstanding. The existing Task 1A error contract is tracked in #765.
