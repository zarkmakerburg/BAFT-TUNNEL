# Contract: the CRL-failure operator surface

**Status:** published 2026-12-06. **Machine-readable source:** [`contracts/crl_failure_surface.json`](../contracts/crl_failure_surface.json) — version 1.
**Applies to:** `GET /v1/security`, `GET /v1/status` `warnings`, `baft-tunnel security`, and the admin panel's warnings list and Servers card (`panel/ui.js`, `panel/pages.js`).
**History:** [P1_CRL_OPERATOR_SURFACE.md](P1_CRL_OPERATOR_SURFACE.md) made the agent name the cause of a refusal; [P1_CRL_PANEL_RENDER.md](P1_CRL_PANEL_RENDER.md) made the panel render it. Both left the values unpublished, so only a fixture test stood between them and a silent divergence. This document and that JSON close that gap.

## 1. Why this exists

While a CRL file does not load, the carriers build their verifier from it and **refuse every new
connection**. Four surfaces describe that state, and they must never disagree:

| surface | what it carries |
|---|---|
| `GET /v1/security` | `crl_state`, `crl_seconds_remaining`, `crl_error`, `crl_next` |
| `GET /v1/status` → `warnings[]` | one entry `{id: "crl", state, severity, seconds_remaining, text, next}` |
| `baft-tunnel security` | the state's level, the agent's `crl_error` as the detail, `crl_next` as the next step |
| the panel | the same warning, its severity mapped to a visual, and `crl_error`/`crl_next` on the Servers card |

Before this contract, "what may `crl_next` say" was answerable only by reading `src/agent.rs`. Now the
values live in one file that the agent **compiles in** (`src/crl_contract.rs`), the panel check reads,
and the tests validate against. Changing an operator-facing sentence means changing that file.

## 2. `crl_error`

- **What it is:** the loader's own reason for refusing the CRL file, as a single line.
- **Emitted by:** `GET /v1/security`.
- **Type:** `string | null`. **Null when** the file loads (`crl_state` is `ok`, `renew_soon`,
  `renew_now` or `expired`); **non-null only when** `crl_state` is `unknown`.
- **Shape:** one line — the first line of the loader's error chain — naming the file and the cause.
  Never a multi-line chain, never an empty string.
- **Operator action:** read it as the cause. The identical text is quoted inside
  `warnings[id=crl].text` and printed by `baft-tunnel security` as the component's detail.

## 3. `crl_next`

- **What it is:** the one remedy that fits the cause.
- **Emitted by:** `GET /v1/security` and `GET /v1/status` → `warnings[id=crl].next` (the same value in
  both places).
- **Type:** `string | null`. **Null when** the file loads; **non-null when** `crl_state` is `unknown`.
- **Shape:** exactly one of the published remedies below, chosen by the first remedy whose
  `when_reason_contains` appears in `crl_error`, else the catch-all (which is always the last entry).
- **Operator action:** do that, and nothing else. For a bundle with two lists from one issuer this is
  **not** a renewal — renewing reproduces the same refused shape.

### Published remedies

| cause | remedy (`crl_next`) |
|---|---|
| `crl_error` contains `two CRLs from the same issuer` | replace the CRL file with one list per issuer (scripts/pki/apply-crl.sh already rejects a bundle with two lists from one issuer), then confirm with crl-status.sh |
| anything else | run baft-pki.sh renew-crl on the offline CA, check it with crl-status.sh, then distribute it with push-crl.sh |

## 4. CRL states and the warning

`crl_state` takes exactly these values: `ok`, `renew_soon`, `renew_now`, `expired`, `unknown`. `ok`
raises **no** warning; every other state raises exactly one entry in `GET /v1/status` `warnings`,
placed first when present (`warnings[0]`).

| `crl_state` | warning `severity` | warning `text` |
|---|---|---|
| `expired` | `error` | the CRL has expired; peers refuse every connection until a renewed CRL is installed |
| `renew_now` | `error` | the CRL expires in under 72 hours; push-crl.sh will refuse it, renew it now |
| `renew_soon` | `warning` | the CRL expires in under 7 days |
| `unknown` | `error` | the CRL file cannot be used, so this node refuses every new connection: {reason} |

`{reason}` is the agent's `crl_error` for that same file. `seconds_remaining` is the CRL lifetime in
seconds, negative when expired, and **null** when the file does not load — nothing is invented.

