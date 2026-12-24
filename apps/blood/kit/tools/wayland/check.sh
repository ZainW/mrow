#!/bin/sh
set -eu
bin=$1
here=$(cd "$(dirname "$0")" && pwd)
blood=$(cd "$here/../../.." && pwd)
work=${TMPDIR:-/tmp}/mrow-kit-wayland
mkdir -p "$work/run"
chmod 700 "$work/run"
cd "$work"

fetch() { [ -s "$2" ] || curl -sSfL -o "$2" "$1"; }
fetch https://gitlab.freedesktop.org/wlroots/wlroots/-/raw/master/protocol/input-method-unstable-v2.xml im2.xml
fetch https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/raw/master/unstable/wlr-virtual-pointer-unstable-v1.xml vp.xml
wayland-scanner client-header im2.xml im2.h
wayland-scanner private-code im2.xml im2.c
wayland-scanner client-header vp.xml vp.h
wayland-scanner private-code vp.xml vp.c
flags=$(pkg-config --cflags --libs wayland-client)
# shellcheck disable=SC2086
cc -O1 -I. -o fakeime "$here/fakeime.c" im2.c $flags
# shellcheck disable=SC2086
cc -O1 -I. -o vptr "$here/vptr.c" vp.c $flags

export XDG_RUNTIME_DIR="$work/run"
unset WAYLAND_DISPLAY DISPLAY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE
rm -f "$XDG_RUNTIME_DIR"/wayland-* "$XDG_RUNTIME_DIR"/sway-ipc*
printf 'output HEADLESS-1 resolution 1280x800 scale 1.5\ndefault_border none\n' > sway.cfg
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 sway -c sway.cfg > sway.log 2>&1 &
sway_pid=$!
trap 'kill $sway_pid 2>/dev/null || true' EXIT
for _ in 1 2 3 4 5 6 7 8 9 10; do
    [ -S "$XDG_RUNTIME_DIR/wayland-1" ] && break
    sleep 0.3
done
export WAYLAND_DISPLAY=wayland-1

./fakeime > ime.log 2>&1 &
ime_pid=$!
sleep 0.5
WAYLAND_DEBUG=1 "$bin" --live "$blood/../desktop/assets/fonts" "$blood/kit/assets/mrow-icons.ttf" > probe.log 2>&1 &
probe_pid=$!
sleep 2
grim composing.png
./vptr m 200 80 s 200 m 210 82 s 200
sleep 1.5
grim committed.png
# The first key of a virtual keyboard is lost while the seat learns it has one.
wtype -k Escape -s 100 -k Escape
wait $probe_pid || true
kill $ime_pid 2>/dev/null || true

echo "scale:   $(grep -ac 'preferred_scale(180)' probe.log) preferred_scale(180), $(grep -ac 'set_destination(853, 533)' probe.log) viewport"
echo "cursor:  $(grep -ac 'set_shape' probe.log) set_shape"
echo "ime:     $(grep -ac 'v3#[0-9]*.enable()' probe.log) enable, $(grep -ac 'preedit_string("ni hao"' probe.log) preedit, $(grep -ac 'commit_string' probe.log) commit"
echo "field:   $(grep -a 'typed=' probe.log)"
echo "shots:   $work/composing.png $work/committed.png"
