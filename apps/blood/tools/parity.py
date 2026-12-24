#!/usr/bin/env python3
"""Compare Blood captures to Rune. Run with python3 -I tools/parity.py changes."""

import argparse
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from contextlib import nullcontext
import json
from math import ceil, dist
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Semaphore

sys.path.insert(0, str(Path(__file__).resolve().parent))
import hidden  # noqa: E402


CACHE = Path.home() / ".cache/mrow-blood-parity"
BINARY = Path(__file__).resolve().parents[1] / "bin/mrow"
MAGICK = shutil.which("magick") or shutil.which("convert")
ROOT = BINARY.parents[1]
FIXTURE = ROOT / "app/bench/fixture"
SCRATCH = CACHE / "scratch/shell"
SCORES = CACHE / "scores"
WINDOW = "review:gitlab:fieldnotes/ledger!214"
CAPTURES = ROOT / "tools/captures"
SCRIPTED = {"field-selection": ("to-review", 2.0)}
LARGE = Semaphore(1)


def capture_env():
    env = hidden.env(LP_NUM_THREADS="1", RAYON_NUM_THREADS="1", OMP_NUM_THREADS="1",
                     MAGICK_THREAD_LIMIT="1", MROW_BENCH_DIR=str(FIXTURE))
    for key in ("MROW_SCENE_THEME", "MROW_SCENE_KEYS", "MROW_SCENE_REDUCED_MOTION", "MROW_BENCH_MARKS", "MROW_BENCH_TURNS",
                "MROW_ONLINE_IMAGES", "RUNE_FRAME_LOG", "WAYLAND_DISPLAY", "DISPLAY", "WAYLAND_SOCKET"):
        env.pop(key, None)
    return env


def played(scene):
    """The scene a capture starts from, and what is played into it: nothing, for a scene."""
    if scene not in SCRIPTED:
        return scene, []
    base, at = SCRIPTED[scene]
    return base, ["--script", CAPTURES / f"{scene}.json", "--at", str(at)]


def reference(args, theme, scene, narrow):
    """Keep alternate sizes, the two recording scenes and the scripted captures separate from the
    shared references."""
    window = ["--window", WINDOW] if scene.startswith("window-review") else []
    base, play = played(scene)
    if not window and not narrow and not play and scene not in {"bench", "ask-bench"}:
        return args.ref / theme, []
    size = "1040x780" if window else "760x820" if narrow else "1240x820"
    root = SCRATCH / "reference" / size / theme
    root.mkdir(parents=True, exist_ok=True)
    png, tree = root / f"{scene}.png", root / f"{scene}.json"
    rust = CACHE / "perf/mrow"
    sources = [rust, *FIXTURE.glob("*.json")] if scene == "bench" else [rust, play[1]] if play else [rust]
    if not png.exists() or not tree.exists() or min(png.stat().st_mtime, tree.stat().st_mtime) < max(
            p.stat().st_mtime for p in sources):
        with TemporaryDirectory(dir=root) as tmp:
            dest = Path(tmp)
            cmd = [rust, "--scene", base, "--theme", theme, "--size", size, *window, *play,
                   "--tree", dest / tree.name, "--snap", dest / png.name]
            env = dict(capture_env(), HOME=tmp, XDG_CONFIG_HOME=tmp, XDG_DATA_HOME=tmp, XDG_CACHE_HOME=tmp)
            subprocess.run(cmd, capture_output=True, check=True, timeout=120, env=env)
            (dest / png.name).replace(png)
            (dest / tree.name).replace(tree)
    return root, window


def counts(ref, got):
    a, b = Counter(ref), Counter(got)
    total = a.total() + b.total()
    return dict(missing=sorted((a - b).elements()), extra=sorted((b - a).elements()),
                similarity=2 * (a & b).total() / total if total else 1)


def shown(nodes, viewport):
    """The nodes with some part on screen. Rune keeps the tabs that aren't open in its tree at no
    size, and both toolkits build rows past the end of what a list shows."""
    seen, out = {"": (0, 0, *viewport)}, []
    for n in nodes:
        x, y, w, h = n["rect"]
        a, b, c, d = seen.get(n["path"].rpartition("/")[0], seen[""])
        box = max(x, a), max(y, b), min(x + w, c), min(y + h, d)
        big = w >= 200 and h >= 100
        seen[n["path"]] = box if big else (a, b, c, d)
        if w > 0 and h > 0 and box[0] < box[2] and box[1] < box[3]:
            out.append(n)
    return out


