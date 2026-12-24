#!/bin/bash
# Runs the built app in a window nobody sees, drives it and draws what it shows:
#   tools/live.sh --scene changes <<'DO'
#   key j
#   chord ctrl shift a
#   shot approved
#   DO
#   tools/live.sh --queue github      # the real queue, held to reading
#   tools/live.sh --forge DIR         # `gh` and `glab` out of DIR, which may be written to
#
# Options: --out DIR (what it leaves: *.png, app.log; default a new folder under
# ~/.cache/mrow-blood-parity/scratch/live), --size WxH, --scale 1|2, --bin PATH, --theme light|dark,
# --read-only (always on but with --forge), --env NAME=VALUE, --beside PROGRAM (runs in the same
# session from before the app: an input method, say; what it prints goes to beside.log).
#
# Standard input, a line at a time: `wait SECONDS`, `key NAME` (wtype's names: j, Return,
# Escape), `chord ctrl shift a`, `type WORDS`, `move X Y`, `click X Y`, `press X Y`, `release`,
# `scroll DY`, `shot NAME`.
#
# It never reaches the desktop it's run from. Everything starts from an empty environment and a
# HOME of its own, on a headless sway without Xwayland. Its session bus has no <servicedir>:
# `dbus-run-session`, or any bus that can start services, brings up xdg-desktop-portal, its
# Hyprland backend and gnome-keyring, and those attach to the person's own session. A link the
# app opens is written to opened.log.
#
# What a real queue leaves is the person's private work. Never copy it out of the folder.
set -euo pipefail

here=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
bin="$here/bin/mrow"
out='' size=1240x820 scale=1 theme='' scene='' queue='' forge='' beside='' held=1 ask_held='' extra=()
die() { echo "live.sh: $*" >&2; exit 2; }
while [ $# -gt 0 ]; do
  case $1 in
    --read-only) ask_held=1; shift; continue ;;
    --scene | --queue | --forge | --out | --size | --scale | --bin | --theme | --env | --beside) [ $# -ge 2 ] || die "$1 takes a value" ;;
    *) die "what is $1?" ;;
  esac
  case $1 in
    --scene) scene=$2 ;;
    --queue) queue=$2 ;;
    --forge) forge=$(realpath -- "$2") ;;
    --out) out=$2 ;;
    --size) size=$2 ;;
    --scale) scale=$2 ;;
    --bin) bin=$(realpath -- "$2") ;;
    --theme) theme=$2 ;;
    --env) extra+=("$2") ;;
    --beside) beside=$(realpath -- "$2") ;;
  esac
  shift 2
done
case $scale in 1 | 2) ;; *) die "--scale is 1 or 2" ;; esac
case $queue in '' | github | gitlab) ;; *) die "--queue is github or gitlab" ;; esac
[ -z "$queue" ] || [ -z "$forge$scene" ] || die "--queue goes with neither --forge nor --scene"
[ -z "$forge" ] || [ -n "$ask_held" ] || held=''
for e in "${extra[@]}"; do case $e in MROW_READ_ONLY=* | HOME=* | DBUS_* | XDG_* | PATH=* | WAYLAND_DISPLAY=* | DISPLAY=*) die "--env can't set ${e%%=*}" ;; esac; done
[ -x "$bin" ] || die "no app at $bin: blood build app -o bin/mrow"
for t in dbus-daemon sway swaymsg wtype grim; do command -v "$t" >/dev/null || die "needs $t"; done

if [ -z "$out" ]; then
  mkdir -p "$HOME/.cache/mrow-blood-parity/scratch/live"
  out=$(mktemp -d "$HOME/.cache/mrow-blood-parity/scratch/live/XXXXXX")
fi
mkdir -p "$out"/{bin,home,config/mrow-blood,cache,data}
out=$(realpath -- "$out")
# Sockets need a short path.
run=$(mktemp -d "${TMPDIR:-/tmp}/mrow-live.XXXXXX")
chmod 700 "$run"

tool() { cat >"$out/bin/$1"; chmod +x "$out/bin/$1"; }
tool xdg-open <<SH
#!/bin/sh
printf '%s\n' "\$*" >>'$out/opened.log'
SH
for t in gh glab; do
  if [ -n "$forge" ]; then
    [ -x "$forge/$t" ] || die "no $t in $forge"
    ln -sf "$forge/$t" "$out/bin/$t"
  elif [ -n "$queue" ] && real=$(command -v "$t"); then
    # Only the forge's own tool gets the person's bus, for the token in their keyring: signed out,
    # GitHub answers with an address's limit. The app refuses writes itself; this is a second belt.
    tool "$t" <<SH
#!/bin/bash
{ printf '%q ' "\$@"; echo; } >>'$out/calls.log'
for a in "\$@"; do
  case \$a in
    -X* | --method* | --input* | query=*mutation* | *_method=*)
      { printf '%q ' "\$@"; echo; } >>'$out/blocked.log'
      echo 'live.sh blocked a write' >&2
      exit 9
      ;;
  esac
done
exec env HOME='$HOME' XDG_CONFIG_HOME='${XDG_CONFIG_HOME:-$HOME/.config}' XDG_RUNTIME_DIR='/run/user/$(id -u)' \\
  DBUS_SESSION_BUS_ADDRESS='unix:path=/run/user/$(id -u)/bus' '$real' "\$@"
SH
  else
    printf '#!/bin/sh\necho "live.sh has no %s" >&2\nexit 1\n' "$t" | tool "$t"
  fi
