# ADR-0046: UDP/datagram carrier (design, accepted 2026-11-27)

**Status:** **Accepted 2026-11-27 for the design decisions below** under the owner's delegated decision
authority. Proposed 2026-11-17. **Update 2026-11-27:** gates (a), (c) and (d) are delivered — the
dependency/licence review, the feature-gated prototype harness (`src/udp_carrier.rs`, the
`udp_datagram` fuzz target and the two-process loopback test), and the loopback benchmark harness
(`src/udp_carrier_bench.rs`) with its CI artifact. The prototype adds the reviewed dependencies and
its harnesses only: no config key, CLI verb, panel control or API route exists, and no capability,
tuple, profile or release claim changes. The independent audit (b) and the two-host LAB (e)
in "Acceptance" are **not** waived by this acceptance; the fail-closed/DoS write-up (f) is delivered
as [TP-U_FAIL_CLOSED_AND_DOS.md](TP-U_FAIL_CLOSED_AND_DOS.md) and explicitly does not substitute for
(b).
**Update 2026-11-29:** the owner has decided that UDP/datagram carriage is a **required product
capability**, not an optional extra, carried on its own datagram path rather than by converting UDP
into the TCP stream (decision 11 below). That decision changes the product target, not the gate
order: (b) is now the critical path, and no release may claim UDP support before (e) passes. The
gate-(b) review package is [UDP_CARRIER_SECURITY_REVIEW_PACKAGE.md](UDP_CARRIER_SECURITY_REVIEW_PACKAGE.md).
**Date:** 2026-11-17 (accepted 2026-11-27)
**Related:** [ADR-0031](ADR-0031-adaptive-traffic-policy-pack.md) decision 11, [ADR-0044](ADR-0044-engine-agnostic-policy-interface.md), [ADR-0018](ADR-0018-engine-framework.md), [ADR-0030](ADR-0030-read-only-firewall-visibility.md), [ADR-0039](ADR-0039-carrier-link-policy.md), issue [#244](https://github.com/zarkmakerburg/BAFT-TUNNEL/issues/244)

## Context

Every carrier today is one TCP connection (`tcp-tls`, `noise-tcp`, the BAFT engine over h2). Loss on it delays all Yamux streams (head-of-line blocking, research doc section 1). ADR-0031 decision 11 makes a datagram carrier a separate prerequisite for any Gaming or Trading benefit claim. This ADR fixed the constraints and the options on 2026-11-17; its acceptance on 2026-11-27 chooses the dependency direction and the gate order (below), while leaving every evidence gate and every performance claim to the audit, benchmark and LAB.

## Constraints (decided)

1. **Userspace and unprivileged.** Ordinary UDP sockets only. No raw sockets, no `CAP_NET_ADMIN`, no `CAP_NET_RAW`, no tc/iptables/sysctl (ADR-0030, roadmap constraint 8). Socket options that need no privilege are allowed (buffer sizes within `rmem_max`/`wmem_max`).
2. **Same identity model as the TCP engines.** Mutual authentication bound to one enrolled peer identity (pinned fingerprint plus URI SAN or Noise static key); fail closed; tunnel and direction authorization stay in `tunnel.rs` (ADR-0018). No plaintext mode.
3. **It is an engine/carrier, not a new product mode.** Direct/Reverse detection stays before engine selection (ADR-0021). Reverse over UDP is not public until two-host acceptance, as for TCP.
4. **Preview first.** It ships as Preview with its own capability entry (`transport.udp: true`), `Unknown` until evidence exists. No Stable claim without the acceptance below.
5. **No hidden fallback.** A UDP failure never silently switches to TCP; link policy (ADR-0039) decides switching and records the cause.

## Options (to evaluate in the implementation ADR)

| Option | For | Against |
|---|---|---|
| A. QUIC (e.g. `quinn`, rustls, mTLS with the existing pinned certificates) with the datagram extension (RFC 9221) plus streams | Standard, audited protocol design; reliable streams and unreliable datagrams on one connection; congestion control and loss recovery included; reuses the PKI | Large dependency; QUIC's own congestion control sits below the policy layer (ADR-0031 decision 13: effect must be measured, may be nil); UDP/443 fingerprint is distinctive |
| B. Noise IK over UDP with a minimal reliable/unreliable framing of our own | Reuses `noise.rs` identity; small | We own replay protection, rekeying, MTU/fragmentation, loss recovery and congestion control: high audit cost and risk |
| C. DTLS 1.3 | Standard | Rust ecosystem support is weak and unmaintained options dominate; not recommended |

Working recommendation at proposal time: evaluate **A** first behind a feature flag; reject B unless A
fails the audit or the dependency policy (`deny.toml`). The 2026-11-27 acceptance below adopts this
recommendation as the decision.

## Decision (accepted 2026-11-27)

The options above were left open on 2026-11-17. Accepting the design closes the choices that can be
made without an audit, a benchmark or a LAB host, and leaves the rest explicitly to those gates.

1. **Option A — QUIC — is the implementation.** `quinn` + `rustls`, reusing the existing pinned
   certificates and identity, with RFC 9221 datagrams beside QUIC streams. It sits behind a new,
   **non-default** cargo feature `udp-carrier`; a default build gains no dependency, no UDP socket
   and no listener. Option B (Noise-over-UDP with our own framing) is not developed in parallel: it
   is reconsidered only if A fails the dependency/licence review, the independent audit or the LAB,
   and that returns to this ADR instead of proceeding silently. Option C (DTLS 1.3) is rejected.
2. **One connection, two planes.** Handshake, peer authentication, keepalive, capability and policy
   negotiation use QUIC streams; latency-sensitive payload uses QUIC datagrams with a small fixed
   header (traffic class, flow id, sequence, length). The application never fragments; the stream
   plane carries anything that needs reliability, and the caller chooses the plane explicitly.
3. **Identity and authorization do not fork.** The same enrolled peer identity, pin and URI SAN /
   Noise static-key model applies, and `tunnel.rs` keeps Direct/Reverse detection and direction
   authorization (ADR-0018, ADR-0021). There is no plaintext datagram mode and no second identity
   store. A datagram can only arrive on a connection that completed the same handshake.
4. **Anti-amplification and DoS are design constraints, not a later hardening item.** No response
   larger than the triggering datagram before address validation; a retry token (or equivalent) on
   the handshake; bounded per-peer state and handshake concurrency; a listener answers only
   well-formed QUIC and drops everything else without per-source allocation an attacker can exhaust.
   The datagram parser gets a fuzz target as an acceptance item.
5. **MTU, loss and ordering semantics are fixed here.** The design assumes a 1200-byte minimum path
   MTU; QUIC path-MTU discovery is used where the dependency provides it, otherwise datagrams stay
   within 1200 bytes. Datagrams are unreliable and unordered — no retransmission, no application
   reordering, losses counted rather than hidden — and "no head-of-line blocking" remains a property
   to **measure**, not a claim this ADR makes.
6. **No hidden fallback.** A failed UDP path never becomes TCP silently; ADR-0039's link policy
   decides switching and records the cause (constraint 5 above).
7. **Capability and claims stay Unknown.** `transport.udp` and the engine's `datagram` capability
   stay `Unknown`/`Unsupported` until the acceptance evidence exists (ADR-0044 decision 4), and the
   status object keeps its `unsupported` datagram rows until a real carrier is measured. This ADR
   adds no `policy` field, changes no tuple claim and accepts no profile.
8. **No selection surface before Preview.** No panel control, CLI verb, config key or API route
   selects the carrier until the acceptance gates below pass. When it ships it is Preview with its
   own capability entry (constraint 4), not a Policy Pack profile and not a Stable transport.
9. **Evidence gates, in this order.** (a) dependency/licence review against `deny.toml` and the
   project's dependency policy; (b) documented threat analysis, security negative tests and owner risk disposition for this design and its threat
   model before anything beyond a prototype merges; (c) the fuzz target plus a CI two-process
   loopback test; (d) a per-tuple benchmark against the TCP carrier, labelled by evidence level;
   (e) a real two-host LAB run, one at a time and cleaned up, with Direct first and Reverse
   separately, including loss/jitter and NAT rebinding; (f) documented fail-closed and DoS
   behaviour. Preview is announced only when all six pass. (a), (c) and (d) are repo-only; (b) needs
   an owner decision and (e) the registered LAB hosts, neither of which this repository can
   supply by itself.
10. **What this acceptance still does not decide** — each needs its own evidence or ADR: QUIC
    congestion-control tuning and whether it is exposed at all (ADR-0031 decision 13: its effect may
    be nil); the mapping of the five profile rows onto datagram classes (ADR-0044); any UDP
    performance, filtering or censorship-resistance claim (the roadmap's Iran-path research applies);
    default-on; Stable; and release placement.

### Decision 11 (owner, 2026-11-29): UDP is a required product capability, on its own datagram path

The owner's direction, recorded here because it changes the release target and not the gates:

1. **UDP is not optional.** A TCP-only tunnel is not the finished product; DNS, QUIC/HTTP3, voice and
   video, and several VPN protocols are datagram workloads. `v0.4.0` therefore targets a real
   datagram carrier, and "TCP-only is a complete product" is rejected as a product position.
2. **The carrier stays independent of the TCP stream.** Datagram boundaries and per-datagram length
   are preserved, there is **no mandatory conversion of UDP into a TCP stream**, authentication and
   encryption follow the tunnel's existing identity model, and MTU, congestion control and resource
   bounds are part of the carrier rather than an afterthought. This rules out the cheap alternative
   (framing datagrams inside a Yamux stream over `TcpForward`) as the product answer: it can be a
   prototype experiment, never the shipped UDP capability, because it inherits head-of-line blocking
   and would make the datagram claim false.
3. **Acceptance is real, on two hosts.** The carrier is accepted only by a LAB run that proves
   user-side send and destination-side receive, the reply path, concurrent TCP and UDP, several
   datagram sizes, loss and jitter, **no UDP escaping the tunnel**, and predictable behaviour across
   disconnect/reconnect. Those are the criteria of gate (e), narrowed into a checklist in the
   review package's section 7.
4. **No release may claim UDP before that run passes.** Until then the product's answer to "does it
   carry UDP?" is the measured one below: it does not.
5. **Measured state on 2026-11-29, by running the product, not reading it.** On `main`
   `e6b9a29` the release binary was started as a real `serve` + `forward` pair over loopback with a
   real echo target: a TCP control payload was echoed byte-exact, `ss -lun` showed **no UDP socket on
   either tunnel port**, five datagrams sent to the entry port were never delivered or answered, and
   neither side logged a single `udp` line. So the gap is product capability, not harness coverage:
   the tunnel has no datagram path at all, in either engine.

Consequences for the plan: the prototype already implements the datagram path this decision requires
(decision 1, gates (a)/(c)/(d)/(f) delivered), so the work is not "write a carrier" but "get (b),
then expose the carrier as a product surface, then pass (e)". Decision 8 still forbids a config key,
CLI verb or API route before those gates pass, and nothing in decision 11 shortens that.

### Decision 12 (2026-11-29): the open review items are resolved as engineering decisions

The owner delegated every architecture and security decision for this track and instructed that the
open review items be resolved here rather than parked for a reviewer. Each item below is now a
recorded decision with its rationale and its residual risk. The implementation is
`src/udp_relay.rs` (feature `udp-carrier`), wired through a `udp` object on `serve`/`forward`;
absent, the data path is unchanged byte for byte, and the feature stays off in every default build.

1. **Payload protection.** Datagram payloads are protected by the QUIC/TLS 1.3 AEAD only; the
   tunnel does **not** add a second encryption layer inside. Rationale: the TCP carrier's payload
   is protected by TLS 1.3 with the same identities, so a second layer would add cost and a second
   key-management surface without raising the boundary. Residual risk: a peer that terminates the
   QUIC session sees plaintext payloads — exactly as a peer that terminates the TCP session does
   today — and QUIC metadata (packet sizes, timing) is visible to an on-path observer.
2. **Replay and sequence.** The frame carries a sequence number for loss accounting only; it is not
   a replay defence. Within a connection QUIC's packet numbers and AEAD nonces prevent replay;
   across connections the fresh handshake keys do. Residual risk: an application-level replay
   within a live session is possible in principle for a compromised peer, which is the same trust
   boundary as the stream plane.
3. **Identity and CRL.** The plane is mutual TLS 1.3 against the configured CA with the configured
   CRL enforced (including expiry), and the peer's leaf certificate must equal the configured
   `peer_fingerprint` byte for byte after the handshake. A build or config that cannot satisfy this
   fails closed before a single datagram is forwarded; there is no plaintext mode.
4. **Address validation and retry.** Address validation is `quinn`'s handshake: no application state
   — no flow map entry, no per-flow socket — exists before the handshake completes, and the module
   answers only completed, authenticated sessions. We do not add our own retry token, because the
   dependency's handshake already refuses to allocate per-source state before validation and
   because a home-grown token would be a new cryptographic surface with no review. Residual risk:
   the dependency's exact pre-validation allocation behaviour is inherited, not audited here; this
   is recorded as the residual risk of choosing `quinn` (gate (a)) rather than owning the handshake.
5. **Bounded accept and per-source accounting.** At most 8 live sessions, 8 concurrent handshakes,
   2 concurrent handshakes per source address (taken from `Incoming::remote_address` before the
   handshake starts), 256 flows per session, and each flow idle-expires after 60 s — a datagram in
   either direction counts as activity, so a flow whose target keeps replying is not idle, and a
   session that ends stops every reply worker it owns. A refusal is
   logged with its reason; it never queues unbounded work.
6. **Flood limit.** One token bucket per session (4096 datagrams/s, burst 512) bounds what the
   application parses; excess is dropped and counted, and the session summary prints the counter.
   Residual risk: the limit is per session, so N sessions multiply it by N up to the session cap.
7. **Tunnel authorization.** The control hello carries the tunnel id, the direction, the protocol
   generation and both peer ids; each side refuses a mismatch and both check the nonce echo. This
   is the same authorization inputs the TCP carrier checks, so a session cannot be replayed into a
   different tunnel.
8. **Ceiling and MTU.** One datagram is one frame, `19`-byte header inside a 1200-byte assumed path
   MTU, so the payload ceiling is **1181 bytes**. Above it the datagram is refused with a visible
   log line and no response is sent — never truncated, never fragmented by the application, never
   converted into a stream — and it is counted as `dropped_oversize` at the point where it is
   discarded: on the user-facing side before the frame is encoded, and on the exit side where the
   reply loop refuses a reply the target sent back.
9. **Cut and reconnect.** A lost session is reported, retried with bounded backoff (200 ms doubling
   to 5 s), and re-authenticated as a fresh session. There is no TCP fallback anywhere in the
   module: a datagram is dropped, logged and counted, and the plane never opens a stream.
10. **What is still open.** Gate (e), the two-host LAB acceptance, is the only remaining gate for a
    Preview claim, and its eight rows are exactly the rows `lab/real-hosts/udp-lab-stage.sh`
    drives. Until that run is recorded here, `transport.udp` stays `Unknown`, `datagram` stays
    `Unsupported`, no release claims UDP, and the product's measured answer remains "this build
    does not carry datagrams unless it was built with `--features udp-carrier` and configured with
    `udp`".

### Decision 13 (2026-11-29): gate (e) is delivered — the datagram plane carried traffic on the LAB pair

The two-host acceptance ran on the registered Iran <-> abroad LAB pair and passed. Evidence: workflow run
[46237098861](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/46237098861) on `main`
`74e3b76ca1d9a1c26cb94b18bb1dcccb6c30d50a`, binary built from that SHA with `--features udp-carrier`,
artifact `udp-lab-evidence-46237098861` (sha256 `1dae7a4a1fce59701ed4a96f272a96d5ec6852a71cdb2530c5603daa5c5c9041`),
evidence file sha256 `91797a22963c9c58d25385720932cd8cda99c450221855831d127daa8a0cdbbf`. The stage is
`lab/real-hosts/udp-lab-stage.sh`, serialized on the shared pair by the workflow's concurrency group; nothing is
installed, no systemd unit, no firewall/route/sysctl/SSH change, and everything lives in one run-owned
`/tmp/baft-udp-lab-<run_id>` directory.

What the run recorded, in its own lines:

| Row (decision 11.3) | Measured |
|---|---|
| 1 user-to-destination delivery | 64 B, 512 B and 1181 B: **20/20 byte-exact each**, 0 retries, warm-up completed |
| 2 reply path | `replies_byte_exact=true` back to the originating entry-side socket |
| 3 simultaneous TCP | 8 MiB TCP through the same tunnel **8388608/8388608 byte-exact in 1.698 s**, beside 1181 B datagrams **50/50 byte-exact** |
| 4 over-ceiling datagram | 1300 B `refused=true replied=false`, plus the product's own line `udp carrier: refusing a datagram of 1300 bytes ... above the 1181-byte payload ceiling of a 1200-byte MTU` |
| 5 loss and jitter | 100 sent, 80 received, **80/80 byte-exact**, `loss_pct=20.0`, `rtt_stdev_ms=12.32` (`endpoint-injected-drop-every-5-with-0-30ms-jitter`) |
| 6 no leak outside the tunnel | `leak_to_target_from_non_loopback=0`; the only established sockets to the destination are `127.0.0.1:*` <-> `127.0.0.1:18095` on the exit host, and the entry host has none |
| 7 cut and recovery | `kill -TERM` of the serving node logged `udp carrier: session to 95.182.94.102:18301 lost; reconnecting in 200 ms (no TCP fallback)`, `reconnecting_log=1`, and a fresh session delivered 512 B **20/20 byte-exact** after restart |
| 8 host hygiene | both hosts `result=pass` with listeners `3/3` TCP and `2/2` UDP against their own preflight baseline, `fw_rules=0`, `run_procs=0`, and `UDP_LAB_TMP_CLEANUP ... result=pass` on both |

Final stage line: `UDP_LAB_RESULT result=pass rows=1 2 3 4 5 6 7 rows_expected=7 carrier=quic-datagrams tcp_carrier=same-tunnel`.

What this does and does not change:

- Gate (e) is **closed for this path, this window and `direction=direct`**. The plane preserves datagram boundaries and
  per-datagram length, authenticates with the tunnel's own identity material (mTLS + CA + CRL + exact leaf pin, decision
  12.3), refuses the over-ceiling datagram visibly instead of truncating it (12.8), and recovers from a cut by
  re-authenticating rather than substituting TCP (12.9).
- The losses and the delay variation in row 5 are **injected at the echo endpoint** and labelled that way. They prove the
  plane reports loss without retransmitting; they are **not** a measurement of the Iran-to-abroad path's own loss or jitter.
- Gate (b) is an owner-disposition and technical-evidence gate, not an external-review gate. Decision 12 records the delegated engineering assessment and the risk accepted; it does not claim that a third party performed an audit.
- The release build still does **not** compile the plane: `udp-carrier` stays non-default (decision 8/11), so no release
  note may claim UDP, `transport.udp` stays `Unknown` and `datagram` stays `Unsupported` for released binaries. What
  changed is that the capability is proven and gated, not that it ships by default.

Still open on this track: `direction=reverse` for the datagram plane (refused by config in this pass, decision 3 scope);
loss/jitter on the real path rather than injected; persisted session statistics (the counters are logged, not stored);
the per-tuple benchmark of the wired plane (`src/udp_relay.rs`) against the TCP carrier, since gate (d) measured the
prototype; and NAT rebinding / PMTU behaviour on a real path.

### Decision 14 (owner-delegated, 2026-11-29; reaffirmed 2026-12-07): gate (b) is an owner risk decision, not a reviewer-signature gate

**Decision:** absence of an independent security review or reviewer signature is not an acceptance or release blocker. The datagram plane may ship only within the technical scope and evidence gates recorded here, with its current Preview/off-by-default limits stated truthfully. Do not claim that it was independently reviewed or audited unless such work actually occurred. Default-on or Stable promotion still requires the applicable implementation, negative-test, benchmark, real-path/LAB evidence and explicit owner acceptance; reviewer sign-off is not one of those requirements.

**Historical wording below is superseded by this owner decision.**

**Historical decision text:** the absence of an independent security review does **not** block a release that ships the
datagram plane **off by default and opt-in**, labelled **Preview**, with no production-readiness claim.
It **does** block every claim that depends on a reviewer having looked: no "reviewed", "audited",
"hardened", "production-ready" or equivalent wording for this plane anywhere in a release note, the
README, the roadmap or the panel, and no promotion of the plane to a default-on path or to `Stable`
semantics before a review by someone other than the implementer exists.

**Rationale:** the owner accepts the documented residual risk based on the available technical evidence and the bounded Preview/off-by-default exposure. Missing external opinion is not a gate. Shipping scope remains limited and reversible by removing the `udp` block.

**Residual risk accepted, named:** no third-party review of the `quinn`/`rustls` integration or of the
hello authorization; the DoS bounds (accept 8 / 8 pending / 2 per IP / 256 flows / 60 s, token bucket
4096 per second burst 512) are the implementer's own numbers, measured only for correctness of the
refusal, never under attack; the payload-protection decision (QUIC/TLS 1.3 AEAD only, no second layer)
rests on the tunnel's existing identity model being sound, which remains a documented S5 technical residual; no human reviewer sign-off is required.

### Decision 15 (owner-delegated, 2026-11-29): the reverse-ingress gap (#244) is refusal, not silence — and does not block this release

**Decision:** `udp` stays **Direct-only** in this release. A config that asks for `udp` on a Reverse
tunnel is **refused at validation** with a named reason, never accepted and silently narrowed. This is
consistent with `Reverse` itself being Preview, and it does not block releasing the Direct plane.

**Rationale:** making the plane work in reverse means splitting `src/udp_relay.rs` into a
client-facing-socket half and a target half and adding a user-facing UDP socket field, because in
Reverse the public node owns the socket the service node owns the destination. That is a refactor with
its own acceptance window, not a release errand. The acceptance in decision 13 measured
`direction=direct` only, so the release notes say exactly that.

**Residual risk accepted, named:** an operator with a working Reverse tunnel cannot carry UDP through
it, and the docs must say so in the same place they say the plane exists. The refusal message names
ADR-0046 decision 3, so the gap is discoverable from the error rather than only from release notes.

### Decision 16 (owner-delegated, 2026-11-29): endpoint-injected loss and jitter are labelled evidence, not path evidence

**Decision:** row 5's numbers (100 sent, 80 received, 80 byte-exact, `loss_pct=20.0`,
`rtt_stdev_ms=12.32`) are cited **only** as evidence that the plane reports loss without retransmitting
when the *destination* drops and delays datagrams. They are never cited as the Iran↔abroad path's own
loss or jitter. The missing real-path measurement does not block this release; it blocks any reliability,
stability or QoS claim, and it stays open on #244.

