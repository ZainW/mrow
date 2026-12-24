#!/usr/bin/env python3
"""Compares rows of text drawn by the kit with the same rows drawn by Rune.

    text_parity.py spec <spec.json> <spec.tsv>     the spec as `kit.sheet.main` reads it
    text_parity.py compare <rune.json> <rune.png> <blood.tsv> <blood.png> [--crops <dir>]

`rune.json` and `rune.png` come from `rune-sheet <spec.json> <png> <json>` (a small program over
the Rust app's own Rune; see kit/README.md, "Text against Rune"), `blood.tsv` and `blood.png` from
`kit.sheet.main`. For every row: how far the advance is off, how far the worst caret stop is
off, whether the box is the same height, and the mean difference of the row's pixels (0 to 255,
by ImageMagick's `compare`). A row whose family is "icon" is one of Mrow's icons, named by its
text, in a square of its size: for those the table says where the ink is in the square, each side
(left, top, right, bottom, in pixels), and how far the kit's is from Rune's. The pictures hold only the spec's own made-up text and are written
wherever the caller says, never into the repository.
"""
import json, subprocess, sys, os, re

def spec(src, out):
    rows = json.load(open(src))["rows"]
    with open(out, "w") as f:
        for r in rows:
            f.write("\t".join([
                r["id"], r.get("family", "ui"), str(r.get("size", 13)), str(r.get("weight", 400)),
                "1" if r.get("italic") else "0", str(r.get("tracking", 0)),
                "1" if r.get("tabular") else "0", str(r.get("wrap", 0)), r["text"].replace("\n", " "),
            ]) + "\n")

def mae(a, b, geom_a, geom_b, keep=None):
    """Mean absolute difference of two crops, in 0..255."""
    args = ["magick", "(", a, "-crop", geom_a, "+repage", ")", "(", b, "-crop", geom_b, "+repage", ")"]
    if keep:
        subprocess.run(args + ["-background", "white", "-append", keep], check=False, capture_output=True)
    got = subprocess.run(["magick", "compare", "-metric", "MAE"] + args[1:] + ["null:"], capture_output=True, text=True)
    m = re.search(r"\(([0-9.e+-]+)\)", got.stderr)
    return float(m.group(1)) * 255.0 if m else float("nan")

def ink(png, geom):
    """The box of what is drawn in a crop: left, top, right, bottom, in pixels of the crop."""
    got = subprocess.run(["magick", png, "-crop", geom, "+repage", "-fuzz", "12%", "-format", "%@", "info:"],
                         capture_output=True, text=True)
    m = re.match(r"(\d+)x(\d+)\+(\d+)\+(\d+)", got.stdout)
    if not m:
        return None
    w, h, x, y = map(int, m.groups())
    return (x, y, x + w, y + h)

def icons(rune, blood, rune_png, blood_png, scale, crops):
    print(f"{'icon':<18}{'Rune ink':>20}{'kit ink':>20}{'off':>16}{'pixels':>8}")
    worst = 0
    for r in rune:
        b = blood.get(r["id"])
        if not b:
            print(f"{r['id']:<18} missing")
            continue
        side = int(round(r["w"] * scale))
        ga = f"{side}x{side}+{int(round(r['x'] * scale))}+{int(round(r['y'] * scale))}"
        gb = f"{side}x{side}+{int(round(b['x'] * scale))}+{int(round(b['y'] * scale))}"
        ia, ib = ink(rune_png, ga), ink(blood_png, gb)
        keep = os.path.join(crops, r["id"] + ".png") if crops else None
        px = mae(rune_png, blood_png, ga, gb, keep)
        if not ia or not ib:
            print(f"{r['id']:<18} nothing drawn")
            worst = max(worst, side)
            continue
        off = tuple(q - p for p, q in zip(ia, ib))
        worst = max(worst, max(abs(o) for o in off))
        box = lambda t: "%d %d %d %d" % t
        print(f"{r['id']:<18}{box(ia):>20}{box(ib):>20}{'%+d %+d %+d %+d' % off:>16}{px:>8.2f}")
    print(f"worst icon edge: {worst} px")

def compare(rune_json, rune_png, blood_tsv, blood_png, crops):
    rune = json.load(open(rune_json))
    scale = rune.get("scale", 2.0)
    blood = {}
    for line in open(blood_tsv):
        f = line.rstrip("\n").split("\t")
        blood[f[0]] = dict(x=float(f[1]), y=float(f[2]), w=float(f[3]), h=float(f[4]), advance=float(f[5]),
                           carets={int(c.split(":")[0]): float(c.split(":")[1]) for c in f[6:]})
    drawn = [r for r in rune["rows"] if r.get("icon")]
    if drawn:
        icons(drawn, blood, rune_png, blood_png, scale, crops)
    rune["rows"] = [r for r in rune["rows"] if not r.get("icon")]
    if not rune["rows"]:
        return
    print(f"{'row':<18}{'advance':>10}{'off':>8}{'caret off':>10}{'height':>8}{'off':>7}{'pixels':>8}  faces")
    worst = dict(adv=0.0, caret=0.0, height=0.0, pixels=0.0)
    for r in rune["rows"]:
        b = blood.get(r["id"])
        if not b:
            print(f"{r['id']:<18} missing")
            continue
        adv = b["advance"] - r["advance"]
        caret = 0.0
        for at, x in r.get("carets", []):
            if at in b["carets"]:
                caret = max(caret, abs(b["carets"][at] - x), key=abs)
            elif b["carets"]:
                caret = float("inf")
        dh = b["h"] - r["h"]
        wpx = int(round(max(b["w"], r["w"]) * scale)) + 8
        hpx = int(round(min(b["h"], r["h"]) * scale))
        ga = f"{wpx}x{hpx}+{int(round(r['x'] * scale)) - 4}+{int(round(r['y'] * scale))}"
        gb = f"{wpx}x{hpx}+{int(round(b['x'] * scale)) - 4}+{int(round(b['y'] * scale))}"
        keep = os.path.join(crops, r["id"] + ".png") if crops else None
        px = mae(rune_png, blood_png, ga, gb, keep)
        faces = []
        for run in r.get("runs", []):
            if run["font"] not in faces:
                faces.append(run["font"])
        if r.get("lines", 1) == 1:
            worst["adv"] = max(worst["adv"], abs(adv))
            worst["caret"] = max(worst["caret"], caret)
        worst["height"] = max(worst["height"], abs(dh))
        worst["pixels"] = max(worst["pixels"], px)
        print(f"{r['id']:<18}{r['advance']:>10.3f}{adv:>+8.3f}{caret:>10.3f}{r['h']:>8.2f}{dh:>+7.2f}{px:>8.2f}  {', '.join(faces)}")
    print(f"worst: advance {worst['adv']:.3f} pt, caret {worst['caret']:.3f} pt, height {worst['height']:.2f} pt, pixels {worst['pixels']:.2f} of 255")

if __name__ == "__main__":
    a = sys.argv[1:]
    if len(a) == 3 and a[0] == "spec":
        spec(a[1], a[2])
    elif len(a) >= 5 and a[0] == "compare":
        crops = a[6] if len(a) >= 7 and a[5] == "--crops" else None
        if crops:
            os.makedirs(crops, exist_ok=True)
        compare(a[1], a[2], a[3], a[4], crops)
    else:
        sys.exit(__doc__)
