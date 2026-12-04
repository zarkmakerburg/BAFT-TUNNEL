#!/usr/bin/env bash
# Restore the two service identities every transient two-host LAB harness requires.
#
# The transient harnesses (transport health, multi-link failover, session rotation) execute the candidate
# as the pre-existing `baft-tunnel` and `baft-tunnel-agent` accounts and are fail-closed: they refuse to
# create, edit or remove host accounts. A LAB host that was returned to the empty state by an uninstall
# or a test-host cleanup therefore has no account for them and every transient run stops at its own
# precondition. This stage creates exactly those two identities, idempotently, and nothing else: no
# unit, no binary, no firewall, route, sysctl or SSH change, and it never deletes an account or group.
#
# The shape matches the product installers:
#   useradd --system --gid baft-tunnel --home-dir /var/lib/baft-tunnel --shell /usr/sbin/nologin baft-tunnel
#   useradd --system --gid baft-tunnel-agent --home-dir /var/lib/baft-tunnel-agent --shell /usr/sbin/nologin baft-tunnel-agent
#   usermod -a -G baft-tunnel baft-tunnel-agent
#
# Evidence level: host state only. It proves the precondition; it says nothing about the data plane.
set -Eeuo pipefail
umask 077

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

validate_ip "$LAB_IRAN_HOST"
validate_ip "$LAB_ABROAD_HOST"
[[ "$LAB_IRAN_HOST" != "$LAB_ABROAD_HOST" ]] || { echo 'LAB hosts must differ' >&2; exit 2; }

IRAN_USER="${LAB_IRAN_SSH_USER:-root}"
ABROAD_USER="${LAB_ABROAD_SSH_USER:-root}"
IRAN_PORT="${LAB_IRAN_SSH_PORT:-22}"
ABROAD_PORT="${LAB_ABROAD_SSH_PORT:-22}"
validate_user "$IRAN_USER" && validate_user "$ABROAD_USER" || { echo 'invalid LAB SSH user' >&2; exit 2; }
validate_port "$IRAN_PORT" && validate_port "$ABROAD_PORT" || { echo 'invalid LAB SSH port' >&2; exit 2; }

LOCAL_TMP="$(mktemp -d)"
SSH_KEY="$LOCAL_TMP/id_ed25519"
KNOWN_HOSTS="$LOCAL_TMP/known_hosts"
trap 'rm -rf "$LOCAL_TMP"' EXIT

install -m 600 /dev/null "$SSH_KEY"
printf '%s\n' "$LAB_SSH_PRIVATE_KEY" > "$SSH_KEY"
printf '%s\n' "$LAB_SSH_KNOWN_HOSTS" > "$KNOWN_HOSTS"
chmod 600 "$KNOWN_HOSTS"
unset LAB_SSH_PRIVATE_KEY LAB_SSH_KNOWN_HOSTS

host_for() { [[ "$1" == iran ]] && printf '%s' "$LAB_IRAN_HOST" || printf '%s' "$LAB_ABROAD_HOST"; }
user_for() { [[ "$1" == iran ]] && printf '%s' "$IRAN_USER" || printf '%s' "$ABROAD_USER"; }
port_for() { [[ "$1" == iran ]] && printf '%s' "$IRAN_PORT" || printf '%s' "$ABROAD_PORT"; }

ssh_host() {
  local side="$1" command="$2" host
  host="$(host_for "$side")"
  [[ "$host" == *:* ]] && host="[$host]"
  ssh -i "$SSH_KEY" -p "$(port_for "$side")" -o BatchMode=yes -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$KNOWN_HOSTS" \
    -o GlobalKnownHostsFile=/dev/null -o ConnectTimeout=12 -o ServerAliveInterval=10 \
    -o ServerAliveCountMax=2 -o LogLevel=ERROR "$(user_for "$side")@$host" "$command"
}