**Rationale:** injecting at the echo endpoint is the only way to hold the offered load and the drop
pattern exact while measuring what the plane does with it; the distinction is already printed in the row
itself (`mode=endpoint-injected-drop-every-5-with-0-30ms-jitter`) and in review-package §7.1.

**Residual risk accepted, named:** the plane's behaviour under genuine path reordering, real
congestion loss, PMTU black holes and NAT rebinding is unmeasured. It is documented in the release notes
as "not measured", not as "works".

### Decision 17 (owner-delegated, 2026-11-29): the wired plane's own per-tuple benchmark is open, and no performance claim may be made

**Decision:** gate (d) measured the **prototype** (`src/udp_carrier.rs`), not the plane that ships
(`src/udp_relay.rs`); the loopback numbers were 1.5-1.9× slower at the median and 0.62-0.75× the echo
throughput of the TLS 1.3 + Yamux TCP carrier. That measurement stands for the prototype and no other.
Re-running the tuple benchmark against the wired plane does not block this release **because no
performance claim is made for it at all** — the release notes carry the prototype's "no benefit shown"
line and nothing else. It stays open on #244 and blocks any throughput, latency or "faster than TCP"
claim.

**Rationale:** a Preview, opt-in capability can ship with an honest "unmeasured" performance posture;
what it cannot do is borrow the TCP carrier's numbers or the prototype's.

