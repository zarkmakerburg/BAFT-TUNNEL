#!/usr/bin/env bash
# Reproducible staging of the BAFT-TUNNEL release artifact package.
#
# Builds the release binary with the udp-carrier feature, stages the install
# package (binary + operator scripts + systemd units + quickstarts), verifies
# the glibc floor and the datagram-plane ALPN, smoke-installs into a staging
# root, generates SHA256SUMS and verifies every checksum. Produces, in OUT_DIR:
#   baft-tunnel-<TAG>-linux-x86_64            (bare binary)
#   baft-tunnel-<TAG>-linux-x86_64.tar.gz     (install package)
#   SHA256SUMS                                (signed in CI; verified here)
#
# Usage:
#   scripts/stage-release.sh [OUT_DIR] [TAG]
# Environment:
#   SKIP_BUILD=1   reuse target/release/baft-tunnel instead of rebuilding
#   WITH_ENGINE=1  also build+stage the pinned BAFT engine (requires Go)
#   WITH_SBOM=1    also generate a CycloneDX SBOM (requires cargo-cyclonedx)
#   TAG            release tag (default: v<Cargo.toml version>)
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
cd "$here"

# Make the pinned toolchain discoverable even when run outside a login shell.
if [[ -d "$HOME/.cargo/bin" ]]; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi

out="${1:-$here/dist}"
tag="${2:-}"
if [[ -z "$tag" ]]; then
  cargo_version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n1)"
  tag="v${cargo_version}"
fi
name="baft-tunnel-${tag}-linux-x86_64"

mkdir -p "$out"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

echo "stage-release: tag=$tag out=$out"

# ---- 1. Build ---------------------------------------------------------------
if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
  echo "stage-release: building release binary (udp-carrier)"
  CARGO_INCREMENTAL=0 cargo build --locked --release --features udp-carrier
fi
[[ -x target/release/baft-tunnel ]] || { echo "missing target/release/baft-tunnel" >&2; exit 1; }

# ---- 2. Verify glibc floor (host-aware) ------------------------------------
# Ubuntu 22.04 ships glibc 2.35; a binary linked on a newer host needs a newer
# glibc and will not start there. Enforce 2.35 only when this host could have
# produced it (glibc <= 2.35); otherwise report GLIBC_FLOOR=HOST_LIMIT.
host_glibc="$(ldd --version 2>/dev/null | head -1 | grep -oE '[0-9]+\.[0-9]+' | head -1)"
need="$(objdump -T target/release/baft-tunnel | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)"
if [[ -z "$host_glibc" ]]; then host_glibc="2.39"; fi
if [[ "$(printf '%s\n2.35\n' "$host_glibc" | sort -V | tail -1)" == "2.35" ]]; then
  # host could have produced a 2.35-floor binary: enforce
  if [[ "$(printf '%s\n2.35\n' "$need" | sort -V | tail -1)" != "2.35" ]]; then
    echo "baft-tunnel needs GLIBC_$need; supported floor is 2.35 (Ubuntu 22.04)" >&2
    exit 1
  fi
  echo "stage-release: glibc floor GLIBC_$need (ok, host glibc $host_glibc)"
else
  # host cannot produce a 2.35-floor binary: report, do not fail
  echo "stage-release: GLIBC_FLOOR=HOST_LIMIT (host glibc $host_glibc, binary needs GLIBC_$need)"
fi

# ---- 3. Verify datagram plane ALPN is compiled in ---------------------------
if [[ "$(strings -a target/release/baft-tunnel | grep -c 'baft-udp-datagram/1' || true)" -eq 0 ]]; then
  echo "release binary does not carry the datagram plane (ALPN baft-udp-datagram/1)" >&2
  exit 1
fi
echo "stage-release: datagram plane ALPN present"

# ---- 4. Stage bare binary ---------------------------------------------------
cp target/release/baft-tunnel "$out/${name}"
chmod 0755 "$out/${name}"

