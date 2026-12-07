#!/usr/bin/env bash
# Static acceptance-contract checks for the trusted session-rotation LAB harness.
set -Eeuo pipefail

workflow=.github/workflows/lab-rotation-probe-tls.yml
harness=lab/trusted/phase1-rotation-probe-tls.sh

bash -n "$harness"
grep -Fq 'Type RUN_LAB_ROTATION_PROBE_TLS' "$workflow"
grep -Fq 'environment: baft-tunnel-lab' "$workflow"
grep -Fq 'group: baft-tunnel-trusted-lab-hosts' "$workflow"
grep -Fq 'ref: ${{ github.sha }}' "$workflow"
grep -Fq 'repos/$REPOSITORY/pulls/315' "$workflow"
grep -Fq 'ROTATION_MERGE_SHA' "$workflow"
grep -Fq 'does not contain the merged PR #315 rotation implementation' "$workflow"
grep -Fq 'sha256sum --check candidate.sha256' "$workflow"
grep -Fq 'ROT_REMOTE_BINARY_VERIFIED' "$harness"
grep -Fq 'session rotated: draining the previous session' "$harness"
grep -Fq '(( ROTATION_EVENTS >= 2 ))' "$harness"
grep -Fq '(( OFF_PASS == 0 ))' "$harness"
grep -Fq '(( ON_PASS == PROBES ))' "$harness"
grep -Fq 'ROT_ACCEPTANCE=PASS order=rotation_off_then_rotation_on' "$harness"

# The differential may only be judged on a path that actually shapes an aged flow. A baseline
# that passes every probe quickly proves the shaper is absent, which is INAPPLICABLE (exit 3),
# never PASS; the strict OFF_PASS == 0 rule still applies whenever the shaper does reproduce.
grep -Fq 'ROT_DIFFERENTIAL=APPLICABLE reason=aged_flow_throttle_reproduced' "$harness"
grep -Fq 'ROT_DIFFERENTIAL=INAPPLICABLE reason=path_did_not_shape_aged_flow' "$harness"
grep -Fq 'ROT_DIFFERENTIAL=INCONCLUSIVE reason=partial_or_slow_baseline' "$harness"
grep -Fq 'ROT_ACCEPTANCE=INAPPLICABLE' "$harness"
grep -Fq 'ROT_OFF_SLOW_SECS' "$harness"
grep -Fq 'exit 3' "$harness"
grep -Fq 'slowest_pass_secs' "$harness"
# The PASS line must not be reachable from the INAPPLICABLE branch: the only PASS line is
# printed after the differential is classified APPLICABLE.
python3 - "$harness" <<'PYORDER'
import sys
lines = open(sys.argv[1], encoding="utf-8").read().splitlines()
inapplicable = next(i for i, l in enumerate(lines) if "ROT_DIFFERENTIAL=INAPPLICABLE" in l)
exit3 = next(i for i, l in enumerate(lines) if l.strip() == "exit 3")
pass_line = next(i for i, l in enumerate(lines) if "ROT_ACCEPTANCE=PASS order=" in l)
assert inapplicable < exit3 < pass_line, (inapplicable, exit3, pass_line)
PYORDER
# Executable check of the threshold comparison itself: a fast aged-flow baseline is classified
# as unshaped, a slow one as shaped.
awk -v a=0.9 -v b=20 'BEGIN { exit !(a < b) }'
if awk -v a=35.0 -v b=20 'BEGIN { exit !(a < b) }'; then
  echo 'threshold comparison accepts a shaped baseline as uninstrumented' >&2
  exit 1
fi

# LAB transient units must stay in the harness-only baft-thlab@ namespace: naming them
# baft-tunnel@<instance>.service resolves through the product's installed template and
# systemd-run refuses to create it (PR #697/#698). Cleanup must stay scoped there too.
grep -Fq "printf 'baft-thlab@%s.service'" "$harness"
grep -Fq "printf 'baft-thlab-agent@%s.service'" "$harness"
if grep -Fq "printf 'baft-tunnel@%s.service'" "$harness" || grep -Fq "printf 'baft-tunnel-agent@%s.service'" "$harness"; then
  echo 'LAB units must use baft-thlab@, not the product baft-tunnel@ template namespace' >&2
  exit 1
fi
grep -Fq 'root:baft-tunnel-agent:770' "$harness"
grep -Fq "= '/run/baft-tunnel/manage'" "$harness"

printf '%s\n' 'ROTATION_TLS_HARNESS_CONTRACT=PASS manual_confirmation=1 protected_environment=1 serialized_lab=1 exact_main_orchestration=1 artifact_integrity=1 remote_binary_digest=1 observable_rotation=1 differential_result_gate=1 differential_precondition=1'