def whole(ref, got):
    """Compare a diagram as one figure. Its individual strokes and labels are in the pixel comparison."""
    names = {n["label"] for n in ref if n["role"] == "figure" and n.get("label")}

    def trimmed(nodes):
        figures = {n["path"] for n in nodes if n["role"] in {"figure", "group"} and n.get("label") in names}
        frames = tuple(f.rpartition("/")[0] + "/" for f in figures)
        return [n for n in nodes if n["path"] in figures or n["role"] == "button" or not n["path"].startswith(frames)]
    return (trimmed(ref), trimmed(got)) if names else (ref, got)


def inside(nodes, part):
    """The nodes centred in `part` (x, y, w, h in points), those clipped away left out."""
    if not part:
        return nodes
    x, y, w, h = part
    out = []
    for n in nodes:
        a, b, c, d = n["rect"]
        if x <= a + c / 2 < x + w and y <= b + d / 2 < y + h:
            out.append(n)
    return out


def part_of(args, nodes):
    """The rect to score: --rect, or that of the reference element named by --within."""
    if args.rect:
        return args.rect
    if args.within:
        found = [n for n in nodes if n["path"].split("/")[-1] == args.within]
        if not found:
            raise ValueError(f"no element {args.within!r} in the reference")
        return found[0]["rect"]
    return None


# Rust adds direction markers, zero-width wrap points and narrow spaces around inline code.
# A list's bullet also has a node of its own.
UNSEEN = dict.fromkeys([*range(0x2066, 0x206A), 0x200B, 0x202F, ord("•")])


def said(node, key="text"):
    return (node.get(key) or "").translate(UNSEEN)


def words(nodes):
    return (word for n in nodes for word in said(n).split())


def roles(nodes):
    nodes = list(nodes)
    for n in nodes:
        label = said(n, "label")
        if not label and n["role"] in {"group", "none", "list", "listitem"}:
            continue
        if n["role"] == "group":
            # Keycaps can repeat their text in a label on the surrounding group.
            prefix = n["path"] + "/"
            if label.split() == list(words(c for c in nodes if c["path"].startswith(prefix))):
                continue
        yield n["role"], label


def semantics(root, part):
    stack = [root]
    while stack:
        node = stack.pop()
        stack.extend(reversed(node.get("children", ())))
        if part and not inside([{"rect": node["bounds"]}], part):
            continue
        role, name = node["role"], node.get("name", "")
        if name or role != "group" or node.get("states"):
            yield role, name, tuple(sorted(node.get("states", ())))


def tipped(ref, got):
    """The reference with each unnamed group called what its tip says, where the capture has a group
    called that. Rune gives a screen reader an element's tip as its name when it has no other, and its
    list of elements doesn't say so: a person's picture, a pipeline's dot."""
    names = Counter(said(n, "label") for n in got if n["role"] == "group" and n.get("label"))
    out = []
    for n in ref:
        tip = said(n, "help")
        if n["role"] in {"group", "icon"} and not n.get("label") and not n.get("text") and names[tip] > 0:
            names[tip] -= 1
            n = dict(n, role="group", label=tip)
        out.append(n)
    return out


def pieces(nodes):
    by_key = defaultdict(list)
    for n in nodes:
        role, label, text = n["role"], said(n, "label"), said(n)
        if text or label or n.get("focusable") or role in {"button", "checkbox", "switch", "textbox", "tab", "radio", "link"}:
            by_key[role, label, text].append(n)
    return by_key


CELL = 4
# Each toolkit smooths its glyphs in its own way, by up to about 50 levels. Past 64, words in the same
# place are 0.7% off at the ninth decile, and words half a point away 5% at the first.
VISIBLE = 64


def differences(ref, got, threshold=VISIBLE):
    """How much of each CELL × CELL block of pixels differs, 0..255, and how many blocks to a row."""
    if not MAGICK:
        return None
    out = subprocess.check_output(
        [MAGICK, ref, got, "-alpha", "off", "-compose", "difference", "-composite", "-channel", "RGB", "-separate",
         "+channel", "-evaluate-sequence", "max", "-threshold", f"{threshold * 100 / 255}%",
         "-scale", f"{100 / CELL}%", "-depth", "8", "pgm:-"],
        env=dict(os.environ, MAGICK_THREAD_LIMIT="1"))
    _, size, _, cells = out.split(b"\n", 3)
    return cells, int(size.split()[0])


