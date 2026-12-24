// Conditional wrapper around the generated wayland-scanner protocol sources so third_party/*.c
// stays verbatim and headless Linux hosts without libwayland-dev still compile cleanly.
#include "ui_linux.h"

#if UI_LINUX_HAS_WAYLAND_PROTO && UI_LINUX_HAS_SHELL
UI_LINUX_DEP_LIB("wayland-client");
#include "third_party/xdg-shell-protocol.c"
#undef WL_PRIVATE
#include "third_party/xdg-decoration-unstable-v1-protocol.c"
// The optional protocols (UI_LINUX_HAS_TEXT_INPUT, UI_LINUX_HAS_FRACTIONAL_SCALE,
// UI_LINUX_HAS_CURSOR_SHAPE, UI_LINUX_HAS_PRIMARY_SELECTION) are compiled into wayland_linux.c, their one user, so whatever
// links the shell needs no more files than before.
#else
typedef int ui_linux_protocols_stub_t;
#endif
