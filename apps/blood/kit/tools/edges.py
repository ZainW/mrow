#!/usr/bin/env python3
"""Where Rune puts the ink of a line of text, pixel row by pixel row, as a table for a test.

    edges.py spec <scale> <spec.json>      seven lines in Mrow's text styles, for `rune-sheet`
    edges.py table <rune.json> <rune.png> [<rune.json> <rune.png>]... <out.blood>
                                           what Rune drew of them, as `kit/edges_table.blood`
    edges.py compare <rune.json> <rune.png> <blood.png>
                                           the kit's picture of the same sheet (from
                                           `kit.sheet.main`) held to the same measure

A line's *ink* in one row of pixels is how much darker than the page that row is, summed across the
line (green, 0 to 255 a pixel). Moving a line sideways hardly changes it; moving it up or down a
pixel, hinting it otherwise or drawing it bolder does. `kit/edges_tests.blood` draws the same
lines on a live host and holds each to `edges_table.blood`. Needs ImageMagick (`magick`).
"""
import json, math, subprocess, sys

REVIEW = "Maya Lindqvist requested your review 3 hours ago"
TITLE = "Stream ledger exports in batches"
CODE = "fn export(rows: &[Row]) -> Result<usize> { batch(rows, 500) }"

LINES = [
    ("ui-13", "ui", 13, 400, 0.0, REVIEW),
    ("ui-12-semibold", "ui", 12, 600, 0.0, REVIEW),
    ("ui-11", "ui", 11, 400, 0.0, REVIEW),
    ("ui-16-medium", "ui", 16, 500, 0.0, TITLE),
    ("mono-12", "mono", 12, 400, 0.0, CODE),
    ("serif-16", "serif", 16, 400, 0.0, TITLE),
    ("serif-27-title", "serif", 27, 600, -0.2, TITLE),
]
FAMILY = {"ui": 0, "mono": 1, "serif": 2}
STRINGS = [REVIEW, TITLE, CODE]
LEFT = 20.0
SIDE = 3

def spec(scale, path):
    rows = []
    for (name, family, size, weight, tracking, text) in LINES:
        row = {"id": name, "text": text, "size": size, "weight": weight}
        if family != "ui": row["family"] = family
        if tracking != 0.0: row["tracking"] = tracking
        rows.append(row)
    json.dump({"width": 900, "scale": scale, "rows": rows}, open(path, "w"), indent=1)

def green(png):
    w, h = map(int, subprocess.run(["magick", "identify", "-format", "%w %h", png], capture_output=True, text=True, check=True).stdout.split())
    raw = subprocess.run(["magick", png, "-depth", "8", "rgb:-"], capture_output=True, check=True).stdout
    assert len(raw) == w * h * 3, png
    return w, h, raw[1::3]

def box(row, scale):
    """A line's rows of pixels: the first, and how many."""
    return int(math.floor(row["y"] * scale)), int(math.floor(row["h"] * scale))

def ink(png, rows, scale):
    """For each line of `rows`, the ink in each of its rows of pixels."""
    w, h, g = green(png)
    page = g[0]
    out = []
    for row in rows:
        top, count = box(row, scale)
        x0 = max(int(LEFT * scale) - SIDE, 0)
        x1 = min(int(math.ceil((LEFT + row["w"]) * scale)) + SIDE, w)
        out.append([sum(max(page - g[y * w + x], 0) for x in range(x0, x1)) for y in range(top, top + count)])
    return out

def table(pairs, path):
    lines = []
    inks = []
    for (rune_json, rune_png) in pairs:
        rune = json.load(open(rune_json))
        scale = rune.get("scale", 2.0)
        drawn = {r["id"]: r for r in rune["rows"]}
        rows = [drawn[name] for (name, *_rest) in LINES]
        for (line, row, got) in zip(LINES, rows, ink(rune_png, rows, scale)):
            (name, family, size, weight, tracking, text) = line
            top, count = box(row, scale)
            lines.append(f"    EdgeLine {{ scale: {int(scale)}u8, family: {FAMILY[family]}u8, size: {float(size)}, weight: {float(weight)}, track: {float(tracking)}, text: {STRINGS.index(text)}u8, top: {top}u32, start: {len(inks)}u32, count: {count}u32, width: {row['w']:.3f} }}")
            inks.extend(got)
    out = []
    out.append("/// Where Rune puts the ink of seven lines of text in Mrow's styles, at twice the scale and at")
    out.append("/// once: for each line, how much darker than the page each of its rows of pixels is, summed")
    out.append("/// across it (green, 0 to 255 a pixel). Written by `kit/tools/edges.py table` from what")
    out.append("/// `rune-sheet` drew with the Rust app's own Rune: don't edit it by hand.")
    out.append("namespace kit.tests")
    out.append("")
    out.append(f"const EDGE_STRINGS: [str; {len(STRINGS)}] = [")
    for s in STRINGS: out.append("    " + json.dumps(s, ensure_ascii=False))
    out.append("]")
    out.append("")
    out.append("/// A line: its style (`family` is 0 for Inter, 1 for Geist Mono, 2 for Charis), the row of")
    out.append("/// pixels its box starts at on a sheet stacked from (20, 20) six points apart, and where its")
    out.append("/// `count` rows of ink are in `EDGE_INK`.")
    out.append("struct EdgeLine {")
    for field in ("scale: u8", "family: u8", "size: f32", "weight: f32", "track: f32", "text: u8", "top: u32", "start: u32", "count: u32", "width: f32"):
        out.append("    " + field)
    out.append("}")
    out.append("")
    out.append(f"const EDGE_LINES: [EdgeLine; {len(lines)}] = [")
    out.extend(lines)
    out.append("]")
    out.append("")
    out.append(f"const EDGE_INK: [u32; {len(inks)}] = [")
    for i in range(0, len(inks), 16):
        out.append("    " + ", ".join(f"{v}u32" for v in inks[i:i + 16]))
    out.append("]")
    open(path, "w").write("\n".join(out) + "\n")

def compare(rune_json, rune_png, blood_png):
    rune = json.load(open(rune_json))
    scale = rune.get("scale", 2.0)
    drawn = {r["id"]: r for r in rune["rows"]}
    rows = [drawn[name] for (name, *_rest) in LINES if name in drawn]
    a, b = ink(rune_png, rows, scale), ink(blood_png, rows, scale)
    print(f"{'line':18} {'ink':>9} {'off':>7}")
    for (row, x, y) in zip(rows, a, b):
        total = max(sum(x), 1)
        print(f"{row['id']:18} {total:9d} {100.0 * sum(abs(p - q) for p, q in zip(x, y)) / total:6.2f}%")

def main(a):
    if len(a) == 3 and a[0] == "spec": spec(float(a[1]), a[2])
    elif len(a) >= 4 and a[0] == "table" and len(a) % 2 == 0: table(list(zip(a[1:-1:2], a[2:-1:2])), a[-1])
    elif len(a) == 4 and a[0] == "compare": compare(a[1], a[2], a[3])
    else:
        print(__doc__, file=sys.stderr)
        return 2
    return 0

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
