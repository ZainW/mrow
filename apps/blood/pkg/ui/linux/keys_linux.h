// What the Wayland keyboard and wheel say before the shell's own rules (shell_linux.c) see it: a
// dead key or the Compose key typed as what the sequence comes to, and a wheel's turn by its
// notches. Included once, from wayland_linux.c.
#ifndef UI_LINUX_KEYS_H
#define UI_LINUX_KEYS_H

#include <xkbcommon/xkbcommon-compose.h>

// The locale whose sequences apply, by the same variables in the same order as setlocale.
static const char *compose_locale(void) {
    static const char *const names[] = { "LC_ALL", "LC_CTYPE", "LANG" };
    for (size_t i = 0; i < sizeof(names) / sizeof(names[0]); i++) {
        const char *v = getenv(names[i]);
        if (v && *v) return v;
    }
    return "C";
}

static void compose_open(LinuxShell *s) {
    if (s->compose || !s->xkb_ctx) return;
    struct xkb_compose_table *t = xkb_compose_table_new_from_locale(s->xkb_ctx, compose_locale(), XKB_COMPOSE_COMPILE_NO_FLAGS);
    // A locale the system has no table for still has the plain one.
    if (!t) t = xkb_compose_table_new_from_locale(s->xkb_ctx, "C", XKB_COMPOSE_COMPILE_NO_FLAGS);
    if (!t) return;
    s->compose = xkb_compose_state_new(t, XKB_COMPOSE_STATE_NO_FLAGS);
    xkb_compose_table_unref(t);
}

static void compose_reset(LinuxShell *s) {
    if (s->compose) xkb_compose_state_reset(s->compose);
}

// One pressed key through the compose table. True when the sequence took it: a dead key waiting
// for its letter, the letter that finished it (typed here), or the Escape that gave it up. A key
// that breaks a sequence off types itself.
static bool compose_key(LinuxShell *s, uint32_t kc) {
    if (!s->compose || !s->xkb_st) return false;
    uint32_t mods = xkb_mods(s->xkb_st);
    xkb_keysym_t sym = xkb_state_key_get_one_sym(s->xkb_st, kc);
    if (xkb_compose_state_feed(s->compose, sym) != XKB_COMPOSE_FEED_ACCEPTED) return false;
    enum xkb_compose_status now = xkb_compose_state_get_status(s->compose);
    if (now == XKB_COMPOSE_COMPOSING) return true;
    if (now == XKB_COMPOSE_CANCELLED) {
        compose_reset(s);
        return sym == XKB_KEY_Escape;
    }
    if (now != XKB_COMPOSE_COMPOSED) return false;
    char typed[64];
    int n = xkb_compose_state_get_utf8(s->compose, typed, sizeof(typed));
    compose_reset(s);
    if (n <= 0 || (mods & (MOD_PRIMARY | MOD_SUPER)) != 0u) return false;
    uint64_t ts = mono_ns();
    for (const uint8_t *p = (const uint8_t *)typed; *p != 0u;) {
        int extra = *p < 0x80u ? 0 : (*p < 0xE0u ? 1 : (*p < 0xF0u ? 2 : 3));
        uint32_t ch = extra == 0 ? *p : (uint32_t)(*p & (0x3Fu >> extra));
        p++;
        while (extra-- > 0 && (*p & 0xC0u) == 0x80u) ch = (ch << 6) | (*p++ & 0x3Fu);
        if (ch >= 32u && ch != 127u) ui_linux_push(s, (HostEvent){ .kind = EV_TEXT, .mods = mods, .b = (int32_t)ch, .t_ns = ts });
    }
    return true;
}

// A notch of a wheel, and a touchpad's points for each of the compositor's, as Rune turns them on
// Linux (runtime/scroll/x.rs, unix/wayland/seat/axis.rs, both after Chromium).
#define WHEEL_NOTCH_PT 120.0
#define TOUCHPAD_GAIN  12.0

// All the pointer said of turning since the last wl_pointer.frame. A wheel that gives its notches,
// whole or in 120ths, is believed over the distance it sends beside them.
static void axis_flush(LinuxShell *s) {
    struct ui_axis v = s->axis_v, h = s->axis_h;
    s->axis_v = (struct ui_axis){ 0 };
    s->axis_h = (struct ui_axis){ 0 };
    bool parts = v.v120 != 0 || h.v120 != 0, whole = v.notches != 0 || h.notches != 0;
    double dx, dy;
    if (parts) { dx = h.v120 / 120.0 * WHEEL_NOTCH_PT; dy = v.v120 / 120.0 * WHEEL_NOTCH_PT; }
    else if (whole) { dx = h.notches * WHEEL_NOTCH_PT; dy = v.notches * WHEEL_NOTCH_PT; }
    else { double k = s->axis_fine ? TOUCHPAD_GAIN : 1.0; dx = h.points * k; dy = v.points * k; }
    bool phased = s->wl_seat_ver >= 5u && !parts && !whole && !s->axis_wheel;
    s->axis_fine = s->axis_wheel = false;
    bool stop = (v.stop || h.stop) && (v.stop || dy == 0.0) && (h.stop || dx == 0.0);
    if (dx == 0.0 && dy == 0.0 && !(stop && s->axis_active)) return;
    // The modifier keys held, and whether this is a touchpad's points or a wheel's notches.
    uint32_t mods = (s->xkb_st ? xkb_mods(s->xkb_st) : 0u) | (parts || whole ? 0u : UI_WHEEL_PRECISE);
    uint64_t now = mono_ns();
    if (phased) {
        uint32_t phase = stop ? UI_WHEEL_PHASE_ENDED : s->axis_active ? UI_WHEEL_PHASE_CHANGED : UI_WHEEL_PHASE_BEGAN;
        mods |= phase << UI_WHEEL_PHASE_SHIFT;
        // A busy renderer can dispatch a whole gesture together. Preserve the seat's
        // intervals within the gesture, including wrap of its millisecond counter.
        if (s->axis_active) {
            uint64_t sample = s->axis_ns + (uint64_t)(s->axis_ms - s->axis_prev_ms) * 1000000u;
            if (sample <= now + 1000000000u) now = sample;
        }
        s->axis_prev_ms = s->axis_ms;
        s->axis_ns = now;
    }
    s->axis_active = phased && !stop;
    // Shift turns a wheel sideways.
    if ((parts || whole) && (mods & MOD_SHIFT) != 0u && (mods & MOD_PRIMARY) == 0u && dx == 0.0) { dx = dy; dy = 0.0; }
    // Wayland scrolls down by positive points; the Mac's deltas run the other way.
    ui_linux_push(s, (HostEvent){ .kind = EV_SCROLL, .mods = mods, .a = clamp_fp16(-dx), .b = clamp_fp16(-dy), .t_ns = now });
}

#endif
