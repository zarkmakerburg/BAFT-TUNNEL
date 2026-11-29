#!/usr/bin/env bash
# Two-host policy-pack LAB: measure real (engine, carrier, profile) triples on the LAB path.
#
# What it does, per arm, on the two LAB hosts:
#   abroad: python3 measure.py server  (the tunnel's fixed destination: bulk + echo sink)
#           baft-tunnel apply --config serve.json   (listener)
#   iran:   baft-tunnel apply --config forward.json (joiner, loopback entry)
#           python3 measure.py send   (bulk flow, N MiB, deterministic)
#           python3 measure.py probe  (interactive flow, 64-byte round trips, run concurrently)
# then it stops everything and reports what the sink actually received and how long the
# interactive round trips took. Every number is measured from real sockets on the wire.
#
# Safety: everything lives under one run-owned /tmp directory; nothing is installed, no
# systemd unit is touched, no firewall/route/sysctl/SSH setting is changed, and the teardown
# kills only processes whose command line names this run's directory. It refuses to start if
# that directory or any of its ports is already in use, and it fails if anything survives it.
#
# The arms are profiles the *binary under test* can genuinely resolve: a `policy.profile` in
# the config, with `BAFT_TUNNEL_POLICY_PACK=sched` as the pack's switch. The control arm has
# neither the switch nor a profile, so it measures the same path with the product's default
# data path — that is the control every profile number is compared against.
#
# Engines: POLICY_LAB_ENGINES is the list of engines the same arms are driven through, space
# separated and starting with the noise-free `tcp-tls`. Each engine builds its own throwaway key
# material on the runner (a 2-day PKI for tcp-tls, two static keypairs from the binary's own
# `noise-keygen` for noise-tcp) and every arm then runs once per engine, so a `(noise-tcp, TCP,
# profile)` row is always measured beside its `(tcp-tls, TCP, same profile)` counterpart on the
# same path, in the same run. `noise-tcp` alone is refused: without the tcp-tls arm in the same
# run there is nothing to attribute the noise engine's cost to.
#
# Env: LAB_IRAN_HOST LAB_ABROAD_HOST SSH_KEY_FILE SSH_KNOWN_HOSTS_FILE
#      LAB_IRAN_SSH_USER LAB_ABROAD_SSH_USER LAB_IRAN_SSH_PORT LAB_ABROAD_SSH_PORT
#      POLICY_LAB_BINARY POLICY_LAB_PKI POLICY_LAB_ARMS POLICY_LAB_ENGINES POLICY_LAB_SIZE_MIB
#      POLICY_LAB_PROBES POLICY_LAB_INTERVAL_MS POLICY_LAB_TUNNEL_PORT
#      POLICY_LAB_SINK_PORT POLICY_LAB_ENTRY_PORT GITHUB_RUN_ID
set -Eeuo pipefail
umask 077

: "${LAB_IRAN_HOST:?Missing LAB_IRAN_HOST}"
: "${LAB_ABROAD_HOST:?Missing LAB_ABROAD_HOST}"
: "${SSH_KEY_FILE:?Missing SSH_KEY_FILE}"
: "${SSH_KNOWN_HOSTS_FILE:?Missing SSH_KNOWN_HOSTS_FILE}"
: "${POLICY_LAB_BINARY:?Missing POLICY_LAB_BINARY}"
: "${POLICY_LAB_PKI:?Missing POLICY_LAB_PKI}"

IRAN_USER="${LAB_IRAN_SSH_USER:-root}"
ABROAD_USER="${LAB_ABROAD_SSH_USER:-root}"
IRAN_SSH_PORT="${LAB_IRAN_SSH_PORT:-22}"
ABROAD_SSH_PORT="${LAB_ABROAD_SSH_PORT:-22}"
ARMS="${POLICY_LAB_ARMS:-control balanced/1 gaming/1 trading/1 streaming/1 bulk/1 idle-RTT}"
ENGINES="${POLICY_LAB_ENGINES:-tcp-tls}"
SIZE_MIB="${POLICY_LAB_SIZE_MIB:-32}"
PROBES="${POLICY_LAB_PROBES:-20}"
INTERVAL_MS="${POLICY_LAB_INTERVAL_MS:-50}"
TP="${POLICY_LAB_TUNNEL_PORT:-18300}"
SINK_PORT="${POLICY_LAB_SINK_PORT:-18094}"
ENTRY_PORT="${POLICY_LAB_ENTRY_PORT:-18080}"
RUN_ID="${GITHUB_RUN_ID:-local-$$}"
REMOTE_DIR="/tmp/baft-policy-lab-${RUN_ID}"
WORK="$(mktemp -d)"

die() { echo "policy-lab: $*" >&2; exit 2; }
note() { echo "policy-lab: $*" >&2; }

[[ "$LAB_IRAN_HOST" != "$LAB_ABROAD_HOST" ]] || die "the two LAB hosts must differ"
for value in "$SIZE_MIB" "$PROBES" "$INTERVAL_MS" "$TP" "$SINK_PORT" "$ENTRY_PORT"; do
  [[ "$value" =~ ^[0-9]+$ ]] || die "numeric input expected, got '$value'"
done
(( SIZE_MIB >= 4 && SIZE_MIB <= 256 )) || die "POLICY_LAB_SIZE_MIB must be 4-256"
(( PROBES >= 20 && PROBES <= 600 )) || die "POLICY_LAB_PROBES must be 20-600"
# Only now: bash evaluates the expansion, so an unvalidated value must never reach it.
BULK_BYTES=$(( SIZE_MIB << 20 ))
for port in "$TP" "$SINK_PORT" "$ENTRY_PORT"; do
  (( port >= 1024 && port <= 65535 )) || die "invalid port $port"
done
[[ "$REMOTE_DIR" =~ ^/tmp/baft-policy-lab-[A-Za-z0-9._-]+$ ]] || die "unexpected run directory"
[[ -x "$POLICY_LAB_BINARY" && ! -L "$POLICY_LAB_BINARY" ]] || die "binary is missing or unsafe"
[[ -r "$SSH_KEY_FILE" && -r "$SSH_KNOWN_HOSTS_FILE" ]] || die "SSH credentials are not readable"
for f in ca.crt ca.crl entry.crt entry.key exit.crt exit.key; do
  [[ -f "$POLICY_LAB_PKI/$f" && ! -L "$POLICY_LAB_PKI/$f" ]] || die "throwaway PKI is incomplete: $f"