### Decision 18 (owner-delegated, 2026-11-29): release artifacts contain the plane; the runtime keeps it off and inert

**Decision:** `v0.4.0`'s published artifacts are built with `--features udp-carrier`, so an operator can
opt in from a downloaded artifact without rebuilding. The *runtime and config default* stays off: a
config with no `udp` block binds no datagram socket, opens no QUIC endpoint and changes nothing, which
row 0 of the acceptance now proves on the released bytes. This supersedes the "no user-facing surface"
half of decision 8, which was conditioned on (b) and (e); (e) is delivered and (b) is decision 14.

**Enforcement, not intention:** `release.yml` builds with the feature **and** fails the release if the
staged binary or the package-installed binary does not contain the plane's ALPN (`baft-udp-datagram/1`);
`.github/workflows/udp-lab.yml` has a `release_tag` mode that downloads the published release, verifies
it against `SHA256SUMS`, installs it with the package's own `scripts/install.sh --destdir`, and runs the
whole eight-row acceptance with that binary — row 0 with the default config, rows 1-7 with the opt-in
one. The default build (no feature) still contains no plane, and the `udp-carrier` CI job keeps asserting
that.

**Residual risk accepted, named:** the released binary is larger and carries a QUIC stack that a user
who never writes a `udp` block does not use. That is the price of "opt in without a rebuild", and it is
recorded here rather than discovered by a user reading `ldd`.

