#!/usr/bin/env bash
# Unprivileged upgrade / rollback lifecycle drill on a staged root (install.sh --destdir).
#
# Usage: test-upgrade-identity-cycle.sh CURRENT_BIN [PREVIOUS_BIN [PREVIOUS_SCRIPTS_DIR]]
#
#   CURRENT_BIN            this tree's release binary (the node after the upgrade)
#   PREVIOUS_BIN           optional: the previous shipped release (v0.3.0 in CI)
#   PREVIOUS_SCRIPTS_DIR   optional: that release's scripts/ directory, so the "previous layout"
#                          is written by the previous installer rather than by this one
#
# No root, no systemd, no privileged network change: both nodes live under one temporary
# --destdir tree, the service is the same `baft-tunnel apply --config ... --confirm` command
# the unit runs, and the node key reaches the process exactly as systemd delivers it
# (CREDENTIALS_DIRECTORY). Everything is loopback.
#
# What it proves, on the real binary:
#   1. an N-1 node layout upgrades to the current layout and still serves a byte-exact round
#      trip with its original node key, certificate, CA, CRL and config (identity and trust
#      kept, no re-enrollment);
#   2. rollback.sh puts the previous binary back and the node still serves the same round trip;
#   3. three upgrade/rollback cycles leave config, PKI, key and state digests unchanged and
#      still carry every byte exactly once;
#   4. an upgrade killed with SIGKILL at several points never leaves a partial or missing
#      binary, never touches config/PKI/key, and the documented recovery (rerun update.sh)
#      converges to a node that serves the same round trip.
set -Eeuo pipefail
umask 022

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
CURRENT_BIN="${1:-$ROOT/target/release/baft-tunnel}"
PREVIOUS_BIN="${2:-}"
PREVIOUS_SCRIPTS="${3:-}"
die() { echo "upgrade-identity-cycle: $*" >&2; exit 1; }

[[ -x "$CURRENT_BIN" ]] || die "missing executable: $CURRENT_BIN"
[[ -z "$PREVIOUS_BIN" || -x "$PREVIOUS_BIN" ]] || die "missing executable: $PREVIOUS_BIN"
[[ -z "$PREVIOUS_SCRIPTS" || -x "$PREVIOUS_SCRIPTS/install.sh" ]] || die "missing installer: $PREVIOUS_SCRIPTS/install.sh"
for command in python3 openssl sha256sum timeout; do
  command -v "$command" >/dev/null 2>&1 || die "missing command: $command"
done

TMP="$(mktemp -d "${TMPDIR:-/tmp}/baft-upgrade-cycle.XXXXXX")"
chmod 755 "$TMP"
SERVER_ROOT="$TMP/server"
CLIENT_ROOT="$TMP/client"
ECHO_PID=""
declare -a TUNNEL_PIDS=()
cleanup() {
  local status=$? pid
  trap - EXIT
  stop_tunnels
  [[ -z "$ECHO_PID" ]] || kill "$ECHO_PID" 2>/dev/null || true
  [[ -z "$ECHO_PID" ]] || wait "$ECHO_PID" 2>/dev/null || true
  for pid in "${TUNNEL_PIDS[@]:-}"; do [[ -n "$pid" ]] && wait "$pid" 2>/dev/null || true; done
  # A failing run keeps its node roots and process logs for investigation; a passing one
  # cleans up. KEEP_TMP=1 keeps them either way.
  if [[ "$status" != 0 || "${KEEP_TMP:-0}" == "1" ]]; then echo "kept: $TMP" >&2; else rm -rf "$TMP"; fi
  exit "$status"
}
trap cleanup EXIT

# ---------------------------------------------------------------- loopback helpers
free_port() {
  python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
}
SERVER_PORT="$(free_port)"
CLIENT_PORT="$(free_port)"
ECHO_PORT="$(free_port)"

cat > "$TMP/echo.py" <<'PY'
import socket, sys, threading
listener = socket.socket()
listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
listener.bind(("127.0.0.1", int(sys.argv[1])))
listener.listen(16)
def serve(conn):
    with conn:
        data = b""
        while True:
            chunk = conn.recv(65536)
            if not chunk:
                break
            data += chunk
        conn.sendall(data)
while True:
    conn, _ = listener.accept()
    threading.Thread(target=serve, args=(conn,), daemon=True).start()
