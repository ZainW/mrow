#!/usr/bin/env python3
"""Presses every key in both programs and says where they answer differently.

    tools/keys.py [--rust BIN] [--only CONTEXT,...] [--keys KEY,...] [--jobs N] [--out FILE] [--all]
    tools/keys.py --fields          # what each field does with each stroke

Each case is one headless run of each program: a scene, the steps that open what the keys are
pressed over, then one key. What a key did is the difference in the element tree: where the
keyboard is, the words on screen, how far they moved, and what is ticked, open or picked. The
Rust app is what the port is held to, so a row is `same` when both did the same thing.

Both run on made-up scenes in a HOME of their own; nothing reaches a forge or the real settings.
"""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent.parent
SIZE = (1240, 820)
BEFORE_FIRST_STEP, BETWEEN_STEPS = 0.3, 0.25
BEFORE_PICTURE = 0.6

NAMED = ["escape", "enter", "space", "tab", "shift+tab", "ctrl+tab", "ctrl+shift+tab", "backspace", "delete",
         "ctrl+backspace", "ctrl+delete", "ctrl+enter", "ctrl+shift+enter", "shift+enter", "alt+enter"]
MOVES = [f"{m}{k}" for k in ("up", "down", "left", "right") for m in ("", "shift+", "ctrl+", "alt+", "ctrl+shift+")]
PAGES = [f"{m}{k}" for k in ("home", "end", "pageup", "pagedown") for m in ("", "shift+", "ctrl+")]
LETTERS = [f"{m}{k}" for k in "jklhnpvrec" for m in ("", "shift+")] + ["[", "]", "x", "1", "/", "?"]
CHORDS = ["ctrl+" + k for k in [",", "k", "f", "g", "shift+g", "t", "alt+o", "w", "alt+w", "shift+p", "1", "2", "3", "4", "alt+1", "alt+2", "alt+3", "[", "s",
                                "alt+s", "l", "shift+l", "i", "shift+i", "o", "shift+o", "r", "shift+r", "shift+a", "shift+c", "shift+m", "shift+n", "shift+e",
                                "shift+s", "shift+d", "shift+f", "shift+k", "shift+x", "e", "d", "m", "n", "b", "j", "u", "=", "-", "0", "a", "c", "z", "y", "shift+z", "q"]]
CHORDS += ["alt+1", "alt+2", "alt+0", "alt+up", "alt+down", "alt+x", "f1", "f3", "f5"]
KEYS = list(dict.fromkeys(NAMED + MOVES + PAGES + LETTERS + CHORDS))

CONTEXTS = {
    "queue": ("to-review", []),
    "queue-row": ("to-review", ["key ctrl+k", "key enter"]),
    "queue-row-down": ("to-review", ["key ctrl+k", "key enter", "key down"]),
    "settings-opened": ("to-review", ["key ctrl+k", "key enter", "key ctrl+,"]),
    "inbox-opened": ("to-review", ["key ctrl+k", "key enter", "key ctrl+shift+i"]),
    "review-opened": ("to-review", ["key ctrl+k", "key enter", "key ctrl+shift+r"]),
    "palette-over-settings": ("to-review", ["key ctrl+,", "key ctrl+shift+p"]),
    "overview": ("overview-first", []),
    "changes": ("changes", []),
    "changes-inline": ("diff-inline", []),
    "changes-split": ("diff-split", []),
    "changes-file": ("changes", ["key j"]),
    "conversation": ("discussion", []),
    "commits": ("commits", []),
    "file-list": ("changes-tree-cursor", []),
    "mine": ("mine", []),
    "mine-stack": ("mine-stack", []),
    "review-stack": ("review-stack", []),
    "all-accounts": ("all-accounts", []),
    "tabs": ("tabs", []),
    "done": ("done", []),
    "ask": ("ask-chat", []),
    "pipeline": ("pipeline", []),
    "first-run": ("first-run", []),
    "find": ("find-changes", []),
    "palette": ("changes", ["key ctrl+shift+p"]),
    "palette-typed": ("changes", ["key ctrl+shift+p", "type set"]),
    "settings": ("settings", []),
    "settings-queue": ("settings-queue", []),
    "settings-shortcuts": ("settings-shortcuts", []),
    "whats-new": ("whats-new-latest", []),
    "insights": ("insights", []),
    "snooze-date": ("snooze-date", []),
    "inbox": ("inbox", []),
    "inbox-grouped": ("inbox-grouped", []),
    "review-panel": ("review-outbox", []),
    "reviewers": ("reviewers", []),
    "edit-request": ("edit-request", ["click-role textInput"]),
    "delete-comment": ("delete-comment", []),
    "merge-confirm": ("mine-confirm", []),
    "lightbox": ("lightbox", []),
    "toast": ("toast-stack", []),
    "filter-menu": ("changes-filter-open", []),
    "filter": ("changes", ["key ctrl+k"]),
    "filter-typed": ("changes", ["key ctrl+k", "type led"]),
    "ask-box": ("changes", ["key ctrl+l"]),
    "ask-box-typed": ("changes", ["key ctrl+l", "type two words"]),
    "comment-box": ("line-comment", []),
    "comment-typed": ("line-comment", ["type two words"]),
    "edit-comment": ("edit-comment", []),
}

