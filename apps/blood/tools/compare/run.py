#!/usr/bin/env python3
"""Measures the Rust app and this one the same way, and writes one JSON file and one table:
    python3 -I tools/compare/run.py use
    python3 -I tools/compare/run.py [code] [build] [size] [draw] [live] [--out DIR] [--runs N]

`use` is what somebody using them would notice, on a quiet machine and in about an hour: both release
builds through start, rest, scrolling, opening a big diff and an answer streaming in, with memory and
the GPU's, and their sizes. It's `size` and `live`. `--short` goes through everything once in a few
minutes, to see that it runs; its figures mean nothing and go into files of their own.

With no part named it does all five; a part measured alone takes the others from DIR's last results.
`--runs N` is how many sittings each app gets (5), `--starts N` how many cold starts and as many warm
(40), `--rest N` the seconds it's left alone for, focused and then hidden (30), `--minutes N` how long
it's left alone in the first sitting before its memory is read again (10), `--clean N` and
`--edits N` how often each build is timed (1 and 5), `--rust PATH` and `--blood PATH` binaries to
measure instead of the ones it builds (`--blood-package` is the archive of the latter), `--rust-perf
PATH` the Rust app's `perf` build, the only one that draws off-screen without opening a window,
`--rust-commit` the Rust app's commit (main). `--table` only writes the table again.

The windows are on a desktop nobody sees (session.py), against a made-up forge (forge.py). It says
when the machine was busy: a fixed piece of work is timed before every measurement, and figures from
a run where that wandered are for comparing the two, taken in turns, and not for quoting.
Everything is made under DIR (default ~/.cache/mrow-blood-parity/compare), about 20 GB of it builds.

The Rust app's `release` ignores `--snap` and opens a window, so `draw` won't take one, and `live`
starts it on that desktop only. hidden.py refuses to start either where it could reach the person's.
"""

import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import sys
import time

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import build  # noqa: E402
import lines  # noqa: E402
import live  # noqa: E402
import table  # noqa: E402
import variants  # noqa: E402

HERE = Path(__file__).resolve().parents[2]
PARTS = ("code", "build", "size", "draw", "live")


def control():
    """Milliseconds for the same arithmetic every time. It should never change."""
    begun = time.perf_counter()
    n = 0
    for i in range(400_000):
        n = (n * 31 + i) & 0xFFFFFFFF
    return round((time.perf_counter() - begun) * 1000, 2)


def pressure():
    return float(Path("/proc/pressure/cpu").read_text().split("avg60=")[1].split()[0])