PY
python3 "$TMP/echo.py" "$ECHO_PORT" >"$TMP/echo.log" 2>&1 &
ECHO_PID=$!

make_payload() { # make_payload FILE MARKER: a payload whose duplicate or drop changes length and digest
  python3 - "$1" "$2" <<'PY'
import hashlib, sys
path, marker = sys.argv[1], sys.argv[2]
data = b""
index = 0
while len(data) < 128 * 1024:
    data += hashlib.sha256(f"{marker}-{index}".encode()).digest() * 8
    index += 1
open(path, "wb").write(data)
PY
}

roundtrip() { # roundtrip LABEL: byte-exact application round trip through the tunnel
  local label=$1 payload="$TMP/payload-$1"
  make_payload "$payload" "$label"
  python3 - "$CLIENT_PORT" "$payload" "$label" <<'PY'
import socket, sys, time
port, path, label = int(sys.argv[1]), sys.argv[2], sys.argv[3]
payload = open(path, "rb").read()
last = "no attempt made"
for _ in range(40):
    try:
        sock = socket.create_connection(("127.0.0.1", port), timeout=10)
        sock.settimeout(20)
        sock.sendall(payload)
        sock.shutdown(socket.SHUT_WR)
        received = b""
        while True:
            chunk = sock.recv(65536)
            if not chunk:
                break
            received += chunk
        sock.close()
        if received == payload:
            print(f"   round trip exact: {label} ({len(payload)} bytes)")
            sys.exit(0)
        last = f"payload mismatch: sent {len(payload)} got {len(received)}"
    except OSError as error:
        last = f"roundtrip error: {error}"
    time.sleep(0.25)
print(f"{label}: {last}", file=sys.stderr)
sys.exit(1)
PY
}

wait_listen() { # wait_listen PORT LOG
  local port=$1 log=$2 attempt
  for attempt in $(seq 1 60); do
    if python3 -c "import socket; socket.create_connection(('127.0.0.1',$port),1).close()" 2>/dev/null; then
      return 0
    fi
    sleep 0.25
  done
  echo "--- $log" >&2
  cat "$log" >&2 || true
  return 1
}

pki_fingerprint() { openssl x509 -in "$1" -outform DER | sha256sum | awk '{print $1}'; }
binary_sha() { sha256sum "$1" | awk '{print $1}'; }

# ---------------------------------------------------------------- disposable PKI
CA="$TMP/ca"
NODE_PKI="$TMP/node"
mkdir -p "$CA/newcerts" "$NODE_PKI"
chmod 755 "$CA" "$CA/newcerts" "$NODE_PKI"
: > "$CA/index.txt"
printf '1000\n' > "$CA/serial"
printf '1000\n' > "$CA/crlnumber"
openssl req -x509 -newkey rsa:3072 -nodes -keyout "$CA/ca.key" -out "$CA/ca.crt" \
  -days 30 -sha256 -subj "/CN=BAFT-TUNNEL upgrade cycle CA" \
  -addext "basicConstraints=critical,CA:TRUE,pathlen:0" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" >/dev/null 2>&1
cat > "$CA/openssl.cnf" <<EOF_CA
[ ca ]
default_ca = CA_default
[ CA_default ]
database = "$CA/index.txt"
new_certs_dir = "$CA/newcerts"
certificate = "$CA/ca.crt"
private_key = "$CA/ca.key"
serial = "$CA/serial"
crlnumber = "$CA/crlnumber"
default_md = sha256
default_days = 30
default_crl_days = 2
policy = policy_node
unique_subject = no
copy_extensions = none
crl_extensions = crl_ext
[ policy_node ]
commonName = supplied
[ crl_ext ]
authorityKeyIdentifier = keyid:always
EOF_CA
issue_node() { # issue_node NAME [DNS]
  local name=$1 dns=${2:-} san
  openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$NODE_PKI/$name.key"
  chmod 600 "$NODE_PKI/$name.key"
  openssl req -new -key "$NODE_PKI/$name.key" -out "$NODE_PKI/$name.csr" -subj "/CN=$name" >/dev/null 2>&1
  san="URI:urn:baft-tunnel:node:$name"
  [[ -z "$dns" ]] || san="$san,DNS:$dns"
  cat > "$TMP/ext-$name.cnf" <<EOF_EXT
[node_ext]
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=serverAuth,clientAuth
subjectAltName=$san
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid,issuer
EOF_EXT
  openssl ca -batch -notext -config "$CA/openssl.cnf" -extfile "$TMP/ext-$name.cnf" \
    -extensions node_ext -days 30 -in "$NODE_PKI/$name.csr" -out "$NODE_PKI/$name.crt" >/dev/null 2>&1
  chmod 644 "$NODE_PKI/$name.crt"
  rm -f "$NODE_PKI/$name.csr"
}
issue_node abroad tunnel.example.test
issue_node iran
openssl ca -gencrl -batch -config "$CA/openssl.cnf" -out "$CA/ca.crl" >/dev/null 2>&1
chmod 644 "$CA/ca.crt" "$CA/ca.crl"