FIELDS = {
    "queue filter": ("changes", ["key ctrl+k"]),
    "palette": ("changes", ["key ctrl+shift+p"]),
    "reviewer search": ("reviewers", ["click-in Find people to ask for a review"]),
    "file filter": ("changes-file-filter", ["click-in Filter changed files"]),
    "find": ("find-changes", ["click-in Find in review"]),
    "settings path": ("settings", ["click-in glab path"]),
    "settings number": ("settings-queue", ["click-in Days Done looks back"]),
    "comment": ("line-comment", ["click-in Comment on line 18. Markdown works."]),
    "edit comment": ("edit-comment", ["click-in Edit your comment…"]),
    "summary": ("review-outbox", ["click-in Sum up your review, if you like. Markdown works."]),
    "title": ("edit-request", ["click-in Title of the merge request"]),
    "description": ("edit-request", ["click-in Description of the merge request"]),
    "ask": ("changes", ["key ctrl+l"]),
}


WORDS, INSIDE, MARK = "alpha beta gamma", 8, "@"
LONG = "a long paste of forty words " * 40
STROKES = {
    "every printable key": ["type " + "".join(chr(c) for c in range(33, 127))],
    "accents and signs": ["type éßñ€漢"],
    "Space": ["key space"], "Space twice": ["key space", "key space"], "a held letter": ["key x", "repeat x", "repeat x", "repeat x"],
    "a held Backspace": ["key backspace", "repeat backspace", "repeat backspace"], "a held Left": ["key left", "repeat left", "repeat left"],
    "a held Space": ["key space", "repeat space"],
    "Copy, then paste at the end": ["key ctrl+a", "key ctrl+c", "key end", "key ctrl+v"],
    "Cut a word": ["key ctrl+shift+left", "key ctrl+x"], "Cut and paste it at the start": ["key ctrl+shift+left", "key ctrl+x", "key ctrl+home", "key ctrl+v"],
    "Copy with nothing selected": ["clip kept", "key ctrl+c", "key ctrl+v"], "Cut with nothing selected": ["clip kept", "key ctrl+x", "key ctrl+v"],
    "Paste": ["clip two words", "key ctrl+v"], "Paste over a selection": ["clip two words", "key ctrl+a", "key ctrl+v"],
    "Paste two lines": ["clip one\ntwo", "key ctrl+v"], "Paste as plain": ["clip two words", "key ctrl+shift+v"], "Paste (Shift+Insert)": ["clip two words", "key shift+insert"],
    "a long paste": ["clip " + LONG, "key ctrl+v"],
    "Undo": ["type xyz", "key ctrl+z"], "Undo twice": ["type xyz", "key ctrl+z", "key ctrl+z"], "Redo": ["type xyz", "key ctrl+z", "key ctrl+shift+z"],
    "Redo (Ctrl+Y)": ["type xyz", "key ctrl+z", "key ctrl+y"], "Undo a paste": ["clip two words", "key ctrl+v", "key ctrl+z"], "Undo a cut": ["key ctrl+a", "key ctrl+x", "key ctrl+z"],
    "a Japanese word": ["preedit に", "preedit にほんご", "commit 日本語"], "a Japanese word, not finished": ["preedit にほ"], "a Japanese word, given up": ["preedit にほ", "preedit "],
    "a Japanese word over a selection": ["key ctrl+a", "preedit に", "commit 日本"],
    "a double click": ["click-field 2"], "a triple click": ["click-field 3"], "a click": ["click-field 1"],
}
STROKES |= {k: ["key " + k] for k in ["enter", "shift+enter", "ctrl+enter", "tab", "shift+tab", "escape"]
            + [f"{m}{k}" for k in ("left", "right", "up", "down", "home", "end", "pageup", "pagedown", "backspace", "delete") for m in ("", "shift+", "ctrl+", "ctrl+shift+", "alt+")]
            + ["ctrl+a", "ctrl+b", "ctrl+d", "ctrl+e", "ctrl+h", "ctrl+k", "ctrl+u", "ctrl+w", "ctrl+n", "ctrl+p"]}

