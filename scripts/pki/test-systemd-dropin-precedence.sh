#!/usr/bin/env bash
# Verify the cross-root instance/template drop-in collision on the disposable CI host.
set -Eeuo pipefail

systemd_version="$(systemd --version | awk 'NR == 1 { print $2 }')"
[[ "$systemd_version" =~ ^[0-9]+$ ]] && (( systemd_version == 249 )) || {
  echo "systemd precedence test: expected baseline 249, found $systemd_version" >&2
  exit 2
}
pid1="$(ps -p 1 -o comm= | tr -d '[:space:]')"
[[ "$pid1" == systemd ]] || { echo "systemd precedence test: PID 1 is '$pid1'" >&2; exit 2; }

name="baft-s5-precedence-$$"
unit="${name}@.service"
instance="${name}@edge.service"
vendor_unit="/usr/lib/systemd/system/$unit"
etc_drop="/etc/systemd/system/${name}@.service.d/20-shared.conf"
vendor_drop="/usr/lib/systemd/system/${name}@edge.service.d/20-shared.conf"
control_name="${name}-control"
control_unit="${control_name}@.service"
control_instance="${control_name}@edge.service"
control_vendor_unit="/usr/lib/systemd/system/$control_unit"
control_drop="/etc/systemd/system.control/${control_name}@edge.service.d/20-shared.conf"
persistent_drop="/etc/systemd/system/${control_name}@edge.service.d/20-shared.conf"

for path in "$vendor_unit" "$etc_drop" "$vendor_drop" "$control_vendor_unit" "$control_drop" "$persistent_drop"; do
  [[ ! -e "$path" && ! -L "$path" ]] || { echo "systemd precedence test: refusing pre-existing path $path" >&2; exit 1; }
done

cleanup() {
  sudo rm -f "$etc_drop" "$vendor_drop" "$vendor_unit" "$control_drop" "$persistent_drop" "$control_vendor_unit"
  sudo rmdir --ignore-fail-on-non-empty "$(dirname "$etc_drop")" "$(dirname "$vendor_drop")" "$(dirname "$control_drop")" "$(dirname "$persistent_drop")" 2>/dev/null || true
  sudo systemctl daemon-reload >/dev/null 2>&1 || true
}
trap cleanup EXIT

sudo install -d -m 0755 "$(dirname "$etc_drop")" "$(dirname "$vendor_drop")" "$(dirname "$control_drop")" "$(dirname "$persistent_drop")"
sudo tee "$vendor_unit" >/dev/null <<'UNIT'
[Unit]
Description=Disposable BAFT systemd precedence fixture
[Service]
Type=oneshot
ExecStart=/bin/true
UNIT
sudo tee "$etc_drop" >/dev/null <<'DROPIN'
[Service]
Environment=BAFT_S5_PRECEDENCE=etc-template
DROPIN
sudo tee "$vendor_drop" >/dev/null <<'DROPIN'
[Service]
Environment=BAFT_S5_PRECEDENCE=vendor-instance
DROPIN
sudo tee "$control_vendor_unit" >/dev/null <<'UNIT'
[Unit]
Description=Disposable BAFT systemd control-path precedence fixture
[Service]
Type=oneshot
ExecStart=/bin/true
UNIT
sudo tee "$control_drop" >/dev/null <<'DROPIN'
[Service]
Environment=BAFT_S5_CONTROL_PRECEDENCE=system-control
DROPIN
sudo tee "$persistent_drop" >/dev/null <<'DROPIN'
[Service]
Environment=BAFT_S5_CONTROL_PRECEDENCE=persistent
DROPIN

sudo systemctl daemon-reload
loaded="$(sudo systemctl show --property=Environment --value "$instance")"
grep -Fq 'BAFT_S5_PRECEDENCE=etc-template' <<<"$loaded" || {
  echo "systemd precedence test: higher-priority /etc template was not effective: $loaded" >&2
  exit 1
}
if grep -Fq 'BAFT_S5_PRECEDENCE=vendor-instance' <<<"$loaded"; then
  echo "systemd precedence test: lower-priority vendor instance copy was not shadowed: $loaded" >&2
  exit 1
fi

sudo systemctl daemon-reload
control_loaded="$(sudo systemctl show --property=Environment --value "$control_instance")"
grep -Fq 'BAFT_S5_CONTROL_PRECEDENCE=system-control' <<<"$control_loaded" || {
  echo "systemd precedence test: higher-priority system.control drop-in was not effective: $control_loaded" >&2
  exit 1
}
if grep -Fq 'BAFT_S5_CONTROL_PRECEDENCE=persistent' <<<"$control_loaded"; then
  echo "systemd precedence test: persistent copy was not shadowed by system.control: $control_loaded" >&2
  exit 1
fi

echo "SYSTEMD_DROPIN_PRECEDENCE=PASS systemd=$systemd_version effective=system.control+etc-template"
