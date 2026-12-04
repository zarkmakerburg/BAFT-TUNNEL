# Why the profile rows lose bulk goodput: the window, not the scheduler

**Status:** settled by measurement on the two-host LAB (2026-11-29, runs 46162584930, 46191377089, 46193988047, 46195286238, 46200111380, 46201359808, 46206096442 and 46206193512, LAB evidence; §3b isolates the scheduler's quantum at the 2 MiB window, §3c measures the second engine ADR-0031 puts in scope, on the same path beside its noise-free twin). The cost is the documented consequence of bounding in-flight bytes with the per-stream Yamux window — **not** a defect in the scheduler, the arbitration or profile resolution. It is a product-level limit that keeps every profile row unusable for bulk traffic on a path with ~100 ms round-trip time, and it is recorded as such.
**Item:** TP-2.2 (#232) mechanism follow-up; TP-3.2 (#234) / TP-3.3 (#235) / TP-3.4 (#236) / TP-3.5 (#237) per-tuple records.
**Authority:** [ADR-0031](ADR-0031-adaptive-traffic-policy-pack.md) decisions 4, 10, 13, 14, 15 and 19; [ADR-0048](ADR-0048-policy-queues-and-scheduler.md) decision 4 and its "what would change it" note.

## 1. The question this answers

Run [46150559605](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46150559605) measured the five profile rows on the LAB path at 1.82 / 1.80 / 1.86 / 3.47 / 13.04 MiB/s against a control of 19.44 MiB/s on the same pair, the same window of time and the same 128 MiB flow. Every row there changes three parameters at once (window, quantum, cap), so that run could not say **which** parameter caused the cost. Three causes were plausible:

1. **in-flight bytes** — the row's window is below the path's bandwidth-delay product, so the sender is idle waiting for window updates;
2. **arbitration** — one grant per chunk through the deficit-round-robin arbiter adds gaps on the wire;
3. **quantum/cap size** — a 2 KiB quantum needs 8× as many grants as 16 KiB, and a small per-flow cap could throttle a single flow.

## 2. What was measured

Run [46162584930](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46162584930) on `main` `993b0f17d64d863a4d514b82763d2d5a979362ea` (`success`, all steps; binary `302204a43e23fecf996dd6a8d51a902d217b10f858711d6eae160826f2e42a92`, built from that commit with `--features policy-pack`). Eleven arms on the same two hosts, one 128 MiB byte-exact bulk flow each plus 64-byte echo round trips sampled only inside the bulk window. Ten of the eleven are *pairs*: the same window with no scheduler beside the row that uses it, so each cause has its own control.

- `window/<bytes>` runs `BAFT_TUNNEL_POLICY_PACK=window-cap:<bytes>` with **no** `policy.profile` — the window alone, no arbiter.
- `sched/<quantum>/<cap>` runs the switch's scheduler at the default window, and `policy.profile` names one of the five rows — both with the arbiter, at the same window.
- Every arm that used the switch printed its own engagement line on **both** hosts (`profile=none … mechanism=window-cap|sched` for the mechanism arms, `profile=<row>` for the profile arms); the control printed nothing. `POLICY_LAB_RESULT result=pass arms=11 control=off profile_arms=5 mechanism_arms=5`, `POLICY_LAB_HOST_CLEANUP=PASS`, `POLICY_LAB_FW_DRIFT result=none baft_fw_rules=0` on both hosts, `E2E_REMOTE_TMP_CLEANUP` pass on both.

| arm | window | quantum / cap | sink goodput | interactive p50 | p95 | samples | window ÷ goodput |
|---|---|---|---|---|---|---|---|
| control (pack off, product default) | 4 MiB | — | **18.07 MiB/s** | 144,253 µs | 279,155 µs | 31 | 0.221 s |
| `window/262144` | 256 KiB | — | **1.83 MiB/s** | 109,320 µs | 140,716 µs | 414 | 0.137 s |
| `sched/16384/65536` | 256 KiB | 16 KiB / 64 KiB | **1.78 MiB/s** | 110,552 µs | 147,751 µs | 422 | 0.140 s |
| `balanced/1` | 256 KiB | 16 KiB / 64 KiB | **1.31 MiB/s** | 132,143 µs | 249,188 µs | 480 | 0.190 s |
| `gaming/1` | 256 KiB | 4 KiB / 16 KiB | **1.76 MiB/s** | 109,764 µs | 150,314 µs | 426 | 0.142 s |
| `trading/1` | 256 KiB | 2 KiB / 8 KiB | **1.79 MiB/s** | 109,212 µs | 145,479 µs | 422 | 0.140 s |
| `window/524288` | 512 KiB | — | **3.62 MiB/s** | 109,367 µs | 135,975 µs | 210 | 0.138 s |
| `streaming/1` | 512 KiB | 32 KiB / 128 KiB | **3.59 MiB/s** | 110,546 µs | 152,134 µs | 210 | 0.139 s |
| `window/1048576` | 1 MiB | — | **6.54 MiB/s** | 111,284 µs | 159,605 µs | 112 | 0.153 s |
| `window/2097152` | 2 MiB | — | **10.07 MiB/s** | 140,875 µs | 238,132 µs | 61 | 0.199 s |
| `bulk/1` | 2 MiB | 64 KiB / 256 KiB | **12.62 MiB/s** | 113,457 µs | 151,978 µs | 55 | 0.158 s |

Every arm moved 128 MiB that the sink hashed byte-exact and cleared the 20-sample floor inside the bulk window.

## 3. What the numbers say

**The window sets the goodput; nothing else does.** At a fixed window, with and without the arbiter:

| window | no scheduler | with scheduler | difference |
|---|---|---|---|
| 256 KiB | 1.83 | 1.78 (`sched`), 1.76 (Gaming), 1.79 (Trading) | −2.7% / −3.8% / −2.2% |
| 512 KiB | 3.62 | 3.59 (Streaming) | −0.8% |
| 2 MiB | 10.07 | 12.62 (Bulk) | +25% (see below) |

**The quantum and the cap do not move the result.** Three rows hold the window at 256 KiB and differ eightfold in quantum and cap — 16 KiB/64 KiB, 4 KiB/16 KiB, 2 KiB/8 KiB — and their goodput sits inside a 1.7% band (1.76-1.79). Trading's deliberately tiny 2 KiB quantum is not slower than Balanced's 16 KiB on this path; whatever it costs in CPU per byte (the simulated harness measured ~4.4×, TP-3.3) does not show up as delivered bytes.

**The throughput is window divided by one window cycle**, and that cycle is a fixed time: 0.137 s at 256 KiB, 0.138 s at 512 KiB, 0.153 s at 1 MiB, 0.199 s at 2 MiB, 0.221 s at 4 MiB. Up to 512 KiB the cycle is flat (137-142 ms, within 3%) against a loaded interactive p50 of ~109 ms, i.e. the sender gets one window's worth of bytes across per round trip. That is exactly what an in-flight bound does: bytes per second = bytes in flight ÷ time to acknowledge one window. Above 512 KiB the cycle lengthens, so efficiency falls — the shared path, not the pack, starts to be the limit.

**The control is that same law at 4 MiB**, which is why the unmanaged path is ~10× faster: 4 MiB ÷ 0.221 s ≈ 18 MiB/s. The rows are not slow in some separate way; they are the product of a smaller numerator.

**Two arms sit outside their partner by more than noise, and are recorded rather than explained away.** `balanced/1` delivered 1.31 MiB/s where its identical twin `sched/16384/65536` delivered 1.78 in the same run, with a p50 of 132 ms against 110 and a p95 of 249 ms against 148: the path was worse during that one 98-second arm (its own 128 MiB took 97.8 s). `bulk/1` beat `window/2097152` by 25% while the window-only arm's p50 was *higher* (140.9 ms against 113.5), the same signature — the window-only arm ran on a slower path window. Neither gap has a mechanism behind it that the data supports; both are consistent with run-to-run path variance on shared hosts, which is why no row is ranked by this run.

## 3a. Three runs, the same arms, and the spread between them

The first run derived the window cycle from goodput ÷ window, which cannot separate a path round trip from a queueing delay the pack itself adds. Run [46191377089](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46191377089) added a probe-only `idle-RTT` arm to measure it; runs [46193988047](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46193988047) and [46195286238](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46195286238) then repeated **the same seven arms on the same pair in the same configuration** — `size_mib=128`, `probes=20`, the same binary `1b5f96a81b34f0b192f008abb139c4e811a5c65514f1e0a4145b93df4a74d8d9` built from the dispatched `main` — so every row now has three independent samples on one path instead of one.

All three are `success` with `POLICY_LAB_RESULT result=pass arms=7`, `POLICY_LAB_HOST_CLEANUP=PASS` on both hosts, `POLICY_LAB_FW_DRIFT result=none baft_fw_rules=0` on both, `POLICY_LAB_LISTENERS_UNCHANGED result=pass count=3` on both and `E2E_REMOTE_TMP_CLEANUP result=pass` on both; the only `FW_UNRELATED` line in two of them is the hosts' own fail2ban ban set, which the harness attributes. Artifacts, read directly rather than from a log summary: `policy-lab-evidence-46191377089` (sha256 `c80099156e4c4d2abae06db115a760c9ce7712b4c684763cfadc91f7b4f6ec4f`), `policy-lab-evidence-46193988047` (`475853f028c1acc552846aac268f8be38b41ac0c4baa2716d4f3bde41c208b33`), `policy-lab-evidence-46195286238` (`7453895c865066f5498ae6748241ccd4d5960eff7cf833bd80a99603f0dc4f9d`). Runs 2 and 3 are on `main` `1c43055193ae4a17e5e14d4bc699bc5074631e69`; run 1 on `main` `91fe487e1ad3d88d5b7e35a13142885484035918`. The two commits differ only in documentation, and the binary digest is identical in all three.

### Sink goodput, MiB/s (128 MiB, byte-exact at the sink)

| arm | 46191377089 | 46193988047 | 46195286238 | max ÷ min |
|---|---|---|---|---|
| control (pack off, product default) | 12.97 | 18.38 | **19.60** | 1.51 |
| `window/262144` | **1.84** | 1.66 | 1.79 | 1.11 |
| `sched/16384/65536` | 1.54 | 1.44 | **1.85** | 1.29 |
| `balanced/1` | 1.63 | 1.60 | **1.80** | 1.13 |
| `window/2097152` | 10.93 | 11.46 | **12.77** | 1.17 |
| `bulk/1` | 11.78 | 12.00 | **13.73** | 1.17 |

### Interactive p50 / p95, µs, sampled inside the bulk window

| arm | 46191377089 | 46193988047 | 46195286238 |
|---|---|---|---|
| `idle-RTT` (no traffic, 191 / 187 / 191 samples) | **105,788 / 112,242** | 106,693 / 120,650 | 105,988 / 110,772 |
| control | 244,941 / 318,200 | 124,311 / 240,283 | 130,773 / 251,421 |
| `window/262144` | 108,160 / 142,766 | 113,239 / 173,475 | 112,965 / 151,021 |
| `sched/16384/65536` | 119,685 / 183,482 | 121,741 / 185,908 | 108,766 / 138,810 |
| `balanced/1` | 116,094 / 204,264 | 117,543 / 185,370 | 111,487 / 152,352 |
| `window/2097152` | 119,782 / 212,075 | 114,169 / 213,744 | 113,018 / 139,234 |
| `bulk/1` | 120,540 / 237,361 | 125,239 / 186,882 | 108,141 / 142,762 |

### What the repetition changes

- **The idle round trip is the stable quantity; goodput is not.** 105.8 / 106.7 / 106.0 ms p50 (0.9% spread, p95 110.8-120.7 ms) against a control that moved 12.97 → 18.38 → 19.60 MiB/s, a 51% spread, with its loaded p50 at 244.9 ms in the slow run and 124-131 ms in the two fast ones. The path's capacity moved between runs; its propagation delay did not. So every goodput comparison below is made **inside one run**.
- **The three 256 KiB arms are not separable.** In the three runs `window/262144` scored 1.84, 1.66, 1.79; `sched/16384/65536` 1.54, 1.44, 1.85; `balanced/1` 1.63, 1.60, 1.80. The orderings flip — run 3's window-only arm sits *below* its scheduler twin after being 16% above it in run 1 — and the between-run spread of a single arm (11-29%) is larger than the widest within-run gap between any two of the three arms (1.85 against 1.44 across all nine measurements). That is the shape of noise, not of arbitration: **no scheduler effect is claimed in either direction.**
- **The 2 MiB pair keeps its direction, inside its own spread.** `bulk/1` was above `window/2097152` in all four runs that carried both: +7.8%, +4.7%, +7.5% here and +25% in the eleven-arm run (12.62 against 10.07). A consistent direction across four samples is worth recording, but the magnitude sits inside each arm's own 17% run-to-run spread, the two arms differ in quantum and cap as well as in the profile, and no mechanism is proven. It is a **candidate difference, not a claim**, and it needs an arm that varies only the quantum at 2 MiB.
- **The cycle stays just above the measured round trip, run by run.** 256 KiB ÷ goodput is 0.133 s, 0.151 s and 0.140 s against idle RTTs of 105.8, 106.7 and 106.0 ms — **1.25×, 1.41× and 1.32×** the round trip, and 78%, 71% and 76% of the 2.36 MiB/s that a single window per round trip would give. The conclusion of §2-§3 does not change; what changes is that its witness is now measured three times instead of inferred once.
- **The cost of the 256 KiB floor is 7-11× in this configuration.** control ÷ `window/262144` was 7.1×, 11.1× and 10.9×; `bulk/1` kept 91%, 65% and 70% of the unmanaged control. The ratio is stable when the path is healthy (≈11×) and smaller when the path itself is degraded (7.1×), which is what a fixed in-flight bound does when the capacity it divides into falls.

### Which rows are repeated now, and which are not

- **Three samples each (this configuration, this path):** `control`, `idle-RTT`, `window/262144`, `sched/16384/65536`, `balanced/1`, `window/2097152`, `bulk/1`.
- **Still a single sample each:** `gaming/1`, `trading/1`, `streaming/1`, `window/524288`, `window/1048576` — measured once in [46162584930](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46162584930) and never repeated, so no spread exists for them.
- **Never measured at all:** the `baft` engine, any UDP/datagram arm (**NOT TESTED**), the `reverse` direction on either Rust engine, loss/jitter/impairment, RSS, a 60-minute run, a per-arm CPU figure, multi-flow contention, and any `adaptive=on` arm on a real path. **`(noise-tcp, TCP, *)` was on this list and is no longer:** §3c measures every row on that engine beside its `tcp-tls` twin.

## 3b. The quantum, isolated at the 2 MiB window (runs 46200111380 and 46201359808)

§3a left one candidate standing: `bulk/1` sat above `window/2097152` in every run that carried both (+4.7% to +25%), but the two arms differ in the profile, the quantum **and** the cap, so nothing said which moved. `sched` could not answer it because its window is pinned to the 256 KiB default; PR #517 added `BAFT_TUNNEL_POLICY_PACK=window-sched:<bytes>[:<quantum>[:<cap>]]` and the arm `winsched/<window>/<quantum>/<cap>` for exactly this question, and the two runs below use it: **the same 2 MiB window as both arms, the bulk row's 64 KiB / 256 KiB scheduler numbers, and no `policy.profile`.**

Both runs are `success`, `POLICY_LAB_RESULT result=pass arms=10 control=off profile_arms=4 mechanism_arms=5`, `HOST_CLEANUP=PASS`, `FW_DRIFT result=none baft_fw_rules=0` and `LISTENERS_UNCHANGED result=pass count=3` on both hosts, `E2E_REMOTE_TMP_CLEANUP=pass` on both, on `main` `f8db59b16f822ac29f4fd1386b99ed9fe7501515`, binary `a59af288bb1cd59904f69c6d179442019f6fa243233f9e27370ab30fc3fab403`. Artifacts: `policy-lab-evidence-46200111380` (`0e990f450115f9aa3dcf9eea9927cde35c66131c48d279df2df5b7922177ef96`) and `policy-lab-evidence-46201359808` (`b1ab6a4229940ea206eef97af8685f3ea6392ce110a16097bd837969781509ad`), both downloaded and parsed here.

| arm | 46200111380 | 46201359808 | max ÷ min | p50 / p95, µs (first / second) |
|---|---|---|---|---|
| `idle-RTT` (192 samples each) | — | — | — | **105,682 / 109,014** and **105,569 / 110,258** |
| control | 20.75 | 20.21 | 1.03 | 121,841 / 144,350 and 118,780 / 212,271 |
| `window/2097152` | **13.68** | **13.64** | 1.00 | 107,529 / 133,054 and 107,652 / 141,953 |
| `winsched/2097152/65536/262144` | **14.36** | **14.02** | 1.02 | 106,134 / 127,463 and 107,861 / 142,402 |
| `bulk/1` | **13.99** | **14.16** | 1.01 | 108,679 / 136,086 and 106,801 / 137,248 |
| `window/524288` | 3.86 | 3.78 | 1.02 | 106,216 / 125,209 and 106,683 / 132,858 |
| `streaming/1` | 3.84 | 3.80 | 1.01 | 106,429 / 127,238 and 107,680 / 132,746 |
| `window/1048576` | 7.33 | 7.37 | 1.01 | 108,129 / 130,500 and 106,714 / 134,096 |
| `gaming/1` | 1.96 | 1.97 | 1.01 | 106,358 / 126,032 and 105,915 / 124,749 |
| `trading/1` | 1.93 | 1.95 | 1.01 | 106,741 / 125,935 and 106,092 / 122,926 |

### The answer on the quantum: the scheduler numbers, not the profile — and the magnitude is small

| comparison at 2 MiB | run 46200111380 | run 46201359808 |
|---|---|---|
| `winsched` vs `window/2097152` (scheduler numbers added, no profile) | **+5.0%** | **+2.8%** |
| `bulk/1` vs `window/2097152` (profile + scheduler numbers) | +2.3% | +3.8% |
| `bulk/1` vs `winsched` (the profile's own contribution) | **−2.6%** | **+1.0%** |

- **The profile contributes nothing measurable at 2 MiB.** `bulk/1` and the profile-less arm with the same window and the same 64 KiB/256 KiB pair land within 1-3% of each other and their order flips between the two runs (−2.6%, +1.0%). Whatever the earlier `bulk/1` advantage was, it is not profile resolution.
- **The direction belongs to the scheduler pair, but it is not separable from noise as a number.** The window-only arm was the slowest of the three in both runs, and the two scheduler arms were above it by 2.8% and 5.0%; across all six runs that carried a 2 MiB window-only arm beside a scheduler arm at 2 MiB the window-only arm is always the lowest. A consistent direction with a 2.8-5.0% magnitude, against a between-run spread of 1-3% per arm in these two runs, is a **reproducible small cost of the scheduler at this window**, not a performance claim either way: the earlier +7.8%/+4.7%/+7.5%/+25% gaps were the same effect measured with fewer controls, and the +25% was a slow-path outlier.
- **The window still sets the level, and the cycle still sits just above the measured RTT** — now on two more runs at four window sizes: 256 KiB (gaming/1) 0.128 s = 1.21× RTT, 512 KiB 0.130/0.132 s = 1.23/1.25×, 1 MiB 0.136 s = 1.29×, 2 MiB 0.139-0.147 s = 1.32-1.39×. Measured goodput is 72-83% of the one-window-per-RTT ideal at every size, and the shortfall grows with the window.
- **The cost of the 256 KiB floor is unchanged in kind, at this path's better speed:** control 20.75/20.21 MiB/s against `gaming/1` 1.96/1.97 is about 10.5×; the 2 MiB arms keep 66-70% of the unmanaged control.

### Which rows are repeated now, and which are not

- **Seven samples on `tcp-tls`:** `control`, `idle-RTT`, `window/2097152`, `bulk/1`; **five** on `balanced/1` (the three §3a runs plus §3c) and on `gaming/1`, `trading/1`, `streaming/1` (the §3a/§3b runs plus §3c).
- **Two samples on `noise-tcp` for all nine arms** (§3c) — every profile row and every mechanism arm there, each paired with its `tcp-tls` twin in the same run.
- **Four samples:** `winsched/2097152/65536/262144` (§3b and §3c).
- **Three samples:** `window/262144`, `sched/16384/65536` (the §3a runs only).
- **Two samples:** `window/524288`, `window/1048576` (§3a/§3b only — the last two runs did not carry them).
- **Still never measured at all:** the `baft` engine, any UDP/datagram arm (**NOT TESTED**), the `reverse` direction on either Rust engine, loss/jitter/impairment, a mobile path change, RSS, a 60-minute run, per-arm CPU, multi-flow contention, and any `adaptive=on` arm on a real path.

## 3c. The noise-tcp engine, measured beside tcp-tls (runs 46206096442 and 46206193512)

ADR-0031 puts two engines in scope — `tcp-tls` and `noise-tcp` — and every number in §3a-§3b was `tcp-tls`. `(noise-tcp, TCP, *)` stayed `unknown` for a harness reason rather than a product one: the stage hardcoded `engine: "tcp-tls"` in both configs. PR #519 gave the stage an engine list and a noise keypair per side (made by the binary's own `noise-keygen`), and it now drives **the same arm list through both engines**, so every noise row is measured beside its noise-free twin on the same path, in the same run, with the same sink, probe and bulk flow.

Both runs: `POLICY_LAB_RESULT result=pass arms=18 arms_per_engine=9 engines=tcp-tls noise-tcp`, `HOST_CLEANUP=PASS`, `FW_DRIFT result=none baft_fw_rules=0` and `LISTENERS_UNCHANGED result=pass count=3` on both hosts, `E2E_REMOTE_TMP_CLEANUP=pass` on both, on `main` `f70d2f4dcf5e00726deaeffa83246876a69bb9c1`, binary `a59af288bb1cd59904f69c6d179442019f6fa243233f9e27370ab30fc3fab403`. Artifacts downloaded and parsed here: `policy-lab-evidence-46206096442` (`21b09f2cf9cb35e6ec7f73959ac1d338f335c5b5b02c6f76a9091a37a0de38c5`) and `policy-lab-evidence-46206193512` (`259fbe52cf510f6063a72c66b3f89542b4ddca4bb9cefd3a14298bdf315f06eb`).

| arm | tcp-tls, run 1 / run 2 | noise-tcp, run 1 / run 2 | noise ÷ tcp-tls |
|---|---|---|---|
| control | 20.94 / 20.12 | 21.21 / 21.29 | +1.3% / +5.8% |
| `idle-RTT` p50 µs (192 samples each) | 105,614 / 105,562 | 105,603 / 105,665 | −0.01% / +0.1% |
| `window/2097152` | 14.07 / 13.25 | 14.18 / 14.05 | +0.8% / +6.0% |
| `winsched/2097152/65536/262144` | 14.56 / 14.40 | 14.49 / 14.30 | −0.5% / −0.7% |
| `bulk/1` | 14.48 / 14.20 | 14.19 / 14.37 | −2.0% / +1.2% |
| `balanced/1` | 1.98 / 1.98 | 1.96 / 1.96 | −1.0% / −1.0% |
| `gaming/1` | 1.97 / 1.96 | 1.95 / 1.95 | −1.0% / −0.5% |
| `trading/1` | 1.96 / 1.96 | 1.93 / 1.98 | −1.5% / +1.0% |
| `streaming/1` | 3.86 / 3.89 | 3.85 / 3.86 | −0.3% / −0.8% |

Interactive p50 under the bulk flow, both engines: `balanced/1` 105,671/105,822 (tcp-tls) against 106,511/106,335 (noise-tcp), `gaming/1` 105,685/105,736 against 106,372/106,062, `trading/1` 105,829/105,766 against 106,511/106,006, `streaming/1` 106,003/105,954 against 106,319/106,407, `bulk/1` 108,572/105,929 against 108,593/111,747 — every paired figure within 1% of its twin except one 5.5% point whose own p95 moved the same way.

### The answer: the engine is not separable on this path, and that is the finding

- **On the five profile rows the two engines are indistinguishable:** −2.0% to +1.2% across both runs, with the sign flipping between runs for `bulk/1` and `trading/1` and a spread of 1-3% per arm between runs. Nothing here credits `noise-tcp` with a benefit, and nothing shows a cost either; the pack's level is set by the window, and the window is the same on both engines.
- **The only deltas above 2% sit on the two shortest flows** (control ~6 s, `window/2097152` ~9-10 s: +5.8% and +6.0% in run 2, and the same pair at +1.3% and +0.8% in run 1). A ~6 s transfer is where this path's transients show up — its own twin varied 4.1% between runs — so those differences belong to the run, not to the engine. The nine-second, 128 MiB arms do not reproduce them.
- **Idle round trip is the same to 0.1%:** 105,603/105,665 µs on noise-tcp against 105,614/105,562 µs on tcp-tls, in a run whose path measured 105.6 ms. The Noise IK handshake is per session and this arm opens one session and then 192 round trips through it, so the handshake is not in the p50; what is measured is that steady-state latency is identical.
- **What this does not say.** It does not say `noise-tcp` is as fast or as cheap as TLS in general: this is one path, one carrier (TCP/Yamux), forward (`direct`) direction only, `adaptive=off`, and the pack's own window dominates the throughput here. Reverse, loss, jitter, mobile path change and a different BDP are not measured, and the `baft` engine still has no arm at all.

## 4. The decision, from ADR-0031

**Expected, not a defect.** ADR-0031 decision 4 confines the pack to what the tunnel controls; decision 15 makes the per-stream window a profile parameter and fixes 256 KiB as the carrier floor (`tokio-yamux`'s `INITIAL_STREAM_WINDOW`), noting that a profile "cannot put fewer bytes in flight" and that wider windows are "a hypothesis to be measured per tuple, not a throughput promise". ADR-0048 decision 4 chose that window as *the* in-flight bound precisely because nothing below it can be credited by Yamux, and its results section states that "real-path goodput under a smaller window (bandwidth-delay product) still needs a delay model and is not claimed". This run is that measurement, and it lands where the design predicted: goodput ∝ window, with the arbiter and the row's quantum/cap contributing nothing measurable. Nothing in the scheduler, the profile resolution or the relay misbehaves, so **no product behaviour is changed by this finding**. The §3b measurement did need one new switch value — `window-sched:<bytes>[:<quantum>[:<cap>]]`, PR #517 — because the existing `sched` could not hold a window other than its 256 KiB default; it is off by default, feature-gated like the rest of the pack, and exists to make the comparison possible rather than to change any default.

**What is a product consequence, stated plainly.** On a path with ~110 ms round-trip time — an ordinary Iran↔Europe path — enabling the pack at 256 KiB costs about **90% of bulk throughput** (1.8 against 18.1 MiB/s; 15 against 152 Mbit/s) and Streaming at 512 KiB costs about 70% (3.6 MiB/s, 30 Mbit/s). Bulk/1 at 2 MiB keeps roughly 70% (12.6 MiB/s, 106 Mbit/s). Therefore:

- the pack staying **off by default** is correct and must stay so (ADR-0031 decision 2, ADR-0048's default decision) — this measurement now says why, not just that;
- no row may be described as suitable for real bulk traffic on such a path, and "Streaming" at 512 KiB is only a medium-bitrate row (~30 Mbit/s), not a substitute for the unmanaged path;
- closing the gap is a **carrier-level decision** — a BDP-aware or adaptive stream window, or a larger floor — because the 256 KiB floor belongs to `tokio-yamux`, not to the pack. That is a new ADR, not a bug fix, and it is not started here.

**What would overturn this conclusion:** a matched-window arm where turning the scheduler on moved goodput well outside the 3-4% band above; a goodput that did not scale with the window; or a CPU-bound relay (a 2 KiB quantum needing 8× the grants would then show as a slowdown — it does not). None of those is in the data. The independent idle-RTT gap this run left open is closed by the seven runs in §3a-§3c: probe-only arms measured 105.8 / 106.7 / 106.0 / 105.7 / 105.6 / 105.6 / 105.6 ms p50 on the idle tunnel — the last two on both engines, 105,614/105,562 µs on `tcp-tls` and 105,603/105,665 µs on `noise-tcp` — and the 256 KiB cycle is 1.25× / 1.41× / 1.32× that round trip. The engine does not enter the pack's arithmetic: §3c measures every row on both engines and finds them indistinguishable on this path, so nothing here is engine-specific and **no engine is recommended on the strength of it**.

## 5. Limits of this finding

- **Repeats, but not enough of them for a distribution.** Seven arms carry 5-7 samples on `tcp-tls`, every arm carries two on `noise-tcp`, and no row is single-sample any more (§3a-§3c). Two samples bound a spread but do not estimate a variance, and the control itself moved 12.97-20.94 MiB/s across runs while one arm moved 6.2% between two runs of the same binary, so numbers from different runs are not compared unless the run is named. Any single number here is ±20-30%, and no ordering of rows is claimed beyond the window law, the scheduler's small consistently-signed cost at 2 MiB, and the engines' indistinguishability on this path.
- **One path, one carrier, two engines, one direction.** Iran↔abroad, TCP carrier, `tcp-tls` and `noise-tcp` (§3c), `direct` only, one bulk flow plus one echo flow per arm; no `baft` engine, no UDP/datagram arm (**NOT TESTED**), no `reverse` run, no multi-flow contention, no impairment/loss shaping, no RSS, no 60-minute run, no per-arm CPU figure.
- **The control's 18-19 MiB/s is this path's ceiling under this harness, not a claim about internet capacity.**
- The mechanism arms are **not profile triples**: they carry `kind=mechanism` and are counted separately (`mechanism_arms=5`). Only the five `kind=profile` arms extend a tuple's record.

## 6. Reproducing it

```bash
# UI: Actions → "LAB policy triples" → Run workflow, on main, candidate_sha = the main commit,
# with arms:
#   control window/262144 sched/16384/65536 balanced/1 gaming/1 trading/1
#   window/524288 streaming/1 window/1048576 window/2097152 bulk/1

# The repeated configuration of §3a, run three times on the same pair:
#   control idle-RTT window/262144 sched/16384/65536 balanced/1 window/2097152 bulk/1

# The quantum-isolation configuration of §3b, run twice on the same pair:
#   control idle-RTT window/2097152 winsched/2097152/65536/262144 bulk/1
#   window/524288 streaming/1 window/1048576 gaming/1 trading/1

# The two-engine configuration of §3c, run twice on the same pair (engines: tcp-tls noise-tcp):
#   control idle-RTT window/2097152 winsched/2097152/65536/262144 bulk/1
#   balanced/1 gaming/1 trading/1 streaming/1
# Every arm runs once per engine; noise-tcp key material is made by the binary's own noise-keygen.
```

The workflow builds the binary from that commit with `--features policy-pack` and refuses a `candidate_sha` that is not the dispatched ref. Locally the same arm grammar is validated by `bash lab/real-hosts/test-policy-lab-stage.sh`; the switch-only engagement line is pinned by `policy_relay::tests::a_switch_without_a_profile_states_its_own_numbers_and_claims_no_row`.
