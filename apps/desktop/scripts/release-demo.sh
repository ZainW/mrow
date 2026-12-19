#!/usr/bin/env bash
# Puts a GIF of the What's New demo into a published GitHub release: records it here with a debug
# build (release builds have no recorder), uploads it, and writes the release's notes again with
# the GIF under the hero's title. It also records the demo as web video into
# apps/web/public/whats-new/<version>/ for the site's /changelog. The release workflow deploys the
# site before this exists, so on main with nothing else staged it commits those files as
# `chore(web): What's New demo for <version>` and pushes, which redeploys the site; anywhere else
# it leaves them and prints the git commands. release.sh runs it once a release is out; run it by
# hand for an older one:
#   scripts/release-demo.sh 0.4.0
#
# Needs gh, jq and ffmpeg. The demo is drawn from this checkout's code.
set -euo pipefail

cd "$(dirname "$0")/.."
REPO="ZainW/mrow"
VERSION="${1:?usage: scripts/release-demo.sh <version>}"
GIF="whats-new-$VERSION.gif"
URL="https://github.com/$REPO/releases/download/v$VERSION/$GIF"

cargo build -q
if [[ -z "$(target/debug/mrow --release-notes "$VERSION")" ]]; then
  echo "$VERSION has no What's New entry; its release keeps the notes it has."
  exit 0
fi
if ! target/debug/mrow --release-notes "$VERSION" "$URL" | grep -qF "$URL"; then
  echo "$VERSION's What's New entry has no demo; its release keeps the notes it has."
  exit 0
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# Every change, as the release workflow wrote it under the entry.
gh release view -R "$REPO" "v$VERSION" --json body --jq .body | sed -n '/^## Every change$/,$p' >"$work/changes.md"
if [[ ! -s "$work/changes.md" ]]; then
  echo "v$VERSION's notes have no \"## Every change\"; left as they are." >&2
  exit 1
fi
scripts/whats-new-demo.sh target/debug/mrow "$work/$GIF" "$VERSION" 2>/dev/null
gh release upload -R "$REPO" "v$VERSION" "$work/$GIF" --clobber
{ target/debug/mrow --release-notes "$VERSION" "$URL"; cat "$work/changes.md"; } >"$work/notes.md"
gh release edit -R "$REPO" "v$VERSION" --notes-file "$work/notes.md" >/dev/null
echo "v$VERSION now shows its demo: https://github.com/$REPO/releases/tag/v$VERSION"

# The same demo as web video, for the site.
web="../web/public/whats-new/$VERSION"
scripts/whats-new-demo.sh target/debug/mrow --web "$web" "$VERSION" 2>/dev/null
cd ../..
rel="apps/web/public/whats-new/$VERSION"
msg="chore(web): What's New demo for $VERSION"
if [[ "$(git branch --show-current)" == "main" && -z "$(git diff --cached --name-only)" ]]; then
  git add "$rel"
  if git diff --cached --quiet -- "$rel"; then
    echo "The site already has this demo."
  else
    git commit -m "$msg" -- "$rel"
    git push
    echo "Pushed the demo; deploy-web.yml redeploys the site."
  fi
else
  echo "Not on main with a clean index, so the site's demo files are left uncommitted. To publish them:"
  echo "  git add $rel && git commit -m \"$msg\" -- $rel && git push"
fi
