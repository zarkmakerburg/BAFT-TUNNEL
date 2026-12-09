# PR stack map — 2026-12-09

Verified from the remote pull requests and the local Git graph on
2026-12-09. `main` on the remote is `ae33b91`. All six pull requests are
open drafts. None of their head commits is in `main`.

## Per-PR verdict

| PR | Base | Head | Keep? | Depends on | Problem found | Fix |
|---|---|---|---|---|---|---|
| #732 | `main` | `android/operator-app-mvp` `73ebab3` | Yes | — | Head carries a merge of `main` (`73ebab3`). Content is Android only. | Keep as is. Merge first in the Android line. |
| #733 | `android/operator-app-mvp` | `android/glass-ui-first-connect-confirm` `40f4d54` | Yes | #732 | Clean Android-only stack on #732. | Keep as is. Merge after #732. |
| #734 | `main` | `feat/operations-tracking` `d258e3a` | Yes | — | Clean Agent-only change (7 files). | Keep as is. Merge before #735. |
| #735 | `main` | `feat/operator-sessions` `f70deef` | Yes | #734 history | Head includes #734 commits (`d258e3a` is an ancestor). Base is `main`, so GitHub shows the #734 files in the diff until #734 merges. | Keep. Merge after #734; the overlap then disappears from the diff. No rewrite needed. |
| #736 | `main` | `feat/panel-management-integration` `13d72c2` | Yes | #735 | Head is `f70deef` + one panel commit. Base is `main`, so GitHub shows the #735 Agent files in the diff. | Keep. Merge after #735. No rewrite needed. |
| #737 | `android/glass-ui-first-connect-confirm` | `feat/android-operator-management` `d98fe83` | Yes, after clean-up | #733, #735 | **Mixed.** The real Android work is one commit, `c57348e` (9 Android files, parent `40f4d54`). But the branch also carries the #735 Agent commits, the #736 panel commit and a merge commit (`d98fe83`), because the branch was pushed from a checkout that already contained them. GitHub therefore shows 26 non-Android files in #737. | Point the branch at `c57348e` with a small Android-only commit on top (see below). The mixed commits stay reachable from #735/#736; no valid change is lost. |

## Clean-up plan for #737 (no force-push of shared history)

`c57348e` already sits directly on `40f4d54` (the #733 head). Its tree is
the Android tree plus the management slice, with no Agent or panel file
changed by that commit itself. So:

1. Create the clean head: `c57348e` + a tiny commit that only adds the
   unified-product notes for Android (version fields stay untouched; see
   the policy, section 3, for the release-time rule).
2. Use the GitHub API to move `feat/android-operator-management` to that
   clean head. This is a branch ref move inside one feature branch, not a
   history rewrite of `main` or of any shared branch. The old head
   `d98fe83` stays in the repository history (reachable from #736's tree
   content) and is recorded here.
3. Re-check the PR diff: it must show Android files only.

If the ref move is refused by protection rules, the fallback is: close
#737 and open a new draft PR from the clean head to the same base, with a
link to this map. The old branch is kept until the owner says to delete
it.

## Merge order into `main`

1. #734 (Agent ledger) — base `main`.
2. #735 (Agent sessions) — after #734.
3. #732 (Android skeleton) — base `main`.
4. #733 (Android glass UI) — after #732.
5. #736 (Web panel) — after #735.
6. #737 (Android management) — after #733 and #735.

Each merge keeps its own required checks on its exact head SHA. This map
does not grant merge approval; merges stay owner-gated.
