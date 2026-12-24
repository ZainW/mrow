// A virtual pointer for a private compositor. Arguments are steps run in order:
//   m X Y     move to X,Y in a WxH = 853x533 logical screen
//   b N       press and release button N (272 left, 273 right, 274 middle)
//   w DX DY   wheel by DX, DY
//   s MS      sleep
#define _POSIX_C_SOURCE 200809L
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <wayland-client.h>
#include "vp.h"
static struct zwlr_virtual_pointer_manager_v1 *mgr;
static struct wl_seat *seat;
static void g(void *d, struct wl_registry *r, uint32_t name, const char *iface, uint32_t ver) {
    (void)d; (void)ver;
    if (!strcmp(iface, zwlr_virtual_pointer_manager_v1_interface.name)) mgr = wl_registry_bind(r, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
    else if (!strcmp(iface, "wl_seat") && !seat) seat = wl_registry_bind(r, name, &wl_seat_interface, 1);
}
static void gr(void *d, struct wl_registry *r, uint32_t n) { (void)d; (void)r; (void)n; }
static const struct wl_registry_listener l = { g, gr };
static uint32_t now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (uint32_t)(t.tv_sec * 1000 + t.tv_nsec / 1000000); }
static void nap(int ms) { struct timespec t = { ms / 1000, (ms % 1000) * 1000000L }; nanosleep(&t, NULL); }
int main(int argc, char **argv) {
    struct wl_display *dpy = wl_display_connect(NULL);
    if (!dpy) return 1;
    struct wl_registry *reg = wl_display_get_registry(dpy);
    wl_registry_add_listener(reg, &l, NULL);
    wl_display_roundtrip(dpy);
    if (!mgr) return 2;
    struct zwlr_virtual_pointer_v1 *p = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(mgr, seat);
    wl_display_roundtrip(dpy);
    nap(150);
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "m") && i + 2 < argc) {
            zwlr_virtual_pointer_v1_motion_absolute(p, now(), (uint32_t)atoi(argv[i + 1]), (uint32_t)atoi(argv[i + 2]), 853, 533);
            zwlr_virtual_pointer_v1_frame(p); i += 2;
        } else if (!strcmp(argv[i], "b") && i + 1 < argc) {
            uint32_t b = (uint32_t)atoi(argv[i + 1]);
            zwlr_virtual_pointer_v1_button(p, now(), b, 1); zwlr_virtual_pointer_v1_frame(p);
            wl_display_roundtrip(dpy); nap(40);
            zwlr_virtual_pointer_v1_button(p, now(), b, 0); zwlr_virtual_pointer_v1_frame(p); i += 1;
        } else if (!strcmp(argv[i], "w") && i + 2 < argc) {
            zwlr_virtual_pointer_v1_axis_source(p, 0);
            if (atoi(argv[i + 1])) zwlr_virtual_pointer_v1_axis(p, now(), 1, wl_fixed_from_int(atoi(argv[i + 1])));
            if (atoi(argv[i + 2])) zwlr_virtual_pointer_v1_axis(p, now(), 0, wl_fixed_from_int(atoi(argv[i + 2])));
            zwlr_virtual_pointer_v1_frame(p); i += 2;
        } else if (!strcmp(argv[i], "s") && i + 1 < argc) {
            wl_display_roundtrip(dpy); nap(atoi(argv[i + 1])); i += 1;
        }
        wl_display_roundtrip(dpy);
    }
    wl_display_roundtrip(dpy);
    return 0;
}
