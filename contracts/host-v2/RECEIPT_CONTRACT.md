# Proposed host-v2 per-host operation receipt — Task 1C.2

**Proposed decoder; unavailable at runtime.** Depends on the operation primitives in
[#767](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/767) at
`0f2ba2f0ac22694934fededabfcf098216426c75`. Source: Android specification section 9, Linux/Android parity section 6,
and Task 1 of #760. This slice covers only tunnel.prepare and tunnel.commit receipts
with known request binding. Discovery without a locally known binding, remaining commands,
durable state transitions, helper enforcement, pair aggregation and live observations
are subsequent work. No production routes or ledger writes.

## Envelope and scope

The UTF-8 JSON object is bounded to 8192 bytes and version 2. Require all fields,
including explicit nullable resource_receipt. Reject unknown or duplicate keys at
every object level, wrong types, malformed JSON and unsupported enum values. No free
text, private keys, tokens, arbitrary evidence payloads or client-asserted permissions.

- operation_id and workflow_id: nonempty safe opaque ASCII identifiers, up to 128
  characters from letters, digits, underscore, hyphen, dot and colon; no path use.
- binding: reuse the Task 1C.1 fields; same exact host, target instance, command,
  idempotency key, body_sha256 and expected_revision as trusted request context.
  Use the existing 8–64 ASCII key grammar and 64 lowercase hex characters for digests.
  Host, target and revision identifiers use the same bounded safe opaque identifier
  grammar in this proposal; actual host identity and revision authority remain
  separate implementation requirements. Supported commands in this slice are
  tunnel.prepare and tunnel.commit only.
- state: exactly the seven Task 1C.1 states; never translate a receipt to tunnel readiness.
- stage: accepted, preflight, stage_resources, apply, verify, record_outcome, reconcile.
  This is proposed vocabulary, not a complete command-specific transition table.
- accepted_unix and updated_unix: nonnegative signed 64-bit integer seconds,
  updated >= accepted. No claims of synchronized host clocks or current health.
- evidence: distinct allowlisted tags preflight_checked, resource_observed,
  rollback_observed. These are recorded observations, not proof of present health.
- recovery_actions: distinct allowlisted hints refresh, inspect, resume, abort.
  Hints confer no authority. The future handler independently rechecks role,
  ownership, revision and lease before any effect.
- resource_receipt: null or a strict typed object with target_instance, kind
  (staged/configured), observed_revision and resource_sha256. Target must match the
  binding, observed revision is bounded opaque text and resource digest is 64
  lowercase hex. Succeeded requires a non-null receipt of the matching command's
  kind (prepare = staged, commit = configured). A partial receipt is not success.
  No resource paths or secret material. A staged or configured digest is not a
  reachability or integrity attestation.

## HTTP and expected context

For reads of a known operation, require HTTP 200 and an exact expected operation ID.
All seven actual recorded states may be returned. For mutation replies, HTTP 202
requires accepted/running and a nonempty operation ID, and HTTP 200 requires
succeeded/failed/aborted (recorded terminal outcome, not unconditional success).
A new submission may lack a locally known operation ID; it still has an exact trusted
workflow and binding. A replay with a known ID must match it. Interrupted/partial
are available through a detail read; the mutation caller must reconcile rather than
blindly retry. Other HTTP statuses are handled by the separate error contract.
No null or unknown outcome may be substituted as success. Expected context is
supplied by the authenticated client workflow, never inferred from the response.
These status and field choices are proposed wire decisions, not runtime authority.

## TDD

`receipt-cases.json` contains 90 shared cases (17 accepted projections,
73 rejected), with JSON bodies stored as strings so malformed and duplicate
fields remain testable. Both languages load exactly the same bytes via the existing
Gradle test-resource configuration. The original 59 cases are unchanged. Compile-stage RED was observed in both
languages before implementing the candidate decoder. Added negative cases cover
nested sequences, escaped duplicate keys, numeric coercion and field presence.
Eight additional boundary cases cover signed 64-bit timestamp endpoints, exact
128-byte identifiers, escaped key equivalence, 8192/8193-byte body limits,
required nullable-field presence, exponent tokens and escaped resource duplicates.
The prior 82-case candidate `b5f72fe998a8e87625a3d54eacf60ddf2f0de070`
passed all six CI workflows. The expanded 90-case candidate still requires
exact-head behavioral verification. Run
`cargo test --locked host_operation_receipt::tests` and
`./gradlew :app:testDebugUnitTest --tests 'io.baft.operator.core.HostOperationReceiptTest'`
from android/operator-app. Prior Task 1C.1 fixtures and tests remain unchanged.
No dependency, workflow policy, live authorization or production changes.
