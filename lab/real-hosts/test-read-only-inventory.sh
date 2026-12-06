#!/usr/bin/env bash
set -Eeuo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
script="$root/lab/real-hosts/read-only-inventory-two-hosts.sh"
workflow="$root/.github/workflows/phase0-read-only-inventory.yml"

fail() { echo "read-only inventory contract: $*" >&2; exit 1; }
contains() { grep -Fq -- "$2" "$1" || fail "missing required guard: $2"; }
not_contains() { ! grep -Fq -- "$2" "$1" || fail "forbidden or state-changing content remains: $2"; }

[[ -f "$script" ]] || fail "inventory script is missing"
bash -n "$script"

# The inventory must explicitly record that firewall status stays Unknown.
contains "$script" "ADR-0030"
contains "$script" "no firewall rules are collected"

# New read-only baseline fields.
contains "$script" "READ-ONLY ROUTE SUMMARY"
contains "$script" "ip -o route show"
contains "$script" "ROUTE_COUNT="
contains "$script" "DEFAULT_ROUTE="
contains "$script" "READ-ONLY DISK USAGE"
contains "$script" "df -h"

# Route and disk collection must not expose or publish live firewall state.
not_contains "$script" "nft list"
not_contains "$script" "iptables-save"
not_contains "$script" "iptables -S"
not_contains "$script" "ufw status"
not_contains "$script" "firewall-cmd"

# No host-state-changing commands may appear anywhere in the inventory path.
for forbidden in \
  "ip route add" \
  "ip route del" \
  "ip route delete" \
  "nft add" \
  "nft delete" \
  "iptables -A" \
  "iptables -D" \
  "ufw " \
  "sysctl -w" \
  "systemctl start" \
  "systemctl stop" \
  "systemctl restart" \
  "systemctl enable" \
  "systemctl disable" \
  "reboot" \
  "shutdown" \
  "mkfs" \
  "dd if="; do
  not_contains "$script" "$forbidden"
done

# The workflow must retain the shared LAB lock and read-only confirmation.
contains "$workflow" "group: baft-tunnel-trusted-lab-hosts"
contains "$workflow" "cancel-in-progress: false"
contains "$workflow" "READ_ONLY_INVENTORY"

echo "Read-only inventory route/disk and no-state-change contract: PASS"
