# Proposed host-v2 engine inventory (Task 1D)

[Task 1 in #760](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/760)
requires one interpretation of installation facts on Linux and Android. This
projection covers the engine portion of HostInventory for a **known host**.
It defines no endpoint. The full `GET /v2/host` envelope, authenticated
first discovery, instance data and engine maintenance are still pending.
Existing v1 clients and `/v1/engines` are unchanged.

## Example

A host can report both embedded engines and an unreadable external store.
The caller must preserve that uncertainty.

```json
{
  "contract_version": 2,
  "host_id": "node:a1",
  "observed_unix": 142,
  "platform": "linux-amd64",
  "engines": {
    "tcp-tls": "bundled",
    "noise-tcp": "bundled",
    "baft": {
      "state": "unknown",
      "version": null,
      "artifact_sha256": null
    }
  }
}
```

## Validation

- Require HTTP 200, at most 4096 UTF-8 bytes and one JSON object. Every
  member shown above is required. Reject duplicates, unexpected fields,
  alternative array forms, coerced values and unsupported contract versions.
- Match `host_id` exactly against the caller's independently authenticated
  host ID, using the [receipt identifier grammar](RECEIPT_CONTRACT.md).
  The response cannot establish its own identity.
- Require integer `contract_version` 2 and a nonnegative signed 64-bit
  `observed_unix` in seconds. Observation time alone establishes no freshness.
- Require all three keys in `engines`. Each built-in engine can report
  `bundled` or `unknown`. Only the external engine carries artifact details.

| Platform | Allowed BAFT states |
| --- | --- |
| `linux-amd64` | `installed_verified`, `absent`, `incompatible`, `verification_failed`, `unknown` |
| `linux-arm64` or `other` | `unsupported_platform`, `unknown` |
| `unknown` | `unknown` |

The [store](../../src/engine_store.rs) currently supports the
[Linux amd64 artifact](../../release/engine-manifest.json). Only
`installed_verified` carries a version and digest. Require a display label
matching `[0-9][A-Za-z0-9.+_-]{0,63}` and exactly 64 lowercase hex characters.
Every other state requires explicit nulls for both fields. The decoder checks
the shape of the Agent's report. Verifying the installed bytes against a
trusted manifest is the producer's responsibility.

An invalid or unavailable report yields no inventory. Only an explicit
`absent` conveys absence. A legacy Agent, an unreadable store, a failed
verification or an unsupported platform cannot justify an automatic install.
Installation, direction support, pairing capability, permissions and live
readiness are separate facts.

## Shared checks

[The fixture](engine-inventory-cases.json) contains 80 cases with 12 complete
expected projections and 68 rejected inputs. JSON bodies are strings to retain
duplicate keys and malformed input. Both suites also check the 4096/4097-byte
boundary. The receipt suite exercises the same object readers and ID rules.

- From the repository root run `cargo test --locked host_engine_inventory::tests`
  and `cargo test --locked host_operation_receipt::tests`.
- From `android/operator-app` run `./gradlew :app:testDebugUnitTest --tests 'io.baft.operator.core.Host*'`.
