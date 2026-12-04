#!/usr/bin/env bash
# Reproducible release-artifact verification (ADR-0046 decision 18 / v0.6.0).
#
# Builds the release binary twice in independent target directories (and, with
# --second-source, from a second copy of the tree) and asserts byte-identical
# output. Then it stages the install package, asserts the glibc floor (2.35) and
# the datagram plane ALPN (baft-udp-datagram/1) on both the bare and the
# package-installed binary, and proves the tarball is byte-reproducible.
#
# Usage:
#   scripts/test-reproducible-release.sh [--second-source] [--keep]
# Environment:
#   TOOLCHAIN        Rust toolchain (default 1.88.0)
#   CARGO_TARGET_DIR  ignored; two private target dirs are used
set -Eeuo pipefail
export LC_ALL=C

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
TOOLCHAIN="${TOOLCHAIN:-1.88.0}"
export PATH="${HOME}/.cargo/bin:${PATH}"

KEEP=0
SECOND_SOURCE=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        --keep) KEEP=1; shift ;;
        --second-source) SECOND_SOURCE=1; shift ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

TMP="$(mktemp -d "${TMPDIR:-/tmp}/baft-repro-XXXXXX")"
cleanup() { [[ $KEEP -eq 1 ]] || rm -rf "$TMP"; }
trap cleanup EXIT

SRC1="$ROOT"
SRC2="$TMP/src2"
if [[ $SECOND_SOURCE -eq 1 ]]; then
    cp -a "$ROOT" "$SRC2"
    rm -rf "$SRC2/target"
fi

TARGET1="$TMP/target-a"
TARGET2="$TMP/target-b"

build_one() {
    local src="$1" target="$2"
    (
        cd "$src"
        CARGO_TARGET_DIR="$target" CARGO_INCREMENTAL=0 \
            cargo +"$TOOLCHAIN" build --locked --release --features udp-carrier
    ) >/dev/null
}

echo "== build 1 (target-a) =="
build_one "$SRC1" "$TARGET1"
echo "== build 2 (target-b) =="
if [[ $SECOND_SOURCE -eq 1 ]]; then
    build_one "$SRC2" "$TARGET2"
else
    build_one "$SRC1" "$TARGET2"
fi

BIN1="$TARGET1/release/baft-tunnel"
BIN2="$TARGET2/release/baft-tunnel"

H1="$(sha256sum "$BIN1" | cut -d' ' -f1)"
H2="$(sha256sum "$BIN2" | cut -d' ' -f1)"
echo "build1 sha256=$H1"
echo "build2 sha256=$H2"
[[ "$H1" == "$H2" ]] || { echo "::error::independent rebuilds differ" >&2; exit 1; }
echo "REPRODUCIBLE_BINARY=PASS"

# glibc floor: enforce 2.35 when the host can produce it; on a newer host (e.g. 24.04)
# the binary legitimately needs that host's glibc, so report HOST_LIMIT instead of failing.
host_glibc="$(ldd --version 2>/dev/null | head -n1 | grep -oE '[0-9]+\.[0-9]+' | tail -1)"
host_glibc="${host_glibc:-0.0}"
need="$(objdump -T "$BIN1" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)"
echo "glibc floor: GLIBC_$need (host glibc $host_glibc)"
if [[ "$(printf '%s\n2.35\n' "$need" | sort -V | tail -1)" == "2.35" ]]; then
    echo "GLIBC_FLOOR=PASS"
elif [[ "$(printf '%s\n%s\n' "$host_glibc" "2.35" | sort -V | tail -1)" == "2.35" ]]; then
    echo "::error::baft-tunnel needs GLIBC_$need; supported floor is 2.35" >&2
    exit 1
else
    echo "GLIBC_FLOOR=HOST_LIMIT (host glibc $host_glibc > 2.35; release builds on ubuntu-22.04)"
fi

# datagram ALPN present in the built binary
alpn_count="$(strings -a "$BIN1" | grep -c 'baft-udp-datagram/1' || true)"
[[ "$alpn_count" -ge 1 ]] \
    || { echo "::error::the release binary does not carry the datagram plane ALPN" >&2; exit 1; }
echo "DATAGRAM_ALPN=PASS"

# portability: the release binary must not embed the source tree or a user home path,
# and must not carry a RUNPATH/RPATH (it must be relocatable).
leak_count="$(strings -a "$BIN1" | grep -cF "$ROOT" || true)"
home_leak_count="$(strings -a "$BIN1" | grep -cE '/home/[^/]+/' || true)"
[[ "$leak_count" -eq 0 ]] \
    || { echo "::error::release binary leaks source-tree path ($ROOT): $leak_count occurrence(s)" >&2; exit 1; }
[[ "$home_leak_count" -eq 0 ]] \
    || { echo "::error::release binary leaks a home directory path: $home_leak_count occurrence(s)" >&2; exit 1; }
if readelf -d "$BIN1" 2>/dev/null | grep -qiE 'rpath|runpath'; then
    echo "::error::release binary carries RPATH/RUNPATH (not relocatable)" >&2
    exit 1
