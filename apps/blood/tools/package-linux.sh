#!/usr/bin/env bash
# Builds the release and packs it with its desktop entry, icon and licences into
# dist/mrow-blood-<version>-linux-<arch>.tar.gz. Nothing is uploaded anywhere.
#   tools/package-linux.sh             # build and pack
#   tools/package-linux.sh --install   # also install into ~/.local (PREFIX=… to change)
#   MROW_BUILD=2 tools/package-linux.sh           # the second build of this version: each one published
#                                                 # needs a higher number, or no copy takes it for an update
#   MROW_GPU=wgpu-native tools/package-linux.sh   # with that in place of bgpu (tools/setup.sh)
#
# The app is one folder that runs wherever it's put: `bin` in the archive, `lib/mrow-blood` once
# installed, with a link to it in `bin`. An update replaces that folder and nothing else
# (data/update.blood). Everything has a name of its own, so the Rust app's files are never touched.
#
# To run it needs a Vulkan driver, a Wayland session, and the system's fontconfig, freetype,
# harfbuzz, libxkbcommon, libwayland-client and libxcb.
#
# It's built with `--release --opt=s`: release is link-time optimized and stripped, and size
# optimization saves an eighth of the binary (and its resident text pages), with startup time
# unchanged in the live profile.
set -euo pipefail

cd "$(dirname "$0")/.."
case ${1:-} in '' | --install) ;; *) echo "usage: tools/package-linux.sh [--install]" >&2; exit 2 ;; esac
[ "$(uname -s)" = Linux ] || { echo "package-linux.sh runs on Linux" >&2; exit 1; }

gpu=${MROW_GPU:-bgpu}
grep -q "$gpu" packaging/linux/THIRD-PARTY.txt || { echo "THIRD-PARTY.txt doesn't have $gpu's licences: run tools/licenses.py" >&2; exit 1; }

arch=$(uname -m)
id=com.zain.mrow-blood
top=mrow-blood-linux-$arch
stage=dist/$top

# A build that updates itself, with the GPU library that ships, and then the worktree as it was: only
# an ordinary build is ever committed.
kept=$(mktemp)
cp data/embedded.blood "$kept"
trap 'cp "$kept" data/embedded.blood; rm -f "$kept"; tools/setup.sh' EXIT
tools/setup.sh --small
MROW_UPDATES=1 tools/embed.sh
version=$(sed -n 's/^pub const VERSION: str = "\(.*\)"/\1/p' data/embedded.blood)
build=$(sed -n 's/^pub const BUILD: u64 = //p' data/embedded.blood)
[ "$build" = 0 ] || version=$version-$build
name=mrow-blood-$version-linux-$arch

rm -rf "$stage" "dist/$name.tar.gz"
mkdir -p "$stage"/bin/{fonts,licenses} "$stage/share/applications" "$stage/share/icons/hicolor/512x512/apps"
blood build app --release --opt=s -o "$stage/bin/mrow-blood"
install -m 644 ../desktop/assets/fonts/*.ttf kit/assets/mrow-icons.ttf "$stage/bin/fonts/"
install -m 644 ../desktop/assets/fonts/*-OFL.txt packaging/linux/THIRD-PARTY.txt "$stage/bin/licenses/"
install -m 644 ../../LICENSE "$stage/bin/licenses/Mrow-LICENSE.txt"
install -m 644 "packaging/linux/$id.desktop" "$stage/share/applications/"
install -m 644 ../desktop/packaging/linux/com.zain.mrow.png "$stage/share/icons/hicolor/512x512/apps/$id.png"

# It starts from an empty environment with only what's packed, the GPU library is in it, and nothing in it
# says whose machine built it.
said=$(env -i "$stage/bin/mrow-blood" --version)
[ "$said" = "mrow $version" ] || { echo "the app says '$said', not 'mrow $version'" >&2; exit 1; }
needs=$(readelf -d "$stage/bin/mrow-blood")
if grep -q wgpu <<<"$needs"; then echo "it needs a GPU library that isn't packed" >&2; exit 1; fi
# The toolkit leaves out what it finds no headers for, and says nothing.
for library in wayland-client xkbcommon harfbuzz fontconfig freetype; do
  grep -q "lib$library\.so" <<<"$needs" || { echo "it was built without $library: install its headers" >&2; exit 1; }
done
if grep -qaF "$HOME/" "$stage/bin/mrow-blood"; then echo "it has paths of $HOME in it" >&2; exit 1; fi

# The same files make the same archive.
tar -C dist --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(git log -1 --format=%ct)" -cf - "$top" | gzip -9n >"dist/$name.tar.gz"
echo "Built dist/$name.tar.gz ($(stat -c %s "dist/$name.tar.gz") bytes)"

if [ "${1:-}" = --install ]; then
  prefix=${PREFIX:-$HOME/.local}
  app=$prefix/lib/mrow-blood
  mkdir -p "$prefix"/{lib,bin,share}
  # Beside it and then into place, so a copy that's running keeps its files and one that's cut
  # short leaves the old one.
  rm -rf "$prefix/lib/.mrow-blood.new" "$prefix/lib/.mrow-blood.was"
  cp -R "$stage/bin" "$prefix/lib/.mrow-blood.new"
  [ ! -e "$app" ] || mv -T "$app" "$prefix/lib/.mrow-blood.was"
  mv -T "$prefix/lib/.mrow-blood.new" "$app"
  rm -rf "$prefix/lib/.mrow-blood.was"
  ln -sfn ../lib/mrow-blood/mrow-blood "$prefix/bin/mrow-blood"
  cp -R "$stage/share/." "$prefix/share/"
  if command -v update-desktop-database >/dev/null; then update-desktop-database "$prefix/share/applications" || true; fi
  echo "Installed $prefix/bin/mrow-blood"
fi
