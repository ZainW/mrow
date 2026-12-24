#!/bin/sh
# Times Rune's diff view without a window on the made-up big and huge diffs and prints one line a
# measure. Give it a built mrow and, to keep the lines, a file:
#   tools/bench-viewer.sh bin/mrow [runs] [out.txt]
set -eu
bin=${1:?usage: tools/bench-viewer.sh <mrow> [runs] [out]}
runs=${2:-30}
out=${3:-/dev/stdout}
home=$(mktemp -d "${TMPDIR:-/tmp}/mrow-bench.XXXXXX")
trap 'rm -rf "$home"' EXIT
for fixture in big huge; do
  env -u WAYLAND_DISPLAY -u DISPLAY HOME="$home" XDG_CONFIG_HOME="$home/.config" XDG_CACHE_HOME="$home/.cache" \
    XDG_DATA_HOME="$home/.local/share" "$bin" --bench-viewer "$fixture" "$runs"
done > "$out"
