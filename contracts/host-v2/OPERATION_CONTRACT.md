# Proposed host-v2 operation primitives — Task 1C.1

Status: **proposed primitives, unavailable at runtime**. This bounded slice of Task 1 in
[PR #760](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/760) defines state vocabulary,
idempotency key grammar and immutable request binding. It is not a complete HostOperation
receipt schema or a durable execution ledger. No Agent route, helper, storage format, or v1
operation is changed.

## State vocabulary

| Wire state | Disposition |
| --- | --- |
| accepted | in_progress |
| running | in_progress |
| succeeded | terminal |
| failed | terminal |
| aborted | terminal |
| interrupted | reconciliation_required |
| partial | reconciliation_required |

Unknown state strings fail closed; v1 queued/cancelled are not silently interpreted as v2.
Only a server-authoritative succeeded receipt reports operation success, and even that does
not establish tunnel readiness. Failed and aborted are terminal outcomes, not success.
Interrupted and partial require explicit reconciliation; neither permits automatic retry,
continuation, cleanup, or a fresh key without the appropriate authorization and observations.
The disposition is a client classification, not authority to change a record. Explicit
operation-specific stages and state transitions remain subsequent contract work.

## Proposed idempotency and request binding

The key is case-sensitive, 8–64 ASCII characters from A–Z, a–z, 0–9, underscore and hyphen.
This is a proposed restrictive wire grammar, not a migration of existing v1 keys.
The scope of comparison is one authenticated stable host plus key; clients must not equate
different hosts, including two peers in the same workflow. Compare immutable target instance,
typed command, SHA-256 of the canonical request body and expected configuration revision.

- Same host and same key, all binding fields equal: same_request. Look up the original
  operation; replay its actual authorized result/status, not a new execution.
- Same host and same key with changed binding: conflict (409 in the proposed error contract).
- Same host with a different key: different_key; this is not permission for a new execution.
- Different host: different_host; no cross-host replay or comparison of authority.

The fixtures use synthetic identities and example revision strings. Identity syntax, canonical
body encoding/digest calculation, revision representation and creation preconditions are
not yet specified here. The comparison is defined only for already validated bindings.
Authorization and scope checks, durable reservation before effects, atomic conflict handling,
receipts and recovery remain essential implementation gates. A client-provided digest or
role is never authority; the future backend must calculate and validate independently.

## Shared fixtures and evidence

`operation-cases.json` contains 12 state cases, 10 key cases and 7 binding cases.
The exact same bytes are loaded by the Rust and Android JVM tests.
Run `cargo test --locked host_operation_contract::tests` and
`./gradlew :app:testDebugUnitTest --tests 'io.baft.operator.core.HostOperationContractTest'`
(from android/operator-app). The initial tests deliberately referenced absent typed models and functions. Compile-stage
RED was observed in both languages on the initial draft commit. The candidate implements
pure classification and comparison, not validation of the full binding. Behavioral GREEN
and runtime readiness remain unverified. No dependency or CI policy changes.
