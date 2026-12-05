# P2: the datagram relay suite measured before its session existed

**Status:** fixed and proved against a reproducing environment; **not** LAB acceptance and **not** a
path measurement. `transport.udp` stays `Unknown`, Reverse / UDP Reverse / Stream Resume stay
**Preview**, and no tuple becomes `measured`.

| | |
|---|---|
| Finding | one **High** CI-reliability defect, test-only |
| Reproduced | **yes** (2-core CI runner in production; 3 of 5 runs under the reproduction condition locally) |
| Fixed in | `src/udp_relay.rs` (test harness), `.github/workflows/phase1-rust.yml` (failure diagnostic) |
| Product code changed | none |
| Claim boundary | CI + local stress simulation only; real loss, reordering, PMTU and NAT rebinding remain **UNKNOWN** |

## 1. What failed

`main` `f2131ad6dc42ff5059c3aa82eb82af37cb384fa4` (merge of PR #665) failed `phase1-rust` run
[47567864438](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47567864438), job
`udp-carrier` (job `145823638016`), step 7 "Run the datagram relay tests (real flow expiry and
end-to-end relay)", exit **101**. Every other job in that run was green, and the identical tree had
passed the same step on the PR head (run 47566576794, attempt 1). Steps 1-6 succeeded and 8-10 were
skipped, so the failure came from the `cargo test` invocation, not from the `grep` assertions or the
`tee`/`pipefail` pipeline.

The failing test was not named anywhere a non-owner could see it:

- the check-run annotations endpoint for the job carries exactly one entry, the step's
  `"message": "Process completed with exit code 101."`, with no test name;
- `gh` is not installed in this environment, and the unauthenticated job-log endpoint answers
  `403 Must have admin rights`;
- the workflow uploaded no log on failure (that is now fixed, see §5).

The per-step log endpoint did return a signed URL for step 7, and it names the failure exactly:

```
thread 'udp_relay::tests::simulated_loss_and_jitter_preserve_surviving_datagrams_exactly' panicked at src/udp_relay.rs:3241:9:
no datagram survived a 33% simulated drop; the carrier is not moving application data
test result: FAILED. 20 passed; 1 failed; 0 ignored; 0 measured; 720 filtered out; finished in 4.07s
```

One test of twenty-one, in 4.07 s — the suite itself was healthy; a single assertion inside it was
timing-dependent.

## 2. Root cause

Two facts compose into the defect:

