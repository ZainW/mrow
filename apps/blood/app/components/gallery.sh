#!/bin/sh
# Blood only grants host services to the package entry. Give the gallery
# its own copy of the entry without changing the shell's command line.
set -eu
root=$PWD
scratch=$HOME/.cache/mrow-blood-parity/scratch/fixtures
mkdir -p "$scratch"
dir=$(mktemp -d "$scratch/gallery.XXXXXX")
trap 'rm -rf "$dir"' EXIT
cp -R app ask data kit pkg tools workspace.blood package.lock "$dir/"
if [ -d .blood/pkgs ]; then
    mkdir "$dir/.blood"
    cp -R .blood/pkgs "$dir/.blood/"
fi
sed '/^pub fn main()/,$d' app/main.blood > "$dir/app/main.blood"
cat >> "$dir/app/main.blood" <<'EOF'
pub fn main() -> u8 {
    provide { std.sys.Host, std.tasks.PoolTasks, ui.WindowHost } {
        mrow.gallery.main()
    }
}
EOF
cd "$dir"
MROW_RPATH="$root/pkg/ui/linux/third_party/wgpu/lib" BLOOD_CC="$root/tools/cc" blood build "${2:---release}" mrow.main -o "$1"
