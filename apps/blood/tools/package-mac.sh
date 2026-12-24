#!/usr/bin/env bash
# Builds "Mrow (Blood).app" for Apple silicon into dist/, and packs it. Nothing is uploaded, except
# to Apple for notarizing, and only with the three APPLE_ variables set.
#   tools/package-mac.sh             # the bundle, and dist/mrow-blood-<version>-macos-aarch64.tar.gz
#   tools/package-mac.sh --install   # the bundle, copied into ~/Applications (DEST=… to change)
#   tools/package-mac.sh --dmg       # also dist/mrow-blood-<version>-macos-aarch64.dmg
#   MROW_UPDATES=1                   # a build that updates itself
#   MROW_BUILD=2                     # with it: the second build of this version. Each one published
#                                    # needs a higher number, or no copy takes it for an update
#   MROW_SIGN_IDENTITY="Developer ID Application: …"
#                                    # sign for distribution; without it the signature is ad hoc,
#                                    # which runs here and Gatekeeper refuses once downloaded
#   APPLE_ID=… APPLE_APP_SPECIFIC_PASSWORD=… APPLE_TEAM_ID=…
#                                    # with --dmg: Apple notarizes the image, which covers the app
#                                    # in it, and the ticket is stapled to both
#
# Its id, name and binary are its own, so the Rust app's bundle, files and Dock icon are never touched.
set -euo pipefail

cd "$(dirname "$0")/.."
install='' image=''
for arg in "$@"; do
  case $arg in
    --install) install=1 ;;
    --dmg) image=1 ;;
    *) echo "usage: tools/package-mac.sh [--install] [--dmg]" >&2; exit 2 ;;
  esac
done
[ "$(uname -sm)" = "Darwin arm64" ] || { echo "package-mac.sh runs on a Mac with Apple silicon" >&2; exit 1; }
if [ -n "${APPLE_ID:-}" ]; then
  : "${APPLE_APP_SPECIFIC_PASSWORD:?needed to notarize}" "${APPLE_TEAM_ID:?needed to notarize}" "${MROW_SIGN_IDENTITY:?needed to notarize}"
fi
# The shaders are compiled ahead of time: a stale library would be compiled again at every start.
sh pkg/ui/mac/build-metallib.sh --check

app="dist/Mrow (Blood).app"
inside=$app/Contents
work=$(mktemp -d)
mount=$work/mount
trap 'hdiutil detach -quiet "$mount" 2>/dev/null || true; [ ! -f "$work/embedded" ] || cp "$work/embedded" data/embedded.blood; rm -rf "$work"' EXIT

# Only an ordinary build is ever committed, so the file is put back.
if [ -n "${MROW_UPDATES:-}" ]; then
  cp data/embedded.blood "$work/embedded"
  tools/embed.sh
