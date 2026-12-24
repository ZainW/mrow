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

# Leaves out what only tests build: rustfmt ends such an item with a `;` on its line or a `}` in the first column.
outside_tests() {
  awk '
    FNR == 1 { held = inside = 0 }
    inside { if (/^}/) inside = 0; next }
    /^#\[cfg\((all\()?test[,)]/ { held = 1; next }
    held && /^(#|\/\/)/ { next }
    held { held = 0; inside = /\{$/; next }
    { print FILENAME ":" FNR ":" $0 }
  ' "$@"
}

flag() {
  local why="$1" found="$2" file line
  while IFS=: read -r file line _; do
    if [[ -n "$file" ]]; then problem "$file" "$line" "$why"; fi
  done <<<"$found"
}

tests='(/tests/|tests\.rs$|/test_support\.rs$)'
ui=()
while IFS= read -r f; do ui+=("$f"); done < <(git ls-files 'apps/desktop/src/ui/*.rs' apps/desktop/src/app.rs | grep -Ev "$tests")
rust=()
while IFS= read -r f; do rust+=("$f"); done < <(git ls-files 'apps/desktop/src/*.rs' | grep -Ev "$tests")

flag 'Views work for both forges: write kind.name(), kind.noun(), kind.plural_noun() or kind.reference_mark().' \
  "$(outside_tests "${ui[@]}" | grep -E '"[^"]*(GitLab|GitHub|[Mm]erge request|[Pp]ull request)[^"]*"' || true)"

flag 'People are told about a "message", not a toast.' \
  "$(outside_tests "${ui[@]}" | grep -E '"([^"]* )?[Tt]oasts?[ .,!?][^"]*"|"[^"]* [Tt]oasts?"' || true)"

platform="$(outside_tests "${rust[@]}" | grep -E 'target_os|target_family|consts::OS' | grep -Ev '^apps/desktop/src/(platform|data/paths)\.rs:' || true)"
while read -r f allowed; do
  here="$(grep "^apps/desktop/src/$f:" <<<"$platform" || true)"
  if (($(grep -c . <<<"$here") <= allowed)); then
    platform="$(grep -v "^apps/desktop/src/$f:" <<<"$platform" || true)"
  fi
done <<'ALLOWED'
data/prefs.rs 3
data/update.rs 5
ui/actions.rs 3
ui/theme.rs 1
ui/tips.rs 1
ui/windows.rs 2
ALLOWED
flag 'Platform differences go in src/platform.rs or src/data/paths.rs, and platform::keys_as_mac() says how to write a key. The few files that have some already are counted in rules.sh.' "$platform"

flag 'Reach a forge through src/data/cli.rs, which runs gh and glab; Mrow never holds a token.' \
  "$(outside_tests "${rust[@]}" | grep -E 'Command::new\("(gh|glab)"\)|"https://api\.github\.com|"PRIVATE-TOKEN|"Authorization' | grep -v '^apps/desktop/src/data/cli\.rs:' || true)"

for f in .github/workflows/*.yml; do
  if grep -Eq "^[\"']?on[\"']?:.*pull_request|^ +(- +)?[\"']?pull_request(_target)?[\"']?:?[[:space:]]*(#.*)?$" "$f"; then
    found="$(grep -EnH "^[\"']?on[\"']?:.*push|^ +(- +)?push:?[[:space:]]*$|runs-on:.*macos|matrix:|cargo (build|test|run|nextest)|pnpm +(-[^ ]+ +([^ -][^ ]* +)?)*(run +)?(build|test)([:[:space:]]|$)|vite build|vitest|scripts/(test|install|dmg|package-linux|docker-linux|release|release-demo|whats-new-demo)\.sh" "$f" || true)"
    # check-desktop is the one check that also runs on main. A cache is scoped to the branch that
    # saved it, so main is the only place a cache the next pull request can read gets written: one
    # 45s run per merge takes 45s off each of the pull requests after it. The rest of this rule
    # still applies to it, which is why it is named here rather than exempted.
    if [[ "$f" == .github/workflows/check-desktop.yml ]]; then
      found="$(grep -Ev "^$f:[0-9]+: +(- +)?push:?[[:space:]]*$" <<<"$found" || true)"
    fi
    flag 'CI minutes are scarce: pull request checks stay static and quick, with no builds, tests, matrix, macOS or runs on push. Builds belong in release.yml.' "$found"
  fi
done

if ! apps/blood/tools/embed.sh --print | cmp -s - apps/blood/data/embedded.blood; then
  problem apps/blood/data/embedded.blood 1 "The Blood app has the version and the release notes of the Rust one built in: run apps/blood/tools/embed.sh and commit what it writes."
fi

pinned="$(sed -n 's/^ *toolchain: "\(.*\)"$/\1/p' apps/blood/workspace.blood)"
if [[ -z "$pinned" ]] || ! grep -qx "  BLOOD_VERSION: $pinned" .github/workflows/publish-blood.yml; then
  problem .github/workflows/publish-blood.yml 1 "Publishing installs another Blood than apps/blood/workspace.blood pins (${pinned:-none found}): set BLOOD_VERSION and the three checksums, which the release's SHA256SUMS.txt lists."
fi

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
