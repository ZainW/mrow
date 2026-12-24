"""What it's like to use: the start, frames, memory and rest, in a window on a desktop nobody sees.

Both apps are timed by one stopwatch neither knows about. `WAYLAND_DEBUG` has libwayland write down
every message with the wall clock's time, and a step's time is from when the seat sent the key or
the wheel to when the app handed over the next picture: queueing, layout, drawing and presenting."""

import bisect
import ctypes
import json
import math
import os
from pathlib import Path
import re
import shutil
import statistics
import struct
import subprocess
import time

import forge
from session import Session, stop, wait_for

PICTURE = re.compile(rb"^\[(\d+):(\d+):([\d.]+)\][^\n]*wl_surface#\d+\.attach\(wl_buffer", re.M)
FIRST_ROW_TITLE = "25,188 230x24"
ASK_ANSWER = "850,200 360x460"
DIFF_CODE = "340,300 460x480"
DAY = 86400


class App:
    def __init__(self, name, binary, config, libs=""):
        self.name, self.binary, self.config, self.libs = name, Path(binary), config, libs


class Running:
    """An app in a window, with a home that outlives it."""

    def __init__(self, session, app, home, made):
        self.s, self.app, self.log = session, app, session.log(app.name)
        settings = home / ".config" / app.config / "settings.json"
        if not settings.exists():
            settings.parent.mkdir(parents=True)
            settings.write_text(json.dumps(forge.settings(made, "99.0.0")))
        self.begun = time.time()
        self.p = session.start(app.name, [app.binary], WAYLAND_DISPLAY=session.display.name, WAYLAND_DEBUG="client", HOME=str(home), LD_LIBRARY_PATH=app.libs,
                               XDG_CONFIG_HOME=str(home / ".config"), XDG_CACHE_HOME=str(home / ".cache"), XDG_DATA_HOME=str(home / ".local/share"))
        self.proc = Path(f"/proc/{self.p.pid}")
        self.read = 0
        self.seen = []

    def pictures(self):
        """When each picture so far was handed over, in seconds since the epoch."""
        midnight = self.begun - self.begun % DAY
        with self.log.open("rb") as f:
            f.seek(self.read)
            more = f.read()
        whole = more.rfind(b"\n") + 1
        self.read += whole
        for m in PICTURE.finditer(more[:whole]):
            at = midnight + int(m[1]) * 3600 + int(m[2]) * 60 + float(m[3])
            self.seen.append(at if at > self.begun - 1 else at + DAY)
        return self.seen

    def cpu(self):
        """Milliseconds of CPU all its threads have used."""
        said = (self.proc / "stat").read_text().rsplit(")", 1)[1].split()
        return (int(said[11]) + int(said[12])) * 1000 / os.sysconf("SC_CLK_TCK")

    def wakeups(self):
        return sum(int(re.search(r"^voluntary_ctxt_switches:\s+(\d+)", (t / "status").read_text(), re.M)[1]) for t in (self.proc / "task").iterdir())

    def waits(self):
        """What each thread is waiting in, the window's first: its state, the kernel's name for the wait, and the system call."""
        out = []
        for t in sorted((self.proc / "task").iterdir(), key=lambda t: int(t.name)):
            try:
                out.append(" ".join([(t / "stat").read_text().rsplit(")", 1)[1].split()[0], (t / "wchan").read_text(), (t / "syscall").read_text().split()[0]]))
            except OSError:
                continue
        return out

    def memory(self):
        """Megabytes: its share of what's in memory, what only it has, and what the GPU holds for it."""
        said = dict(re.findall(r"^(\w+):\s+(\d+) kB", (self.proc / "smaps_rollup").read_text(), re.M))
        gpu = {}
        for f in (self.proc / "fdinfo").iterdir():
            try:
                text = f.read_text()
            except OSError:
                continue
            if client := re.search(r"^drm-client-id:\s*(\d+)", text, re.M):
                gpu[client[1]] = sum(int(n) for n in re.findall(r"^drm-total-(?:vram|gtt|cpu\w*):\s*(\d+) KiB", text, re.M))
        mb = lambda kb: round(int(kb) / 1024, 1)
        return {"pss": mb(said["Pss"]), "private": mb(int(said["Private_Clean"]) + int(said["Private_Dirty"])), "dirty": mb(said["Private_Dirty"]), "gpu": mb(sum(gpu.values()))}

    def libraries(self):
        """Every shared library in it, by size."""
        paths = {line.split(None, 5)[5].strip() for line in (self.proc / "maps").read_text().splitlines() if ".so" in line}
        return dict(sorted(((Path(p).name, os.path.getsize(p)) for p in paths if os.path.exists(p)), key=lambda f: -f[1]))

    def settle(self, quiet=0.4, most=10):
        """Until nothing new has been drawn for a while. False if it never stopped."""
        end = time.time() + most
        while time.time() < end:
            seen = self.pictures()
            if seen and time.time() - seen[-1] > quiet:
                return True
            time.sleep(0.03)
        return False