peer_fingerprint() { pki_fingerprint "$1"; }

# ---------------------------------------------------------------- node layout + service
install_node() { # install_node ROOT INSTANCE INSTALLER BIN PEER_CERT
  local root=$1 instance=$2 installer=$3 binary=$4 peer_cert=$5
  local peer_pin
  peer_pin="$(pki_fingerprint "$peer_cert")"
  "$installer/install.sh" --binary "$binary" --destdir "$root" >"$TMP/install-$instance.log"
  "$installer/install.sh" --instance "$instance" --node-key "$NODE_PKI/$instance.key" \
    --destdir "$root" --systemd-version 249 >"$TMP/install-cred-$instance.log"
  install -d -m 0750 "$root/etc/baft-tunnel/pki/$instance"
  install -m 0644 "$CA/ca.crt" "$root/etc/baft-tunnel/pki/$instance/ca.crt"
  install -m 0644 "$CA/ca.crl" "$root/etc/baft-tunnel/pki/$instance/ca.crl"
  install -m 0644 "$NODE_PKI/$instance.crt" "$root/etc/baft-tunnel/pki/$instance/node.crt"
  python3 - "$root" "$instance" "$peer_pin" "$SERVER_PORT" "$CLIENT_PORT" "$ECHO_PORT" <<'PY'
import json, pathlib, sys
root, instance, peer_pin, server_port, client_port, echo_port = sys.argv[1:7]
pki = pathlib.Path(root) / "etc/baft-tunnel/pki" / instance
common = {
    "local_id": instance,
    "peer_id": "iran" if instance == "abroad" else "abroad",
    "tunnel_id": "upgrade-cycle",
    "direction": "direct",
    "peer_fingerprint": peer_pin,
    "ca": str(pki / "ca.crt"),
    "crl": str(pki / "ca.crl"),
    "cert": str(pki / "node.crt"),
    "key_credential": "node-key",
    "max_streams": 8,
}
if instance == "abroad":
    config = {"mode": "serve", "listen": f"127.0.0.1:{server_port}",
              "target": f"127.0.0.1:{echo_port}", **common}
else:
    config = {"mode": "forward", "listen": f"127.0.0.1:{client_port}",
              "remote": f"127.0.0.1:{server_port}", "server_name": "tunnel.example.test", **common}
path = pathlib.Path(root) / "etc/baft-tunnel" / f"{instance}.json"
path.write_text(json.dumps(config, indent=2) + "\n")
path.chmod(0o640)
PY
}

start_node() { # start_node ROOT INSTANCE PORT
  local root=$1 instance=$2 port=$3
  local log="$TMP/$instance.log"
  : > "$log"
  CREDENTIALS_DIRECTORY="$root/etc/baft-tunnel/credentials/$instance" \
    "$root/usr/local/bin/baft-tunnel" apply --config "$root/etc/baft-tunnel/$instance.json" --confirm \
    >>"$log" 2>&1 &
  TUNNEL_PIDS+=("$!")
  wait_listen "$port" "$log" || die "$instance did not listen on $port"
}

stop_tunnels() {
  local pid
  for pid in "${TUNNEL_PIDS[@]:-}"; do
    [[ -n "$pid" ]] && kill "$pid" 2>/dev/null || true
  done
  for pid in "${TUNNEL_PIDS[@]:-}"; do
    [[ -n "$pid" ]] && wait "$pid" 2>/dev/null || true
  done
  TUNNEL_PIDS=()
}

restart_nodes() {
  stop_tunnels
  sleep 0.2
  start_node "$SERVER_ROOT" abroad "$SERVER_PORT"
  start_node "$CLIENT_ROOT" iran "$CLIENT_PORT"
}

