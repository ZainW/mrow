// What the Wayland wheel says before the shell's own rules (shell_linux.c) see it: a turn by its
// notches. Included once, from wayland_linux.c.
#ifndef UI_LINUX_KEYS_H
#define UI_LINUX_KEYS_H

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
    bool fine = s->axis_fine;
    s->axis_fine = s->axis_wheel = false;
    bool stop = (v.stop || h.stop) && (v.stop || dy == 0.0) && (h.stop || dx == 0.0);
    if (dx == 0.0 && dy == 0.0 && !(stop && s->axis_active)) return;
    // The modifier keys held, and whether this is a touchpad's points or a wheel's notches.
    uint32_t mods = (s->xkb_st ? xkb_mods(s->xkb_st) : 0u) | ((fine || (stop && s->axis_active)) ? UI_WHEEL_PRECISE : UI_WHEEL_NOTCH);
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