def looks_same(diff, rect, scale):
    """Whether what's drawn in `rect` (in points) is the same in both pictures: at most 3% of it is visibly off."""
    cells, wide = diff
    x, y, w, h = (v * scale / CELL for v in rect)
    rows = [cells[r * wide + int(x):r * wide + ceil(x + w)] for r in range(int(y), min(ceil(y + h), len(cells) // wide))]
    count = sum(map(len, rows))
    return count > 0 and sum(map(sum, rows)) <= .03 * 255 * count


def geometry(ref, got, diff=None, scale=1):
    """Pairs what both have and how far apart the rects are. Words have no edges of their own: one
    toolkit fits the box to them, the other fills the row or adds to the line. So where the
    pictures agree on what's in the smaller box, words are where they should be. A control is
    held to its rect, which is what a press lands on."""
    a, b = pieces(ref), pieces(got)
    matches = []
    for key in a.keys() & b.keys():
        def order(n):
            x, y, w, h = n["rect"]
            return y, x, w, h, n["path"]
        pairs = zip(sorted(a[key], key=order), sorted(b[key], key=order))
        if len(a[key]) != len(b[key]):
            near = sorted(((dist(m["rect"], n["rect"]), i, j) for i, m in enumerate(a[key]) for j, n in enumerate(b[key])))
            used, pairs = (set(), set()), []
            for _, i, j in near:
                if i not in used[0] and j not in used[1]:
                    used[0].add(i), used[1].add(j)
                    pairs.append((a[key][i], b[key][j]))
        for left, right in pairs:
            apart = dist(left["rect"], right["rect"])
            small = min(left["rect"], right["rect"], key=lambda r: r[2] * r[3])
            if apart and diff and key[0] in {"text", "group", "img", "heading", "textbox"} and looks_same(diff, small, scale):
                apart = 0
            matches.append(dict(key=key, ref=left["path"], got=right["path"],
                                rect=left["rect"], actual=right["rect"], distance=apart))
    matches.sort(key=lambda m: (-m["distance"], m["ref"], m["got"]))
    ds = [m["distance"] for m in reversed(matches)]
    return dict(matched=len(ds), median=median(ds) if ds else None,
                p95=ds[ceil(.95 * len(ds)) - 1] if ds else None, worst=matches[:10])


def pixels(ref, got, path, threshold, part=None, scale=1):
    """Mean absolute channel difference (0..255); fraction with any RGB channel > threshold."""
    if not MAGICK:
        return None
    def convert(*args):
        return subprocess.check_output([MAGICK, *args], stderr=subprocess.PIPE,
                                       env=dict(os.environ, MAGICK_THREAD_LIMIT="1"))
    dims = convert("-ping", ref, got, "-format", "%wx%h\n", "info:").splitlines()
    if len(dims) != 2 or dims[0] != dims[1]:
        raise ValueError(f"image dimensions differ: {dims}")
    if part:
        x, y, w, h = (round(v * scale) for v in part)
        ref, got = (["(", p, "-crop", f"{w}x{h}+{x}+{y}", "+repage", ")"] for p in (ref, got))
    else:
        ref, got = [ref], [got]
    save = ["-write", "mpr:diff"] if path else []
    output = ["-write", "info:", "+delete", *ref, *got, "mpr:diff", "+append", path] if path else ["info:"]
    stats = convert(*ref, *got, "-alpha", "off", "-compose", "difference", "-composite",
                    *save, "-precision", "16", "-format", "%[fx:mean*255]\n",
                    "-write", "info:", "-channel", "RGB", "-separate", "+channel",
                    "-evaluate-sequence", "max", "-threshold", f"{threshold * 100 / 255}%",
                    "-format", "%[fx:mean]\n", *output)
    mean, share = map(float, stats.split())
    return dict(mean=mean, off=share, threshold=threshold)


def compare(args, scene, theme, narrow=False):
    with LARGE if scene.startswith("pipeline") else nullcontext():
        return capture(args, scene, theme, narrow)


def capture(args, scene, theme, narrow):
    row = dict(theme=theme, scene=scene + ("@760" if narrow else ""))
    out = args.out / theme / ("narrow" if narrow else "")
    out.mkdir(parents=True, exist_ok=True)
    tree, png = out / f"{scene}.json", out / f"{scene}.png"
    triptych = out / f"{scene}.diff.png"
    try:
        for path in (tree, png, triptych):
            path.unlink(missing_ok=True)
        root, window = reference(args, theme, scene, narrow)
        ref = json.loads((root / tree.name).read_bytes())
        w, h = ref["viewport"]
        row["size"] = f"{w:g}x{h:g}"
        base, play = played(scene)
        cmd = [args.binary, "--scene", args.draw_as or base, "--theme", theme, "--size", f"{w:g}x{h:g}",
               "--scale", f"{ref['scale']:g}", "--tree", tree, "--snap", png, *window, *play]
        if scene == "composer-spellcheck":
            cmd.append("--settle")
        if ref.get("t") and not play:
            cmd.extend(["--at", str(ref["t"])])
        result = subprocess.run(cmd, capture_output=True, timeout=120, env=capture_env())
        if result.returncode == 3:
            return dict(row, status="unported", score=0)
        result.check_returncode()
        got = json.loads(tree.read_bytes())
        a, b = ref["elements"], got["elements"]
        part = part_of(args, a)
        a, b = whole(shown(a, ref["viewport"]), shown(b, ref["viewport"]))
        if part:
            row["part"] = part
            a, b = inside(a, part), inside(b, part)
        a = tipped(a, b)
        row["words"] = counts(words(a), words(b))
        row["roles"] = counts(roles(a), roles(b))
        # A modal can hide the page from a screen reader while leaving it visible.
        # Keep the reader comparison in the report, separate from the visible score.
        if ref.get("accessibility") and got.get("accessibility"):
            left, right = [list(semantics(doc["accessibility"], part)) for doc in (ref, got)]
            row["accessibility"] = {
                "roles": counts((n[:2] for n in left), (n[:2] for n in right)),
                "states": counts((n for n in left if n[2]), (n for n in right if n[2])),
            }
        rects = row["rects"] = geometry(a, b, differences(root / png.name, png), ref["scale"])
        rgb = row["pixels"] = pixels(root / png.name, png, None if args.all else triptych, args.threshold, part, ref["scale"])
        scores = [row[k]["similarity"] for k in ("words", "roles")]
        if rects["matched"]:
            scores.append(1 - min(1, rects["p95"] / 100))
        elif pieces(a) or pieces(b):
            scores.append(0)
        if rgb:
            scores.extend([1 - rgb["off"], 1 - rgb["mean"] / 255])
        return dict(row, status="ok", score=100 * min(scores))
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
        details = (getattr(exc, "stderr", None) or b"").decode(errors="replace")
        return dict(row, status="error", error=f"{exc} {details[-1000:]}", score=0)
    finally:
        if args.all:
            tree.unlink(missing_ok=True)
            png.unlink(missing_ok=True)


def report(row):
    prefix = f"{row['theme']:5} {row['scene']:32}"
    if row["status"] != "ok":
        print(prefix, row["status"], row.get("error", ""), flush=True)
        return
    def delta(k):
        return f"-{len(row[k]['missing'])}/+{len(row[k]['extra'])}"
    def number(n):
        return f"{n:.2f}" if n is not None else "-"
    r, p = row["rects"], row["pixels"]
    image = f"{p['mean']:7.3f} {p['off']:8.3%}" if p else "      -        -"
    print(f"{prefix} {delta('words'):>11} {delta('roles'):>11} "
          f"{r['matched']:6} {number(r['median']):>7} {number(r['p95']):>7} {image} {row['score']:6.2f}", flush=True)


def owner(scene):
    for branch, prefixes in (
        ("shell", ("window-", "tooltip", "bench", "reviewers", "edit-request", "mine-close", "mine-ready")),
        ("ask", ("ask", "hunk-ask")),
        ("highlights", ("first-run", "settings", "palette", "snooze-date", "all-accounts-palette")),
        ("diagrams", ("pipeline", "lightbox", "image-diff")),
        ("misc", ("inbox", "tabs", "hover", "toast", "whats-new", "insights", "update")),
        ("foundation", ("mine", "queue-", "reviewed", "done", "waiting", "snooz", "all-accounts",
                        "github", "footer-", "empty", "slowed-down", "no-sidebar")),
        ("diff", ("diff-", "big-diff", "huge-diff", "hunk-", "find-", "line-range")),
        ("github", ("review-outbox", "submit-review", "approve-", "thread-", "discussion",
                    "line-comment", "edit-comment", "delete-comment", "composer-")),
    ):
        if scene.startswith(prefixes):
            return branch
    return "lists"


def metrics(row):
    item = dict(status=row["status"], score=round(row["score"], 3))
    if row["status"] == "ok":
        for kind in ("words", "roles"):
            for side in ("missing", "extra"):
                item[f"{kind}_{side}"] = len(row[kind][side])
        item.update(pairs=row["rects"]["matched"], median=row["rects"]["median"], p95=row["rects"]["p95"])
        if row["pixels"]:
            item.update(mean=row["pixels"]["mean"], off=row["pixels"]["off"])
    return item


def regressions(old, new):
    if not old or old["status"] != "ok":
        return []
    if new["status"] != "ok":
        return [new["status"]]
    worse = []
    for key in ("words_missing", "words_extra", "roles_missing", "roles_extra", "p95", "mean", "off"):
        if old.get(key) is None or new.get(key) is None:
            continue
        if new[key] > old[key] + 1e-6:
            worse.append(f"{key} {old[key]:.4g}→{new[key]:.4g}")
    if old["pairs"] and not new["pairs"]:
        worse.append("lost all pairs")
    return worse


def scoreboard(rows, commit, rescored=None):
    SCORES.mkdir(parents=True, exist_ok=True)
    table = SCORES / f"{commit}.md"
    history_path = SCORES / "history.md"
    history = history_path.read_text() if history_path.exists() else (
        "# Scene parity\n\nRun `python3 -I tools/parity.py --all` from `apps/blood` after building `bin/mrow`. "
        "Tables and raw counts are in `~/.cache/mrow-blood-parity/scores/<commit>.{md,json}`. "
        "Each run covers both themes and includes the two additional narrow first-run views. "
        "Unported and failed captures score zero. Differences count only rendered captures.\n\n"
        "| Commit | Rendered / total | Errors | Mean score | Words −/+ | Roles −/+ | Regressions |\n"
        "|---|---:|---:|---:|---:|---:|---:|\n")
    lines = [line for line in history.splitlines() if not line.startswith(f"| `{commit}` |")]
    previous = {}
    baseline = "none"
    if rescored:
        previous = {f"{r['scene']}/{r['theme']}": metrics(r) for r in json.loads(rescored.read_bytes())}
        if previous.keys() != {f"{r['scene']}/{r['theme']}" for r in rows} or any(
                item["status"] == "error" for item in previous.values()):
            raise ValueError("The re-scored baseline must cover the same cases without errors")
        baseline = f"{rescored.parent.name} re-scored (mean {sum(r['score'] for r in previous.values()) / len(previous):.2f})"
        table.with_suffix(".baseline.json").write_text(json.dumps(previous) + "\n")
    else:
        for line in reversed(lines):
            if line.startswith("| `"):
                key = line.split("`")[1]
                path = SCORES / f"{key}.json"
                if key.isalnum() and path.exists():
                    previous = json.loads(path.read_bytes())
                    baseline = key
                    break
    rendered = sum(r["status"] == "ok" for r in rows)
    errors = sum(r["status"] == "error" for r in rows)
    average = sum(r["score"] for r in rows) / len(rows)
    results = {}
    changes = []
    body = [f"# Blood `{commit}` against Rust", "", f"Previous run: {baseline}. "
            "Geometry is in points. RGB is mean absolute channel error (0–255); off is the share of pixels "
            "with a channel more than 8 levels away. Owner is the branch for the scene’s main feature.", "",
            "| Scene | Theme | Size | Owner | Status | Score | Words −/+ | Roles −/+ | Pairs | Median | p95 | RGB | Off |",
            "|---|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for row in sorted(rows, key=lambda r: (r["score"], r["status"], r["scene"], r["theme"])):
        scene = row["scene"]
        key = f"{scene}/{row['theme']}"
        item = results[key] = metrics(row)
        worse = regressions(previous.get(key), item)
        if worse:
            changes.append(f"{key} (blood/{owner(scene)}): {', '.join(worse)}")
        def delta(kind):
            return f"{item[kind + '_missing']}/{item[kind + '_extra']}" if item["status"] == "ok" else "—"
        def fmt(field):
            if item.get(field) is None:
                return "—"
            return f"{item[field]:.2%}" if field == "off" else f"{item[field]:.2f}"
        cells = [scene, row["theme"], row.get("size", "—"), owner(scene), item["status"], fmt("score"),
                 delta("words"), delta("roles"), str(item.get("pairs", "—")), fmt("median"), fmt("p95"), fmt("mean"), fmt("off")]
        body.append("| " + " | ".join(cells) + " |")
    if changes:
        body.extend(["", "## Regressions", "", *[f"- {c}" for c in changes]])
        print("\n".join(changes))
    def total(kind):
        return "/".join(str(sum(m.get(f"{kind}_{side}", 0) for m in results.values())) for side in ("missing", "extra"))
    summary = (f"| `{commit}` | {rendered}/{len(rows)} | {errors} | {average:.2f} | "
               f"{total('words')} | {total('roles')} | {len(changes) if previous else '—'} |")
    table.write_text("\n".join(body) + "\n")
    table.with_suffix(".json").write_text(json.dumps(results) + "\n")
    history_path.write_text("\n".join([*lines, summary]) + "\n")
    print(table, summary, sep="\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        "Score (0–100) is the lowest of word and role/label multiset F1, "
        "100 minus p95 rect distance in points, pixel agreement, and normalized RGB similarity. "
        "Only what's on screen counts, and words that look the same are where they should be. "
        "Without ImageMagick only trees are scored. Unported scenes score 0."))
    parser.add_argument("scenes", nargs="*")
    parser.add_argument("--all", action="store_true", help="score all registered scenes, discarding captures")
    parser.add_argument("--binary", type=Path, default=BINARY)
    parser.add_argument("--baseline", type=Path, help="summary.json from scoring the previous binary with --all --out <commit>")
    parser.add_argument("--ref", type=Path, default=CACHE / "ref")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--theme", choices=["light", "dark"])
    parser.add_argument("--jobs", type=int, default=8)
    parser.add_argument("--threshold", type=int, default=8)
    parser.add_argument("--fail-under", type=float, default=0, help="require this score for every capture")
    parser.add_argument("--draw-as", help="negative control: render another scene against the named reference")
    parser.add_argument("--rect", type=lambda s: [float(v) for v in s.split(",")], metavar="X,Y,W,H",
                        help="score only this part of the window, in points: a screen beside others not drawn yet")
    parser.add_argument("--within", metavar="KEY", help="score only the reference element whose path ends in KEY")
    args = parser.parse_args()
    if not 1 <= args.jobs <= 8 or not 0 <= args.threshold <= 255 or not 0 <= args.fail_under <= 100:
        parser.error("expected jobs 1..8, threshold 0..255 and fail-under 0..100")
    if args.rect and (args.within or len(args.rect) != 4 or min(args.rect[2:]) <= 0):
        parser.error("--rect takes X,Y,W,H and goes without --within")
    args.out = args.out or (SCRATCH / "scores" if args.all else CACHE / "out")
    if args.ref.resolve() == args.out.resolve():
        parser.error("reference and output directories must differ")
    themes = [args.theme] if args.theme else ["light", "dark"]
    scenes = sorted(set(args.scenes))
    if args.all:
        commit = subprocess.check_output(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, text=True).strip()
        os.nice(12)
        cpus = sorted(os.sched_getaffinity(0))
        os.sched_setaffinity(0, cpus[:max(1, min(4, len(cpus) // 4))])
        scenes = subprocess.check_output([args.binary, "--list-scenes"], text=True, timeout=30).splitlines()
        scenes += sorted(SCRIPTED)
        if len(set(scenes)) != len(scenes):
            parser.error("duplicate names in --list-scenes")
    if not scenes or any(not s or Path(s).name != s for s in scenes):
        parser.error("give scene names or --all with a populated reference directory")
    if not MAGICK:
        print("ImageMagick unavailable; skipping pixel scores and triptychs", file=sys.stderr)
    print(f"{'theme scene':38}       words       roles  pairs  median     p95    mean      off  score")
    args.out.mkdir(parents=True, exist_ok=True)
    summary = args.out / "summary.json"
    with (TemporaryDirectory(dir=args.out) if args.all else nullcontext()) as tmp, ThreadPoolExecutor(args.jobs) as pool:
        if tmp:
            args.out = Path(tmp)
        work = [pool.submit(compare, args, s, t, narrow) for s in scenes for t in themes
                for narrow in ([False, True] if args.all and s in {"first-run", "first-run-one"} else [False])]
        rows = []
        for task in work:
            rows.append(task.result())
            report(rows[-1])
    summary.write_text(json.dumps(rows, ensure_ascii=False, indent=2) + "\n")
    print(summary)
    if (args.all and not args.theme and not args.draw_as and args.threshold == 8 and MAGICK
            and args.binary.resolve() == BINARY.resolve() and args.ref == CACHE / "ref"
            and not getattr(args, "within", None) and not getattr(args, "rect", None)):
        scoreboard(rows, commit, args.baseline)
    return int(any(r["status"] == "error" or r["score"] < args.fail_under for r in rows))


if __name__ == "__main__":
    sys.exit(main())