### Decision 19 (owner-delegated, 2026-11-29): the plane publishes its own status, and the agent reports it

**Decision:** a running plane publishes `$RUNTIME_DIRECTORY/udp.json` (`udp_version: 1`) every
`session_status::COUNTER_SECONDS` (5 s) and once on shutdown, and `GET /v1/status` gains a `udp` member
built only from that file. Before this decision an operator could enable the plane and then had no way to
tell, from the product, whether it was listening, serving or dropping datagrams: the counters existed
only in a per-session log line.

**Contract of `udp.json`** (same rule as `session.json`/`counters.json`/`health.json`: counters, ids,
states and timestamps only — never addresses, payload, identities or error text):

| Key | Meaning |
|---|---|
| `udp_version` | `1`; anything else is treated as absent |
| `pid` | writing process; a dead or mismatched pid makes the file absent |
| `mode` | `serve` (exit side, owns the QUIC endpoint) or `forward` (user-facing socket) |
| `state` | `starting`, `listening` (bound, no session), `serving` (≥1 authorized session), `stopped` |
| `sessions_active` / `sessions_total` | live authorized sessions / sessions since this process started |
| `received` | datagrams this plane took in: from the peer session (`serve`) or from local clients (`forward`) |
| `forwarded` | datagrams handed onward: to the target socket (`serve`) or onto the carrier (`forward`) |
| `replied` | return datagrams: replies sent back on the carrier (`serve`) or delivered to clients (`forward`) |
| `dropped_rate`, `dropped_malformed`, `dropped_oversize`, `dropped_no_session`, `refused_flows` | why a datagram was dropped, each counted separately; never merged into one number |
| `not_applicable` | the subset of those counters this plane's `mode` cannot move **at all**: `["dropped_no_session"]` for `serve` (it has no datagram path that exists before a session) and `["dropped_rate"]` for `forward` (it owns no token bucket). A `0` in a listed counter means "impossible in this mode", not "did not happen". Additive: the counters keep their names and numeric type, an empty list means the mode is unknown to this build, and a reader that ignores the list sees the document it saw before |
| `last_activity_unix` | last datagram handled, or `null` when none has been |
| `max_datagram_bytes` / `max_payload_bytes` | the constants this build enforces |
| `publisher` | the status writer's own health: `state` (`starting`, `running`, `stopped`, `dead`), `published_unix` (last successful write, or `null`), `failed_writes_total`, `last_failure_unix` (or `null`). A failed write cannot appear in the document it failed to write; the next successful one names the gap, and a task that dies leaves `state: dead`. Additive: a reader that ignores the block sees the document it saw before |

