# Licence metadata and owner decision history

## Current decision — 2026-12-26 (proposed for review)

The owner explicitly approved AGPL-3.0-only for the BAFT-TUNNEL core and web panels after being informed of the redistribution, modification and network-use source obligations. This supersedes the earlier proprietary choice for the newly licensed source revision only. `LICENSE`, `NOTICE`, root and fuzz Cargo metadata and panel package metadata are consistent; the npm lock root already declared AGPL-3.0-only. Android and third-party material remain outside the project-owned grant. The separate engine isolation and no unlicensed copying rules remain in force.

### Preflight evidence (base `cd03902cd48754dd592c5a6b0fc69b123f4d8318`)
- Main history lists owner identities and automation authors; no clearly identified external human author was found. This is evidence, not proof of title to every line. The prior owner decision records the web panel as owner-created; no third-party AGPL code was copied into it. Preserve external licenses and notices. Refrain from claiming ownership over third-party works.
- The exact base `phase1-rust` push workflow succeeded; its `cargo deny check licenses sources` step uses the existing restrictive allowlist. Cargo.lock and fuzz/Cargo.lock contain only registry packages plus the respective local crate; no dependency is changed in this proposal. An exact-head repeat remains required.
- React npm lock: all 119 non-root entries declare licenses (MIT 110, ISC 5, Apache-2.0 2, BSD-3-Clause 1, CC-BY-4.0 1). The latter is caniuse-lite data; preserve its terms. Existing Vazirmatn OFL notices are retained. This metadata scan does not constitute a complete legal audit of all distributed assets.

### Mandatory future release gate (not a release authorization)
Before publishing any newly licensed binary or install package, verify that the corresponding source for the exact tag/commit, build/install scripts and panel sources are available to recipients under AGPL, and include the license, NOTICE, relevant third-party attribution/license notices, and a source-access notice in the actual package and distributed release assets. Update both the local staging script and CI release packaging consistently; test extracted artifacts and the network-use source opportunity where applicable. Do not re-label or overwrite prior signed proprietary release artifacts. Do not ship until the new exact-head checks and artifact-level licensing acceptance pass. No binary release, deployment, or signing is part of this PR.

## Historical record (superseded for the newly licensed source revision)

Historical status: **RESOLVED 2026-12-07 — owner chose Option A.** `panel-react/package.json` now declares
`LicenseRef-Proprietary`, matching `Cargo.toml` and the README. The panel is the owner's own work
(ADR-0054) and no third-party AGPL source was copied into it. Third-party dependency licences
(React 19.2.9, react-dom 19.2.9 — both MIT; devDependencies Vite, TypeScript, etc. — all permissive)
are preserved and unaffected.

Baseline of the facts below: `main` `dbdd453d40e1a6010b2106365f5fd903a5e94349`, 2026-11-29. Re-check with the
commands at the end; this page does not restate anything it did not read from the tree.

## What the tree declares

| Place | Declared licence | Note |
|---|---|---|
| `Cargo.toml` (the product crate) | `license = "LicenseRef-Proprietary"` | with `publish = false` |
| Repository root | **no `LICENSE` file** | the metadata is the only statement |
| `README.md` (licence section) | "no open-source license is granted: **all rights are reserved**" | explicitly forbids redistribution/reuse without written permission |
| `panel-react/package.json` | `"license": "LicenseRef-Proprietary"` | with `"private": true`; resolved 2026-12-07 (Option A) |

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

## Resolution (2026-12-07)

Owner chose **Option A**: `panel-react/package.json` licence set to `LicenseRef-Proprietary`, matching
`Cargo.toml` and the README. The panel is the owner's own work (ADR-0054) and no third-party AGPL source was
copied into it. The inconsistency is closed; a single licence statement now describes the whole product.

Third-party dependency licences are preserved: React 19.2.9 and react-dom 19.2.9 (MIT); devDependencies
(Vite 7.3.8, TypeScript 5.9.2, etc.) are all permissive. No AGPL code enters the proprietary core.

## Re-check (read-only)

```bash
grep -n '^license' Cargo.toml                     # LicenseRef-Proprietary
ls LICENSE* 2>/dev/null                           # currently nothing at the root
node -p "require('./panel-react/package.json').license"   # LicenseRef-Proprietary (resolved 2026-12-07)
grep -n 'include_str!.*panel-react' src/agent.rs  # the panel is embedded in the binary
grep -n 'all rights are reserved' README.md
```
