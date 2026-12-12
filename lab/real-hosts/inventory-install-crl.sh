#!/usr/bin/env bash
# Read-only two-host LAB inventory: what is installed, and what the TLS material says about
# certificate and CRL expiry.
#
# Why: the Doctor LAB harness requires installed tunnel units, so on a clean pair it exits before it
# can report anything (run 46400114379: `id: 'baft-tunnel': no such user`). The CRL question — is the
# LAB material near expiry? — has to be answerable without installing, restarting or writing anything.
#
# Each host is read over SSH and only these facts are printed:
#   - the tunnel unit names that exist, and whether the service users exist;
#   - the file names in /etc/baft-tunnel (names and modes only, never contents);
#   - `notBefore`/`notAfter` of the CA and node certificates, and `lastUpdate`/`nextUpdate` plus the
#     CRL number of the CRL, read with `openssl` on the host.
# It never writes a file, never changes a unit, never touches the firewall and never prints key
# material: `openssl` is asked for dates and the CRL number, not for PEM.
set -Eeuo pipefail
umask 077

: "${SSH_KEY_FILE:?Set SSH_KEY_FILE to the dedicated BAFT-TUNNEL LAB private key}"
: "${SSH_KNOWN_HOSTS_FILE:?Set SSH_KNOWN_HOSTS_FILE to pinned host keys for both hosts}"
: "${LAB_IRAN_HOST:?Missing LAB_IRAN_HOST}"
: "${LAB_ABROAD_HOST:?Missing LAB_ABROAD_HOST}"

