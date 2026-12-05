# P0: the accessibility gate measured the panel mid-animation

**Status:** fixed at the harness, proved against a reproducing environment. This is a **CI-reliability**
defect in `scripts/panel-qa/a11y-axe.js`, not a contrast-token defect: settled colours pass AA, and the
failure only exists while the panel's entry animation is in flight. No axe rule, impact level or
threshold changed, and nothing was disabled, skipped or retried into green.

| | |
|---|---|
| Severity | **High** for the merge gate (it failed a green tree), **none** for the shipped UI |
| Rule and node (CI) | `serious color-contrast`, `.segmented > button:nth-child(2)` |
| Classified as | **harness timing** — the audit sampled a view mid-fade |
| Reproduced | **yes**, deterministically (§3) |
| Fixed in | `scripts/panel-qa/a11y-axe.js` (measurement only), `.github/workflows/phase1-rust.yml` (diagnostic) |
| Panel source changed | none — no colour, token or markup changed |

## 1. What CI reported

PR #666 head `4944feb`, run [47571436786](https://github.com/zarkmakerburg/BAFT-TUNNEL/actions/runs/47571436786),
job `panel-ui` (`145834974477`), attempt 1. The check-run annotation carried only
`Process completed with exit code 1.` — no rule, no selector. Step 8's own log names both:

```
NOTE moderate heading-order on 8 page-runs, e.g. .res:nth-child(1) > h3:nth-child(5)
FAIL serious color-contrast on 1 page-runs, e.g. .segmented > button:nth-child(2)
A11Y_AXE=FAIL (1 blocking violations)
```

One blocked node in **one** of the sweep's 72 page-runs (2 viewports × fa/en × dark/light × 9 pages).
The same panel tree passed the same step on `f2131ad` (job 145823638065) and on the #665 head
(job 145819580910), so the gate was intermittent, not the panel.

## 2. Where the colour comes from

`.segmented > button` is a segmented control (`panel/panel.css:126-128`):

- the pressed option is `background: var(--accent); color: var(--accent-fg)` — settled **#04202f on
  #5cc8ff** in dark and **#ffffff on #0a5fa8** in light, both far above 4.5:1;
- the unpressed options are transparent on `--surface-2` with `--fg`, also far above it.

Settled, the whole sweep is clean: **72 of 72 page-runs** produced no serious or critical violation
(§4). So the token pair is not the defect.

## 3. The cause, with file:line

The panel animates every view it mounts: `panel/app.js:348` builds
`class: sameView ? 'view' : 'view enter'`, `panel/panel.css:107` runs `animation: rise var(--t-base)`
(200 ms) from `opacity: 0`, and `panel/panel.css:312-314` staggers the same animation across each
card in the grid with `animation-delay` up to 160 ms — so parts of a page are still fading up to
**360 ms** after the view mounts. The mount itself happens when `BAFT.load()` resolves
(`panel/app.js:329-351`), i.e. after the API round trip, not at `page.goto`.

The audit waited a fixed `page.waitForTimeout(500)` after `page.goto` and then measured
(`scripts/panel-qa/a11y-axe.js`, the page loop, before this change). axe blends an element's colours
with its ancestors' **opacity**, so a sample taken while the card is at 0.5-0.7 opacity reports
contrast that never exists in the settled UI. A slow response or a starved renderer pushes the fade
past the fixed wait and the audit measures mid-fade — which is why it happened once in 72 page-runs
on CI and never on an idle machine.

Measured on the real panel with axe-core 4.10.2 (Chromium), view at `opacity: 0.727`:

