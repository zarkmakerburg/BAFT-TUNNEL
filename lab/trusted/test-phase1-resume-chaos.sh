#!/usr/bin/env bash
# Static acceptance-contract checks for the trusted stream-resume chaos LAB harness.
set -Eeuo pipefail

workflow=.github/workflows/lab-resume-chaos.yml
harness=lab/trusted/phase1-resume-chaos.sh

bash -n "$harness"
grep -Fq 'Type RUN_LAB_RESUME_CHAOS' "$workflow"
grep -Fq 'environment: baft-tunnel-lab' "$workflow"
grep -Fq 'group: baft-tunnel-trusted-lab-hosts' "$workflow"
grep -Fq 'ref: ${{ github.sha }}' "$workflow"
grep -Fq 'repos/$REPOSITORY/pulls/365' "$workflow"
grep -Fq 'does not contain the merged PR #365 resume implementation' "$workflow"
grep -Fq 'sha256sum --check candidate.sha256' "$workflow"
grep -Fq 'RES_REMOTE_BINARY_VERIFIED' "$harness"
grep -Fq '"protocol_version": 3' "$harness"
grep -Fq '(( RELAY_CUTS >= 2 ))' "$harness"
grep -Fq '(( RESUME_EVENTS >= 2 ))' "$harness"
# A resume that lands between payload writes continues 0 streams; that is still a resume.
grep -Fq 'session resumed: [0-9]+ streams continued' "$harness"
grep -Fq '(( ${RESUME_STREAMS:-0} >= 1 ))' "$harness"
grep -Fq 'resumed_streams=$RESUME_STREAMS' "$harness"
grep -Fq 'a tunnel service restarted during the chaos run' "$harness"
grep -Fq 'RES_ACCEPTANCE=PASS sha256_equal=1' "$harness"
# Transient unit names must not live in the product's unit-template namespace (see PR #697).
grep -Fq "printf 'baft-thlab@%s.service'" "$harness"
grep -Fq "printf 'baft-thlab-agent@%s.service'" "$harness"
if grep -Fq "printf 'baft-tunnel@%s.service'" "$harness"; then
  echo 'the LAB must not use the product unit-template namespace for transient units' >&2
  exit 1
fi
# The preflight must accept the product's provisioned runtime layout and refuse loudly, never silently.
grep -Fq "!= 'root:baft-tunnel-agent:770'" "$harness"
grep -Fq "'/run/baft-tunnel/manage'" "$harness"
if grep -Fq "test \$(stat -c '%U:%G:%a' \"\$entry\") = root:baft-tunnel:770" "$harness"; then
  echo 'the runtime-path preflight must not fail with a bare test (silent exit 1)' >&2
  exit 1
fi
if grep -Fq 'iptables' "$harness" || grep -Fq 'nft ' "$harness" || grep -Fq 'ip route' "$harness"; then
  echo 'the harness must not change firewall or routes' >&2
  exit 1
fi

printf '%s\n' 'RESUME_CHAOS_HARNESS_CONTRACT=PASS manual_confirmation=1 protected_environment=1 serialized_lab=1 exact_main_orchestration=1 artifact_integrity=1 remote_binary_digest=1 observable_cuts=1 observable_resume=1 no_restarts=1 no_firewall_changes=1'