done
if [ -z "$scene" ]; then
  # This version's What's New has been seen: its sheet would take the first keys.
  seen=$("$bin" --version | grep -o '[0-9][0-9.]*' | head -n 1)
  printf '{"activeForge":"%s","whatsNewSeen":"%s","ghPath":"%s","glabPath":"%s"}\n' "${queue:-github}" "$seen" "$out/bin/gh" "$out/bin/glab" >"$out/config/mrow-blood/settings.json"
fi

cat >"$run/bus.conf" <<XML
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path=$run/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
XML
cat >"$run/sway.conf" <<CONF
output HEADLESS-1 resolution $((${size%x*} * scale))x$((${size#*x} * scale)) scale $scale
default_border none
xwayland disable
CONF

# `exec`, so that a job's PID is the program's own and killing it leaves nothing behind.
clean() {
  exec env -i HOME="$out/home" USER="$(id -un)" SHELL=/bin/sh LANG=C.UTF-8 PATH="$out/bin:/usr/bin:/bin" \
    XDG_RUNTIME_DIR="$run" XDG_CONFIG_HOME="$out/config" XDG_CACHE_HOME="$out/cache" XDG_DATA_HOME="$out/data" \
    DBUS_SESSION_BUS_ADDRESS="unix:path=$run/bus" "$@"
}
pids=()
stop() {
  for ((i = ${#pids[@]} - 1; i >= 0; i--)); do
    kill "${pids[i]}" 2>/dev/null || true
    wait "${pids[i]}" 2>/dev/null || true
  done
  rm -rf "$run"
}
trap stop EXIT
trap 'exit 130' INT TERM
until_there() { for _ in $(seq 100); do compgen -G "$1" >/dev/null && return; sleep .1; done; die "$2 (see $out)"; }

clean dbus-daemon --config-file="$run/bus.conf" --nofork --nopidfile >"$out/bus.log" 2>&1 &
pids+=($!)
until_there "$run/bus" "the bus didn't start"
clean WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 sway -c "$run/sway.conf" >"$out/sway.log" 2>&1 &
pids+=($!)
until_there "$run/wayland-[0-9]" "sway didn't start"
until_there "$run/sway-ipc.*" "sway didn't start"
display=$(basename "$(compgen -G "$run/wayland-[0-9]" | head -n 1)")
ipc=$(compgen -G "$run/sway-ipc.*" | head -n 1)
on() { (clean WAYLAND_DISPLAY="$display" SWAYSOCK="$ipc" "$@"); }

# Before the app, so that its seat has a mouse from the start.
mkfifo "$run/mouse" "$run/moused"
clean WAYLAND_DISPLAY="$display" python3 -I "$here/tools/seat.py" "${size%x*}" "${size#*x}" <"$run/mouse" >"$run/moused" 2>"$out/seat.log" &
pids+=($!)
exec 8>"$run/mouse" 9<"$run/moused"
mouse() {
  echo "$1" >&8
  read -r -t 5 _ <&9 || die "the mouse is stuck: $(cat "$out/seat.log")"
}
mouse "move 1 1"

if [ -n "$beside" ]; then
  clean WAYLAND_DISPLAY="$display" "$beside" >"$out/beside.log" 2>&1 &
  pids+=($!)
  sleep .5
fi

args=()
[ -z "$scene" ] || args+=(--scene "$scene")
[ -z "$theme" ] || args+=(--theme "$theme")
[ -z "$held" ] || extra+=(MROW_READ_ONLY=1)
clean WAYLAND_DISPLAY="$display" "${extra[@]}" "$bin" "${args[@]}" >"$out/app.log" 2>&1 &
app=$!
pids+=("$app")
for _ in $(seq 100); do
  grep -q '"pid": '"$app"'\b' <<<"$(on swaymsg -t get_tree)" && break
  kill -0 "$app" 2>/dev/null || break
  sleep .1
done

shot() { on grim "$out/$1.png"; }
if [ -t 0 ]; then
  sleep 2
  shot window
else
  while read -r what rest; do
    kill -0 "$app" 2>/dev/null || { echo "the app has gone: $(tail -n 3 "$out/app.log")" >&2; exit 1; }
    case $what in
      '' | '#'*) ;;
      wait) sleep "$rest" ;;
      key) on wtype -k "$rest" ;;
      type) on wtype -- "$rest" ;;
      chord)
        read -ra keys <<<"$rest"
        last=$((${#keys[@]} - 1)) keyed=()
        for ((i = 0; i < last; i++)); do keyed+=(-M "${keys[i]}"); done
        if [ ${#keys[last]} -eq 1 ]; then keyed+=("${keys[last]}"); else keyed+=(-k "${keys[last]}"); fi
        for ((i = last - 1; i >= 0; i--)); do keyed+=(-m "${keys[i]}"); done
        on wtype "${keyed[@]}"
        ;;
      move) mouse "move $rest" ;;
      scroll) mouse "scroll $rest" ;;
      press)
        mouse "move $rest"
        sleep .1
        mouse press
        ;;
      release) mouse release ;;
      click)
        mouse "move $rest"
        sleep .1
        mouse press
        sleep .05
        mouse release
        ;;
      shot) shot "$rest" ;;
      *) die "what is $what?" ;;
    esac
    sleep .15
  done
fi
if kill -0 "$app" 2>/dev/null; then echo "alive, $(ps -o rss= -p "$app" | tr -d ' ') KB"; else echo "the app has gone"; fi
[ ! -e "$out/blocked.log" ] || echo "it tried to write: see $out/blocked.log"
echo "$out"
