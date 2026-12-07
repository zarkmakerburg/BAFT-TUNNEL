#!/usr/bin/env bash
# Static acceptance-contract checks for the trusted CLI-pairing LAB harness (ADR-0050).
set -Eeuo pipefail

workflow=.github/workflows/lab-cli-pair.yml
harness=lab/trusted/phase1-cli-pair.sh

bash -n "$harness"
grep -Fq 'Type RUN_LAB_CLI_PAIR' "$workflow"
grep -Fq "if: \${{ github.ref == 'refs/heads/main' }}" "$workflow"
grep -Fq 'environment: baft-tunnel-lab' "$workflow"
grep -Fq 'group: baft-tunnel-trusted-lab-hosts' "$workflow"
grep -Fq 'cancel-in-progress: false' "$workflow"
grep -Fq 'ref: ${{ github.sha }}' "$workflow"
grep -Fq 'ref: ${{ needs.validate-candidate.outputs.candidate_sha }}' "$workflow"
grep -Fq 'required_checks=(rust ubuntu-2204-baseline lab-config)' "$workflow"
grep -Fq 'git merge-base --is-ancestor "$REQUESTED_SHA" "$GITHUB_SHA"' "$workflow"
grep -Fq 'git cat-file -e "$REQUESTED_SHA:src/pair_flow.rs"' "$workflow"
grep -Fq 'sha256sum --check candidate.sha256' "$workflow"
grep -Fq 'run: bash lab/trusted/phase1-cli-pair.sh' "$workflow"
# The candidate build job must never receive LAB credentials.
if awk '/^  build-candidate:/{inside=1} /^  two-host-pair-lab:/{inside=0} inside && /secrets\./{found=1} END{exit !found}' "$workflow"; then
  echo 'pair candidate build job has access to secrets' >&2
  exit 1
fi
test "$(grep -c 'secrets\.' "$workflow")" = 4

# The harness runs the documented commands, not a parallel path, and refuses host verification
# weakening, host-account creation, firewall/route/sysctl changes and persistent units.
grep -Fq "pair offer --name" "$harness"
grep -Fq "pair accept - " "$harness"
grep -Fq "code_delivery=stdin" "$harness"
grep -Fq -- "--location iran" "$harness"
# The tampered code must mutate the payload middle, not the last base64 character (non-canonical
# trailing bits can decode to the same bytes and make the negative control a no-op).
grep -Fq 'TAMPER_AT=$(( ${#OFFER_CODE} / 2 ))' "$harness"
if grep -Fq 'TAMPERED="${OFFER_CODE%?}' "$harness"; then
  echo 'negative control tampers with the last base64 character' >&2
  exit 1
fi
grep -Fq 'TUNNEL_PORT=18300' "$harness"
grep -Fq 'SERVICE_PORT=18080' "$harness"
# Regression: a command substitution that returned quoted text inside an already quoted remote
# command made the remote script arrive with an unmatched quote; the preflight died at
# "unexpected EOF" before it contacted a host (run 47764250133). This renders the preflight exactly
# as the harness builds it and syntax-checks what a host would receive.
grep -Fq "extra_unit_assert=\"! systemctl is-active --quiet '\$ECHO_UNIT'\"" "$harness"
python3 - "$harness" <<'PYQUOTE'
import subprocess, sys, tempfile, os
lines = open(sys.argv[1], encoding="utf-8").read().splitlines()
start = next(i for i, l in enumerate(lines) if 'ssh_host "$side" "set -eu' in l)
end = next(i for i in range(start + 1, len(lines)) if lines[i] == '  "')
call = "\n".join(lines[start:end + 1])
prelude = '''
set -Eeuo pipefail
side=abroad
REMOTE_BASE=/opt/baft-pair-lab-1
INSTANCE=pairlab-1
ECHO_UNIT=echo-1
extra_unit_assert="! systemctl is-active --quiet 'echo-1'"
tunnel_unit_for() { printf 'baft-thlab@%s.service' "$1"; }
ssh_host() { printf '%s\\n' "$2" > "$REMOTE_TEXT"; }
'''
with tempfile.TemporaryDirectory() as tmp:
    out = os.path.join(tmp, "remote.txt")
    script = os.path.join(tmp, "preflight.sh")
    open(script, "w", encoding="utf-8").write(prelude + call + "\n")
    subprocess.run(
        ["bash", script], check=True, env={**os.environ, "REMOTE_TEXT": out}, cwd=os.path.dirname(os.path.abspath(sys.argv[1]))
    )
    remote = open(out, encoding="utf-8").read()
    check = subprocess.run(["bash", "-n"], input=remote, text=True, capture_output=True)
    assert check.returncode == 0, ("the rendered preflight script does not parse:", check.stderr, remote[:400])
