#!/usr/bin/env bash
# Trusted main-branch harness for the ADR-0050 automatic pairing path: `baft-tunnel pair offer`
# on the serving host and `baft-tunnel pair accept CODE` on the forwarding host, then a real
# tcp-tls Direct data path over the configuration pairing itself wrote.
#
# Why this exists: the quickstart calls pairing "the fastest way" and the only evidence behind it
# was CI and a local loopback run. This harness executes the documented commands on the two
# registered LAB hosts and proves the bytes, the identity match, the rotation default and recovery.
#
# Only this script receives SSH credentials. The candidate binary is executed remotely as
# baft-tunnel under transient baft-thlab@ units in an ephemeral /opt directory; nothing is
# installed, no systemd unit is persisted, and no firewall/route/sysctl/SSH setting is changed.
set -Eeuo pipefail
umask 077

: "${LAB_IRAN_HOST:?Missing LAB_IRAN_HOST}"
: "${LAB_ABROAD_HOST:?Missing LAB_ABROAD_HOST}"
: "${LAB_SSH_PRIVATE_KEY:?Missing LAB_SSH_PRIVATE_KEY}"
: "${LAB_SSH_KNOWN_HOSTS:?Missing LAB_SSH_KNOWN_HOSTS}"
: "${CANDIDATE_SHA:?Missing CANDIDATE_SHA}"
: "${CANDIDATE_BINARY:?Missing CANDIDATE_BINARY}"

[[ "$CANDIDATE_SHA" =~ ^[0-9a-f]{40}$ ]] || { echo 'candidate SHA must be 40 lowercase hex characters' >&2; exit 2; }
[[ -f "$CANDIDATE_BINARY" && ! -L "$CANDIDATE_BINARY" && -s "$CANDIDATE_BINARY" ]] || {
  echo 'candidate binary is missing, empty or a symlink' >&2; exit 2;
}
(( $(wc -c < "$CANDIDATE_BINARY") <= 104857600 )) || { echo 'candidate binary exceeds 100 MiB' >&2; exit 2; }
CANDIDATE_BINARY_SHA256="$(sha256sum "$CANDIDATE_BINARY" | awk '{print $1}')"
[[ "$CANDIDATE_BINARY_SHA256" =~ ^[0-9a-f]{64}$ ]] || { echo 'could not calculate candidate binary SHA-256' >&2; exit 2; }
echo "PAIR_CANDIDATE_BINARY_SHA256=$CANDIDATE_BINARY_SHA256"

