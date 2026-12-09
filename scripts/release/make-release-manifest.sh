#!/usr/bin/env bash
# BAFT-TUNNEL Release Manifest generator (unified product policy, section 6).
# Links every release artifact to the product version and the exact Main SHA.
#
# Usage:
#   TAG=v0.6.2 MAIN_SHA=<40-hex> DIST_DIR=dist \
#   CI_RUN_ID=123 CI_RUN_ATTEMPT=1 BUILD_TIMESTAMP=2026-12-09T00:00:00Z \
#   scripts/release/make-release-manifest.sh [OUT]
#
# OUT defaults to $DIST_DIR/release-manifest-<tag>.json.
# DIST_DIR defaults to "dist". TAG defaults to v<Cargo.toml version>.
# MAIN_SHA defaults to the current HEAD. It MUST be a full 40-hex hash on
# the release path; the workflow passes the tagged commit explicitly.
# Optional component overrides (file name inside DIST_DIR):
#   ART_TUNNEL ART_AGENT ART_PANEL ART_ANDROID ART_INSTALLER ART_ENGINE
# ART_PANEL may be a directory of panel files (panel-react/dist); when it is
# not a single file, the manifest records the SHA-256 of its sorted file list.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

cargo_toml="Cargo.toml"
agent_rs="src/agent.rs"
[ -f "$cargo_toml" ] || { echo "::error::Cargo.toml not found" >&2; exit 1; }
[ -f "$agent_rs" ] || { echo "::error::src/agent.rs not found" >&2; exit 1; }

product_version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$cargo_toml" | head -n1)"
[ -n "$product_version" ] || { echo "::error::no version in Cargo.toml" >&2; exit 1; }
tag="${TAG:-v$product_version}"

main_sha="${MAIN_SHA:-$(git rev-parse HEAD)}"
[[ "$main_sha" =~ ^[0-9a-f]{40}$ ]] \
  || { echo "::error::MAIN_SHA must be a full 40-hex commit hash, got: $main_sha" >&2; exit 1; }

api_version="$(grep -rhoE '"/v1/' "$agent_rs" | sed 's/"\///;s/\///' | sort -u | head -n1)"
[ -n "$api_version" ] || api_version="v1"
api_count="$(grep -rhoE '"/v1/' "$agent_rs" | sed 's/"\///;s/\///' | sort -u | wc -l)"
[ "$api_count" -eq 1 ] || { echo "::error::multiple API versions in src/agent.rs" >&2; exit 1; }

dist_dir="${DIST_DIR:-dist}"
[ -d "$dist_dir" ] || { echo "::error::DIST_DIR not found: $dist_dir" >&2; exit 1; }

if [ -z "${BUILD_TIMESTAMP:-}" ]; then
  BUILD_TIMESTAMP="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
fi
ci_run_id="${CI_RUN_ID:-${GITHUB_RUN_ID:-}}"
ci_run_attempt="${CI_RUN_ATTEMPT:-${GITHUB_RUN_ATTEMPT:-}}"
sig_status="${SIGNATURE_VERIFICATION_STATUS:-pending-signing-job}"
out="${1:-$dist_dir/release-manifest-$tag.json}"

sha_of() { # file -> sha256, or empty when missing
  local f="$1"
  if [ -f "$f" ]; then sha256sum "$f" | cut -d' ' -f1
  elif [ -d "$f" ]; then
    (cd "$f" && find . -type f | LC_ALL=C sort | xargs -r sha256sum) | sha256sum | cut -d' ' -f1
  else echo ""; fi
}
base_of() { basename "$1"; }

comp() { # name version source artifactpath
  local name="$1" version="$2" source="$3" art="${4:-$1}"
  local f="$dist_dir/$art"
  local h; h="$(sha_of "$f")"
  [ -n "$h" ] || { echo "::error::required artifact missing: $f (component $name)" >&2; exit 1; }
  printf '{"name": "%s", "version": "%s", "source": "%s", "artifact": "%s", "sha256": "%s"}' \
    "$name" "$version" "$source" "$(base_of "$f")" "$h"
}