**`GET /v1/status.udp`:** `configured` (does this node's config carry a `udp` block), `available`, `state`,
`mode`, `sessions_active`, `sessions_total`, `counters`, `not_applicable` (the same list as the file, or
`null` when the plane's document predates it), `publisher` (the file's own block, or `null` when it
predates the field), `last_activity_unix`, `max_*`, `sampled_unix`, `age_s`, and a `reason` when the
object is not measured. Three honest outcomes, and nothing else: `not-configured` (no `udp` block — a
`udp.json` left by an earlier configuration is ignored), `unknown` (configured but no current sample:
the unit published nothing — not running, an older version, or a build without the feature — its
`udp.json` is older than three publish intervals, which is what a permanently failing write leaves
behind, or its `publisher.state` is `dead`, which is answered at once because a fresh timestamp from a
dead writer is not evidence; the `pid` check catches a dead process, not a dead task), and the published
state itself. A stale document is not passed through with a growing `age_s`:
it is not current evidence, so the object says `unknown` with a `reason` and withholds the counters. The
panel's Overview shows the same object (state pill plus received/replied and active sessions) and says
`not configured` / `unavailable` instead of `0`.

**The publisher reports itself, not only the plane.** A failed write cannot be put into the document it
failed to write, so `publisher` carries the writer's own health: `state` (`starting` until the task first
publishes, `running`, `stopped` after a clean shutdown, `dead` when the task ended without being asked
to), `published_unix`, `failed_writes_total` and `last_failure_unix`. A failed write is printed to the
unit's journal on its first occurrence and about once a minute while it lasts, and the next successful
sample names the gap. A publisher that dies no longer leaves a quiet `serving`: the supervisor
republishes the plane's last known state with `publisher.state: dead`, and the agent reports `unknown`
immediately instead of accepting the fresh timestamp as evidence. The block is additive, `udp_version`
stays `1`, and a reader that ignores it sees the document it saw before.