validate_ip() { python3 - "$1" <<'PYIP'
import ipaddress, sys
ipaddress.ip_address(sys.argv[1])
PYIP
}
validate_user() { [[ "$1" =~ ^[A-Za-z_][A-Za-z0-9_.-]*[$]?$ ]]; }
validate_port() { [[ "$1" =~ ^[0-9]{1,5}$ ]] && (( 10#$1 >= 1 && 10#$1 <= 65535 )); }

validate_ip "$LAB_IRAN_HOST"
validate_ip "$LAB_ABROAD_HOST"
[[ "$LAB_IRAN_HOST" != "$LAB_ABROAD_HOST" ]] || { echo 'LAB hosts must differ' >&2; exit 2; }
ip_cidr() {
  python3 - "$1" <<'PYCIDR'
import ipaddress, sys
address = ipaddress.ip_address(sys.argv[1])
print(f"{address}/{address.max_prefixlen}")
PYCIDR
}
IRAN_CIDR="$(ip_cidr "$LAB_IRAN_HOST")"
ABROAD_CIDR="$(ip_cidr "$LAB_ABROAD_HOST")"

IRAN_USER="${LAB_IRAN_SSH_USER:-root}"
ABROAD_USER="${LAB_ABROAD_SSH_USER:-root}"
IRAN_PORT="${LAB_IRAN_SSH_PORT:-22}"
ABROAD_PORT="${LAB_ABROAD_SSH_PORT:-22}"
validate_user "$IRAN_USER" && validate_user "$ABROAD_USER" || { echo 'invalid LAB SSH user' >&2; exit 2; }
validate_port "$IRAN_PORT" && validate_port "$ABROAD_PORT" || { echo 'invalid LAB SSH port' >&2; exit 2; }

RUN_ID="${GITHUB_RUN_ID:-$$}"
[[ "$RUN_ID" =~ ^[0-9]+$ ]] || { echo 'invalid workflow run ID' >&2; exit 2; }
INSTANCE="pairlab-$RUN_ID"
TUNNEL_NAME="pair$RUN_ID"
REMOTE_BASE="/opt/baft-pair-lab-$RUN_ID"
REMOTE_BIN="$REMOTE_BASE/baft-tunnel"
ECHO_STATE="$REMOTE_BASE/echo-state"
SERVE_DIR="$REMOTE_BASE/serve"
FWD_DIR="$REMOTE_BASE/fwd"
LOCAL_TMP="$(mktemp -d)"
SSH_KEY="$LOCAL_TMP/id_ed25519"
KNOWN_HOSTS="$LOCAL_TMP/known_hosts"
# Same TCP ports as every other trusted arm: 18300 is the inbound port the LAB pair has proven
# reachable from Iran, and 18080 is the loopback service port. Sharing them is safe because the
# arms serialize on one concurrency group and the preflight refuses a busy port.
TUNNEL_PORT=18300
SERVICE_PORT=18080
IRAN_LOCAL_PORT=18080
OFFER_PID_FILE="$LOCAL_TMP/offer.pid"
ECHO_UNIT="baft-pair-echo-$RUN_ID"
PREPARED_IRAN=0
PREPARED_ABROAD=0

install -m 600 /dev/null "$SSH_KEY"
printf '%s\n' "$LAB_SSH_PRIVATE_KEY" > "$SSH_KEY"
printf '%s\n' "$LAB_SSH_KNOWN_HOSTS" > "$KNOWN_HOSTS"
chmod 600 "$KNOWN_HOSTS"
# Never export raw credentials to ssh/scp or to candidate processes.
unset LAB_SSH_PRIVATE_KEY LAB_SSH_KNOWN_HOSTS

host_for() { [[ "$1" == iran ]] && printf '%s' "$LAB_IRAN_HOST" || printf '%s' "$LAB_ABROAD_HOST"; }
user_for() { [[ "$1" == iran ]] && printf '%s' "$IRAN_USER" || printf '%s' "$ABROAD_USER"; }
port_for() { [[ "$1" == iran ]] && printf '%s' "$IRAN_PORT" || printf '%s' "$ABROAD_PORT"; }
# LAB transient units use the harness-only baft-thlab@ namespace: baft-tunnel@<instance>.service
# resolves through the product's installed template and systemd-run refuses to create it (#697/#698).
tunnel_unit_for() { printf 'baft-thlab@%s.service' "$INSTANCE"; }
ABROAD_TUNNEL_UNIT="$(tunnel_unit_for abroad)"
IRAN_TUNNEL_UNIT="$(tunnel_unit_for iran)"

ssh_host() {
  local side="$1" command="$2" host
  host="$(host_for "$side")"
  [[ "$host" == *:* ]] && host="[$host]"
  ssh -i "$SSH_KEY" -p "$(port_for "$side")" -o BatchMode=yes -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$KNOWN_HOSTS" \
    -o GlobalKnownHostsFile=/dev/null -o ConnectTimeout=12 -o ServerAliveInterval=10 \
    -o ServerAliveCountMax=2 -o LogLevel=ERROR "$(user_for "$side")@$host" "$command"
}
copy_to_host() {
  local side="$1"; shift
  local host; host="$(host_for "$side")"; [[ "$host" == *:* ]] && host="[$host]"
  scp -i "$SSH_KEY" -P "$(port_for "$side")" -o BatchMode=yes -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$KNOWN_HOSTS" \
    -o GlobalKnownHostsFile=/dev/null -o ConnectTimeout=12 -o LogLevel=ERROR \
    "$@" "$(user_for "$side")@$host:$REMOTE_BASE/"
}
diagnose() {
  local side="$1"
  echo "PAIR_LAB_DIAGNOSTICS host=$side"
  ssh_host "$side" "journalctl --no-pager -n 80 -u '$(tunnel_unit_for "$side")' -u '$ECHO_UNIT' 2>/dev/null || true; ss -lntp || true" || true
  if [[ "$side" == abroad ]]; then
    ssh_host abroad "test -f '$REMOTE_BASE/offer.log' && tail -n 40 '$REMOTE_BASE/offer.log' || true" || true
  fi
}
cleanup() {
  local rc=$? prepared units extra_active offer_pid
  trap - EXIT
  for side in iran abroad; do
    prepared=0
    [[ "$side" == iran && "$PREPARED_IRAN" == 1 ]] && prepared=1
    [[ "$side" == abroad && "$PREPARED_ABROAD" == 1 ]] && prepared=1
    if (( prepared )); then
      if (( rc != 0 )); then diagnose "$side"; fi
      if [[ "$side" == abroad && -f "$OFFER_PID_FILE" ]]; then
        offer_pid="$(cat "$OFFER_PID_FILE" 2>/dev/null || true)"
        if [[ "$offer_pid" =~ ^[0-9]+$ ]]; then
          ssh_host abroad "kill -TERM -- -'$offer_pid' 2>/dev/null || kill -TERM '$offer_pid' 2>/dev/null || true" || true
        fi
      fi
      units="'$(tunnel_unit_for "$side")'"
      [[ "$side" == abroad ]] && units="$units '$ECHO_UNIT'"
      extra_active=""
      if [[ "$side" == abroad ]]; then
        extra_active=" || systemctl is-active --quiet '$ECHO_UNIT'"
      fi
      if ! ssh_host "$side" "
        systemctl stop $units 2>/dev/null || true
        sleep 1
        if systemctl is-active --quiet '$(tunnel_unit_for "$side")' $extra_active; then
          echo 'LAB units remain active; preserving their runtime files' >&2
          exit 1
        fi
        test ! -e '/run/baft-tunnel/$INSTANCE' || { echo 'systemd runtime directory remains; preserving files' >&2; exit 1; }
        systemctl reset-failed $units 2>/dev/null || true
        rm -rf '$REMOTE_BASE'
        test ! -e '$REMOTE_BASE'
      "; then
        echo "LAB cleanup incomplete on $side; temporary files were preserved" >&2
        rc=1
      fi
    fi
  done
  rm -rf "$LOCAL_TMP"
  exit "$rc"
}
trap cleanup EXIT

# Fail closed if hosts are not already provisioned with the two distinct service identities.
# This workflow never creates or edits host accounts, firewall rules, packages or persistent units.
for side in iran abroad; do
  # Built here rather than inside the remote command: a command substitution in the quoted ssh
  # string emitted an unmatched quote and the whole preflight died before contacting a host.
  extra_unit_assert=':'
  if [[ "$side" == abroad ]]; then
    extra_unit_assert="! systemctl is-active --quiet '$ECHO_UNIT'"
  fi
  ssh_host "$side" "set -eu
    test \$(id -u) -eq 0
    command -v systemd-run >/dev/null
    command -v systemctl >/dev/null
    command -v runuser >/dev/null
    command -v setsid >/dev/null
    command -v curl >/dev/null
    command -v ss >/dev/null
    test -x /usr/bin/python3
    test \"\$(uname -m)\" = x86_64
    command -v timeout >/dev/null
    command -v findmnt >/dev/null
    test -d /opt && test ! -L /opt
    test \$(stat -c '%U:%G' /opt) = root:root
    opt_mode=\$(stat -c '%a' /opt)
    python3 -c 'import sys; assert int(sys.argv[1], 8) & 0o022 == 0' \$opt_mode
    opt_options=\$(findmnt -n -o OPTIONS --target /opt)
    case \",\$opt_options,\" in *,noexec,*) echo '/opt is mounted noexec; refusing candidate execution' >&2; exit 2 ;; esac
    id baft-tunnel >/dev/null
    id baft-tunnel-agent >/dev/null
    id nobody >/dev/null
    test \$(id -u baft-tunnel) != \$(id -u baft-tunnel-agent)
    test \$(id -gn baft-tunnel) = baft-tunnel
    test \$(id -gn baft-tunnel-agent) = baft-tunnel-agent
    getent group nogroup >/dev/null
    test ! -e '$REMOTE_BASE' && test ! -L '$REMOTE_BASE'
    test ! -e '/run/baft-tunnel/$INSTANCE' && test ! -L '/run/baft-tunnel/$INSTANCE'
    ! systemctl is-active --quiet '$(tunnel_unit_for "$side")'
    $extra_unit_assert
    if systemctl list-units --type=service --state=running --no-legend 'baft-tunnel@*.service' | grep -q .; then
      echo 'existing BAFT-TUNNEL data-plane unit found; refusing shared-host candidate execution' >&2
      exit 2
    fi
    if systemctl list-units --type=service --state=running --no-legend 'baft-tunnel-agent@*.service' | grep -q .; then
      echo 'existing BAFT-TUNNEL agent unit found; refusing shared-host candidate execution' >&2
      exit 2
    fi
    if systemctl list-units --type=service --state=running --no-legend 'baft-tunnel-control-*.service' | grep -q .; then
      echo 'existing BAFT-TUNNEL privileged control helper found; refusing shared-host candidate execution' >&2
      exit 2
    fi
    if [ -e '/run/baft-tunnel' ] || [ -L '/run/baft-tunnel' ]; then
      test -d '/run/baft-tunnel' && test ! -L '/run/baft-tunnel'
      test \$(stat -c '%U:%G' '/run/baft-tunnel') = root:root
      parent_mode=\$(stat -c '%a' '/run/baft-tunnel')
      python3 -c 'import sys; assert int(sys.argv[1], 8) & 0o022 == 0' \"\$parent_mode\"
      for entry in /run/baft-tunnel/*; do
        [ -e \"\$entry\" ] || [ -L \"\$entry\" ] || continue
        case \"\$entry\" in
          /run/baft-tunnel/control)
            test -d \"\$entry\" && test ! -L \"\$entry\"
            case \$(stat -c '%U:%G:%a' \"\$entry\") in
              root:baft-tunnel-agent:770|root:baft-tunnel:770) ;;
              *) echo 'unsafe /run/baft-tunnel/control ownership; refusing shared-host candidate execution' >&2; exit 2 ;;
            esac ;;
          /run/baft-tunnel/manage)
            test -d \"\$entry\" && test ! -L \"\$entry\"
            case \$(stat -c '%U:%G:%a' \"\$entry\") in
              root:root:755) ;;
              *) echo 'unsafe /run/baft-tunnel/manage ownership; refusing shared-host candidate execution' >&2; exit 2 ;;
            esac ;;
          *) echo 'existing BAFT-TUNNEL runtime path found; refusing shared-host candidate execution' >&2; exit 2 ;;
        esac
      done
    fi
  "
  for port in "$TUNNEL_PORT" "$SERVICE_PORT"; do
    busy="$(ssh_host "$side" "ss -lntH 'sport = :$port'")"
    [[ -z "$busy" ]] || { echo "LAB port already in use: host=$side port=$port" >&2; exit 2; }
  done
done

# Tiny trusted echo and payload fixtures; neither reads nor receives SSH credentials.
cat > "$LOCAL_TMP/echo.py" <<'PY'
import json, os, socket, sys, threading
stats, port = sys.argv[1], int(sys.argv[2])
lock = threading.Lock()
connections = total = 0
def handle(client):
    global connections, total
    count = 0
    with client:
        while True:
            data = client.recv(65536)
            if not data:
                break
            client.sendall(data)
            count += len(data)
    with lock:
        connections += 1
        total += count
        temporary = stats + ".tmp"
        with open(temporary, "w", encoding="utf-8") as out:
            json.dump({"connections": connections, "bytes": total}, out)
        os.replace(temporary, stats)
server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("127.0.0.1", port))
server.listen(32)
while True:
    client, _ = server.accept()
    threading.Thread(target=handle, args=(client,), daemon=True).start()
PY
cat > "$LOCAL_TMP/payload.py" <<'PY'
import hashlib, socket, sys, time
size, port = int(sys.argv[1]), int(sys.argv[2])
payload = bytes((i % 251 for i in range(size)))
end = time.monotonic() + 40
while True:
    try:
        stream = socket.create_connection(("127.0.0.1", port), timeout=2)
        break
    except OSError:
        if time.monotonic() >= end:
            raise
        time.sleep(.5)
with stream:
    stream.settimeout(60)
    stream.sendall(payload)
    stream.shutdown(socket.SHUT_WR)
    received = bytearray()
    while len(received) < len(payload):
        part = stream.recv(min(65536, len(payload) - len(received)))
        if not part:
            break
        received.extend(part)
if received != payload:
    raise SystemExit(f"payload mismatch {len(received)}/{len(payload)}")
print(f"DATA_PATH_OK bytes={len(received)} sha256={hashlib.sha256(received).hexdigest()}")
PY

# Stage the candidate executable, root-owned and read-only to the service user.
for side in iran abroad; do
  [[ "$side" == iran ]] && PREPARED_IRAN=1 || PREPARED_ABROAD=1
  ssh_host "$side" "mkdir -m 0755 '$REMOTE_BASE' && test -d '$REMOTE_BASE' && test ! -L '$REMOTE_BASE' && test \$(stat -c '%U:%G:%a' '$REMOTE_BASE') = root:root:755"
  if [[ ! -e "$LOCAL_TMP/baft-tunnel" ]]; then install -m 0755 "$CANDIDATE_BINARY" "$LOCAL_TMP/baft-tunnel"; fi
  copy_to_host "$side" "$LOCAL_TMP/baft-tunnel" "$LOCAL_TMP/echo.py" "$LOCAL_TMP/payload.py"
  remote_binary_sha256="$(ssh_host "$side" "sha256sum '$REMOTE_BASE/baft-tunnel' | cut -d ' ' -f1")"
  [[ "$remote_binary_sha256" == "$CANDIDATE_BINARY_SHA256" ]] || {
    echo "remote candidate binary digest mismatch: host=$side expected=$CANDIDATE_BINARY_SHA256 actual=$remote_binary_sha256" >&2
    exit 1
  }
  echo "PAIR_REMOTE_BINARY_VERIFIED host=$side sha256=$remote_binary_sha256"
  ssh_host "$side" "set -eu
    chown root:root '$REMOTE_BASE/baft-tunnel' '$REMOTE_BASE/echo.py' '$REMOTE_BASE/payload.py'
    chmod 0755 '$REMOTE_BASE/baft-tunnel'
    chmod 0644 '$REMOTE_BASE/echo.py' '$REMOTE_BASE/payload.py'
  "
done
# Each side owns only its own pairing directory; pairing writes the key material there.
ssh_host abroad "install -d -o baft-tunnel -g baft-tunnel -m 0750 '$SERVE_DIR' && install -d -o nobody -g nogroup -m 0700 '$ECHO_STATE' && install -m 0600 -o nobody -g nogroup /dev/null '$ECHO_STATE/stats.json'"
ssh_host iran "install -d -o baft-tunnel -g baft-tunnel -m 0750 '$FWD_DIR'"

echo "PAIR_LAB_START_ECHO_FIXTURE host=abroad unit=$ECHO_UNIT port=$SERVICE_PORT"
ssh_host abroad "systemd-run --quiet --collect --unit='$ECHO_UNIT' --property=User=nobody --property=Group=nogroup --property=UMask=0077 --property=NoNewPrivileges=yes --property=PrivateTmp=yes --property=PrivateDevices=yes --property=ProtectSystem=strict --property=ProtectHome=yes --property=ProtectKernelTunables=yes --property=ProtectKernelModules=yes --property=ProtectKernelLogs=yes --property=ProtectControlGroups=yes --property=ProtectClock=yes --property=ProtectHostname=yes --property=RestrictSUIDSGID=yes --property=RestrictNamespaces=yes --property=RestrictRealtime=yes --property=LockPersonality=yes --property=MemoryDenyWriteExecute=yes --property='SystemCallFilter=@system-service' --property=SystemCallArchitectures=native --property=CapabilityBoundingSet= --property=AmbientCapabilities= --property=RuntimeMaxSec=1500 --property=TimeoutStopSec=3 --property=MemoryMax=96M --property=TasksMax=32 --property=LimitNOFILE=128 --property=IPAddressDeny=any --property='IPAddressAllow=127.0.0.0/8 ::1/128' --property='RestrictAddressFamilies=AF_INET' --property='ReadWritePaths=$ECHO_STATE' -- /usr/bin/python3 '$REMOTE_BASE/echo.py' '$ECHO_STATE/stats.json' '$SERVICE_PORT'"

# ---------------------------------------------------------------- the documented pairing path
echo "PAIR_LAB_OFFER host=abroad name=$TUNNEL_NAME tunnel_port=$TUNNEL_PORT service_port=$SERVICE_PORT"
ssh_host abroad "setsid runuser -u baft-tunnel -- '$REMOTE_BIN' pair offer --name '$TUNNEL_NAME' --service-port '$SERVICE_PORT' --tunnel-port '$TUNNEL_PORT' --host '$LAB_ABROAD_HOST' --dir '$SERVE_DIR' --yes > '$REMOTE_BASE/offer.log' 2>&1 < /dev/null & echo \$! > '$REMOTE_BASE/offer.pid'"
ssh_host abroad "cat '$REMOTE_BASE/offer.pid'" > "$OFFER_PID_FILE"
OFFER_CODE=""
for _ in $(seq 1 30); do
  OFFER_CODE="$(ssh_host abroad "grep -oE 'BAFT1-[A-Za-z0-9._-]+' '$REMOTE_BASE/offer.log' | head -1" || true)"
  [[ -n "$OFFER_CODE" ]] && break
  sleep 1
done
[[ -n "$OFFER_CODE" ]] || { echo 'pairing code was not printed by pair offer' >&2; exit 1; }
echo "PAIR_CODE_ISSUED code_len=${#OFFER_CODE}"

# Negative control: a tampered code must be refused and must leave no configuration behind.
# Mutate a character in the middle of the payload, not the last one: the trailing base64 bits can
# be non-canonical, so flipping the final character may decode to the very same bytes.
TAMPER_AT=$(( ${#OFFER_CODE} / 2 ))
TAMPER_CHAR="$(printf '%s' "${OFFER_CODE:$TAMPER_AT:1}")"
[[ "$TAMPER_CHAR" == A ]] && TAMPER_CHAR=B || TAMPER_CHAR=A
TAMPERED="${OFFER_CODE:0:$TAMPER_AT}${TAMPER_CHAR}${OFFER_CODE:$(( TAMPER_AT + 1 ))}"
[[ "$TAMPERED" != "$OFFER_CODE" ]] || { echo 'could not build a distinct tampered code' >&2; exit 1; }
echo "PAIR_NEGATIVE_TAMPERED_CODE attempt=1 mutated_offset=$TAMPER_AT"
set +e
ssh_host iran "runuser -u baft-tunnel -- '$REMOTE_BIN' pair accept '$TAMPERED' --dir '$FWD_DIR' --location iran" > "$LOCAL_TMP/tampered.out" 2>&1
TAMPERED_RC=$?
set -e
tail -n 5 "$LOCAL_TMP/tampered.out" || true
(( TAMPERED_RC != 0 )) || { echo 'a tampered pairing code was accepted' >&2; exit 1; }
ssh_host iran "test ! -e '$FWD_DIR/config.json' && test ! -e '$FWD_DIR/node.key'" || {
  echo 'a refused pairing left configuration or keys behind' >&2; exit 1;
}
echo "PAIR_NEGATIVE_TAMPERED_CODE refused=1 rc=$TAMPERED_RC leftovers=0"

# The real code goes over stdin (`accept -`), as the product documents, so it never appears in the
# host's process list. `accept` succeeding is itself the proof that the code arrived.
echo "PAIR_LAB_ACCEPT host=iran code_delivery=stdin"
printf '%s\n' "$OFFER_CODE" | ssh_host iran "runuser -u baft-tunnel -- '$REMOTE_BIN' pair accept - --dir '$FWD_DIR' --location iran" > "$LOCAL_TMP/accept.out" 2>&1
cat "$LOCAL_TMP/accept.out"
# Match the fingerprint value itself: the offer side prints it mid-sentence ("Its key fingerprint: X"),
# so field numbers differ between the two messages.
ACCEPT_FP="$(grep -oE '[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}' "$LOCAL_TMP/accept.out" | head -1 || true)"

for _ in $(seq 1 30); do
  ssh_host abroad "grep -q 'Configuration written' '$REMOTE_BASE/offer.log' && test -e '$SERVE_DIR/config.json'" && break
  sleep 1
done
ssh_host abroad "test -e '$SERVE_DIR/config.json' && test -e '$SERVE_DIR/node.key'" || {
  echo 'pair offer did not write the serving configuration' >&2; exit 1;
}
ssh_host iran "test -e '$FWD_DIR/config.json' && test -e '$FWD_DIR/node.key'" || {
  echo 'pair accept did not write the forwarding configuration' >&2; exit 1;
}
OFFER_FP="$(ssh_host abroad "grep -oE '[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}' '$REMOTE_BASE/offer.log' | head -1" || true)"
[[ -n "$ACCEPT_FP" && -n "$OFFER_FP" ]] || { echo 'could not read both pairing fingerprints' >&2; exit 1; }
[[ "$ACCEPT_FP" == "$OFFER_FP" ]] || {
  echo "pairing fingerprints differ: offer=$OFFER_FP accept=$ACCEPT_FP" >&2; exit 1;
}
echo "PAIR_FINGERPRINTS_MATCH value=$OFFER_FP"

# Fetch the two written configurations for the shape check (they contain no private key material).
ssh_host abroad "cat '$SERVE_DIR/config.json'" > "$LOCAL_TMP/serve.json"
ssh_host iran "cat '$FWD_DIR/config.json'" > "$LOCAL_TMP/fwd.json"
python3 - "$LOCAL_TMP" "$INSTANCE" "$LAB_ABROAD_HOST" "$SERVICE_PORT" "$TUNNEL_PORT" <<'PYCFG'
import json, sys
tmp, inst, abroad, service_port, tunnel_port = sys.argv[1:6]
serve = json.load(open(f"{tmp}/serve.json"))
fwd = json.load(open(f"{tmp}/fwd.json"))
assert serve["mode"] == "serve" and fwd["mode"] == "forward", (serve["mode"], fwd["mode"])
for cfg in (serve, fwd):
    assert cfg["engine"] == "tcp-tls", cfg["engine"]
    assert cfg["direction"] == "direct", cfg["direction"]
assert int(serve["protocol_version"]) == 2, serve["protocol_version"]
assert int(fwd["protocol_version"]) == 2, fwd["protocol_version"]
assert serve["tunnel_id"] == fwd["tunnel_id"], (serve["tunnel_id"], fwd["tunnel_id"])
assert fwd["session_rotate_secs"] == 10, fwd["session_rotate_secs"]
assert "session_rotate_secs" not in serve, serve.get("session_rotate_secs")
assert serve["peer_id"] == fwd["local_id"] and fwd["peer_id"] == serve["local_id"], "peer ids not linked"
assert serve["listen"].endswith(":" + tunnel_port), serve["listen"]
assert serve["target"].startswith("127.0.0.1:"), serve["target"]
assert serve["target"].endswith(":" + service_port), serve["target"]
assert fwd["listen"].startswith("127.0.0.1:"), fwd["listen"]
assert fwd["listen"].endswith(":" + service_port), fwd["listen"]
assert fwd["remote"] == f"{abroad}:{tunnel_port}", fwd["remote"]
# The forwarder's server name comes from the serving certificate's SAN, so it is the bare peer
# address for an IP pairing (setup::join takes it from the peer bundle).
assert fwd["server_name"] in (abroad, f"IP:{abroad}"), fwd["server_name"]
print(
    "PAIR_CONFIG_SHAPE_OK engine=tcp-tls direction=direct listen_and_target_ported=1 "
    f"peer_ids_linked=1 rotation_default_secs=10 server_name={fwd['server_name']}"
)
PYCFG

# ---------------------------------------------------------------- run the pair it just wrote
service_unit_props="--property=User=baft-tunnel --property=Group=baft-tunnel --property=UMask=0077 \
--property=NoNewPrivileges=yes --property=PrivateTmp=yes --property=PrivateDevices=yes \
--property=ProtectSystem=strict --property=ProtectHome=yes --property=ProtectKernelTunables=yes \
--property=ProtectKernelModules=yes --property=ProtectKernelLogs=yes --property=ProtectControlGroups=yes \
--property=ProtectClock=yes --property=ProtectHostname=yes --property=RestrictSUIDSGID=yes \
--property=RestrictNamespaces=yes --property=RestrictRealtime=yes --property=LockPersonality=yes \
--property=MemoryDenyWriteExecute=yes --property='SystemCallFilter=@system-service' \
--property=SystemCallArchitectures=native --property=CapabilityBoundingSet= --property=AmbientCapabilities= \
--property=RuntimeMaxSec=1500 --property=TimeoutStopSec=10 --property=MemoryMax=512M --property=TasksMax=256 \
--property=LimitNOFILE=4096 --property=ProtectProc=invisible --property=ProcSubset=pid \
--property='InaccessiblePaths=-/etc/baft-tunnel -/var/lib/baft-tunnel -/var/lib/baft-tunnel-agent -/run/baft-tunnel/control'"

echo "PAIR_LAB_START_TUNNEL host=abroad unit=$ABROAD_TUNNEL_UNIT"
ssh_host abroad "systemd-run --quiet --collect --unit='$ABROAD_TUNNEL_UNIT' $service_unit_props \
  --property=WorkingDirectory='$SERVE_DIR' --property='RuntimeDirectory=baft-tunnel/$INSTANCE' \
  --property=RuntimeDirectoryMode=0750 --property='Environment=BAFT_TUNNEL_CONTROL_SOCKET=/run/baft-tunnel/$INSTANCE/control.sock' \
  --property=IPAddressDeny=any --property='IPAddressAllow=127.0.0.0/8 ::1/128 $IRAN_CIDR' \
  --property='RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX' \
  -- '$REMOTE_BIN' apply --config '$SERVE_DIR/config.json' --confirm"
echo "PAIR_LAB_START_TUNNEL host=iran unit=$IRAN_TUNNEL_UNIT"
ssh_host iran "systemd-run --quiet --collect --unit='$IRAN_TUNNEL_UNIT' $service_unit_props \
  --property=WorkingDirectory='$FWD_DIR' --property='RuntimeDirectory=baft-tunnel/$INSTANCE' \
  --property=RuntimeDirectoryMode=0750 --property='Environment=BAFT_TUNNEL_CONTROL_SOCKET=/run/baft-tunnel/$INSTANCE/control.sock' \
  --property=IPAddressDeny=any --property='IPAddressAllow=127.0.0.0/8 ::1/128 $ABROAD_CIDR' \
  --property='RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX' \
  -- '$REMOTE_BIN' apply --config '$FWD_DIR/config.json' --confirm"

wait_listener() {
  local side="$1" port="$2" attempt
  for attempt in {1..30}; do
    if ssh_host "$side" "ss -lntH 'sport = :$port' | grep -q LISTEN"; then return 0; fi
    sleep 1
  done
  echo "listener did not become ready: side=$side port=$port" >&2
  return 1
}
wait_listener abroad "$SERVICE_PORT"
wait_listener abroad "$TUNNEL_PORT"
wait_listener iran "$IRAN_LOCAL_PORT"

probe() {
  local label="$1" size="$2"
  if ssh_host iran "timeout 90 python3 '$REMOTE_BASE/payload.py' $size '$IRAN_LOCAL_PORT'" > "$LOCAL_TMP/probe.out" 2>&1 \
    && grep -Eq "^DATA_PATH_OK bytes=$size sha256=[0-9a-f]{64}$" "$LOCAL_TMP/probe.out"; then
    echo "PAIR_PROBE label=$label size=$size result=PASS"
    cat "$LOCAL_TMP/probe.out"
    return 0
  fi
  echo "PAIR_PROBE label=$label size=$size result=FAIL"
  tail -n 20 "$LOCAL_TMP/probe.out" || true
  return 1
}

ok=0
for _ in $(seq 1 30); do
  if ssh_host iran "timeout 25 python3 '$REMOTE_BASE/payload.py' 65536 '$IRAN_LOCAL_PORT'" >/dev/null 2>&1; then ok=1; break; fi
  sleep 2
done
(( ok )) || { echo 'data path never came up after pairing' >&2; exit 1; }
echo "PAIR_DATA_PATH_UP=1"
probe paired-64k 65536 || exit 1
probe paired-2m 2097152 || exit 1

# The joiner is in Iran, so pairing must have set the 10 s rotation default; require it to act.
sleep 14
ROTATION_EVENTS="$(ssh_host iran "journalctl --no-pager -u '$IRAN_TUNNEL_UNIT' -o cat 2>/dev/null | grep -c '^session rotated: draining the previous session$' || true")"
[[ "$ROTATION_EVENTS" =~ ^[0-9]+$ ]] || ROTATION_EVENTS=0
(( ROTATION_EVENTS >= 1 )) || { echo "pairing's rotation default did not act: rotations=$ROTATION_EVENTS" >&2; exit 1; }
echo "PAIR_ROTATION_EVENTS=$ROTATION_EVENTS"
probe paired-after-rotation 2097152 || exit 1

# Recovery: kill the forwarder's process and prove the pair still carries after a restart.
FWD_PID="$(ssh_host iran "systemctl show -p MainPID --value '$IRAN_TUNNEL_UNIT'")"
[[ "$FWD_PID" =~ ^[1-9][0-9]*$ ]] || { echo "could not read the forwarder pid: $FWD_PID" >&2; exit 1; }
echo "PAIR_RECOVERY_KILL pid=$FWD_PID"
ssh_host iran "kill -9 '$FWD_PID' || true"
sleep 3
ssh_host iran "systemctl reset-failed '$IRAN_TUNNEL_UNIT' 2>/dev/null || true"
ssh_host iran "systemd-run --quiet --collect --unit='$IRAN_TUNNEL_UNIT' $service_unit_props \
  --property=WorkingDirectory='$FWD_DIR' --property='RuntimeDirectory=baft-tunnel/$INSTANCE' \
  --property=RuntimeDirectoryMode=0750 --property='Environment=BAFT_TUNNEL_CONTROL_SOCKET=/run/baft-tunnel/$INSTANCE/control.sock' \
  --property=IPAddressDeny=any --property='IPAddressAllow=127.0.0.0/8 ::1/128 $ABROAD_CIDR' \
  --property='RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX' \
  -- '$REMOTE_BIN' apply --config '$FWD_DIR/config.json' --confirm"
wait_listener iran "$IRAN_LOCAL_PORT"
ok=0
for _ in $(seq 1 30); do
  if ssh_host iran "timeout 25 python3 '$REMOTE_BASE/payload.py' 65536 '$IRAN_LOCAL_PORT'" >/dev/null 2>&1; then ok=1; break; fi
  sleep 2
done
(( ok )) || { echo 'data path did not recover after the forwarder restart' >&2; exit 1; }
probe after-restart 2097152 || exit 1
echo "PAIR_RECOVERY=PASS restarted_forwarder=1"

for side in iran abroad; do
  ssh_host "$side" "systemctl is-active --quiet '$(tunnel_unit_for "$side")'"
done
echo "PAIR_ACCEPTANCE=PASS pairing=tcp-tls-direct fingerprints_match=1 tampered_refused=1 rotation_default_secs=10 rotation_events=$ROTATION_EVENTS recovery=pass host_state_removed_by_cleanup=1"
echo "PAIR_LAB_SUMMARY candidate_sha=$CANDIDATE_SHA binary_sha256=$CANDIDATE_BINARY_SHA256 tunnel_port=$TUNNEL_PORT service_port=$SERVICE_PORT"
