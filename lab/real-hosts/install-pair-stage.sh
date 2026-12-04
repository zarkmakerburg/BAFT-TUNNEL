#!/usr/bin/env bash
# Durable two-host install for the LAB pair, from one pinned build, and the reverse.
#
# Modes (INSTALL_PAIR_MODE):
#   install    - PKI on the runner (CA key never leaves it), the product's own `scripts/install.sh
#                --instance ... --node-key ... --register ...` on both hosts, PKI files and config in
#                /etc/baft-tunnel, both units started, then the installed-state facts are read with
#                the existing read-only inventory harness (lab/real-hosts/inventory-install-crl.sh)
#                and the product's `doctor` is run against the installed instance. Ends with the pair
#                stopped (units still installed and enabled) so the read-only Doctor workflow, which
#                refuses a pair with running BAFT units, can run next.
#   uninstall  - the documented path: stop, uninstall.sh --stop --purge-config --yes, remove the two
#                service accounts, then the same inventory harness must report the empty state.
#   inventory  - only the inventory harness (reads nothing else).
#   diagnose   - read-only: unit state, journal tail, the config's file paths and permissions, listening
#                sockets. No build, no write. Its output is short enough to be read whole.
#   template   - local only: build the throwaway PKI and both config files into a temp directory and
#                print their parsed facts. No host is contacted. Used by the workflow's self-test and
#                by hand before a run.
#
# Labels: an install run that completes prints INSTALL_PAIR_STATE=installed-stopped and
# INSTALL_PAIR_RESULT=pass. Nothing here is a product release, a production deployment or a
# throughput/latency claim.
set -Eeuo pipefail
umask 077

MODE="${INSTALL_PAIR_MODE:?Missing INSTALL_PAIR_MODE (install|uninstall|inventory|template)}"
INSTANCE="${INSTALL_PAIR_INSTANCE:-labpair}"
AGENT_PORT="${INSTALL_PAIR_AGENT_PORT:-18085}"
TUNNEL_PORT="${INSTALL_PAIR_TUNNEL_PORT:-18443}"
LOCAL_PORT="${INSTALL_PAIR_LOCAL_PORT:-18090}"
TARGET_PORT="${INSTALL_PAIR_TARGET_PORT:-18091}"
CA_DAYS="${INSTALL_PAIR_CA_DAYS:-365}"
CERT_DAYS="${INSTALL_PAIR_CERT_DAYS:-90}"
CRL_DAYS="${INSTALL_PAIR_CRL_DAYS:-30}"

case "$MODE" in install|uninstall|inventory|diagnose|template) ;; *) echo "unknown INSTALL_PAIR_MODE: $MODE" >&2; exit 2 ;; esac
[[ "$INSTANCE" =~ ^[A-Za-z0-9][A-Za-z0-9_-]{0,62}$ ]] || { echo 'invalid INSTANCE name' >&2; exit 2; }

LOCAL_TMP="$(mktemp -d)"
cleanup_local() { rm -rf "$LOCAL_TMP"; }
trap cleanup_local EXIT

# ---------------------------------------------------------------- template (no host contacted)
mkca() {  # dir cn
  local dir="$1" cn="$2"
  mkdir -p "$dir/newcerts"
  ( cd "$dir"; : > index.txt; echo 1000 > serial; echo 1000 > crlnumber
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
      -keyout ca.key -out ca.crt -days "$CA_DAYS" -sha256 -subj "/CN=$cn" \
      -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign,cRLSign' >/dev/null 2>&1
    cat > openssl.cnf <<CNF
[ ca ]
default_ca = CA_default
[ CA_default ]
database = $dir/index.txt
new_certs_dir = $dir/newcerts
certificate = $dir/ca.crt
private_key = $dir/ca.key
serial = $dir/serial
crlnumber = $dir/crlnumber
default_md = sha256
default_days = $CERT_DAYS
default_crl_days = $CRL_DAYS
policy = policy_any
copy_extensions = copy
[ policy_any ]
commonName = supplied
CNF
  )
}
issue() {  # dir name san
  local dir="$1" name="$2" san="$3"
  ( cd "$dir"
    openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
      -keyout "$name.key" -out "$name.csr" -subj "/CN=$name" >/dev/null 2>&1
    printf '[ %s_ext ]\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth,clientAuth\nsubjectAltName=%s\n' \
      "$name" "$san" >> openssl.cnf
    openssl ca -batch -notext -config openssl.cnf -extensions "${name}_ext" \
      -in "$name.csr" -out "$name.crt" -days "$CERT_DAYS" >/dev/null 2>&1 )
}
gencrl() { ( cd "$1"; openssl ca -gencrl -batch -config openssl.cnf -out ca.crl >/dev/null 2>&1 ); }
pin() { openssl x509 -in "$1" -outform DER | sha256sum | awk '{print $1}'; }
cert_end() { openssl x509 -in "$1" -noout -enddate | cut -d= -f2; }
crl_facts() {  # path -> lastupdate / nextupdate / number, one line
  openssl crl -in "$1" -noout -lastupdate -nextupdate -crlnumber 2>/dev/null | tr '\n' ' '
}