fi
echo "PORTABILITY=PASS"

# stage the install package from build 1
PKGNAME="baft-tunnel-verify-linux-x86_64"
PKGROOT="$TMP/pkg/$PKGNAME"
mkdir -p "$PKGROOT/scripts/pki"
install -m 0755 "$BIN1" "$PKGROOT/baft-tunnel"
for f in "$ROOT"/scripts/*.sh "$ROOT"/scripts/pki/*.sh; do
    [[ -e "$f" ]] || continue
    case "$(basename "$f")" in
        test-*|test.sh|apply-branch-protection.sh|build-baft-engine.sh|baft-validate-golden.sh) continue ;;
    esac
    rel="${f#"$ROOT"/}"
    mkdir -p "$PKGROOT/$(dirname "$rel")"
    install -m 0755 "$f" "$PKGROOT/$rel"
done
cp -R "$ROOT/systemd" "$PKGROOT/systemd"
install -m 0644 "$ROOT/docs/quickstart.en.md" "$PKGROOT/QUICKSTART.en.md"
install -m 0644 "$ROOT/docs/quickstart.fa.md" "$PKGROOT/QUICKSTART.fa.md"
chmod -R u=rwX,go=rX "$PKGROOT"

TARBALL1="$TMP/${PKGNAME}.tar.gz"
tar --sort=name --mtime='UTC 1970-01-01' --owner=0 --group=0 --numeric-owner \
    -czf "$TARBALL1" -C "$TMP/pkg" "$PKGNAME"

# install smoke
CHECK="$TMP/pkg-check"
mkdir -p "$CHECK"
tar -xzf "$TARBALL1" -C "$CHECK"
bash "$CHECK/$PKGNAME/scripts/install.sh" --binary "$CHECK/$PKGNAME/baft-tunnel" \
    --destdir "$CHECK/root" --systemd-version 249 >/dev/null
cmp "$CHECK/root/usr/local/bin/baft-tunnel" "$BIN1"
installed_alpn="$(strings -a "$CHECK/root/usr/local/bin/baft-tunnel" | grep -c 'baft-udp-datagram/1' || true)"
[[ "$installed_alpn" -ge 1 ]] \
    || { echo "::error::the installed package binary lost the datagram plane" >&2; exit 1; }
echo "PACKAGE_INSTALL_SMOKE=PASS"

# tarball reproducibility: rebuild from the same staged tree and compare
TARBALL2="$TMP/${PKGNAME}-2.tar.gz"
tar --sort=name --mtime='UTC 1970-01-01' --owner=0 --group=0 --numeric-owner \
    -czf "$TARBALL2" -C "$TMP/pkg" "$PKGNAME"
HT1="$(sha256sum "$TARBALL1" | cut -d' ' -f1)"
HT2="$(sha256sum "$TARBALL2" | cut -d' ' -f1)"
echo "tarball1=$HT1"
echo "tarball2=$HT2"
[[ "$HT1" == "$HT2" ]] || { echo "::error::tarball is not byte-reproducible" >&2; exit 1; }
echo "REPRODUCIBLE_TARBALL=PASS"

# cross-build tarball reproducibility: stage from build 2 and compare to build 1's tarball
PKGROOT2="$TMP/pkg2/$PKGNAME"
mkdir -p "$PKGROOT2/scripts/pki"
install -m 0755 "$BIN2" "$PKGROOT2/baft-tunnel"
for f in "$ROOT"/scripts/*.sh "$ROOT"/scripts/pki/*.sh; do
    [[ -e "$f" ]] || continue
    case "$(basename "$f")" in
        test-*|test.sh|apply-branch-protection.sh|build-baft-engine.sh|baft-validate-golden.sh) continue ;;
    esac
    rel="${f#"$ROOT"/}"
    mkdir -p "$PKGROOT2/$(dirname "$rel")"
    install -m 0755 "$f" "$PKGROOT2/$rel"
done
cp -R "$ROOT/systemd" "$PKGROOT2/systemd"
install -m 0644 "$ROOT/docs/quickstart.en.md" "$PKGROOT2/QUICKSTART.en.md"
install -m 0644 "$ROOT/docs/quickstart.fa.md" "$PKGROOT2/QUICKSTART.fa.md"
chmod -R u=rwX,go=rX "$PKGROOT2"
TARBALL3="$TMP/${PKGNAME}-from-build2.tar.gz"
tar --sort=name --mtime='UTC 1970-01-01' --owner=0 --group=0 --numeric-owner \
    -czf "$TARBALL3" -C "$TMP/pkg2" "$PKGNAME"
HT3="$(sha256sum "$TARBALL3" | cut -d' ' -f1)"
echo "tarball-from-build2=$HT3"
[[ "$HT1" == "$HT3" ]] || { echo "::error::package tarball differs across independent builds" >&2; exit 1; }
echo "CROSS_BUILD_TARBALL=PASS"

echo "ALL_RELEASE_ARTIFACT_CHECKS=PASS"
echo "binary_sha256=$H1"
echo "tarball_sha256=$HT1"
