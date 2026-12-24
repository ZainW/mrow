"""One desktop nobody sees, for both apps: a headless sway at a fixed size, a bus that can start
nothing (see tools/live.sh for why) and a seat. Each app gets an empty environment and a home of its
own, with a `gh` and a `glab` that answer from the files beside this one."""

import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import hidden  # noqa: E402
from seat import Seat  # noqa: E402

BUS = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
"""


def wait_for(what, seconds=20, every=0.02):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if got := what():
            return got
        time.sleep(every)
    raise TimeoutError


class Session:
    def __init__(self, work, size=(1240, 820)):
        self.work, self.size = work, size
        self.run = Path(tempfile.mkdtemp(prefix="mrow-cmp.", dir="/dev/shm"))
        self.started = []
        self.env = {"HOME": str(work), "LANG": "C.UTF-8", "PATH": "/usr/bin", "XDG_RUNTIME_DIR": str(self.run),
                    "DBUS_SESSION_BUS_ADDRESS": f"unix:path={self.run}/bus"}

    def __enter__(self):
        (self.run / "bus.conf").write_text(BUS.format(self.run))
        (self.run / "sway.conf").write_text("output HEADLESS-1 resolution {}x{} scale 1\ndefault_border none\nxwayland disable\n".format(*self.size))
        self.start("bus", ["dbus-daemon", f"--config-file={self.run}/bus.conf", "--nofork", "--nopidfile"])
        wait_for((self.run / "bus").exists)
        self.start("sway", ["sway", "-c", self.run / "sway.conf"], WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1")
        self.ipc = str(wait_for(lambda: next(self.run.glob("sway-ipc.*"), None)))
        self.display = wait_for(lambda: next((p for p in self.run.glob("wayland-?")), None))
        self.seat = Seat(str(self.display), *self.size)
        self.seat.move(1, 1)
        return self

    def __exit__(self, *_):
        for p in reversed(self.started):
            stop(p)
        shutil.rmtree(self.run)

    def start(self, name, cmd, **env):
        p = subprocess.Popen([str(c) for c in cmd], env=hidden.check(self.env | env), stdin=subprocess.DEVNULL, stdout=open(self.log(name), "w"), stderr=subprocess.STDOUT)
        self.started.append(p)
        return p

    def log(self, name):
        return self.run / f"{name}.log"

    def sway(self, *args):
        return subprocess.run(["swaymsg", *args], env=self.env | {"SWAYSOCK": self.ipc}, check=True, capture_output=True, text=True).stdout

    def shot(self, path):
        subprocess.run(["grim", str(path)], env=self.env | {"WAYLAND_DISPLAY": self.display.name}, check=True)

    def windows(self):
        def walk(n):
            if n.get("pid") and n.get("app_id"):
                yield n
            for m in n.get("nodes", []) + n.get("floating_nodes", []):
                yield from walk(m)
        return list(walk(json.loads(self.sway("-t", "get_tree"))))


def stop(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.send_signal(signal.SIGKILL)
            p.wait()
