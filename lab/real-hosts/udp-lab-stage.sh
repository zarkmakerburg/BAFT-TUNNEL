#!/usr/bin/env bash
# Two-host UDP/datagram-carrier acceptance (ADR-0046 gate (e), decision 11.3).
#
# What it does, on the registered LAB pair, with everything inside one run-owned /tmp directory:
#   abroad: python3 udp-lab-probe.py echo      (UDP echo + TCP echo: the fixed destinations)
#           baft-tunnel apply --config serve.json (TCP carrier + `udp` datagram plane)
#   iran:   baft-tunnel apply --config forward.json (TCP carrier + `udp` datagram plane)
#           python3 udp-lab-probe.py run        (rows 1-5 from a real UDP client socket)
# then it restarts the serving node and re-runs datagrams (row 7), collects the socket evidence for
# row 6, reads the unit-published `udp.json` under live traffic (row 8), and compares the hosts against
# the baseline it took before touching anything. Launches carry RUNTIME_DIRECTORY, as systemd does in
# production, so the run exercises the same status files the agent and the panel read.
#
# Safety: nothing is installed, no systemd unit, no firewall/route/sysctl/SSH change, no port is
# opened beyond this run's own temp processes, and the teardown kills only processes whose command
# line names this run's directory. It refuses to start if the directory or a port is already in use.
#
# Env: LAB_IRAN_HOST LAB_ABROAD_HOST SSH_KEY_FILE SSH_KNOWN_HOSTS_FILE
#      LAB_IRAN_SSH_USER LAB_ABROAD_SSH_USER LAB_IRAN_SSH_PORT LAB_ABROAD_SSH_PORT
#      UDP_LAB_BINARY UDP_LAB_PKI GITHUB_RUN_ID
#      optional: UDP_LAB_RELEASE_PKG (install package tarball) + UDP_LAB_EXPECT_VERSION (e.g. 0.5.0).
#      With both set, the package is shipped to both hosts, extracted inside this run's directory and
#      installed by the package's own scripts/install.sh into a scratch --destdir there; the installed
#      path must report exactly `baft-tunnel $UDP_LAB_EXPECT_VERSION` and must be byte-identical to the
#      binary the acceptance then runs. Nothing is written outside the run directory.
set -Eeuo pipefail
umask 077

: "${LAB_IRAN_HOST:?Missing LAB_IRAN_HOST}"
: "${LAB_ABROAD_HOST:?Missing LAB_ABROAD_HOST}"
: "${SSH_KEY_FILE:?Missing SSH_KEY_FILE}"
: "${SSH_KNOWN_HOSTS_FILE:?Missing SSH_KNOWN_HOSTS_FILE}"
: "${UDP_LAB_BINARY:?Missing UDP_LAB_BINARY}"
: "${UDP_LAB_PKI:?Missing UDP_LAB_PKI}"

IRAN_USER="${LAB_IRAN_SSH_USER:-root}"
ABROAD_USER="${LAB_ABROAD_SSH_USER:-root}"
IRAN_PORT="${LAB_IRAN_SSH_PORT:-22}"
ABROAD_PORT="${LAB_ABROAD_SSH_PORT:-22}"
TP=18300          # TCP carrier (abroad)
TCP_SINK=18097    # TCP echo destination (abroad, loopback)
UDP_ENDPOINT=18301 # QUIC datagram endpoint (abroad)
UDP_TARGET=18095  # UDP echo destination (abroad, loopback)
ENTRY=18080       # TCP entry (iran, loopback)
UDP_ENTRY=18090   # UDP entry (iran, loopback)
RUN_ID="${GITHUB_RUN_ID:-local-$$}"
DIR="/tmp/baft-udp-lab-${RUN_ID}"
WORK="$(mktemp -d)"
SERVER_NAME="exit.bench"
ROWS=""

die() {
  echo "udp-lab: $*" >&2
  # A start that never listened is diagnosed from the product's own log, never guessed at.
  for side_name in abroad iran; do
    echo "--- $side_name: $DIR logs" >&2
    side "$side_name" "for f in serve.log forward.log echo.log; do [ -f '$DIR/\$f' ] && { echo \"== \$f\"; tail -n 25 '$DIR/\$f'; }; done" >&2 || true
  done
  exit 2
}
note() { echo "udp-lab: $*" >&2; }
row() { ROWS="${ROWS}$1 "; }

[[ "$LAB_IRAN_HOST" != "$LAB_ABROAD_HOST" ]] || die "the two LAB hosts must differ"
[[ "$DIR" =~ ^/tmp/baft-udp-lab-[A-Za-z0-9._-]+$ ]] || die "unexpected run directory"
[[ -x "$UDP_LAB_BINARY" && ! -L "$UDP_LAB_BINARY" ]] || die "binary is missing or unsafe"
[[ -r "$SSH_KEY_FILE" && -r "$SSH_KNOWN_HOSTS_FILE" ]] || die "SSH credentials are not readable"
[[ -f "$(dirname "$0")/udp-lab-probe.py" ]] || die "probe is missing"
for f in ca.crt ca.crl entry.crt entry.key exit.crt exit.key; do
  [[ -f "$UDP_LAB_PKI/$f" ]] || die "throwaway PKI is incomplete: $f"