# The node's identity and trust material plus its credential drop-in. The unit template itself
# is expected to be replaced by an upgrade, so it is deliberately outside this digest.
state_digest() {
  local root=$1
  ( cd "$root" && find etc/baft-tunnel var/lib/baft-tunnel \
        etc/systemd/system/baft-tunnel@*.service.d -type f -print0 2>/dev/null |
      LC_ALL=C sort -z | xargs -0 -r sha256sum | sha256sum | awk '{print $1}' )
}

# ---------------------------------------------------------------- 1. previous layout, then upgrade
CURRENT_SUM="$(binary_sha "$CURRENT_BIN")"
PREVIOUS_SUM=""
[[ -z "$PREVIOUS_BIN" ]] || PREVIOUS_SUM="$(binary_sha "$PREVIOUS_BIN")"
INSTALLER_FOR_PREV="${PREVIOUS_SCRIPTS:-$ROOT/scripts}"
echo "upgrade-identity-cycle: current=${CURRENT_SUM:0:12} previous=${PREVIOUS_SUM:-<same build>} ports=$SERVER_PORT/$CLIENT_PORT/$ECHO_PORT"

if [[ -n "$PREVIOUS_BIN" ]]; then
  install_node "$SERVER_ROOT" abroad "$INSTALLER_FOR_PREV" "$PREVIOUS_BIN" "$NODE_PKI/iran.crt"
  install_node "$CLIENT_ROOT" iran "$INSTALLER_FOR_PREV" "$PREVIOUS_BIN" "$NODE_PKI/abroad.crt"
else
  install_node "$SERVER_ROOT" abroad "$ROOT/scripts" "$CURRENT_BIN" "$NODE_PKI/iran.crt"
  install_node "$CLIENT_ROOT" iran "$ROOT/scripts" "$CURRENT_BIN" "$NODE_PKI/abroad.crt"
fi
start_node "$SERVER_ROOT" abroad "$SERVER_PORT"
start_node "$CLIENT_ROOT" iran "$CLIENT_PORT"
roundtrip "before-upgrade"
[[ -z "$PREVIOUS_SUM" ]] || [[ "$(binary_sha "$SERVER_ROOT/usr/local/bin/baft-tunnel")" == "$PREVIOUS_SUM" ]] ||
  die "the previous layout did not install the previous binary"
OLD_VERSION="$("$SERVER_ROOT/usr/local/bin/baft-tunnel" --version)"
NEW_VERSION="$("$CURRENT_BIN" --version)"
# A drill that upgraded the same build twice would prove nothing about version compatibility.
if [[ -n "$PREVIOUS_BIN" && "$PREVIOUS_SUM" == "$CURRENT_SUM" ]]; then die "the two binaries are the same build: $OLD_VERSION"; fi

DIGEST_SERVER="$(state_digest "$SERVER_ROOT")"
DIGEST_CLIENT="$(state_digest "$CLIENT_ROOT")"
[[ -n "$DIGEST_SERVER" && -n "$DIGEST_CLIENT" ]] || die "state digest is empty"

t_up=$SECONDS
"$ROOT/scripts/update.sh" --binary "$CURRENT_BIN" --destdir "$SERVER_ROOT" >"$TMP/update-server.log" 2>&1 ||
  { cat "$TMP/update-server.log" >&2; die "upgrade of the server node failed"; }
"$ROOT/scripts/update.sh" --binary "$CURRENT_BIN" --destdir "$CLIENT_ROOT" >"$TMP/update-client.log" 2>&1 ||
  { cat "$TMP/update-client.log" >&2; die "upgrade of the client node failed"; }
UPGRADE_S=$((SECONDS - t_up))
SERVER_BACKUP="$(sed -n 's/^Binary backup: //p' "$TMP/update-server.log" | tail -n 1)"
CLIENT_BACKUP="$(sed -n 's/^Binary backup: //p' "$TMP/update-client.log" | tail -n 1)"
grep -q '^UPDATE_OK ' "$TMP/update-server.log" || die "server upgrade did not report UPDATE_OK"
grep -q '^UPDATE_OK ' "$TMP/update-client.log" || die "client upgrade did not report UPDATE_OK"
[[ -n "$SERVER_BACKUP" && -d "$SERVER_BACKUP" && -n "$CLIENT_BACKUP" && -d "$CLIENT_BACKUP" ]] ||
  die "upgrade did not report its binary backups"