def machine():
    cpu = Path("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
    model = next((line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines() if line.startswith("model name")), "")
    return {"cpu": model, "threads": os.cpu_count(), "governor": cpu.read_text().strip() if cpu.exists() else "?", "kernel": platform.release(),
            "memory_gb": round(os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE") / 1e9)}


def quiet(checks, before, after):
    """What the control and the kernel say of the machine during a part."""
    mid = statistics.median(checks) if checks else 0
    spread = round((sorted(checks)[int(len(checks) * 0.9)] / min(checks) - 1) * 100) if checks else 0
    why = []
    if spread > 15:
        why.append(f"the control took up to {spread}% longer than its best")
    for when, (load, waits) in (("before", before), ("after", after)):
        if load > os.cpu_count() * 0.25:
            why.append(f"load {load:.0f} {when} on {os.cpu_count()} threads")
        if waits > 5:
            why.append(f"work waited for a CPU {waits:.0f}% of the minute {when}")
    return {"busy": bool(why), "why": why, "control_ms": {"best": min(checks, default=0), "median": round(mid, 2), "worst": max(checks, default=0)}}


def package_rust(tree, binary, work, bare):
    """The archive its release script makes, of the binary that's built already; `bare`, without
    the debug information that script leaves in."""
    name = f"mrow-linux-{platform.machine()}"
    stage = work / name
    shutil.rmtree(stage, ignore_errors=True)
    for at, what in (("bin/mrow", binary), ("share/applications/com.zain.mrow.desktop", tree.dir / "packaging/linux/com.zain.mrow.desktop"),
                     ("share/icons/hicolor/512x512/apps/com.zain.mrow.png", tree.dir / "packaging/linux/com.zain.mrow.png")):
        (stage / at).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(what, stage / at)
    if bare:
        subprocess.run(["strip", stage / "bin/mrow"], check=True)
    subprocess.run(["tar", "-C", work, "-czf", work / f"{name}.tar.gz", name], check=True)
    shutil.rmtree(stage)
    return work / f"{name}.tar.gz"


def main():
    ask = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ask.add_argument("parts", nargs="*", choices=[*PARTS, "use", []], default=[])
    ask.add_argument("--out", type=Path, default=Path.home() / ".cache/mrow-blood-parity/compare")
    ask.add_argument("--runs", type=int, default=5)
    ask.add_argument("--starts", type=int, default=40)
    ask.add_argument("--rest", type=float, default=30, help="seconds it's left alone for, focused and hidden")
    ask.add_argument("--minutes", type=float, default=10)
    ask.add_argument("--short", action="store_true")
    ask.add_argument("--clean", type=int, default=1)
    ask.add_argument("--edits", type=int, default=5)
    ask.add_argument("--rust", type=Path)
    ask.add_argument("--blood", type=Path)
    ask.add_argument("--blood-package", type=Path)
    ask.add_argument("--rust-perf", type=Path)
    ask.add_argument("--rust-commit", default="main")
    ask.add_argument("--std", type=Path, help="Blood's own checkout, to count its standard library")
    ask.add_argument("--table", action="store_true")
    a = ask.parse_args()
    work = a.out.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if a.short:
        a.runs, a.starts, a.rest, a.minutes, a.clean, a.edits = 1, 1, 5, 0, 1, 1
    kept = work / f"results{'-short' if a.short else ''}.json"
    results = json.loads(kept.read_text()) if kept.exists() else {}
    parts = [] if a.table else {p for q in a.parts for p in (("size", "live") if q == "use" else (q,))} or PARTS
    say = lambda m: print(time.strftime("%H:%M:%S"), m, flush=True)

    if parts:
        rev = lambda name: build.out("git", "-C", HERE, "rev-parse", name).strip()
        top = Path(build.out("git", "-C", HERE, "rev-parse", "--show-toplevel").strip())
        commits = {"rust": rev(a.rust_commit), "blood": rev("HEAD")}
        given = {"rust": a.rust and a.rust.resolve(), "blood": a.blood and a.blood.resolve()}
        made = {}

        def tree(name):
            """Its sources, checked out once they're needed."""
            return made.get(name) or made.setdefault(name, build.Tree(name, top, commits[name], work))

        def built(name, kind="release"):
            if given[name] and kind == "release":
                return given[name]
            t = tree(name)
            if not t.binary(kind).exists():
                t.caches.exists() or t.forget()
                t.build(kind)
            return t.binary(kind)
        if build.out("git", "-C", HERE, "status", "--porcelain", "--", "app", "data", "ask", "kit", "pkg"):
            say("this tree has changes that aren't committed: what's measured is the commit")
        results |= {"machine": machine(), "short": a.short, "commits": {n: f"the build {given[n]}" if given[n] else commits[n][:9] for n in commits}}

    def noted(part, got, before):
        got["machine"] = quiet(got.pop("control_ms", []) or [control() for _ in range(5)], before, (os.getloadavg()[0], pressure()))
        got["when"] = time.strftime("%Y-%m-%d %H:%M")
        results[part] = got
        kept.write_text(json.dumps(results, indent=1))

    for part in PARTS:
        if part not in parts:
            continue
        say(part)
        before = (os.getloadavg()[0], pressure())
        if part == "code":
            noted(part, {"apps": {"rust": lines.rust(tree("rust").dir, tree("rust").env), "blood": lines.blood(tree("blood").dir, a.std)}}, before)
            continue
        if part == "build":
            trees = [tree("rust"), tree("blood")]
            noted(part, build.measure(trees, a.clean, a.edits, control, say), before)
            for t in trees:
                build.out("git", "-C", t.at, "checkout", "-qf", "HEAD")
            continue
        if part == "draw":
            perf = (a.rust_perf or built("rust", "perf")).resolve()
            if "release" in perf.parts:
                raise SystemExit(f"{perf} is a release build: it would open a window. Give the perf build.")
            apps = [live.App("rust", perf, ""), live.App("blood", built("blood"), "", str(HERE / "bin/lib"))]
            noted(part, {"apps": variants.memory(apps, work, a.runs)}, before)
            continue
        rust, blood = built("rust"), built("blood")
        if part == "size":
            archive = a.blood_package
            if not given["blood"]:
                build.out("tools/package-linux.sh", cwd=tree("blood").dir, env=tree("blood").env)
                archive = next((tree("blood").dir / "dist").glob("mrow-blood-*.tar.gz"))
            released = package_rust(tree("rust"), rust, work, False).stat().st_size
            noted(part, {"apps": {"rust": build.sizes("rust", rust, package_rust(tree("rust"), rust, work, True), work) | {"released": released},
                                  "blood": build.sizes("blood", blood, archive, work) | ({"released": archive.stat().st_size} if archive else {})}}, before)
        else:
            # The builds before it leave the machine busy for a while.
            for _ in range(60):
                if os.getloadavg()[0] < 1:
                    break
                time.sleep(5)
            before = (os.getloadavg()[0], pressure())
            apps = [live.App("rust", rust, "mrow"), live.App("blood", blood, "mrow-blood", str(HERE / "bin/lib"))]
            noted(part, live.measure(apps, work, a.runs, a.starts, a.minutes, a.rest, control, say) | {"rounds": {"sittings": a.runs, "starts": a.starts}}, before)
    page = kept.with_suffix(".md")
    page.write_text(table.write(results))
    print(page)


main()