done
[[ -f "$(dirname "$0")/policy-lab-measure.py" ]] || die "measurement tool is missing"
read -r -a ARM_LIST <<<"$ARMS"
[[ "${ARM_LIST[0]}" == control ]] || die "the first arm must be the control"
PROFILE_ARMS=0
MECH_ARMS=0
ARM_SEEN=" "
for arm in "${ARM_LIST[@]}"; do
  # Every arm's evidence lives in files named after it. A repeated arm would read the previous
  # run's sender JSON and raise the stop file immediately, so a repeat is refused outright.
  [[ "$ARM_SEEN" != *" $arm "* ]] || die "arm '$arm' is listed twice"
  ARM_SEEN="$ARM_SEEN$arm "
  if [[ "$arm" == control ]]; then
    continue
  fi
  if [[ "$arm" == "idle-RTT" ]]; then
    MECH_ARMS=$(( MECH_ARMS + 1 ))
    continue
  fi
  if [[ "$arm" =~ ^(balanced|gaming|trading|streaming|bulk)/1$ ]]; then
    PROFILE_ARMS=$(( PROFILE_ARMS + 1 ))
    continue
  fi
  # Mechanism arms exist to separate the causes behind a profile's numbers: the same per-stream
  # window with no scheduler (`window/<bytes>`), and the scheduler at the default window
  # (`sched/<quantum>/<cap>`). They are not profiles and are never reported as a triple.
  #
  # `winsched/<window>/<quantum>/<cap>` holds an explicit window and runs the scheduler under it,
  # which is the only way to ask what the quantum/cap cost or earn at a row's window: `sched` is
  # pinned to the default window, and a profile row moves the window and the quantum together.
  if [[ "$arm" =~ ^window/([0-9]+)$ ]]; then
    window_bytes="${BASH_REMATCH[1]}"
    (( window_bytes >= 262144 && window_bytes <= 4194304 )) || die "window arm '$arm' must be 262144-4194304"
    (( window_bytes % 1024 == 0 )) || die "window arm '$arm' must be a whole number of KiB"
    MECH_ARMS=$(( MECH_ARMS + 1 ))
    continue
  fi
  if [[ "$arm" =~ ^sched/([0-9]+)/([0-9]+)$ ]]; then
    quantum="${BASH_REMATCH[1]}"
    cap="${BASH_REMATCH[2]}"
    (( quantum >= 1024 && quantum <= 262144 )) || die "sched arm '$arm' quantum must be 1024-262144"
    (( cap >= quantum && cap <= 1048576 )) || die "sched arm '$arm' cap must be quantum-1048576"
    MECH_ARMS=$(( MECH_ARMS + 1 ))
    continue
  fi
  if [[ "$arm" =~ ^winsched/([0-9]+)/([0-9]+)/([0-9]+)$ ]]; then
    window_bytes="${BASH_REMATCH[1]}"
    quantum="${BASH_REMATCH[2]}"
    cap="${BASH_REMATCH[3]}"
    (( window_bytes >= 262144 && window_bytes <= 4194304 )) || die "winsched arm '$arm' window must be 262144-4194304"
    (( window_bytes % 1024 == 0 )) || die "winsched arm '$arm' window must be a whole number of KiB"
    (( quantum >= 1024 && quantum <= window_bytes )) || die "winsched arm '$arm' quantum must be 1024-window"
    (( cap >= quantum && cap <= 1048576 )) || die "winsched arm '$arm' cap must be quantum-1048576"
    MECH_ARMS=$(( MECH_ARMS + 1 ))
    continue
  fi
  die "unknown arm '$arm'"
done
(( PROFILE_ARMS + MECH_ARMS >= 1 )) || die "need at least one profile or mechanism arm beside the control"

