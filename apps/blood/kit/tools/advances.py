#!/usr/bin/env python3
"""Every text style Mrow draws in, against Rune's advances for a table of strings.

    advances.py spec <spec.json>                 the styles and strings, for `rune-sheet --advances`
    advances.py table <rune.json> <out.blood>    Rune's answers as `kit/advances_table.blood`
    advances.py compare <rune.json> <blood.tsv>  the kit's answers (from `kit.sheet.main`) beside them

The styles are the ones `apps/desktop/src/ui` asks for (`ui(..)`, `mono(..)`, `serif(..)` and what
`.tracking`, `.italic` and tabular figures add); the strings are made up. `kit/advances_tests.blood`
measures the same table on a live host and holds it to `advances_table.blood`.
"""
import json, sys

STRINGS = [
    "Stream ledger exports in batches on a read replica",
    "Maya Lindqvist requested your review 3 hours ago",
    "AVATAR Wave To Type; LT, P. Yo-yo \"quoted\" (fj)",
    "office affluent fjord difficult waffle",
    "0123456789 +31 \u22129 \u00b7 3 files 12:45",
    "fieldnotes/ledger!214 maya/batched-exports -> main",
    "Tom\u00e1s Varga, \u017dofia \u00c5ngstr\u00f6m & \u0141ukasz: na\u00efve caf\u00e9",
    "fn export(rows: &[Row]) -> Result<usize> { 0 }",
]

def styles():
    out = []
    def add(family, size, weight, italic=False, tracking=0.0, tabular=False):
        out.append({"family": family, "size": size, "weight": weight, "italic": italic, "tracking": tracking, "tabular": tabular})
    for size in (10, 11, 11.5, 12, 12.5, 13, 14, 16):
        for weight in (400, 500, 600):
            add("ui", size, weight)
    add("ui", 13, 700)
    add("ui", 13, 400, italic=True)
    for size, weight in ((11, 500), (11, 600), (12, 500), (13, 500)):
        add("ui", size, weight, tabular=True)
    for size in (5, 6, 8, 10):
        add("ui", size, 700, tracking=-0.2)
    for size in (10, 11, 11.5, 12):
        for weight in (400, 500, 600):
            add("mono", size, weight)
    add("serif", 16, 400)
    add("serif", 16, 500)
    add("serif", 16, 700)
    add("serif", 16, 400, italic=True)
    for size in (20, 22, 24, 27, 30):
        add("serif", size, 600)
    for size in (24, 27):
        add("serif", size, 600, tracking=-0.2)
    return out

def rows():
    out = []
    for si, st in enumerate(styles()):
        for ti, text in enumerate(STRINGS):
            r = {"id": f"s{si}t{ti}", "text": text, "family": st["family"], "size": st["size"], "weight": st["weight"]}
            if st["italic"]: r["italic"] = True
            if st["tracking"]: r["tracking"] = st["tracking"]
            if st["tabular"]: r["tabular"] = True
            out.append(r)
    return out

def lit(text):
    # Blood splices `${..}` into a string and nothing else of a brace.
    assert "${" not in text
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'

def table(rune, out):
    got = {r["id"]: r["advance"] for r in json.load(open(rune))["rows"]}
    st = styles()
    with open(out, "w") as f:
        f.write("/// Rune's advances, in points, for every text style Mrow draws in (rows) and each of\n")
        f.write("/// `ADVANCE_STRINGS` (columns). Written by `kit/tools/advances.py table` from what\n")
        f.write("/// `rune-sheet --advances` measured with the Rust app's own Rune: don't edit it by hand.\n")
        f.write("namespace kit.tests\n\n")
        f.write(f"const ADVANCE_STRINGS: [str; {len(STRINGS)}] = [\n")
        for s in STRINGS:
            f.write(f"    {lit(s)}\n")
        f.write("]\n\n")
        f.write("/// A style, and Rune's advance for each string in it.\n")
        f.write("struct AdvanceRow {\n    family: u8\n    size: f32\n    weight: f32\n    italic: bool\n    track: f32\n    tnum: bool\n")
        f.write(f"    rune: [f32; {len(STRINGS)}]\n}}\n\n")
        f.write("/// `family` is 0 for Inter, 1 for Geist Mono, 2 for Charis.\n")
        f.write(f"const ADVANCE_ROWS: [AdvanceRow; {len(st)}] = [\n")
        fam = {"ui": 0, "mono": 1, "serif": 2}
        for si, s in enumerate(st):
            nums = ", ".join(f"{got[f's{si}t{ti}']:.3f}" for ti in range(len(STRINGS)))
            f.write(f"    AdvanceRow {{ family: {fam[s['family']]}u8, size: {float(s['size'])}, weight: {float(s['weight'])}, "
                    f"italic: {'true' if s['italic'] else 'false'}, track: {float(s['tracking'])}, tnum: {'true' if s['tabular'] else 'false'}, rune: [{nums}] }}\n")
        f.write("]\n")

def compare(rune, blood):
    got = {r["id"]: r["advance"] for r in json.load(open(rune))["rows"]}
    kit = {}
    for line in open(blood):
        f = line.rstrip("\n").split("\t")
        if len(f) >= 6:
            kit[f[0]] = float(f[5])
    st = styles()
    worst = 0.0
    print(f"{'style':<34}{'worst off (pt)':>16}{'of (pt)':>10}  string")
    for si, s in enumerate(st):
        name = f"{s['family']} {s['size']}/{s['weight']}" + (" italic" if s["italic"] else "") + (f" track {s['tracking']}" if s["tracking"] else "") + (" tnum" if s["tabular"] else "")
        offs = [(abs(kit.get(f"s{si}t{ti}", float('nan')) - got[f"s{si}t{ti}"]), ti) for ti in range(len(STRINGS))]
        off, ti = max(offs)
        worst = max(worst, off)
        print(f"{name:<34}{off:>16.3f}{got[f's{si}t{ti}']:>10.2f}  {ti}")
    print(f"worst of {len(st) * len(STRINGS)}: {worst:.3f} pt")

if __name__ == "__main__":
    a = sys.argv[1:]
    if a[:1] == ["spec"] and len(a) == 2:
        json.dump({"width": 1400, "rows": rows()}, open(a[1], "w"), ensure_ascii=False, indent=1)
    elif a[:1] == ["table"] and len(a) == 3:
        table(a[1], a[2])
    elif a[:1] == ["compare"] and len(a) == 3:
        compare(a[1], a[2])
    else:
        sys.exit(__doc__)
