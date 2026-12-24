"""Keeps whatever a tool starts off the person's own desktop. A build that ignores `--snap` opens a
window: the Rust app's `release` does, as Rune draws off-screen only in a debug or `profile` build.

Unsetting WAYLAND_DISPLAY isn't enough. Without it a program tries `wayland-0` in XDG_RUNTIME_DIR,
which is the person's again, and their session bus is beside it."""

import os
from pathlib import Path

NOWHERE = "/nonexistent/mrow-hidden"
THEIRS = ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID")


def env(**more):
    """This environment with no way to a display or a bus."""
    clean = {k: v for k, v in os.environ.items() if k not in THEIRS}
    return clean | {"XDG_RUNTIME_DIR": NOWHERE, "DBUS_SESSION_BUS_ADDRESS": f"unix:path={NOWHERE}/bus"} | more


def check(env):
    """`env`, unless a program started with it could reach the person's desktop."""
    run = env.get("XDG_RUNTIME_DIR", "")
    shown = os.path.join(run, env.get("WAYLAND_DISPLAY") or "wayland-0")
    theirs = Path(f"/run/user/{os.getuid()}")
    for why, bad in (("DISPLAY is set", env.get("DISPLAY")), ("WAYLAND_SOCKET is set", env.get("WAYLAND_SOCKET")), ("XDG_RUNTIME_DIR isn't set", not run),
                     (f"{shown} is the person's display", Path(shown).resolve().is_relative_to(theirs)),
                     ("the session bus is the person's", str(theirs) in env.get("DBUS_SESSION_BUS_ADDRESS", str(theirs)))):
        if bad:
            raise SystemExit(f"Not started: {why}.")
    return env
