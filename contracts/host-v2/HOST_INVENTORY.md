# HostInventory for a known host (Task 1E)

This proposed read contract extends the [engine inventory](ENGINE_INVENTORY.md)
for [Task 1 of #760](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/760).
The [shared examples](host-inventory-cases.json) start with an empty inventory
and a five-instance inventory. The Rust and Android decoders register no
routes, open no sockets and make no changes to v1.

## Trust and compatibility

Supply two **local** contexts, one captured at dispatch and one at consumption.
They contain the nonempty profile ID, the independently authenticated stable
host ID and a nonnegative connection generation. Changing credentials, endpoint
or connection must advance the generation. The caller must take a fresh
snapshot before publishing a result. Even identical addresses, profile names
or host names cannot establish identity.

The decoders accept only HTTP 200 on matching contexts with an exact host ID
match. All other inputs yield no inventory. The caller retains transport and
HTTP outcomes separately, including the [proposed error mapping in #765](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/765).
A 404 alone cannot establish compatibility. A positively identified v1-only
Agent retains its limited current-instance behavior. An unusable response
cannot justify installation, adoption or overwriting data.

## Proposed wire fields

One UTF-8 object of at most 65,536 bytes. A compact full page with the longest
identifiers can exceed 32 KiB. Every field is required, including nullable
members. Reject extra or repeated keys, positional arrays for objects, numeric
coercion and unknown enum values. Times are nonnegative signed 64-bit Unix
seconds. Opaque identifiers use the [receipt grammar](RECEIPT_CONTRACT.md).

| Field | Meaning and checks |
| --- | --- |
| `contract_version`, `host_id`, `observed_unix`, `platform`, `engines` | Same five top-level fields as Task 1D, version 2. The standalone projection retains its 4096-byte limit. |
| `agent_version` | Same display label grammar as engine versions. |
| `metadata` | Opaque `revision`, `display_name` and explicitly nullable `country_override`. The latter accepts two uppercase ASCII letters as a code shape only. |
| `capabilities` | Distinct [proposed route IDs from #766](https://github.com/zarkmakerburg/BAFT-TUNNEL/pull/766), including `host_inventory`. Each action still requires separate authorization. |
| `total`, `instances` | Total visible to the caller in 0–2147483647 and exactly the first `min(total, 32)` visible rows. Derive `truncated` from the count. Missing items on a truncated page have unknown status. |

Display names use at most 128 UTF-8 bytes. Reject controls, line and paragraph
separators and directional embeddings, overrides and isolates. A name cannot
consist only of Unicode whitespace, soft hyphens, Arabic letter marks,
U+200B–U+200F, word joiners or byte order marks. Persian text can contain
a zero-width non-joiner. Display names never determine identity.

## Instance evidence

- `instance` is unique and matches `[A-Za-z0-9][A-Za-z0-9_-]{0,62}`.
  A non-null `agent_listen` must be a unique canonical numeric IPv4 loopback
  address and port, or `[::1]:PORT`. Ports are decimal 1–65535 without leading
  zeroes. Null means no validated endpoint. Never guess port 18080. No
  endpoint is an instruction to connect or an authentication result.
- `state` is `setup`, `unknown` or `configured`. Only configured rows carry
  a non-null `config` and may have a non-null `last_verified_unix` no later
  than the observation. This records a historical check, with no present
  reachability or health guarantee.
- A config includes opaque `revision` and `tunnel_id`, the recorded
  `config_sha256` and explicitly nullable `observed_sha256`. Digests are
  exactly 64 lowercase hex characters. Compare them to derive `match`,
  `changed` or `unknown` when the live observation is absent. Managed writes
  must independently re-read current evidence.
- `peer_host_id` and `peer_instance` are both null for an unpaired row or both
  present with a different host ID and a valid instance. One row cannot prove
  reciprocal pairing. The configured `engine` may still be recorded when its
  current installation is missing or unknown.
- `engine` is `tcp-tls`, `noise-tcp` or `baft`. All allow `direction` of
  `direct`. Only `tcp-tls` allows `reverse`. The human `role` is `entry` or
  `service`. Both `user_port` and `transport_port` are 1024–65535.
  `service_port` is 1–65535. Equal numbers alone do not prove a bind conflict.

## Verification and next boundary

Run `cargo test --locked host_inventory::tests` from the repository root and
`./gradlew :app:testDebugUnitTest --tests 'io.baft.operator.core.HostInventoryTest'`
from `android/operator-app`. The 100 shared inputs cover 11 accepted and 89
rejected reports. Both suites separately check a full page, truncation,
stale contexts, digest comparisons and the UTF-8 body boundary.

First-contact identity, the authenticated producer, resource filtering, safe
adoption, pagination beyond the first page, and UI integration still require
separate implementation and evidence. No management operation is enabled.