DOM = {"up": "ArrowUp", "down": "ArrowDown", "left": "ArrowLeft", "right": "ArrowRight", "pageup": "PageUp", "pagedown": "PageDown", "space": " ", "insert": "Insert"}
CAPS = {"ctrl", "shift", "alt", "super", "tab", "esc", "return"}


def press(keys, at):
    *mods, name = keys.split("+") if keys != "+" else ["+"]
    name = DOM.get(name) or (name if len(name) == 1 else name.capitalize())
    e = {"t": round(at, 3), "type": "key", "name": name}
    if "shift" in mods:
        e["shift"] = True
        if len(name) == 1 and name.isalpha() and "ctrl" not in mods:
            e["name"] = name.upper()
    if "alt" in mods:
        e["alt"] = True
    if "ctrl" in mods:
        e["ctrl"] = e["cmd"] = True
    return e


class Program:
    def __init__(self, name, binary, home):
        self.name, self.binary, self.found = name, str(binary), {}
        self.env = {"HOME": str(home), "PATH": "/usr/bin", "XDG_RUNTIME_DIR": str(home)}
        for k in ("LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "FONTCONFIG_FILE"):
            if k in os.environ:
                self.env[k] = os.environ[k]

    def tree(self, scene, events, at):
        with tempfile.TemporaryDirectory(prefix="keys-") as d:
            script, out = Path(d, "script.json"), Path(d, "tree.json")
            script.write_text(json.dumps(events))
            r = subprocess.run([self.binary, "--scene", scene, "--size", "%dx%d" % SIZE, "--script", script, "--at", str(at), "--tree", out],
                               env=self.env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=300)
            if not out.exists():
                raise RuntimeError(f"{self.name} {scene}: {r.stderr.strip()[-300:]}")
            return json.loads(out.read_text())["elements"]

    def events(self, context, steps):
        """The steps as script events, each `click` resolved in this program's own tree."""
        scene, _ = context
        out, at = [], BEFORE_FIRST_STEP
        for step in steps:
            verb, _, rest = step.partition(" ")
            if verb == "key":
                out.append(press(rest, at))
            elif verb == "type":
                out.append({"t": at, "type": "type", "text": rest, "every": 0.01})
                at += 0.01 * len(rest)
            elif verb == "clip":
                out.append({"t": at, "clipboard": rest})
            elif verb == "preedit":
                out.append({"t": at, "type": "ime", "preedit": rest, "cursor": [len(rest.encode())] * 2})
            elif verb == "commit":
                out.append({"t": at, "type": "ime", "commit": rest})
            elif verb == "repeat":
                out.append(press(rest, at) | {"repeat": True})
            elif verb == "click-field":
                x, y, w, h = field(self.tree(scene, out, at + 0.3))["rect"]
                out.append({"t": at + 0.6, "type": ["click", "double-click", "triple-click"][int(rest) - 1], "x": x + 60, "y": y + min(h / 2, 12)})
                at += 1.2
            elif verb in ("click", "click-role", "click-in"):
                es = self.tree(scene, out, at)
                hit = [e for e in es if (role(e) == rest if verb == "click-role" else e.get("label") == rest and (verb == "click" or role(e) == "textInput")) and seen(e)]
                if not hit:
                    raise RuntimeError(f"{self.name} {scene}: nothing to {step}")
                x, y, w, h = hit[0]["rect"]
                out.append({"t": at, "type": "tap", "x": x + min(w / 2, 20), "y": y + h / 2})
            else:
                raise RuntimeError(f"no step {step}")
            at += BETWEEN_STEPS
        return out, at


def field(elements):
    """The field with the keyboard."""
    return next((e for e in elements if e.get("focused") and role(e) == "textInput"), None)


def role(e):
    return {"textbox": "textInput", "text_field": "textInput", "textField": "textInput", "searchbox": "textInput", "textArea": "textInput", "spinbutton": "textInput"}.get(e["role"], e["role"])


def uppers(path):
    while "/" in path:
        path = path.rsplit("/", 1)[0]
        yield path


def seen(e):
    x, y, w, h = e["rect"]
    return w > 0 and h > 0 and x < SIZE[0] and y < SIZE[1] and x + w > 0 and y + h > 0


def name_of(e):
    return re.sub(r"\s+", " ", (e.get("label") or e.get("text") or "").strip())


class State:
    def __init__(self, elements):
        clips = {e["path"]: e["rect"] for e in elements if e.get("clips")}
        # Blood gives a block of Markdown as one labelled group, where Rune gives its words as text.
        worded = {p for e in elements if e.get("text") for p in uppers(e["path"])}
        elements = [e | {"text": e["label"]} if e["role"] == "group" and e.get("label") and not e.get("text") and e["path"] not in worded and "clips" not in e and "anim" not in e and "opacity" not in e else e for e in elements]
        self.words, self.at, self.marks = Counter(), {}, set()
        self.focus = ""
        self.ring = False
        for e in elements:
            if e.get("focused"):
                self.focus, self.ring = name_of(e), bool(e.get("focusVisible"))
                if e["role"] in ("tablist", "listbox", "radiogroup"):  # Rune's tabs and swatches hold it themselves.
                    on = [c for c in elements if c["path"].startswith(e["path"] + "/") and (c.get("selected") or c.get("itemSelected"))]
                    self.focus = name_of(on[0]) if on else self.focus
            if not seen(e) or e.get("opacity", 1) == 0:
                continue
            path, gone = e["path"], False
            x, y, w, h = e["rect"]
            while "/" in path and clips:
                path = path.rsplit("/", 1)[0]
                if path in clips:
                    a, b, c, d = clips[path]
                    if x >= a + c or x + w <= a or y + h / 2 >= b + d or y + h / 2 <= b:
                        gone = True
                        break
            if gone:
                continue
            for k in ("itemSelected", "selected", "checked", "expanded", "pressed"):
                v = e.get(k)
                if v not in (None, False, "", "false") and name_of(e):
                    self.marks.add((k.replace("itemS", "s"), name_of(e)[:40]))
            t = e.get("text") or ""
            if t.strip():
                self.words.update(w for w in re.findall(r"[^\W_]+", t.lower()) if len(w) > 1 and w not in CAPS)
                self.at[(t.strip()[:30], round(x / 8))] = None if (t.strip()[:30], round(x / 8)) in self.at else y


class Did:
    """What a key did, from the state before and after it."""

    def __init__(self, before, after):
        self.focus = after.focus if after.focus != before.focus else None
        self.ring = after.ring if self.focus else None
        self.came, self.went = after.words - before.words, before.words - after.words
        both = [after.at[k] - y for k, y in before.at.items() if y is not None and after.at.get(k) is not None]
        moved = [d for d in both if abs(d) > 1]
        self.by = statistics.median(moved) if len(moved) > 3 else 0
        self.on, self.off = after.marks - before.marks, before.marks - after.marks

    def nothing(self):
        return self.focus is None and not self.came and not self.went and not self.by and not self.on and not self.off

    def says(self):
        out = []
        if self.focus is not None:
            out.append(f"focus {self.focus[:40] or 'nowhere'!r}{' (ring)' if self.ring else ''}")
        if self.by:
            out.append(f"moved {self.by:.0f}")
        for mark, c in (("+", self.came), ("-", self.went)):
            if c:
                out.append(f"{mark}{sum(c.values())}[{' '.join(list(c)[:7])}]")
        return "; ".join(out) or "nothing"


def alike(a, b):
    """Whether two effects are one, or what about them isn't."""
    if a.nothing() != b.nothing():
        return "only Rust" if b.nothing() else "only Blood"
    why = []
    if plain(a.focus) != plain(b.focus):
        why.append("focus")
    elif a.ring != b.ring:
        why.append("ring")
    if (a.by > 0) != (b.by > 0) or (a.by < 0) != (b.by < 0) or abs(a.by - b.by) > max(24, abs(a.by) * 0.15):
        why.append("moved")
    for x, y in ((a.came, b.came), (a.went, b.went)):
        most = sum((x | y).values())
        if most and sum((x & y).values()) / most < 0.6 and most > 1:
            why.append("words")
            break
    return ", ".join(why)


def ended(elements):
    """Where a field's strokes left it: its text with the mark in it, or where the keyboard went."""
    e = field(elements)
    if e:
        text = e.get("text") or ""
        return text if len(text) < 200 else f"{len(text)} letters, the mark at {text.find(MARK)}"
    on = State(elements).focus
    return f"(on {on})" if on else "(on nothing)"


def fields(o, both, pool):
    """The table of what each field does with each stroke."""
    def one(p, name, steps):
        context = FIELDS[name]
        start = [*context[1], "key ctrl+a", "type " + WORDS, *["key left"] * INSIDE]
        events, at = p.events(context, [*start, *steps, "type " + MARK])
        return ended(p.tree(context[0], events, at + BEFORE_PICTURE))

    names = o.only.split(",") if o.only else list(FIELDS)
    keys = [k for k in STROKES if not o.keys or k in o.keys.split(",")]
    jobs = {(n, k): [pool.submit(one, p, n, STROKES[k]) for p in both] for n in names for k in keys}
    rows, same = [], 0
    for (n, k), pair in jobs.items():
        try:
            a, b = (j.result() for j in pair)
        except (RuntimeError, TypeError, subprocess.TimeoutExpired) as e:
            a, b = "?", f"failed: {e}"
        same += plain(a) == plain(b) if a.startswith("(on") else a == b
        if o.all or a != b:
            rows.append("\t".join((n, k, "same" if a == b else "differs", a.replace("\n", "⏎"), b.replace("\n", "⏎"))))
    return ["field\tstroke\tverdict\trust\tblood", *rows], f"{len(jobs)} strokes, {same} the same"


def plain(name):
    return None if name is None else re.sub(r"\W+", " ", name.lower()).strip()[:24]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rust", default=Path.home() / ".cache/mrow-blood-parity/debug/mrow", type=Path)
    ap.add_argument("--blood", default=HERE / "bin/mrow", type=Path)
    ap.add_argument("--only", default="")
    ap.add_argument("--keys", default="")
    ap.add_argument("--jobs", type=int, default=12)
    ap.add_argument("--out", type=Path)
    ap.add_argument("--all", action="store_true", help="print the rows that are the same too")
    ap.add_argument("--fields", action="store_true", help="the table of fields, --only naming the fields")
    o = ap.parse_args()
    keys = o.keys.split(",") if o.keys else KEYS
    names = o.only.split(",") if o.only else list(CONTEXTS)
    rows = []
    with tempfile.TemporaryDirectory(prefix="keys-home-") as home, ThreadPoolExecutor(o.jobs) as pool:
        both = [Program("rust", o.rust, home), Program("blood", o.blood, home)]
        if o.fields:
            lines, told = fields(o, both, pool)
            o.out.write_text("\n".join(lines) + "\n") if o.out else print("\n".join(lines))
            print(told, file=sys.stderr)
            return

        def ready(p, name):
            events, at = p.events(CONTEXTS[name], CONTEXTS[name][1])
            return events, at, State(p.tree(CONTEXTS[name][0], events, at + BEFORE_PICTURE))

        def case(name, key, setups):
            did = []
            for p, (events, at, before) in zip(both, setups):
                did.append(Did(before, State(p.tree(CONTEXTS[name][0], events + [press(key, at)], at + BEFORE_PICTURE))))
            return name, key, did, alike(*did)

        starts = {n: [pool.submit(ready, p, n) for p in both] for n in names}
        jobs = []
        for n, pair in starts.items():
            try:
                setups = [f.result() for f in pair]
            except RuntimeError as e:
                print(f"skipped {n}: {e}", file=sys.stderr)
                continue
            a, b = (s[2] for s in setups)
            if plain(a.focus) != plain(b.focus):
                print(f"{n}: starts on {a.focus!r} in Rust and {b.focus!r} in Blood", file=sys.stderr)
            jobs += [pool.submit(case, n, k, setups) for k in keys]
        for j in jobs:
            try:
                rows.append(j.result())
            except (RuntimeError, subprocess.TimeoutExpired) as e:
                print(f"failed: {e}", file=sys.stderr)
    lines = [f"{n}\t{k}\t{why or 'same'}\t{a.says()}\t{b.says()}" for n, k, (a, b), why in rows if why or o.all]
    text = "\n".join(["context\tkey\tverdict\trust\tblood", *lines])
    if o.out:
        o.out.write_text(text + "\n")
    else:
        print(text)
    print(f"{len(rows)} cases, {sum(not r[3] for r in rows)} the same, {sum(bool(r[3]) for r in rows)} different", file=sys.stderr)


if __name__ == "__main__":
    main()