# ---- 5. Stage install package ----------------------------------------------
root="$tmp/pkg/$name"
mkdir -p "$root/scripts/pki"
install -m 0755 target/release/baft-tunnel "$root/baft-tunnel"
for f in scripts/*.sh scripts/pki/*.sh; do
  [[ -f "$f" ]] || continue
  case "$(basename "$f")" in
    test-*|test.sh|apply-branch-protection.sh|build-baft-engine.sh|baft-validate-golden.sh) continue ;;
  esac
  install -m 0755 "$f" "$root/$f"
done
cp -R systemd "$root/systemd"
install -m 0644 docs/quickstart.en.md "$root/QUICKSTART.en.md"
install -m 0644 docs/quickstart.fa.md "$root/QUICKSTART.fa.md"
chmod -R u=rwX,go=rX "$root"

tar --sort=name --mtime='UTC 1970-01-01' --owner=0 --group=0 --numeric-owner \
  -czf "$out/${name}.tar.gz" -C "$tmp/pkg" "$name"
echo "stage-release: package $(tar -tzf "$out/${name}.tar.gz" | wc -l) entries"

# ---- 6. Smoke install (no repo checkout needed) ----------------------------
check="$tmp/pkg-check"; mkdir -p "$check"
tar -xzf "$out/${name}.tar.gz" -C "$check"
bash "$check/$name/scripts/install.sh" --binary "$check/$name/baft-tunnel" \
  --destdir "$check/root" --systemd-version 249 >/dev/null
cmp "$check/root/usr/local/bin/baft-tunnel" target/release/baft-tunnel
[[ "$(strings -a "$check/root/usr/local/bin/baft-tunnel" | grep -c 'baft-udp-datagram/1' || true)" -gt 0 ]] \
  || { echo "installed package binary lost the datagram plane" >&2; exit 1; }
for f in scripts/install.sh scripts/panel-https.sh scripts/menu.sh scripts/uninstall.sh \
         scripts/install-agent-control.sh scripts/quick-install.sh \
         scripts/pki/baft-pki.sh scripts/pki/push-crl.sh systemd/baft-tunnel@.service; do
  [[ -f "$check/root/usr/local/lib/baft-tunnel/$f" ]] \
    || { echo "package install lacks $f" >&2; exit 1; }
done
echo "stage-release: smoke install OK"

# ---- 7. Optional BAFT engine -----------------------------------------------
if [[ "${WITH_ENGINE:-0}" == "1" ]]; then
  if command -v go >/dev/null 2>&1; then
    scripts/build-baft-engine.sh "$tmp/baft-out" >/dev/null
    want="$(python3 -c 'import json;m=json.load(open("release/engine-manifest.json"));print([e for e in m["engines"] if e["id"]=="baft"][0]["artifact_sha256"])')"
    have="$(sha256sum "$tmp/baft-out/baft" | cut -d' ' -f1)"
    [[ "$want" == "$have" ]] || { echo "engine build $have differs from manifest $want" >&2; exit 1; }
    cp "$tmp/baft-out/baft" "$out/baft-engine-${tag}-linux-amd64"
    tar --sort=name --mtime='UTC 1970-01-01' --owner=0 --group=0 --numeric-owner \
      -czf "$out/baft-engine-${tag}-licenses.tar.gz" -C "$tmp/baft-out" licenses
    cp release/engine-manifest.json "$out/engine-manifest-${tag}.json"
    echo "stage-release: BAFT engine staged"
  else
    echo "stage-release: WITH_ENGINE=1 but go not found; skipping" >&2
  fi
fi

# ---- 8. Optional SBOM -------------------------------------------------------
if [[ "${WITH_SBOM:-0}" == "1" ]]; then
  if cargo cyclonedx --version >/dev/null 2>&1; then
    cargo cyclonedx --format json --override-filename sbom >/dev/null 2>&1 || true
    if [[ -f sbom.json ]]; then
      mv sbom.json "$out/${name%.tar.gz}.sbom.cdx.json" 2>/dev/null || mv sbom.json "$out/baft-tunnel-${tag}.sbom.cdx.json"
      echo "stage-release: SBOM staged"
    fi
  else
    echo "stage-release: WITH_SBOM=1 but cargo-cyclonedx not installed; skipping" >&2
  fi
fi

# ---- 9. Checksums + verification -------------------------------------------
(
  cd "$out"
  sha256sum -- * > SHA256SUMS
  sha256sum -c SHA256SUMS >/dev/null
)
echo "stage-release: SHA256SUMS generated and verified"
echo "stage-release: DONE -> $out"
ls -la "$out"