#!/bin/sh
# Puts the library behind webgpu.h, with its headers, into the vendored `ui`, whose Linux renderer
# draws through it. `linux/wgpu_linux.c` is the same with either.
#   tools/setup.sh            # to work with
#   tools/setup.sh --small    # as a release ships it, static
# MROW_GPU says which:
#   bgpu           The one Mrow uses. Built from this repository (pkg/webgpu over pkg/bgpu), always
#                  static, with no network. Run this again when either changes.
#   wgpu-native    The fallback. The official v29 build, a shared library, pinned by digest, kept
#                  under ~/.local/opt and shared by every worktree. `--small`, and any machine but an
#                  x86_64 one, builds it from source (tools/wgpu.sh).
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
link="$here/pkg/ui/linux/third_party/wgpu"
small=
case ${1:-} in '') ;; --small) small=1 ;; *) echo "usage: tools/setup.sh [--small]" >&2; exit 2 ;; esac

case ${MROW_GPU:-bgpu} in
bgpu)
  tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
  # The library has a Blood runtime of its own, and the app has one too, so its names get a prefix.
  # shellcheck disable=SC2086
  (cd "$here" && blood build pkg/webgpu --emit staticlib --rt-prefix mrow_gpu ${small:+--release --opt=s} -o "$tmp/libwgpu_native.a") >&2
  rm -rf "$link"; mkdir -p "$link/lib"
  cp -R "$here/pkg/webgpu/include" "$link/include"
  mv "$tmp/libwgpu_native.a" "$link/lib/"
  exit ;;
wgpu-native) ;;
*) echo "MROW_GPU is bgpu or wgpu-native, not $MROW_GPU" >&2; exit 2 ;;
esac

if [ -n "$small" ] || [ "$(uname -m)" != x86_64 ]; then
  root=$("$here/tools/wgpu.sh")
  rm -rf "$link"; mkdir -p "$link"
  cp -R "$root/include" "$root/lib" "$link/"
  exit
fi
root="${MROW_WGPU:-$HOME/.local/opt/wgpu-native-29}"
url=https://github.com/gfx-rs/wgpu-native/releases/download/v29.0.1.1/wgpu-linux-x86_64-release.zip
sum=95a4d90c071005a98d03eab348beaa6b07e16eb00d1dcdb9f8348f75eb97ec5a
if [ ! -f "$root/lib/libwgpu_native.so" ]; then
  tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
  curl -fsSLo "$tmp/wgpu.zip" "$url"
  echo "$sum  $tmp/wgpu.zip" | sha256sum -c -
  mkdir -p "$root"; unzip -qo "$tmp/wgpu.zip" -d "$root"
fi
rm -rf "$link"; mkdir -p "$link"
cp -R "$root/include" "$link/include"; mkdir -p "$link/lib"; cp "$root/lib/libwgpu_native.so" "$link/lib/"
mkdir -p "$here/bin/lib"; cp "$root/lib/libwgpu_native.so" "$here/bin/lib/"
