#!/usr/bin/env bash
# Puts a GIF of the What's New demo into a published GitHub release: records it here with a debug
# build (release builds have no recorder), uploads it, and writes the release's notes again with
# the GIF under the hero's title. release.sh runs it once a release is out; run it by hand for an
# older one:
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
scripts/whats-new-demo.sh target/debug/mrow "$work/$GIF" 2>/dev/null
gh release upload -R "$REPO" "v$VERSION" "$work/$GIF" --clobber
{ target/debug/mrow --release-notes "$VERSION" "$URL"; cat "$work/changes.md"; } >"$work/notes.md"
gh release edit -R "$REPO" "v$VERSION" --notes-file "$work/notes.md" >/dev/null
echo "v$VERSION now shows its demo: https://github.com/$REPO/releases/tag/v$VERSION"
