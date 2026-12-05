#!/usr/bin/env bash
# Records the What's New sheet's demo (the `whats-new` scene, fictional data) as a looping GIF,
# cropped to the demo and its chapter pills, for the top of a GitHub release. Needs a debug build:
# release builds have no recorder.
#   scripts/whats-new-demo.sh <mrow binary> <out.gif>
#
# Needs jq and ffmpeg, and on Linux a Vulkan driver (mesa-vulkan-drivers; Mesa 24+ lavapipe works
# without a GPU).
set -euo pipefail

bin="$1"
out="$2"
size=1240x820
# One loop of the demo: three chapters of 3.4 s and Commits at 4.8 s (src/ui/whats_new/demo.rs).
seconds=15
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

"$bin" --scene whats-new --size "$size" --theme light --tree "$work/tree.json" --snap "$work/still.png" >/dev/null
"$bin" --scene whats-new --size "$size" --theme light --video "$work/demo.mp4" --duration "$seconds" --fps 20 >/dev/null

# The demo's box and the pills under it, in points, with a margin of the sheet around them.
read -r x y w h < <(jq -r '
  [.elements[] | select(.key == "whats-new-stage" or .key == "whats-new-chapters") | .rect]
  | (map(.[0]) | min) as $x | (map(.[1]) | min) as $y
  | (map(.[0] + .[2]) | max) as $r | (map(.[1] + .[3]) | max) as $b
  | [$x - 12, $y - 12, $r - $x + 24, $b - $y + 24] | map(floor) | @tsv' "$work/tree.json")
# Frames come out at the snap's scale (2x).
scale=$(( $(ffprobe -v error -select_streams v:0 -show_entries stream=width -of csv=p=0 "$work/demo.mp4") / ${size%x*} ))
crop="crop=$((w * scale)):$((h * scale)):$((x * scale)):$((y * scale))"

ffmpeg -v error -y -i "$work/demo.mp4" -vf "$crop,scale=$((w * 3 / 2)):-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=128:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" -loop 0 "$out"
echo "wrote $out ($(du -h "$out" | cut -f1))"
