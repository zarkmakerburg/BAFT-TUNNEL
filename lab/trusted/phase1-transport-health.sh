#!/usr/bin/env bash
# Trusted main-branch harness for the ADR-0049 transport health (ADR-0041) two-host LAB: health.json of both nodes must show real kernel RTT samples under traffic and must leave healthy/authenticated when the carrier is cut.
# Only this script receives SSH credentials. The PR binary is executed remotely as
# baft-tunnel / baft-tunnel-agent under transient, bounded systemd services.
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
echo "TH_CANDIDATE_BINARY_SHA256=$CANDIDATE_BINARY_SHA256"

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
INSTANCE="thlab-$RUN_ID"
REMOTE_BASE="/opt/baft-th-lab-$RUN_ID"
REMOTE_BIN="$REMOTE_BASE/baft-tunnel"
ECHO_STATE="$REMOTE_BASE/echo-state"
LOCAL_TMP="$(mktemp -d)"
SSH_KEY="$LOCAL_TMP/id_ed25519"
KNOWN_HOSTS="$LOCAL_TMP/known_hosts"
TUNNEL_PORT=18300
LOCAL_PORT=18080
ECHO_PORT=18080
IRAN_API_PORT=18180
ABROAD_API_PORT=18180
ECHO_UNIT="baft-th-echo-$RUN_ID"
RELAY_UNIT="baft-th-relay-a-$RUN_ID"
RELAY_PORT=18400
RELAY_B_PORT=18401  # unused here; keeps the shared config generator arguments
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
api_port_for() { [[ "$1" == iran ]] && printf '%s' "$IRAN_API_PORT" || printf '%s' "$ABROAD_API_PORT"; }
side_dir() { printf '%s/%s' "$REMOTE_BASE" "$1"; }
agent_state_dir() { printf '%s/agent-state-%s' "$REMOTE_BASE" "$1"; }
# Namespace the LAB's transient units AWAY from the product's unit template. The registered hosts have
# the product installed, so /etc/systemd/system/baft-tunnel@.service exists and any name of the form
# baft-tunnel@<instance>.service always resolves through that template: systemd reports it as loaded
# and systemd-run refuses to create it (run 47713631059: load=loaded active=inactive
# fragment=/etc/systemd/system/baft-tunnel@.service, on both hosts, for the whole 15 s wait). A name in
# this harness's own namespace has no template behind it, so it can be created and released cleanly.
tunnel_unit_for() { printf 'baft-thlab@%s.service' "$INSTANCE"; }
agent_unit_for() { printf 'baft-thlab-agent@%s.service' "$INSTANCE"; }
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
copy_from_host() {
  local side="$1" remote_file="$2" local_file="$3" host
  host="$(host_for "$side")"; [[ "$host" == *:* ]] && host="[$host]"
  scp -i "$SSH_KEY" -P "$(port_for "$side")" -o BatchMode=yes -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$KNOWN_HOSTS" \
    -o GlobalKnownHostsFile=/dev/null -o ConnectTimeout=12 -o LogLevel=ERROR \
    "$(user_for "$side")@$host:$remote_file" "$local_file"
}
diagnose() {
  local side="$1"
  echo "TH_LAB_DIAGNOSTICS host=$side"
  ssh_host "$side" "journalctl --no-pager -n 100 -u '$(tunnel_unit_for "$side")' -u '$(agent_unit_for "$side")' -u '$ECHO_UNIT' 2>/dev/null || true; ss -lntp || true" || true
}
cleanup() {
  local rc=$? prepared units extra_unit ready attempt
  trap - EXIT
  for side in iran abroad; do
    prepared=0
    [[ "$side" == iran && "$PREPARED_IRAN" == 1 ]] && prepared=1
    [[ "$side" == abroad && "$PREPARED_ABROAD" == 1 ]] && prepared=1
    if (( prepared )); then
      if (( rc != 0 )); then diagnose "$side"; fi
      units="'$(agent_unit_for "$side")' '$(tunnel_unit_for "$side")'"
      extra_unit=""
      if [[ "$side" == abroad ]]; then
        units="$units '$ECHO_UNIT'"
        extra_unit="$ECHO_UNIT"
      else
        units="$units '$RELAY_UNIT'"
        extra_unit="$RELAY_UNIT"
      fi
      # The loss qdisc is removed from the runner side, before any strict check below can abort
      # cleanup: a nested ssh_host call inside the remote command string never executes, which is
      # how a failed arm leaked netem on lo and poisoned the following runs.
      if [[ "$side" == iran ]]; then
        ssh_host "$side" "if tc qdisc show dev lo | grep -q netem; then tc qdisc del dev lo root; fi" || true
      fi
      if ! ssh_host "$side" "systemctl stop $units 2>/dev/null || true; for u in $units; do u=\${u//\'/}; rm -f \"/run/systemd/transient/\$u\" 2>/dev/null || true; done; rm -f /run/systemd/transient/baft-thlab@*.service /run/systemd/transient/baft-thlab-agent@*.service 2>/dev/null || true; rm -rf /run/systemd/transient/baft-thlab@*.service.d /run/systemd/transient/baft-thlab-agent@*.service.d 2>/dev/null || true; systemctl daemon-reload 2>/dev/null || true"; then
        echo "could not stop LAB units on $side; temporary files were preserved" >&2
        rc=1
        continue
      fi
      # systemd removes a transient unit's RuntimeDirectory asynchronously; wait for both the unit
      # and the directory instead of failing on the first second.
      ready=0
      for attempt in {1..20}; do
        if ssh_host "$side" "
          if systemctl is-active --quiet '$(agent_unit_for "$side")'; then exit 1; fi
          if systemctl is-active --quiet '$(tunnel_unit_for "$side")'; then exit 1; fi
          if systemctl is-active --quiet '$extra_unit'; then exit 1; fi
          test ! -e '/run/baft-tunnel/$INSTANCE'
        "; then
          ready=1
          break
        fi
        sleep 1
      done
      if (( ! ready )); then
        echo "LAB units or the systemd runtime directory remain on $side; temporary files were preserved" >&2
        rc=1
        continue
      fi
      if ! ssh_host "$side" "systemctl reset-failed $units 2>/dev/null || true; for u in $units; do u=\${u//\'/}; rm -f \"/run/systemd/transient/\$u\" 2>/dev/null || true; done; rm -f /run/systemd/transient/baft-thlab@*.service /run/systemd/transient/baft-thlab-agent@*.service 2>/dev/null || true; rm -rf /run/systemd/transient/baft-thlab@*.service.d /run/systemd/transient/baft-thlab-agent@*.service.d 2>/dev/null || true; systemctl daemon-reload 2>/dev/null || true; rm -rf '$REMOTE_BASE'"; then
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
# This workflow never creates, edits or removes host accounts, firewall rules, packages or
# persistent systemd files.
for side in iran abroad; do
  api_port="$(api_port_for "$side")"
  ssh_host "$side" "set -eu
    test \$(id -u) -eq 0
    command -v systemd-run >/dev/null
    command -v systemctl >/dev/null
    command -v runuser >/dev/null
    command -v curl >/dev/null
    command -v ss >/dev/null
    test -x /usr/bin/python3
    test "$(uname -m)" = x86_64
    command -v timeout >/dev/null
    command -v findmnt >/dev/null
    command -v tc >/dev/null
    test -d /opt && test ! -L /opt
    test \$(stat -c '%U:%G' /opt) = root:root
    opt_mode=\$(stat -c '%a' /opt)
    python3 -c 'import sys; assert int(sys.argv[1], 8) & 0o022 == 0' \$opt_mode
    opt_options=\$(findmnt -n -o OPTIONS --target /opt)
    case \",\$opt_options,\" in *,noexec,*) echo \"/opt is mounted noexec; refusing candidate execution\" >&2; exit 2 ;; esac
    id baft-tunnel >/dev/null
    id baft-tunnel-agent >/dev/null
    id nobody >/dev/null
    test \$(id -u baft-tunnel) != \$(id -u baft-tunnel-agent)
    test \$(id -u nobody) != 0
    test \$(id -gn baft-tunnel) = baft-tunnel
    test \$(id -gn baft-tunnel-agent) = baft-tunnel-agent
    getent group baft-tunnel >/dev/null
    getent group nogroup >/dev/null
    id -nG baft-tunnel-agent | grep -Eq '(^| )baft-tunnel( |$)'
    test ! -e '$REMOTE_BASE' && test ! -L '$REMOTE_BASE'
    test ! -e '/run/baft-tunnel/$INSTANCE' && test ! -L '/run/baft-tunnel/$INSTANCE'
    ! systemctl is-active --quiet '$(agent_unit_for "$side")'
    ! systemctl is-active --quiet '$(tunnel_unit_for "$side")'
    $([[ "$side" == abroad ]] && printf "! systemctl is-active --quiet '%s'" "$ECHO_UNIT" || printf "! systemctl is-active --quiet '%s'" "$RELAY_UNIT")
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
      python3 -c 'import sys; assert int(sys.argv[1], 8) & 0o022 == 0' "\$parent_mode"
      for entry in /run/baft-tunnel/*; do
        [ -e "\$entry" ] || [ -L "\$entry" ] || continue
        if [ "\$entry" = '/run/baft-tunnel/control' ]; then
          test -d "\$entry" && test ! -L "\$entry"
          control_owner=\$(stat -c '%U:%G:%a' "\$entry")
          if [ "\$control_owner" != 'root:baft-tunnel-agent:770' ] && [ "\$control_owner" != 'root:baft-tunnel:770' ]; then
            echo 'unsafe /run/baft-tunnel/control ownership; refusing shared-host candidate execution' >&2
            exit 2
          fi
          continue
        fi
        if [ "\$entry" = '/run/baft-tunnel/manage' ]; then
          test -d "\$entry" && test ! -L "\$entry"
          manage_owner=\$(stat -c '%U:%G:%a' "\$entry")
          if [ "\$manage_owner" != 'root:root:755' ]; then
            echo 'unsafe /run/baft-tunnel/manage ownership; refusing shared-host candidate execution' >&2
            exit 2
          fi
          continue
        fi
        echo 'existing BAFT-TUNNEL runtime path found; refusing shared-host candidate execution' >&2
        exit 2
      done
    fi
  "
  for port in "$api_port" "$TUNNEL_PORT" "$LOCAL_PORT" "$ECHO_PORT" "$RELAY_PORT"; do
    busy="$(ssh_host "$side" "ss -lntH 'sport = :$port'")"
    [[ -z "$busy" ]] || { echo "LAB port already in use: host=$side port=$port" >&2; exit 2; }
  done
done

# Clear stale (inactive/failed) transient units left by a previous crashed/cancelled run that
# used this same run id, so systemd-run does not fail with "Unit ... already exists.". Only this
# harness's own run-scoped unit names are touched; unrelated units are never stopped or reset.
# systemctl stop+reset-failed is not enough when a transient unit is already inactive (dead): stop
# becomes a no-op and reset-failed only clears failed state, leaving the transient unit file in
# /run/systemd/transient/. Remove that file directly (only our own run-scoped names) and reload.
cleanup_stale_unit() {
  local side="$1" unit="$2"
  echo "TH_STALE_UNIT_CLEANUP side=$side unit=$unit before=$(ssh_host "$side" "ls -la /run/systemd/transient/ 2>/dev/null | grep -i 'baft' || echo '(no baft files)'" 2>/dev/null || echo '(ls failed)')"
  # Removing the transient unit file and reloading is not sufficient on its own. A transient
  # instance that is still being stopped keeps its name reserved in systemd, and a systemd-run in
  # that window fails with "Unit ... already exists" even though no file is left on disk (run
  # 47709579995: cleanup reported no baft files, then the start failed 34 s later). Re-clean while
  # waiting, bounded, for systemd to report the name free, and print the real state either way so a
  # repeat is diagnosable instead of opaque.
  ssh_host "$side" "set +e
    systemctl stop '$unit' 2>/dev/null || true
    systemctl reset-failed '$unit' 2>/dev/null || true
    systemctl disable '$unit' 2>/dev/null || true
    systemctl clean '$unit' 2>/dev/null || true
    rm -f '/run/systemd/transient/$unit' 2>/dev/null || true
    rmdir '/run/systemd/transient/$unit.d' 2>/dev/null || true
    rm -f /run/systemd/transient/baft-thlab@*.service /run/systemd/transient/baft-thlab-agent@*.service 2>/dev/null || true
    rm -rf /run/systemd/transient/baft-thlab@*.service.d /run/systemd/transient/baft-thlab-agent@*.service.d 2>/dev/null || true
    systemctl daemon-reload 2>/dev/null || true
    load=\$(systemctl show -p LoadState --value '$unit' 2>/dev/null)
    active=\$(systemctl show -p ActiveState --value '$unit' 2>/dev/null)
    for attempt in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
      if [ \"\$load\" = not-found ] || [ -z \"\$load\" ]; then break; fi
      echo \"TH_STALE_UNIT_WAIT unit='$unit' attempt=\$attempt load=\$load active=\$active\"
      case \"\$active\" in active|activating|deactivating|reloading) systemctl stop '$unit' >/dev/null 2>&1 || true ;; esac
      systemctl reset-failed '$unit' >/dev/null 2>&1 || true
      systemctl daemon-reload >/dev/null 2>&1 || true
      sleep 1
      load=\$(systemctl show -p LoadState --value '$unit' 2>/dev/null)
      active=\$(systemctl show -p ActiveState --value '$unit' 2>/dev/null)
    done
    echo \"TH_STALE_UNIT_STATE unit='$unit' load=\$load active=\$active fragment=\$(systemctl show -p FragmentPath --value '$unit' 2>/dev/null)\"
  " || true
  echo "TH_STALE_UNIT_CLEANUP side=$side unit=$unit after=$(ssh_host "$side" "ls -la /run/systemd/transient/ 2>/dev/null | grep -i 'baft' || echo '(no baft files)'" 2>/dev/null || echo '(ls failed)')"
}
log_unit_state() {
  local side="$1" unit="$2"
  echo "TH_UNIT_STATE side=$side unit=$unit $(ssh_host "$side" "systemctl show '$unit' -p LoadState -p ActiveState -p FragmentPath -p MainPID --no-pager" 2>/dev/null | tr '\n' ' ')"
}
for side in iran abroad; do
  for unit in "$(tunnel_unit_for "$side")" "$(agent_unit_for "$side")"; do
    cleanup_stale_unit "$side" "$unit"
  done
done
cleanup_stale_unit abroad "$ECHO_UNIT"
cleanup_stale_unit iran "$RELAY_UNIT"
echo "TH_STALE_UNIT_CLEANUP attempted"

# The heavy-loss arm installs netem on Iran's loopback. A run that is cancelled, killed or that
# loses its runner after injection can leave that qdisc behind, and a lossy loopback then breaks
# every later run in a way that looks like a WAN fault: the TCP connect to the abroad serve succeeds
# (that leg is not on lo) but the tunnel's TLS handshake, whose bytes cross 127.0.0.1 twice through
# the relay, times out at both ends and only occasionally completes. Remove only netem from lo,
# which is the one qdisc this harness itself installs, and record the baseline either way.
for side in iran abroad; do
  loopback_qdisc="$(ssh_host "$side" "tc qdisc show dev lo")"
  echo "TH_LOOPBACK_QDISC host=$side baseline=$(printf '%s' "$loopback_qdisc" | tr '\n' ';')"
  if printf '%s\n' "$loopback_qdisc" | grep -q 'netem'; then
    echo "TH_LOOPBACK_QDISC_STALE host=$side action=clear"
    ssh_host "$side" "tc qdisc del dev lo root"
    loopback_qdisc="$(ssh_host "$side" "tc qdisc show dev lo")"
    if printf '%s\n' "$loopback_qdisc" | grep -q 'netem'; then
      echo "stale netem on lo survived cleanup: host=$side" >&2
      exit 2
    fi
    echo "TH_LOOPBACK_QDISC_CLEAN host=$side value=$(printf '%s' "$loopback_qdisc" | tr '\n' ';')"
  fi
done

# Build tiny trusted echo and payload fixtures; neither reads nor receives SSH credentials.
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
import hashlib, socket, sys, threading, time
size, port, rate = int(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3])  # rate in bytes/second, 0 = unpaced
# Parallel streams keep segments in flight in every sampling interval. A single socket spends
# most of a heavily lossy interval in RTO backoff with nothing to retransmit, so the probe
# window sees intervals without retransmissions even though the path really is losing packets.
streams = int(sys.argv[4]) if len(sys.argv) > 4 else 1
if streams < 1:
    streams = 1
per_stream = size // streams
payload = bytes((i * 7 + i // 251) % 256 for i in range(per_stream))
results = [None] * streams

def run_stream(index):
    end = time.monotonic() + 40
    while True:
        try:
            stream = socket.create_connection(("127.0.0.1", port), timeout=2)
            break
        except OSError as error:
            if time.monotonic() >= end:
                results[index] = (None, f"CONNECT_FAILED error={error}", 0.0)
                return
            time.sleep(.5)
    stream.settimeout(120)
    received = bytearray()
    def reader():
        try:
            while len(received) < per_stream:
                part = stream.recv(65536)
                if not part:
                    break
                received.extend(part)
        except OSError:
            pass
    thread = threading.Thread(target=reader, daemon=True)
    thread.start()
    start = time.monotonic()
    sent = 0
    chunk = 16384
    stream_rate = rate / streams if rate else 0
    try:
        while sent < per_stream:
            stream.sendall(payload[sent:sent + chunk])
            sent += min(chunk, per_stream - sent)
            if stream_rate:
                ahead = sent / stream_rate - (time.monotonic() - start)
                if ahead > 0:
                    time.sleep(ahead)
    except OSError as error:
        results[index] = (None, f"SEND_FAILED sent={sent} error={error}", 0.0)
        return
    thread.join(timeout=120)
    elapsed = time.monotonic() - start
    if bytes(received) != payload:
        results[index] = (None, f"PAYLOAD_MISMATCH received={len(received)} expected={per_stream} secs={elapsed:.1f}", elapsed)
        return
    results[index] = (hashlib.sha256(bytes(received)).hexdigest(), None, elapsed)

if streams == 1:
    run_stream(0)
    if results[0][1]:
        print(results[0][1])
        raise SystemExit(1)
    print(f"DATA_PATH_OK bytes={per_stream} sha256={results[0][0]} secs={results[0][2]:.1f}")
    raise SystemExit(0)

workers = [threading.Thread(target=run_stream, args=(i,)) for i in range(streams)]
for worker in workers:
    worker.start()
for worker in workers:
    worker.join()
failed = [msg for _, msg, _ in results if msg]
if failed:
    for msg in failed:
        print(msg)
    raise SystemExit(1)
combined = hashlib.sha256(b"".join(bytes.fromhex(digest) for digest, _, _ in results)).hexdigest()
print(f"DATA_PATH_OK bytes={per_stream * streams} sha256={combined} secs={max(elapsed for _, _, elapsed in results):.1f}")
PY
# Resource sampler. It reads the tunnel unit's own process from /proc: CPU time from the kernel's
# tick counters, resident and peak resident memory from VmRSS/VmHWM, and the number of open socket
# descriptors. Nothing is estimated and nothing is attributed to a process that is not the unit's
# MainPID.
cat > "$LOCAL_TMP/resource.py" <<'PY'
import json, os, sys, time
pid, seconds = int(sys.argv[1]), float(sys.argv[2])
ticks = os.sysconf("SC_CLK_TCK")

def cpu_ticks():
    with open(f"/proc/{pid}/stat", encoding="utf-8") as handle:
        fields = handle.read().rsplit(")", 1)[1].split()
    return int(fields[11]), int(fields[12])  # utime, stime

def memory():
    rss = peak = 0
    with open(f"/proc/{pid}/status", encoding="utf-8") as handle:
        for line in handle:
            if line.startswith("VmRSS:"):
                rss = int(line.split()[1])
            elif line.startswith("VmHWM:"):
                peak = int(line.split()[1])
    return rss, peak

def sockets():
    count = 0
    try:
        names = os.listdir(f"/proc/{pid}/fd")
    except OSError:
        return 0
    for name in names:
        try:
            if os.readlink(f"/proc/{pid}/fd/{name}").startswith("socket:"):
                count += 1
        except OSError:
            continue
    return count

try:
    start_user, start_system = cpu_ticks()
    start = time.monotonic()
    peak_rss = peak_sockets = 0
    while time.monotonic() - start < seconds:
        rss, high = memory()
        peak_rss = max(peak_rss, rss, high)
        peak_sockets = max(peak_sockets, sockets())
        time.sleep(0.5)
    end_user, end_system = cpu_ticks()
    elapsed = time.monotonic() - start
    rss, high = memory()
    peak_rss = max(peak_rss, high)
    cpu = 100.0 * ((end_user - start_user) + (end_system - start_system)) / ticks / elapsed
except (OSError, ValueError, IndexError) as error:
    print(json.dumps({"error": str(error)}))
    raise SystemExit(0)
print(json.dumps({
    "cpu_pct": round(cpu, 2),
    "rss_kb": rss,
    "peak_rss_kb": peak_rss,
    "sockets": sockets(),
    "peak_sockets": peak_sockets,
    "seconds": round(elapsed, 2),
    "ticks_hz": ticks,
}))
PY
# Loopback relay between the Iran forwarder and the abroad server. SIGUSR1 closes every relayed
# connection (a clean TCP cut of the path); the relay keeps listening so the forwarder can redial.
cat > "$LOCAL_TMP/relay.py" <<'PY'
import signal, socket, sys, threading
listen_port, dest_host, dest_port = int(sys.argv[1]), sys.argv[2], int(sys.argv[3])
lock = threading.Lock()
active = set()
cuts = 0
def pump(a, b):
    try:
        while True:
            data = a.recv(65536)
            if not data:
                break
            b.sendall(data)
    except OSError:
        pass
    finally:
        for s in (a, b):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
def handle(inbound):
    try:
        outbound = socket.create_connection((dest_host, dest_port), timeout=10)
    except OSError:
        inbound.close()
        return
    with lock:
        active.add(inbound)
        active.add(outbound)
    t = threading.Thread(target=pump, args=(outbound, inbound), daemon=True)
    t.start()
    pump(inbound, outbound)
    t.join()
    with lock:
        active.discard(inbound)
        active.discard(outbound)
    inbound.close()
    outbound.close()
def cut(_signum, _frame):
    global cuts
    with lock:
        n = len(active) // 2
        for s in list(active):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
    cuts += 1
    print(f"RELAY_CUT number={cuts} connections={n}", flush=True)
signal.signal(signal.SIGUSR1, cut)
server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("127.0.0.1", listen_port))
server.listen(16)
print("RELAY_READY", flush=True)
while True:
    client, _ = server.accept()
    threading.Thread(target=handle, args=(client,), daemon=True).start()
PY

# Create a unique ephemeral /opt workspace and stage the candidate executable (root-owned, read-only to
# service users). No candidate script, installer or other PR-controlled file is executed.
for side in iran abroad; do
  [[ "$side" == iran ]] && PREPARED_IRAN=1 || PREPARED_ABROAD=1
  ssh_host "$side" "mkdir -m 0755 '$REMOTE_BASE' && test -d '$REMOTE_BASE' && test ! -L '$REMOTE_BASE' && test \$(stat -c '%U:%G:%a' '$REMOTE_BASE') = root:root:755"
  if [[ ! -e "$LOCAL_TMP/baft-tunnel" ]]; then install -m 0755 "$CANDIDATE_BINARY" "$LOCAL_TMP/baft-tunnel"; fi
  copy_to_host "$side" "$LOCAL_TMP/baft-tunnel" "$LOCAL_TMP/echo.py" "$LOCAL_TMP/payload.py" "$LOCAL_TMP/relay.py" "$LOCAL_TMP/resource.py"
  remote_binary_sha256="$(ssh_host "$side" "sha256sum '$REMOTE_BASE/baft-tunnel' | cut -d ' ' -f1")"
  [[ "$remote_binary_sha256" == "$CANDIDATE_BINARY_SHA256" ]] || {
    echo "remote candidate binary digest mismatch: host=$side expected=$CANDIDATE_BINARY_SHA256 actual=$remote_binary_sha256" >&2
    exit 1
  }
  echo "TH_REMOTE_BINARY_VERIFIED host=$side sha256=$remote_binary_sha256"
  ssh_host "$side" "set -eu
    chown root:root '$REMOTE_BASE/baft-tunnel'
    chmod 0755 '$REMOTE_BASE/baft-tunnel'
    chown root:root '$REMOTE_BASE/echo.py' '$REMOTE_BASE/payload.py' '$REMOTE_BASE/relay.py' '$REMOTE_BASE/resource.py'
    chmod 0644 '$REMOTE_BASE/echo.py' '$REMOTE_BASE/payload.py' '$REMOTE_BASE/relay.py' '$REMOTE_BASE/resource.py'
    install -d -o baft-tunnel -g baft-tunnel -m 0750 '$(side_dir "$side")'
    install -d -o baft-tunnel-agent -g baft-tunnel-agent -m 0700 '$(agent_state_dir "$side")'
    test \$(stat -c '%U:%G:%a' '$REMOTE_BASE/baft-tunnel') = root:root:755
    test \$(stat -c '%U:%G:%a' '$(side_dir "$side")') = baft-tunnel:baft-tunnel:750
  "
done
ssh_host abroad "install -d -o nobody -g nogroup -m 0700 '$ECHO_STATE' && install -m 0600 -o nobody -g nogroup /dev/null '$ECHO_STATE/stats.json'"

# tcp-tls Direct with a throwaway PKI generated on the runner (ephemeral 2-day CA; the CA key never
# leaves the runner and is never copied to a LAB host). Each host receives only its own key,
# certificate, the CA certificate and the CRL.
PKI="$LOCAL_TMP/pki"; mkdir -p "$PKI/newcerts"
( cd "$PKI"; : > index.txt; echo 1000 > serial; echo 1000 > crlnumber
  openssl req -x509 -newkey rsa:3072 -nodes -keyout ca.key -out ca.crt -days 2 -sha256 -subj '/CN=BAFT health lab ephemeral CA' \
    -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign,cRLSign' >/dev/null 2>&1
  cat > openssl.cnf <<CNF
[ ca ]
default_ca = CA_default
[ CA_default ]
database = $PKI/index.txt
new_certs_dir = $PKI/newcerts
certificate = $PKI/ca.crt
private_key = $PKI/ca.key
serial = $PKI/serial
crlnumber = $PKI/crlnumber
default_md = sha256
default_days = 2
default_crl_days = 2
policy = policy_any
copy_extensions = copy
[ policy_any ]
commonName = supplied
CNF
  for node in entry exit; do
    openssl req -new -newkey rsa:2048 -nodes -keyout $node.key -out $node.csr -subj "/CN=$node.thlab" >/dev/null 2>&1
    printf 'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth,clientAuth\nsubjectAltName=DNS:%s.thlab,URI:urn:baft-tunnel:node:%s\n' "$node" "$node" > $node.ext
    printf '[ %s_ext ]\n' "$node" >> openssl.cnf; cat $node.ext >> openssl.cnf
    openssl ca -batch -notext -config openssl.cnf -extensions ${node}_ext -in $node.csr -out $node.crt -days 2 >/dev/null 2>&1
  done
  openssl ca -gencrl -batch -config openssl.cnf -out ca.crl >/dev/null 2>&1 )
pin() { openssl x509 -in "$1" -outform DER | sha256sum | awk '{print $1}'; }
ENTRY_PIN="$(pin "$PKI/entry.crt")"; EXIT_PIN="$(pin "$PKI/exit.crt")"
[[ "$ENTRY_PIN" =~ ^[0-9a-f]{64}$ && "$EXIT_PIN" =~ ^[0-9a-f]{64}$ ]] || { echo 'could not compute certificate pins' >&2; exit 1; }

# Iran runs the forward node ("entry"), abroad runs the serve node ("exit").
python3 - "$LOCAL_TMP" "$INSTANCE" "$LOCAL_PORT" "$TUNNEL_PORT" "$ECHO_PORT" "$RELAY_PORT" "$RELAY_B_PORT" "$LAB_ABROAD_HOST" "$ENTRY_PIN" "$EXIT_PIN" "$(side_dir iran)" "$(side_dir abroad)" <<'PYCFG'
import json, sys
tmp, inst, local_port, tunnel_port, echo_port, relay_port, relay_b_port, abroad, entry_pin, exit_pin, idir, adir = sys.argv[1:]
common = {"tunnel_id": inst, "engine": "tcp-tls", "direction": "direct", "ca": "ca.crt", "crl": "ca.crl", "max_streams": 8}
fwd = dict(common, mode="forward", listen=f"127.0.0.1:{local_port}", remote=f"127.0.0.1:{relay_port}",
           server_name="exit.thlab", local_id="entry", peer_id="exit", peer_fingerprint=exit_pin,
           cert=f"{idir}/entry.crt", key=f"{idir}/entry.key")
srv = dict(common, mode="serve", listen=f"0.0.0.0:{tunnel_port}", target=f"127.0.0.1:{echo_port}",
           local_id="exit", peer_id="entry", peer_fingerprint=entry_pin,
           cert=f"{adir}/exit.crt", key=f"{adir}/exit.key")
fwd["ca"] = f"{idir}/ca.crt"; fwd["crl"] = f"{idir}/ca.crl"
srv["ca"] = f"{adir}/ca.crt"; srv["crl"] = f"{adir}/ca.crl"
json.dump(fwd, open(f"{tmp}/forward.json", "w")); json.dump(srv, open(f"{tmp}/serve.json", "w"))
PYCFG
for side in iran abroad; do
  if [[ "$side" == iran ]]; then node=entry; cfg=forward.json; else node=exit; cfg=serve.json; fi
  copy_to_host "$side" "$PKI/$node.crt" "$PKI/$node.key" "$PKI/ca.crt" "$PKI/ca.crl" "$LOCAL_TMP/$cfg"
  ssh_host "$side" "set -eu
    d='$(side_dir "$side")'
    install -m 0644 -o root -g baft-tunnel '$REMOTE_BASE/$node.crt' \"\$d/$node.crt\"
    install -m 0640 -o root -g baft-tunnel '$REMOTE_BASE/$node.key' \"\$d/$node.key\"
    install -m 0644 -o root -g baft-tunnel '$REMOTE_BASE/ca.crt' \"\$d/ca.crt\"
    install -m 0644 -o root -g baft-tunnel '$REMOTE_BASE/ca.crl' \"\$d/ca.crl\"
    install -m 0640 -o root -g baft-tunnel '$REMOTE_BASE/$cfg' \"\$d/$INSTANCE.json\"
    rm -f '$REMOTE_BASE/$node.key' '$REMOTE_BASE/$cfg'
    chown root:baft-tunnel \"\$d\" && chmod 0750 \"\$d\"
  "
done

# The echo destination is a nobody-owned fixture. The data plane and agent run as distinct,
# pre-existing service accounts; systemd creates the exact 0750 per-instance runtime directory.
echo "TH_LAB_START_ECHO_FIXTURE host=abroad unit=$ECHO_UNIT state=$ECHO_STATE"
ssh_host abroad "systemd-run --quiet --collect --unit='$ECHO_UNIT' --property=User=nobody --property=Group=nogroup --property=UMask=0077 --property=NoNewPrivileges=yes --property=PrivateTmp=yes --property=PrivateDevices=yes --property=ProtectSystem=strict --property=ProtectHome=yes --property=ProtectKernelTunables=yes --property=ProtectKernelModules=yes --property=ProtectKernelLogs=yes --property=ProtectControlGroups=yes --property=ProtectClock=yes --property=ProtectHostname=yes --property=RestrictSUIDSGID=yes --property=RestrictNamespaces=yes --property=RestrictRealtime=yes --property=LockPersonality=yes --property=MemoryDenyWriteExecute=yes --property='SystemCallFilter=@system-service' --property=SystemCallArchitectures=native --property=CapabilityBoundingSet= --property=AmbientCapabilities= --property=RuntimeMaxSec=2400 --property=TimeoutStopSec=3 --property=MemoryMax=96M --property=TasksMax=32 --property=LimitNOFILE=128 --property=IPAddressDeny=any --property='IPAddressAllow=127.0.0.0/8 ::1/128' --property='RestrictAddressFamilies=AF_INET' --property='ReadWritePaths=$ECHO_STATE' -- /usr/bin/python3 '$REMOTE_BASE/echo.py' '$ECHO_STATE/stats.json' '$ECHO_PORT'"
echo "TH_LAB_START_TUNNEL host=abroad unit=$ABROAD_TUNNEL_UNIT"
log_unit_state abroad "$ABROAD_TUNNEL_UNIT"
ssh_host abroad "systemd-run --quiet --collect --unit='$ABROAD_TUNNEL_UNIT' --property=User=baft-tunnel --property=Group=baft-tunnel --property=UMask=0077 --property=WorkingDirectory='$(side_dir abroad)' --property='RuntimeDirectory=baft-tunnel/$INSTANCE' --property=RuntimeDirectoryMode=0750 --property='Environment=BAFT_TUNNEL_CONTROL_SOCKET=/run/baft-tunnel/$INSTANCE/control.sock' --property=NoNewPrivileges=yes --property=PrivateTmp=yes --property=PrivateDevices=yes --property=ProtectSystem=strict --property=ProtectHome=yes --property=ProtectKernelTunables=yes --property=ProtectKernelModules=yes --property=ProtectKernelLogs=yes --property=ProtectControlGroups=yes --property=ProtectClock=yes --property=ProtectHostname=yes --property=RestrictSUIDSGID=yes --property=RestrictNamespaces=yes --property=RestrictRealtime=yes --property=LockPersonality=yes --property=MemoryDenyWriteExecute=yes --property='SystemCallFilter=@system-service' --property=SystemCallArchitectures=native --property=CapabilityBoundingSet= --property=AmbientCapabilities= --property=RuntimeMaxSec=2400 --property=TimeoutStopSec=10 --property=MemoryMax=512M --property=TasksMax=256 --property=LimitNOFILE=4096 --property=ProtectProc=invisible --property=ProcSubset=pid --property='InaccessiblePaths=-/etc/baft-tunnel -/var/lib/baft-tunnel -/var/lib/baft-tunnel-agent -/run/baft-tunnel/control' --property=IPAddressDeny=any --property='IPAddressAllow=127.0.0.0/8 ::1/128 $IRAN_CIDR' --property='RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX' -- '$REMOTE_BIN' apply --config '$(side_dir abroad)/$INSTANCE.json' --confirm"
echo "TH_LAB_START_RELAY host=iran unit=$RELAY_UNIT"
ssh_host iran "systemd-run --quiet --collect --unit='$RELAY_UNIT' --property=User=nobody --property=Group=nogroup --property=UMask=0077 --property=NoNewPrivileges=yes --property=PrivateTmp=yes --property=PrivateDevices=yes --property=ProtectSystem=strict --property=ProtectHome=yes --property=ProtectKernelTunables=yes --property=ProtectKernelModules=yes --property=ProtectControlGroups=yes --property=RestrictSUIDSGID=yes --property=LockPersonality=yes --property=MemoryDenyWriteExecute=yes --property='SystemCallFilter=@system-service' --property=CapabilityBoundingSet= --property=AmbientCapabilities= --property=RuntimeMaxSec=2400 --property=TimeoutStopSec=3 --property=MemoryMax=96M --property=TasksMax=128 --property=LimitNOFILE=512 --property=IPAddressDeny=any --property='IPAddressAllow=127.0.0.0/8 $ABROAD_CIDR' --property='RestrictAddressFamilies=AF_INET' -- /usr/bin/python3 '$REMOTE_BASE/relay.py' '$RELAY_PORT' '$LAB_ABROAD_HOST' '$TUNNEL_PORT'"
echo "TH_LAB_START_TUNNEL host=iran unit=$IRAN_TUNNEL_UNIT"
start_iran_tunnel() {
  log_unit_state iran "$IRAN_TUNNEL_UNIT"
  ssh_host iran "systemd-run --quiet --collect --unit='$IRAN_TUNNEL_UNIT' --property=User=baft-tunnel --property=Group=baft-tunnel --property=UMask=0077 --property=WorkingDirectory='$(side_dir iran)' --property='RuntimeDirectory=baft-tunnel/$INSTANCE' --property=RuntimeDirectoryMode=0750 --property='Environment=BAFT_TUNNEL_CONTROL_SOCKET=/run/baft-tunnel/$INSTANCE/control.sock' --property=NoNewPrivileges=yes --property=PrivateTmp=yes --property=PrivateDevices=yes --property=ProtectSystem=strict --property=ProtectHome=yes --property=ProtectKernelTunables=yes --property=ProtectKernelModules=yes --property=ProtectKernelLogs=yes --property=ProtectControlGroups=yes --property=ProtectClock=yes --property=ProtectHostname=yes --property=RestrictSUIDSGID=yes --property=RestrictNamespaces=yes --property=RestrictRealtime=yes --property=LockPersonality=yes --property=MemoryDenyWriteExecute=yes --property='SystemCallFilter=@system-service' --property=SystemCallArchitectures=native --property=CapabilityBoundingSet= --property=AmbientCapabilities= --property=RuntimeMaxSec=2400 --property=TimeoutStopSec=10 --property=MemoryMax=512M --property=TasksMax=256 --property=LimitNOFILE=4096 --property=ProtectProc=invisible --property=ProcSubset=pid --property='InaccessiblePaths=-/etc/baft-tunnel -/var/lib/baft-tunnel -/var/lib/baft-tunnel-agent -/run/baft-tunnel/control' --property=IPAddressDeny=any --property='IPAddressAllow=127.0.0.0/8 ::1/128 $ABROAD_CIDR' --property='RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX' -- '$REMOTE_BIN' apply --config '$(side_dir iran)/$INSTANCE.json' --confirm"
}
start_iran_tunnel

wait_listener() {
  local side="$1" port="$2" attempt
  for attempt in {1..30}; do
    if ssh_host "$side" "ss -lntH 'sport = :$port' | grep -q LISTEN"; then return 0; fi
    sleep 1
  done
  echo "listener did not become ready: side=$side port=$port" >&2
  return 1
}
wait_listener abroad "$ECHO_PORT"
wait_listener abroad "$TUNNEL_PORT"
wait_listener iran "$LOCAL_PORT"
wait_control_socket() {
  local side="$1" attempt
  for attempt in {1..30}; do
    if ssh_host "$side" "test -S '/run/baft-tunnel/$INSTANCE/control.sock' && test \$(stat -c '%U:%G:%a' '/run/baft-tunnel/$INSTANCE/control.sock') = baft-tunnel:baft-tunnel:660"; then
      echo "CONTROL_SOCKET_READY host=$side owner=baft-tunnel:baft-tunnel mode=0660"
      return 0
    fi
    sleep 1
  done
  echo "B2 control socket missing or unsafe: host=$side" >&2
  return 1
}
wait_control_socket iran
wait_control_socket abroad
verify_unit_network_policy() {
  local side="$1" unit="$2" expected_allow="$3" properties
  properties="$(ssh_host "$side" "systemctl show '$unit' -p ActiveState -p IPAddressDeny -p IPAddressAllow --no-pager")"
  printf '%s\n' "$properties" | grep -Eq '^ActiveState=active$' || { echo "LAB unit is not active: $side/$unit" >&2; return 1; }
  printf '%s\n' "$properties" | python3 -c 'import sys; lines=dict(line.split("=",1) for line in sys.stdin.read().splitlines() if "=" in line); denied=set(lines.get("IPAddressDeny","").split()); assert denied in ({"any"},{"0.0.0.0/0","::/0"}), lines' || { echo "LAB unit has no full IPv4+IPv6 IPAddressDeny policy: $side/$unit" >&2; return 1; }
  printf '%s\n' "$properties" | python3 -c 'import sys; lines=dict(line.split("=",1) for line in sys.stdin.read().splitlines() if "=" in line); allow=set(lines.get("IPAddressAllow","").split()); expected={"127.0.0.0/8","::1/128",sys.argv[1]}; assert expected <= allow, {"expected": sorted(expected), "actual": sorted(allow)}' "$expected_allow"
  echo "NETWORK_EGRESS_POLICY_READY host=$side unit=$unit allow=localhost,$expected_allow"
}
verify_unit_network_policy iran "$(tunnel_unit_for iran)" "$ABROAD_CIDR"
verify_unit_network_policy abroad "$(tunnel_unit_for abroad)" "$IRAN_CIDR"


PAYLOAD=1048576
read_health() {  # side -> prints health.json
  ssh_host "$1" "cat '/run/baft-tunnel/$INSTANCE/health.json'"
}
check_health() {  # side label -> asserts a real, fresh health document
  local side="$1" label="$2" pid doc
  pid="$(ssh_host "$side" "systemctl show -p MainPID --value '$(tunnel_unit_for "$side")'")"
  doc="$(read_health "$side")"
  printf '%s\n' "$doc" | python3 -c '
import json, sys, time
doc = json.load(sys.stdin)
side, label, pid = sys.argv[1], sys.argv[2], int(sys.argv[3])
assert doc.get("health_version") == 1, "health_version"
assert doc.get("pid") == pid, "pid does not match the tunnel unit"
assert abs(time.time() - doc.get("sampled_unix", 0)) < 30, "stale sample"
rtt = doc.get("rtt_ms")
assert isinstance(rtt, (int, float)) and 0 < rtt < 5000, f"rtt_ms not a real sample: {rtt!r}"
print("TH_HEALTH side=%s label=%s state=%s rtt_ms=%s jitter_ms=%s probe_loss=%s throttled_rate_bps=%s reasons=%s" % (
    side, label, doc.get("state"), rtt, doc.get("jitter_ms"), doc.get("probe_loss"), doc.get("throttled_rate_bps"), json.dumps(doc.get("reasons"))))
print("TH_STATE side=%s label=%s %s" % (side, label, doc.get("state")))
' "$side" "$label" "$pid"
}

# Resource measurement, taken from the unit's own process: once while the carrier is idle and
# once while the paced load runs. A sample that cannot read the process is a failed measurement,
# not a zero, so the verdict below refuses to pass on a missing number.
RESOURCE_DIR="$LOCAL_TMP/resources"
mkdir -p "$RESOURCE_DIR"
measure_resources() {  # side label seconds -> writes TH_RESOURCES and $RESOURCE_DIR/<side>-<label>.json
  local side="$1" label="$2" seconds="$3" unit sample
  unit="$(tunnel_unit_for "$side")"
  sample="$(ssh_host "$side" "pid=\$(systemctl show -p MainPID --value '$unit'); if [ -z \"\$pid\" ] || [ \"\$pid\" = 0 ]; then echo '{\"error\":\"no_pid\"}'; exit 0; fi; timeout $((seconds + 25)) /usr/bin/python3 '$REMOTE_BASE/resource.py' \"\$pid\" $seconds" 2>&1)" \
    || sample='{"error":"probe_failed"}'
  printf '%s\n' "$sample" > "$RESOURCE_DIR/$side-$label.json"
  echo "TH_RESOURCES side=$side label=$label $sample"
}
measure_resources iran idle 10
measure_resources abroad idle 10

# 1. The data path must work first. Each failed attempt keeps its payload output, so a timeout,
# truncated echo or refused forwarder is distinguishable instead of collapsing into one message.
ok=0
last_payload_output=''
for attempt in {1..15}; do
  if attempt_output="$(ssh_host iran "timeout 40 python3 '$REMOTE_BASE/payload.py' $PAYLOAD '$LOCAL_PORT' 0" 2>&1)" \
    && printf '%s\n' "$attempt_output" | grep -Eq "^DATA_PATH_OK bytes=$PAYLOAD sha256=[0-9a-f]{64} "; then
    ok=1
    break
  fi
  last_payload_output="$attempt_output"
  echo "TH_DATA_PATH_ATTEMPT attempt=$attempt ready=0 output=$(printf '%s' "$attempt_output" | tr '\n' ';' | cut -c1-200)"
  sleep 2
done
if (( ! ok )); then
  echo "TH_DATA_PATH_LAST output=${last_payload_output:-none}" >&2
  echo "TH_ECHO_STATS $(ssh_host abroad "cat '$ECHO_STATE/stats.json'" 2>/dev/null || printf '%s' unavailable)" >&2
  echo 'data path never came up' >&2
  exit 1
fi

# 2. Paced traffic (1 MiB/s for 30 s) so the 5 s kernel TCP_INFO sampler sees busy intervals; read health under load.
ssh_host iran "timeout 120 python3 '$REMOTE_BASE/payload.py' 31457280 '$LOCAL_PORT' 1048576" >"$LOCAL_TMP/load.out" 2>&1 &
LOAD_JOB=$!
measure_resources iran under_load 20 > "$LOCAL_TMP/res-iran-load.out" 2>&1 &
RES_IRAN_JOB=$!
measure_resources abroad under_load 20 > "$LOCAL_TMP/res-abroad-load.out" 2>&1 &
RES_ABROAD_JOB=$!
sleep 22
check_health iran under_load | tee "$LOCAL_TMP/h-iran.out"
check_health abroad under_load | tee "$LOCAL_TMP/h-abroad.out"
wait "$LOAD_JOB" || true
wait "$RES_IRAN_JOB" || true
wait "$RES_ABROAD_JOB" || true
cat "$LOCAL_TMP/res-iran-load.out" "$LOCAL_TMP/res-abroad-load.out" || true
cat "$LOCAL_TMP/load.out" || true
LOAD_STATE_IRAN="$(awk '/^TH_STATE/{print $4}' "$LOCAL_TMP/h-iran.out")"
LOAD_STATE_ABROAD="$(awk '/^TH_STATE/{print $4}' "$LOCAL_TMP/h-abroad.out")"
for st in "$LOAD_STATE_IRAN" "$LOAD_STATE_ABROAD"; do
  [[ "$st" == healthy || "$st" == authenticated || "$st" == degraded ]] || { echo "unexpected health state under load: $st" >&2; exit 1; }
done

# 3. Heavy-loss arm: put packet loss on the Iran loopback (forwarder <-> relay) so the carrier
# socket's probe window fills with retransmitting intervals. ADR-0041 says heavy loss outranks a
# stale RTT sample: the link must be reported unavailable with a probe-loss reason, not healthy
# or "quality unknown".
#
# Two details decide whether this arm can reach that verdict at all:
#  - The verdict needs ten 5 s probe intervals, so the carrier must stay authenticated for ~50 s.
#    Dropping 60% while the carrier is idle kills the Yamux session on RTO at ~43 s, and the unit
#    then truthfully reports "link is down" (the negative control below), never the probe-loss
#    branch. A sustained flow plus a loss level TCP can recover from keeps the session up.
#  - probe_loss is the share of sampling intervals that saw retransmissions, so an idle carrier
#    records few intervals at all. The flow below puts segments in every interval.
#  - The share also grows one interval per 5 s, because each new sampling interval either does or
#    does not count. The carrier lives roughly 40-60 s at 30% loss, so the ramp and the lifetime
#    race each other. 20% loss keeps every lossy interval counting while leaving the carrier more
#    life than the 30% runs that died near 40 s, and the window is polled every 2 s so the reads
#    land inside the few seconds where the share is at or above 50% and the carrier is still up.
# The classification threshold is untouched: the unit must still report unavailable for probe
# loss at or above 50% of sampling intervals.
echo "TH_LOSS_ARM_START"
# Eight parallel streams: with one socket most intervals sit in RTO backoff with nothing in
# flight, so they never count as retransmitting intervals and the share stalls near 40%.
ssh_host iran "timeout 240 python3 '$REMOTE_BASE/payload.py' 134217728 '$LOCAL_PORT' 2097152 8" >"$LOCAL_TMP/loss-load.out" 2>&1 &
LOSS_LOAD_JOB=$!
sleep 2
ssh_host iran "tc qdisc replace dev lo root netem loss 20% delay 20ms"
# The probe-loss verdict is transient: once the window saturates the carrier gives up on RTO and
# the unit truthfully switches to "link is down", which drops the probe-loss reason. Sample the
# window while it is open and require that at least one sample carried the verdict, instead of
# depending on where the final read happens to land.
# Poll every 2 s: the share crosses 50% within a few seconds of the carrier's own RTO death, and a
# 15 s cadence can miss the only reads where the verdict is visible. Stop as soon as it is seen.
LOSS_PROBE_OK=0
for tick in $(seq 1 60); do
  sleep 2
  offset=$((tick * 2))
  loss_doc="$(ssh_host iran "cat /run/baft-tunnel/$INSTANCE/health.json")"
  if (( tick % 5 == 0 )); then
    echo "TH_LOSS_PROGRESS offset=${offset}s doc=$(printf '%s' "$loss_doc" | tr '\n' ' ' | cut -c1-320)"
  fi
  if printf '%s' "$loss_doc" | python3 -c 'import json,sys; d=json.load(sys.stdin); sys.exit(0 if d.get("state") == "unavailable" and any("probe loss" in r for r in d.get("reasons") or []) else 1)'; then
    LOSS_PROBE_OK=1
    echo "TH_LOSS_VERDICT offset=${offset}s state=unavailable reason=probe-loss"
    break
  fi
done
LOSS_HEALTH="$(ssh_host iran "cat /run/baft-tunnel/$INSTANCE/health.json")"
printf '%s\n' "$LOSS_HEALTH" | tee "$LOCAL_TMP/h-iran-loss.out"
LOSS_STATE_IRAN="$(printf '%s\n' "$LOSS_HEALTH" | python3 -c 'import json,sys; print(json.load(sys.stdin)["state"])')"
LOSS_PROBE="$(printf '%s\n' "$LOSS_HEALTH" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("probe_loss"))')"
LOSS_REASONS="$(printf '%s\n' "$LOSS_HEALTH" | python3 -c 'import json,sys; print(json.dumps(json.load(sys.stdin).get("reasons")))')"
echo "TH_LOSS_ARM state=$LOSS_STATE_IRAN probe_loss=$LOSS_PROBE reasons=$LOSS_REASONS observed_probe_verdict=$LOSS_PROBE_OK"
# The expectation of this arm IS the unit's own verdict: heavy loss must read "unavailable" with a
# probe-loss reason. Printing only that state in the summary made a passing arm look like an arm that
# never measured anything, so the arm now states its own PASS/FAIL token next to the state it saw.
[[ "$LOSS_STATE_IRAN" == "unavailable" ]] || { echo "TH_LOSS_ARM_VERDICT=FAIL reason=state-$LOSS_STATE_IRAN expected=unavailable" >&2; echo "heavy loss did not report unavailable: $LOSS_STATE_IRAN" >&2; exit 1; }
(( LOSS_PROBE_OK )) || { echo 'TH_LOSS_ARM_VERDICT=FAIL reason=no-probe-loss-verdict expected=unavailable-with-probe-loss-reason' >&2; echo 'heavy loss never reported unavailable for probe loss' >&2; exit 1; }
LOSS_VERDICT=PASS
echo "TH_LOSS_ARM_VERDICT=PASS expected=unavailable observed_state=$LOSS_STATE_IRAN probe_loss=$LOSS_PROBE"
ssh_host iran "tc qdisc del dev lo root" || true
wait "$LOSS_LOAD_JOB" || true
cat "$LOCAL_TMP/loss-load.out" || true
sleep 30
# 4. Negative control: stop the carrier relay; the forwarder must leave healthy/authenticated.
echo "TH_FAILURE_INJECTED unit=$RELAY_UNIT"
ssh_host iran "systemctl stop '$RELAY_UNIT'"
LEFT=0
CUT_ATTEMPTS=0
CUT_STATE=none
for attempt in {1..12}; do
  sleep 5
  state="$(read_health iran | python3 -c 'import json,sys; print(json.load(sys.stdin)["state"])')"
  echo "TH_AFTER_CUT attempt=$attempt state=$state"
  CUT_ATTEMPTS=$attempt
  CUT_STATE=$state
  if [[ "$state" != healthy && "$state" != authenticated ]]; then LEFT=1; break; fi
done
# Same rule as the heavy-loss arm: the negative control must say PASS or FAIL itself, because the state
# it wants (anything but healthy/authenticated) looks like "no result" when it is printed alone.
(( LEFT )) || { echo "TH_CUT_ARM_VERDICT=FAIL reason=state-$CUT_STATE after_attempts=$CUT_ATTEMPTS expected=not-healthy-or-authenticated" >&2; echo 'health still reports healthy/authenticated with the carrier cut' >&2; exit 1; }
CUT_VERDICT=PASS
echo "TH_CUT_ARM_VERDICT=PASS expected=not-healthy-or-authenticated observed_state=$CUT_STATE after_attempts=$CUT_ATTEMPTS"
for side in iran abroad; do
  ssh_host "$side" "systemctl is-active --quiet '$(tunnel_unit_for "$side")'"
done
# 5. The resource samples must all be real readings of the unit's own process.
python3 - "$RESOURCE_DIR" <<'PYRES'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
wanted = ["iran-idle", "abroad-idle", "iran-under_load", "abroad-under_load"]
rows, failed = [], []
for name in wanted:
    path = root / f"{name}.json"
    if not path.is_file():
        failed.append(f"{name}:missing")
        continue
    doc = json.loads(path.read_text(encoding="utf-8"))
    if "error" in doc:
        failed.append(f"{name}:{doc['error']}")
        continue
    cpu, rss, peak = doc.get("cpu_pct"), doc.get("rss_kb"), doc.get("peak_rss_kb")
    if not isinstance(cpu, (int, float)) or cpu < 0:
        failed.append(f"{name}:cpu")
        continue
    if not isinstance(rss, int) or rss <= 0 or not isinstance(peak, int) or peak < rss:
        failed.append(f"{name}:memory")
        continue
    rows.append((name, cpu, rss, peak, doc.get("peak_sockets"), doc.get("seconds")))
for name, cpu, rss, peak, sockets, seconds in rows:
    print("TH_RESOURCE_ROW sample=%s cpu_pct=%s rss_kb=%s peak_rss_kb=%s peak_sockets=%s window_s=%s" % (
        name, cpu, rss, peak, sockets, seconds))
if failed:
    print("TH_RESOURCES_VERDICT=fail failed=%s" % ",".join(failed))
    raise SystemExit(1)
print("TH_RESOURCES_VERDICT=pass samples=%d" % len(rows))
PYRES
echo "TH_ACCEPTANCE=PASS rtt_sampled=1 pid_matches=1 under_load_iran=$LOAD_STATE_IRAN under_load_abroad=$LOAD_STATE_ABROAD heavy_loss=$LOSS_VERDICT heavy_loss_state=$LOSS_STATE_IRAN after_cut=$CUT_VERDICT after_cut_state=$CUT_STATE resources=pass"
echo "TH_LAB_SUMMARY candidate_sha=$CANDIDATE_SHA binary_sha256=$CANDIDATE_BINARY_SHA256 under_load_iran=$LOAD_STATE_IRAN under_load_abroad=$LOAD_STATE_ABROAD heavy_loss=$LOSS_VERDICT heavy_loss_state=$LOSS_STATE_IRAN after_cut=$CUT_VERDICT after_cut_state=$CUT_STATE"