[[ "$(binary_sha "$SERVER_ROOT/usr/local/bin/baft-tunnel")" == "$CURRENT_SUM" ]] || die "upgrade did not install the current binary"
[[ "$(state_digest "$SERVER_ROOT")" == "$DIGEST_SERVER" ]] || die "upgrade changed the server's config/PKI/key/state"
[[ "$(state_digest "$CLIENT_ROOT")" == "$DIGEST_CLIENT" ]] || die "upgrade changed the client's config/PKI/key/state"
restart_nodes
roundtrip "after-upgrade"

# ---------------------------------------------------------------- 2. upgrade / rollback cycles
CYCLES=3
for cycle in $(seq 1 "$CYCLES"); do
  if [[ -z "$PREVIOUS_BIN" ]]; then
    echo "   cycle $cycle: no previous release supplied, so the drill is layout-only (labelled)"
    continue
  fi
  "$ROOT/scripts/rollback.sh" --destdir "$SERVER_ROOT" "$SERVER_BACKUP" >"$TMP/rollback-server.log"
  "$ROOT/scripts/rollback.sh" --destdir "$CLIENT_ROOT" "$CLIENT_BACKUP" >"$TMP/rollback-client.log"
  [[ "$(binary_sha "$SERVER_ROOT/usr/local/bin/baft-tunnel")" == "$PREVIOUS_SUM" ]] ||
    die "cycle $cycle: rollback did not restore the previous binary"
  restart_nodes
  roundtrip "rollback-$cycle"
  [[ "$(state_digest "$SERVER_ROOT")" == "$DIGEST_SERVER" ]] || die "cycle $cycle: rollback changed state"
  "$ROOT/scripts/update.sh" --binary "$CURRENT_BIN" --destdir "$SERVER_ROOT" >"$TMP/update-server.log" 2>&1 ||
    { cat "$TMP/update-server.log" >&2; die "cycle $cycle: re-upgrade of the server failed"; }
  "$ROOT/scripts/update.sh" --binary "$CURRENT_BIN" --destdir "$CLIENT_ROOT" >"$TMP/update-client.log" 2>&1 ||
    { cat "$TMP/update-client.log" >&2; die "cycle $cycle: re-upgrade of the client failed"; }
  SERVER_BACKUP="$(sed -n 's/^Binary backup: //p' "$TMP/update-server.log" | tail -n 1)"
  CLIENT_BACKUP="$(sed -n 's/^Binary backup: //p' "$TMP/update-client.log" | tail -n 1)"
  [[ "$(binary_sha "$SERVER_ROOT/usr/local/bin/baft-tunnel")" == "$CURRENT_SUM" ]] ||
    die "cycle $cycle: re-upgrade did not install the current binary"
  restart_nodes
  roundtrip "upgrade-$cycle"
  [[ "$(state_digest "$SERVER_ROOT")" == "$DIGEST_SERVER" ]] || die "cycle $cycle: re-upgrade changed state"
  [[ "$(state_digest "$CLIENT_ROOT")" == "$DIGEST_CLIENT" ]] || die "cycle $cycle: client state changed"
done