make_pki_and_configs() {  # outdir
  local out="$1" pki="$1/pki" entry exit_ names
  mkdir -p "$pki"
  mkca "$pki" "BAFT-TUNNEL LAB install-pair CA"
  issue "$pki" entry "DNS:entry.labpair,URI:urn:baft-tunnel:node:entry"
  issue "$pki" exit "DNS:exit.labpair,URI:urn:baft-tunnel:node:exit"
  gencrl "$pki"
  [[ "$(pin "$pki/entry.crt")" =~ ^[0-9a-f]{64}$ && "$(pin "$pki/exit.crt")" =~ ^[0-9a-f]{64}$ ]] ||
    { echo 'could not compute certificate pins' >&2; exit 1; }
  python3 - "$out" "$INSTANCE" "$LOCAL_PORT" "$TUNNEL_PORT" "$TARGET_PORT" \
    "${LAB_ABROAD_HOST:-203.0.113.10}" "$(pin "$pki/entry.crt")" "$(pin "$pki/exit.crt")" <<'PYCFG'
import json, sys
out, inst, local_port, tunnel_port, target_port, abroad, entry_pin, exit_pin = sys.argv[1:]
pki = "/etc/baft-tunnel/pki"
common = {"tunnel_id": inst, "engine": "tcp-tls", "direction": "direct", "max_streams": 8,
          "ca": f"{pki}/ca.crt", "crl": f"{pki}/ca.crl", "key_credential": "node-key"}
fwd = dict(common, mode="forward", listen=f"127.0.0.1:{local_port}",
           remote=f"{abroad}:{tunnel_port}", server_name="exit.labpair",
           local_id="entry", peer_id="exit", peer_fingerprint=exit_pin,
           cert=f"{pki}/node.crt")
# server_name is a forward-only key: a serve config carrying it is rejected outright by the
# parser ("unknown field"), and the unit then exits 1 on every restart.
srv = dict(common, mode="serve", listen=f"0.0.0.0:{tunnel_port}",
           target=f"127.0.0.1:{target_port}",
           local_id="exit", peer_id="entry", peer_fingerprint=entry_pin,
           cert=f"{pki}/node.crt")
json.dump(fwd, open(f"{out}/forward.json", "w")); json.dump(srv, open(f"{out}/serve.json", "w"))
PYCFG
}

if [[ "$MODE" == template ]]; then
  make_pki_and_configs "$LOCAL_TMP"
  echo "TEMPLATE_CA_END=$(cert_end "$LOCAL_TMP/pki/ca.crt")"
  echo "TEMPLATE_ENTRY_END=$(cert_end "$LOCAL_TMP/pki/entry.crt")"
  echo "TEMPLATE_EXIT_END=$(cert_end "$LOCAL_TMP/pki/exit.crt")"
  echo "TEMPLATE_CRL=$(crl_facts "$LOCAL_TMP/pki/ca.crl")"
  python3 - "$LOCAL_TMP/forward.json" "$LOCAL_TMP/serve.json" <<'PYVAL'
import json, sys
fwd, srv = (json.load(open(p)) for p in sys.argv[1:3])
for name, doc in (("forward", fwd), ("serve", srv)):
    assert "key" not in doc and doc["key_credential"] == "node-key", name
    assert doc["cert"] == "/etc/baft-tunnel/pki/node.crt" and doc["crl"].endswith("ca.crl"), name
    assert doc["direction"] == "direct" and doc["engine"] == "tcp-tls", name
print("TEMPLATE_CONFIG=valid forward_mode=%s serve_mode=%s" % (fwd["mode"], srv["mode"]))
PYVAL
  exit 0
fi

# ---------------------------------------------------------------- host plumbing
: "${LAB_IRAN_HOST:?Missing LAB_IRAN_HOST}"
: "${LAB_ABROAD_HOST:?Missing LAB_ABROAD_HOST}"
: "${LAB_SSH_PRIVATE_KEY:?Missing LAB_SSH_PRIVATE_KEY}"
: "${LAB_SSH_KNOWN_HOSTS:?Missing LAB_SSH_KNOWN_HOSTS}"

