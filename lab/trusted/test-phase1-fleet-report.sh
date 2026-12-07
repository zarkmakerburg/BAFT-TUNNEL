#!/usr/bin/env bash
# Static acceptance-contract checks for the trusted Fleet report LAB harness.
set -Eeuo pipefail

workflow=.github/workflows/lab-fleet-report.yml
harness=lab/trusted/phase1-fleet-report.sh

bash -n "$harness"
grep -Fq 'Type RUN_LAB_FLEET_REPORT' "$workflow"
grep -Fq 'environment: baft-tunnel-lab' "$workflow"
grep -Fq 'group: baft-tunnel-trusted-lab-hosts' "$workflow"
grep -Fq 'ref: ${{ github.sha }}' "$workflow"
grep -Fq 'repos/$REPOSITORY/pulls/383' "$workflow"
grep -Fq 'does not contain the merged PR #383 Fleet wiring implementation' "$workflow"
grep -Fq 'sha256sum --check candidate.sha256' "$workflow"
grep -Fq 'FL_REMOTE_BINARY_VERIFIED' "$harness"
grep -Fq 'FL_NODE_LIVE' "$harness"
grep -Fq 'a tunnel-profile client certificate was not refused with 403' "$harness"
grep -Fq 'a client without a certificate got an HTTP answer' "$harness"
grep -Fq 'the node is still live at the hub after the member stopped' "$harness"
grep -Fq 'FL_ACCEPTANCE=PASS member_live=1' "$harness"
if grep -Fq 'iptables' "$harness" || grep -Fq 'nft ' "$harness" || grep -Fq 'ip route' "$harness"; then
  echo 'the harness must not change firewall or routes' >&2
  exit 1
fi
if grep -Fq 'echo "$LAB_SSH' "$harness" || grep -Eq 'Bearer \$\(?token|--insecure|curl -k|-k ' "$harness"; then
  echo 'the harness must not print credentials or disable certificate verification' >&2
  exit 1
fi

# A LAB host secret that is not an IP must be refused by the harness's own validation with an
# explicit message and its documented exit code, not by a python traceback and exit 1: a workflow
# log that says only "exit code 1" gives the operator nothing to fix.
if preflight=$(env -i PATH=/usr/bin:/bin HOME="$PWD" \
    LAB_IRAN_HOST=lab-iran.example LAB_ABROAD_HOST=203.0.113.7 \
    LAB_SSH_PRIVATE_KEY=dummy LAB_SSH_KNOWN_HOSTS=dummy \
    CANDIDATE_SHA=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa CANDIDATE_BINARY=/bin/true \
    GITHUB_RUN_ID=1 bash "$harness" 2>&1); then
  preflight_status=0
else
  preflight_status=$?
fi
if [ "$preflight_status" -ne 2 ]; then
  echo "a non-IP LAB host must be refused with exit 2, got $preflight_status: $preflight" >&2
  exit 1
fi
case "$preflight" in
  *'LAB_IRAN_HOST is not an IP address'*) ;;
  *)
    echo "a non-IP LAB host must be named in the refusal: $preflight" >&2
    exit 1
    ;;
esac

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

# The Fleet identity is derived from the ids, not from the hub's address: fleet_run.rs rejects a
# member config whose hub_name is not fleet_ca::dns_name(hub_id), which is what stopped run 47740499237
# ("Member TLS identity must be derived from hub_id") before this was fixed.
grep -F 'subjectAltName=DNS:$HUB_ID.fleet.baft.invalid,URI:baft-fleet-hub://$HUB_ID.fleet.baft.invalid' "$harness"
grep -F 'hub_dns = hub_id + ".fleet.baft.invalid"' "$harness"
grep -F '"hub_name": hub_dns' "$harness"
if grep -F '"hub_name": abroad' "$harness"; then
  echo 'the member hub_name must be the hub id DNS name, not the hub address' >&2
  exit 1
fi
grep -F 'DNS:' "$harness"

# fleet_ca::validate_identity_sans accepts exactly one DNS SAN and one URI SAN, both derived from
# the id, and rejects any other entry. Run 47744698220 died on the IP SAN on the hub leaf and on a
# member leaf that carried no DNS name.
grep -F 'subjectAltName=DNS:$HUB_ID.fleet.baft.invalid,URI:baft-fleet-hub://$HUB_ID.fleet.baft.invalid' "$harness"
grep -F 'subjectAltName=DNS:$NODE_ID.fleet.baft.invalid,URI:baft-fleet://$NODE_ID.fleet.baft.invalid' "$harness"
grep -F 'subjectAltName=DNS:$ROGUE_ID.fleet.baft.invalid,URI:baft-fleet://$ROGUE_ID.fleet.baft.invalid' "$harness"
if grep -F 'IP:$LAB_ABROAD_HOST' "$harness"; then
  echo 'the Fleet hub certificate must not carry an IP SAN; it fails Fleet identity validation' >&2
  exit 1
fi
grep -F -- "--connect-to '\$HUB_ID.fleet.baft.invalid:\$FLEET_PORT:\$LAB_ABROAD_HOST:\$FLEET_PORT'" "$harness"
grep -F 'https://$HUB_ID.fleet.baft.invalid:$FLEET_PORT/v1/fleet/report' "$harness"
if grep -F 'https://$LAB_ABROAD_HOST:$FLEET_PORT/v1/fleet/report' "$harness"; then
  echo 'the negative-control request must verify the hub DNS identity, not dial by address' >&2
  exit 1
fi

printf '%s\n' 'FLEET_REPORT_HARNESS_CONTRACT=PASS manual_confirmation=1 protected_environment=1 serialized_lab=1 exact_main_orchestration=1 artifact_integrity=1 remote_binary_digest=1 member_live=1 negative_controls=1 stale_after_stop=1 no_firewall_changes=1 verified_tls=1'