# The remote body is a fixed file, never interpolated from the environment, so no LAB value reaches a
# remote shell as syntax. It creates only the two identities, verifies their exact shape, and refuses
# while any BAFT-TUNNEL unit is running (the transient harnesses require an idle host).
cat > "$LOCAL_TMP/provision.sh" <<'REMOTE'
set -Eeuo pipefail
id -u >/dev/null
[ "$(id -u)" -eq 0 ] || { echo 'provisioning must run as root' >&2; exit 2; }
[ -r /etc/os-release ] || { echo 'cannot verify host OS' >&2; exit 2; }
. /etc/os-release
[ "${ID:-}" = ubuntu ] && [ "${VERSION_ID:-}" = 22.04 ] || {
  echo "expected Ubuntu 22.04 LAB host; found ${PRETTY_NAME:-unknown}" >&2; exit 2;
}
for command in useradd groupadd usermod getent id systemctl; do
  command -v "$command" >/dev/null 2>&1 || { echo "missing required command: $command" >&2; exit 2; }
done

# Refuse to provision under a live installation: the harnesses run the candidate as these accounts and
# would otherwise collide with the installed units.
for pattern in 'baft-tunnel@*.service' 'baft-tunnel-agent@*.service'; do
  if systemctl list-units --type=service --state=running --no-legend "$pattern" | grep -q .; then
    echo "a BAFT-TUNNEL unit is running ($pattern); stop the installed pair before provisioning" >&2
    exit 2
  fi
done

ensure_group() {
  getent group "$1" >/dev/null 2>&1 || groupadd --system "$1"
  getent group "$1" >/dev/null 2>&1 || { echo "group $1 is still missing" >&2; exit 2; }
}
ensure_user() {
  local user=$1 home=$2
  if ! id "$user" >/dev/null 2>&1; then
    useradd --system --gid "$user" --home-dir "$home" --shell /usr/sbin/nologin "$user"
  fi
  id "$user" >/dev/null 2>&1 || { echo "account $user is still missing" >&2; exit 2; }
}

ensure_group baft-tunnel
ensure_user baft-tunnel /var/lib/baft-tunnel
ensure_group baft-tunnel-agent
ensure_user baft-tunnel-agent /var/lib/baft-tunnel-agent
id -nG baft-tunnel-agent | tr ' ' '\n' | grep -qx baft-tunnel || usermod -a -G baft-tunnel baft-tunnel-agent

# Fail closed on drift instead of silently accepting an account the harness would later break on.
[ "$(id -gn baft-tunnel)" = baft-tunnel ] || { echo 'baft-tunnel primary group drifted' >&2; exit 2; }
[ "$(id -gn baft-tunnel-agent)" = baft-tunnel-agent ] || { echo 'baft-tunnel-agent primary group drifted' >&2; exit 2; }
[ "$(getent passwd baft-tunnel | cut -d: -f7)" = /usr/sbin/nologin ] || { echo 'baft-tunnel shell drifted' >&2; exit 2; }
[ "$(getent passwd baft-tunnel-agent | cut -d: -f7)" = /usr/sbin/nologin ] || { echo 'baft-tunnel-agent shell drifted' >&2; exit 2; }
id -nG baft-tunnel-agent | tr ' ' '\n' | grep -qx baft-tunnel || { echo 'baft-tunnel-agent is not in baft-tunnel' >&2; exit 2; }
[ "$(id -u baft-tunnel)" != "$(id -u baft-tunnel-agent)" ] || { echo 'service accounts share a uid' >&2; exit 2; }
[ "$(id -u baft-tunnel)" != 0 ] && [ "$(id -u baft-tunnel-agent)" != 0 ] || { echo 'service account is root' >&2; exit 2; }

printf 'LAB_IDENTITIES_READY host=%s tunnel_uid=%s agent_uid=%s tunnel_group=%s agent_group=%s agent_in_tunnel_group=1 shells=nologin\n' \
  "$(hostname)" "$(id -u baft-tunnel)" "$(id -u baft-tunnel-agent)" \
  "$(id -gn baft-tunnel)" "$(id -gn baft-tunnel-agent)"
REMOTE

for side in iran abroad; do
  ssh_host "$side" 'bash -s' < "$LOCAL_TMP/provision.sh"
done

echo 'LAB_PROVISION_SUMMARY identities_created_or_verified=2 per_host=2 units_touched=0 accounts_deleted=0'
