#!/usr/bin/env bash
# Unified product source gate. Usage: scripts/release/check-compatibility.sh [ROOT]
# RELEASE_VERSION_NAME checks a release build before the Android draft override.
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
"${PYTHON:-python3}" - "$root" <<'PY'
import json
import os
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
android = root / "android/operator-app/app"
panel = root / "panel-react"
version_pattern = r"[0-9]+\.[0-9]+\.[0-9]+"


def fail(message):
    sys.exit(f"::error::{message}\nINCOMPATIBLE: {message}")


def read(path):
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeError):
        fail(f"missing or unreadable file: {path.relative_to(root)}")


# Read the literal [package] version, not a dependency version. Ubuntu 22.04
# ships Python 3.10, so this check cannot depend on tomllib.
package = re.search(r"(?ms)^\[package\][ \t]*$(.*?)(?=^\[|\Z)", read(root / "Cargo.toml"))
if not package or not re.search(r'^name\s*=\s*"baft-tunnel"\s*$', package[1], re.M):
    fail("expected [package] baft-tunnel in Cargo.toml")
version = re.search(rf'^version\s*=\s*"({version_pattern})"\s*$', package[1], re.M)
if not version:
    fail("expected X.Y.Z package version in Cargo.toml")
product = version[1]
print(f"product_version={product}")

# Inspect quoted route literals, including JS templates and Kotlin interpolations.
# This is a source consistency check. Endpoint tests cover actual request behaviour.
tokens = re.compile(r"""
    //[^\n]* | /\*[\s\S]*?\*/
    | "(?:\\.|[^"\\\n])*"
    | '(?:\\.|[^'\\\n])*'
    | `(?:\\.|[^`\\])*`
""", re.X)
route_path = re.compile(r"(?:\$(?:\{[^{}\n]+\}|\w+))?/(v[0-9]+)(?:/|$)")
api = "v1"  # A breaking change also needs a migration note and updated manifest.


def check_routes(component, sources):
    found = False
    for path in sources:
        source = read(path)
        if path.suffix == ".rs":
            # The rustfmt-formatted test module includes intentionally rejected requests.
            source = re.sub(r"(?ms)^#\[cfg\(test\)\]\s*mod tests\s*\{.*?^\}", "", source)
        for token in tokens.finditer(source):
            if token[0].startswith("/"):
                continue
            route = route_path.match(token[0][1:-1])
            if route:
                found = True
                if route[1] != api:
                    line = source.count("\n", 0, token.start()) + 1
                    fail(f"{path.relative_to(root)}:{line}: expected {api}, found {route[1]}")
    if not found:
        fail(f"no versioned route literals in {component}")


check_routes("Agent", [root / "src/agent.rs"])
check_routes("panel", (p for p in (panel / "src").rglob("*")
                       if p.suffix in {".ts", ".tsx", ".js", ".jsx", ".mjs", ".mts"}))
check_routes("Android", (p for p in (android / "src/main/java").rglob("*")
                         if p.suffix in {".kt", ".java"}))
print(f"api_compatibility_version={api}")
print(f"ui_api_version={api} (panel and android)")

try:
    record = json.loads(read(panel / "package.json"))
except ValueError:
    fail("invalid panel-react/package.json")
internal = record.get("version") if isinstance(record, dict) else None
if not isinstance(internal, str) or not re.fullmatch(version_pattern + r"([-+][\w.+-]+)?", internal):
    fail("invalid top-level version in panel-react/package.json")
print(f"panel_internal_version={internal}")

gradle = tokens.sub(lambda m: " " if m[0].startswith("/") else m[0], read(android / "build.gradle.kts"))


def assignment(key, pattern):
    values = re.findall(rf"^[ \t]*{key}[ \t]*=[ \t]*(.*)$", gradle, re.M)
    if len(values) != 1 or not re.fullmatch(pattern, values[0].strip()):
        fail(f"expected a single literal {key} in Android build.gradle.kts")
    return values[0].strip()


code = assignment("versionCode", r"[1-9][0-9]{0,9}")
if int(code) > 2**31 - 1:
    fail("Android versionCode exceeds Int.MAX_VALUE")
name = assignment("versionName", rf'"{version_pattern}(-draft)?"')[1:-1]
requested = os.environ.get("RELEASE_VERSION_NAME")
if requested:
    if requested != product:
        fail(f"RELEASE_VERSION_NAME must equal product version {product}")
    if name.endswith("-draft"):
        print(f"note: the release build must override the source draft with {product}")
    elif name != product:
        fail(f"Android versionName must equal product version {product} or be a draft")
print(f"android_version_name={name}")
print(f"android_version_code={code}")
print(f"COMPATIBLE product={product} api={api} panel_internal={internal} android={name}/{code}")
PY