1. **The forwarding plane connects on demand, and parks its receive loop while it does.**
   `src/udp_relay.rs:1383-1395`: the first datagram finds `session == None`, is **dropped** (the
   product's documented "no queue, no retry" behaviour), and the loop `await`s
   `connect_session(…)` — the whole QUIC handshake — before it reads anything else.
2. **The test measured before that handshake could have finished.**
   `simulated_pair()` sleeps a fixed **150 ms** after spawning the serving and forwarding planes, and
   `simulated_loss_and_jitter_preserve_surviving_datagrams_exactly` then sent its whole 120-datagram
   burst 1 ms apart and collected replies for a fixed **2.5 s** window
   (`src/udp_relay.rs:3216-3241`).

On an idle machine the on-demand session is up well inside 150 ms and the burst reaches an
established session. On the CI runner the path is also lossy by construction (one packet in three
dropped, one in four delayed 8 ms, in **both** directions), so handshake packets are dropped too and
the handshake needs one or more retransmission timeouts. If the session came up after the 2.5 s
collection window closed, every one of the 120 datagrams was read after the test had stopped
listening — `seen` stayed empty and the assertion fired with the message above. Nothing was corrupted
and nothing was lost by the plane that the plane promises not to lose; the measurement started too
early and stopped too early.

So the assertion was not wrong about the product; it was asked a question before the product had a
session to answer it with.

## 3. Reproduction

The shipped impairment (1 in 3 dropped, 1 in 4 delayed 8 ms) never reproduced locally — 15 plain
runs, 25 runs pinned to 2 CPUs with six busy loops, and 12 runs at `--test-threads=21` under the same
load were all green, because a 4-vCPU idle machine establishes the session in milliseconds. The
defect is a *ratio* between handshake duration and the test's fixed windows, so the reproduction
raises the loss until that ratio crosses over, exactly as the CI runner did by accident:

```sh
# in src/udp_relay.rs, only inside simulated_loss_and_jitter_preserve_surviving_datagrams_exactly:
#   drop_every: 3 -> 2, delay_every: 4 -> 1, delay: 8 ms -> 40 ms    (scaffold, not shipped)
cargo test --locked --features udp-carrier \
  udp_relay::tests::simulated_loss_and_jitter_preserve_surviving_datagrams_exactly -- --exact
```

Before the fix: **3 of 5 runs failed**, each with the CI's own message
(`no datagram survived a 33% simulated drop; the carrier is not moving application data`) after
2.99-3.06 s. That is the same failure, at the same assertion, by the same mechanism.

Note for reviewers: `cargo test <filter> -- --exact` needs the **full** path
(`udp_relay::tests::<name>`); a partial name silently runs zero tests and prints
`test result: ok. 0 passed`, which is why the workflow greps for per-test `... ok` lines.

## 4. Fix

Test-only, in `src/udp_relay.rs`:

- **`wait_until_the_plane_is_carrying(pair, sentinel, size, budget)`** retries a sentinel datagram
  (sequence `u32::MAX`, outside the measured range) and returns as soon as its exact echo arrives,
  giving up after a 20 s budget with its own explicit message. This is readiness by observation: one
  echo proves a session *and* a flow exist. Retrying here is the caller's decision — the carrier
  never retransmits, which is the property the same test asserts.
- **The burst is sent only after that point**, so the measured datagrams travel over an established
  session and exercise loss on application data, which is what the test is about.
- **The collection loop ends on quiet, not on a clock**: it stops after 400 ms with no new datagram
  once something has arrived, and gives up at a 10 s hard cap (or 5 s if nothing ever arrives). A
  slow machine is no longer punished for being slow, and a plane that carries nothing still fails in
  bounded time.
- The sentinel is skipped when recording, so it cannot be counted as a duplicate or as part of the
  burst.
- The empty-`seen` message now says the plane had *already* carried one datagram
  ("no datagram survived the simulated drop even though the plane had already carried one"), which
  distinguishes "the carrier stopped" from the old message's ambiguity.

Every real assertion is unchanged: byte-exactness of survivors, no duplicates, `dropped() > 0`,
`forwarded() > 0`, `!seen.is_empty()`, `seen.len() < SENT`, and `forwarded > 0 && received >=
forwarded` on the serving plane. No timeout was padded to hide a defect, and no assertion was
loosened or skipped.

## 5. Failure diagnostic in the workflow

`.github/workflows/phase1-rust.yml`, `udp-carrier` job: the relay-test step already writes
`udp-relay-tests.log` through `tee`, and it now uploads that file on failure as the artifact
`udp-relay-tests-failed` (`if: failure()`, 7-day retention, same pinned `upload-artifact` SHA the
benchmark step uses). A red job now carries the failing test name and assertion text; without it,
`f2131ad` reported only `exit code 101`.

## 6. Regression proof

Environment: 4 vCPU container, `rustc 1.88.0`, `cargo` locked, `--features udp-carrier`; load
generator `yes` pinned with `taskset` alongside the test process.

| Run | Condition | Result |
|---|---|---|
| fixed test, shipped impairment | 5 runs | **5/5 pass** (1.24-1.48 s each) |
| fixed test, reproduction impairment (§3) | 15 runs | **15/15 pass** (0 failures; the same code failed 3/5 before) |
| full `udp_relay::tests::` suite | 15 runs, `taskset -c 2,3` + six busy loops, `--test-threads=21` | **15/15 pass** |
| before the fix, same loaded suite | 25 runs at default threads + 12 at `--test-threads=21`, 6 busy loops, 2 CPUs | all green (does not reproduce; recorded for honesty) |

The reproduction impairment in §3 is a scaffold and is **not** in the shipped test: the shipped test
keeps its documented 1-in-3 / 8 ms characterisation. The scaffold's role is to hold the ratio that
CI hit by accident steady enough to prove the fix, and anyone can repeat it with the two-line change
and the command in §3.

## 7. Why no product change

The on-demand connect and the dropped triggering datagram are the plane's documented promise
(`no queue, no retry`), and the "no session yet" counter (`dropped_no_session`) exists precisely to
make that visible. Queueing datagrams across the handshake would be a product behaviour change with
its own decision record, and nothing in this failure says the product is wrong: on the CI run the
plane behaved exactly as documented, and the test simply asked its question before a session existed.
Recorded, not changed:

- **P2-U1 (Low, not fixed):** while `connect_session` runs, the forwarding plane's receive loop is
  parked, so datagrams arriving during a handshake wait in the kernel socket buffer. With the
  documented 1200-byte ceiling and a normal receive buffer this is harmless for the sizes the plane
  accepts, but a burst large enough to overflow that buffer would be dropped by the kernel and
  counted by neither side. Nothing in this pass measured that boundary; it stays **UNKNOWN**.

## 8. Boundaries

- **CI evidence:** the failure and its naming (§1) are the real runner's, on exact `f2131ad`.
- **Local stress evidence:** §3 and §6 are a **simulated** lossy path on loopback plus CPU
  contention. They reproduce the *scheduling* defect; they are not a path measurement.
- **Two-host LAB:** real-path loss, reordering, PMTU black holes and a real NAT 5-tuple rebind remain
  **UNKNOWN** here, as they were before this pass. Nothing in this document is LAB acceptance, a
  Stable/Production claim or an independent review.
- Reverse, UDP Reverse and Stream Resume remain **Preview**; `transport.udp` remains `Unknown`.

## 9. Reviewer commands

```sh
cargo fmt --check
cargo test  --locked --features udp-carrier udp_relay::tests::
cargo clippy --locked --all-targets --features udp-carrier -- -D warnings
# readiness is now observable, not timed: run the suite under contention and it must stay green
for i in 1 2 3 4 5 6; do taskset -c 2,3 yes > /dev/null & done
for i in $(seq 1 15); do
  taskset -c 2,3 cargo test --locked --features udp-carrier udp_relay::tests:: -- --test-threads=21 || break
done
pkill -f '^yes$'
```
