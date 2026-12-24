"""The results as a page for people, and the few lines of it that go in the project's README:
    python3 -I tools/compare/page.py [DIR] > page.md
    python3 -I tools/compare/page.py [DIR] --highlights
DIR holds run.py's results.json, and suites.json with how long each app's tests take."""

import json
from pathlib import Path
import sys
import time

SAME = 0.05
MANY = 20


def middle(v):
    return v["median"] if isinstance(v, dict) else v


def alike(a, b):
    """Less than a twentieth apart, or each app's rounds reach into the other's. Out of many rounds the
    odd one always does, and the middle one can be trusted."""
    x, y = middle(a), middle(b)
    if abs(x - y) <= SAME * max(x, y):
        return True
    spread = isinstance(a, dict) and isinstance(b, dict) and len(a.get("runs", [])) > 1 and len(b.get("runs", [])) > 1 and len(a["runs"]) < MANY
    return spread and a["low"] <= b["high"] and b["low"] <= a["high"]


def times(r):
    return f"{r:.1f}×" if r < 10 else f"{r:.0f}×"


def speed(a, b):
    if alike(a, b):
        return "about the same"
    r = middle(a) / middle(b)
    return f"**{times(r)} faster**" if r > 1 else f"{times(1 / r)} slower"


def amount(less, more="more"):
    def said(a, b):
        if alike(a, b):
            return "about the same"
        r = middle(b) / middle(a)
        return f"**{round((1 - r) * 100)}% {less}**" if r < 1 else f"{times(r)} {more}" if r >= 2 else f"{round((r - 1) * 100)}% {more}"
    return said


def pair(a, b, unit):
    """Both with the same unit and the same decimals."""
    x, y = middle(a), middle(b)
    if unit == "MB" and max(x, y) >= 1000:
        x, y, unit = x / 1000, y / 1000, "GB"
    places = 0 if max(x, y) >= (100 if unit == "s" else 50) else 1
    return [f"{v:,.{places}f} {unit}".strip() for v in (x, y)]


def most(a, b):
    """For one odd round out of several: how the rest compare, and how many they are."""
    clear = sum(v > b["high"] for v in a["runs"])
    return f"**{times(middle(a) / middle(b))} faster** in {clear} of {len(a['runs'])} rounds"


def table(rows, first=""):
    return [f"| {first} | Rust | Blood | Blood is |", "|---|--:|--:|--:|", *(f"| {name} | {' | '.join(pair(a, b, unit))} | {how(a, b)} |" for name, a, b, unit, how in rows), ""]


def day(when):
    at = time.strptime(when, "%Y-%m-%d %H:%M")
    return f"{at.tm_mday} {time.strftime('%B %Y', at)}"


def spread(v, unit):
    if not isinstance(v, dict) or len(v.get("runs", [])) < 2:
        return f"{middle(v):g} {unit}".strip()
    return f"{v['median']:g} {unit} ({v['low']:g} to {v['high']:g})".replace("  ", " ")


