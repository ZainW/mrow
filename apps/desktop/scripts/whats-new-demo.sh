#!/usr/bin/env bash
# Needs jq and ffmpeg, and on Linux a Vulkan driver (mesa-vulkan-drivers; Mesa 24+ lavapipe works
# without a GPU).
set -euo pipefail
export MROW_SCENE_KEYS=mac

usage="usage: scripts/whats-new-demo.sh <mrow binary> <out.gif>|--web <dir> [version]"
bin="${1:?$usage}"
mode="${2:?$usage}"
if [[ "$mode" == "--web" ]]; then
  dir="${3:?$usage}"
  version="${4:-}"
else
  version="${3:-}"
fi
size=1240x820
if [[ -n "$version" ]]; then
  export MROW_WHATS_NEW="$version"
  timing="$("$bin" --demo-timing "$version")"
else
  unset MROW_WHATS_NEW
  timing="$("$bin" --demo-timing)"
fi
if [[ -z "$timing" ]]; then
  echo "${version:-No entry} has no demo to record." >&2
  exit 1
fi
seconds=$(jq -r .seconds <<<"$timing")
poster_at=$(jq -r .poster <<<"$timing")
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

record() {
  local theme="$1"
  "$bin" --scene whats-new --size "$size" --theme "$theme" --tree "$work/tree.json" --snap "$work/still.png" >/dev/null
  "$bin" --scene whats-new --size "$size" --theme "$theme" --video "$work/demo.mp4" --duration "$seconds" --fps "$2" >/dev/null
  read -r x y w h < <(jq -r '
    [.elements[] | select(.key == "whats-new-stage" or .key == "whats-new-chapters") | .rect]
    | (map(.[0]) | min) as $x | (map(.[1]) | min) as $y
    | (map(.[0] + .[2]) | max) as $r | (map(.[1] + .[3]) | max) as $b
    | [$x - 12, $y - 12, $r - $x + 24, $b - $y + 24] | map(floor) | @tsv' "$work/tree.json")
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

mkdir -p "$dir"
for theme in light dark; do
  record "$theme" 24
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
