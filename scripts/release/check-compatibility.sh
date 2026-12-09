#!/usr/bin/env bash
# BAFT-TUNNEL unified release gate: product version, panel record, Android
# versionName and API compatibility must fit together before a release build.
# Usage: scripts/release/check-compatibility.sh [ROOT]
# ROOT defaults to the repository root (the parent of scripts/).
# Exit 0 = compatible. Exit 1 = incompatible or a required file is missing.
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
fail() { echo "::error::$1" >&2; echo "INCOMPATIBLE: $1" >&2; exit 1; }

cargo_toml="$root/Cargo.toml"
agent_rs="$root/src/agent.rs"
panel_pkg="$root/panel-react/package.json"
gradle_kts="$root/android/operator-app/app/build.gradle.kts"
for f in "$cargo_toml" "$agent_rs" "$panel_pkg"; do
  [ -f "$f" ] || fail "missing required file: ${f#$root/}"
done
# The Android tree joins main with PR #732. Until then a development CI run may
# set ALLOW_MISSING_ANDROID=1 and gets an explicit UNKNOWN note instead of a
# silent pass. The release pipeline never sets it: a missing Android tree
# there is a hard failure (INCOMPATIBLE) because a release needs every part.
have_android=1
if [ ! -f "$gradle_kts" ]; then
  if [ "${ALLOW_MISSING_ANDROID:-}" = "1" ]; then
    have_android=0
    echo "android=UNKNOWN (android tree not in this tree yet; allowed for development CI only)"
  else
    fail "missing required file: ${gradle_kts#$root/}"
  fi
fi

# 1. Product version: the single source is Cargo.toml.
product_version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$cargo_toml" | head -n1)"
[ -n "$product_version" ] || fail "no version found in Cargo.toml"
echo "product_version=$product_version"

# 2. API compatibility version: the routes under /v1 publish one contract.
api_versions="$(grep -rhoE '"/v1/[a-z]' "$agent_rs" | sed 's/"\///;s/\/.*//' | sort -u)"
[ -n "$api_versions" ] || fail "no /v1 routes found in src/agent.rs"
[ "$(printf '%s\n' "$api_versions" | wc -l)" -eq 1 ] \
  || fail "multiple API compatibility versions in src/agent.rs: $api_versions"
api_version="$api_versions"
echo "api_compatibility_version=$api_version"

# 3. All UI route strings must use the same API version.
for ui in "$root/panel-react/src" "$root/android/operator-app/app/src/main/java"; do
  [ -d "$ui" ] || continue
  bad="$(grep -rhoE '"/v[0-9]+/' "$ui" 2>/dev/null | sed 's/"\///;s/\///' | sort -u | grep -vx "$api_version" || true)"
  [ -z "$bad" ] || fail "UI code uses API version(s) other than $api_version: $bad (in ${ui#$root/})"
done
echo "ui_api_version=$api_version (panel and android)"

# 4. Panel record: package.json must exist and carry its internal version.
#    The internal version is recorded, never treated as the product version.
panel_version="$(sed -n 's/.*"version": "\(.*\)",/\1/p' "$panel_pkg" | head -n1)"
[ -n "$panel_version" ] || fail "no version field in panel-react/package.json"
echo "panel_internal_version=$panel_version"

# 5. Android: versionName must be able to carry the product version.
#    A draft name (e.g. 0.1.0-draft) is allowed in development trees, but a
#    release step must override it. RELEASE_VERSION_NAME makes that check strict.
if [ "$have_android" -eq 1 ]; then
android_name="$(sed -n 's/.*versionName = "\(.*\)".*/\1/p' "$gradle_kts" | head -n1)"
[ -n "$android_name" ] || fail "no versionName found in android build.gradle.kts"
echo "android_version_name=$android_name"
if [ -n "${RELEASE_VERSION_NAME:-}" ]; then
  [ "$RELEASE_VERSION_NAME" = "$product_version" ] \
    || fail "RELEASE_VERSION_NAME=$RELEASE_VERSION_NAME does not equal product version $product_version"
  case "$android_name" in
    *-draft*) echo "note: source versionName is a draft; the release build must override it with $product_version" ;;
    "$product_version") ;;
    *) fail "source versionName $android_name is neither the product version nor a draft name" ;;
  esac
fi
fi

# 6. versionCode must exist and be a positive integer.
if [ "$have_android" -eq 1 ]; then
  version_code="$(sed -n 's/.*versionCode = \([0-9][0-9]*\).*/\1/p' "$gradle_kts" | head -n1)"
  [ -n "$version_code" ] || fail "no numeric versionCode found in android build.gradle.kts"
  echo "android_version_code=$version_code"
else
  android_name="absent"
  version_code="absent"
fi

echo "COMPATIBLE product=$product_version api=$api_version panel_internal=$panel_version android=$android_name/$version_code"
