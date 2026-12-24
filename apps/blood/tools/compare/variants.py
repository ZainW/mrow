#!/usr/bin/env python3
"""Compares builds of this app that should look the same and cost differently, such as two of wgpu:
    python3 -I tools/compare/variants.py [pixels] [memory] [live] OUT NAME=BINARY[:LIBRARIES] …

The first is what the others are held to. `pixels` draws every scene with each, in both themes and
at both sizes the pictures of the port are made at, and compares them exactly, and the first with
itself, for scenes that differ on their own. `memory` is the most a
scene takes to draw off-screen. `live` is a window on a desktop nobody sees (session.py): start,
memory once settled, and scrolling. All take the builds in turns."""

from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import time

sys.dont_write_bytecode = True
sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[1])]
import forge  # noqa: E402
import hidden  # noqa: E402
import live  # noqa: E402
from session import Session, stop, wait_for  # noqa: E402

HERE = Path(__file__).resolve().parents[2]
ROUNDS = 7
WINDOW = "review:gitlab:fieldnotes/ledger!214"


def env(app, home):
    """Nothing of the person's: no display, no bus, no settings."""
    return {"HOME": str(home), "PATH": "/usr/bin", "LANG": "C.UTF-8", "LD_LIBRARY_PATH": app.libs,
            "XDG_RUNTIME_DIR": str(home), "DBUS_SESSION_BUS_ADDRESS": f"unix:path={home}/none"}


