"""The results as one page of Markdown."""

MB = 1e6


def ratio(rust, blood):
    if not rust or not blood:
        return ""
    r = blood / rust
    return f"{r:.2f}×" if r < 10 else f"{r:.0f}×"


def rows(title, head, body):
    if not body:
        return []
    return [f"### {title}", "", "| " + " | ".join(head) + " |", "|---" + "|---:" * (len(head) - 1) + "|", *("| " + " | ".join(str(c) for c in row) + " |" for row in body), ""]


def warning(part):
    m = part["machine"]
    return [f"Measured {part['when']}." + (f" **The machine was busy** ({'; '.join(m['why'])}): compare the two, don't quote either." if m["busy"] else " The machine was quiet."), ""]


def pair(got, *path):
    out = []
    for app in ("rust", "blood"):
        v = got["apps"][app]
        for k in path:
            v = (v or {}).get(k)
        out.append(v)
    return out


def said(v):
    """The middle round, and the lowest and highest when there was more than one."""
    if not v:
        return ""
    return f"{v['median']:g}" + (f" ({v['low']:g}–{v['high']:g})" if len(v["runs"]) > 1 else "")


def both(name, a, b):
    return [name, said(a), said(b), ratio(a and a["median"], b and b["median"])]


def write(r):
    out = ["# Mrow in Rust and in Blood", ""]
    if r.get("short"):
        out += ["**One short round, to see that everything runs. None of these figures mean anything.**", ""]
    if "machine" in r:
        m = r["machine"]
        out += [f"{m['cpu']}, {m['threads']} threads, {m['memory_gb']} GB, governor {m['governor']}, Linux {m['kernel']}.",
                f"Rust app: {r['commits']['rust']}. Blood app: {r['commits']['blood']}. The last column is Blood ÷ Rust: under 1 is less.", ""]
    head = ["", "Rust", "Blood", "B÷R"]
    if part := r.get("live"):
        out += ["## Using it", "", *warning(part), f"Sittings: {part['rounds']['sittings']}. Starts: {part['rounds']['starts']} cold and as many warm. Each figure is the middle round, with the lowest and highest in brackets. The apps take turns, and each goes first every other time.", ""]
        names = {"first": "first picture", "queue": "queue on screen", "cpu": "CPU used by then"}
        body = []
        for kind in ("cold", "warm"):
            for k, name in names.items():
                body.append(both(f"{kind}: {name}", *pair(part, "start", f"{kind} {k}")))
        out += rows("Start, ms", head, body)
        out += ["Cold is no settings, no cache and the app's own files dropped from memory; the system's libraries stay.", ""]
        names = {"first": "first picture", "whole": "the code as it stays, coloured", "cpu": "CPU used in the three seconds after"}
        out += rows("Opening the big diff, ms", head, [both(name, *pair(part, "open", k)) for k, name in names.items()])
        out += ["From the key for Changes on a review whose Overview was up for a second, so its diff may have been fetched.", ""]
        body = []
        for what in part["apps"]["rust"]["frames"]:
            a, b = pair(part, "frames", what)
            for name, v in (("Rust", a), ("Blood", b)):
                if not v or not v["steps"]:
                    body.append([what, name, "not there yet", *[""] * 8])
                    continue
                body.append([what, name, said(v["sittings"]["median"]), said(v["sittings"]["p95"]), v["worst"], said(v["cpu_ms"]), v["steps"], v["pictures"], v["late"], v["no_picture"]])
        out += rows("From a key or a turn of the wheel to the next picture, ms", ["", "", "median", "p95", "worst", "CPU a step", "steps", "pictures", "late", "no picture"], body)
        out += ["Late came after the next step had begun. For the answer streaming in, it's the time between pictures and the CPU for each. An app that glides draws more pictures for the same turn of the wheel, and pays for them.", ""]
        for app, name in (("rust", "Rust"), ("blood", "Blood")):
            for what, v in part["apps"][app]["frames"].items():
                for h in (v or {}).get("held", []):
                    out += [f"- {name}, {what}: nothing drawn {h['ms']} ms after step {h['step'] + 1} of sitting {h['sitting']}. Its window's thread was in `{h['threads'][0]}`; the others in {', '.join(sorted({f'`{t}`' for t in h['threads'][1:]}))}."]
        out.append("")
        body = []
        for what in part["apps"]["rust"]["memory"]:
            a, b = pair(part, "memory", what)
            for k, name in (("pss", "its share"), ("dirty", "written by it"), ("gpu", "held by the GPU")):
                if a and b:
                    body.append(both(f"{what}: {name}", a[k], b[k]))
        out += rows("Memory, MB", head, body)
        if drew := r.get("draw"):
            body = [[scene, *(v["median"] for v in pair(drew, scene)), ratio(*(v["median"] for v in pair(drew, scene)))] for scene in drew["apps"]["rust"]]
            out += rows("Most memory while drawing a scene off-screen, MB", head, body)
            out += ["RSS, which leaves out what the GPU holds. The Rust app's is its `perf` build: `release` only draws in a window.", ""]
        body = []
        for state in ("focused", "hidden"):
            for k, name in (("cpu_percent", "CPU, % of one core"), ("wakeups", "wakeups a second"), ("pictures", "pictures drawn")):
                a, b = pair(part, "idle", state)
                body.append(both(f"{state}: {name}", a[k], b[k]))
        out += rows("Left alone", head, body)
    if part := r.get("build"):
        out += ["## Building it", "", *warning(part)]
        body = []
        for what in part["apps"]["rust"]:
            a, b = pair(part, what)
            for k, name in (("wall", "wall, s"), ("cpu", "CPU, s"), ("memory_mb", "most memory at once, MB"), ("cache_mb", "caches on disk after, MB")):
                body.append([f"{what}: {name}", a[k], b[k], ratio(a[k], b[k])])
        out += rows("Building", head, body)
        out += ["Both without any cache shared between checkouts, and with dependencies already downloaded. wgpu is compiled along with the Rust app; Blood's is built once by tools/wgpu.sh, which isn't in these times.", ""]
    if part := r.get("size"):
        out += ["## What it makes", ""]
        size = lambda n: f"{n / MB:.1f}" if n else ""
        body = [[name, *(size(v) for v in pair(part, k)), ratio(*pair(part, k))] for k, name in (("binary", "binary as built"), ("stripped", "binary, stripped"), ("package", "package, stripped"), ("installed", "installed from that"), ("released", "package as the release script makes it"))]
        kinds = list(dict.fromkeys(k for app in ("rust", "blood") for k in part["apps"][app]["in_it"]))
        body += [[f"in the binary, stripped: {k}", *(size(v) for v in pair(part, "in_it", k)), ratio(*pair(part, "in_it", k))] for k in kinds]
        out += rows("Sizes, MB", head, body)
        for app, name in (("rust", "Rust"), ("blood", "Blood")):
            v = part["apps"][app]
            out += [f"- {name} installs " + ", ".join(f"`{f}` {n / MB:.1f}" for f, n in list(v["installed_files"].items())[:5]) + ".", f"  It links {', '.join(f'`{n}`' for n in v['needs'])}" + (
                "; in a window it also has " + ", ".join(f"`{f}` {n / MB:.1f}" for f, n in list(r["live"]["apps"][app].get("libraries", {}).items())[:8]) if r.get("live") else "") + "."]
        out.append("")
    if part := r.get("code"):
        out += ["## The code", "", "Lines that hold something other than a comment.", ""]
        kinds = sorted({k for app in ("rust", "blood") for k in part["apps"][app]["own"]})
        out += rows("Mrow's own", ["", "Rust app", "Blood app"], [[k, *(f"{v:,}" if v else "" for v in pair(part, "own", k))] for k in kinds])
        for app, name in (("rust", "Rust"), ("blood", "Blood")):
            v = part["apps"][app]
            body = [[what, k, f"{n:,}"] for what, by in v["lines"].items() for k, n in sorted((by or {}).items(), key=lambda x: -x[1])]
            out += rows(f"What the {name} app stands on", ["", "", "lines"], body)
            out += ["; ".join(f"{k}: {n}" for k, n in v["packages"].items()) + ".", ""]
        out += ["Whole packages are counted, with the parts for other systems, except in Blood's toolkit, where the Mac's and Windows' hosts are left out. System libraries are in neither.", ""]
    return "\n".join(out)
