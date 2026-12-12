#!/usr/bin/env bash
# Verify the downloaded bytes against the checkout before signing the checksum file.
set -euo pipefail
: "${TAG:?}" "${DRY_RUN:?}"
for f in "baft-tunnel-${TAG}-linux-x86_64" "baft-tunnel-${TAG}-linux-x86_64.tar.gz" \
         "baft-engine-${TAG}-linux-amd64" "baft-engine-${TAG}-licenses.tar.gz" \
         "engine-manifest-${TAG}.json" "baft-tunnel-${TAG}.sbom.cdx.json" \
         "baft-operator-${TAG}-android.apk" "release-manifest-${TAG}.json"; do
  [[ -f "dist/$f" && ! -L "dist/$f" && -s "dist/$f" ]] || { echo "::error::invalid release artifact $f"; exit 1; }
done
shopt -s dotglob nullglob
entries=(dist/*)
(( ${#entries[@]} == 8 )) || { echo "::error::unexpected files in the handover"; exit 1; }
MAIN_SHA="$(git rev-parse HEAD)" scripts/release/make-release-manifest.sh --check
(cd dist && sha256sum -- * > SHA256SUMS && sha256sum -c SHA256SUMS)
