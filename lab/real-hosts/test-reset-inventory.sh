#!/usr/bin/env bash
# Exercise only the non-mutating postcondition from the SSH payload.
set -euo pipefail
cd "$(dirname "$0")"
check=$(sed -n '/^    units=$(systemctl/,/^    test -z "\$active"/p' reset-baft.sh | sed "s/'$//")
[[ $check == *'test -z "$active"'* ]]
systemctl() {
  [[ $* != *'baft-tunnel*'* ]] || return 1
  [[ $1 != "$failure" ]] || return 2
  echo 'ssh.service enabled'
  if [[ $1 == "$residue" ]]; then echo 'baft-tunnel-agent@one.service active'; fi
}
export -f systemctl
for mode in clean files active files-error active-error; do
  export failure=none residue=none
  case $mode in
    files) residue=list-unit-files ;;
    active) residue=list-units ;;
    files-error) failure=list-unit-files ;;
    active-error) failure=list-units ;;
  esac
  if bash -eu -c "$check"; then [[ $mode == clean ]]; else [[ $mode != clean ]]; fi
  echo "$mode passed"
done
