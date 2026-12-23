#!/usr/bin/env bash
# usage: .github/scripts/rules.sh [base commit]
set -euo pipefail

BASE="${1:-}"
cd "$(git rev-parse --show-toplevel)"
fail=0
problem() {
  echo "::error file=$1,line=$2::$3"
  fail=1
}

outside_tests() {
  awk '
    FNR == 1 { tests = 0; held = "" }
    held != "" { if ($0 ~ /^mod tests/) tests = 1; held = "" }
    /^#\[cfg\(test\)\]/ { held = $0 }
    !tests { print FILENAME ":" FNR ":" $0 }
  ' "$@"
}

flag() {
  local why="$1" found="$2" file line
  while IFS=: read -r file line _; do
    if [[ -n "$file" ]]; then problem "$file" "$line" "$why"; fi
  done <<<"$found"
}

ui=()
while IFS= read -r f; do ui+=("$f"); done < <(git ls-files 'apps/desktop/src/ui/*.rs' apps/desktop/src/app.rs | grep -v 'tests\.rs$')
rust=()
while IFS= read -r f; do rust+=("$f"); done < <(git ls-files 'apps/desktop/src/*.rs' | grep -v 'tests\.rs$')

flag 'Views work for both forges: write kind.name(), kind.noun(), kind.plural_noun() or kind.reference_mark().' \
  "$(outside_tests "${ui[@]}" | grep -E '"[^"]*(GitLab|GitHub|[Mm]erge request|[Pp]ull request)[^"]*"' || true)"

flag 'People are told about a "message", not a toast.' \
  "$(outside_tests "${ui[@]}" | grep -E '"([^"]* )?[Tt]oasts?[ .,!?][^"]*"|"[^"]* [Tt]oasts?"' || true)"

flag 'Ask platform::keys_as_mac() how to write a key; other platform differences go in src/platform.rs or src/data/paths.rs.' \
  "$(outside_tests "${ui[@]}" | grep 'target_os' | grep -Ev '^apps/desktop/src/ui/(actions|theme|tips|windows)\.rs:|cfg\(all\(test' || true)"

flag 'Reach a forge through src/data/cli.rs, which runs gh and glab; Mrow never holds a token.' \
  "$(outside_tests "${rust[@]}" | grep -E 'Command::new\("(gh|glab)"\)|"https://api\.github\.com|"PRIVATE-TOKEN|"Authorization' | grep -v '^apps/desktop/src/data/cli\.rs:' || true)"

for f in .github/workflows/*.yml; do
  if grep -q '^  pull_request:' "$f"; then
    flag 'CI minutes are scarce: pull request checks stay static and quick, with no builds, tests, matrix, macOS or runs on push. Builds belong in release.yml.' \
      "$(grep -EnH '^  push:|runs-on:.*macos|matrix:|cargo (build|test|run)|pnpm .*build' "$f" || true)"
  fi
done

if [[ -n "$BASE" ]] && git rev-parse -q --verify "$BASE^{commit}" >/dev/null; then
  if ! git diff --quiet "$BASE"...HEAD -- apps/desktop/packaging/update-key.hex; then
    problem apps/desktop/packaging/update-key.hex 1 "Installed copies trust only the old key: changing this strands every one of them unless the UPDATE_SIGNING_KEY secret still signs with it."
  fi
  while IFS= read -r title; do
    if [[ ! "$title" =~ ^(feat|fix|perf|refactor|docs|chore|test|ci|build|style|revert)(\([a-z0-9-]+\))?!?:\  ]]; then
      problem CHANGELOG.md 1 "Commit titles become the changelog, so write a conventional one (fix: …, feat: …, chore: …; fix(web): … for the site): $title"
    fi
  done < <(git log --no-merges --format=%s "$BASE"..HEAD)
fi

if ((fail)); then exit 1; fi
echo "The rules hold."