print("PAIR_PREFLIGHT_REMOTE_SYNTAX_OK")
PYQUOTE
grep -Fq 'unset LAB_SSH_PRIVATE_KEY LAB_SSH_KNOWN_HOSTS' "$harness"
grep -Fq 'StrictHostKeyChecking=yes' "$harness"
if grep -Fq 'StrictHostKeyChecking=no' "$harness"; then
  echo 'pair harness disables host verification' >&2
  exit 1
fi
for forbidden in 'useradd ' 'ufw ' 'iptables ' 'nft ' 'sysctl -w' 'ip route add' 'reboot'; do
  if grep -Fq "$forbidden" "$harness"; then
    echo "pair harness performs a forbidden host change: $forbidden" >&2
    exit 1
  fi
done
if grep -Fqi 'setcap' "$harness"; then
  echo 'pair harness grants capabilities' >&2
  exit 1
fi
grep -Fq "printf 'baft-thlab@%s.service'" "$harness"
if grep -Fq "printf 'baft-tunnel@%s.service'" "$harness"; then
  echo 'LAB units must use baft-thlab@, not the product baft-tunnel@ template namespace' >&2
  exit 1
fi
grep -Fq "rm -rf '\$REMOTE_BASE'" "$harness"
grep -Fq "test ! -e '\$REMOTE_BASE'" "$harness"
grep -Fq 'PAIR_REMOTE_BINARY_VERIFIED' "$harness"
grep -Fq 'PAIR_FINGERPRINTS_MATCH' "$harness"
# Both fingerprints must be read with a value-only pattern: the offer side prints the value
# mid-sentence, so a fixed field index reads the wrong word (run 47770851748).
grep -Fq '[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}' "$harness"
if grep -nE 'fingerprint.*awk|awk.*fingerprint' "$harness"; then
  echo 'fingerprints are parsed by field index' >&2
  exit 1
fi
grep -Fq 'PAIR_CONFIG_SHAPE_OK' "$harness"
grep -Fq 'PAIR_NEGATIVE_TAMPERED_CODE' "$harness"
grep -Fq 'PAIR_ROTATION_EVENTS' "$harness"
grep -Fq 'PAIR_RECOVERY=PASS' "$harness"
grep -Fq 'PAIR_ACCEPTANCE=PASS' "$harness"

# A refused tampered code must be checked for leftovers before the real accept runs, and the
# acceptance verdict must come after the data-path, rotation and recovery evidence.
python3 - "$harness" <<'PYORDER'
import sys
lines = open(sys.argv[1], encoding="utf-8").read().splitlines()
tampered = next(i for i, l in enumerate(lines) if "PAIR_NEGATIVE_TAMPERED_CODE refused=1" in l)
real_accept = next(i for i, l in enumerate(lines) if "PAIR_LAB_ACCEPT" in l)
shape = next(i for i, l in enumerate(lines) if "PAIR_CONFIG_SHAPE_OK" in l)
rotation = next(i for i, l in enumerate(lines) if "PAIR_ROTATION_EVENTS=" in l)
recovery = next(i for i, l in enumerate(lines) if "PAIR_RECOVERY=PASS" in l)
verdict = next(i for i, l in enumerate(lines) if "PAIR_ACCEPTANCE=PASS" in l)
assert tampered < real_accept < shape < rotation < recovery < verdict, (tampered, real_accept, shape, rotation, recovery, verdict)
PYORDER

# The verdict must not be reachable before every graded probe: each probe failure exits non-zero.
grep -Fq 'probe paired-64k 65536 || exit 1' "$harness"
grep -Fq 'probe paired-2m 2097152 || exit 1' "$harness"
grep -Fq 'probe paired-after-rotation 2097152 || exit 1' "$harness"
grep -Fq 'probe after-restart 2097152 || exit 1' "$harness"
grep -Fq '(( ROTATION_EVENTS >= 1 ))' "$harness"
grep -Fq '(( TAMPERED_RC != 0 ))' "$harness"

printf '%s\n' 'CLI_PAIR_HARNESS_CONTRACT=PASS manual_confirmation=1 protected_environment=1 serialized_lab=1 exact_main_orchestration=1 artifact_integrity=1 remote_binary_digest=1 documented_commands=1 tampered_code_refused=1 rotation_default_graded=1 recovery_graded=1 scoped_cleanup=1'
