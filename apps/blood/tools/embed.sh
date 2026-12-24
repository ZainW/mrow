#!/bin/sh
# Writes data/embedded.blood: what the Rust app compiles in with `include_str!` and `env!`, which
# Blood has no form of. Run it when one of those files changes; `blood test data` fails until then.
#   tools/embed.sh                  # an ordinary build, which never updates itself
#   tools/embed.sh --print          # what it would write
#   MROW_UPDATES=1 MROW_BUILD=2 tools/embed.sh
#                                   # a published build, which does: the second one of this version
#                                   # (never commit what this writes)
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
desktop="$here/../desktop"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$desktop/Cargo.toml" | head -n 1)
key=$(tr -d '[:space:]' <"$desktop/packaging/update-key.hex")
build=${MROW_BUILD:-0}
case $build in *[!0-9]* | 0?*) echo "MROW_BUILD is a whole number, not '$build'" >&2; exit 2 ;; esac
updates=false
if [ -n "${MROW_UPDATES+set}" ]; then updates=true; fi
# The raw string's fence: one `#` longer than any run the JSON has after a quote.
fence='#'
while grep -qF "\"$fence" "$desktop/src/data/releases.json"; do fence="$fence#"; done
out="$here/data/embedded.blood"
write() {
  cat <<BLOOD
/// Written by tools/embed.sh from the Rust app's own files. Don't edit it: run that again.
namespace data.embedded

/// \`version\` in apps/desktop/Cargo.toml.
pub const VERSION: str = "$version"

/// Which build of that version this is, counted up at each publish: \`MROW_BUILD\`, or 0.
pub const BUILD: u64 = $build

/// Whether this build updates itself: \`MROW_UPDATES\` was set when tools/embed.sh ran.
pub const UPDATES: bool = $updates

/// apps/desktop/packaging/update-key.hex.
pub const UPDATE_KEY: str = "$key"

/// apps/desktop/src/data/releases.json.
BLOOD
  printf 'pub const RELEASES: str = r%s"' "$fence"
  cat "$desktop/src/data/releases.json"
  printf '"%s\n' "$fence"
}
if [ "${1:-}" = --print ]; then write; exit; fi
write >"$out.tmp"
mv "$out.tmp" "$out"
