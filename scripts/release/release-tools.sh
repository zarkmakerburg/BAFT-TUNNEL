#!/usr/bin/env bash
# Sourced by the RC tagger and the release build. Callers use set -euo pipefail.

# Read Cargo.toml from stdin so the tagger can validate the requested commit
# before reserving an immutable tag, even when main has since advanced.
release_version() {
  local tag=$1 dry=$2 run=$3 pv
  pv="$(awk '/^\[/ { pkg=($0=="[package]") }
       pkg && /^version = "[^"]+"$/ { split($0,parts,"\""); print parts[2] }')"
  [[ "$pv" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || {
    echo "::error::invalid Cargo package version" >&2; return 1
  }
  if [[ "$dry" == true ]]; then
    [[ "$run" =~ ^[1-9][0-9]*$ ]] || return 1
  elif [[ "$dry" != false || ( "$tag" != "v$pv" && ! "$tag" =~ ^"v$pv"-rc\.[1-9][0-9]*$ ) ]]; then
    echo "::error::expected v$pv or v$pv-rc.N" >&2; return 1
  fi
  printf '%s\n' "$pv"
}

check_datagram() {
  # Reading the binary directly avoids killing strings with SIGPIPE on a match.
  LC_ALL=C grep -aFq -- 'baft-udp-datagram/1' "$1"
}

accept_licenses() (
  # sdkmanager closes its input after the final answer. Preserve its exit
  # status even when yes then exits with SIGPIPE.
  set +o pipefail
  yes | "$@" >/dev/null
)

android_version_code() {
  local version=$1 major minor patch code
  [[ "$version" =~ ^(0|[1-9][0-9]{0,3})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})$ ]] || return 1
  IFS=. read -r major minor patch <<< "$version"
  code=$((major * 1000000 + minor * 1000 + patch + 100000))
  ((code <= 2100000000)) || return 1
  printf '%s\n' "$code"
}

verify_badging() {
  local pv=$1 code expected badging
  code="$(android_version_code "$pv")" || return 1
  expected="package: name='io.baft.operator' versionCode='$code' versionName='$pv'"
  badging="$(cat)"
  [[ "$badging" == "$expected"* && "$badging" != *"application-debuggable"* ]] || {
    echo "::error::APK identity, version or release mode mismatch" >&2; return 1
  }
}
