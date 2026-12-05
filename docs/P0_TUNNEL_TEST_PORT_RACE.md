# P0: the tunnel test harness lost its own ports (2026-12-05)

**Scope: test harness only. No product behaviour changed, no assertion was weakened, and nothing
here is LAB evidence.**

## Symptom on `main`

Run [47545126903](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47545126903) (head
`168ed8266e49c6adb352938e9e4670e39f17e98c`, the Fleet Hub PR's last verification run) failed its
`rust` job in `Run focused Rust tests` on two tests, while the other four runs of the same SHA passed:

| test | failure |
| --- | --- |
| `tunnel::tests::reverse_tunnel_carries_user_traffic_to_the_dialing_service_node_and_recovers` | `src/tunnel.rs:4414:70` — `called Result::unwrap() on an Err value: Os { code: 111, ConnectionRefused … }` (the connect to the ingress port) |
| `tunnel::tests::direct_stall_is_detected_within_the_documented_bound_and_a_slow_path_survives` | `src/tunnel.rs:3680:9` — `assertion left == right failed: one dial per established tunnel, left: 2, right: 1` |

Both passed on the rerun of the same job, so the failure was scheduling, not the code under test.

## Root cause: reserved-then-dropped ports

Four harness sites allocated an address by binding `127.0.0.1:0`, reading the port, closing the
listener and letting `serve()` bind that port later:

```rust
let reservation = TcpListener::bind("127.0.0.1:0").await.unwrap();
let address = reservation.local_addr().unwrap();
drop(reservation);                    // <- the port is free for everyone now
let task = tokio::spawn(serve(options_with(address)));
```

Between the drop and `serve`'s bind, any other test (or any other process on the machine) can take
that port. It is not a rare coincidence: Linux's ephemeral allocator hands out ports in roughly
increasing order, so the port just released is one of the first a concurrent `bind(0)` receives.

Consequences, matching both failures:

- **Reverse tests** — `serve` binds the ingress listener first; if the ingress port was taken, the
  bind fails, `serve` returns `Err` inside a spawned task nobody reads, the tunnel listener is never
  bound, the readiness loop runs out and the next statement panics: `connect(ingress).unwrap()` →
  `ConnectionRefused`. That is exactly the CI line.
- **Direct test** — if the server's listen port was taken, the dial cannot reach the server; the
  supervisor redials the simulated link, so `link.accepted()` becomes 2 while the test's
  "one dial per established tunnel" assertion expects 1. (The observed CI signature; the local
  reproduction below produced the reverse one deterministically, the Direct one was not reproduced
  and is treated as *consistent with* this cause, not proven.)

## Reproduction

Instrumented for the duration of the investigation (the instrumentation is not in the change): `serve`
printed a line when either bind failed. A port-contending process bound and released ephemeral
loopback ports in a tight loop while four copies of the tunnel test module ran with
`--test-threads 8`.

Pre-fix, one of four module runs failed:

```
SCAFFOLD bind_failed ingress 127.0.0.1:26102: Address already in use (os error 98)
test tunnel::tests::reverse_tunnel_carries_user_traffic_to_the_dialing_service_node_and_recovers ... FAILED
thread '…reverse_tunnel…' panicked at src/tunnel.rs:4426:70:   (4414 before the instrumentation)
```

## Fix

The tests bind the listener themselves and hand it to the server; nothing else changed:

```rust
let listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
let address = listen.local_addr().unwrap();
let task = tokio::spawn(serve_versioned_prebound(options, PROTOCOL_V1, Some(listen), None));
```

`serve_versioned_prebound(options, protocol_version, prebound_listen, prebound_ingress)` is
`serve_versioned` with an optional already-bound listener for each side; the product always passes
`None` and binds from its configuration, exactly as before. Converted sites: `direct_server`, the
reverse end-to-end test, the reverse ingress-wait test and the reverse failover test. The failover
test's deliberately *dead* address still comes from a reservation (nothing listens there by design)
and is unchanged.

No retry, sleep, skip or relaxed assertion was added; `direct_stall…` still requires exactly one dial.

## Evidence (local, Ubuntu, 4 cores, `1.88.0`)

| what | command | result |
| --- | --- | --- |
| pre-fix, port pressure | 4 × `cargo test --bin baft-tunnel tunnel::tests --test-threads 8` + port contender | 1 failed run in 4 (the reproduction above) |
| post-fix, same pressure | same | **4 of 4 runs green** (36/36 tests each), repeated once more: **8 of 8 green** |
| post-fix, targeted | 40 × the reverse end-to-end test alone + port contender | no `ConnectionRefused`; 3 failures, all a different signature (below) |
| pre-fix, targeted (control) | 40 × the same test | 3 failures, the same `ConnectionReset` signature |
| formatting / lints | `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` | clean |

## Open finding, not fixed here: a visitor reset during reverse recovery

The 40-run samples show a **separate** pre-existing behaviour, unchanged by this fix (3 of 40 both
before and after): right after the service node restart step, a user connection to the ingress is
occasionally accepted and then reset by the peer (`src/tunnel.rs:4451`, `ConnectionReset`). In a real
deployment this is a visitor that attaches to a session that is being replaced. It sits in the
Reverse (ADR-0021) Preview lane and is not addressed by this change; whether the ingress should hold
and retry such a visitor is a product decision with its own acceptance criteria. It is listed as
**UNKNOWN / open**, not as fixed.

## Reviewer commands

```bash
# formatting, lints, the two affected areas
cargo +1.88.0 fmt --all -- --check
cargo +1.88.0 clippy --locked --all-targets -- -D warnings
cargo +1.88.0 test --locked --bin baft-tunnel reverse_ -- --nocapture
cargo +1.88.0 test --locked --bin baft-tunnel direct_stall_is_detected -- --nocapture

# the race itself: hold a port contender open while the module runs
python3 - <<'PY' &
import socket, time
end = time.time() + 180
while time.time() < end:
    try:
        s = socket.socket(); s.bind(("127.0.0.1", 0)); s.close()
    except OSError:
        pass
PY
for i in 1 2 3 4; do
  target/debug/deps/baft_tunnel-* tunnel::tests --test-threads 8 > /tmp/mod-$i.log 2>&1 &
done; wait; grep -h "test result" /tmp/mod-*.log
```

## Residual risk and what stays UNKNOWN

- The fix removes the *port ownership* race; it does not make the tunnel tests timing-insensitive.
  Under deliberate oversubscription (six module copies at `--test-threads 8` on four cores) three
  load-sensitive forwarding tests time out — identically before and after this change (6 of 6 runs
  pre-fix), which is a property of the stress harness, not of the code.
- The CI-side effect is unproven until the mandatory gates run on this change; the local samples
  above are the evidence available before that.
- Two-host LAB, real-path timing and every Reverse/UDP Reverse/Stream Resume acceptance item remain
  **UNKNOWN**; those lanes stay Preview.
