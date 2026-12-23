#!/usr/bin/env bash
# usage: scripts/test.sh [part of a test's name]     (JOBS=4 for fewer processes)
set -euo pipefail

cd "$(dirname "$0")/.."
cores="$(getconf _NPROCESSORS_ONLN)"
JOBS="${JOBS:-$((cores > 16 ? 16 : cores))}"
dir="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$dir"' EXIT

cargo test --no-run --color never 2>&1 | tee "$dir/build" >&2
bin="$(sed -n 's/^ *Executable unittests .*(\(.*\))$/\1/p' "$dir/build")"
"$bin" --list "$@" 2>/dev/null | sed -n 's/: test$//p' >"$dir/names"
if [[ ! -s "$dir/names" ]]; then
  echo "No test's name has that in it." >&2
  exit 1
fi
awk -v jobs="$JOBS" -v dir="$dir" '{ print >(dir "/part-" NR % jobs) }' "$dir/names"

# Tests that use the settings take one lock (test_support::serial), which only one process shares.
running=()
for part in "$dir"/part-*; do
  xargs "$bin" --exact --test-threads 2 <"$part" >"$part.log" 2>&1 &
  running+=("$!")
done
failed=0
for pid in "${running[@]}"; do wait "$pid" || failed=1; done

for part in "$dir"/part-*[0-9]; do
  if ! grep -q '^test result: ok' "$part.log"; then
    if grep -q '^failures:$' "$part.log"; then sed -n '/^failures:$/,$p' "$part.log"; else cat "$part.log"; fi
  fi
done
cat "$dir"/part-*.log | awk '/^test result:/ { passed += $4; failed += $6; ignored += $8 } END { printf "%d passed, %d failed, %d ignored\n", passed, failed, ignored }'
exit "$failed"