def snap(app, scene, out, *how):
    """Draws a scene; the most memory it had, in megabytes."""
    home = out.parent / "home"
    home.mkdir(parents=True, exist_ok=True)
    with open(f"{out}.log", "wb") as log:
        p = subprocess.Popen([app.binary, "--scene", scene, *(how or ("--size", "1240x820")), "--snap", out], cwd=HERE, env=hidden.check(env(app, home)), stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        _, status, used = os.wait4(p.pid, 0)
        p.returncode = status
    return None if status else used.ru_maxrss / 1024


def pixels(apps, work):
    first = apps[0]
    scenes = subprocess.run([first.binary, "--list-scenes"], env=env(first, work), capture_output=True, text=True, check=True).stdout.split()
    again = live.App(f"{first.name} again", first.binary, "", first.libs)

    cases = {}
    for theme in ("light", "dark"):
        for scene in scenes:
            for size in ("1240x820", "760x820"):
                cases[f"{scene} {theme} {size}"] = (scene, "--theme", theme, "--size", size)
            if scene.startswith("window-review"):
                cases[f"{scene} {theme} window"] = (scene, "--theme", theme, "--size", "1040x780", "--window", WINDOW)

    def one(case):
        said = {}
        for a in (first, again, *apps[1:]):
            out = work / "pixels" / a.name / f"{case.replace(' ', '-')}.png"
            out.parent.mkdir(parents=True, exist_ok=True)
            out.unlink(missing_ok=True)
            snap(a, cases[case][0], out, *cases[case][1:])
            said[a.name] = hashlib.sha256(out.read_bytes()).hexdigest() if out.exists() else "failed"
            # What differs is kept to be looked at, with the first's; hundreds of the same picture aren't.
            if a is not first and said[a.name] == said[first.name]:
                out.unlink(missing_ok=True)
        if len(set(said.values())) == 1:
            (work / "pixels" / first.name / f"{case.replace(' ', '-')}.png").unlink(missing_ok=True)
        return case, said

    with ThreadPoolExecutor(6) as pool:
        got = dict(pool.map(one, cases))
    out = {"scenes": len(scenes), "pictures": len(cases), "different pictures": len({v[first.name] for v in got.values()}), "failed": sorted(s for s, v in got.items() if v[first.name] == "failed")}
    for name in (again.name, *(a.name for a in apps[1:])):
        out[name] = sorted(s for s, v in got.items() if v[name] != v[first.name])
    return out


def memory(apps, work, rounds=ROUNDS):
    got = {a.name: {} for a in apps}
    for i in range(rounds):
        for a in apps if i % 2 == 0 else apps[::-1]:
            for scene in ("to-review", "changes", "big-diff"):
                out = work / "memory.png"
                out.unlink(missing_ok=True)
                most = snap(a, scene, out)
                if not most or not out.exists():
                    raise SystemExit(f"{a.binary} didn't draw {scene} off-screen: see {out}.log. The Rust app does so only in a `perf` or debug build.")
                got[a.name].setdefault(scene, []).append(round(most, 1))
    return {n: {s: {"median": statistics.median(v), "runs": v} for s, v in by.items()} for n, by in got.items()}


def window(apps, work):
    made = work / "forge"
    forge.write(made)
    got = {a.name: {"first": [], "queue": [], "cold": [], "minstr": [], "ran": [], "scroll": [], "cpu": [], "medians": [], "settled": [], "scrolled": []} for a in apps}
    with Session(work) as session:
        for a in apps:
            live.start(session, a, work / f"home-{a.name}", made, True)
        for i in range(ROUNDS):
            for a in apps if i % 2 == 0 else apps[::-1]:
                home, into = work / f"home-{a.name}", got[a.name]
                into["cold"].append(live.start(session, a, home, made, True)["queue"])
                begun = live.start(session, a, home, made, False)
                into["first"].append(begun["first"])
                into["queue"].append(begun["queue"])
                into["settled"].append(begun["memory"])
                run = live.Running(session, a, home, made)
                wait_for(lambda: run.pictures(), 40)
                time.sleep(1.5)
                run.settle()
                for _ in range(14):
                    session.seat.key("ctrl", "alt", "]")
                    time.sleep(0.2)
                session.seat.key("ctrl", "alt", "2")
                time.sleep(1)
                run.settle()
                session.seat.move(900, 500)
                session.seat.move(900, 600)
                each = live.steps(run, [lambda: session.seat.notch(1)] * 80 + [lambda: session.seat.notch(-1)] * 60, 0.05)
                if i == 0:
                    session.shot(work / f"{a.name}.png")
                if not each["times"]:
                    raise SystemExit(f"{a.name} drew nothing while scrolling: see {a.name}.png")
                into["scroll"] += each["times"]
                into["cpu"].append(each["cpu"])
                into["minstr"].append(each["minstr"] / each["pictures"])
                into["ran"].append(each["ran"] / each["pictures"])
                into["medians"].append(round(statistics.median(each["times"]), 1))
                into["scrolled"].append(run.memory())
                stop(run.p)
            print(f"round {i + 1}", flush=True)
    mid = lambda ns: round(statistics.median(ns), 1)
    spread = lambda ns: {"median": round(statistics.median(ns), 2), "from": round(min(ns), 2), "to": round(max(ns), 2), "runs": len(ns)}
    return {n: {"first picture, ms": spread(v["first"]), "queue, ms": spread(v["queue"]), "queue with nothing cached, ms": spread(v["cold"]),
                "instructions a picture, millions": spread(v["minstr"]), "CPU a picture, ms": spread(v["ran"]), "scrolling, ms": live.summary(v["scroll"]) | {"medians": v["medians"]}, "CPU a step, ms": round(statistics.median(v["cpu"]), 2),
                **{f"{when}, MB": {k: mid([m[k] for m in v[when]]) for k in v[when][0]} for when in ("settled", "scrolled")}} for n, v in got.items()}


def main():
    parts = {"pixels": pixels, "memory": memory, "live": window}
    asked = [a for a in sys.argv[1:] if a in parts]
    work, *given = [a for a in sys.argv[1:] if a not in parts]
    work = Path(work).resolve()
    work.mkdir(parents=True, exist_ok=True)
    apps = []
    for g in given:
        name, _, at = g.partition("=")
        binary, _, libs = at.partition(":")
        apps.append(live.App(name, Path(binary).resolve(), "mrow-blood", libs and str(Path(libs).resolve())))
    kept = work / "variants.json"
    out = json.loads(kept.read_text()) if kept.exists() else {}
    for part in asked or parts:
        out[part] = parts[part](apps, work)
        out[part + " load"] = [round(n) for n in os.getloadavg()]
        kept.write_text(json.dumps(out, indent=1))
        print(json.dumps({part: out[part], "load": out[part + " load"]}, indent=1), flush=True)
    shutil.rmtree(work / "forge", ignore_errors=True)


if __name__ == "__main__":
    main()
