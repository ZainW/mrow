#!/usr/bin/env python3
"""Whether a build lasts: one long sitting in a window on a desktop nobody sees (session.py).
    python3 -I tools/compare/endure.py [--short | --windows N] OUT NAME=BINARY[:LIBRARIES] …

It scrolls a long diff, is resized, hidden, moved between scales, loses its screen, and opens and
closes a review window, over and over, and is then asked to quit. `--windows` only opens and closes N. Memory is read as each part goes
on, so what grows shows: the pages the app has written to, since those of a driver's file are its own
or not by what else runs. What the app and the driver say is kept. `VK_LAYER_…` and `VK_DRIVER_FILES`
of the caller reach the app, for Vulkan's validation layers and other drivers."""

import json
import os
from pathlib import Path
import random
import shutil
import sys
import time

sys.dont_write_bytecode = True
sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[1])]
import forge  # noqa: E402
import live  # noqa: E402
from session import Session, stop, wait_for  # noqa: E402

READINGS = 6


def where(run):
    """Megabytes written to, by what they're for: C's heap, other memory asked for, and files."""
    got, name = {}, ""
    for line in (run.proc / "smaps").read_text().splitlines():
        if line[0] in "0123456789abcdef" and "-" in line.split(None, 1)[0]:
            file = line.split(None, 5)[5:]
            name = "asked for" if not file or file[0].startswith("[anon") else "heap" if file[0] == "[heap]" else "stack" if file[0] == "[stack]" else "files"
        elif line.startswith("Private_Dirty"):
            got[name] = got.get(name, 0) + int(line.split()[1])
    return {k: round(v / 1024, 1) for k, v in got.items()}


class Sitting:
    def __init__(self, session, run, short):
        self.s, self.run, self.short, self.rng = session, run, short, random.Random(7)
        self.parts = {}

    def alive(self, doing):
        if (code := self.run.p.poll()) is not None:
            raise SystemExit(f"{self.run.app.name} ended with {code} while {doing}: see its log")

    def app(self, command):
        self.s.sway(f"[pid={self.run.p.pid}] {command}")

    def part(self, name, times, do):
        """`times` of `do`, with memory read at even steps. The first reading comes after one step's share, once caches are filled."""
        times = max(READINGS, times // 20) if self.short else times
        frames, memory = len(self.run.pictures()), []
        for i in range(times):
            do(i)
            self.alive(name)
            if (i + 1) % (times // READINGS) == 0:
                self.run.settle(most=5)
                memory.append(self.run.memory())
        self.parts[name] = {"times": times, "frames": len(self.run.pictures()) - frames, "memory": memory, "where": where(self.run)}
        print(f"  {name}: {times} times, {self.parts[name]['frames']} frames, MB written to "
              f"{' '.join(str(m['dirty']) for m in memory)}, on the GPU {' '.join(str(m['gpu']) for m in memory)}; {self.parts[name]['where']}", flush=True)

    def scroll(self, i):
        self.s.seat.notch(1 if i // 150 % 2 == 0 else -1)
        time.sleep(0.012)

    def resize(self, i):
        self.app(f"resize set {self.rng.randrange(520, 1240)} {self.rng.randrange(420, 820)}")
        self.s.seat.notch(self.rng.choice((-1, 1)))
        time.sleep(0.03)

    def hide(self, i):
        self.app("move scratchpad")
        self.s.seat.key("Down")
        time.sleep(0.1)
        self.app("scratchpad show")
        time.sleep(0.1)

    def rescale(self, i):
        self.s.sway("output HEADLESS-1 scale " + ("1.5", "2", "1")[i % 3])
        time.sleep(0.15)

    def unplug(self, i):
        self.s.sway("output HEADLESS-1 disable")
        time.sleep(0.15)
        self.s.sway("output HEADLESS-1 enable")
        time.sleep(0.25)

    def window(self, i):
        self.app("focus")
        there = {w["id"] for w in self.s.windows()}
        self.s.seat.key("ctrl", "alt", "o")
        new = wait_for(lambda: next((w for w in self.s.windows() if w["id"] not in there), None), 10)
        time.sleep(0.1)
        self.s.sway(f"[con_id={new['id']}] kill")
        wait_for(lambda: new["id"] not in {w["id"] for w in self.s.windows()}, 10)


def sit(session, app, work, made, short, windows):
    home = work / f"home-{app.name}"
    shutil.rmtree(home, ignore_errors=True)
    settings = home / ".config" / app.config / "settings.json"
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps(forge.settings(made, "99.0.0") | {"experimentalWindows": True}))
    run = live.Running(session, app, home, made)
    wait_for(lambda: run.pictures(), 60)
    time.sleep(2)
    run.settle()
    sitting = Sitting(session, run, short)
    for _ in range(14):
        session.seat.key("ctrl", "alt", "]")
        time.sleep(0.2)
    session.seat.key("ctrl", "alt", "2")
    time.sleep(1)
    sitting.app("floating enable")
    session.seat.move(700, 450)
    if windows:
        sitting.part("opening windows", windows, sitting.window)
        stop(run.p)
        return {"parts": sitting.parts}
    sitting.part("scrolling", 6000, sitting.scroll)
    sitting.part("resizing", 1200, sitting.resize)
    sitting.app("resize set 1240 820")
    sitting.app("move position 0 0")
    sitting.part("hiding", 120, sitting.hide)
    sitting.part("changing scale", 90, sitting.rescale)
    session.sway("output HEADLESS-1 scale 1")
    sitting.part("losing the screen", 60, sitting.unplug)
    sitting.app("move position 0 0")
    sitting.part("opening windows", 120, sitting.window)
    sitting.app("focus")
    sitting.part("scrolling again", 3000, sitting.scroll)
    session.shot(work / f"{app.name}.png")
    session.seat.key("ctrl", "q")
    began = time.time()
    try:
        code = wait_for(lambda: None if run.p.poll() is None else (run.p.returncode,), 20)[0]
    except TimeoutError:
        code = "didn't quit"
    said = [line for line in run.log.read_text(errors="replace").splitlines() if not line.startswith("[") and line.strip()]
    kept = home / ".cache" / app.config / "rune.log"
    out = {"parts": sitting.parts, "frames": len(run.pictures()), "exit": code, "quit in, s": round(time.time() - began, 2), "stderr": said[:200], "log": kept.read_text().splitlines() if kept.exists() else []}
    print(f"  {out['frames']} frames, quit with {code} in {out['quit in, s']} s, said {len(said)} lines, logged {len(out['log'])}", flush=True)
    for line in (said + out["log"])[:12]:
        print("   ", line[:300])
    stop(run.p)
    return out


def main():
    args = sys.argv[1:]
    short = "--short" in args
    windows = int(args.pop(args.index("--windows") + 1)) if "--windows" in args else 0
    work, *given = [a for a in args if a not in ("--short", "--windows")]
    work = Path(work).resolve()
    work.mkdir(parents=True, exist_ok=True)
    made = work / "forge"
    forge.write(made)
    got = {}
    for g in given:
        name, _, at = g.partition("=")
        binary, _, libs = at.partition(":")
        print(name, flush=True)
        with Session(work) as session:
            session.env |= {k: v for k, v in os.environ.items() if k.startswith("VK_")}
            got[name] = sit(session, live.App(name, Path(binary).resolve(), "mrow-blood", libs and str(Path(libs).resolve())), work, made, short, windows)
    (work / "endure.json").write_text(json.dumps(got, indent=1))
    shutil.rmtree(made, ignore_errors=True)


if __name__ == "__main__":
    main()