class Counted:
    """What a running app's threads do from here on, those they start later included: instructions
    outside the kernel, which other work on the machine doesn't change, and time on a processor,
    in the kernel too, finer than `Running.cpu` has it."""

    PERF_EVENT_OPEN = {"x86_64": 298, "aarch64": 241}[os.uname().machine]
    # An instruction counter: 1 << 1 inherits to new threads, 1 << 5 leaves the kernel out, 1 << 6 the hypervisor.
    WANTED = struct.pack("<IIQQQQQ", 0, 128, 1, 0, 0, 0, 1 << 1 | 1 << 5 | 1 << 6).ljust(128, b"\0")

    def __init__(self, run):
        self.tasks = run.proc / "task"
        self.counters = []
        for t in self.tasks.iterdir():
            fd = ctypes.CDLL(None, use_errno=True).syscall(self.PERF_EVENT_OPEN, self.WANTED, int(t.name), -1, -1, 0)
            if fd < 0:
                raise OSError(ctypes.get_errno(), "perf_event_open")
            self.counters.append(fd)
        self.ran = self.time()

    def time(self):
        return sum(int((t / "schedstat").read_text().split()[0]) for t in self.tasks.iterdir())

    def end(self):
        """Millions of instructions, and milliseconds."""
        said = sum(struct.unpack("<Q", os.read(fd, 8))[0] for fd in self.counters), self.time() - self.ran
        for fd in self.counters:
            os.close(fd)
        return said[0] / 1e6, said[1] / 1e6


def summary(times):
    """Milliseconds, over every step."""
    times = sorted(times)
    if not times:
        return None
    at = lambda q: round(times[min(len(times) - 1, int(q * len(times)))], 1)
    return {"steps": len(times), "median": at(0.5), "p95": at(0.95), "p99": at(0.99), "worst": round(times[-1], 1)}


def steps(run, does, gap):
    """Each of `does`, `gap` seconds apart: how long until the next picture, however late it comes.
    `late` counts those that came after the next step had begun, `no_picture` those with none.
    `held` says what the threads were waiting in when a step had no picture after a tenth of a second."""
    sent, held, moving, began = [], [], 0, 0
    cpu, counted = run.cpu(), Counted(run)
    for do in does:
        before = run.pictures()
        moving += bool(before) and time.time() - before[-1] < 0.02
        began = began or len(before)
        sent.append(time.time())
        do()
        time.sleep(max(0, sent[-1] + gap - time.time()))
        if gap >= 0.1 and (not (drew := run.pictures()) or drew[-1] < sent[-1]):
            held.append({"step": len(sent) - 1, "ms": round((time.time() - sent[-1]) * 1000), "threads": run.waits()})
    cpu, (instructions, ran) = run.cpu() - cpu, counted.end()
    time.sleep(1)
    seen = run.pictures()
    waits = [seen[n] - at if (n := bisect.bisect_left(seen, at)) < len(seen) else math.inf for at in sent]
    took = [w * 1000 for w in waits if w < 1]
    return {"times": took, "cpu": cpu / len(does), "minstr": instructions, "ran": ran, "no_picture": len(waits) - len(took), "late": sum(gap < w < 1 for w in waits), "mid_motion": moving, "pictures": len(seen) - began, "held": held}


