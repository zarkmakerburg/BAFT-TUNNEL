# M3 — Real-Path Loss and Jitter Measurement (Datagram Plane)

**Status:** M3 begins — methodology defined, first measurement pending.
**Evidence level:** LAB (two-host Iran↔abroad). Not CI, not simulation, not endpoint-injected.
**Related:** ADR-0046 decision 16 (endpoint-injected loss is labelled, not path evidence), Issue #2, Issue #543.

## 1. Purpose

ADR-0046 decision 16 states that row 5's 20 % loss and 12.32 ms spread are **endpoint-injected**
(the echo server drops every fifth `DROP:`-prefixed datagram and adds 0–30 ms delay). They are
labelled as such and must not be cited as Iran↔abroad path evidence.

M3 closes this gap: it measures **actual** packet loss and jitter on the real Iran↔abroad path
through the datagram plane, with **no injection** at either endpoint. Every timeout, delay or
retransmission is attributable to the path (and to the tunnel's own QUIC/TCP carrier behaviour).

## 2. What is measured

| Metric | Definition | Unit |
|---|---|---|
| `sent` | Datagrams transmitted by the entry host | count |
| `received` | Datagrams echoed back by the exit host | count |
| `lost` | `sent − received` | count |
| `loss_pct` | `100 × lost / sent` | percent |
| `byte_exact` | Datagrams whose reply matched the sent payload byte-for-byte | count |
| `rtt_min_ms` | Minimum round-trip time | ms |
| `rtt_max_ms` | Maximum round-trip time | ms |
| `rtt_mean_ms` | Mean round-trip time | ms |
| `rtt_stdev_ms` (jitter) | Population standard deviation of RTT | ms |
| `rtt_samples` | Number of RTTs recorded (= `received`) | count |

All measurements are end-to-end: entry UDP socket → tunnel forward → tunnel serve → exit UDP echo
→ tunnel serve → tunnel forward → entry UDP socket. This includes the tunnel's own QUIC datagram
layer and its underlying TCP carrier.

## 3. Methodology

### 3.1 Probe

The probe (`lab/real-hosts/udp-lab-probe.py`) gains a `real-path` subcommand:

```
python3 udp-lab-probe.py real-path --udp-entry 127.0.0.1:18090 --count 200 --size 512 --timeout 2.0
```

- Sends `count` datagrams of `size` bytes each (default 200 × 512 B = 102 400 B).
- Each datagram carries a deterministic payload derived from its sequence number (SHA-256 based),
  so byte-exactness can be verified.
- No `DROP:` prefix — the echo server treats these as normal datagrams and echoes them
  byte-for-byte without any delay or drop.
- Per-datagram RTT is recorded (send → receive).
- On timeout (default 2.0 s), the datagram is counted as lost.
- A warm-up phase (up to 8 s) establishes the tunnel session before measurement begins.
- Population standard deviation is used for jitter (not sample std-dev), because we measure the
  entire population of datagrams in this window.

### 3.2 Stage integration

The stage script (`lab/real-hosts/udp-lab-stage.sh`) runs the real-path measurement as an
additional phase after rows 1–8, using the same tunnel that carried rows 1–5. The tunnel is
**not** reconfigured; the measurement uses the live carrier.

Output line: `UDP_LAB_REAL_PATH {json}` and `UDP_LAB_ROW_M3 {json}`.

### 3.3 What is NOT done

- No `tc netem` or any host network change is made. The path is measured as-is.
- No endpoint injection (no `DROP:` prefix, no artificial delay).
- No change to the tunnel configuration between rows and the real-path measurement.
- The measurement does not claim to be a long-term or continuous observation; it is a
  point-in-time sample of one path in one window.

### 3.4 Limitations

1. **Single window.** One run measures one path in one time window. Path conditions vary;
   a single sample is not a trend.
2. **Tunnel-mediated.** The measurement goes through the tunnel, so it reflects the tunnel's
   behaviour (QUIC datagram layer, TCP carrier, session management) as well as the raw path.
   It does **not** measure raw IP-layer loss independently.
3. **No reverse path.** Only Direct (entry→serve) direction is measured. Reverse datagrams
   (#244) are not implemented.
4. **No NAT rebinding or PMTU.** These remain separate open items.
5. **No independent audit.** S5 (independent UDP security audit) is still open.

## 4. Evidence level

| Level | Applies? | Notes |
|---|---|---|
| CI | No | No code change is tested by CI for this measurement |
| Local test | No | Requires two real hosts |
| Simulation | No | Not a simulation |
| Real LAB | **Yes** | Two-host Iran↔abroad, real path |
| Independent audit | No | S5 still open |

## 5. How to run

Trigger the `LAB UDP datagram carrier` workflow (`udp-lab.yml`) on `main` with:

- `confirm`: `RUN_LAB_UDP`
- `candidate_sha`: full 40-char SHA of the commit containing this change

The workflow builds the binary, ships it to both hosts, runs rows 0–8 (existing acceptance),
then runs the M3 real-path measurement. Results appear in the workflow log and artifact.

## 6. Recording results

After a successful run, record in Issue #2 and #543:

- Workflow run URL and exact commit SHA
- `UDP_LAB_REAL_PATH` line (JSON)
- `rtt_mean_ms`, `rtt_stdev_ms` (jitter), `loss_pct`, `sent`, `received`, `lost`
- Time window (UTC start/end)
- Evidence level: LAB
- Confirmation that no host state was changed (cleanup pass)
- Explicit statement that this is **not** endpoint-injected and **not** a production claim

## 7. What M3 does NOT change

- Does not change `transport.udp` status (still Unknown).
- Does not make any engine tuple `measured`.
- Does not claim production readiness.
- Does not alter any host, firewall, route or sysctl.
- Does not publish or release anything.