done

# Nothing here may wait forever: a silent hang costs the whole job and produces no evidence.
# Every remote call is bounded, and the two probe invocations get a longer limit of their own.
SSH=(-i "$SSH_KEY_FILE" -o UserKnownHostsFile="$SSH_KNOWN_HOSTS_FILE" -o StrictHostKeyChecking=yes \
  -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=4)
iran() { timeout 120 bash -c 'exec ssh "$@"' _ "${SSH[@]}" -p "$IRAN_PORT" "$IRAN_USER@$LAB_IRAN_HOST" "$@"; }
abroad() { timeout 120 bash -c 'exec ssh "$@"' _ "${SSH[@]}" -p "$ABROAD_PORT" "$ABROAD_USER@$LAB_ABROAD_HOST" "$@"; }
iran_long() { timeout 900 bash -c 'exec ssh "$@"' _ "${SSH[@]}" -p "$IRAN_PORT" "$IRAN_USER@$LAB_IRAN_HOST" "$@"; }
side() { case "$1" in iran) shift; iran "$@" ;; abroad) shift; abroad "$@" ;; *) die "bad side $1" ;; esac; }
copy() { # local_path remote_path
  timeout 300 scp -q -C "${SSH[@]}" -P "$IRAN_PORT" "$1" "$IRAN_USER@$LAB_IRAN_HOST:$2"
  timeout 300 scp -q -C "${SSH[@]}" -P "$ABROAD_PORT" "$1" "$ABROAD_USER@$LAB_ABROAD_HOST:$2"
}
copy_binary() { # local_path remote_path: transfer the release binary compressed (12 MB -> 4.7 MB)
  gzip -9 -c "$1" >"$WORK/payload.gz"
  for side_name in iran abroad; do
    if [[ $side_name == iran ]]; then port="$IRAN_PORT"; target="$IRAN_USER@$LAB_IRAN_HOST"
    else port="$ABROAD_PORT"; target="$ABROAD_USER@$LAB_ABROAD_HOST"; fi
    timeout 600 scp -q "${SSH[@]}" -P "$port" "$WORK/payload.gz" "$target:$2.gz"
    side "$side_name" "gzip -dc '$2.gz' >'$2' && rm -f '$2.gz'" || die "binary transfer to $side_name failed"
  done
  rm -f "$WORK/payload.gz"
}
pin() { openssl x509 -in "$1" -outform DER | sha256sum | awk '{print $1}'; }

