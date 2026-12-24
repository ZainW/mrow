#!/usr/bin/env python3
"""A mouse and a keyboard for a headless sway, which has neither. It speaks the Wayland wire format
itself, so it needs nothing installed. `Seat` is for Python (tools/compare); as a program it does what
standard input says for tools/live.sh, a line at a time, answering "ok" to each:
    move X Y | press | release | scroll DY
    python3 -I tools/seat.py WIDTH HEIGHT
"""

import os
import socket
import struct
import sys
import time

BTN_LEFT = 0x110
KEYMAP = b"""xkb_keymap { xkb_keycodes { include "evdev+aliases(qwerty)" }; xkb_types { include "complete" };
xkb_compat { include "complete" }; xkb_symbols { include "pc+us+inet(evdev)" }; };\0"""
KEYS = {"Escape": 1, "BackSpace": 14, "Tab": 15, "Return": 28, "space": 57, "Home": 102, "Up": 103, "Prior": 104, "End": 107, "Down": 108, "Next": 109,
        "ctrl": 29, "shift": 42, "alt": 56, "-": 12, ",": 51, ".": 52, "/": 53, "[": 26, "]": 27}
KEYS |= {c: 2 + i for i, c in enumerate("1234567890")}
for first, row in ((16, "qwertyuiop"), (30, "asdfghjkl"), (44, "zxcvbnm")):
    KEYS |= {c: first + i for i, c in enumerate(row)}
HELD = {"shift": 1, "ctrl": 4, "alt": 8}


class Seat:
    def __init__(self, path, width, height):
        self.size = (width, height)
        self.wire = socket.socket(socket.AF_UNIX)
        self.wire.connect(path)
        self.heard = self.events()
        self.last = 1
        self.globals = {}
        self.registry = self.new()
        self.send(1, 1, struct.pack("=I", self.registry))
        self.settle()
        seat = self.bind("wl_seat")
        mice = self.bind("zwlr_virtual_pointer_manager_v1")
        self.mouse = self.new()
        self.send(mice, 0, struct.pack("=II", 0, self.mouse))
        boards = self.bind("zwp_virtual_keyboard_manager_v1")
        self.keys = self.new()
        self.send(boards, 0, struct.pack("=II", seat, self.keys))
        fd = os.memfd_create("keymap")
        os.write(fd, KEYMAP)
        self.send(self.keys, 0, struct.pack("=II", 1, len(KEYMAP)), [fd])
        os.close(fd)
        self.settle()

    def new(self):
        self.last += 1
        return self.last

    def send(self, target, op, body=b"", fds=()):
        socket.send_fds(self.wire, [struct.pack("=IHH", target, op, 8 + len(body)) + body], fds)

    def bind(self, name):
        if name not in self.globals:
            sys.exit(f"this compositor has no {name}")
        made, raw = self.new(), name.encode() + b"\0"
        self.send(self.registry, 0, struct.pack("=II", self.globals[name], len(raw)) + raw + b"\0" * (-len(raw) % 4) + struct.pack("=II", 1, made))
        return made

    def events(self):
        held = b""
        while True:
            while len(held) >= 8:
                target, op, size = struct.unpack_from("=IHH", held)
                if len(held) < size:
                    break
                yield target, op, held[8:size]
                held = held[size:]
            more = self.wire.recv(4096)
            if not more:
                sys.exit("sway has gone")
            held += more

    def settle(self):
        """Waits until sway has done everything sent so far."""
        serial = self.new()
        self.send(1, 0, struct.pack("=I", serial))
        for target, op, body in self.heard:
            if target == 1 and op == 0:
                sys.exit("sway refused: " + body[12:].split(b"\0")[0].decode())
            if target == self.registry and op == 0:
                name, size = struct.unpack_from("=II", body)
                self.globals[body[8 : 8 + size - 1].decode()] = name
            if target == serial and op == 0:
                return

    def now(self):
        return int(time.monotonic() * 1000) & 0xFFFFFFFF

    def move(self, x, y):
        self.send(self.mouse, 1, struct.pack("=IIIII", self.now(), max(0, round(x)), max(0, round(y)), *self.size))
        self.done()

    def button(self, down):
        self.send(self.mouse, 2, struct.pack("=III", self.now(), BTN_LEFT, down))
        self.done()

    def scroll(self, dy):
        self.send(self.mouse, 5, struct.pack("=I", 0))
        self.send(self.mouse, 3, struct.pack("=IIi", self.now(), 0, round(dy * 256)))
        self.done()

    def notch(self, n):
        """A mouse's wheel, turned `n` notches down (up when negative): it says how many, where `scroll` says how far."""
        self.send(self.mouse, 5, struct.pack("=I", 0))
        self.send(self.mouse, 7, struct.pack("=IIii", self.now(), 0, n * 15 * 256, n))
        self.done()

    def done(self):
        self.send(self.mouse, 4)
        self.settle()

    def click(self, x, y):
        self.move(x, y)
        time.sleep(0.05)
        self.button(True)
        time.sleep(0.03)
        self.button(False)

    def key(self, *names):
        """The last of `names`, pressed and let go with the others held."""
        *held, name = names
        for h in held:
            self.send(self.keys, 1, struct.pack("=III", self.now(), KEYS[h], 1))
        if held:
            self.send(self.keys, 2, struct.pack("=IIII", sum(HELD[h] for h in held), 0, 0, 0))
        for down in (1, 0):
            self.send(self.keys, 1, struct.pack("=III", self.now(), KEYS[name], down))
        for h in held:
            self.send(self.keys, 1, struct.pack("=III", self.now(), KEYS[h], 0))
        if held:
            self.send(self.keys, 2, struct.pack("=IIII", 0, 0, 0, 0))
        self.settle()


def main():
    seat = Seat(os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]), int(sys.argv[1]), int(sys.argv[2]))
    for line in sys.stdin:
        what, *rest = line.split()
        if what == "move":
            seat.move(*map(float, rest))
        elif what in ("press", "release"):
            seat.button(what == "press")
        elif what == "scroll":
            seat.scroll(float(rest[0]))
        print("ok", flush=True)


if __name__ == "__main__":
    main()