# Panel: record the committed dist build hash (directory) or a staged file.
panel_art="${ART_PANEL:-panel-react/dist}"
panel_h="$(sha_of "$panel_art")"
case "$panel_art" in
  /*) panel_file="$panel_art" ;;
  *)  panel_file="$dist_dir/$panel_art" ;;
esac
if [ -d "$panel_art" ] || [ -d "$dist_dir/$panel_art" ]; then
  panel_h="$(sha_of "${panel_art}")"
  [ -n "$panel_h" ] || panel_h="$(sha_of "$panel_file")"
elif [ -f "$panel_file" ]; then
  panel_h="$(sha_of "$panel_file")"
fi
[ -n "$panel_h" ] || { echo "::error::panel artifact not found (looked in $panel_art and $panel_file)" >&2; exit 1; }
panel_version="$(sed -n 's/.*"version": "\(.*\)",/\1/p' panel-react/package.json 2>/dev/null | head -n1 || true)"
[ -n "$panel_version" ] || panel_version="$product_version"

android_version="$(sed -n 's/.*versionName = "\(.*\)".*/\1/p' android/operator-app/app/build.gradle.kts 2>/dev/null | head -n1 || true)"
[ -n "$android_version" ] || android_version="$product_version"
case "$android_version" in *-draft*) android_version="$product_version" ;; esac

tunnel_art="${ART_TUNNEL:-baft-tunnel-${tag}-linux-x86_64}"
agent_art="${ART_AGENT:-$tunnel_art}"
installer_art="${ART_INSTALLER:-baft-tunnel-${tag}-linux-x86_64.tar.gz}"
engine_art="${ART_ENGINE:-baft-engine-${tag}-linux-amd64}"
android_art="${ART_ANDROID:-}"

components=""
add() { if [ -z "$components" ]; then components="$1"; else components="$components, $1"; fi; }
# comp must run in a plain assignment: inside add "$(comp ...)" its exit
# status is lost and add succeeds with an empty string, which writes bad JSON.
add_comp() { local spec; spec="$(comp "$@")" || exit 1; add "$spec"; }

add_comp tunnel-engine "$product_version" "src/" "$tunnel_art"
if [ "$agent_art" != "$tunnel_art" ]; then
  add_comp agent "$product_version" "src/agent.rs" "$agent_art"
else
  # Same binary serves tunnel and Agent today; record the Agent with the
  # same artifact hash so the manifest names both official components.
  h="$(sha_of "$dist_dir/$tunnel_art")"
  add "$(printf '{"name": "agent", "version": "%s", "source": "src/agent.rs", "artifact": "%s", "sha256": "%s"}' \
    "$product_version" "$(base_of "$dist_dir/$tunnel_art")" "$h")"
fi
add "$(printf '{"name": "web-panel", "version": "%s", "source": "panel-react/", "artifact": "panel-react/dist", "sha256": "%s"}' \
  "$panel_version" "$panel_h")"
if [ -n "$android_art" ]; then
  add_comp android-app "$android_version" "android/operator-app/" "$android_art"
fi
add_comp installer "$product_version" "scripts/" "$installer_art"
if [ -f "$dist_dir/$engine_art" ]; then
  add_comp baft-engine "$product_version" "release/engine-manifest.json" "$engine_art"
fi

mkdir -p "$(dirname "$out")"
{
  printf '{\n'
  printf '  "product_name": "BAFT-TUNNEL",\n'
  printf '  "product_version": "%s",\n' "$product_version"
  printf '  "tag": "%s",\n' "$tag"
  printf '  "main_sha": "%s",\n' "$main_sha"
  printf '  "api_compatibility_version": "%s",\n' "$api_version"
  printf '  "build_timestamp": "%s",\n' "$BUILD_TIMESTAMP"
  printf '  "ci_run_id": "%s",\n' "$ci_run_id"
  printf '  "ci_run_attempt": "%s",\n' "$ci_run_attempt"
  printf '  "signature_verification": "%s",\n' "$sig_status"
  printf '  "components": [%s]\n' "$components"
  printf '}\n'
} > "$out"
echo "wrote $out (product=$product_version tag=$tag main_sha=$main_sha api=$api_version)"
python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$out" \
  || { echo "::error::manifest is not valid JSON" >&2; exit 1; }