fi
version=$(sed -n 's/^pub const VERSION: str = "\(.*\)"/\1/p' data/embedded.blood)
build=$(sed -n 's/^pub const BUILD: u64 = //p' data/embedded.blood)
# The version macOS shows is three numbers. It reads only three of the bundle's own version too, so
# the build goes in the last of them: 0.7.1-2 is 0.7.1002.
short=$version
bundle=${version%.*}.$((${version##*.} * 1000 + build))
[ "$build" = 0 ] || version=$version-$build
name=mrow-blood-$version-macos-aarch64

rm -rf "$app" "dist/$name.tar.gz" "dist/$name.dmg"
mkdir -p "$inside"/MacOS "$inside"/Resources/{fonts,licenses}
blood build app --release --opt=s -o "$work/mrow-blood"
# The SDK it was built with, or macOS runs it in a compatibility mode.
xcrun vtool -set-build-version macos 15.0 "$(xcrun --sdk macosx --show-sdk-version)" -replace -output "$inside/MacOS/mrow-blood" "$work/mrow-blood"
chmod 755 "$inside/MacOS/mrow-blood"
cp packaging/macos/Info.plist "$inside/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $short" -c "Set :CFBundleVersion $bundle" "$inside/Info.plist"
printf 'APPL????' >"$inside/PkgInfo"
install -m 644 ../desktop/Resources/AppIcon.icns "$inside/Resources/"
install -m 644 ../desktop/assets/fonts/*.ttf kit/assets/mrow-icons.ttf "$inside/Resources/fonts/"
install -m 644 ../desktop/assets/fonts/*-OFL.txt "$inside/Resources/licenses/"
install -m 644 ../../LICENSE "$inside/Resources/licenses/Mrow-LICENSE.txt"
# The Linux list, less the renderer a Mac doesn't have. A section is a bar, its title, and a bar.
awk '
  /^=+$/ { bar = $0; getline title; getline
    skip = title ~ /^(In wgpu-native|bgpu|Wayland protocols)/
    if (!skip) print bar "\n" title "\n" bar
    next }
  !skip { sub(/^What Mrow for Linux/, "What Mrow for macOS"); print }
' packaging/linux/THIRD-PARTY.txt >"$inside/Resources/licenses/THIRD-PARTY.txt"

if [ -n "${MROW_SIGN_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$MROW_SIGN_IDENTITY" "$app"
else
  codesign --force --timestamp=none --sign - "$app"
fi
codesign --verify --strict "$app"

# It starts from an empty environment with only what's packed, needs nothing outside the system,
# and nothing in it says whose machine built it.
said=$(env -i "$inside/MacOS/mrow-blood" --version)
[ "$said" = "mrow $version" ] || { echo "the app says '$said', not 'mrow $version'" >&2; exit 1; }
if otool -L "$inside/MacOS/mrow-blood" | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)'; then echo "it needs a library that isn't the system's" >&2; exit 1; fi
if grep -qaF "$HOME/" "$inside/MacOS/mrow-blood"; then echo "it has paths of $HOME in it" >&2; exit 1; fi
echo "Built $app ($version)"

# Sends a file to Apple and waits; stops with Apple's log, which names the file and the rule it broke.
notarize() {
  local result
  result=$(xcrun notarytool submit "$1" --apple-id "$APPLE_ID" --password "$APPLE_APP_SPECIFIC_PASSWORD" \
    --team-id "$APPLE_TEAM_ID" --wait --timeout 30m --output-format json)
  if [ "$(plutil -extract status raw -o - - <<<"$result")" != Accepted ]; then
    echo "Apple didn't accept $1: $result" >&2
    xcrun notarytool log "$(plutil -extract id raw -o - - <<<"$result")" --apple-id "$APPLE_ID" \
      --password "$APPLE_APP_SPECIFIC_PASSWORD" --team-id "$APPLE_TEAM_ID" >&2 || true
    exit 1
  fi
}

if [ -n "$image" ]; then
  dmg=dist/$name.dmg
  mkdir "$work/image" "$mount"
  ditto "$app" "$work/image/Mrow (Blood).app"
  ln -s /Applications "$work/image/Applications"
  # hdiutil now and then says "Resource busy" on a busy machine.
  for attempt in 1 2 3; do
    if hdiutil create -quiet -ov -volname "Mrow (Blood)" -fs HFS+ -format ULMO -srcfolder "$work/image" "$dmg"; then break; fi
    [ "$attempt" -lt 3 ] || { echo "hdiutil couldn't make $dmg" >&2; exit 1; }
    sleep 5
  done
  if [ -n "${MROW_SIGN_IDENTITY:-}" ]; then codesign --force --timestamp --sign "$MROW_SIGN_IDENTITY" "$dmg"; fi
  if [ -n "${APPLE_ID:-}" ]; then
    notarize "$dmg"
    xcrun stapler staple "$dmg"
    spctl --assess --type open --context context:primary-signature -v "$dmg"
    # The image's ticket covers the app, so the archive's copy can carry it too.
    if ! xcrun stapler staple "$app"; then
      echo "No ticket for $app from the image; notarizing it separately." >&2
      ditto -c -k --keepParent "$app" "$work/app.zip"
      notarize "$work/app.zip"
      xcrun stapler staple "$app"
    fi
    spctl --assess --type execute -v "$app"
  fi
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mount" "$dmg"
  codesign --verify --strict "$mount/Mrow (Blood).app"
  test -L "$mount/Applications"
  echo "Built $dmg ($(stat -f %z "$dmg") bytes)"
fi

if [ -n "$install" ]; then
  dest=${DEST:-$HOME/Applications}
  mkdir -p "$dest"
  # Beside it and then into place, so one that's cut short leaves the old one.
  rm -rf "$dest/.Mrow (Blood).app.new"
  ditto "$app" "$dest/.Mrow (Blood).app.new"
  rm -rf "$dest/Mrow (Blood).app"
  mv "$dest/.Mrow (Blood).app.new" "$dest/Mrow (Blood).app"
  echo "Installed $dest/Mrow (Blood).app. Quit it and open it again if it's running."
else
  # What the updater fetches (data/update.blood): the bundle and nothing else, without ._ files.
  COPYFILE_DISABLE=1 tar -C dist -czf "dist/$name.tar.gz" "Mrow (Blood).app"
  echo "Built dist/$name.tar.gz ($(stat -f %z "dist/$name.tar.gz") bytes)"
fi
