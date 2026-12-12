#!/usr/bin/env bash
# Unified product policy §6. Generate on the builder, then re-hash and check
# on the signing runner before creating SHA256SUMS. Use the same environment
# both times. BUILD_TIMESTAMP may be omitted on recheck.
#
# TAG=v0.6.2 MAIN_SHA="$(git rev-parse HEAD)" DIST_DIR=dist \
#   CI_RUN_ID=123 CI_RUN_ATTEMPT=1 BUILD_TIMESTAMP=2026-12-09T00:00:00Z \
#   scripts/release/make-release-manifest.sh [--check] [OUT]
#
# OUT defaults to DIST_DIR/release-manifest-<tag>.json. Override filenames
# in DIST_DIR via ART_TUNNEL, ART_AGENT, ART_INSTALLER, ART_ENGINE, ART_ANDROID.
# ART_PANEL defaults to panel-react/dist. Only vX.Y.Z-dryrun.<run> is unsigned.
set -euo pipefail

cd "$(dirname "$0")/../.."
exec "${PYTHON:-python3}" scripts/release/manifest.py "$@"