# The engine list is validated before any key material or host state exists: a list that could not
# produce a comparable pair must be refused, not half-run.
validate_engines() { # engine... -> the accepted list on stdout, a refusal on stderr
  local engine seen=" " engine_count=0
  (( $# >= 1 )) || { echo "need at least one engine" >&2; return 1; }
  for engine in "$@"; do
    case "$engine" in
      tcp-tls|noise-tcp) ;;
      *) echo "unknown engine '$engine' (tcp-tls or noise-tcp)" >&2; return 1 ;;
    esac
    [[ "$seen" != *" $engine "* ]] || { echo "engine '$engine' is listed twice" >&2; return 1; }
    seen="$seen$engine "
    engine_count=$(( engine_count + 1 ))
  done
  [[ "${1}" == tcp-tls ]] || {
    echo "the first engine must be tcp-tls, the noise-free counterpart every other engine is compared against" >&2
    return 1; }
  if [[ "$seen" == *" noise-tcp "* && "$seen" != *" tcp-tls "* ]]; then
    echo "engine noise-tcp needs its noise-free tcp-tls counterpart in the same run" >&2
    return 1
  fi
  echo "$seen"
}
read -r -a ENGINE_LIST <<<"$ENGINES"
(( ${#ENGINE_LIST[@]} >= 1 )) || die "POLICY_LAB_ENGINES is empty"
if ! ENGINE_LIST_TEXT="$(validate_engines "${ENGINE_LIST[@]}")"; then
  die "POLICY_LAB_ENGINES='$ENGINES' was refused (see above)"
fi
ENGINE_COUNT=${#ENGINE_LIST[@]}
ENGINE_LIST_LABEL="${ENGINE_LIST_TEXT# }"
ENGINE_LIST_LABEL="${ENGINE_LIST_LABEL% }"

# The switch and the config field are different things, and an arm is one or the other: a profile
# row is selected by `policy.profile`, while a mechanism arm can only be asked for through the
# switch, which is also why only a mechanism arm can run a window with no scheduler.
arm_switch() { # arm -> the BAFT_TUNNEL_POLICY_PACK value, empty for the control
  case "$1" in
    control) echo "" ;;
    window/*) echo "window-cap:${1#window/}" ;;
    sched/*) echo "${1//\//:}" ;;
    winsched/*) rest="${1#winsched/}"; echo "window-sched:${rest//\//:}" ;;
    idle-RTT) echo "" ;;
    *) echo "sched" ;;
  esac
}
arm_kind() { # arm -> control | profile | mechanism
  case "$1" in
    control) echo control ;;
    balanced/1|gaming/1|trading/1|streaming/1|bulk/1) echo profile ;;
    *) echo mechanism ;;
  esac
}

BINARY_SHA="$(sha256sum "$POLICY_LAB_BINARY" | awk '{print $1}')"
pin() { openssl x509 -in "$1" -outform DER | sha256sum | awk '{print $1}'; }
ENTRY_PIN="$(pin "$POLICY_LAB_PKI/entry.crt")"
EXIT_PIN="$(pin "$POLICY_LAB_PKI/exit.crt")"

# noise-tcp has no CA: each side gets one throwaway static keypair, made by the binary under test
# with its own `noise-keygen`, so the arm exercises the shipped key format and not a hand-rolled
# one. The two public keys are each other's pin, exactly as a real deployment pairs them.
NOISE_ABROAD_PUB=""
NOISE_IRAN_PUB=""
if [[ " $ENGINE_LIST_LABEL " == *" noise-tcp "* ]]; then
  NOISE_ABROAD_PUB="$("$POLICY_LAB_BINARY" noise-keygen --out "$WORK/exit.noise")" ||
    die "the binary under test could not create the abroad noise key"
  NOISE_IRAN_PUB="$("$POLICY_LAB_BINARY" noise-keygen --out "$WORK/entry.noise")" ||
    die "the binary under test could not create the iran noise key"
  for pub in "$NOISE_ABROAD_PUB" "$NOISE_IRAN_PUB"; do
    [[ "$pub" =~ ^[0-9a-f]{64}$ ]] || die "noise-keygen did not print a 32-byte hex public key"
  done
  [[ "$NOISE_ABROAD_PUB" != "$NOISE_IRAN_PUB" ]] || die "the two noise keypairs are identical"
fi

SSH_OPTS=(-i "$SSH_KEY_FILE" -o UserKnownHostsFile="$SSH_KNOWN_HOSTS_FILE" -o StrictHostKeyChecking=yes
          -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=10 -o ServerAliveCountMax=3)
ssh_host() { # side command
  local side="$1" command="$2" host user port
  if [[ "$side" == iran ]]; then host="$LAB_IRAN_HOST"; user="$IRAN_USER"; port="$IRAN_SSH_PORT"
  else host="$LAB_ABROAD_HOST"; user="$ABROAD_USER"; port="$ABROAD_SSH_PORT"; fi
  timeout 180 ssh "${SSH_OPTS[@]}" -p "$port" "$user@$host" "$command" </dev/null
}
ssh_long() { # side command : same host, a transfer-sized bound instead of the control-path one
  local side="$1" command="$2" host user port
  if [[ "$side" == iran ]]; then host="$LAB_IRAN_HOST"; user="$IRAN_USER"; port="$IRAN_SSH_PORT"
  else host="$LAB_ABROAD_HOST"; user="$ABROAD_USER"; port="$ABROAD_SSH_PORT"; fi
  timeout 900 ssh "${SSH_OPTS[@]}" -p "$port" "$user@$host" "$command" </dev/null
}
copy_to_host() { # side source remote_path
  local side="$1" source="$2" dest="$3" host user port
  if [[ "$side" == iran ]]; then host="$LAB_IRAN_HOST"; user="$IRAN_USER"; port="$IRAN_SSH_PORT"
  else host="$LAB_ABROAD_HOST"; user="$ABROAD_USER"; port="$ABROAD_SSH_PORT"; fi
  timeout 300 scp -q "${SSH_OPTS[@]}" -P "$port" "$source" "$user@$host:$dest"
}
fetch_from_host() { # side remote_path local_path
  local side="$1" remote="$2" local="$3" host user port
  if [[ "$side" == iran ]]; then host="$LAB_IRAN_HOST"; user="$IRAN_USER"; port="$IRAN_SSH_PORT"
  else host="$LAB_ABROAD_HOST"; user="$ABROAD_USER"; port="$ABROAD_SSH_PORT"; fi
  timeout 120 scp -q "${SSH_OPTS[@]}" -P "$port" "$user@$host:$remote" "$local"
}

# --- preflight: this run must be the only owner of its directory and ports ----------------
# The baseline also records the firewall ruleset digest and the listener count, so the teardown
# can prove this run left both exactly as it found them.
declare -A FW_BEFORE LISTENERS_BEFORE
for side in abroad iran; do
  baseline="$(ssh_host "$side" "set -eu
    test \"\$(id -u)\" = 0
    test ! -e '$REMOTE_DIR' && test ! -L '$REMOTE_DIR'
    if ss -ltnH 2>/dev/null | awk '{print \$4}' | grep -qE ':$TP\$'; then echo 'tunnel port in use' >&2; exit 3; fi
    if ss -ltnH 2>/dev/null | awk '{print \$4}' | grep -qE ':$SINK_PORT\$'; then echo 'sink port in use' >&2; exit 3; fi
    if ss -ltnH 2>/dev/null | awk '{print \$4}' | grep -qE ':$ENTRY_PORT\$'; then echo 'entry port in use' >&2; exit 3; fi
    listeners=\$(ss -ltnH 2>/dev/null | wc -l)
    echo \"listeners=\$listeners\"")" || die "preflight failed on $side"
  ssh_host "$side" "nft --stateless list ruleset" >"$WORK/fw-before-$side.txt" 2>/dev/null ||
    die "firewall is not readable on $side"
  FW_BEFORE[$side]="$(sha256sum "$WORK/fw-before-$side.txt" | awk '{print $1}')"
  LISTENERS_BEFORE[$side]="${baseline##*listeners=}"
  echo "POLICY_LAB_PREFLIGHT side=$side result=ok fw_ruleset_sha256=${FW_BEFORE[$side]} listeners=${LISTENERS_BEFORE[$side]}"
done

cleanup_remote() { # side -> removes this run's directory and every process that names it
  local side="$1" pattern token
  token="${REMOTE_DIR#/tmp/}"
  pattern="/tmp/${token}/"
  ssh_host "$side" "set +e
    pkill -TERM -f '${pattern}[b]aft-tunnel' 2>/dev/null
    pkill -TERM -f '${pattern}policy-lab-measure[.]py' 2>/dev/null
    sleep 1
    pkill -KILL -f '${pattern}[b]aft-tunnel' 2>/dev/null
    pkill -KILL -f '${pattern}policy-lab-measure[.]py' 2>/dev/null
    sleep 1
    rm -rf '$REMOTE_DIR'
    remaining=\$(pgrep -f \"(${pattern}[b]aft-tunnel|${pattern}policy-lab-measure[.]py)\" | wc -l)
    if [ -e '$REMOTE_DIR' ] || [ \"\$remaining\" != 0 ]; then echo 'leftover'; exit 1; fi
    echo cleaned" || return 1
}
cleanup_all() { # always runs; a leftover or a changed host must fail the stage
  local status=0 side_status side after fw listeners
  for side in abroad iran; do
    side_status=0
    if cleanup_remote "$side" >/dev/null 2>&1; then
      echo "E2E_REMOTE_TMP_CLEANUP side=$side result=pass"
    else
      echo "E2E_REMOTE_TMP_CLEANUP side=$side result=fail" >&2
      side_status=1
    fi
    after="$(ssh_host "$side" "ss -ltnH 2>/dev/null | wc -l" 2>/dev/null)" || after=""
    listeners="${after//[[:space:]]/}"
    fw_read=1
    ssh_host "$side" "nft --stateless list ruleset" >"$WORK/fw-after-$side.txt" 2>/dev/null || fw_read=0
    # These are shared LAB hosts, and their fail2ban rewrites its own ban set continuously as
    # the internet probes sshd. That churn is not this run's doing and cannot be stopped, so the
    # drift assertion covers everything except that one table, and the fail2ban movement is
    # reported on its own line instead of being hidden or blamed on the tunnel.
    without_fail2ban() {
      awk '/^table inet f2b-table /{skip=1;next} skip&&/^}/{skip=0;next} !skip' "$1"
    }
    only_fail2ban() {
      awk '/^table inet f2b-table /{inside=1} inside{print} inside&&/^}/{inside=0}' "$1"
    }
    before_sha="$(without_fail2ban "$WORK/fw-before-$side.txt" | sha256sum | awk '{print $1}')"
    after_sha="$(without_fail2ban "$WORK/fw-after-$side.txt" | sha256sum | awk '{print $1}')"
    baft_rules="$(grep -cE 'baft|18300' "$WORK/fw-after-$side.txt" 2>/dev/null || true)"
    baft_rules="${baft_rules:-0}"
    # A read that failed is not a host without rules: without the snapshot there is nothing to
    # compare, so that case must fail rather than pass as "nothing changed".
    if [[ "$fw_read" == "1" && "$before_sha" == "$after_sha" && "$baft_rules" == "0" ]]; then
      echo "POLICY_LAB_FW_DRIFT side=$side result=none baft_fw_rules=$baft_rules"
    else
      echo "POLICY_LAB_FW_DRIFT side=$side result=changed baft_fw_rules=$baft_rules" >&2
      diff -u "$WORK/fw-before-$side.txt" "$WORK/fw-after-$side.txt" 2>/dev/null | head -25 >&2 || true
      side_status=1
    fi
    # Exactly that table, not a fixed window after its name: a change in a table that happens to
    # follow it must not be attributed to fail2ban, and a large ban set must not be truncated.
    if [[ "$fw_read" == "1" ]] &&
       diff -q <(only_fail2ban "$WORK/fw-before-$side.txt") \
               <(only_fail2ban "$WORK/fw-after-$side.txt") >/dev/null 2>&1; then
      echo "POLICY_LAB_FW_UNRELATED side=$side fail2ban=none"
    elif [[ "$fw_read" == "1" ]]; then
      echo "POLICY_LAB_FW_UNRELATED side=$side fail2ban=changed (the host's own ban set, not this run)"
    else
      echo "POLICY_LAB_FW_UNRELATED side=$side fail2ban=unknown (the post-run ruleset could not be read)"
    fi
    if [[ -n "$after" && "$listeners" == "${LISTENERS_BEFORE[$side]:-}" ]]; then
      echo "POLICY_LAB_LISTENERS_UNCHANGED side=$side result=pass count=$listeners"
    else
      echo "POLICY_LAB_LISTENERS_UNCHANGED side=$side result=fail before=${LISTENERS_BEFORE[$side]:-?} after=${listeners:-?}" >&2
      side_status=1
    fi
    if (( side_status == 0 )); then
      echo "POLICY_LAB_HOST_CLEANUP side=$side result=PASS"
    else
      echo "POLICY_LAB_HOST_CLEANUP side=$side result=FAIL" >&2
      status=1
    fi
  done
  return "$status"
}
trap 'rc=$?; set +e; cleanup_all; crc=$?; (( rc == 0 && crc != 0 )) && rc=$crc; exit "$rc"' EXIT

# --- deploy this run's directory to both hosts --------------------------------------------
for side in abroad iran; do
  ssh_host "$side" "set -eu; mkdir -m 700 '$REMOTE_DIR'" || die "could not create the run directory on $side"
done
copy_to_host abroad "$POLICY_LAB_BINARY" "$REMOTE_DIR/baft-tunnel" || die "binary copy to abroad failed"
copy_to_host iran "$POLICY_LAB_BINARY" "$REMOTE_DIR/baft-tunnel" || die "binary copy to iran failed"
copy_to_host abroad "$(dirname "$0")/policy-lab-measure.py" "$REMOTE_DIR/policy-lab-measure.py" || die "tool copy failed"
copy_to_host iran "$(dirname "$0")/policy-lab-measure.py" "$REMOTE_DIR/policy-lab-measure.py" || die "tool copy failed"
tar -C "$POLICY_LAB_PKI" -czf "$WORK/pki.tgz" .
for side in abroad iran; do
  copy_to_host "$side" "$WORK/pki.tgz" "$REMOTE_DIR/pki.tgz" || die "PKI copy to $side failed"
  ssh_host "$side" "set -eu
    cd '$REMOTE_DIR'
    mkdir -m 700 pki
    tar -xzf pki.tgz -C pki && rm -f pki.tgz
    chmod 700 baft-tunnel
    test \"\$(sha256sum baft-tunnel | awk '{print \$1}')\" = '$BINARY_SHA'" || die "binary digest differs on $side"
done
# Only when a noise arm is in this run, and only to the side that owns that private key.
if [[ -n "$NOISE_ABROAD_PUB" ]]; then
  copy_to_host abroad "$WORK/exit.noise" "$REMOTE_DIR/exit.noise" || die "noise key copy to abroad failed"
  copy_to_host iran "$WORK/entry.noise" "$REMOTE_DIR/entry.noise" || die "noise key copy to iran failed"
  ssh_host abroad "set -eu; cd '$REMOTE_DIR'; chmod 600 exit.noise; test -s exit.noise" ||
    die "the noise private key did not land on abroad"
  ssh_host iran "set -eu; cd '$REMOTE_DIR'; chmod 600 entry.noise; test -s entry.noise" ||
    die "the noise private key did not land on iran"
fi

# --- per-arm configs ---------------------------------------------------------------------
# Written here and streamed to the host so the JSON is reviewable in this script's structure.
# The engine half of a config is the only part that differs between the two engines: tcp-tls pins
# the peer's certificate and names it (`server_name`) on the dialer, while noise-tcp carries no CA,
# no certificate, no fingerprint and no server name at all (the product refuses a noise config that
# still has TLS material), and pins the peer's static public key instead.
engine_config() { # mode engine -> the engine's own JSON members, each line ending in a comma
  local mode="$1" engine="$2"
  if [[ "$engine" == noise-tcp ]]; then
    if [[ "$mode" == serve ]]; then
      printf '  "engine": "noise-tcp",\n  "key": "%s/exit.noise",\n  "noise_peer_public": "%s",\n' \
        "$REMOTE_DIR" "$NOISE_IRAN_PUB"
    else
      printf '  "engine": "noise-tcp",\n  "key": "%s/entry.noise",\n  "noise_peer_public": "%s",\n' \
        "$REMOTE_DIR" "$NOISE_ABROAD_PUB"
    fi
  elif [[ "$mode" == serve ]]; then
    printf '  "peer_fingerprint": "%s",\n  "ca": "%s/pki/ca.crt",\n  "crl": "%s/pki/ca.crl",\n  "cert": "%s/pki/exit.crt",\n  "key": "%s/pki/exit.key",\n  "engine": "tcp-tls",\n' \
      "$ENTRY_PIN" "$REMOTE_DIR" "$REMOTE_DIR" "$REMOTE_DIR" "$REMOTE_DIR"
  else
    printf '  "server_name": "exit.bench",\n  "peer_fingerprint": "%s",\n  "ca": "%s/pki/ca.crt",\n  "crl": "%s/pki/ca.crl",\n  "cert": "%s/pki/entry.crt",\n  "key": "%s/pki/entry.key",\n  "engine": "tcp-tls",\n' \
      "$EXIT_PIN" "$REMOTE_DIR" "$REMOTE_DIR" "$REMOTE_DIR" "$REMOTE_DIR"
  fi
}
write_config() { # arm mode outfile engine
  local arm="$1" mode="$2" out="$3" engine="$4" policy="" secured
  # Only a profile arm carries the config field; a mechanism arm must not, or it would silently
  # become the very profile row it is meant to be compared against.
  [[ "$(arm_kind "$arm")" == profile ]] && policy=",\"policy\":{\"profile\":\"$arm\"}"
  secured="$(engine_config "$mode" "$engine")"
  if [[ "$mode" == serve ]]; then
    cat >"$out" <<EOF
{
  "mode": "serve",
  "listen": "0.0.0.0:$TP",
  "target": "127.0.0.1:$SINK_PORT",
  "local_id": "exit",
  "peer_id": "entry",
  "tunnel_id": "policy-lab",
  "direction": "direct",
  "protocol_version": 2,
$secured
  "max_streams": 8$policy
}
EOF
  else
    cat >"$out" <<EOF
{
  "mode": "forward",
  "listen": "127.0.0.1:$ENTRY_PORT",
  "remote": "$LAB_ABROAD_HOST:$TP",
  "local_id": "entry",
  "peer_id": "exit",
  "tunnel_id": "policy-lab",
  "direction": "direct",
  "protocol_version": 2,
$secured
  "max_streams": 8$policy
}
EOF
  fi
}

stop_arm() { # side : bounded stop of this arm's processes only
  local side="$1" pattern="/tmp/${REMOTE_DIR#/tmp/}/"
  ssh_host "$side" "set +e
    pkill -TERM -f '${pattern}[b]aft-tunnel' 2>/dev/null
    pkill -TERM -f '${pattern}policy-lab-measure[.]py' 2>/dev/null
    sleep 1
    pkill -KILL -f '${pattern}[b]aft-tunnel' 2>/dev/null
    pkill -KILL -f '${pattern}policy-lab-measure[.]py' 2>/dev/null
    true" >/dev/null 2>&1 || true
}

json_value() { # file key -> value or empty
  python3 - "$1" "$2" <<'PY' 2>/dev/null || true
import json, sys
try:
    value = json.load(open(sys.argv[1]))
except Exception:
    raise SystemExit
current = value
for part in sys.argv[2].split("."):
    current = current.get(part) if isinstance(current, dict) else None
print("" if current is None else current)
PY
}

note "run=$RUN_ID binary_sha256=$BINARY_SHA size_mib=$SIZE_MIB probes=$PROBES arms=${#ARM_LIST[@]} engines=$ENGINE_COUNT ($ENGINE_LIST_LABEL)"
CONTROL_LINE=""
FAILED=0
# One pass per (engine, arm): the same arm list runs under every engine, so every noise-tcp row is
# measured beside its noise-free tcp-tls counterpart on the same path, in the same run.
WORK_ITEMS=()
for engine in "${ENGINE_LIST[@]}"; do
  for arm in "${ARM_LIST[@]}"; do
    WORK_ITEMS+=("$engine $arm")
  done
done
for item in "${WORK_ITEMS[@]}"; do
  read -r engine arm <<<"$item"
  # balanced/1 under noise-tcp -> balanced-1-noise-tcp for filenames; $arm stays the profile id
  label="${arm//\//-}-$engine"
  KIND="$(arm_kind "$arm")"
  SWITCH="$(arm_switch "$arm")"
  pack="${SWITCH:-off}"
  write_config "$arm" serve "$WORK/serve.json" "$engine"
  write_config "$arm" forward "$WORK/forward.json" "$engine"
  copy_to_host abroad "$WORK/serve.json" "$REMOTE_DIR/serve.json" || die "config copy failed"
  copy_to_host iran "$WORK/forward.json" "$REMOTE_DIR/forward.json" || die "config copy failed"
  ssh_host abroad "set -eu; cd '$REMOTE_DIR'; ./baft-tunnel config validate --config serve.json" >/dev/null ||
    die "serve config was refused on abroad for $arm"
  ssh_host iran "set -eu; cd '$REMOTE_DIR'; ./baft-tunnel config validate --config forward.json" >/dev/null ||
    die "forward config was refused on iran for $arm"

  # A rerun must not be able to read a previous run's evidence for this arm.
  for side in abroad iran; do
    ssh_host "$side" "set -eu; cd '$REMOTE_DIR'; rm -f sink-$label.json send-$label.json probe-$label.json \
      server-$label.log serve-$label.log forward-$label.log probe.ready probe.go probe.done" ||
      die "could not clear the previous $arm artifacts on $side"
  done

  # idle-RTT: probe-only measurement of the path's round-trip time with no bulk flow.
  if [[ "$arm" == "idle-RTT" ]]; then
    # The pack is off and no profile is set: this arm measures the path, not a row.
    ssh_host abroad "set -eu; cd '$REMOTE_DIR'
      setsid nohup python3 '$REMOTE_DIR/policy-lab-measure.py' server --port $SINK_PORT --bulk-size $BULK_BYTES \
        --idle 30 --json sink-$label.json > server-$label.log 2>&1 < /dev/null &
      for n in \$(seq 1 40); do grep -q listening server-$label.log 2>/dev/null && exit 0; sleep 0.25; done
      exit 1" >/dev/null || die "sink did not start on abroad for $arm"
    ssh_host abroad "set -eu; cd '$REMOTE_DIR'
      env -u BAFT_TUNNEL_POLICY_PACK setsid nohup '$REMOTE_DIR/baft-tunnel' apply --config serve.json --confirm \
        > serve-$label.log 2>&1 < /dev/null &
      sleep 2; ss -ltnH | awk '{print \$4}' | grep -qE ':$TP\$'" >/dev/null ||
      die "listener did not open $TP on abroad for $arm"
    ssh_host iran "set -eu; cd '$REMOTE_DIR'
      env -u BAFT_TUNNEL_POLICY_PACK setsid nohup '$REMOTE_DIR/baft-tunnel' apply --config forward.json --confirm \
        > forward-$label.log 2>&1 < /dev/null &
      sleep 2; ss -ltnH | awk '{print \$4}' | grep -qE ':$ENTRY_PORT\$'" >/dev/null ||
      die "joiner did not open $ENTRY_PORT on iran for $arm"

    # Only the joiner has a tunnel ingress: the listener on abroad listens on the tunnel port, not
    # on an entry port, so a probe there would measure a closed port. No go file, stop file or bulk
    # JSON: every 64-byte round trip is taken while nothing else uses the tunnel, which is what
    # makes the figure an idle RTT rather than a loaded latency.
    for side in abroad iran; do
      ssh_host "$side" "set -eu; cd '$REMOTE_DIR'; rm -f probe-idle-$engine.json probe-idle-$engine.log" ||
        die "could not clear the previous idle-RTT artifacts on $side"
    done
    ssh_long iran "cd '$REMOTE_DIR'
      nohup python3 '$REMOTE_DIR/policy-lab-measure.py' probe --target 127.0.0.1:$ENTRY_PORT \
        --interval-ms $INTERVAL_MS --max-seconds 30 --json probe-idle-$engine.json \
        > probe-idle-$engine.log 2>&1 < /dev/null &
      for n in \$(seq 1 240); do test -s probe-idle-$engine.json && break; sleep 0.5; done
      test -s probe-idle-$engine.json" || note "$arm on $engine: idle-RTT probe did not finish cleanly"

    fetch_from_host iran "$REMOTE_DIR/probe-idle-$engine.json" "$WORK/probe-idle-$engine.json" 2>/dev/null || true
    if [[ ! -s "$WORK/probe-idle-$engine.json" ]]; then
      note "$arm on $engine: idle-RTT probe produced no results"
      FAILED=1
    fi
    probe_count="$(json_value "$WORK/probe-idle-$engine.json" count)"
    probe_p50="$(json_value "$WORK/probe-idle-$engine.json" p50_us)"
    probe_p95="$(json_value "$WORK/probe-idle-$engine.json" p95_us)"
    probe_total="$(json_value "$WORK/probe-idle-$engine.json" samples_total)"
    probe_window="$(json_value "$WORK/probe-idle-$engine.json" window_s)"
    if [[ -z "${probe_count:-}" || "${probe_count:-0}" -lt "$PROBES" ]]; then
      note "$arm idle-RTT collected ${probe_count:-0} samples, below the floor of $PROBES"
      FAILED=1
    fi
    echo "POLICY_LAB_ARM arm=idle-RTT-$engine arm_id=idle-RTT kind=mechanism switch=off profile=none pack=off pack_engaged=0 engine=$engine carrier=tcp bytes=0 delivered_bytes=0 sink_secs=none sink_MiB_per_s=none sender_MiB_per_s=none idle_rtt_p50_us=${probe_p50:-none} idle_rtt_p95_us=${probe_p95:-none} interactive_p50_us=none interactive_p95_us=none probe_samples=${probe_count:-0} probe_samples_total=${probe_total:-0} probe_bulk_window=no probe_window_s=${probe_window:-none} probe_min=$PROBES sink_echo_streams=1 sha_match=N/A evidence=LAB"
    stop_arm abroad
    stop_arm iran
    sleep 1
    continue
  fi

  # sink first (it is the tunnel's target), then the listener, then the joiner
  ssh_host abroad "set -eu; cd '$REMOTE_DIR'
    setsid nohup python3 '$REMOTE_DIR/policy-lab-measure.py' server --port $SINK_PORT --bulk-size $BULK_BYTES \
      --idle 30 --json sink-$label.json > server-$label.log 2>&1 < /dev/null &
    for n in \$(seq 1 40); do grep -q listening server-$label.log 2>/dev/null && exit 0; sleep 0.25; done
    exit 1" >/dev/null || die "sink did not start on abroad for $arm"
  if [[ "$pack" != off ]]; then
    ssh_host abroad "set -eu; cd '$REMOTE_DIR'
      BAFT_TUNNEL_POLICY_PACK='$SWITCH' setsid nohup '$REMOTE_DIR/baft-tunnel' apply --config serve.json --confirm \
        > serve-$label.log 2>&1 < /dev/null &
      sleep 2; ss -ltnH | awk '{print \$4}' | grep -qE ':$TP\$'" >/dev/null ||
      die "listener did not open $TP on abroad for $arm"
    ssh_host iran "set -eu; cd '$REMOTE_DIR'
      BAFT_TUNNEL_POLICY_PACK='$SWITCH' setsid nohup '$REMOTE_DIR/baft-tunnel' apply --config forward.json --confirm \
        > forward-$label.log 2>&1 < /dev/null &
      sleep 2; ss -ltnH | awk '{print \$4}' | grep -qE ':$ENTRY_PORT\$'" >/dev/null ||
      die "joiner did not open $ENTRY_PORT on iran for $arm"
  else
    ssh_host abroad "set -eu; cd '$REMOTE_DIR'
      setsid nohup '$REMOTE_DIR/baft-tunnel' apply --config serve.json --confirm > serve-$label.log 2>&1 < /dev/null &
      sleep 2; ss -ltnH | awk '{print \$4}' | grep -qE ':$TP\$'" >/dev/null ||
      die "listener did not open $TP on abroad for $arm"
    ssh_host iran "set -eu; cd '$REMOTE_DIR'
      env -u BAFT_TUNNEL_POLICY_PACK setsid nohup '$REMOTE_DIR/baft-tunnel' apply --config forward.json --confirm > forward-$label.log 2>&1 < /dev/null &
      sleep 2; ss -ltnH | awk '{print \$4}' | grep -qE ':$ENTRY_PORT\$'" >/dev/null ||
      die "joiner did not open $ENTRY_PORT on iran for $arm"
  fi

  # The probe samples strictly inside the bulk window: it waits for the go file, which is
  # raised once the sender is connected, and it stops when the send completes. A probe that
  # ran before or after the transfer would report an idle path, not a loaded one.
  ssh_long iran "cd '$REMOTE_DIR'
    rm -f probe.go probe.done probe.ready
    nohup python3 '$REMOTE_DIR/policy-lab-measure.py' probe --target 127.0.0.1:$ENTRY_PORT \
      --interval-ms $INTERVAL_MS --max-seconds 600 --go-file probe.go --stop-file probe.done \
      --ready-file probe.ready --bulk-json send-$label.json \
      --json probe-$label.json > probe-$label.log 2>&1 < /dev/null &
    nohup python3 '$REMOTE_DIR/policy-lab-measure.py' send --target 127.0.0.1:$ENTRY_PORT \
      --size $BULK_BYTES --start-file probe.go --wait-file probe.ready \
      --json send-$label.json > send-$label.log 2>&1 < /dev/null &
    for n in \$(seq 1 600); do test -s send-$label.json && break; sleep 0.5; done
    touch probe.done
    for n in \$(seq 1 120); do test -s probe-$label.json && break; sleep 0.5; done
    true" || note "sender reported a failure for $arm"
  # the sink finishes on its own idle timer once the bulk is complete
  for n in $(seq 1 60); do
    ssh_host abroad "test -s '$REMOTE_DIR/sink-$label.json'" >/dev/null 2>&1 && break
    sleep 2
  done
  fetch_from_host abroad "$REMOTE_DIR/sink-$label.json" "$WORK/sink-$label.json" 2>/dev/null || true
  ssh_host iran "cat '$REMOTE_DIR/send-$label.json' 2>/dev/null || true" >"$WORK/send-$label.json" || true
  ssh_host iran "cat '$REMOTE_DIR/probe-$label.json' 2>/dev/null || true" >"$WORK/probe-$label.json" || true

  # "the log could not be read" and "the log had no such line" must not collapse into the same
  # zero, or a failed read would vouch for the control.
  read_engagement() { # side log -> "read=ok count=N" on stdout
    local side="$1" log="$2"
    ssh_host "$side" "if [ -r '$log' ]; then
        printf 'read=ok count=%s\n' \"\$(grep -c 'policy pack engaged: profile=' '$log' || true)\"
      else
        echo 'read=fail'
      fi" 2>/dev/null || echo 'read=fail'
  }
  serve_read="$(read_engagement abroad "$REMOTE_DIR/serve-$label.log")"
  forward_read="$(read_engagement iran "$REMOTE_DIR/forward-$label.log")"
  engaged_serve="$(printf '%s' "$serve_read" | sed -n 's/.*count=\([0-9]*\).*/\1/p')"
  engaged_forward="$(printf '%s' "$forward_read" | sed -n 's/.*count=\([0-9]*\).*/\1/p')"
  if [[ "$serve_read" != read=ok* || "$forward_read" != read=ok* ]]; then
    note "$arm could not read an engagement log (abroad='$serve_read' iran='$forward_read')"
    FAILED=1
  fi
  engaged_both=0
  if [[ "$arm" == control ]]; then
    # The control arm has no switch and no profile: the pack must stay silent on both hosts,
    # otherwise the comparison is between two packed runs and proves nothing. One positive
    # count is enough to mark the arm engaged, so the check below fails the run.
    if (( ${engaged_serve:-0} == 0 && ${engaged_forward:-0} == 0 )); then
      engaged_both=0
    else
      engaged_both=1
    fi
  else
    (( ${engaged_serve:-0} >= 1 && ${engaged_forward:-0} >= 1 )) && engaged_both=1
  fi
  delivered="$(json_value "$WORK/sink-$label.json" bulk_total)"
  sha_ok=0
  if [[ "$(json_value "$WORK/sink-$label.json" bulk_sha)" == "$(json_value "$WORK/send-$label.json" sha_expected)" &&
        "${delivered:-0}" == "$BULK_BYTES" ]]; then sha_ok=1; fi
  sink_secs="$(python3 - "$WORK/sink-$label.json" <<'PY' 2>/dev/null || true
import json, sys
try:
    v = json.load(open(sys.argv[1]))
    t0, t1 = v.get("t0"), v.get("t1")
    print("" if not (t0 and t1 and t1 > t0) else round(t1 - t0, 3))
except Exception:
    pass
PY
)"
  sink_mibs="$(python3 - "${sink_secs:-0}" "$BULK_BYTES" <<'PY' 2>/dev/null || true
import sys
secs = float(sys.argv[1] or 0)
print("" if secs <= 0 else round(int(sys.argv[2]) / secs / 1048576, 2))
PY
)"
  probe_ok="$(json_value "$WORK/probe-$label.json" ok)"
  sink_echo_streams="$(json_value "$WORK/sink-$label.json" echo_streams)"
  sink_echo_trips="$(json_value "$WORK/sink-$label.json" echo_trips)"
  probe_p50="$(json_value "$WORK/probe-$label.json" p50_us)"
  probe_p95="$(json_value "$WORK/probe-$label.json" p95_us)"
  probe_window="$(json_value "$WORK/probe-$label.json" window_s)"
  probe_bulk_window="$(json_value "$WORK/probe-$label.json" bulk_window)"
  probe_total="$(json_value "$WORK/probe-$label.json" samples_total)"
  sender_mibs="$(json_value "$WORK/send-$label.json" sender_MiB_per_s)"

  profile_field=none
  [[ "$KIND" == profile ]] && profile_field="$arm"
  line="POLICY_LAB_ARM arm=$label arm_id=$arm kind=$KIND switch=$pack profile=$profile_field pack=$pack pack_engaged=$engaged_both engine=$engine carrier=tcp bytes=$BULK_BYTES delivered_bytes=${delivered:-0} sink_secs=${sink_secs:-none} sink_MiB_per_s=${sink_mibs:-none} sender_MiB_per_s=${sender_mibs:-none} interactive_p50_us=${probe_p50:-none} interactive_p95_us=${probe_p95:-none} probe_samples=${probe_ok:-0} probe_samples_total=${probe_total:-0} probe_bulk_window=${probe_bulk_window:-unknown} probe_window_s=${probe_window:-none} probe_min=$PROBES sink_echo_streams=${sink_echo_streams:-0} sha_match=$sha_ok evidence=LAB"
  echo "$line"
  [[ "$arm" == control ]] && CONTROL_LINE="$line"
  if (( sha_ok != 1 )); then FAILED=1; fi
  if [[ "$arm" == control ]]; then
    (( engaged_both == 0 )) || { note "control arm engaged the pack; the comparison would be invalid"; FAILED=1; }
  else
    (( engaged_both == 1 )) || { note "$arm on $engine did not prove the pack engaged on both hosts"; FAILED=1; }
  fi
  # The competition claim needs the sink to have seen the interactive stream at the same time as
  # the bulk: one destination, two flows, one tunnel session.
  if [[ -z "${sink_echo_streams:-}" ]] || (( ${sink_echo_streams:-0} < 1 )); then
    note "$arm's sink never saw the interactive stream; the two flows did not share the session"
    FAILED=1
  fi
  # Without the sender's window there is nothing to filter to, so the samples were not proven
  # to overlap the bulk transfer and the arm has no latency evidence.
  if [[ "${probe_bulk_window:-}" != True ]]; then
    note "$arm's probe had no bulk window to filter to; its samples did not overlap the transfer"
    FAILED=1
  fi
  if [[ -z "${probe_ok:-}" ]] || (( ${probe_ok:-0} < PROBES )); then
    note "$arm produced ${probe_ok:-0} interactive samples inside the bulk window; $PROBES are required"
    FAILED=1
  fi
  ssh_host abroad "cd '$REMOTE_DIR'; tail -n 5 serve-$label.log 2>/dev/null | sed 's/^/  serve: /'" >&2 || true
  ssh_host iran "cd '$REMOTE_DIR'; tail -n 5 forward-$label.log 2>/dev/null | sed 's/^/  forward: /'" >&2 || true
  stop_arm abroad
  stop_arm iran
  sleep 1
done

[[ -n "$CONTROL_LINE" ]] || { echo "policy-lab: the control arm produced no line" >&2; FAILED=1; }

if (( FAILED != 0 )); then
  echo "POLICY_LAB_RESULT result=fail arms=$(( ${#ARM_LIST[@]} * ENGINE_COUNT )) arms_per_engine=${#ARM_LIST[@]} engines=$ENGINE_LIST_LABEL binary_sha256=$BINARY_SHA (a measured arm did not deliver its bytes or its interactive sample; see the lines above)" >&2
  exit 1
fi
echo "POLICY_LAB_RESULT result=pass arms=$(( ${#ARM_LIST[@]} * ENGINE_COUNT )) arms_per_engine=${#ARM_LIST[@]} engines=$ENGINE_LIST_LABEL control=off profile_arms=$(( PROFILE_ARMS * ENGINE_COUNT )) mechanism_arms=$(( MECH_ARMS * ENGINE_COUNT )) binary_sha256=$BINARY_SHA runner_dir=$REMOTE_DIR (engines=$ENGINE_LIST_LABEL carrier=TCP/Yamux profile rows and mechanism arms above; LAB evidence for this path and window only)"
