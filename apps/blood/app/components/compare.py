"""Run from apps/blood: python -I app/components/compare.py <gallery binary>."""

import json
from pathlib import Path
import subprocess
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import parity


def capture(theme, name, folder):
    image = folder / f"{name}.png"
    result = subprocess.run([sys.argv[1], image, name, theme], check=True,
                            text=True, stderr=subprocess.PIPE)
    rects = {}
    for line in result.stderr.splitlines():
        fields = line.split()
        if len(fields) == 5:
            rects[fields[0]] = list(map(float, fields[1:]))
    return image, rects


def crop(src, out, rect, size):
    x, y = (round(2 * v) for v in rect[:2])
    w, h = (round(2 * v) for v in size)
    subprocess.run([parity.MAGICK, src, "-crop", f"{w}x{h}+{x}+{y}", "+repage", out],
                   check=True)


def compare(theme):
    ref = parity.CACHE / "ref" / theme
    out = parity.CACHE / "scratch" / "fixtures" / theme
    out.mkdir(parents=True, exist_ok=True)
    captures = {}

    def piece(scene, key, start, end=None, sample=None, parent=None):
        name = sample or scene
        if name not in captures:
            captures[name] = capture(theme, name, out)
        image, rects = captures[name]
        nodes = json.loads((ref / f"{scene}.json").read_text())["elements"]
        visible = [n for n in nodes if n["rect"][1] > 0 and n["rect"][2] > 0]

        def text(prefix, after=0):
            return next(n for n in visible if n["rect"][1] > after
                        and (n.get("text") or "").lstrip("\u2066\u202f").startswith(prefix))

        first = text(start) if isinstance(start, str) else next(filter(start, visible))
        x, y, w, h = first["rect"]
        if end:
            if isinstance(end, str):
                last = text(end, y)
            else:
                last = next(n for n in visible if end(n) and n["rect"][1] > y)
            h = last["rect"][1] + last["rect"][3] - y
        got = rects[key]
        delta = [got[2] - w, got[3] - h]
        if parent:
            origin = text(parent)["rect"]
            delta = [got[0] - (x - origin[0]), got[1] - (y - origin[1])] + delta
        label = f"{scene}-{key}"
        a, b = out / f"{label}-ref.png", out / f"{label}-got.png"
        crop(ref / f"{scene}.png", a, (x, y), (w, h))
        crop(image, b, got, (w, h))
        score = parity.pixels(a, b, out / f"{label}-diff.png", 8)
        print(f"{theme:5} {label:28} max Δpt={max(map(abs, delta)):.3f} "
              f"MAE={score['mean']:.3f} off={score['off']:.2%}")
        if max(map(abs, delta)) > 0.5:
            raise ValueError(f"{label} outside 0.5 pt: {delta}")

    def button(title):
        return lambda n: n.get("label") == title and n["role"] == "button"

    def face(name):
        return lambda n: n.get("help") == name and n["rect"][2] == 22 and n["rect"][0] == 460

    first = "Stream one batch"
    piece("overview-first", "overview", first, "src/export/job.rs")
    for i, prefix in enumerate([first, "Review guide", "web/src/exports.ts", "src/export/job.rs"]):
        piece("overview-first", f"overview-{i}", prefix, parent=first)
    for key, person in [("small", "Robin Okafor"), ("tomas", "Tomás Varga")]:
        piece("overview-first", key, lambda n: n.get("help") == person and n["rect"][2] == 18 and n["rect"][0] > 480)
    piece("discussion", "comment", "Looks good", "One thing:")
    piece("discussion", "inline", "It’s a buffered")
    piece("discussion", "face", face("Devika Rao"))
    piece("discussion", "robin", face("Robin Okafor"))
    piece("discussion", "approve", button("Approve…"))
    piece("approve-waits", "wait", button("Approve"), sample="discussion")
    piece("lightbox-thread", "shots", "Here’s the dashboard",
          lambda n: n["rect"][2] == 580 and 338 < n["rect"][3] < 339)
    piece("lightbox-thread", "shots-1",
          lambda n: n["rect"][2] == 580 and 338 < n["rect"][3] < 339,
          parent="Here’s the dashboard")
    piece("ask-chat", "answer", "Two places", "I’d add a check")
    for i, prefix in [(0, "Two places"), (1, "Replica lag."), (2, "The batch size."),
                      (3, "job.rs"), (5, "I’d add a check")]:
        piece("ask-chat", f"answer-{i}", prefix, parent="Two places")
    piece("ask-chat", "answer-4", lambda n: n["path"].endswith("/a-6/#0/#0/b3"),
          parent="Two places")
    piece("ask-long", "answer", "In round 60", "I’d add a check")
    piece("whats-new-long", "hero", "Changes steps")
    piece("whats-new-long", "continue", button("Continue"))


if __name__ == "__main__":
    for theme in ["light", "dark"]:
        compare(theme)