def forget(paths):
    """Drops files from the page cache, where nothing else has them mapped."""
    for path in paths:
        fd = os.open(path, os.O_RDONLY)
        os.fsync(fd)
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
        os.close(fd)


def drawn_row(shot):
    """Whether a PPM of FIRST_ROW_TITLE is a title: dark ink on a light ground, and not the bare desktop."""
    if not shot:
        return False
    body = shot.split(b"\n", 3)[3]
    lights = [body[i] + body[i + 1] + body[i + 2] for i in range(0, len(body) - 2, 3)]
    return sum(n < 330 for n in lights) > 40 and sum(n > 540 for n in lights) > len(lights) / 2


def start(session, app, home, made, cold):
    """Milliseconds from starting the process to its first picture, and to the one with the queue."""
    if cold:
        shutil.rmtree(home, ignore_errors=True)
        forget([app.binary, *(Path(app.libs).glob("*.so") if app.libs else []), *(app.binary.resolve().parent.glob("fonts/*.*"))])
    run = Running(session, app, home, made)
    env = session.env | {"WAYLAND_DISPLAY": session.display.name}

    def queue():
        shot = subprocess.run(["grim", "-t", "ppm", "-g", FIRST_ROW_TITLE, "-"], env=env, capture_output=True).stdout
        return time.time() if drawn_row(shot) else None

    seen = wait_for(queue, 40, 0.001)
    time.sleep(0.3)
    pictures = run.pictures()
    there = [t for t in pictures if t <= seen] or pictures[:1]
    out = {"first": (pictures[0] - run.begun) * 1000, "queue": (there[-1] - run.begun) * 1000}
    run.settle()
    out["memory"], out["cpu"] = run.memory(), run.cpu()
    stop(run.p)
    return out


def opening(session, run, do):
    """What's between `do` and a diff on screen: the first picture after it, and the first that has
    the code as it stays, in its colours. The screen is read over and over, as `start` does."""
    env = session.env | {"WAYLAND_DISPLAY": session.display.name}
    run.settle()
    look = lambda: (subprocess.run(["grim", "-t", "ppm", "-g", DIFF_CODE, "-"], env=env, capture_output=True, check=True).stdout, time.time())
    was, n, cpu, at = look()[0], len(run.pictures()), run.cpu(), time.time()
    do()
    shots = []
    while time.time() - at < 3:
        shots.append(look())
    end = shots[-1][0]
    if end == was:
        raise SystemExit(f"{run.app.name} showed nothing new when the big diff was opened")
    still = len(shots)
    while still and shots[still - 1][0] == end:
        still -= 1
    drew = [t for t in run.pictures()[n:] if t <= shots[still][1]]
    if not drew:
        raise SystemExit(f"{run.app.name} drew the big diff without a picture being counted")
    return {"first": (drew[0] - at) * 1000, "whole": (drew[-1] - at) * 1000, "cpu": run.cpu() - cpu}


def rest(session, run, seconds):
    out = {}
    for state in ("focused", "hidden"):
        session.sway("workspace", "2" if state == "hidden" else "1")
        time.sleep(3)
        cpu, woke, drew, at = run.cpu(), run.wakeups(), len(run.pictures()), time.time()
        time.sleep(seconds)
        spent = time.time() - at
        out[state] = {"cpu_percent": round((run.cpu() - cpu) / spent / 10, 3), "wakeups": round((run.wakeups() - woke) / spent, 2), "pictures": len(run.pictures()) - drew}
    session.sway("workspace", "1")
    time.sleep(1)
    return out


