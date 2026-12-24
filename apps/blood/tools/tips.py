#!/usr/bin/env python3
"""Hover Rune's light captures with Blood's native fonts. Run: python3 -I tools/tips.py

Like the audit, try up to two occurrences of each tip. Also exercise actions
revealed on hover, even when their words already appeared on a visible control.
Missing tips fail. Report different words separately: a timestamp can change,
and a nested control can replace the one under the pointer.
"""

from collections import Counter
import fcntl
import json
from pathlib import Path
import re
import signal
import subprocess
import sys
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parent))
import hidden

ROOT = Path(__file__).resolve().parents[1]
CACHE = Path.home() / ".cache/mrow-blood-parity"
FIRST = ["to-review", "changes", "discussion", "mine", "ask", "ask-chat", "settings", "inbox"]


def visible(nodes, path, x, y):
    # Rune's virtual lists include rows past the clipped edge of the scroll area.
    while "/" in path:
        path = path.rsplit("/", 1)[0]
        node = nodes[path]
        if node["role"] in ("tabpanel", "listbox") or (node.get("key") or "").endswith("-scroll"):
            left, top, w, h = node["rect"]
            if not (left <= x < left + w and top <= y < top + h):
                return False
    return True


def samples(ref):
    counts = Counter()
    files = {p.stem: p for p in ref.glob("*.json")}
    for name in dict.fromkeys([n for n in FIRST if n in files] + sorted(files)):
        tree = json.loads(files[name].read_text())
        width, height = tree["viewport"]
        nodes = {n["path"]: n for n in tree["elements"]}
        points = []
        for node in tree["elements"]:
            words = node.get("help")
            # The row's actions (Unsnooze, Comment, Close Tab…) start transparent.
            if not words or node["inert"] or not node["layerOpacity"]:
                continue
            x, y, w, h = node["rect"]
            x += w / 2
            y += h / 2
            if w <= 0 or h <= 0 or not (0 <= x < width and 0 <= y < height):
                continue
            key = (words, bool(node["opacity"]))
            if counts[key] >= 2 or not visible(nodes, node["path"], x, y):
                continue
            counts[key] += 1
            # A divider has two help nodes in exactly the same place.
            focus = node["role"] == "separator"
            points.append(dict(x=x, y=y, says=words, focus=focus, reveal=not node["opacity"]))
        if points:
            yield dict(name=name, width=width, height=height, points=points)


def normalized(text):
    # Rune serializes some kit shortcuts as one chord, Blood as individual keycaps.
    text = re.sub(r"  ((?:Ctrl\+|Shift\+|Alt\+)*\w+)$",
                  lambda m: " " + m[1].replace("+", " ").replace("Return", "Enter"), text)
    return re.sub(r"\b\d\d:\d\d\b", "HH:MM", text)


def main():
    scratch = CACHE / "scratch/shell"
    scratch.mkdir(parents=True, exist_ok=True)
    scenes = list(samples(CACHE / "ref/light"))
    total = sum(len(s["points"]) for s in scenes)
    if not total:
        raise SystemExit("No reference tips found")
    # Blood loads every test definition in app, even for a single-file run.
    with (scratch / "tip-probe.lock").open("w") as lock, TemporaryDirectory(dir=scratch) as tmp:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit("Another tooltip probe is running")
        path = Path(tmp)
        (path / "scenes.json").write_text(json.dumps(scenes, ensure_ascii=False))
        test = ROOT / "app/tip_probe_tests.blood"
        source = Path(__file__).with_suffix(".blood.txt").read_text().replace("@DIR@", tmp)
        env = hidden.env(TMPDIR=tmp, XDG_CONFIG_HOME=tmp, BLOOD_NO_VERDICT_CACHE="1")
        with test.open("x") as generated:
            try:
                generated.write(source)
                generated.flush()
                result = subprocess.run(["tools/test.sh", test.relative_to(ROOT), "--timeout", "180",
                                         "--db", path / "tip-db"], cwd=ROOT, env=hidden.check(env))
            finally:
                test.unlink(missing_ok=True)
        if result.returncode:
            return result.returncode
        results = [line for i in range(4) for line in (path / f"out-{i}.tsv").read_text().splitlines()]
    if len(results) != total:
        raise SystemExit(f"Expected {total} results, got {len(results)}")
    missing = changed = formatting = exact = 0
    for line in results:
        _, _, want, got = line.split("\t")
        if not got:
            missing += 1
        elif want == got:
            exact += 1
            continue
        elif normalized(want) == normalized(got):
            formatting += 1
            continue
        else:
            changed += 1
        print(line)
    print(f"{total} points in {len(scenes)} scenes: {exact} exact, "
          f"{formatting} clock or key formatting, {missing} missing, {changed} different")
    return int(bool(missing))


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    sys.exit(main())