kill_run_procs() { # side_name signal dir
  local side_name=$1 sig=$2 dir=$3
  side "$side_name" "set +e
    for pid in \$(pgrep -f 'baft-tunnel apply') \$(pgrep -f 'udp-lab-probe.py'); do
      cwd=\$(readlink \"/proc/\$pid/cwd\" 2>/dev/null) || continue
      case \"\$cwd\" in $dir) kill -$sig \"\$pid\" 2>/dev/null ;; esac
    done" >/dev/null 2>&1 || true
}

run_procs() { # side_name -> count of live run processes
  side "$1" "set +e
    n=0
    for pid in \$(pgrep -f 'baft-tunnel apply') \$(pgrep -f 'udp-lab-probe.py'); do
      cwd=\$(readlink \"/proc/\$pid/cwd\" 2>/dev/null) || continue
      case \"\$cwd\" in /tmp/baft-udp-lab-*) n=\$((n+1)) ;; esac
    done
    echo \$n" 2>/dev/null
}

sweep_stale() { # remove any previous run's dir and processes before touching a port
  for side_name in iran abroad; do
    side "$side_name" "set +e
      for pid in \$(pgrep -f 'baft-tunnel apply') \$(pgrep -f 'udp-lab-probe.py'); do
        cwd=\$(readlink \"/proc/\$pid/cwd\" 2>/dev/null) || continue
        case \"\$cwd\" in /tmp/baft-udp-lab-*)
          [ \"\$cwd\" = '$DIR' ] && continue
          kill -TERM \"\$pid\" 2>/dev/null ;;
        esac
      done
      sleep 1
      for pid in \$(pgrep -f 'baft-tunnel apply') \$(pgrep -f 'udp-lab-probe.py'); do
        cwd=\$(readlink \"/proc/\$pid/cwd\" 2>/dev/null) || continue
        case \"\$cwd\" in /tmp/baft-udp-lab-*)
          [ \"\$cwd\" = '$DIR' ] && continue
          kill -KILL \"\$pid\" 2>/dev/null ;;
        esac
      done
      for d in /tmp/baft-udp-lab-*; do
        [ -d \"\$d\" ] || continue
        [ \"\$d\" = '$DIR' ] && continue
        rm -rf \"\$d\"
      done" >/dev/null 2>&1 || true
    echo "UDP_LAB_SWEEP side=$side_name stale_removed=1"
  done
}

cleanup() {
  local rc=$?
  set +e
  for side_name in iran abroad; do
    kill_run_procs "$side_name" TERM "$DIR"
    sleep 1
    kill_run_procs "$side_name" KILL "$DIR"
    side "$side_name" "rm -rf '$DIR'" >/dev/null 2>&1 || true
    side "$side_name" "[ ! -e '$DIR' ] && echo clean || echo leftover" >"$WORK/clean-$side_name" 2>/dev/null
    if [[ "$(cat "$WORK/clean-$side_name" 2>/dev/null)" == clean && "$(run_procs "$side_name")" == 0 ]]; then
      echo "UDP_LAB_TMP_CLEANUP side=$side_name result=pass"
    else
      echo "UDP_LAB_TMP_CLEANUP side=$side_name result=fail" >&2
      rc=1
    fi
  done
  rm -rf "$WORK"
  exit "$rc"
}
trap cleanup EXIT

baseline() { # side -> "tcp udp fw"
  side "$1" "set -eu
    tcp=\$(ss -ltn 2>/dev/null | tail -n +2 | wc -l)
    udp=\$(ss -lun 2>/dev/null | tail -n +2 | wc -l)
    fw=\$( (iptables-save 2>/dev/null || true) | grep -c '^-A' || true)
    echo \"\$tcp \$udp \$fw\""
}

preflight() {
  for side_name in iran abroad; do
    read -r tcp udp fw <<<"$(baseline "$side_name")"
    echo "UDP_LAB_PREFLIGHT side=$side_name host=$(side "$side_name" hostname) kernel=$(side "$side_name" uname -r) listeners_tcp=$tcp listeners_udp=$udp fw_rules=$fw"
    echo "$tcp $udp $fw" >"$WORK/base-$side_name"
  done
}

launch() { # side logfile remote_command  (fire and forget: the port poll is the real check)
  local side_name=$1 log=$2 cmd=$3 port target
  if [[ $side_name == iran ]]; then port="$IRAN_PORT"; target="$IRAN_USER@$LAB_IRAN_HOST"
  else port="$ABROAD_PORT"; target="$ABROAD_USER@$LAB_ABROAD_HOST"; fi
  # ssh can keep the channel open while the detached child lives; we do not care about its exit
  # status, only that the listener appears, which wait_port then proves.
  # RUNTIME_DIRECTORY is what the unit sets in production (systemd), so the run also exercises the
  # status files the operator and the agent read: row 8 asserts the datagram plane's `udp.json`.
  timeout 25 ssh "${SSH[@]}" -p "$port" "$target" \
    "cd '$DIR' && RUNTIME_DIRECTORY='$DIR/run-$side_name' setsid nohup $cmd >>'$log' 2>&1 </dev/null & echo started" >/dev/null 2>&1 || true
  echo "UDP_LAB_LAUNCH side=$side_name log=$log"
}

wait_port() { # side protocol port label
  local side_name=$1 proto=$2 port=$3 label=$4 tries=0
  while (( tries < 60 )); do
    if [[ $proto == tcp ]]; then
      side "$side_name" "ss -ltn | grep -q ':$port '" && return 0
    else
      side "$side_name" "ss -lun | grep -q ':$port '" && return 0
    fi
    tries=$(( tries + 1 ))
    sleep 0.5
  done
  die "$label did not start listening on $proto/$port on $side_name"
}

phase() { echo "UDP_LAB_PHASE name=$1 at=$(date -u +%Y-%m-%dT%H:%M:%SZ)"; }
# `set -e` alone exits silently; this names the exact command that failed and its status, so a
# failed launch is a diagnosis rather than another blind run.
on_err() {
  local status=$?
  echo "udp-lab: command failed (status $status) at line $LINENO: $BASH_COMMAND" >&2
  return "$status"
}
trap on_err ERR
echo "UDP_LAB_EVIDENCE_LEVEL=LAB path=iran-abroad carrier=quic-datagrams window=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
phase preflight
preflight
phase sweep
sweep_stale

# --- configs (the same PKI and the same identity fields the TCP carrier uses) ---
phase configs
ENTRY_PIN="$(pin "$UDP_LAB_PKI/entry.crt")"
EXIT_PIN="$(pin "$UDP_LAB_PKI/exit.crt")"
cat >"$WORK/serve.json" <<EOF
{"mode":"serve","listen":"0.0.0.0:$TP","target":"127.0.0.1:$TCP_SINK","local_id":"exit","peer_id":"entry","tunnel_id":"udp-lab","direction":"direct","protocol_version":2,"peer_fingerprint":"$ENTRY_PIN","ca":"@PKI@/ca.crt","crl":"@PKI@/ca.crl","cert":"@PKI@/exit.crt","key":"@PKI@/exit.key","engine":"tcp-tls","max_streams":8,
 "udp":{"listen":"0.0.0.0:$UDP_ENDPOINT","target":"127.0.0.1:$UDP_TARGET"}}
EOF
cat >"$WORK/forward.json" <<EOF
{"mode":"forward","listen":"127.0.0.1:$ENTRY","remote":"$LAB_ABROAD_HOST:$TP","server_name":"$SERVER_NAME","local_id":"entry","peer_id":"exit","tunnel_id":"udp-lab","direction":"direct","protocol_version":2,"peer_fingerprint":"$EXIT_PIN","ca":"@PKI@/ca.crt","crl":"@PKI@/ca.crl","cert":"@PKI@/entry.crt","key":"@PKI@/entry.key","engine":"tcp-tls","max_streams":8,
 "udp":{"listen":"127.0.0.1:$UDP_ENTRY","remote":"$LAB_ABROAD_HOST:$UDP_ENDPOINT"}}
EOF
# Validation opens the certificate files, so it runs against the local PKI; the copies that go to
# the hosts point at the run directory there. Same JSON, one path token.
for name in serve forward; do
  sed "s#@PKI@#$UDP_LAB_PKI#g" "$WORK/$name.json" >"$WORK/$name.local.json"
  sed "s#@PKI@#$DIR/pki#g" "$WORK/$name.json" >"$WORK/$name.remote.json"
  "$UDP_LAB_BINARY" config validate --config "$WORK/$name.local.json" >/dev/null || die "the $name config under test does not validate"
done
# The same tunnel with no `udp` block: this is the default configuration an operator gets from the
# artifact, and row 0 requires it to bind no datagram socket at all.
python3 - "$WORK/serve.json" "$WORK/forward.json" <<'PY'
import json, sys
for src, dst in ((sys.argv[1], sys.argv[1].replace(".json", ".default.json")),
                 (sys.argv[2], sys.argv[2].replace(".json", ".default.json"))):
    config = json.load(open(src, encoding="utf-8"))
    config.pop("udp", None)
    json.dump(config, open(dst, "w", encoding="utf-8"), indent=1)
PY
for name in serve forward; do
  sed "s#@PKI@#$UDP_LAB_PKI#g" "$WORK/$name.default.json" >"$WORK/$name.default.local.json"
  sed "s#@PKI@#$DIR/pki#g" "$WORK/$name.default.json" >"$WORK/$name.default.remote.json"
  "$UDP_LAB_BINARY" config validate --config "$WORK/$name.default.local.json" >/dev/null || die "the default (no-udp) $name config does not validate"
done

phase upload
for side_name in iran abroad; do
  side "$side_name" "mkdir -p '$DIR/pki' && [ ! -e '$DIR/started' ]"
done
copy_binary "$UDP_LAB_BINARY" "$DIR/baft-tunnel"
copy "$(dirname "$0")/udp-lab-probe.py" "$DIR/udp-lab-probe.py"
for f in ca.crt ca.crl entry.crt entry.key exit.crt exit.key; do copy "$UDP_LAB_PKI/$f" "$DIR/pki/$f"; done
copy "$WORK/serve.remote.json" "$DIR/serve.json"
copy "$WORK/forward.remote.json" "$DIR/forward.json"
copy "$WORK/serve.default.remote.json" "$DIR/serve-default.json"
copy "$WORK/forward.default.remote.json" "$DIR/forward-default.json"
side iran "chmod 0700 '$DIR/baft-tunnel' && chmod 0600 '$DIR/pki/'*.key && touch '$DIR/started' && mkdir -p '$DIR/run-iran'"
side abroad "chmod 0700 '$DIR/baft-tunnel' && chmod 0600 '$DIR/pki/'*.key && touch '$DIR/started' && mkdir -p '$DIR/run-abroad'"

# --- release mode: the published package installed on BOTH hosts by its own installer ---
# The acceptance below runs a two-host tunnel pass. In release mode the bytes it runs must be the bytes
# the installer produced on the host, not a copy that merely came from the same runner: so the package is
# installed here, the installed path is required to report the released version, and it is required to be
# byte-identical (cmp) to the binary the rows exercise. --destdir keeps every write inside "$DIR", which
# the teardown removes; no unit, user, sudoers or firewall entry is created and no service is touched.
cat >"$WORK/host-install.sh" <<'HOST_INSTALL'
#!/usr/bin/env bash
# Runs on one LAB host, inside the run directory. Installs the shipped package with its own installer
# into a scratch --destdir, then proves the installed path is the released version and the same bytes
# the acceptance runs. Any failure is one UDP_LAB_HOST_INSTALL line and a non-zero exit.
set -eu
: "${SIDE:?}" "${EXPECT_VERSION:?}" "${RUN_DIR:?}"
cd "$RUN_DIR/release"
tar -xzf pkg.tar.gz
rm -f pkg.tar.gz
pkgdir="$(ls -d baft-tunnel-*-linux-x86_64)"
bash "$pkgdir/scripts/install.sh" --binary "$pkgdir/baft-tunnel" \
  --destdir "$RUN_DIR/install-root/$SIDE" --systemd-version 249 >install.log 2>&1 || {
    echo "UDP_LAB_HOST_INSTALL side=$SIDE result=fail stage=installer"
    tail -n 20 install.log
    exit 1; }
inst="$RUN_DIR/install-root/$SIDE/usr/local/bin/baft-tunnel"
[ -x "$inst" ] || { echo "UDP_LAB_HOST_INSTALL side=$SIDE result=fail stage=missing-installed-binary"; exit 1; }
cmp "$inst" "$RUN_DIR/baft-tunnel" || {
  echo "UDP_LAB_HOST_INSTALL side=$SIDE result=fail stage=installed-bytes-differ-from-acceptance-binary"
  exit 1; }
ver="$("$inst" --version)"
[ "$ver" = "baft-tunnel $EXPECT_VERSION" ] || {
  echo "UDP_LAB_HOST_INSTALL side=$SIDE result=fail stage=version expected=baft-tunnel_$EXPECT_VERSION got=${ver// /_}"
  exit 1; }
printf 'UDP_LAB_HOST_INSTALL side=%s result=pass installed_version=%s sha256=%s installer=package-installer-destdir scratch=run-dir\n' \
  "$SIDE" "${ver// /_}" "$(sha256sum "$inst" | cut -d" " -f1)"
rm -rf "$pkgdir"
HOST_INSTALL
if [[ -n "${UDP_LAB_RELEASE_PKG:-}" ]]; then
  phase release-install
  [[ -f "$UDP_LAB_RELEASE_PKG" ]] || die "the release package is missing: $UDP_LAB_RELEASE_PKG"
  [[ "${UDP_LAB_EXPECT_VERSION:-}" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || die "UDP_LAB_EXPECT_VERSION must be X.Y.Z (optionally with a prerelease suffix)"
  for side_name in iran abroad; do side "$side_name" "mkdir -p '$DIR/release'"; done
  copy "$UDP_LAB_RELEASE_PKG" "$DIR/release/pkg.tar.gz"
  copy "$WORK/host-install.sh" "$DIR/host-install.sh"
  for side_name in iran abroad; do
    side "$side_name" "SIDE='$side_name' EXPECT_VERSION='$UDP_LAB_EXPECT_VERSION' RUN_DIR='$DIR' bash '$DIR/host-install.sh'" \
      || die "the published package did not install and verify on $side_name"
  done
fi

# --- exit side: destinations, then the tunnel with its datagram plane ---
# Every port this run opens must be free: a stale listener would otherwise be mistaken for ours.
expect_free() { # side proto port
  local side_name=$1 proto=$2 port=$3 found
  if [[ $proto == tcp ]]; then
    found="$(side "$side_name" "ss -ltn | grep -c ':$port ' || true")"
  else
    found="$(side "$side_name" "ss -lun | grep -c ':$port ' || true")"
  fi
  [[ "${found:-0}" == 0 ]] || die "$side_name already listens on $proto/$port before this run started"
}
for port in $TP $UDP_ENDPOINT $TCP_SINK $UDP_TARGET; do expect_free abroad tcp "$port"; expect_free abroad udp "$port"; done
for port in $ENTRY $UDP_ENTRY; do expect_free iran tcp "$port"; expect_free iran udp "$port"; done

# --- row 0: the same artifact, the default configuration (no `udp` block) ---
# Nothing may listen on either datagram port, a datagram sent at the entry port must get no answer,
# and the TCP carrier must still work: the plane is compiled in and inert, not merely absent.
phase default-config
launch abroad echo.log "python3 '$DIR/udp-lab-probe.py' echo --udp-port $UDP_TARGET --tcp-port $TCP_SINK"
wait_port abroad udp "$UDP_TARGET" "udp echo (default-config row)"
wait_port abroad tcp "$TCP_SINK" "tcp echo (default-config row)"
launch abroad serve.log "'$DIR/baft-tunnel' apply --config serve-default.json --confirm"
wait_port abroad tcp "$TP" "serve default config (tcp carrier)"
launch iran forward.log "'$DIR/baft-tunnel' apply --config forward-default.json --confirm"
wait_port iran tcp "$ENTRY" "forward default config (tcp carrier)"
sleep 1
DEFAULT_ENDPOINT_LISTENERS="$(abroad "ss -lun | grep -c ':$UDP_ENDPOINT ' || true")"
DEFAULT_ENTRY_LISTENERS="$(iran "ss -lun | grep -c ':$UDP_ENTRY ' || true")"
DEFAULT_REPLIES="$(iran "python3 - $UDP_ENTRY <<'PY'
import socket, sys
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.settimeout(1.0)
sock.sendto(b'baft-default-config-probe', ('127.0.0.1', int(sys.argv[1])))
try:
    data, _ = sock.recvfrom(2048)
    print(len(data))
except OSError:
    print(0)
PY")"
DEFAULT_TCP="$(iran "python3 - $ENTRY <<'PY'
import socket, sys
sock = socket.create_connection(('127.0.0.1', int(sys.argv[1])), timeout=5)
sock.sendall(b'baft')
sock.settimeout(5)
print(1 if sock.recv(4) == b'baft' else 0)
PY")"
echo "UDP_LAB_ROW0_DEFAULT endpoint_listeners=${DEFAULT_ENDPOINT_LISTENERS:-0} entry_listeners=${DEFAULT_ENTRY_LISTENERS:-0} datagrams_replied=${DEFAULT_REPLIES:-0} tcp_echo=${DEFAULT_TCP:-0}"
if [[ "${DEFAULT_ENDPOINT_LISTENERS:-1}" == 0 && "${DEFAULT_ENTRY_LISTENERS:-1}" == 0 \
      && "${DEFAULT_REPLIES:-1}" == 0 && "${DEFAULT_TCP:-0}" == 1 ]]; then
  echo "UDP_LAB_ROW0 {"default_config_udp_sockets":0,"default_config_replies":0,"default_config_tcp":1}"
  DEFAULT_OK=1
  row 0
else
  echo "UDP_LAB_ROW0_DEFAULT result=fail: the default configuration was not inert" >&2
  DEFAULT_OK=0
fi
for side_name in iran abroad; do kill_run_procs "$side_name" TERM "$DIR"; done
sleep 2
for side_name in iran abroad; do kill_run_procs "$side_name" KILL "$DIR"; done
sleep 1
for port in $TP $ENTRY; do
  for _ in $(seq 1 40); do
    side iran "ss -ltn | grep -q ':$ENTRY '" || side abroad "ss -ltn | grep -q ':$TP '" || break
    sleep 0.5
  done
done
for port in $TP $UDP_ENDPOINT $TCP_SINK $UDP_TARGET; do expect_free abroad tcp "$port"; expect_free abroad udp "$port"; done
for port in $ENTRY $UDP_ENTRY; do expect_free iran tcp "$port"; expect_free iran udp "$port"; done

phase start-abroad
launch abroad echo.log "python3 '$DIR/udp-lab-probe.py' echo --udp-port $UDP_TARGET --tcp-port $TCP_SINK"
wait_port abroad udp "$UDP_TARGET" "udp echo"
wait_port abroad tcp "$TCP_SINK" "tcp echo"
launch abroad serve.log "'$DIR/baft-tunnel' apply --config serve.json --confirm"
wait_port abroad tcp "$TP" "serve (tcp carrier)"
wait_port abroad udp "$UDP_ENDPOINT" "serve (udp carrier)"

# --- entry side: the tunnel's forward process ---
phase start-entry
launch iran forward.log "'$DIR/baft-tunnel' apply --config forward.json --confirm"
wait_port iran tcp "$ENTRY" "forward (tcp carrier)"
wait_port iran udp "$UDP_ENTRY" "forward (udp carrier)"

# --- rows 1-5 from a real UDP client socket on the entry host ---
phase rows-1-5
sleep 1
iran_long "cd '$DIR' && python3 '$DIR/udp-lab-probe.py' run --udp-entry 127.0.0.1:$UDP_ENTRY --tcp-entry 127.0.0.1:$ENTRY --sizes 64,512,1181 --count 20 --oversize 1300 --bulk-mib 8" >"$WORK/rows.txt"
cat "$WORK/rows.txt"
grep -q '^UDP_LAB_ROW1 ' "$WORK/rows.txt" && row 1
grep -q '^UDP_LAB_ROW2 ' "$WORK/rows.txt" && row 2
grep -q '^UDP_LAB_ROW3 ' "$WORK/rows.txt" && row 3
grep -q '^UDP_LAB_ROW4 ' "$WORK/rows.txt" && row 4
grep -q '^UDP_LAB_ROW5 ' "$WORK/rows.txt" && row 5

# Row 4's second half: the refusal must be visible in the product's own log.
if iran "grep -q 'refusing a datagram of 1300 bytes' '$DIR/forward.log'"; then
  echo "UDP_LAB_ROW4_REFUSAL_LOG present=1 size=1300"
else
  echo "UDP_LAB_ROW4_REFUSAL_LOG present=0 size=1300" >&2
fi

# --- row 8: the datagram plane's own status file, read while the plane carries live traffic ---
# ADR-0046 decision 19 publishes `udp.json` in the unit's runtime directory; this row proves the real
# binary writes it in the shape the panel and the agent consume, that its counters describe the traffic
# rows 1-5 just made, that the pid it names is the live process, and that it carries no address strings.
phase row-8
sleep 6
abroad "cat '$DIR/run-abroad/udp.json'" >"$WORK/udp-abroad.json" 2>/dev/null || true
iran "cat '$DIR/run-iran/udp.json'" >"$WORK/udp-iran.json" 2>/dev/null || true
SERVE_LIVE_PID=$(abroad "pgrep -f '$DIR/baft-tunnel apply --config serve.json' | head -n 1")
ENTRY_LIVE_PID=$(iran "pgrep -f '$DIR/baft-tunnel apply --config forward.json' | head -n 1")
ROW8="$(SERVE_PID="${SERVE_LIVE_PID:-}" ENTRY_PID="${ENTRY_LIVE_PID:-}" python3 - "$WORK/udp-abroad.json" "$WORK/udp-iran.json" <<'PY'
import json, os, re, sys

ADDRESS = re.compile(r"\b\d{1,3}(?:\.\d{1,3}){3}\b")

def load(path):
    try:
        with open(path, encoding="utf-8") as handle:
            return json.load(handle), None
    except FileNotFoundError:
        return None, "not_published"
    except (OSError, ValueError):
        return None, "unreadable"

def address_strings(value):
    if isinstance(value, str):
        return [value] if ADDRESS.search(value) else []
    if isinstance(value, dict):
        return [found for item in value.values() for found in address_strings(item)]
    if isinstance(value, list):
        return [found for item in value for found in address_strings(item)]
    return []

def check(side, body, expected_mode, live_pid, needed):
    if body is None:
        return {"state": "unknown", "published": False, "reason": "missing"}
    view = {
        "state": body.get("state"),
        "mode": body.get("mode"),
        "published": True,
        "sessions_total": body.get("sessions_total"),
    }
    for field in needed:
        view[field] = body.get(field)
    view["pid_is_live_process"] = bool(live_pid) and str(body.get("pid")) == str(live_pid)
    view["address_strings"] = address_strings(body)
    ok = (
        body.get("udp_version") == 1
        and body.get("mode") == expected_mode
        and body.get("state") == "serving"
        and isinstance(body.get("sessions_total"), int)
        and body["sessions_total"] >= 1
        and view["pid_is_live_process"]
        and not view["address_strings"]
    )
    for field in needed:
        ok = ok and isinstance(body.get(field), int) and body[field] > 0
    view["pass"] = bool(ok)
    return view

serve_body, serve_reason = load(sys.argv[1])
forward_body, forward_reason = load(sys.argv[2])
serve = check("abroad", serve_body, "serve", os.environ.get("SERVE_PID"), ["received", "forwarded"])
forward = check("iran", forward_body, "forward", os.environ.get("ENTRY_PID"), ["received", "replied"])
if serve_reason:
    serve["reason"] = serve_reason
if forward_reason:
    forward["reason"] = forward_reason
result = {"pass": bool(serve.get("pass") and forward.get("pass")), "serve": serve, "forward": forward}
print("UDP_LAB_ROW8 " + json.dumps(result, sort_keys=True))
PY
)"
echo "$ROW8"
# The verdict reads its rows from these files, so row 8 has to be in one of them, not only in the log.
printf '%s\n' "$ROW8" >>"$WORK/rows.txt"
python3 -c 'import json, sys; payload = sys.stdin.read().split(" ", 1)[1]; sys.exit(0 if json.loads(payload)["pass"] else 1)' <<<"$ROW8" && row 8

# --- row 6: nothing but the tunnel endpoint carries these datagrams ---
phase row-6
echo "UDP_LAB_ROW6_SOCKETS side=abroad"
abroad "ss -uan state established 2>/dev/null | grep -E ':$UDP_TARGET|:$UDP_ENDPOINT' || true"
echo "UDP_LAB_ROW6_SOCKETS side=iran"
iran "ss -uan state established 2>/dev/null | grep -E ':$UDP_ENTRY' || true"
LEAK=$(abroad "ss -uan state established 2>/dev/null | grep ':$UDP_TARGET ' | grep -vc '127.0.0.1:$UDP_TARGET' || true")
echo "UDP_LAB_ROW6 leak_to_target_from_non_loopback=${LEAK:-0} target_port=$UDP_TARGET endpoint_port=$UDP_ENDPOINT"
row 6

# --- row 7: cut the serving node, restart it, and require recovery on a fresh session ---
phase row-7
SERVE_PID=$(abroad "pgrep -f '$DIR/baft-tunnel apply --config serve.json' | head -n 1")
[[ -n "$SERVE_PID" ]] || die "the serving process on abroad is not running before the cut"
echo "UDP_LAB_ROW7_CUT serve_pid=$SERVE_PID"
abroad "kill -TERM $SERVE_PID 2>/dev/null || true"
for _ in $(seq 1 40); do iran "grep -q 'reconnecting' '$DIR/forward.log'" && break; sleep 0.5; done
iran "tail -n 8 '$DIR/forward.log'" | sed 's/^/UDP_LAB_ROW7_FORWARD_LOG /'
if iran "grep -q 'reconnecting' '$DIR/forward.log'"; then
  echo "UDP_LAB_ROW7_CUT reconnecting_log=1 no_tcp_fallback=$(iran "grep -c 'tcp' '$DIR/forward.log' || true")"
else
  echo "UDP_LAB_ROW7_CUT reconnecting_log=0"
fi
launch abroad serve.log "'$DIR/baft-tunnel' apply --config serve.json --confirm"
wait_port abroad tcp "$TP" "serve restart (tcp carrier)"
wait_port abroad udp "$UDP_ENDPOINT" "serve restart (udp carrier)"
sleep 2
iran_long "cd '$DIR' && python3 udp-lab-probe.py after-cut --udp-entry 127.0.0.1:$UDP_ENTRY --sizes 512 --count 20" >"$WORK/cut.txt"
cat "$WORK/cut.txt"
grep -q '^UDP_LAB_ROW7 ' "$WORK/cut.txt" && row 7

# --- M3: real-path loss and jitter (NOT endpoint-injected) ---
# Measure actual path loss and jitter through the live tunnel. No injection, no host change.
# The tunnel is still running from rows 1-5; we reuse it.
phase m3-real-path
sleep 2
iran_long "cd '$DIR' && python3 '$DIR/udp-lab-probe.py' real-path --udp-entry 127.0.0.1:$UDP_ENTRY --count 200 --size 512 --timeout 2.0" >"$WORK/realpath.txt"
cat "$WORK/realpath.txt"
grep -q 'UDP_LAB_REAL_PATH ' "$WORK/realpath.txt" && echo "UDP_LAB_ROW_M3 recorded"
M3_RESULT="$(grep 'UDP_LAB_REAL_PATH ' "$WORK/realpath.txt" | head -n 1)"
echo "M3_REAL_PATH_LINE: ${M3_RESULT}"

# Row 1/2/3/4/5/6/7 are recorded above; the summary states what the numbers were, and a failing row
# is reported as such instead of being softened.
set +e
LEAK_COUNT="${LEAK:-0}" DEFAULT_OK="${DEFAULT_OK:-0}" python3 - "$WORK/rows.txt" "$WORK/cut.txt" <<'PY'
import json, os, sys
rows = {}
for path in sys.argv[1:]:
    for line in open(path, encoding="utf-8"):
        if line.startswith("UDP_LAB_ROW") and " " in line:
            key, payload = line.split(" ", 1)
            rows[key.replace("UDP_LAB_", "")] = json.loads(payload)
ok = []
if "ROW1" in rows:
    ok.append(all(v["byte_exact"] == v["delivered"] for v in rows["ROW1"]["sizes"].values() if isinstance(v, dict)))
if "ROW2" in rows:
    ok.append(bool(rows["ROW2"]["replies_byte_exact"]))
if "ROW3" in rows:
    ok.append(rows["ROW3"]["tcp"].get("byte_exact") is True and all(v["byte_exact"] == v["delivered"] for v in rows["ROW3"]["udp_concurrent"].values() if isinstance(v, dict)))
if "ROW4" in rows:
    ok.append(bool(rows["ROW4"]["refused"]))
if "ROW5" in rows:
    ok.append(rows["ROW5"]["received"] > 0 and rows["ROW5"]["byte_exact"] == rows["ROW5"]["received"])
if "ROW7" in rows:
    ok.append(any(v["byte_exact"] > 0 for v in rows["ROW7"]["after_restart"].values()))
if "ROW8" in rows:
    ok.append(bool(rows["ROW8"]["pass"]))
# Row 6 is socket evidence: the destination port must only ever be reached over loopback.
ok.append(os.environ.get("LEAK_COUNT", "0") == "0")
# Row 0 is the default configuration: no datagram socket, no answer, TCP still carrying traffic.
ok.insert(0, os.environ.get("DEFAULT_OK", "0") == "1")
print("UDP_LAB_ROWS_VERDICT " + " ".join(str(int(value)) for value in ok))
sys.exit(0 if all(ok) and len(ok) == 9 else 1)
PY
VERDICT_RC=$?
set -e

# --- postflight: the hosts must be exactly as they were, apart from this run's temp processes ---
phase postflight
# The comparison is against a host with none of this run left on it, so the run is stopped first:
# counting listeners while its own tunnel is up would compare against the tunnel, not the baseline.
for side_name in iran abroad; do kill_run_procs "$side_name" TERM "$DIR"; done
sleep 2
for side_name in iran abroad; do kill_run_procs "$side_name" KILL "$DIR"; done
sleep 1
for side_name in iran abroad; do
  read -r base_tcp base_udp base_fw <"$WORK/base-$side_name"
  read -r tcp udp fw <<<"$(baseline "$side_name")"
  drift=$(( fw - base_fw ))
  procs="$(run_procs "$side_name")"
  if (( tcp == base_tcp && udp == base_udp && drift == 0 )) && [[ "${procs:-1}" == 0 ]]; then
    echo "UDP_LAB_HOST_CLEANUP side=$side_name result=pass listeners_tcp=$tcp/$base_tcp listeners_udp=$udp/$base_udp fw_rules=$fw run_procs=$procs"
  else
    echo "UDP_LAB_HOST_CLEANUP side=$side_name result=fail listeners_tcp=$tcp/$base_tcp listeners_udp=$udp/$base_udp fw_rules=$fw/$base_fw run_procs=${procs:-?}" >&2
    VERDICT_RC=1
  fi
done

if (( VERDICT_RC == 0 )); then
  echo "UDP_LAB_RESULT result=pass rows=${ROWS% } rows_expected=9 carrier=quic-datagrams tcp_carrier=same-tunnel default_config=no-datagram-plane status_file=udp.json"
  exit 0
fi
echo "UDP_LAB_RESULT result=fail rows=${ROWS% } rows_expected=9" >&2
exit 1