**Not claimed:** `transport.udp` in the engine catalogue stays `Unknown`/`false` and no tuple becomes
`measured`; these counters are datagrams and sessions, not bytes, not throughput, not loss on the real
path; a `serving` state says an authenticated session exists, not that any particular application works.
The per-session `UDP_CARRIER_SESSION` log line keeps its existing fields and now prints that session's own
delta, so the LAB's log-based evidence keeps its meaning while `udp.json` reports the process total. It
also carries `dropped_oversize`, because an oversized reply is discarded inside the session's own reply
loop and had no per-session visibility before. It deliberately does not carry `dropped_no_session`: that
counter belongs to the forwarding plane (`not_applicable` on `serve`), so printing it here would put a
zero that cannot move in front of an operator — the very reading this contract exists to prevent.

**Evidence:** unit tests cover the contract, the version and pid filters, and the three honest outcomes of
`/v1/status.udp`; the panel's decision table covers the card. The two-host LAB gains **row 8**, which
launches both planes with `RUNTIME_DIRECTORY` set exactly as the unit does in production and, with the
plane carrying the traffic of rows 1-5, asserts on both hosts that the published file has `udp_version: 1`,
the expected `mode`, `state: serving`, `sessions_total >= 1`, a `pid` that is the live process, no
IPv4-looking string anywhere in it, and positive `received`/`forwarded` on the exit side and
`received`/`replied` on the entry side.

