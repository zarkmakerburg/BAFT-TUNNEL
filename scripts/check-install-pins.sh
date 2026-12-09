#!/usr/bin/env bash
# Fail when an installer tag pinned in the documentation is not a real published tag.
#
# The one-line install commands point at scripts/quick-install.sh on a fixed tag. A tag that was
# deleted, never pushed, or mistyped turns every copy of that command into a 404, and nothing else
# in CI would notice. This check reads the pins from the documents themselves, so it also fails if
# the wording changes and the pattern stops matching.
#
# Hard failure: a pinned tag has no remote tag, or the tag has no published release.
# Warning only: a newer tag has a published release, or the remote could not be reached. A network
# outage must not fail the required lab-config job, and a tag without a release (the burned
# v0.6.0) is not a newer release, so it does not trigger the warning either.
#
# An older pin still installs the newest release, because the script resolves the release when it
# runs. That is why lag is reported, not blocked.
set -euo pipefail

ROOT="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
REPO_URL="${REPO_URL:-https://github.com/zarkmakerburg/BAFT-TUNNEL}"
REMOTE="${REMOTE:-origin}"
ATTEMPTS="${ATTEMPTS:-3}"
BACKOFF="${BACKOFF:-2}"
DOCS="README.md docs/quickstart.en.md docs/quickstart.fa.md"
PATTERN='BAFT-TUNNEL/v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?/scripts/quick-install\.sh'

cd "$ROOT"

# No answer, a rate limit or a server error says nothing about the tag, so it is retried.
is_transient_status() {
  case "$1" in
    000|429|5??) return 0 ;;
    *) return 1 ;;
  esac
}

# Print the HTTP status of a release asset. curl retries a transient failure itself: a timeout, a
# refused connection, or an HTTP 408, 429 or 5xx answer. A 404 is a real answer, not a transient
# one, so curl returns it at once instead of retrying it three times. --retry counts retries, so
# ATTEMPTS attempts mean --retry ATTEMPTS-1.
release_status() {
  code="$(curl -s -o /dev/null -w '%{http_code}' --head --max-time 20 \
    --retry "$((ATTEMPTS - 1))" --retry-delay "$BACKOFF" --retry-max-time 60 --retry-connrefused \
    "$1" 2>/dev/null)" || true
  printf '%s\n' "${code:-000}"
}

# Print exists, missing or unknown for a tag. git ls-remote exits 2 when no ref matches.
tag_state() {
  tag="$1"
  attempt=0
  while :; do
    rc=0
    git ls-remote --exit-code --tags "$REMOTE" "refs/tags/$tag" >/dev/null 2>&1 || rc=$?
    attempt=$((attempt + 1))
    case "$rc" in
      0) echo exists; return 0 ;;
      2) echo missing; return 0 ;;
    esac
    if [ "$attempt" -ge "$ATTEMPTS" ]; then echo unknown; return 0; fi
    echo "retry $attempt/$ATTEMPTS: git ls-remote for $tag failed (rc=$rc); waiting $((attempt * BACKOFF))s" >&2
    sleep $((attempt * BACKOFF))
  done
}

pins="$(grep -ohE "$PATTERN" $DOCS \
  | sed -E 's#^BAFT-TUNNEL/([^/]+)/scripts/quick-install\.sh$#\1#' \
  | sort -u)"

if [ -z "$pins" ]; then
  echo "::error::no installer tag pin found in $DOCS; the pin check cannot guard anything"
  exit 1
fi

status=0
for tag in $pins; do
  state="$(tag_state "$tag")"
  case "$state" in
    missing)
      echo "::error::$tag is pinned in the documentation but no such tag exists in $REMOTE"
      status=1
      continue
      ;;
    unknown)
      echo "::warning::could not reach $REMOTE to verify $tag; the pin check skipped this run, so a deleted tag would not be caught until the network recovers"
      continue
      ;;
  esac
  code="$(release_status "$REPO_URL/releases/download/$tag/SHA256SUMS")"
  if is_transient_status "$code"; then
    echo "::warning::could not read the release of $tag (HTTP $code); the pin check skipped this run"
    continue
  fi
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

# Newest version tag that actually has a published release. v0.6.0 is a burned tag with no
# release, so it must not be reported as the release the pin should follow.
tags="$(git ls-remote --tags "$REMOTE" 2>/dev/null \
  | sed -n 's#.*refs/tags/\(v[0-9][0-9.]*\)$#\1#p' | sort -rV || true)"
newest=""
while IFS= read -r tag; do
  [ -n "$tag" ] || continue
  code="$(release_status "$REPO_URL/releases/download/$tag/SHA256SUMS")"
  if is_transient_status "$code"; then
    echo "could not read the newest published release (HTTP $code); skipping the lag warning" >&2
    break
  fi
  case "$code" in
    30[0-9]|200)
      newest="$tag"
      break
      ;;
  esac
done <<EOF
$tags
EOF

if [ -n "$newest" ] && ! printf '%s\n' "$pins" | grep -qx "$newest"; then
  echo "::warning::the documentation pins $(printf '%s ' $pins)but $newest has the newest published release; refresh the pin when that release changes the installer"
fi

exit "$status"
