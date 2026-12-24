// A fake input method for a private compositor: when a text field turns to it, it shows the
// preedit "ni hao", then commits "你好", and prints what it saw.
#define _POSIX_C_SOURCE 200809L
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <poll.h>
#include <time.h>
#include <wayland-client.h>
#include "im2.h"

static struct wl_seat *seat;
static struct zwp_input_method_manager_v2 *mgr;
static struct zwp_input_method_v2 *im;
static uint32_t serial;
static int active, pending_active, stage, activations;
static struct timespec stage_at;

static void reg_global(void *d, struct wl_registry *r, uint32_t name, const char *iface, uint32_t ver) {
    (void)d; (void)ver;
    if (!strcmp(iface, "wl_seat") && !seat) seat = wl_registry_bind(r, name, &wl_seat_interface, 1);
    else if (!strcmp(iface, zwp_input_method_manager_v2_interface.name)) mgr = wl_registry_bind(r, name, &zwp_input_method_manager_v2_interface, 1);
}
static void reg_remove(void *d, struct wl_registry *r, uint32_t n) { (void)d; (void)r; (void)n; }
static const struct wl_registry_listener reg_l = { reg_global, reg_remove };

static void im_activate(void *d, struct zwp_input_method_v2 *m) { (void)d; (void)m; pending_active = 1; }
static void im_deactivate(void *d, struct zwp_input_method_v2 *m) { (void)d; (void)m; pending_active = 0; }
static void im_surrounding(void *d, struct zwp_input_method_v2 *m, const char *t, uint32_t c, uint32_t a) { (void)d; (void)m; printf("surrounding '%s' %u %u\n", t, c, a); }
static void im_cause(void *d, struct zwp_input_method_v2 *m, uint32_t c) { (void)d; (void)m; (void)c; }
static void im_content(void *d, struct zwp_input_method_v2 *m, uint32_t h, uint32_t p) { (void)d; (void)m; printf("content hint=%u purpose=%u\n", h, p); }
static void im_done(void *d, struct zwp_input_method_v2 *m) {
    (void)d; (void)m;
    serial++;
    if (pending_active && !active) {
        activations++;
        printf("activate #%d serial=%u\n", activations, serial);
        stage = 1;
        clock_gettime(CLOCK_MONOTONIC, &stage_at);
    } else if (!pending_active && active) {
        printf("deactivate serial=%u\n", serial);
        stage = 0;
    } else {
        printf("done serial=%u active=%d\n", serial, pending_active);
    }
    active = pending_active;
    fflush(stdout);
}
static void im_unavailable(void *d, struct zwp_input_method_v2 *m) { (void)d; (void)m; printf("unavailable\n"); exit(3); }
static const struct zwp_input_method_v2_listener im_l = { im_activate, im_deactivate, im_surrounding, im_cause, im_content, im_done, im_unavailable };

static double since(void) {
    struct timespec n; clock_gettime(CLOCK_MONOTONIC, &n);
    return (double)(n.tv_sec - stage_at.tv_sec) + (double)(n.tv_nsec - stage_at.tv_nsec) / 1e9;
}

int main(void) {
    struct wl_display *dpy = wl_display_connect(NULL);
    if (!dpy) return 1;
    struct wl_registry *reg = wl_display_get_registry(dpy);
    wl_registry_add_listener(reg, &reg_l, NULL);
    wl_display_roundtrip(dpy);
    if (!seat || !mgr) { printf("no input-method-v2\n"); return 2; }
    im = zwp_input_method_manager_v2_get_input_method(mgr, seat);
    zwp_input_method_v2_add_listener(im, &im_l, NULL);
    printf("ready\n"); fflush(stdout);
    for (;;) {
        wl_display_flush(dpy);
        struct pollfd pf = { wl_display_get_fd(dpy), POLLIN, 0 };
        if (poll(&pf, 1, 50) > 0) { if (wl_display_dispatch(dpy) < 0) return 0; }
        else wl_display_dispatch_pending(dpy);
        if (active && stage == 1 && since() > 0.3) {
            zwp_input_method_v2_set_preedit_string(im, "ni hao", 0, 6);
            zwp_input_method_v2_commit(im, serial);
            printf("preedit sent\n"); fflush(stdout);
            stage = 2; clock_gettime(CLOCK_MONOTONIC, &stage_at);
        } else if (active && stage == 2 && since() > 1.5) {
            zwp_input_method_v2_commit_string(im, "\xe4\xbd\xa0\xe5\xa5\xbd");
            zwp_input_method_v2_commit(im, serial);
            printf("commit sent\n"); fflush(stdout);
            stage = 3;
        }
    }
}