def write(r, suites, highlights):
    live, built, size, code = (r[k]["apps"] for k in ("live", "build", "size", "code"))
    R, B = live["rust"], live["blood"]
    mb = lambda k: tuple(size[a][k] / 1e6 for a in ("rust", "blood"))
    start = lambda k: (R["start"][k], B["start"][k])
    act = lambda what, k: tuple(x["frames"][what]["sittings"][k] for x in (R, B))
    mem = lambda when, k: (R["memory"][when][k], B["memory"][when][k])
    make = lambda what, k: (built["rust"][what][k], built["blood"][what][k])
    starts = r["live"]["rounds"]["starts"]
    less, smaller = amount("less"), amount("smaller", "bigger")

    release = ("Release build from scratch", *make("release, from nothing", "wall"), "s", speed)
    again = ("Release build after changing one line", *make("release, one line changed", "wall"), "s", speed)
    download = ("Download", *mb("package"), "MB", smaller)
    held = ("App memory after starting", *mem("after start", "pss"), "MB", less)
    diff = ("Opening a big diff, fully coloured", R["open"]["whole"], B["open"]["whole"], "ms", speed)
    actions = {
        "Switching to another review": "switching requests",
        "Switching tabs in a review": "switching tabs",
        "Typing a comment": "typing a comment",
        "Typing in the filter": "typing in the filter",
        "Scrolling a big diff": "scrolling a big diff",
    }
    warm = ("Starting, opened recently", *start("warm queue"), "ms", speed)
    cold = ("Starting, nothing cached", *start("cold queue"), "ms", speed)
    did = {name: (name, *act(k, "median"), "ms", speed) for name, k in actions.items()}
    reel = [release, again, download, held, diff, did["Switching to another review"], did["Typing a comment"], did["Scrolling a big diff"], warm, cold]
    if highlights:
        return "\n".join(table(reel)).rstrip() + "\n"

    out = [
        "# Mrow in Rust and in Blood", "",
        "Mrow is written in Rust and drawn with [Rune](https://github.com/anomalyco/rune). To see how the two languages",
        "compare on a real app, it was rebuilt with nearly every feature in [Blood](https://github.com/anomalyco/blood) 0.0.21,",
        "a pre-alpha of a new language. Then both were measured on the same Linux computer.", "",
        "**In short:** the Blood version builds faster, is smaller, uses less memory, and answers most key presses sooner.",
        "The Rust version starts a little sooner, uses less graphics memory, and is quieter when idle. Both keep up with the",
        "screen when scrolling.", "",
        "This compares two whole sets of tools, not only two languages. Rune is written in Rust, so the Blood version draws",
        "with Blood's own interface library instead.", "",
        "The version to install is the Rust one. The Blood version is an experiment you can keep beside it: here are its",
        "[builds](https://mrow.wania.app/download#experimental) and its [source](../apps/blood).", "",
        "## At a glance", "", *table(reel),
        "*Faster* and *slower* compare times, so 2× faster takes half as long. *Smaller* and *less* compare amounts, so 60%",
        "smaller is 40% of the size. Bold is where Blood comes out ahead. *About the same* means less than 5% apart, or that",
        *([f"repeated runs of the two overlapped. Starts were timed {starts} times each, enough to compare their middle figures even",
           "where the runs overlap.", ""] if starts >= MANY else ["repeated runs of the two overlapped.", ""]),
        "## Building", "", *table([
            release, again,
            ("Development build from scratch", *make("dev, from nothing", "wall"), "s", speed),
            ("Development build after changing one line", *make("dev, one line changed", "wall"), "s", speed),
            ("Processor time, release from scratch", *make("release, from nothing", "cpu"), "s", less),
            ("Peak memory, release from scratch", *make("release, from nothing", "memory_mb"), "MB", less),
            ("Peak memory, development after one line", *make("dev, one line changed", "memory_mb"), "MB", less),
            ("Build files on disk, development", *make("dev, from nothing", "cache_mb"), "MB", smaller),
        ]),
        "A build from scratch includes the graphics library: wgpu for Rust, and for Blood",
        "[bgpu](https://github.com/Joseluk/bgpu), which is wgpu rewritten in Blood.", "",
        "## Size", "", *table([download, ("Installed", *mb("installed"), "MB", smaller), ("Compiled code in the app", *(size[a]["in_it"]["code"] / 1e6 for a in ("rust", "blood")), "MB", smaller)]),
        "Blood uses the system's text libraries (HarfBuzz, FreeType and Fontconfig), where Rust has its own built in. That's",
        "part of why it's smaller.", "",
        "## Speed", "",
        "The time from pressing a key or turning the wheel until the app hands over the next picture.", "",
        *table([("Opening a big diff, first picture", R["open"]["first"], B["open"]["first"], "ms", most), diff, *did.values()], "Typical"),
        *table([(name, *act(k, "p95"), "ms", speed) for name, k in [*actions.items(), ("An Ask answer arriving, between pictures", "an answer streaming in")]], "Slowest 5%"),
        "A screen that refreshes 60 times a second shows a new picture every 16.7 ms. Below that, a faster time saves one",
        "picture at most, so you'd notice most of these differences only slightly. Neither app fell behind in any round.", "",
        "## Starting", "", "The time until your reviews are on screen.", "", *table([
            warm, cold,
            ("Processor time, opened recently", *start("warm cpu"), "ms", less),
            ("Processor time, nothing cached", *start("cold cpu"), "ms", less),
        ]),
        "Rust spreads this work over several processor cores at once. Blood does much less work in total, but nearly all of it",
        "on one core, so it still finishes a little later.", "",
        "## Memory", "", *table([
            held,
            ("App memory after a big diff", *mem("after a big diff", "pss"), "MB", less),
            ("App memory 10 minutes later", *mem("after 10 more minutes", "pss"), "MB", less),
            ("Graphics memory after starting", *mem("after start", "gpu"), "MB", less),
            ("Graphics memory after a big diff", *mem("after a big diff", "gpu"), "MB", less),
        ]),
        "## Left alone", "", *table([
            ("Wakeups a second, in front", R["idle"]["focused"]["wakeups"], B["idle"]["focused"]["wakeups"], "", less),
            ("Wakeups a second, hidden", R["idle"]["hidden"]["wakeups"], B["idle"]["hidden"]["wakeups"], "", less),
        ]),
        "Both draw nothing and use next to no processor time when idle. Blood's extra wakeups come from its own background",
        "threads.", "",
    ]
    rust, blood = suites["rust"], suites["blood"]
    clock = lambda s: f"{int(s) // 60} min {round(s) % 60} s"
    out += [
        "## Code and tests", "", "| | Rust | Blood |", "|---|--:|--:|",
        f"| Lines written for Mrow, without tests or generated code | {code['rust']['own']['Rust']:,} | {code['blood']['own']['Blood']:,} |",
        f"| Tests | {rust['tests']:,} | {blood['tests']:,} |",
        f"| Running them, once built | {clock(rust['seconds'])} | {clock(blood['seconds'])} |", "",
        "- **Lines:** Rune comes with diagrams, spelling and many controls that had to be written for the Blood version.",
        "- **Tests:** only Mrow's own. Those of Rune and of Blood's libraries aren't counted.", "",
        "## What isn't the same", "",
        "- **Only in Rust:** extending a selection on the page with Shift and the arrows.",
        "- **Not tried for real in Blood:** a live GitLab, live coding agents, and a real merge.", "",
        "The Blood version's [README](../apps/blood/README.md#different-from-rust) lists the smaller differences.", "",
        "## How it was measured", "",
        f"- **Computer:** {r['machine']['cpu'].split(' w/')[0].replace('AMD RYZEN AI MAX+', 'AMD Ryzen AI Max+')}, {r['machine']['threads']} threads, {r['machine']['memory_gb']} GB of memory, Linux {r['machine']['kernel'].split('-')[0]}, on {day(r['live']['when'])}.",
        f"- **Versions:** Mrow at `{r['commits']['rust'][:8]}`, built with Rust 1.100.1, and the Blood version at the same point, built with Blood 0.0.21.",
        "- **Data:** a made-up queue of twelve pull requests, one of them with 40 files and about 4,000 changed lines.",
        f"- **Rounds:** {r['live']['rounds']['sittings']} of ordinary use and {r['live']['rounds']['starts']} starts of each kind for each app, taking turns. Every figure is the middle",
        "  one. Builds from scratch were timed once, and builds after a change five times.",
        "- **Stopwatch:** what each app sent to the display server, so neither app timed itself.",
        "- **How steady it is:** the computer wasn't perfectly quiet during the rounds of ordinary use. Another run a few hours",
        "  earlier, of a slightly older version, gave typical times within a tenth of these.",
        "- **Before this:** the first version of this page measured Blood 0.0.19, with an older diff viewer in both apps. Blood",
        "  took twice as long to start then.", "",
        "On another computer the times will differ. How the two compare is the useful part.", "",
        "## Every round", "", "The middle figure, with the lowest and highest in brackets.", "", "| | Rust | Blood |", "|---|--:|--:|",
    ]
    more = [("Starting, opened recently: first picture", *start("warm first"), "ms"), ("Starting, opened recently: reviews on screen", *start("warm queue"), "ms"),
            ("Starting, nothing cached: first picture", *start("cold first"), "ms"), ("Starting, nothing cached: reviews on screen", *start("cold queue"), "ms"),
            ("Opening a big diff: first picture", R["open"]["first"], B["open"]["first"], "ms"), ("Opening a big diff: fully coloured", R["open"]["whole"], B["open"]["whole"], "ms")]
    for name, k in [*actions.items(), ("A fast wheel through a big diff", "a fast wheel through it"), ("Scrolling forty threads", "scrolling forty threads"), ("An Ask answer arriving", "an answer streaming in")]:
        more += [(f"{name}: typical", *act(k, "median"), "ms"), (f"{name}: slowest 5%", *act(k, "p95"), "ms"), (f"{name}: processor time per step", R["frames"][k]["cpu_ms"], B["frames"][k]["cpu_ms"], "ms")]
    for when in R["memory"]:
        at = when.replace("after start", "after starting")
        more += [(f"App memory {at}", *mem(when, "pss"), "MB"), (f"Graphics memory {at}", *mem(when, "gpu"), "MB")]
    out += [f"| {name} | {spread(a, unit)} | {spread(b, unit)} |" for name, a, b, unit in more]
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    where = Path(next((a for a in sys.argv[1:] if not a.startswith("--")), Path.home() / ".cache/mrow-blood-parity/compare"))
    print(write(*(json.loads((where / f).read_text()) for f in ("results.json", "suites.json")), "--highlights" in sys.argv), end="")