## 5. The severity set, and how the panel shows it

The agent may emit exactly two severities on this surface, and the set is closed: **`error`** and
**`warning`**. A severity outside it is a contract violation, not a variant; the contract check
rejects it.

The panel's own visual severity set is wider (`bad`, `warn`, `info`) because it also carries local
warnings. The mapping the panel must use for the agent's values is:

- `error` → `bad`
- `warning` → `warn`

`error` renders with the error glyph, the `sev.error` label and the `bad` colour class; `warning`
renders with the warning glyph and the `sev.warning` label. A severity the mapping does not cover is
never given a stronger visual than `warn`.

Neither panel restates that mapping or those label keys. `scripts/panel-contract/generate.mjs` writes
`panel/crl-contract.js` and `panel-react/src/crl-contract.generated.mjs` from this contract, and both
panels read those generated modules, so changing the contract and regenerating is the only way to
change what the panel shows. A stale or hand-edited generated module fails
`node scripts/panel-contract/generate.mjs --check` (the `panel-ui` job) and
`crl_contract::tests::the_panel_modules_are_generated_from_the_contract`. The generator also refuses a
label key that `panel/i18n.js` does not translate in both languages, so the pill cannot fall back to a
raw `sev.*` key.

## 6. The invariant

**The panel renders the agent's values verbatim.** It shows `warnings[].severity` through the mapping
above and `warnings[].text` / `warnings[].next` exactly as the agent wrote them, and it shows
`crl_error` / `crl_next` exactly as `/v1/security` published them. It must not derive CRL state from
`crl_seconds_remaining`, must not hold its own copy of these sentences, and must not substitute its own
remedy — that is what made the panel silently say nothing while every connection was refused. The
panel's local derivation survives only for an agent that publishes no `warnings` list at all, and that
path is not a CRL-failure surface.

## 7. How this is enforced

| check | what it fails on |
|---|---|
| `crl_contract::tests::the_contract_parses_and_is_complete` | a state without a severity or text, a `severity_values` entry no state uses, a state severity missing from `severity_values`, a panel mapping that misses a severity or invents one, a second catch-all remedy |
| `crl_contract::tests::the_published_document_quotes_the_contract` | this document omitting a field name, a severity, a remedy text or a `severity` → `visual` mapping |
| `crl_contract::tests::a_severity_or_remedy_the_contract_does_not_publish_is_rejected` | the validator accepting `fatal`, a hand-written next action, or `renew_soon` carrying `error` |
| `agent::tests::a_refused_crl_matches_the_published_crl_failure_contract` | a real pair CA whose `ca.crl` is concatenated with itself producing a `crl_state`, `crl_error`, `crl_next`, warning id, severity, text or next that the contract does not describe; also drift injected into a copy of the real warning |
| `scripts/panel-qa/crl-refused.js` (in the `panel-ui` job) | the panel rendering a cause or remedy that differs from the contract, a severity mapped to the wrong visual, a pill label that is not the contract label translated, the page loading a generated module that is not the contract, or a missing/extra mapping |
| `crl_contract::tests::the_panel_modules_are_generated_from_the_contract` | a generated panel module that no longer carries a published severity, visual mapping or label key |
| `node scripts/panel-contract/generate.mjs --check` (in the `panel-ui` job) | a stale or hand-edited `panel/crl-contract.js`, `panel-react/src/crl-contract.generated.mjs` or its declarations |
| `panel-react/test/warn-view.test.mjs` (in the `panel-react` job) | the React panel re-deriving a CRL warning the agent published, rendering a text or next that differs from the contract, or reading a severity map or label that is not the generated one |

The emitter reads the same JSON at compile time, so the values cannot drift by editing Rust alone: the
agent builds severity, id, text and remedy from the contract, and a state the contract does not cover
raises no warning rather than an invented one.

## 8. Out of scope

- This contract fixes the CRL surface, not the certificate warning (`warnings[id=certificate]`) or the
  update/pin/availability warnings; the same contract shape can be extended to them later.
- It does not change when a CRL is refused, what the loader accepts, or any carrier behaviour.
- It makes no claim about the two-host LAB, `transport.udp`, real-path loss/NAT/PMTU or the forward
  plane; those remain **UNKNOWN** (LAB-blocked) and the plane stays **Preview**.