def journey(session, app, home, made, minutes, keep, left):
    """One sitting: twelve reviews, tabs, typing, a long diff, Ask, then nothing for a while."""
    key, seat = session.seat.key, session.seat
    asked = made / "asked.log"
    asked.unlink(missing_ok=True)
    run = Running(session, app, home, made)
    wait_for(lambda: run.pictures(), 40)
    seat.move(900, 500)
    time.sleep(2)
    run.settle()
    out = {"frames": {}, "memory": {"after start": run.memory()}}
    shot = lambda name: keep and session.shot(session.work / f"{app.name}-{name}.png")
    frames = out["frames"]
    out["idle"] = rest(session, run, left)

    go = lambda *keys: lambda: key(*keys)
    steps(run, [go("ctrl", "alt", "]")] * 10, 0.4)
    run.settle()
    out["memory"]["after ten requests"] = run.memory()
    frames["switching requests"] = steps(run, [go("ctrl", "alt", "[")] * 10 + [go("ctrl", "alt", "]")] * 10, 0.2)
    shot("requests")
    frames["switching tabs"] = steps(run, [go("ctrl", "alt", n) for n in "231" * 8], 0.2)

    for _ in range(3):
        key("ctrl", "alt", "]")
        time.sleep(0.2)
    time.sleep(1)
    out["open"] = opening(session, run, go("ctrl", "alt", "2"))
    run.settle()
    shot("diff")
    seat.move(900, 600)
    frames["scrolling a big diff"] = steps(run, [lambda: seat.notch(1)] * 150 + [lambda: seat.notch(-1)] * 100, 0.05)
    frames["a fast wheel through it"] = steps(run, [lambda: seat.notch(12)] * 40 + [lambda: seat.notch(-12)] * 40, 0.05)
    shot("scrolled")
    run.settle()
    out["memory"]["after a big diff"] = run.memory()
    key("ctrl", "alt", "[")
    time.sleep(0.5)
    key("ctrl", "alt", "3")
    time.sleep(1)
    frames["scrolling forty threads"] = steps(run, [lambda: seat.notch(1)] * 60 + [lambda: seat.notch(-1)] * 60, 0.05)

    key("ctrl", "k")
    time.sleep(0.4)
    word = "ledger"
    frames["typing in the filter"] = steps(run, ([go(c) for c in word] + [go("BackSpace")] * len(word)) * 4, 0.12)
    shot("filter")
    key("Escape")
    time.sleep(0.4)
    seat.move(900, 500)
    key("ctrl", "alt", "2")
    time.sleep(0.5)
    key("n")
    time.sleep(0.5)
    key("ctrl", "alt", "[")
    time.sleep(0.3)
    key("ctrl", "alt", "3")
    time.sleep(0.8)
    seat.click(765, 205)
    time.sleep(0.4)
    frames["typing a comment"] = steps(run, [go(c) for c in "the queue keeps every ledger row until a batch has been written".replace(" ", "")] + [go("BackSpace")] * 20, 0.1)
    shot("comment")
    key("Escape")
    time.sleep(0.3)

    key("ctrl", "l")
    time.sleep(1)
    for c in "why":
        key(c)
    key("Return")
    wait_for(asked.exists, 30)
    time.sleep(1)
    n, cpu, at = len(run.pictures()), run.cpu(), time.time()
    time.sleep(7)
    drew = run.pictures()[n:]
    frames["an answer streaming in"] = {"times": [(b - a) * 1000 for a, b in zip(drew, drew[1:])], "cpu": (run.cpu() - cpu) / max(1, len(drew)), "no_picture": 0, "late": 0, "mid_motion": 0, "pictures": len(drew), "held": [],
                                        "per_second": round(len(drew) / (time.time() - at), 1)}
    shot("ask")
    body = subprocess.run(["grim", "-t", "ppm", "-g", ASK_ANSWER, "-"], env=session.env | {"WAYLAND_DISPLAY": session.display.name}, capture_output=True, check=True).stdout.split(b"\n", 3)[3]
    if sum(sum(body[i : i + 3]) < 330 for i in range(0, len(body) - 2, 3)) < 1000:
        raise SystemExit(f"{app.name} was sent an answer and doesn't show it: what was timed is a spinner")
    time.sleep(4)
    key("ctrl", "l")
    run.settle()
    if minutes:
        time.sleep(minutes * 60)
        out["memory"][f"after {minutes:g} more minutes"] = run.memory()
    out["libraries"] = run.libraries()
    out["ended"] = run.p.poll()
    stop(run.p)
    return out


