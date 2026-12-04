# Licence metadata: root versus `panel-react` (tracked, unresolved)

Status: **OPEN — owner decision required.** Nothing is relicensed by this document and no distributed file changes
because of it. It records a verified inconsistency in the repository's own metadata so it is tracked before
distribution rather than discovered afterwards.

Baseline of the facts below: `main` `dbdd453d40e1a6010b2106365f5fd903a5e94349`, 2026-11-29. Re-check with the
commands at the end; this page does not restate anything it did not read from the tree.

## What the tree declares

| Place | Declared licence | Note |
|---|---|---|
| `Cargo.toml` (the product crate) | `license = "LicenseRef-Proprietary"` | with `publish = false` |
| Repository root | **no `LICENSE` file** | the metadata is the only statement |
| `README.md` (licence section) | "no open-source license is granted: **all rights are reserved**" | explicitly forbids redistribution/reuse without written permission |
| `panel-react/package.json` | `"license": "AGPL-3.0-only"` | with `"private": true`; that package is the operator panel |

`panel-react` is not a side artefact: its built output is committed (`panel-react/dist/assets/app.js`,
`app.css`) and compiled into the product binary — `src/agent.rs` serves them through `include_str!`. A published
`baft-tunnel` tarball therefore contains the React panel's compiled output.

## Why this is a real inconsistency, not a formatting detail

`AGPL-3.0-only` is a copyleft licence that grants redistribution and demands a source offer; "all rights reserved"
grants nothing and forbids redistribution. Both statements currently describe the same shipped bytes, so at least one
of them is wrong:

- if `AGPL-3.0-only` is correct for the panel, then distributing the binary distributes AGPL-licensed content and the
  README's "all rights reserved / do not redistribute" contradicts it;
- if the README and `LicenseRef-Proprietary` are correct for everything, then the panel's `license` field is a false
  copyleft claim on the owner's own work.

Neither branch is a code bug; both are distribution problems. The existing ADRs do **not** decide this:
[ADR-0019](ADR-0019-baft-engine-host.md) fixes BAFT's own AGPL status as a separate process,
[ADR-0038](ADR-0038-rakhsh-licence-boundary.md) and [ADR-0043](ADR-0043-rakhsh-code-copy-policy.md) keep third-party
AGPL code out of the core, and [ADR-0054](ADR-0054-react-local-agent-panel.md) records that the panel is the owner's
TypeScript/React work. None of them says what `panel-react`'s own `license` field should be.

## Options (owner decides; the agent does not pick)

| # | Option | Effect | Cost / risk |
|---|---|---|---|
| A | Set `panel-react/package.json` to the core's licence (`UNLICENSED` or `LicenseRef-Proprietary`) | One licence statement for the whole product; matches README | Requires the owner's written confirmation that no third-party AGPL source was copied into the panel (ADR-0054 says the panel is the owner's work), and an audit of the panel's dependency licences |
| B | Keep `AGPL-3.0-only` and honour it: add the licence text, a source offer for the committed `dist` and the panel source | Honest copyleft compliance for the panel | The product's README and distribution terms must then describe an AGPL component inside a proprietary binary; users gain redistribution rights for that component |
| C | Ship the panel as a separate AGPL package served from disk instead of embedding it | Keeps the core proprietary and the panel AGPL without mixing them in one binary | Product change (`include_str!` → external assets), packaging and upgrade work, and a new failure mode if the asset directory is missing |

Recommendation for the owner's decision (advisory only): **A**, because the panel is the owner's own code and the
README already states all rights reserved; it is the smallest change and removes the contradiction. B is the choice
if the panel is meant to be free software; C only if the panel must stay AGPL while the core stays proprietary.

## Until the owner decides

- No release notes, README or quickstart may describe the product as a single-licence distribution without naming
  this open item.
- Distribution of a build that embeds `panel-react/dist` carries this issue with it; it is recorded here and on
  Issue #2 rather than resolved silently.
- No file's `license` field is edited by an agent without the owner's recorded choice, because both directions change
  users' rights.

## Re-check (read-only)

```bash
grep -n '^license' Cargo.toml                     # LicenseRef-Proprietary
ls LICENSE* 2>/dev/null                           # currently nothing at the root
node -p "require('./panel-react/package.json').license"   # AGPL-3.0-only
grep -n 'include_str!.*panel-react' src/agent.rs  # the panel is embedded in the binary
grep -n 'all rights are reserved' README.md
```
