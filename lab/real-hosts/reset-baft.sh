#!/usr/bin/env bash
# Manual owner-only workflow. No SSH targets or uninstall arguments from dispatch inputs.
set -Eeuo pipefail
[[ ${GITHUB_REF:-} == refs/heads/main && ${GITHUB_REPOSITORY:-} == zarkmakerburg/BAFT-TUNNEL ]]
[[ ${GITHUB_EVENT_NAME:-} == workflow_dispatch && ${GITHUB_RUN_ATTEMPT:-} == 1 ]]
[[ ${GITHUB_ACTOR:-} == zarkmakerburg ]]
[[ -n ${LAB_IRAN_HOST:?} && -n ${LAB_ABROAD_HOST:?} && $LAB_IRAN_HOST != "$LAB_ABROAD_HOST" ]]
remote() {
  local side=$1 host user port
  case "$side" in
    iran) host=$LAB_IRAN_HOST; user=${LAB_IRAN_SSH_USER:-root}; port=${LAB_IRAN_SSH_PORT:-22} ;;
    abroad) host=$LAB_ABROAD_HOST; user=${LAB_ABROAD_SSH_USER:-root}; port=${LAB_ABROAD_SSH_PORT:-22} ;;
    *) return 2 ;;
  esac
  [[ $user == root && $port =~ ^[0-9]+$ ]]
  timeout 240 ssh -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes \
    -o ConnectTimeout=15 -o UserKnownHostsFile="${SSH_KNOWN_HOSTS_FILE:?}" \
    -i "${SSH_KEY_FILE:?}" -p "$port" -- "$user@$host" "$2"
}
for side in iran abroad; do
  remote "$side" 'bash -seu' <<'CHECK'
test "$(id -u)" = 0
. /etc/os-release
test "$ID:$VERSION_ID" = ubuntu:22.04
command -v systemctl >/dev/null
command -v tar >/dev/null
command -v mountpoint >/dev/null
for path in /etc/baft-tunnel /var/lib/baft-tunnel /var/lib/baft-tunnel-agent /var/lib/baft-tunnel-control /usr/local/lib/baft-tunnel /usr/local/lib/baft-tunnel-engines /run/baft-tunnel; do
  test ! -L "$path"
  if [ -e "$path" ]; then
    test -d "$path"
    if mountpoint -q "$path"; then exit 2; fi
    if awk -v prefix="$path/" 'index($5,prefix)==1 {found=1} END {exit !found}' /proc/self/mountinfo; then exit 2; fi
  fi
done
CHECK
  echo "BAFT_RESET side=$side preflight=pass"
done
for side in iran abroad; do
  tar -C scripts -cf - uninstall.sh systemd-unit-inventory.sh | remote "$side" 'set -eu
    umask 077
    dir=$(mktemp -d)
    trap '\''rm -rf -- "$dir"'\'' EXIT
    tar -xf - -C "$dir"
    bash "$dir/uninstall.sh" --stop --purge-config --yes >"$dir/result" 2>&1 || { echo "BAFT uninstall failed"; exit 1; }
    for path in /etc/baft-tunnel /var/lib/baft-tunnel /var/lib/baft-tunnel-agent /var/lib/baft-tunnel-control /usr/local/bin/baft-tunnel /usr/local/lib/baft-tunnel /usr/local/lib/baft-tunnel-engines; do
      test ! -e "$path" && test ! -L "$path" || exit 1
    done
    # A name pattern with no matches can make systemctl exit 1. Check
    # enumeration separately so a real systemd failure still aborts.
    units=$(systemctl list-unit-files --no-legend --no-pager)
    units=$(printf "%s\n" "$units" | awk "/^[[:space:]]*baft-tunnel/ {print}")
    test -z "$units"
    active=$(systemctl list-units --state=active --plain --no-legend --no-pager)
    active=$(printf "%s\n" "$active" | awk "/^[[:space:]]*baft-tunnel/ {print}")
    test -z "$active"'
  echo "BAFT_RESET side=$side removed=pass units=absent"
done