# ---------------------------------------------------------------- 3. interrupted upgrades
INTERRUPTS=0
for delay in 0.15 0.35 0.7 1.4; do
  INTERRUPTS=$((INTERRUPTS + 1))
  set +e
  timeout -s KILL "$delay" "$ROOT/scripts/update.sh" --binary "$CURRENT_BIN" --destdir "$SERVER_ROOT" >"$TMP/killed-$delay.log" 2>&1
  killed_rc=$?
  set -e
  installed="$SERVER_ROOT/usr/local/bin/baft-tunnel"
  [[ -f "$installed" && -x "$installed" ]] || die "interrupted upgrade ($delay s) left no executable binary (rc=$killed_rc)"
  inst_sum="$(binary_sha "$installed")"
  if [[ -n "$PREVIOUS_SUM" ]]; then
    [[ "$inst_sum" == "$CURRENT_SUM" || "$inst_sum" == "$PREVIOUS_SUM" ]] ||
      die "interrupted upgrade ($delay s) left a binary that is neither the old nor the new build (rc=$killed_rc)"
  else
    [[ "$inst_sum" == "$CURRENT_SUM" ]] || die "interrupted upgrade ($delay s) left an unexpected binary (rc=$killed_rc)"
  fi
  "$installed" --version >/dev/null 2>&1 || die "interrupted upgrade ($delay s) left a binary that cannot report its version"
  [[ -x "$SERVER_ROOT/usr/local/lib/baft-tunnel/scripts/install.sh" ]] ||
    die "interrupted upgrade ($delay s) left the operator scripts missing: an interrupted install must not strand the node's tooling"
  [[ "$(state_digest "$SERVER_ROOT")" == "$DIGEST_SERVER" ]] || die "interrupted upgrade ($delay s) changed config/PKI/key/state"
  restart_nodes
  roundtrip "interrupted-$delay"
  "$ROOT/scripts/update.sh" --binary "$CURRENT_BIN" --destdir "$SERVER_ROOT" >"$TMP/recover-$delay.log" 2>&1 ||
    { cat "$TMP/recover-$delay.log" >&2; die "rerunning update.sh after an interruption at $delay s did not converge"; }
  grep -q '^UPDATE_OK ' "$TMP/recover-$delay.log" || die "recovery run at $delay s did not report UPDATE_OK"
  [[ "$(binary_sha "$SERVER_ROOT/usr/local/bin/baft-tunnel")" == "$CURRENT_SUM" ]] ||
    die "recovery run at $delay s did not install the current binary"
  restart_nodes
  roundtrip "recovered-$delay"
  [[ "$(state_digest "$SERVER_ROOT")" == "$DIGEST_SERVER" ]] || die "recovery at $delay s changed state"
done

# ---------------------------------------------------------------- 4. a damaged binary is recoverable
# The worst state a non-atomic or interrupted write could leave is a truncated binary. The
# documented recovery (restore the backup the update kept) must bring the node back.
RECOVER_BACKUP="$(sed -n 's/^Binary backup: //p' "$TMP/recover-1.4.log" | tail -n 1)"
[[ -n "$RECOVER_BACKUP" && -d "$RECOVER_BACKUP" ]] || die "the last update reported no binary backup to recover from"
stop_tunnels  # a running image holds the inode open, so damage the on-disk copy while stopped
truncate -s 4096 "$SERVER_ROOT/usr/local/bin/baft-tunnel"
if "$SERVER_ROOT/usr/local/bin/baft-tunnel" --version >/dev/null 2>&1; then die "a truncated binary still reported its version"; fi
"$ROOT/scripts/rollback.sh" --destdir "$SERVER_ROOT" "$RECOVER_BACKUP" >"$TMP/repair.log"
repaired_sum="$(binary_sha "$SERVER_ROOT/usr/local/bin/baft-tunnel")"
[[ "$repaired_sum" == "$PREVIOUS_SUM" || "$repaired_sum" == "$CURRENT_SUM" ]] || die "the repaired binary is not a complete known build"
[[ "$(state_digest "$SERVER_ROOT")" == "$DIGEST_SERVER" ]] || die "repairing a damaged binary changed config/PKI/key/state"
restart_nodes
roundtrip "damaged-binary-recovered"

# ---------------------------------------------------------------- 5. the identity is the same and still used
[[ "$(pki_fingerprint "$SERVER_ROOT/etc/baft-tunnel/pki/abroad/node.crt")" == "$(pki_fingerprint "$NODE_PKI/abroad.crt")" ]] ||
  die "the server's certificate is not the one the node started with"
SERVER_KEY_SUM="$(sha256sum "$SERVER_ROOT/etc/baft-tunnel/credentials/abroad/node-key" | awk '{print $1}')"
CLIENT_KEY_SUM="$(sha256sum "$CLIENT_ROOT/etc/baft-tunnel/credentials/iran/node-key" | awk '{print $1}')"
[[ "$SERVER_KEY_SUM" == "$(sha256sum "$NODE_PKI/abroad.key" | awk '{print $1}')" ]] || die "the server's node key changed"
[[ "$CLIENT_KEY_SUM" == "$(sha256sum "$NODE_PKI/iran.key" | awk '{print $1}')" ]] || die "the client's node key changed"

echo "UPGRADE_IDENTITY_CYCLE_RESULT cycles=$CYCLES interruptions=$INTERRUPTS upgrade_s=$UPGRADE_S payload_bytes=131072 identity_unchanged=1 trust_unchanged=1 state_digest_unchanged=1"
echo "BAFT_UPGRADE_IDENTITY_CYCLE=PASS previous='$OLD_VERSION'"
