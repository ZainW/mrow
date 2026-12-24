#!/usr/bin/env bash
# Builds the wgpu-native that a release ships, and prints the folder it's in.
#   tools/wgpu.sh        # ~/.local/opt/wgpu-native-29-small (MROW_WGPU_SMALL=… to change)
#
# It's the version tools/setup.sh downloads, with what Mrow uses of it: WGSL in, Vulkan out. As a
# static library, so the app is one file and the linker drops the rest. Against the official one the
# download is 2 MB smaller, a window holds 49 MB of GPU memory for 221, and every scene is the same to
# the pixel (tools/compare/variants.py).
#
# One line differs from upstream. wgpu asks the driver for memory in blocks of 64 to 256 MB, far
# more than a window's glyphs and pictures fill, and wgpu.h has no way to ask for less.
#
# `s` and not `3` or `z`: a frame costs the same with any of them, and `z` saves only 0.1 MB more.
#
# Needs rustup with the Rust app's toolchain, libclang and a network the first time.
set -euo pipefail

cd "$(dirname "$0")/.."
url=https://github.com/gfx-rs/wgpu-native
commit=6aed50955d934ac36049ba8d002034841633ae02 # v29.0.1.1
sum=2cd97564b8bd11ef179a55269a6406230d2a6b1d6f2ac9ce390717b5f06ecee9 # of its files, the headers' submodule included
was='memory_hints: Default::default(),'
now='memory_hints: wgt::MemoryHints::Manual { suballocated_device_memory_block_size: 4194304..4194304 },'

root=${MROW_WGPU_SMALL:-$HOME/.local/opt/wgpu-native-29-small}
toolchain=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' ../desktop/rust-toolchain.toml)
# Anything this script says about the build is in its own text, so another text is another build.
key=$(cat tools/wgpu.sh ../desktop/rust-toolchain.toml | sha256sum | cut -d' ' -f1)
if [ "$(cat "$root/built-by" 2>/dev/null)" = "$key" ]; then echo "$root"; exit; fi

mkdir -p "$(dirname "$root")"
tmp=$(mktemp -d "$root.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
{
  git init -q "$tmp/src"
  cd "$tmp/src"
  git fetch -q --depth 1 "$url" "$commit"
  git -c advice.detachedHead=false checkout -q FETCH_HEAD
  git submodule update -q --init --depth 1 ffi/webgpu-headers
  got=$(git ls-files -z --recurse-submodules | grep -zv '^examples/' | LC_ALL=C sort -z | xargs -0 sha256sum | sha256sum | cut -d' ' -f1)
  [ "$got" = "$sum" ] || { echo "wgpu-native's sources are $got, not $sum" >&2; exit 1; }
  [ "$(grep -cF "$was" src/conv.rs)" = 1 ] || { echo "the line to change isn't in src/conv.rs once" >&2; exit 1; }
  sed -i "s/$was/$now/" src/conv.rs

  # Nothing of this machine's folders goes in what people download.
  crates=${CARGO_HOME:-$HOME/.cargo}/registry/src
  rust=$(RUSTUP_TOOLCHAIN="$toolchain" "${CARGO_HOME:-$HOME/.cargo}/bin/rustc" --print sysroot)
  env -u RUSTC_WRAPPER RUSTUP_TOOLCHAIN="$toolchain" CARGO_TARGET_DIR="$tmp/target" \
    RUSTFLAGS="--remap-path-prefix=$crates=/crates --remap-path-prefix=$rust=/rust --remap-path-prefix=$tmp/src=/wgpu-native" \
    CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
    CARGO_PROFILE_RELEASE_PANIC=abort CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_PROFILE_RELEASE_DEBUG=false \
    "${CARGO_HOME:-$HOME/.cargo}/bin/cargo" build --release --locked --no-default-features --features wgsl,vulkan
} >&2

mkdir -p "$tmp/made/lib" "$tmp/made/include/webgpu"
cp "$tmp/target/release/libwgpu_native.a" "$tmp/made/lib/"
cp ffi/wgpu.h ffi/webgpu-headers/webgpu.h "$tmp/made/include/webgpu/"
echo "$key" >"$tmp/made/built-by"
rm -rf "$root"
mv -T "$tmp/made" "$root"
echo "$root"