[[ "$LAB_IRAN_HOST" != "$LAB_ABROAD_HOST" ]] || { echo 'LAB hosts must differ' >&2; exit 2; }
validate_user() { [[ "$1" =~ ^[A-Za-z_][A-Za-z0-9_.-]*[$]?$ ]]; }
validate_port() { [[ "$1" =~ ^[0-9]{1,5}$ ]] && (( 10#$1 >= 1 && 10#$1 <= 65535 )); }
IRAN_USER="${LAB_IRAN_SSH_USER:-root}"
ABROAD_USER="${LAB_ABROAD_SSH_USER:-root}"
IRAN_PORT="${LAB_IRAN_SSH_PORT:-22}"
ABROAD_PORT="${LAB_ABROAD_SSH_PORT:-22}"
validate_user "$IRAN_USER" && validate_user "$ABROAD_USER" || { echo 'invalid SSH user' >&2; exit 2; }
validate_port "$IRAN_PORT" && validate_port "$ABROAD_PORT" || { echo 'invalid SSH port' >&2; exit 2; }
[[ -f "$SSH_KEY_FILE" && ! -L "$SSH_KEY_FILE" && -r "$SSH_KEY_FILE" ]] || {
  echo 'SSH key must be a readable regular file' >&2; exit 2
}
[[ -f "$SSH_KNOWN_HOSTS_FILE" && -s "$SSH_KNOWN_HOSTS_FILE" && ! -L "$SSH_KNOWN_HOSTS_FILE" ]] || {
  echo 'known_hosts must be a readable, non-empty regular file' >&2; exit 2
}
# The host directory is the product's own config directory. It is a parameter only so the parser can
# be exercised locally against throwaway PKI material; the workflow never overrides it.
CONF_DIR="${BAFT_INVENTORY_CONF_DIR:-/etc/baft-tunnel}"
[[ "$CONF_DIR" = /* && "$CONF_DIR" != *$'\n'* ]] || { echo 'config directory must be an absolute single-line path' >&2; exit 2; }

# This script runs on the host. It is a fixed string, sent over ssh stdin, so nothing from the
# environment is interpolated into it.
read -r -d '' REMOTE_INVENTORY <<'REMOTE' || true
set -eu
conf_dir=${1:?missing config directory}
now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
units=$(systemctl list-unit-files --no-legend 'baft-tunnel*.service' 2>/dev/null | awk '{print $1}' | paste -sd, -)
[ -n "$units" ] || units=none
installed=no
if [ -f /usr/local/bin/baft-tunnel ] && [ -x /usr/local/bin/baft-tunnel ]; then installed=yes; fi
tunnel_user=no
if id baft-tunnel >/dev/null 2>&1; then tunnel_user=yes; fi
# Report only fixed product path labels and systemd unit types, never file contents.
remaining=none
for path in /etc/baft-tunnel /var/lib/baft-tunnel /var/lib/baft-tunnel-agent /var/lib/baft-tunnel-control /usr/local/bin/baft-tunnel /usr/local/lib/baft-tunnel /usr/local/lib/baft-tunnel-engines; do
  if [ -e "$path" ] || [ -L "$path" ]; then
    if [ "$remaining" = none ]; then remaining=$path; else remaining="$remaining,$path"; fi
  fi
done
unit_types() {
  local rows
  if ! rows=$(systemctl "$@" --no-legend --no-pager 'baft-tunnel*'); then echo unknown; return; fi
  if [ -z "$rows" ]; then echo none; return; fi
  printf '%s\n' "$rows" | awk '{print $1}' | awk -F. '{print $NF}' | sort | uniq -c | awk '{print $2 "=" $1}' | paste -sd, -
}
printf 'tunnel_user=%s remaining=%s files=%s active=%s ' "$tunnel_user" "$remaining" "$(unit_types list-unit-files)" "$(unit_types list-units --state=active)"
agent=no
if id baft-tunnel-agent >/dev/null 2>&1; then agent=yes; fi
conf=none
if [ -d "$conf_dir" ]; then
  conf=$(ls -1 "$conf_dir" 2>/dev/null | paste -sd, -)
  [ -n "$conf" ] || conf=empty
fi
cert_end() {
  if [ -f "$1" ] && command -v openssl >/dev/null 2>&1; then
    openssl x509 -in "$1" -noout -enddate 2>/dev/null | sed 's/^notAfter=//' || printf 'unreadable'
  else
    printf 'absent'
  fi
}
crl_facts() {
  if [ ! -f "$1" ]; then printf 'crl=absent crl_lastupdate=- crl_nextupdate=- crl_number=-'; return; fi
  if ! command -v openssl >/dev/null 2>&1; then printf 'crl=present_openssl_missing crl_lastupdate=- crl_nextupdate=- crl_number=-'; return; fi
  last=$(openssl crl -in "$1" -noout -lastupdate 2>/dev/null | sed 's/^lastUpdate=//')
  next=$(openssl crl -in "$1" -noout -nextupdate 2>/dev/null | sed 's/^nextUpdate=//')
  num=$(openssl crl -in "$1" -noout -crlnumber 2>/dev/null | sed 's/^crlNumber=//')
  [ -n "$last" ] || last=unreadable
  [ -n "$next" ] || next=unreadable
  [ -n "$num" ] || num=unreadable
  printf 'crl=present crl_lastupdate=%s crl_nextupdate=%s crl_number=%s' "$last" "$next" "$num"
}
# Credentials live at the documented /etc/baft-tunnel/pki layout on a panel/install.sh-provisioned
# node and at the flat legacy paths on older ones; report whichever is really there.
find_file() {
  for candidate in "$1" "$2"; do
    if [ -f "$candidate" ]; then printf '%s' "$candidate"; return 0; fi
  done
  printf '%s' "$1"
}
ca_end=$(cert_end "$(find_file "$conf_dir/ca.crt" "$conf_dir/pki/ca.crt")")
node_end=$(cert_end "$(find_file "$conf_dir/node.crt" "$conf_dir/pki/node.crt")")
if [ ! -f "$conf_dir/node.crt" ] && [ ! -f "$conf_dir/pki/node.crt" ]; then
  for candidate in "$conf_dir"/*.crt "$conf_dir"/pki/*.crt; do
    case "$candidate" in */ca.crt) continue ;; esac
    [ -f "$candidate" ] || continue
    node_end=$(cert_end "$candidate")
    break
  done
fi
printf 'units=%s installed=%s agent_user=%s conf=%s ca_cert_end=%s node_cert_end=%s %s now=%s\n' \
  "$units" "$installed" "$agent" "$conf" "$ca_end" "$node_end" "$(crl_facts "$(find_file "$conf_dir/ca.crl" "$conf_dir/pki/ca.crl")")" "$now"
REMOTE

ssh_run() {
  local user="$1" host="$2" port="$3"
  ssh -i "$SSH_KEY_FILE" -p "$port" -o BatchMode=yes -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$SSH_KNOWN_HOSTS_FILE" \
    -o GlobalKnownHostsFile=/dev/null -o ConnectTimeout=12 \
    -o ServerAliveInterval=10 -o ServerAliveCountMax=2 -o LogLevel=ERROR \
    "$user@$host" bash -s -- "$CONF_DIR" <<<"$REMOTE_INVENTORY"
}

status=0
for side in iran abroad; do
  if [ "$side" = iran ]; then user="$IRAN_USER"; host="$LAB_IRAN_HOST"; port="$IRAN_PORT"; else
    user="$ABROAD_USER"; host="$LAB_ABROAD_HOST"; port="$ABROAD_PORT"
  fi
  if facts=$(ssh_run "$user" "$host" "$port" 2>/dev/null); then
    printf 'LAB_INVENTORY side=%s %s\n' "$side" "$facts"
  else
    printf 'LAB_INVENTORY side=%s reachable=no\n' "$side"
    status=1
  fi
done
if [ "$status" -eq 0 ]; then
  echo 'LAB_INVENTORY_VERDICT both_hosts=reachable'
else
  echo 'LAB_INVENTORY_VERDICT both_hosts=NOT_REACHABLE'
fi
exit "$status"
