#!/usr/bin/env bash
# Records the What's New sheet's demo (the `whats-new` scene, fictional data) as a looping GIF,
# cropped to the demo and its chapter pills, for the top of a GitHub release. Needs a debug build:
# release builds have no recorder.
#   scripts/whats-new-demo.sh <mrow binary> <out.gif>
#
# With --web, writes the site's media into a directory instead: demo-<light|dark>.webm and .mp4
# at the recording's native 2x scale, poster-<theme>.jpg (the end of the Inline chapter) and
# demo.json (the videos' size in CSS pixels).
#   scripts/whats-new-demo.sh <mrow binary> --web <dir>
#
# Needs jq and ffmpeg, and on Linux a Vulkan driver (mesa-vulkan-drivers; Mesa 24+ lavapipe works
# without a GPU).
set -euo pipefail

bin="$1"
mode="$2"
size=1240x820
# One loop of the demo (src/ui/whats_new/demo.rs): three chapters of 3.4 s, then Commits at 4.8 s.
chapter=3.4
commits=4.8
seconds=$(awk -v c="$chapter" -v m="$commits" 'BEGIN { print int(3 * c + m + 0.999) }')
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Records the demo in a theme and sets x y w h (the crop, in points) and scale (frames per point).
record() {
  local theme="$1"
  "$bin" --scene whats-new --size "$size" --theme "$theme" --tree "$work/tree.json" --snap "$work/still.png" >/dev/null
  "$bin" --scene whats-new --size "$size" --theme "$theme" --video "$work/demo.mp4" --duration "$seconds" --fps "$2" >/dev/null
  # The demo's box and the pills under it, in points, with a margin of the sheet around them.
  read -r x y w h < <(jq -r '
    [.elements[] | select(.key == "whats-new-stage" or .key == "whats-new-chapters") | .rect]
    | (map(.[0]) | min) as $x | (map(.[1]) | min) as $y
    | (map(.[0] + .[2]) | max) as $r | (map(.[1] + .[3]) | max) as $b
    | [$x - 12, $y - 12, $r - $x + 24, $b - $y + 24] | map(floor) | @tsv' "$work/tree.json")
  # Frames come out at the snap's scale (2x).
  scale=$(( $(ffprobe -v error -select_streams v:0 -show_entries stream=width -of csv=p=0 "$work/demo.mp4") / ${size%x*} ))
}

if [[ "$mode" != "--web" ]]; then
  out="$mode"
  record light 20
  crop="crop=$((w * scale)):$((h * scale)):$((x * scale)):$((y * scale))"
  ffmpeg -v error -y -i "$work/demo.mp4" -vf "$crop,scale=$((w * 3 / 2)):-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=128:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" -loop 0 "$out"
  echo "wrote $out ($(du -h "$out" | cut -f1))"
  exit 0
fi

dir="${3:?usage: scripts/whats-new-demo.sh <mrow binary> --web <dir>}"
mkdir -p "$dir"
# The end of the Inline chapter, just before Split takes over, so its pill is full. The recording
# runs about 0.35 s ahead of the chapter clock, so the margin is wider than the pill needs.
poster_at=$(awk -v c="$chapter" 'BEGIN { print 2 * c - 0.4 }')
for theme in light dark; do
  record "$theme" 24
  # Even dimensions, at the native scale.
  cw=$((w * scale / 2 * 2))
  ch=$((h * scale / 2 * 2))
  crop="crop=$cw:$ch:$((x * scale)):$((y * scale))"
  ffmpeg -v error -y -i "$work/demo.mp4" -vf "$crop" -an -c:v libvpx-vp9 -crf 34 -b:v 0 -row-mt 1 -pix_fmt yuv420p "$dir/demo-$theme.webm"
  ffmpeg -v error -y -i "$work/demo.mp4" -vf "$crop" -an -c:v libx264 -crf 22 -pix_fmt yuv420p -movflags +faststart "$dir/demo-$theme.mp4"
  ffmpeg -v error -y -ss "$poster_at" -i "$work/demo.mp4" -vf "$crop" -frames:v 1 -q:v 3 -update 1 "$dir/poster-$theme.jpg"
  printf '{"width": %d, "height": %d}\n' $((cw / 2)) $((ch / 2)) >"$dir/demo.json"
done
for f in "$dir"/demo-*.webm "$dir"/demo-*.mp4 "$dir"/poster-*.jpg "$dir"/demo.json; do
  bytes=$(stat -c %s "$f" 2>/dev/null || stat -f %z "$f")
  echo "wrote $f ($bytes bytes)"
  if ((bytes >= 2000000)); then
    echo "$f is over 2 MB; hygiene.sh will reject it." >&2
    exit 1
  fi
done
