#!/usr/bin/env bash
# Contract test for the two-host policy LAB: the stage must refuse to run half-authored, must
# prove the pack engaged for a profile and stay silent for the control, must clean up with a
# run-bounded pattern, and the measurement tool must really move bytes (checked on loopback here,
# on the LAB hosts in the workflow).
set -Eeuo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
stage="$root/lab/real-hosts/policy-lab-stage.sh"
tool="$root/lab/real-hosts/policy-lab-measure.py"
wf="$root/.github/workflows/policy-lab.yml"
work="$(mktemp -d)"
port=$(( 20000 + RANDOM % 20000 ))
server_pid=""
cleanup() {
  [[ -n "$server_pid" ]] && kill "$server_pid" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

for f in "$stage" "$tool" "$wf"; do
  test -f "$f" || { echo "missing $f" >&2; exit 1; }
done
bash -n "$stage"
python3 -c 'import ast,sys; ast.parse(open(sys.argv[1]).read())' "$tool"

# --- the stage refuses to start without its inputs ---------------------------------------
if env -u POLICY_LAB_BINARY -u POLICY_LAB_PKI -u LAB_IRAN_HOST bash "$stage" >"$work/refuse.log" 2>&1; then
  echo "stage ran without required inputs" >&2; exit 1
fi
grep -q 'Missing LAB_IRAN_HOST' "$work/refuse.log"

# --- evidence and control assertions the stage must carry --------------------------------
grep -F 'policy pack engaged: profile=' "$stage" >/dev/null
grep -F 'env -u BAFT_TUNNEL_POLICY_PACK' "$stage" >/dev/null
grep -F 'control arm engaged the pack; the comparison would be invalid' "$stage" >/dev/null
grep -F 'did not prove the pack engaged on both hosts' "$stage" >/dev/null
grep -F 'E2E_REMOTE_TMP_CLEANUP side=$side result=pass' "$stage" >/dev/null
grep -F 'POLICY_LAB_FW_DRIFT side=$side result=none' "$stage" >/dev/null
grep -F 'POLICY_LAB_LISTENERS_UNCHANGED side=$side result=pass' "$stage" >/dev/null
grep -F 'POLICY_LAB_HOST_CLEANUP side=$side result=PASS' "$stage" >/dev/null
grep -F 'POLICY_LAB_ARM arm=$label' "$stage" >/dev/null
grep -F 'evidence=LAB' "$stage" >/dev/null
grep -F '[[ "${ARM_LIST[0]}" == control ]]' "$stage" >/dev/null
grep -F '(( PROFILE_ARMS + MECH_ARMS >= 1 ))' "$stage" >/dev/null
# A profile row is selected by the config field, a mechanism arm only by the switch: the two must
# not collapse into one, and a mechanism arm must never be counted or reported as a triple.
grep -F 'balanced/1|gaming/1|trading/1|streaming/1|bulk/1) echo profile' "$stage" >/dev/null
grep -F 'window/*) echo "window-cap:${1#window/}"' "$stage" >/dev/null
grep -F '${1//\//:}' "$stage" >/dev/null
# the quantum-isolating arm exists, keeps its window explicit, and reaches the switch as
# `window-sched:<window>:<quantum>:<cap>` rather than through the default-window `sched` path
grep -F 'winsched/*) rest="${1#winsched/}"' "$stage" >/dev/null
grep -F 'echo "window-sched:${rest//\//:}"' "$stage" >/dev/null
grep -F 'winsched arm '\''$arm'\'' quantum must be 1024-window' "$stage" >/dev/null
grep -F 'winsched arm '\''$arm'\'' window must be 262144-4194304' "$stage" >/dev/null
grep -F 'winsched arm '\''$arm'\'' cap must be quantum-1048576' "$stage" >/dev/null
# the window-sched value the arm maps to is the product's own grammar, so a rename here cannot
# silently become an unknown switch value that the binary ignores
grep -F 'window-sched:<bytes>[:<quantum>[:<cap>]]' "$root/src/policy_relay.rs" >/dev/null
grep -F '[[ "$(arm_kind "$arm")" == profile ]] && policy=' "$stage" >/dev/null
grep -F '[[ "$KIND" == profile ]] && profile_field="$arm"' "$stage" >/dev/null
grep -F 'profile_arms=$(( PROFILE_ARMS * ENGINE_COUNT )) mechanism_arms=$(( MECH_ARMS * ENGINE_COUNT ))' "$stage" >/dev/null
# every row is measured per engine, so the run's arm total is the list times the engine count
grep -F 'arms=$(( ${#ARM_LIST[@]} * ENGINE_COUNT )) arms_per_engine=${#ARM_LIST[@]} engines=$ENGINE_LIST_LABEL' "$stage" >/dev/null
# each engine runs the same arm list, and every line names the engine it was measured on
python3 - "$stage" <<'PYE'
import sys
text = open(sys.argv[1]).read()
assert 'WORK_ITEMS+=("$engine $arm")' in text, 'the engine loop must replay the arm list'
assert text.count('engine=$engine carrier=tcp') == 2, 'both arm lines must carry their engine'
assert 'engine=tcp-tls carrier=tcp' not in text, 'no arm line may hardcode one engine'
PYE
# a mechanism arm's bounds are checked before its numbers can reach the switch
python3 - "$stage" <<'PY3'
import sys
text = open(sys.argv[1]).read()
for needle in ('window_bytes >= 262144 && window_bytes <= 4194304',
               'quantum >= 1024 && quantum <= 262144',
               'cap >= quantum && cap <= 1048576'):
    assert needle in text, needle
assert text.index('window arm') < text.index('arm_switch()')
PY3
# the profile id keeps its slash in the config, but files use a safe label that also names the
# engine, so one run's tcp-tls and noise-tcp artifacts for an arm cannot overwrite each other
grep -F 'label="${arm//\//-}-$engine"' "$stage" >/dev/null
# an unvalidated value must never reach bash arithmetic expansion
python3 - "$stage" <<'PY2'
import re, sys
text = open(sys.argv[1]).read()
assert text.index('must be 4-256') < text.index('BULK_BYTES=$(( SIZE_MIB << 20 ))'), \
    'SIZE_MIB reaches arithmetic expansion before its bounds are checked'
PY2
# the workflow's own post-run cleanup has the same rule, and it is the copy that had the bug:
# an unbracketed pattern there killed the remote shell before it could report its verdict
wf="$(dirname "$stage")/../../.github/workflows/policy-lab.yml"
grep -F "pkill -TERM -f '\$d/[p]olicy-lab-measure.py'" "$wf" >/dev/null
grep -F "pgrep -f '\$d/[bp]'" "$wf" >/dev/null
if grep -F "pkill -f '\$d/policy-lab-measure.py'" "$wf" >/dev/null; then
  echo "the workflow's cleanup pattern can match its own shell" >&2; exit 1
fi
# teardown patterns cannot match the shell that runs them
grep -F "policy-lab-measure[.]py" "$stage" >/dev/null
if grep -F "pkill -TERM -f '\${pattern}policy-lab-measure.py'" "$stage" >/dev/null; then
  echo "an unbracketed teardown pattern can match its own shell" >&2; exit 1
fi
# the firewall is compared with a real snapshot, and a change says what moved
grep -F 'nft --stateless list ruleset' "$stage" >/dev/null
grep -F 'fw-before-$side.txt' "$stage" >/dev/null
grep -F 'fw-after-$side.txt' "$stage" >/dev/null
# the hosts' own fail2ban churn is reported, not silently included in or excused from the check
grep -F 'without_fail2ban' "$stage" >/dev/null
grep -F 'POLICY_LAB_FW_UNRELATED side=$side fail2ban=none' "$stage" >/dev/null
grep -F 'baft_fw_rules=$baft_rules' "$stage" >/dev/null
grep -F 'only_fail2ban' "$stage" >/dev/null
# a failed post-run read must fail the check, not pass as an empty ruleset
grep -F 'fw_read=0' "$stage" >/dev/null
grep -F '"$fw_read" == "1"' "$stage" >/dev/null
grep -F 'diff -u "$WORK/fw-before-$side.txt"' "$stage" >/dev/null
grep -F 'firewall is not readable on $side' "$stage" >/dev/null
# the workflow's own defaults must be able to clear the sample floor
grep -F "default: '128'" "$wf" >/dev/null
grep -F "default: '20'" "$wf" >/dev/null
# the probe samples only inside the bulk window, at a floor of loaded samples
grep -F -- '--ready-file probe.ready --bulk-json send-$label.json' "$stage" >/dev/null
grep -F -- '--start-file probe.go --wait-file probe.ready' "$stage" >/dev/null
grep -F 'touch probe.done' "$stage" >/dev/null
grep -F 'probe_bulk_window=${probe_bulk_window:-unknown}' "$stage" >/dev/null
grep -F "probe had no bulk window to filter to" "$stage" >/dev/null
# a repeated arm would read the previous run's JSON
grep -F "is listed twice" "$stage" >/dev/null
# a rerun clears its own artifacts first
grep -F 'rm -f sink-$label.json send-$label.json probe-$label.json' "$stage" >/dev/null
# an unreadable engagement log must not count as "not engaged"
grep -F "read=fail" "$stage" >/dev/null
grep -F "could not read an engagement log" "$stage" >/dev/null
# a measured arm that did not deliver its bytes fails the run
grep -F 'if (( sha_ok != 1 )); then FAILED=1; fi' "$stage" >/dev/null
grep -F 'exit 1' "$stage" >/dev/null

# --- the arm grammar maps to the product's switch values, exercised rather than grepped --------
# --- the engine list is exercised, not only grepped -------------------------------------------
eval "$(sed -n '/^validate_engines() {/,/^}/p' "$stage")"
[[ "$(validate_engines tcp-tls)" == " tcp-tls " ]] || { echo "a single tcp-tls engine must be accepted" >&2; exit 1; }
[[ "$(validate_engines tcp-tls noise-tcp)" == " tcp-tls noise-tcp " ]] || {
  echo "a tcp-tls + noise-tcp run must be accepted" >&2; exit 1; }
for refused in "noise-tcp" "noise-tcp tcp-tls" "udp" "tcp-tls udp" "tcp-tls tcp-tls" ""; do
  # shellcheck disable=SC2086
  if validate_engines $refused >/dev/null 2>&1; then
    echo "validate_engines accepted '$refused', which cannot give a comparable pair" >&2; exit 1
  fi
done
unset refused

# --- a noise config carries no TLS material, and a tcp-tls one keeps it ------------------------
# Both functions build JSON heredocs, whose own closing braces sit at column 0, so they are cut by
# brace depth rather than by the first line that is only a brace.
extract_function() { # name -> that function's source on stdout
  python3 - "$stage" "$1" <<'PYF'
import sys
text = open(sys.argv[1]).read()
start = text.index(f"{sys.argv[2]}() {{")
depth = 0
for end in range(start, len(text)):
    if text[end] == "{":
        depth += 1
    elif text[end] == "}":
        depth -= 1
        if depth == 0:
            print(text[start:end + 1])
            break
PYF
}
eval "$(extract_function arm_kind)"
eval "$(extract_function engine_config)"
eval "$(extract_function write_config)"
REMOTE_DIR=/run/lab TP=18300 SINK_PORT=18094 ENTRY_PORT=18080 LAB_ABROAD_HOST=192.0.2.10
ENTRY_PIN=entrypin EXIT_PIN=exitpin NOISE_ABROAD_PUB=abroadpub NOISE_IRAN_PUB=iranpub
write_config bulk/1 serve "$work/serve-tls.json" tcp-tls
write_config bulk/1 forward "$work/forward-tls.json" tcp-tls
write_config bulk/1 serve "$work/serve-noise.json" noise-tcp
write_config bulk/1 forward "$work/forward-noise.json" noise-tcp
python3 - "$work" <<'PYC'
import json, sys
w = sys.argv[1]
tls_serve = json.load(open(f"{w}/serve-tls.json"))
tls_forward = json.load(open(f"{w}/forward-tls.json"))
noise_serve = json.load(open(f"{w}/serve-noise.json"))
noise_forward = json.load(open(f"{w}/forward-noise.json"))
for doc, mode in ((tls_serve, "serve"), (tls_forward, "forward")):
    assert doc["engine"] == "tcp-tls", doc
    assert doc["peer_fingerprint"] and doc["ca"] and doc["cert"] and doc["key"], doc
    assert "noise_peer_public" not in doc, doc
assert tls_forward["server_name"] == "exit.bench", tls_forward
for doc in (noise_serve, noise_forward):
    assert doc["engine"] == "noise-tcp", doc
    for gone in ("ca", "crl", "cert", "peer_fingerprint", "server_name"):
        assert gone not in doc, (gone, doc)
    assert doc["key"].endswith(".noise"), doc
# each side pins the other side's static public key, and the profile still reaches the config
assert noise_serve["noise_peer_public"] == "iranpub", noise_serve
assert noise_forward["noise_peer_public"] == "abroadpub", noise_forward
assert noise_serve["policy"] == {"profile": "bulk/1"}, noise_serve
assert noise_forward["policy"] == {"profile": "bulk/1"}, noise_forward
print("policy-lab engines: tcp-tls keeps its TLS material, noise-tcp carries none")
PYC
unset REMOTE_DIR TP SINK_PORT ENTRY_PORT LAB_ABROAD_HOST ENTRY_PIN EXIT_PIN NOISE_ABROAD_PUB NOISE_IRAN_PUB

# --- the arm grammar maps to the product's switch values, exercised rather than grepped --------
eval "$(sed -n '/^arm_switch() {/,/^}/p' "$stage")"
for pair in "control|" "window/262144|window-cap:262144" \
            "sched/16384/65536|sched:16384:65536" \
            "winsched/2097152/65536/262144|window-sched:2097152:65536:262144" \
            "winsched/2097152/8192/32768|window-sched:2097152:8192:32768"; do
  arm="${pair%%|*}"
  want="${pair#*|}"
  got="$(arm_switch "$arm")"
  [[ "$got" == "$want" ]] || {
    echo "arm_switch '$arm' produced '$got', expected '$want'" >&2
    exit 1
  }
done
unset arm want got

# --- cleanup kills only this run's directory --------------------------------------------
grep -F "pattern=\"/tmp/\${token}/\"" "$stage" >/dev/null
if grep -E 'pkill +-[A-Z]+ +-f +.?(baft-tunnel|python3|policy-lab-measure)' "$stage" >/dev/null; then
  echo "a teardown pattern is not bounded to the run directory" >&2; exit 1
fi

# --- the workflow builds the pack, pins the commit and never runs anywhere but main ------
grep -F 'cargo +1.88.0 build --locked --release --features policy-pack' "$wf" >/dev/null
grep -F '[[ "$CANDIDATE_SHA" == "$GITHUB_SHA" ]]' "$wf" >/dev/null
grep -F "github.ref == 'refs/heads/main'" "$wf" >/dev/null
grep -F 'group: baft-tunnel-trusted-lab-hosts' "$wf" >/dev/null
grep -F 'RUN_LAB_POLICY' "$wf" >/dev/null
grep -F 'policy-lab-stage.sh' "$wf" >/dev/null
grep -F 'POLICY_LAB_TMP_CLEANUP_AFTER side=$side result=pass' "$wf" >/dev/null
grep -F 'UDP has no arm here and stays NOT TESTED' "$wf" >/dev/null
# nothing here installs, starts a unit or touches the firewall
if grep -E 'systemctl (start|enable|restart)|iptables |nft (add|insert|delete)|ufw ' "$stage" "$wf" >/dev/null; then
  echo "the policy LAB must not change host state" >&2; exit 1
fi

# --- the tool measures real bytes on loopback -------------------------------------------
python3 "$tool" server --port "$port" --bulk-size 134217728 --idle 3 --json "$work/sink.json" >"$work/server.log" 2>&1 &
server_pid=$!
for _ in $(seq 1 40); do grep -q listening "$work/server.log" 2>/dev/null && break; sleep 0.1; done
# window: the probe waits for the go file (raised after the sender connects) and stops when the
# bulk finishes, exactly as the stage does on the hosts.
python3 "$tool" probe --target "127.0.0.1:$port" --interval-ms 5 --max-seconds 60 \
  --go-file "$work/go" --stop-file "$work/stop" --ready-file "$work/ready" \
  --bulk-json "$work/send.json" --json "$work/probe.json" >/dev/null 2>&1 &
probe_pid=$!
python3 "$tool" send --target "127.0.0.1:$port" --size 134217728 --start-file "$work/go" \
  --wait-file "$work/ready" --json "$work/send.json" >/dev/null &
send_pid=$!
wait "$send_pid"
touch "$work/stop"
wait "$probe_pid"
# the sink writes its mid-run record when the bulk completes and its final one when it exits;
# wait for the process so the numbers read below are the final measurement
for _ in $(seq 1 60); do kill -0 "$server_pid" 2>/dev/null || break; sleep 0.25; done
wait "$server_pid" 2>/dev/null || true
server_pid=""
for _ in $(seq 1 40); do test -s "$work/sink.json" && break; sleep 0.25; done
python3 - "$work" <<'PY'
import json, sys
w = sys.argv[1]
sink = json.load(open(f"{w}/sink.json"))
sent = json.load(open(f"{w}/send.json"))
probe = json.load(open(f"{w}/probe.json"))
assert sink["bulk_complete"] and sink["bulk_total"] == 134217728, sink
assert sink["bulk_sha"] == sent["sha_expected"], "the sink's digest must equal what the sender generated"
# loopback finishes 128 MiB in ~150 ms, so this window is short by nature; the floor that
# matters on the hosts (POLICY_LAB_PROBES inside a multi-second bulk) is asserted by the stage.
assert probe["errors"] == 0, probe
assert probe["bulk_window"] is True, probe
assert probe["ok"] >= 10, probe
assert probe["ok"] == probe["count"], probe
assert probe["count"] <= probe["samples_total"], probe
# The sink's record is stamped when the bulk completes, so it cannot hold echoes the probe
# measured afterwards; what it must show is that both flows used the same destination.
assert sink["echo_streams"] >= 1, sink
# The sink counts every echo it answered, including the samples the probe dropped for falling
# outside the bulk window, so it can only be asked for at least the kept ones.
assert sink["echo_trips"] >= probe["ok"], (sink["echo_trips"], probe["ok"])
assert probe["p50_us"] and probe["p95_us"] and probe["window_s"] > 0
print("policy-lab tool: 128 MiB delivered byte-exact, %d round trips inside the bulk window, p50=%sus"
      % (probe["ok"], probe["p50_us"]))
PY

echo "policy-lab stage contract: ok"