validate_ip() { python3 - "$1" <<'PYIP'
import ipaddress, sys
ipaddress.ip_address(sys.argv[1])
PYIP
}
validate_user() { [[ "$1" =~ ^[A-Za-z_][A-Za-z0-9_.-]*[$]?$ ]]; }
validate_port() { [[ "$1" =~ ^[0-9]{1,5}$ ]] && (( 10#$1 >= 1 && 10#$1 <= 65535 )); }
for v in "$LAB_IRAN_HOST" "$LAB_ABROAD_HOST"; do validate_ip "$v"; done
[[ "$LAB_IRAN_HOST" != "$LAB_ABROAD_HOST" ]] || { echo 'LAB hosts must differ' >&2; exit 2; }
[[ "$LAB_ABROAD_HOST" != *:* && "$LAB_IRAN_HOST" != *:* ]] || { echo 'LAB hosts must be IPv4' >&2; exit 2; }

IRAN_USER="${LAB_IRAN_SSH_USER:-root}"
ABROAD_USER="${LAB_ABROAD_SSH_USER:-root}"
IRAN_PORT="${LAB_IRAN_SSH_PORT:-22}"
ABROAD_PORT="${LAB_ABROAD_SSH_PORT:-22}"
validate_user "$IRAN_USER" && validate_user "$ABROAD_USER" || { echo 'invalid LAB SSH user' >&2; exit 2; }
validate_port "$IRAN_PORT" && validate_port "$ABROAD_PORT" || { echo 'invalid LAB SSH port' >&2; exit 2; }

RUN_ID="${GITHUB_RUN_ID:-$$}"
[[ "$RUN_ID" =~ ^[0-9]+$ ]] || { echo 'invalid run id' >&2; exit 2; }
REMOTE_BASE="/opt/baft-install-pair-$RUN_ID"

SSH_KEY="$LOCAL_TMP/id_ed25519"
KNOWN_HOSTS="$LOCAL_TMP/known_hosts"
install -m 600 /dev/null "$SSH_KEY"
printf '%s\n' "$LAB_SSH_PRIVATE_KEY" > "$SSH_KEY"
printf '%s\n' "$LAB_SSH_KNOWN_HOSTS" > "$KNOWN_HOSTS"
chmod 600 "$KNOWN_HOSTS"
unset LAB_SSH_PRIVATE_KEY LAB_SSH_KNOWN_HOSTS

host_for() { [[ "$1" == iran ]] && printf '%s' "$LAB_IRAN_HOST" || printf '%s' "$LAB_ABROAD_HOST"; }
user_for() { [[ "$1" == iran ]] && printf '%s' "$IRAN_USER" || printf '%s' "$ABROAD_USER"; }
port_for() { [[ "$1" == iran ]] && printf '%s' "$IRAN_PORT" || printf '%s' "$ABROAD_PORT"; }

ssh_host() {
  local side="$1" command="$2"
  ssh -i "$SSH_KEY" -p "$(port_for "$side")" -o BatchMode=yes -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$KNOWN_HOSTS" \
    -o GlobalKnownHostsFile=/dev/null -o ConnectTimeout=15 -o ServerAliveInterval=10 \
    -o ServerAliveCountMax=3 -o LogLevel=ERROR "$(user_for "$side")@$(host_for "$side")" "$command"
}
copy_to_host() {
  local side="$1"; shift
  scp -i "$SSH_KEY" -P "$(port_for "$side")" -o BatchMode=yes -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$KNOWN_HOSTS" \
    -o GlobalKnownHostsFile=/dev/null -o ConnectTimeout=15 -o LogLevel=ERROR \
    "$@" "$(user_for "$side")@$(host_for "$side"):$REMOTE_BASE/"
}

tunnel_unit="baft-tunnel@$INSTANCE.service"
agent_unit="baft-tunnel-agent@$INSTANCE.service"

# The root-only staging directory holds a private key until install.sh has copied it into the
# instance credential; never leave it behind, including on a failed run.
cleanup_remote_staging() {
  local rc=$?
  trap - EXIT
  if (( rc != 0 )); then
    # GitHub keeps a failing step's log, but a 20k-character window is all a reader can see here; put the
    # host-side reason in the annotations, where it is short and survives. No key material is printed:
    # unit state, the last journal lines, and file names/modes only.
    local side diag
    for side in iran abroad; do
      diag="$(ssh_host "$side" "{ systemctl --no-legend status '$tunnel_unit' 2>&1 | head -n 5; \
        journalctl -n 200 --no-pager -u '$tunnel_unit' -u '$agent_unit' 2>&1 | grep -v 'systemd\[' | tail -n 10; \
        ls -l /etc/baft-tunnel /etc/baft-tunnel/pki 2>&1 | head -n 12; }" 2>&1 | tr '\n' '|' | tr -s ' ' || true)"
      echo "::error::INSTALL_PAIR_DIAG side=$side ${diag:0:1800}"
    done
  fi
  if [[ "${INSTALL_PAIR_KEEP_STAGING:-0}" != 1 ]]; then
    for side in iran abroad; do
      ssh_host "$side" "rm -rf '$REMOTE_BASE'" >/dev/null 2>&1 || true
    done
  fi
  cleanup_local
  exit "$rc"
}
trap cleanup_remote_staging EXIT

run_inventory() {
  LAB_IRAN_HOST="$LAB_IRAN_HOST" LAB_ABROAD_HOST="$LAB_ABROAD_HOST" \
  LAB_IRAN_SSH_USER="$IRAN_USER" LAB_ABROAD_SSH_USER="$ABROAD_USER" \
  LAB_IRAN_SSH_PORT="$IRAN_PORT" LAB_ABROAD_SSH_PORT="$ABROAD_PORT" \
  SSH_KEY_FILE="$SSH_KEY" SSH_KNOWN_HOSTS_FILE="$KNOWN_HOSTS" \
    bash "$(dirname "$0")/inventory-install-crl.sh"
}

inventory_side_line() {  # prints one side's LAB_INVENTORY line; fails when the harness printed none
  local out="$1" side="$2" line
  line="$(printf '%s\n' "$out" | grep "^LAB_INVENTORY side=$side " || true)"
  [[ -n "$line" ]] || { echo "inventory has no line for $side" >&2; return 1; }
  printf '%s\n' "$line"
}
# Every fact is checked per side, so a half-purged pair is diagnosed and finished per side instead
# of being refused as a whole. An installed side must show real dates, not just the flags.
inventory_side_installed() {
  local out="$1" side="$2" line
  line="$(inventory_side_line "$out" "$side")" || return 1
  printf '%s\n' "$line" | grep -q 'units=.*installed=yes agent_user=yes ' ||
    { echo "inventory does not show an installed host for $side" >&2; return 1; }
  printf '%s\n' "$line" | grep -Eq 'ca_cert_end=[A-Za-z]{3} +[0-9]{1,2} [0-9]{2}:[0-9]{2}:[0-9]{2} [0-9]{4}' ||
    { echo "inventory does not show a CA certificate end date for $side" >&2; return 1; }
  printf '%s\n' "$line" | grep -Eq 'node_cert_end=[A-Za-z]{3} +[0-9]{1,2} [0-9]{2}:[0-9]{2}:[0-9]{2} [0-9]{4}' ||
    { echo "inventory does not show a node certificate end date for $side" >&2; return 1; }
  printf '%s\n' "$line" | grep -Eq 'crl=present crl_lastupdate=[A-Za-z]{3} +[0-9]{1,2} .*crl_nextupdate=[A-Za-z]{3} +[0-9]{1,2} .*crl_number=0x' ||
    { echo "inventory does not show a CRL lastUpdate/nextUpdate/number for $side" >&2; return 1; }
}
inventory_side_empty() {
  local out="$1" side="$2" line
  line="$(inventory_side_line "$out" "$side")" || return 1
  printf '%s\n' "$line" | grep -q 'units=none installed=no agent_user=no conf=none ' &&
    printf '%s\n' "$line" | grep -q 'crl=absent'
}
inventory_empty() {  # fails when the inventory does not show the empty state on both hosts
  local out="$1" side
  for side in iran abroad; do
    inventory_side_empty "$out" "$side" ||
      { echo "inventory does not show an empty host for $side" >&2; return 1; }
  done
}
inventory_installed() {  # fails when the inventory does not show an installed pair
  local out="$1" side
  for side in iran abroad; do
    inventory_side_installed "$out" "$side" || return 1
  done
}

if [[ "$MODE" == inventory ]]; then
  out="$(run_inventory)"; printf '%s\n' "$out"
  inventory_installed "$out"
  echo 'INSTALL_PAIR_RESULT=inventory-installed'
  exit 0
fi

if [[ "$MODE" == diagnose ]]; then
  # Summary first, so both sides are readable even when a job log is long, then the detail.
  for side in iran abroad; do
    ssh_host "$side" "set -u
      printf 'DIAG_SUMMARY side=$side tunnel=%s/%s agent=%s/%s conf=%s pki=%s crl=%s listen=%s\n' \
        \"\$(systemctl is-active '$tunnel_unit' 2>/dev/null)\" \"\$(systemctl is-enabled '$tunnel_unit' 2>/dev/null)\" \
        \"\$(systemctl is-active '$agent_unit' 2>/dev/null)\" \"\$(systemctl is-enabled '$agent_unit' 2>/dev/null)\" \
        \"\$(test -f /etc/baft-tunnel/$INSTANCE.json && echo yes || echo no)\" \
        \"\$(test -d /etc/baft-tunnel/pki && echo yes || echo no)\" \
        \"\$(test -f /etc/baft-tunnel/pki/ca.crl && echo yes || echo no)\" \
        \"\$(ss -lntH 2>/dev/null | awk '{print \$4}' | grep -cE ':($TUNNEL_PORT|$LOCAL_PORT)\$' || true)\"
    " || echo "DIAG_SUMMARY side=$side unreachable"
  done
  # The failing side first: a healthy side's journal is chatty enough to push the reason out of the window.
  for side in abroad iran; do
    echo "--- diagnose side=$side (read-only) ---"
    ssh_host "$side" "set -u
      echo 'FILES'; ls -l /etc/baft-tunnel/pki 2>&1 | tail -n 3; ls -l /etc/baft-tunnel/$INSTANCE.json 2>&1
      echo 'CONFIG_KEYS'; tr ',' '\n' < /etc/baft-tunnel/$INSTANCE.json 2>&1 | head -n 18
      echo 'UNIT_RESULT'; systemctl show -p Result -p ExecMainStatus '$tunnel_unit' 2>&1 | head -n 3; systemctl show -p Result -p ExecMainStatus '$agent_unit' 2>&1 | head -n 3
      echo 'EXEC'; systemctl show -p ExecStart '$tunnel_unit' 2>&1 | tr ';' '\n' | grep -E 'path=|argv' | head -n 4
      echo 'JOURNAL_APP'; journalctl -n 300 --no-pager -u '$tunnel_unit' -u '$agent_unit' 2>&1 | grep -v 'systemd\[' | tail -n 10
      echo 'BINARY'; ls -l /usr/local/bin/baft-tunnel 2>&1 | head -n 2; /usr/local/bin/baft-tunnel --version 2>&1 | head -n 2
      echo 'STATE_DIR'; ls -ld /var/lib/baft-tunnel /run/baft-tunnel 2>&1 | head -n 4
      echo 'SOCKETS'; ss -ltnH 2>/dev/null | awk '{print \$4}' | grep -E ':($TUNNEL_PORT|$LOCAL_PORT|$AGENT_PORT)\$' || true
    " || { echo "diagnose failed for $side" >&2; exit 1; }
  done
  echo 'INSTALL_PAIR_RESULT=diagnosed'
  exit 0
fi

# ---------------------------------------------------------------- preconditions
if [[ "$MODE" == install ]]; then
  : "${CANDIDATE_SHA:?Missing CANDIDATE_SHA}"
  : "${CANDIDATE_BINARY:?Missing CANDIDATE_BINARY}"
  [[ "$CANDIDATE_SHA" =~ ^[0-9a-f]{40}$ ]] || { echo 'CANDIDATE_SHA must be 40 lowercase hex' >&2; exit 2; }
  [[ -f "$CANDIDATE_BINARY" && ! -L "$CANDIDATE_BINARY" && -s "$CANDIDATE_BINARY" ]] ||
    { echo 'CANDIDATE_BINARY is missing, empty or a symlink' >&2; exit 2; }
  (( $(wc -c < "$CANDIDATE_BINARY") <= 104857600 )) || { echo 'candidate binary exceeds 100 MiB' >&2; exit 2; }
  CANDIDATE_BINARY_SHA256="$(sha256sum "$CANDIDATE_BINARY" | awk '{print $1}')"
  [[ "$CANDIDATE_BINARY_SHA256" =~ ^[0-9a-f]{64}$ ]] || { echo 'could not hash the candidate binary' >&2; exit 2; }
  echo "INSTALL_PAIR_CANDIDATE sha=$CANDIDATE_SHA binary_sha256=$CANDIDATE_BINARY_SHA256 instance=$INSTANCE"
fi

for side in iran abroad; do
  ssh_host "$side" "set -eu
    test \$(id -u) -eq 0
    for c in systemctl useradd runuser curl ss python3 openssl timeout; do command -v \$c >/dev/null; done
    test \"\$(uname -m)\" = x86_64
    . /etc/os-release; echo \"HOST_PLATFORM side=$side os=\$PRETTY_NAME systemd=\$(systemctl --version | awk 'NR==1{print \$2}')\"
    test -d /opt && test ! -L /opt && test \$(stat -c '%U:%G' /opt) = root:root
    findmnt -n -o OPTIONS --target /opt | grep -q noexec && { echo '/opt is noexec' >&2; exit 2; } || true
  "
done

# Guard against a different installation sharing the two service identities. Install only: taking
# our own instance away again must not be blocked by what else is on the host.
# The unit names are compared as whole fields: the shell glob 'baft-tunnel@*.service' also matches
# the template 'baft-tunnel@.service' that install.sh itself drops, and a substring grep for our
# instance would then report our own template as a foreign installation.
if [[ "$MODE" == install ]]; then
  for side in iran abroad; do
    ssh_host "$side" "set -eu
      others=\$(systemctl list-unit-files --no-legend 'baft-tunnel@*.service' 'baft-tunnel-agent@*.service' 2>/dev/null |
        awk -v own='$tunnel_unit' -v own_agent='$agent_unit' '\$1 != \"baft-tunnel@.service\" && \$1 != \"baft-tunnel-agent@.service\" && \$1 != own && \$1 != own_agent' || true)
      if [ -n \"\$others\" ]; then echo \"foreign BAFT units present on \$HOSTNAME\" >&2; echo \"\$others\" >&2; exit 3; fi
    " || { echo "another BAFT-TUNNEL installation exists on $side; refusing to share service identities" >&2; exit 3; }
  done
fi

if [[ "$MODE" == install ]]; then
  for side in iran abroad; do
    ssh_host "$side" "set -eu
      ! systemctl is-active --quiet '$tunnel_unit'
      ! systemctl is-active --quiet '$agent_unit'
      test ! -e /etc/baft-tunnel || { echo 'config directory already exists on '\$HOSTNAME >&2; exit 3; }
    " || { echo "$side is not clean: an installation already exists" >&2; exit 3; }
  done
fi

# ---------------------------------------------------------------- install
if [[ "$MODE" == install ]]; then
  echo '--- throwaway LAB PKI (CA key stays on the runner) ---'
  PKI_DIR="$LOCAL_TMP/new"; make_pki_and_configs "$PKI_DIR"
  echo "PKI_CA_END=$(cert_end "$PKI_DIR/pki/ca.crt")"
  echo "PKI_ENTRY_END=$(cert_end "$PKI_DIR/pki/entry.crt")"
  echo "PKI_EXIT_END=$(cert_end "$PKI_DIR/pki/exit.crt")"
  echo "PKI_CRL $(crl_facts "$PKI_DIR/pki/ca.crl")"

  echo '--- operator package (product scripts and units, no tests) ---'
  ( cd "$(dirname "$0")/../.." && tar -czf "$LOCAL_TMP/pkg.tgz" scripts/*.sh scripts/pki/*.sh systemd )
  cp "$CANDIDATE_BINARY" "$LOCAL_TMP/baft-tunnel"

  # Iran is the forward node (entry); abroad is the serve node (exit).
  for side in iran abroad; do
    [[ "$side" == iran ]] && node=entry cfg=forward.json || { node=exit; cfg=serve.json; }
    ssh_host "$side" "install -d -m 0700 '$REMOTE_BASE' && test \$(stat -c '%U:%G:%a' '$REMOTE_BASE') = root:root:700" || true
    copy_to_host "$side" "$LOCAL_TMP/baft-tunnel" "$LOCAL_TMP/pkg.tgz" \
      "$PKI_DIR/pki/$node.key" "$PKI_DIR/pki/$node.crt" "$PKI_DIR/pki/ca.crt" "$PKI_DIR/pki/ca.crl" \
      "$PKI_DIR/$cfg"
    remote_sha="$(ssh_host "$side" "sha256sum '$REMOTE_BASE/baft-tunnel' | cut -d' ' -f1")"
    [[ "$remote_sha" == "$CANDIDATE_BINARY_SHA256" ]] ||
      { echo "binary digest mismatch on $side: expected $CANDIDATE_BINARY_SHA256 got $remote_sha" >&2; exit 1; }
    echo "INSTALL_BINARY_VERIFIED side=$side sha256=$remote_sha"

    ssh_host "$side" "set -eu
      mkdir -p '$REMOTE_BASE/pkg'
      tar -xzf '$REMOTE_BASE/pkg.tgz' -C '$REMOTE_BASE/pkg'
      chmod 0700 '$REMOTE_BASE'
      # One step: binary + template unit + credential + agent service and root control helper.
      bash '$REMOTE_BASE/pkg/scripts/install.sh' --binary '$REMOTE_BASE/baft-tunnel' \
        --instance '$INSTANCE' --node-key '$REMOTE_BASE/$node.key' \
        --register '$INSTANCE' --agent-listen 127.0.0.1:$AGENT_PORT
      # PKI files at the documented installed layout (install.sh created pki as root:baft-tunnel 0750).
      install -d -o root -g baft-tunnel -m 0750 /etc/baft-tunnel/pki
      install -o root -g root -m 0644 '$REMOTE_BASE/$node.crt' /etc/baft-tunnel/pki/node.crt
      install -o root -g root -m 0644 '$REMOTE_BASE/ca.crt' /etc/baft-tunnel/pki/ca.crt
      install -o root -g root -m 0644 '$REMOTE_BASE/ca.crl' /etc/baft-tunnel/pki/ca.crl
      install -o root -g baft-tunnel -m 0640 '$REMOTE_BASE/$cfg' /etc/baft-tunnel/$INSTANCE.json
      # The staging key is not needed any more: the credential is root-only under /etc/baft-tunnel.
      rm -f '$REMOTE_BASE/$node.key' '$REMOTE_BASE/$cfg' '$REMOTE_BASE/$node.crt' '$REMOTE_BASE/ca.crt' '$REMOTE_BASE/ca.crl'
      chmod 0750 /etc/baft-tunnel
      test \"\$(stat -c '%U:%G:%a' /etc/baft-tunnel/$INSTANCE.json)\" = 'root:baft-tunnel:640'
      test \"\$(stat -c '%U:%G:%a' /etc/baft-tunnel/credentials/$INSTANCE/node-key)\" = 'root:root:600'
      test \"\$(stat -c '%U:%G:%a' /etc/baft-tunnel/pki/ca.crl)\" = 'root:root:644'
    "
    # Validate with the product itself before any unit is started: parse + identities + TLS
    # material + the credential, resolved from the installed credential directory exactly as the
    # unit will resolve it. A bad template fails here with the parser's own message instead of a
    # silent restart loop whose reason only surfaces in the journal.
    ssh_host "$side" "set -eu
      CREDENTIALS_DIRECTORY=/etc/baft-tunnel/credentials/$INSTANCE \
        /usr/local/bin/baft-tunnel config validate --config /etc/baft-tunnel/$INSTANCE.json
    "
    echo "CONFIG_VALIDATED side=$side"
    echo "INSTALL_DONE side=$side"
  done

  echo '--- start the pair (abroad serve first, then iran forward) ---'
  ssh_host abroad "systemctl daemon-reload; systemctl enable --now '$tunnel_unit'"
  ssh_host iran "systemctl daemon-reload; systemctl enable --now '$tunnel_unit'"
  wait_listener() {
    local side="$1" port="$2" attempt
    for attempt in $(seq 1 30); do
      if ssh_host "$side" "ss -lntH 'sport = :$port' | grep -q LISTEN"; then
        echo "LISTEN_OK side=$side port=$port"
        return 0
      fi
      sleep 1
    done
    echo "listener did not come up: side=$side port=$port" >&2
    ssh_host "$side" "systemctl status '$tunnel_unit' --no-pager -l || true; journalctl -n 60 -u '$tunnel_unit' --no-pager || true" >&2 || true
    return 1
  }
  wait_listener abroad "$TUNNEL_PORT"
  wait_listener iran "$LOCAL_PORT"
  for side in iran abroad; do
    ssh_host "$side" "systemctl is-enabled --quiet '$tunnel_unit'; systemctl is-active --quiet '$tunnel_unit'; systemctl is-active --quiet '$agent_unit'"
    echo "UNIT_OK side=$side tunnel=$(ssh_host "$side" "systemctl is-active '$tunnel_unit'") agent=$(ssh_host "$side" "systemctl is-active '$agent_unit'")"
  done

  echo '--- product doctor against the installed instance ---'
  for side in iran abroad; do
    out="$(ssh_host "$side" "runuser -u baft-tunnel -- /usr/local/bin/baft-tunnel doctor --config /etc/baft-tunnel/$INSTANCE.json --network --json 2>/dev/null; echo DOCTOR_RC=\$?")"
    json="${out%DOCTOR_RC=*}"; rc="${out##*DOCTOR_RC=}"
    echo "INSTALLED_DOCTOR side=$side rc=$rc"
    printf '%s' "$json" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
for c in doc["checks"]:
    print(f"INSTALLED_CHECK side=%s id=%s status=%s" % (sys.argv[1], c["id"], c["status"]))
' "$side"
    printf '%s' "$json" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
status = {c["id"]: c["status"] for c in doc["checks"]}
required = ["config.parse", "config.validate", "tls.ca", "tls.crl", "tls.cert", "node.identity"]
bad = {k: status.get(k, "absent") for k in required if status.get(k) != "PASS"}
if bad:
    print("installed doctor check not PASS on %s: %s" % (sys.argv[1], bad), file=sys.stderr)
    sys.exit(1)
' "$side"
    # The key is a systemd credential, so key.permissions is reported as not-checked here rather than
    # PASS; the read-only Doctor workflow covers that check on its own configuration.
    printf '%s' "$json" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
k = {c["id"]: c["status"] for c in doc["checks"]}.get("key.permissions", "absent")
print(f"INSTALLED_KEY_CREDENTIAL side=%s key.permissions=%s" % (sys.argv[1], k))
' "$side"
  done

  echo '--- installed state through the existing read-only inventory harness ---'
  inv="$(run_inventory)"; printf '%s\n' "$inv"
  inventory_installed "$inv"

  echo '--- stop the pair for the read-only Doctor workflow (units stay installed and enabled) ---'
  for side in iran abroad; do
    ssh_host "$side" "
      # install.sh enables a path unit per operation. A path unit keeps re-triggering its service while
      # the watched file exists (the agent path unit fires as soon as the config is in place), so a
      # service-only stop lets the pair come back up and the read-only Doctor then refuses to run
      # beside a live installation. Stop the instance path units first, then the services.
      systemctl stop 'baft-tunnel-*@$INSTANCE.path' 'baft-tunnel-control-*@$INSTANCE.path' 2>/dev/null || true
      systemctl stop '$tunnel_unit' '$agent_unit' 2>/dev/null || true
      for u in \$(systemctl list-units --type=service --state=running --no-legend 'baft-tunnel-control-*' | awk '{print \$1}'); do systemctl stop \"\$u\" 2>/dev/null || true; done
      sleep 1
      ! systemctl is-active --quiet '$tunnel_unit'
      ! systemctl is-active --quiet '$agent_unit'
      running=\$(systemctl list-units --type=service --state=running --no-legend 'baft-tunnel@*.service' 'baft-tunnel-agent@*.service' 'baft-tunnel-control-*.service' | awk '{print \$1}')
      if [ -n \"\$running\" ]; then
        echo 'BAFT units are still running after the stop; the read-only Doctor cannot run here' >&2
        printf '%s\n' \"\$running\" >&2
        exit 1
      fi
      rm -rf '/run/baft-tunnel/$INSTANCE'
      test -f /etc/systemd/system/baft-tunnel@.service
      test -f /etc/systemd/system/baft-tunnel-agent@.service
    "
    echo "PAIR_STOPPED side=$side installed=$(ssh_host "$side" "systemctl is-enabled '$tunnel_unit' 2>/dev/null || echo unknown")"
  done
  ssh_host iran "rm -rf '$REMOTE_BASE'" || true
  ssh_host abroad "rm -rf '$REMOTE_BASE'" || true
  echo 'INSTALL_PAIR_STATE=installed-stopped'
  echo "INSTALL_PAIR_RESULT=pass sha=$CANDIDATE_SHA binary_sha256=$CANDIDATE_BINARY_SHA256 instance=$INSTANCE"
  exit 0
fi

# ---------------------------------------------------------------- uninstall
echo '--- inventory before uninstall (each host must be installed or already empty) ---'
before="$(run_inventory)"; printf '%s\n' "$before"
# Removal is per side. A side that was already purged is skipped rather than treated as an error:
# an uninstall that stopped halfway (reporting is not atomic across two hosts) has to be finishable,
# and demanding a fully installed pair there would strand the remaining host for good.
uninstall_sides=()
for side in iran abroad; do
  if inventory_side_installed "$before" "$side"; then
    uninstall_sides+=("$side")
  elif inventory_side_empty "$before" "$side"; then
    echo "UNINSTALL_SKIP side=$side reason=already-empty"
  else
    echo "refusing to uninstall: inventory for $side is neither a verified install nor a verified empty host" >&2
    exit 3
  fi
done
if ((${#uninstall_sides[@]} == 0)); then
  echo 'INSTALL_PAIR_STATE=empty'
  echo 'INSTALL_PAIR_RESULT=pass-uninstalled'
  exit 0
fi

( cd "$(dirname "$0")/../.." && tar -czf "$LOCAL_TMP/pkg.tgz" scripts/*.sh scripts/pki/*.sh systemd )
for side in "${uninstall_sides[@]}"; do
  ssh_host "$side" "install -d -m 0700 '$REMOTE_BASE'" || true
  copy_to_host "$side" "$LOCAL_TMP/pkg.tgz"
  ssh_host "$side" "set -eu
    mkdir -p '$REMOTE_BASE/pkg'; tar -xzf '$REMOTE_BASE/pkg.tgz' -C '$REMOTE_BASE/pkg'
    systemctl disable --now '$tunnel_unit' 2>/dev/null || true
    systemctl disable --now '$agent_unit' 2>/dev/null || true
    bash '$REMOTE_BASE/pkg/scripts/install-agent-control.sh' --remove --instance '$INSTANCE' >/dev/null 2>&1 || true
    bash '$REMOTE_BASE/pkg/scripts/uninstall.sh' --stop --purge-config --yes
    systemctl reset-failed 'baft-tunnel*' 2>/dev/null || true
    systemctl daemon-reload
    # Documented final step: the service accounts are retained by uninstall.sh, so the runbook
    # removes them itself once no BAFT unit remains.
    if systemctl list-unit-files --no-legend 'baft-tunnel*' | grep -q .; then echo 'unit files remain; keeping accounts' >&2; exit 4; fi
    userdel baft-tunnel-agent 2>/dev/null || true
    groupdel baft-tunnel-agent 2>/dev/null || true
    userdel baft-tunnel 2>/dev/null || true
    groupdel baft-tunnel 2>/dev/null || true
    rm -rf '$REMOTE_BASE'
    ! id baft-tunnel >/dev/null 2>&1
    ! id baft-tunnel-agent >/dev/null 2>&1
    test ! -e /etc/baft-tunnel
    test ! -e /usr/local/bin/baft-tunnel
  "
  echo "UNINSTALL_DONE side=$side"
done

echo '--- inventory after uninstall (must show the empty state) ---'
after="$(run_inventory)"; printf '%s\n' "$after"
inventory_empty "$after" || { echo 'pair is not back to the empty state' >&2; exit 1; }
echo 'INSTALL_PAIR_STATE=empty'
echo 'INSTALL_PAIR_RESULT=pass-uninstalled'
