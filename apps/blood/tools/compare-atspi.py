"""Compare two directories produced by walk-atspi.py, in client traversal order."""

from collections import Counter
from difflib import SequenceMatcher
import json
from pathlib import Path
import re
from statistics import median
import sys


def compare(left, right):
    def names(nodes):
        return [(n["role"], n["name"]) for n in nodes]

    order = SequenceMatcher(None, names(left), names(right), autojunk=False)
    diff = []
    counts = Counter()
    for op, a, b, c, d in order.get_opcodes():
        if op != "equal":
            counts["missing"] += b - a
            counts["extra"] += d - c
            diff.append(dict(rust=left[a:b], blood=right[c:d]))
            continue
        for x, y in zip(left[a:b], right[c:d]):
            changed = {k: [x[k], y[k]] for k in x if x[k] != y.get(k)}
            counts.update(changed.keys())
            counts["matched"] += 1
            if not (changed.keys() - {"path"}):
                counts["same_fields"] += 1
            if changed:
                diff.append(dict(role=x["role"], name=x["name"], path=x["path"], changed=changed))
    return counts, diff


def timings(directories):
    """Group the window thread's reader_turn measurements by what was sent."""
    samples = {}
    pattern = re.compile(r"access ns=(\d+) listening=(\w+) sent=(\w+) acted=(\w+)")
    for directory in directories:
        for log in directory.glob("*.log"):
            for ns, listening, sent, acted in pattern.findall(log.read_text()):
                if acted == "true":
                    kind = "action"
                elif sent == "true":
                    kind = "publish"
                elif listening == "true":
                    kind = "unchanged"
                elif log.with_suffix(".idle").exists():
                    kind = "disabled"
                else:
                    continue
                samples.setdefault((log.stem, kind), []).append(int(ns))
    print("scene kind samples median_us p95_us")
    for key, values in sorted(samples.items()):
        print(*key, len(values), median(values)/1000, sorted(values)[(95*len(values)-1)//100]/1000)


if __name__ == "__main__" and sys.argv[1:2] == ["--timing"]:
    timings(map(Path, sys.argv[2:]))
elif __name__ == "__main__":
    rust, blood, out = map(Path, sys.argv[1:])
    out.mkdir(exist_ok=True)
    fields = "matched missing extra path states description pos size level actions same_fields".split()
    print("scene rust blood", *fields)
    totals = Counter()
    compared = 0
    for f in sorted(rust.glob("*.json")):
        other = blood / f.name
        if not other.exists():
            print(f.stem, "missing scene")
            continue
        a, b = [json.loads(p.read_bytes()) for p in (f, other)]
        counts, diff = compare(a, b)
        counts.update(rust=len(a), blood=len(b))
        totals.update(counts)
        compared += 1
        print(f.stem, len(a), len(b), *(counts[k] for k in fields))
        (out / f.name).write_text(json.dumps(diff, ensure_ascii=False, indent=1))
    print(f"total({compared})", totals["rust"], totals["blood"], *(totals[k] for k in fields))
