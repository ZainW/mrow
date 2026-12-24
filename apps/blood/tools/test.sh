#!/bin/sh
# `blood test` with what the test programs need to link and start (see tools/cc):
#   tools/test.sh                    # Mrow's own: data, ask, kit and app
#   tools/test.sh app
#   tools/test.sh pkg/ui             # what came with Blood, when you change it
#   tools/test.sh data --seeds 0:300
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$here"
[ $# -gt 0 ] || set -- data ask kit app
MROW_RPATH="$here/pkg/ui/linux/third_party/wgpu/lib" BLOOD_CC="$here/tools/cc" exec blood test "$@"
