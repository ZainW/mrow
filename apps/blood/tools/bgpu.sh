#!/usr/bin/env bash
# Copies bgpu (wgpu written in Blood) into pkg/bgpu, from the one commit Mrow builds with.
#   tools/bgpu.sh [CLONE]          # a clone that has the commit; without one, it's fetched
#   tools/bgpu.sh --check [CLONE]  # says what differs from that commit, and fails if anything does
#
# Only the packages the adapter (pkg/webgpu) needs, without their tests. A fetched package gets no
# raw memory in Blood, so they have to be members of this workspace, and a build needs no network.
# What Mrow changes in it is tools/bgpu/*.patch, each with its reason.
set -euo pipefail

cd "$(dirname "$0")/.."
url=https://github.com/Joseluk/bgpu
commit=0e06c33414e249296b0344faf4bba5d41c450fe7
packages=(bnaga bgpu-types bgpu-vk bgpu-gl bgpu-d3d12 bgpu-metal bgpu-hal bgpu-core)

check=
if [ "${1:-}" = --check ]; then check=1; shift; fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
from=${1:-}
if [ -z "$from" ]; then
  from=$tmp/clone
  git clone -q "$url" "$from"
fi

mkdir "$tmp/bgpu"
git -C "$from" archive "$commit" LICENSE THIRD-PARTY-NOTICES.md "${packages[@]/#/pkg/}" | tar -x -C "$tmp/bgpu"
mv "$tmp"/bgpu/pkg/* "$tmp/bgpu/"
rmdir "$tmp/bgpu/pkg"
find "$tmp/bgpu" -name '*_tests.blood' -delete
find "$tmp/bgpu" -depth -type d -empty -delete
for patch in tools/bgpu/*.patch; do
  [ -e "$patch" ] || continue
  patch -s -d "$tmp/bgpu" -p1 <"$patch"
done

if [ -n "$check" ]; then diff -r "$tmp/bgpu" pkg/bgpu && echo "pkg/bgpu is $commit and tools/bgpu/*.patch"; exit; fi
rm -rf pkg/bgpu
mv "$tmp/bgpu" pkg/bgpu
