#!/usr/bin/env bash
# Fail when an installer tag pinned in the documentation is not a real published tag.
#
# The one-line install commands point at scripts/quick-install.sh on a fixed tag. A tag that was
# deleted, never pushed, or mistyped turns every copy of that command into a 404, and nothing else
# in CI would notice. This check reads the pins from the documents themselves, so it also fails if
# the wording changes and the pattern stops matching.
#
# Hard failure: a pinned tag has no remote tag, or the tag has no published release.
# Warning only: a newer version tag exists, so the pin may need a refresh (an older pin still
# installs the newest release, because the script resolves the release when it runs).
set -euo pipefail

ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
REPO_URL="${REPO_URL:-https://github.com/zarkmakerburg/BAFT-TUNNEL}"
REMOTE="${REMOTE:-origin}"
DOCS="README.md docs/quickstart.en.md docs/quickstart.fa.md"
PATTERN='BAFT-TUNNEL/v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?/scripts/quick-install\.sh'

cd "$ROOT"

pins="$(grep -ohE "$PATTERN" $DOCS \
  | sed -E 's#^BAFT-TUNNEL/([^/]+)/scripts/quick-install\.sh$#\1#' \
  | sort -u)"

if [ -z "$pins" ]; then
  echo "::error::no installer tag pin found in $DOCS; the pin check cannot guard anything"
  exit 1
fi

status=0
for tag in $pins; do
  if ! git ls-remote --exit-code --tags "$REMOTE" "refs/tags/$tag" >/dev/null 2>&1; then
    echo "::error::$tag is pinned in the documentation but no such tag exists in $REMOTE"
    status=1
    continue
  fi
  code="$(curl -s -o /dev/null -w '%{http_code}' -I "$REPO_URL/releases/download/$tag/SHA256SUMS" || echo 000)"
  case "$code" in
    30[0-9]|200)
      echo "ok: $tag is a real tag with a published release (HTTP $code)"
      ;;
    *)
      echo "::error::$tag exists as a tag but has no published release (HTTP $code); the one-line install would fail"
      status=1
      ;;
  esac
done

newest="$(git ls-remote --tags "$REMOTE" 2>/dev/null \
  | sed -n 's#.*refs/tags/\(v[0-9][0-9.]*\)$#\1#p' | sort -V | tail -n1 || true)"
if [ -n "$newest" ] && ! printf '%s\n' "$pins" | grep -qx "$newest"; then
  echo "::warning::the documentation pins $(printf '%s ' $pins)but $newest is the newest version tag; refresh the pin when that release changes the installer"
fi

exit "$status"
