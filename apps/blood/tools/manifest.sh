#!/usr/bin/env bash
# Writes what data/update.blood looks for updates in: FOLDER/latest.json, which names each platform's
# archive of VERSION with its checksum, and FOLDER/latest.json.sig, its signature with KEY.
#   tools/manifest.sh VERSION FOLDER KEY [where the files will be]
set -euo pipefail

[ $# -ge 3 ] || { echo "usage: tools/manifest.sh VERSION FOLDER KEY [URL]" >&2; exit 2; }
version=$1 folder=$2 key=$3
from=${4:-https://github.com/ZainW/mrow/releases/download/blood-experimental}
trusted=$(tr -d '[:space:]' <"$(dirname "$0")/../../desktop/packaging/update-key.hex")

public=$(openssl pkey -in "$key" -pubout -outform DER | tail -c 32 | od -An -tx1 | tr -d ' \n')
[ "$public" = "$trusted" ] || { echo "the key isn't the one the app trusts: installed copies would refuse this" >&2; exit 1; }

assets='{}'
for platform in macos-aarch64 linux-x86_64 linux-aarch64; do
  file=mrow-blood-$version-$platform.tar.gz
  [ -s "$folder/$file" ] || { echo "no $file in $folder" >&2; exit 1; }
  sum=$(sha256sum "$folder/$file" | cut -d' ' -f1)
  assets=$(jq -c --arg k "blood-$version-$platform" --arg u "$from/$file" --arg s "$sum" '. + {($k): {url: $u, sha256: $s}}' <<<"$assets")
done
jq -n --arg v "$version" --arg n "https://github.com/ZainW/mrow/releases/tag/blood-experimental" --argjson a "$assets" \
  '{version: $v, notes_url: $n, assets: $a}' >"$folder/latest.json"
openssl pkeyutl -sign -rawin -inkey "$key" -in "$folder/latest.json" | od -An -tx1 | tr -d ' \n' >"$folder/latest.json.sig"
[ "$(wc -c <"$folder/latest.json.sig")" -eq 128 ] || { echo "the signature isn't 64 bytes" >&2; exit 1; }
