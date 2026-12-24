#!/bin/sh
# Writes pkg/grammars/{rust,typescript,tsx,javascript}.blood: the parse tables of the grammars the
# Rust app links, read out of the C they're published as. The versions and their SHA-256 are the ones
# in apps/desktop/Cargo.lock, so the two apps can't parse with different grammars. Run it when one of
# those changes; `blood test pkg/grammars` fails until then. A new version of a grammar can change
# its scanner too: compare its scanner.c with pkg/tree_sitter/scanner_*.blood.
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
lock="$here/../desktop/Cargo.lock"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT

# "<version> <sha256>" of a crate in the lock file.
pinned() {
  awk -v want="name = \"$1\"" '
    $0 == want { found = 1; next }
    found && /^version = / { gsub(/"/, ""); version = $3 }
    found && /^checksum = / { gsub(/"/, ""); print version, $3; exit }
    /^\[\[package\]\]/ { found = 0 }
  ' "$lock"
}

(cd "$here" && blood build tables.main -o "$tmp/tables" >/dev/null)
# A grammar's name, its crate, and where in the crate its parser.c is.
while read -r name crate path; do
  pin=$(pinned "$crate")
  [ -n "$pin" ] || { echo "tables.sh: $crate isn't in $lock" >&2; exit 1; }
  version=${pin% *} sum=${pin#* }
  if [ ! -d "$tmp/$crate" ]; then
    # Cargo's own copy if it has one, else crates.io's.
    cached=$(find "${CARGO_HOME:-$HOME/.cargo}/registry/cache" -name "$crate-$version.crate" 2>/dev/null | head -n 1)
    if [ -n "$cached" ]; then
      cp "$cached" "$tmp/$crate.crate"
    else
      curl -fsSLo "$tmp/$crate.crate" "https://static.crates.io/crates/$crate/$crate-$version.crate"
    fi
    echo "$sum  $tmp/$crate.crate" | sha256sum -c - >/dev/null
    mkdir "$tmp/$crate"
    tar -xzf "$tmp/$crate.crate" -C "$tmp/$crate" --strip-components=1
  fi
  "$tmp/tables" "$tmp/$crate/$path/parser.c" "$crate $version $sum" "grammars.$name" "$tmp/$name.blood"
  cat "$tmp/$name.blood" > "$here/pkg/grammars/$name.blood"
done <<GRAMMARS
rust tree-sitter-rust src
typescript tree-sitter-typescript typescript/src
tsx tree-sitter-typescript tsx/src
javascript tree-sitter-javascript src
GRAMMARS
