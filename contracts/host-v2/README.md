# Host API v2 — proposed HTTP error contract (Task 1, slice A)

This is a **proposed decoder contract**, not an available API. No v2 routes are registered by this
change. The full HostInventory, DesiredTunnel, PreparedTunnel, HostWorkflow, HostOperation,
route authorization and request envelopes remain subsequent slices of Task 1.

Source requirements: [Android specification, PR #760](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/760)
(API-01, section 9) and Linux/Android parity. Use the same fixture file in Rust and Kotlin.
V1 behavior and current management listener stay unchanged. An absent v2 route on an old
Agent is handled by capability negotiation, not by inventing a v2 error or successful response.

## Proposed wire shape

A v2 error body is an object of at most 4096 UTF-8 bytes with integer
`contract_version: 2` and a string `code`. The version must be a nonnegative
JSON integer in 0..2147483647. Quoted, fractional and noncanonical numbers are malformed.
Only `rate_limited` adds the required integer `retry_after_seconds` in 1..2147483647.
Other codes omit that field (including explicit null). Reject unknown/duplicate fields,
missing required fields, wrong JSON types, invalid JSON, unknown codes and HTTP status/code
mismatches. Reject an unsupported integer envelope version distinctly from malformed input.
A v2 error body carrying `unsupported_version` is different from an unrecognized envelope
version. Decode errors are never success or absence. Transport failures and timeouts are
client-side outcomes, not fabricated HTTP bodies.

| HTTP | Code |
| --- | --- |
| 400 | malformed_body |
| 400 | unsupported_version |
| 401 | unauthenticated |
| 403 | forbidden |
| 404 | unsupported_route |
| 409 | conflict |
| 422 | invalid_fields |
| 429 | rate_limited |

The names and 400 mapping are proposed engineering choices for review, not published runtime
behavior. No raw server exception, token, key, command or secret-bearing configuration is
included. Future structured detail fields require an explicit fixture/version decision.

## Conformance gate

`http-error-cases.json` is the shared corpus. Bodies are strings so malformed and duplicate
members can be exercised without a fixture loader normalizing them first. `expected` is
either the recognized wire code or the decoder outcome `malformed` /
`unsupported_contract_version`; expected retry information is recorded separately.

Rust: `cargo test --locked host_api::tests`.
Android (from android/operator-app): `./gradlew testDebugUnitTest --tests 'io.baft.operator.core.HostContractTest'`.

The initial test-only commit deliberately referred to the absent typed decoder.
The following implementation retains all original test cases and adds parser-boundary
cases. The decoders do not activate any route or perform authorization. Green exact-head
Rust and JVM execution remains required; no security or runtime readiness claim is made.