#### Release gate summary after decisions 14-19

| Item | Blocks `v0.4.0`? | Blocks what instead |
|---|---|---|
| Independent reviewer/signature | Not required — owner decision 14 and SECURITY_ACCEPTANCE_POLICY.md | Do not claim an audit that did not occur; default-on/Stable still require technical acceptance and owner authorization |
| Reverse direction for datagrams (#244) | No — decision 15 | Any "UDP works in Reverse" claim |
| Real-path loss/jitter | No — decision 16 | Reliability/SLA/QoS claims |
| Wired-plane per-tuple benchmark | No — decision 17 | Any performance claim |
| Plane inside the artifact, off by default | Yes — decision 18, enforced in `release.yml` and row 0 | — |
| Plane status observable to the operator | No — decision 19, delivered in `v0.5.0` | — |

## Risks to measure, not assume

- UDP may be filtered, rate-limited or shaped on some paths. Whether it works on the Iran-to-abroad path is unknown and must be measured in LAB before any user-facing claim.
- Amplification and reflection: the listener must not answer unauthenticated datagrams with larger responses (address validation, retry token or equivalent).
- Path MTU and fragmentation; NAT rebinding; reordering.
- Interaction with the policy interface: engines declare `datagram: Supported` only after evidence (ADR-0044 decision 4).

## Acceptance (all required before Preview is announced)

These are gates (a)-(f) of the decision above; accepting this ADR does not shorten or waive any of
them: documented threat analysis and owner risk disposition; fuzz target for the datagram parser/handshake; CI two-process test
(loopback); real two-host LAB run with one-at-a-time rule, isolated and cleaned up; per-tuple
benchmark against the TCP carrier with an evidence label; documented fail-closed and DoS behaviour.
LAB is shared and serialized with other work.

## Consequences

- Positive: a path to remove TCP head-of-line blocking for latency-sensitive classes without privileges. Until the acceptance gates pass, the honest product answer to "does UDP help?" stays **Unknown**, and Gaming/Trading keep only their tunnel-internal queueing claims on TCP.
- Accepted scope: an implementation may now start behind `udp-carrier`, in the order (a), (c), (d) — dependency/licence review, fuzz and CI loopback, benchmark. Nothing user-facing and no Preview label is authorised before (b) and (e) as well.
- Implementation note (2026-11-27): (a) is the [dependency/licence review](TP-U_DEPENDENCY_AND_LICENCE_REVIEW.md); (c) is the prototype harness — a bounded datagram frame and hello with QUIC helpers, a fuzz target, and a CI-enforced two-process loopback test that completes a real handshake and one datagram round-trip; (d) is `src/udp_carrier_bench.rs`, which compares the real datagram session with the product's TLS 1.3 + `tunnel::yamux_config` stream carrier for 64 B and 1024 B payloads, writes a `baft-udp-carrier-bench/1` artifact in CI, and enforces only echo integrity and conservative ratio bounds. Gate (c) proves the parsers refuse malformed input without crashing and that a loopback session works; gate (d) reports loopback latency percentiles and echo throughput (release run 2026-11-27: UDP median 1.5-1.9x slower than TCP; no benefit shown) and proves the harness and its CI artifact work. Neither gate measures head-of-line blocking under competing load, real paths, filtering or NAT rebinding, so nothing here supports a performance claim; (f) is the [fail-closed/DoS analysis](TP-U_FAIL_CLOSED_AND_DOS.md), delivered 2026-11-27 with five
prototype tests pinning handshake, loss, close, malformed and oversize behaviour, and an explicit
unverified list (source-address validation/retry, handshake concurrency, flood limits); (b) and (e)
remain open.
- Cost: a second transport to audit and operate; larger attack surface (unauthenticated UDP exposure).
- Risk: benefit may be nil on paths that filter UDP; the evidence gate applies.

## Rejected

- Raw sockets or kernel tunnelling (needs privileges).
- Custom congestion control without an audit.
- Silent TCP fallback.
