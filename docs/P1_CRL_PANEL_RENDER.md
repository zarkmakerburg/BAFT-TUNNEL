# P1: the admin panel reports a refused CRL with the agent's cause, not a bare "unknown"

**Scope:** `panel/ui.js` (the warnings list), `panel/pages.js` (the Servers CRL row), `panel/i18n.js` (two labels), `scripts/panel-qa/crl-refused.js` + `scripts/panel-qa/fixtures/crl-refused.json` (new), `src/agent.rs` (one test that keeps the fixture honest), `.github/workflows/phase1-rust.yml` (`panel-ui` job). No product behaviour changed.
**Level of evidence:** headless Chromium against the real panel markup with the agent's own payloads, plus Rust unit/CI. **No LAB, no independent review, no real installed node or browser observed.**
**Date:** 2026-12-06. **Base `main`:** `a76facbafc9617b5339304e6054c147b1a2c9693`.
**Follows:** [P1_CRL_OPERATOR_SURFACE.md](P1_CRL_OPERATOR_SURFACE.md), which made `/v1/security`, `/v1/status` and `baft-tunnel security` name the cause and left the panel unrendered against it.

## 1. The gap, at its cause

The carrier builds its verifier from the CRL file, so while the file does not load **every new connection is
refused**. The agent had been taught to say so; the panel had not, and the reason was structural rather than
wording:

* `panel/ui.js` `U.warnings()` **re-derived** certificate and CRL state from `security.certificate_seconds_remaining`
  and `security.crl_seconds_remaining` and never read `GET /v1/status` `warnings`. A refused CRL has
  `seconds_remaining: null` by design, so the derivation produced **no warning at all** — the Overview warnings card
  and the notification badge said nothing while the node refused every connection.
* the panel's own severity vocabulary is `bad | warn | info`; `warnList` maps it through `SEV` and would render the
  agent's new `error` severity as pill key `sev.undefined` with an unstyled `w-error` class — an assumption about the
  old `warning` severity, not a rendering of the agent's.
* `panel/pages.js` printed the Servers trust row's CRL cell as `life(sec.crl_seconds_remaining) || '—'`, which for a
  refused file is the same `—` a node with no CRL at all shows.

## 2. What changed

* `U.agentWarnings()` renders `GET /v1/status` `warnings` as the agent wrote them, and `U.warnings()` prefers that
  list. Severity is mapped once, `error → bad`, `warning → warn`, `info → info`, anything unknown → `warn` (never a
  silent `info`). The local derivation survives only for an agent that publishes no list, so an older agent still gets
  the behaviour it had.
* `crlCell()` in the Servers card shows a `bad` pill (`crl.refused`) with the agent's `crl_error` and `crl_next`
  verbatim, LTR-isolated, instead of a lifetime the file does not have; a loadable CRL still shows its lifetime.
* The panel derives nothing about CRL state any more and cannot disagree with the endpoint: it prints the same strings
  the agent publishes, and `crl_next` is the same value the agent puts in the warning (asserted in Rust).

## 3. Evidence

**Fixture.** `scripts/panel-qa/fixtures/crl-refused.json` holds the agent's payload for a real pair CA
(`pair_ca::create`): `readable` from the CA's own `ca.crl`, `refused` from that file concatenated with itself (two
lists from one issuer). The temporary CA directory is replaced by `<ca>` so the file is host-independent.

**Rust keeps the fixture honest.** `agent::tests::the_panel_crl_fixture_is_what_the_agent_publishes_for_a_refused_bundle`
builds the bundle again, calls the real `security()` and `status_warnings()`, scrubs the path, and compares every field
of both sections; a change in the loader's message, the remedy text or the warning's severity fails the `rust` job.

**Browser.** `scripts/panel-qa/crl-refused.js` serves `panel/` and answers `/v1/*` with those payloads, in English and
Persian, for both a loadable CRL and the refused one. It asserts the rendered cause **equals** `crl_error` and the
rendered remedy **equals** `crl_next` (`innerText` of the marked elements), that the Overview prints the agent's warning
text and next action with an error pill (`li.w-bad`, no `sev.undefined`), that the notification badge is no longer
silent, that the old "expires in less than 7 days" line is gone, that the Servers CRL row does not read as a merely
missing file, and that there are no page errors. 32/32 pass; the readable case still shows `100 days` / `۱۰۰ روز`.

**Sensitivity, measured.**
* Reverting only `panel/` to the pre-change tree: **14 of 32** checks fail (7 per language).
* Keeping the agent list but removing `error`'s mapping: exactly the two intended checks fail —
  `overview renders the error severity as an error, not sev.undefined`.
* Both files were restored byte-identical (`diff -q` clean) before the passing run.

## 4. Commands

```sh
export PATH=$HOME/.cargo/bin:$PATH
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --bin baft-tunnel -- agent::tests::the_panel_crl_fixture_is_what_the_agent_publishes_for_a_refused_bundle --exact
# --exact needs the module path; a bare name filters to nothing and still prints `0 passed ... ok`.
cargo test --locked --bin baft-tunnel -- agent::tests:: --nocapture
NODE_PATH=<node_modules with playwright@1.56.1> node scripts/panel-qa/crl-refused.js
```

CI runs the Rust test in the `rust` job and the browser script in `panel-ui` (`node --check` first). The script needs
Chromium and nothing else — no agent, no network, no root.

## 5. What is proven, and what is not

**Proven at this level:** for the payload the agent actually produces from a real duplicate-issuer bundle, the real
panel markup shows the cause and the fitting remedy, in both UI languages, and a loadable CRL keeps its old
presentation with no warning.

**UNKNOWN, with the reason:**
* **No real installed node and no operator browser were observed.** The panel was driven in headless Chromium with the
  agent's JSON, not against a live agent on an installed host; fonts, layout at other widths and assistive technology
  were not exercised.
* **The accessibility audit does not cover these states.** `panel-ui`'s axe run renders its own mocked pages, so the
  refused-CRL Overview and Servers states are outside it. The new elements reuse existing pill/card markup and labels,
  but no axe measurement was taken for them.
* **No LAB evidence and no independent review.** Nothing here is two-host evidence, `transport.udp` stays `Unknown`,
  the datagram plane stays **Preview**, and no tuple becomes `measured`.
* **The panel remains a read surface only:** it cannot fix the file; the remedy text still points at
  `apply-crl.sh`/`push-crl.sh`, and `push-crl.sh --no-restart` over SSH to a systemd node is still blocked on a
  registered host.