| node | reported | settled |
|---|---|---|
| `button[lang="en"]` (language segmented) | **3.37:1** (#071827 on #357195) | 8.9:1 |
| `.segmented[aria-label="Theme"] > button:nth-child(1)` | **3.37:1** | 8.9:1 |
| `.field:nth-child(1) > .sub` | **3.03:1** (#5b6379 on #0e1528) | 9.0:1 |

The failing selector family CI reported — `.segmented > button` — is exactly the pressed-option
target above.

## 4. Fix

`scripts/panel-qa/a11y-axe.js`:

- **`settled(page)`** waits on observable state instead of a clock: `document.fonts.ready`, no
  `[aria-busy="true"]` render in flight, `document.getAnimations()` reporting **no running** animation
  or transition, and then two consecutive animation frames with nothing running. Bounded at 8 s.
- **`measure(page, tags)`** discards a sample whose axe run overlapped a new animation (the 5 s
  refresh can mount a view *while* axe runs), re-settles and retakes it, up to four attempts. If the
  view never settles the result is **kept and marked `unstable`** in the report, so a real violation
  is never hidden; the run prints `A11Y_AXE_SAMPLES settled_after_discarding=<n> unstable=<n>`.
- The rule set, the impacts (`critical,serious`), the 4.5:1 expectation and the exit code are
  unchanged. Nothing is retried because it *failed* — only because the UI was still moving.

`.github/workflows/phase1-rust.yml`: the audit step now writes `BAFT_A11Y_REPORT` and the job uploads
it as `panel-a11y-report` on failure, so a future red run names the rule, the impact and up to five
selectors per violation from the artifact alone (the job log is not readable without admin access,
which is what made this failure hard to see).

## 5. Regression proof

Environment: this chat's Cloud browser (real Chromium, axe-core 4.10.2, the same versions the job
installs), panel served from the workspace by `python3 -m http.server`, API mocked by
`page.route('**/v1/**')` exactly as the audit does. No screenshot, no threshold change.

| Arm | Condition | Iterations | Before (fixed 500 ms) | After (`settled`) |
|---|---|---|---|---|
| A | camera-ready sweep, every page/viewport/lang/theme | 72 page-runs | — | **0** serious, 0 unstable |
| B | mocked API latency 450 ms (fade starts late, as on a loaded agent) | 16 page-runs | 0 serious, but **16/16** samples still needed settling | **0** serious |
| C | CDP `Animation.setPlaybackRate(0.05)` — the 200-360 ms fade stretched to 4-7 s, i.e. the loaded-runner window made certain | 10 runs | **10/10 failed** (`serious color-contrast`, e.g. `div[aria-label="Language"] > button[lang="fa"]` at **2.6:1** with the view at `opacity 0.561`) | **0/10 failed** |
| D | 5 s refresh driven through the app's own `BAFT.refresh(true)` | 25 runs | 0 (the refresh path does not re-apply `enter`) | 0 |

Arm C is the "would have failed before" arm: with the animation stretched, the pre-fix fixed wait
lands inside it every time and fails every time, while the settled measurement waits for the fade to
finish and passes every time with the same rules and the same threshold. Arms A/B/D bound the
natural-speed rate: the window is a 200-360 ms fade inside a ~0.5-1 s page-run, which is the
1-in-72 that CI hit and not something an idle machine reproduces on demand.

The two moderate `heading-order` notes (8 page-runs, `.res … h3`) are unchanged and out of scope
here; they are recorded in roadmap row B6.

## 6. Boundaries

- **CI evidence:** the failing rule and node are the real job's, from its per-step log (§1).
- **Local evidence:** a real Chromium on this VM, driven by the same Playwright and axe versions the
  job installs, plus CDP animation-rate control for arm C. This is not a screenshot review and not a
  manual accessibility audit.
- **Not verified:** the physical-phone pass and a formal human audit (roadmap B6/O3) remain
  **UNKNOWN**; nothing here touches them. No LAB relevance — this is a browser-side audit, not a
  transport path.
- **Unchanged claims:** Reverse / UDP Reverse / Stream Resume stay **Preview**, `transport.udp` stays
  `Unknown`, and no Stable, Production or independent-review claim is made.
