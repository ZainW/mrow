#!/usr/bin/env bash
# usage:
#   scripts/release.sh            # next patch version
#   scripts/release.sh minor      # or major
#   scripts/release.sh 1.4.0      # an exact version
#   scripts/release.sh minor --no-sheet  # without a What's New entry: installed copies show no sheet
#   scripts/release.sh --preview  # print the changelog the next release would get (needs git-cliff)
# Needs gh and jq.
set -euo pipefail

cd "$(dirname "$0")/../../.."
REPO="ZainW/mrow"
usage() {
  echo "usage: scripts/release.sh [patch|minor|major|X.Y.Z|--preview] [--no-sheet]" >&2
  exit 2
}
ARG=""
SHEET=1
for given in "$@"; do
  if [[ "$given" == "--no-sheet" ]]; then
    SHEET=0
  elif [[ -z "$given" || -n "$ARG" ]]; then
    usage
  else
    ARG="$given"
  fi
done
ARG="${ARG:-patch}"

if [[ "$ARG" == "--preview" ]]; then
  git-cliff --config cliff.toml --unreleased --strip all
  exit 0
fi

if [[ "$ARG" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  INPUTS=(-f "version=$ARG")
elif [[ "$ARG" =~ ^(patch|minor|major)$ ]]; then
  INPUTS=(-f "bump=$ARG")
else
  usage
fi

git fetch -q --tags origin main
if [[ -n "$(git log origin/main..HEAD --oneline 2>/dev/null)" && "$(git rev-parse --abbrev-ref HEAD)" == "main" ]]; then
  echo "Your main has commits origin doesn't; push them first (releases build origin/main)." >&2
  exit 1
fi

if ((SHEET)); then
  # As release.yml picks it.
  LAST="$(git describe --tags --abbrev=0 --match 'v[0-9]*' origin/main 2>/dev/null || true)"
  if [[ "$ARG" == *.* ]]; then
    NEXT="$ARG"
  elif [[ -z "$LAST" ]]; then
    NEXT="$(git show origin/main:apps/desktop/Cargo.toml | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)"
  else
    IFS=. read -r major minor patch <<<"${LAST#v}"
    case "$ARG" in
      major) NEXT="$((major + 1)).0.0" ;;
      minor) NEXT="$major.$((minor + 1)).0" ;;
      patch) NEXT="$major.$minor.$((patch + 1))" ;;
    esac
  fi
  if ! git show origin/main:apps/desktop/src/data/releases.json | jq -e --arg v "$NEXT" 'any(.[]; .version == $v)' >/dev/null; then
    echo "apps/desktop/src/data/releases.json on main has no entry for $NEXT, so its What's New sheet, release notes and demo would be missing. Add one, or pass --no-sheet." >&2
    exit 1
  fi
fi

gh workflow run release.yml -R "$REPO" --ref main "${INPUTS[@]}"
sleep 3
RUN="$(gh run list -R "$REPO" --workflow release.yml --limit 1 --json databaseId --jq '.[0].databaseId')"
echo "https://github.com/$REPO/actions/runs/$RUN"
gh run watch -R "$REPO" "$RUN" --exit-status

VERSION="$(gh release view -R "$REPO" --json tagName --jq .tagName)"
apps/desktop/scripts/release-demo.sh "${VERSION#v}"
