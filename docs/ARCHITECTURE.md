# BAFT-TUNNEL Architecture

**Verified implementation snapshot:** 6 December 2026, `main` `0f77f0da3e1ab92fbec158dce661bc5e2101168f` (see [M06_AUDIT_2026-12-03.md](M06_AUDIT_2026-12-03.md) for the per-area audit behind this text). This document describes the implemented local product, not the aspirational multi-node architecture. See [PRODUCT_ROADMAP.md](PRODUCT_ROADMAP.md) and the ADRs for gated future work. Latest release is `v0.5.0`; the last release that claims Stable maturity is `v0.3.1`.

## Product boundary

BAFT-TUNNEL is an owner-controlled Linux server-to-server tunnel product. The GitHub repository is publicly viewable, but no licence is granted. The core is Rust. The product is not a customer, subscription, reseller, or billing panel. Third-party integrations may use a future stable API, but a central control plane/Fleet is not currently implemented.

The BAFT main engine is an optional, separately pinned Go process under ADR-0019. It is not Rust code copied into this repository and is not the default engine.

## Implemented components

- **Tunnel runtime:** Rust CLI and runtime; Tokio async execution; rustls TLS 1.3 mutual authentication for `tcp-tls`; Yamux multiplexing; bounded framing, sessions, streams, queues and deadlines.
- **Engines:** `tcp-tls` is the supported pre-release engine. Direct has two-host evidence; Reverse is a real outbound-only path but remains Preview. `noise-tcp` is Experimental Direct only. The BAFT engine is a separate pinned process and Preview Direct only; guided setup cannot yet configure it.
- **Local Agent:** a per-host loopback HTTP API, installed as a dedicated systemd service. It exposes local status, diagnostics, desired-state validation, lifecycle operations, audit, traffic and PKI pairing operations. It is not a central controller and does not manage a remote fleet.
- **Panel:** served by the local Agent in two forms from the same binary and API. A dependency-free static HTML/CSS/JavaScript panel (Persian RTL and English LTR) stays reachable at `/classic`; a React panel built with Vite, whose build output is committed under `panel-react/dist/`, is the default at `/` and also at `/next/`. The Rust job embeds both and CI checks that the committed bundle matches its sources (`panel-react` job plus the panel's own `check:dist`).
- **CLI and setup:** install, setup plan/init/join, config validation, Apply lifecycle, backup/restore, update/rollback, support bundle and PKI helpers.
- **Persistence:** local files and JSON state; no central database or shared cloud state.

## Connection topology

- **Direct:** the forward node dials the peer's reachable listener and exposes a local ingress.
- **Reverse (`tcp-tls` Preview):** the service-side node initiates the outbound carrier; the public-side node owns the user ingress and forwards logical streams back through the established authenticated connection. It is not merely a label in the hello frame.

Topology selection does not change cryptographic policy. `noise-tcp` Reverse is not accepted and must remain unavailable. Relay and automatic path selection are future work, not implemented capabilities.

## Trust and data plane

For `tcp-tls`, both peers use TLS 1.3 mutual authentication. Peer validation binds the certificate chain, issuing-CA CRL, configured SHA-256 peer pin(s), and the expected URI SAN node identity. CRL status fails closed when missing, malformed, expired, or unverifiable. A CRL bundle holding two lists from the same issuer is refused (the carriers keep one CRL per issuer; a merged list cannot be produced without the CA key, so refusing is the only sound answer), while a bundle with one list per distinct CA still loads. During a controlled CA rollover, the trust bundle may contain multiple CA certificates with one CRL per CA, and the peer may accept up to two distinct pins. The offline CA private key remains outside the nodes; CRL push is an operator-initiated SSH workflow. Both panels render a refused CRL verbatim from the Agent's `crl_error` and `crl_next` fields (see [CRL_FAILURE_OPERATOR_CONTRACT.md](CRL_FAILURE_OPERATOR_CONTRACT.md)); the severity→visual mapping and pill labels are generated from `contracts/crl_failure_surface.json`.

After TLS authentication, a bounded versioned stream-open authorization frame binds the tunnel ID, direction and allowed capability before the fixed local destination is connected. A remote peer cannot choose an arbitrary destination or cause DNS resolution. TLS 1.3 early data is disabled. No plaintext or legacy-TLS fallback exists.

`noise-tcp` uses a separate Noise IK engine and pinned static peer keys; it is Experimental and does not inherit the `tcp-tls` acceptance claims. The BAFT engine is supervised as a separate process and launched only from its hash-verified Engine Store.

## Agent authorization and receipts

The Agent binds to loopback and authenticates local API requests with a token. Privileged host mutations are delegated to fixed root-owned helpers with constrained inputs. Apply operations validate the desired action, use idempotency and rollback where implemented, and record secret-free receipts/audit events. The Agent's local status is not a central desired-state controller. Missing or stale evidence is `unknown`; an observed session or heartbeat alone never means `ready`. Apply receipts keep `ready` Unknown by design.

## Host and key custody baseline

The supported baseline is Ubuntu 22.04 LTS with systemd 249. Node private keys are provisioned with root-only source permissions and delivered to the tunnel service using `LoadCredential=`. This protects access through service-scoped delivery but is not encryption at rest. `LoadCredentialEncrypted=` is optional on systemd 250+ and is not required or available on the baseline LAB hosts. No TPM-backed signing claim is made.

The installed Agent and tunnel runtime run as separate unprivileged service identities. The panel/API is local to each host. There is no multi-tenant control plane, no remote Jobs and no signed remote desired state. A **Fleet** path exists as Preview code and is not a released capability: `src/fleet*.rs`, the Agent's `/v1/fleet/nodes` and `/v1/fleet/enroll*` routes, the `baft-tunnel-fleet` run mode for a hub, and the root `baft-tunnel-control-fleet@NAME` helper that signs node certificates. Its stack is still under review in PR #445, so no Fleet behaviour is claimed as accepted.

## Operations and evidence

The installer, service lifecycle, PKI helpers, CRL update/rollback, backup/restore and guarded update paths have unit, CI and selected two-host LAB evidence. Evidence is always tied to its exact SHA and run. A hosted CI test, local test, simulation and real two-host LAB are different evidence classes. Current release state is `v0.5.0` (Preview datagram plane, opt-in) against `v0.3.1` as the last Stable-maturity release; the transport-health gate was last proven end to end on the two LAB hosts by run [47068530739](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47068530739) on `main` `27aa66e`.

No firewall mutation is performed by the product. Unknown firewall state remains Unknown. Active forwarded TCP streams are closed on carrier loss or service shutdown; they are not transparently migrated or resumed.

## Deferred work and phase boundary

Deferred: Relay, automatic path selection and failover, additional transports (WebSocket), signed remote desired state, remote Jobs and a multi-tenant control plane. Do not describe these planned capabilities as implemented.

Two capabilities that older revisions of this page listed as deferred are now partly implemented and must be described with their real limits:

- **Multiple tunnels per host** is supported: systemd instances `baft-tunnel@NAME` with per-instance config and control sockets (ADR-0036).
- **The UDP datagram carrier** is implemented behind the non-default `udp-carrier` cargo feature and an opt-in `udp` config block, so released default builds still carry no datagram plane. It is Preview, Direct only, and `transport.udp` stays `Unknown`; reverse-direction datagrams, real-path loss/jitter, NAT rebinding and PMTU, and a per-tuple benchmark of the wired plane remain open (ADR-0046 decisions 14-17, #244). Independent reviewer sign-off is not an acceptance gate.

S5 technical findings and evidence gaps remain tracked, but independent/external reviewer sign-off is **not** a project, Stable, or release acceptance gate under [SECURITY_ACCEPTANCE_POLICY.md](SECURITY_ACCEPTANCE_POLICY.md). Historical review plans are superseded. Applicable exact-SHA tests, fuzzing, LAB evidence and owner disposition of residual risks remain required. This architecture document does not itself authorize a Stable release or production deployment.
