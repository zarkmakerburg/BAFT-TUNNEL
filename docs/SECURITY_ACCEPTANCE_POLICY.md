# Security acceptance policy — owner decision

**Effective date:** 2026-12-07  
**Authority:** Project owner decision recorded in BAFT-TUNNEL HQ Issue #2  
**Status:** Binding; supersedes any earlier requirement for an independent reviewer, external auditor, reviewer signature, or independent human sign-off as a project, feature, S5, Stable, or release acceptance gate.

## 1. Owner decision

BAFT-TUNNEL does **not** require an independent or external reviewer to approve a change, close S5, accept a feature, promote a maturity level, or publish a release. No person or agent needs to be recruited, named, assigned, or asked to sign a review solely to satisfy such a gate.

Any older document that lists an independent reviewer, external audit, reviewer signature, or independent human sign-off as a mandatory gate is superseded by this policy. Historical reports and comments remain historical records; they do not reinstate the requirement.

## 2. What remains mandatory

Removing the reviewer-signature requirement does not waive engineering or security acceptance. Applicable requirements remain:

- Required CI and tests must pass on the exact candidate commit SHA.
- Security-sensitive code must have relevant negative, boundary, abuse, replay, authorization, failure-mode, and regression tests appropriate to the changed trust boundary.
- Fuzzing, integration tests, reproducible builds, artifact verification, and real two-host LAB evidence remain required wherever the feature's own acceptance contract calls for them.
- Critical and High findings must be fixed before the affected capability is accepted, or explicitly dispositioned by the owner with a documented, bounded exception where policy and law permit. An agent must not silently waive them.
- Medium, Low, and Informational findings must be documented with impact, mitigation, owner disposition, and any residual limitation.
- Missing evidence remains **UNKNOWN / NOT VERIFIED**. CI, static inspection, local tests, simulation, and real-host LAB are distinct evidence levels.
- No capability may be described as audited, independently reviewed, Stable, or production-ready unless that exact claim is supported by evidence that actually exists.

## 3. S5 disposition

S5 is no longer a reviewer-signature gate. Its technical findings, evidence gaps, and residual risks remain tracked and must be dispositioned using the requirements above. A missing independent human sign-off is not a blocker and must not be reported as an open acceptance item.

The owner may accept documented residual risk or require additional engineering evidence. An owner risk decision does not convert an unrun test into PASS, close an unresolved defect, or create a production-readiness claim.

## 4. Release authorization remains separate

This policy does not itself authorize a merge, tag, signing operation, publication, deployment, or production-host change. Existing explicit owner-authorization gates and exact-SHA release checks remain in force.

## 5. Historical records

Do not delete or rewrite historical audit reports, review comments, findings, or prior decisions merely because this policy changes the acceptance rule. Where an older document is still used as a current checklist or roadmap, update its current status and link this policy. Clearly label superseded plans and stale snapshots as historical.