def measure(apps, work, runs, starts, minutes, left, control, say):
    """Runs of each app in turn, the first one swapped each round. `control` times fixed work."""
    made = work / "forge"
    forge.write(made)
    out = {a.name: {"cold": [], "warm": [], "journeys": []} for a in apps}
    checks = []
    with Session(work) as session:
        for a in apps:
            start(session, a, work / f"home-{a.name}", made, True)
        for i in range(starts):
            for a in apps if i % 2 == 0 else apps[::-1]:
                for cold in (True, False):
                    checks.append(control())
                    out[a.name]["cold" if cold else "warm"].append(start(session, a, work / f"home-{a.name}", made, cold))
            say(f"start {i + 1}")
        for i in range(runs):
            for a in apps if i % 2 == 0 else apps[::-1]:
                checks.append(control())
                shutil.rmtree(work / f"home-{a.name}", ignore_errors=True)
                out[a.name]["journeys"].append(journey(session, a, work / f"home-{a.name}", made, minutes if i == 0 else 0, i == 0, left))
                (work / "sittings.json").write_text(json.dumps(out))
                say(f"{a.name}, sitting {i + 1}")
    writes = made / "writes.log"
    return {"apps": {n: boil(v) for n, v in out.items()}, "control_ms": checks, "tried_to_write": writes.exists() and writes.read_text().splitlines()}


def spread(ns, places=1):
    """The middle one, and how far apart the rounds were."""
    ns = [round(n, places) for n in ns]
    return {"median": round(statistics.median(ns), places), "low": min(ns), "high": max(ns), "runs": ns} if ns else None


def boil(got):
    """Rounds into figures, each with its spread."""
    out = {"start": {}, "open": {}, "frames": {}, "memory": {}, "idle": {}}
    for kind in ("cold", "warm"):
        for what in ("first", "queue", "cpu"):
            out["start"][f"{kind} {what}"] = spread(r[what] for r in got[kind])
    trips = got["journeys"]
    out["open"] = {k: spread(t["open"][k] for t in trips) for k in trips[0]["open"]}
    for what in trips[0]["frames"]:
        each = [t["frames"][what] for t in trips]
        out["frames"][what] = {**(summary([t for e in each for t in e["times"]]) or {"steps": 0}), "cpu_ms": spread((e["cpu"] for e in each), 2),
                               "sittings": {k: spread(summary(e["times"])[k] for e in each if e["times"]) for k in ("median", "p95")},
                               **{k: sum(e[k] for e in each) for k in ("no_picture", "late", "mid_motion", "pictures")},
                               "held": [h | {"sitting": n + 1} for n, e in enumerate(each) for h in e["held"]]}
        if "per_second" in each[0]:
            out["frames"][what]["per_second"] = spread(e["per_second"] for e in each)
    for what in dict.fromkeys(w for t in trips for w in t["memory"]):
        each = [t["memory"][what] for t in trips if what in t["memory"]]
        out["memory"][what] = {k: spread(m[k] for m in each) for k in each[0]}
    for state in ("focused", "hidden"):
        out["idle"][state] = {k: spread((t["idle"][state][k] for t in trips), 2) for k in ("cpu_percent", "wakeups", "pictures")}
    out["libraries"] = trips[0]["libraries"]
    out["ended_early"] = [t["ended"] for t in trips if t["ended"] is not None]
    return out
