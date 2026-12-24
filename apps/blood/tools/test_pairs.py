#!/usr/bin/env python3
"""Pairs every Rust test of Mrow with the port's by name and finds the weak and the missing.

    tools/test_pairs.py [--rust apps/desktop/src] [--port .] [--worst 40] [--all] [--show NAME]

It counts what each side asserts: one for every `assert`, one more for every `&&` in it and every
further value of a tuple it compares, times the rows of a list written out for a loop round it.
What a helper of the same package asserts counts for each helper a test calls. The count only says
where to look, so read a pair before you believe it.

It prints:
  - pairs where the port asserts clearly fewer, the worst first;
  - Rust tests with no pair that tools/unpaired.md doesn't name;
  - lines of either list that no longer say anything true.

What was settled by reading goes in tools/test_pairs.txt, a line each:
  - `module::test | RUST PORT | why`: the pair is even at these two counts. It comes back when
    Rust asserts more than that or the port fewer.
  - `module::test = the port's test | why`: the port calls it something else.
Exits 1 while anything is listed.
"""
import argparse
import difflib
import re
import sys
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
UNPAIRED = HERE / "tools/unpaired.md"


def mask(text, rust):
    """The text with strings and comments blanked, so that braces and words are code's own."""
    out = list(text)
    i, n = 0, len(text)

    def blank(a, b):
        for k in range(a, min(b, n)):
            if out[k] != "\n":
                out[k] = " "

    def blood_string(i):
        """The end of a Blood string that starts at `i`: its `${…}` may hold strings of its own."""
        i += 1
        while i < n and text[i] != '"':
            if text[i] == "\\" or text.startswith("$$", i):
                i += 2
            elif text.startswith("${", i):
                depth, i = 1, i + 2
                while i < n and depth:
                    if text[i] == '"':
                        i = blood_string(i)
                        continue
                    depth += {"{": 1, "}": -1}.get(text[i], 0)
                    i += 1
            else:
                i += 1
        return i + 1

    while i < n:
        c = text[i]
        if text.startswith("//", i):
            end = text.find("\n", i)
            end = n if end < 0 else end
        elif rust and text.startswith("/*", i):
            end = text.find("*/", i)
            end = n if end < 0 else end + 2
        elif not rust and text.startswith('"""', i):
            end = text.find('"""', i + 3)
            end = n if end < 0 else end + 3
        elif (raw := re.compile(r'b?r(#*)"').match(text, i)) and not (i and (text[i - 1].isalnum() or text[i - 1] == "_")):
            close = '"' + raw[1]
            end = text.find(close, raw.end())
            end = n if end < 0 else end + len(close)
        elif c == '"':
            if rust:
                end = i + 1
                while end < n and text[end] != '"':
                    end += 2 if text[end] == "\\" else 1
                end += 1
            else:
                end = blood_string(i)
        elif c == "'" and (char := re.compile(r"'(\\u\{[^}]*\}|\\.[^']*|[^'\\])'").match(text, i)):
            end = char.end()
        else:
            i += 1
            continue
        blank(i, end)
        i = end
    return "".join(out)


def closing(code, i):
    """The index past the bracket that closes the one at `i`."""
    depth = 0
    for k in range(i, len(code)):
        if code[k] in "([{":
            depth += 1
        elif code[k] in ")]}":
            depth -= 1
            if depth == 0:
                return k + 1
    return len(code)


def split(code, on=","):
    """`code` cut at every `on` outside brackets."""
    parts, depth, start, i = [], 0, 0, 0
    while i < len(code):
        if code[i] in "([{":
            depth += 1
        elif code[i] in ")]}":
            depth -= 1
        elif depth == 0 and code.startswith(on, i):
            parts.append(code[start:i])
            i += len(on)
            start = i
            continue
        i += 1
    return parts + [code[start:]]


def tuple_size(code):
    """How many values a compared tuple holds; one for anything else."""
    code = code.strip()
    if not code.startswith("(") or closing(code, 0) != len(code):
        return 1
    return max(1, len([p for p in split(code[1:-1]) if p.strip()]))


def loops(code):
    """(start, end, rows) of every `for` over a list that's written out, there or in a `let`."""
    out = []
    for m in re.finditer(r"\bfor\b[^{};]*?\bin\s+&?", code):
        at = m.end()
        if code[at : at + 1] == "[":
            start = at
        else:
            name = re.match(r"\w+", code[at:])
            made = name and [x for x in re.finditer(rf"\blet\s+{name[0]}\b[^=\n]*=\s*(?:vec!)?&?(?=\[)", code[:m.start()])]
            if not made:
                continue
            start = made[-1].end()
        rows = len([r for r in split(code[start + 1 : closing(code, start) - 1]) if r.strip()])
        body = code.find("{", closing(code, start) if start == at else at)
        if body >= 0 and rows > 1:
            out.append((body, closing(code, body), rows))
    return out


def times(spans, at):
    n = 1
    for start, end, rows in spans:
        if start < at < end:
            n *= rows
    return n


def rust_count(code):
    total, spans = 0, loops(code)
    for m in re.finditer(r"\b(?:debug_)?assert(_eq|_ne)?!\s*\(", code):
        args = split(code[m.end():closing(code, m.end() - 1) - 1])
        if m[1]:
            total += max(tuple_size(a) for a in args[:2]) * times(spans, m.start())
        else:
            total += len(split(args[0], "&&")) * times(spans, m.start())
    return total + len(re.findall(r"\bpanic!\s*\(", code))


def blood_count(code):
    total, spans = 0, loops(code)
    for m in re.finditer(r"\bassert\b(?!\s+false\b)", code):
        end, depth = m.end(), 0
        while end < len(code):
            c = code[end]
            if c in "([{":
                depth += 1
            elif c in ")]}":
                if depth == 0:
                    break
                depth -= 1
            elif depth == 0 and (c == ";" or (c == "\n" and not re.match(r"\s*(&&|\|\||==)", code[end:]))):
                break
            end += 1
        for part in split(code[m.end():end], "&&"):
            total += max(tuple_size(side) for side in split(part, "==")) * times(spans, m.start())
    return total


def words(name):
    name = re.sub(r"[’'`]", "", name.lower()).replace("_", " ")
    return " ".join(re.sub(r"[^\w]+", " ", name).split())


class Test:
    def __init__(self, name, path, line, own, calls, body):
        self.name, self.path, self.line, self.own, self.calls, self.body = name, path, line, own, calls, body
        self.count = own


def functions(text, code, rust):
    """(name, is a test, line, body in code, the source) for every function and test of a file."""
    if rust:
        found = re.finditer(r"((?:#\[[^\]]*\]\s*)*)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)", code)
        for m in found:
            start = code.find("{", m.end())
            semi = code.find(";", m.end())
            if start < 0 or (0 <= semi < start and "[" not in code[m.end():semi]):
                continue
            end = closing(code, start)
            yield m[2], "#[test]" in m[1], code.count("\n", 0, m.start(2)) + 1, code[start:end], text[m.start():end]
        return
    for m in re.finditer(r'^(?:pub |priv )?(?:fn ([\w.]+)|test (?="))', text, re.M):
        if code[m.start()] == " ":
            continue
        name = m[1]
        if name is None:
            close = re.compile(r'"((?:[^"\\]|\\.)*)"').match(text, m.end())
            name, at = close[1], close.end()
        else:
            at = m.end()
        end = code.find("\n}", at)
        one = code.find("\n", at)
        start = code.find("{", at)
        if start < 0:
            continue
        end = one if code[start:one].count("{") == code[start:one].count("}") else (len(code) if end < 0 else end + 2)
        yield name, m[1] is None, code.count("\n", 0, m.start()) + 1, code[start:end], text[m.start():end]


def read(root, files, rust):
    """Every test under `root`, what its helpers assert counted in."""
    tests, helpers = [], defaultdict(dict)
    count = rust_count if rust else blood_count
    for path in files:
        text = path.read_text()
        code = mask(text, rust)
        scope = path if rust else path.relative_to(root).parts[0]
        if not rust and len(re.findall(r'^test "', text, re.M)) != len(re.findall(r"^test ", code, re.M)):
            sys.exit(f"{path}: this script misreads a string or a comment there")
        for name, is_test, line, body, source in functions(text, code, rust):
            calls = set(re.findall(r"(\w+)\s*(?:::<[^>]*>)?\(", body))
            t = Test(name, path.relative_to(root), line, count(body), calls, source)
            if is_test:
                tests.append((scope, t))
            else:
                key = name.split(".")[-1]
                held = helpers[scope].get(key)
                if rust or "_tests" in path.name or path.name == "stage.blood":
                    if held is None or held.own < t.own:
                        helpers[scope][key] = t
    for scope, t in tests:
        seen, todo = set(), set(t.calls)
        while todo:
            name = todo.pop()
            if name in seen:
                continue
            seen.add(name)
            helper = helpers[scope].get(name)
            if helper and (helper.own or not rust):
                t.count += helper.own
                todo |= helper.calls
    return [t for _, t in tests]


def entries(text):
    """`module::test`: the reason, for every line of tools/unpaired.md's list."""
    return {m[1]: m[2] for m in re.finditer(r"^- `([^`]+)`: (.+)", text, re.M)}


def module(path):
    parts = list(path.with_suffix("").parts)
    if parts[-1] == "mod":
        parts.pop()
    return "::".join(parts)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--rust", type=Path, default=HERE.parent / "desktop/src")
    ap.add_argument("--port", type=Path, default=HERE, help="another worktree's apps/blood")
    ap.add_argument("--worst", type=int, default=40, help="how many weak pairs to print (0: all)")
    ap.add_argument("--all", action="store_true", help="print pairs already read and found even too")
    ap.add_argument("--show", help="print both sides of one test")
    opt = ap.parse_args()

    rust = read(opt.rust, sorted(opt.rust.rglob("*.rs")), True)
    if not rust:
        sys.exit(f"no Rust tests under {opt.rust}")
    mine = [p for d in ("app", "ask", "data", "kit", "pkg") for p in sorted((opt.port / d).rglob("*.blood")) if p.is_file()]
    blood = read(opt.port, mine, False)
    by_name = defaultdict(list)
    for t in blood:
        by_name[words(t.name)].append(t)

    listed = entries(UNPAIRED.read_text())
    even, called = {}, {}
    notes = opt.port / "tools/test_pairs.txt"
    if notes.exists():
        for line in notes.read_text().splitlines():
            if line.strip() and not line.startswith("#"):
                if " = " in line.split("|")[0]:
                    name, port = line.rsplit("|", 1)[0].split(" = ", 1)
                    called[name.strip()] = port.strip()
                    continue
                name, counts, _ = (s.strip() for s in line.split("|", 2))
                rust_n, port_n = map(int, counts.split())
                even[name] = (rust_n, port_n)

    paired, missing, weak, stale = 0, [], [], []
    names = {}
    for r in rust:
        name = f"{module(r.path)}::{r.name}"
        names[name] = r
        found = by_name.get(words(called.get(name, r.name)), [])
        if not found and name in called:
            stale.append(f"tools/test_pairs.txt pairs {name} with {called[name]!r}, which isn't a test of the port")
        if not found:
            if name not in listed:
                missing.append((name, r))
            continue
        stem = r.path.stem
        b = max(found, key=lambda t: (t.path.name.startswith(stem), t.count))
        paired += 1
        if name in listed:
            stale.append(f"tools/unpaired.md lists {name}, which has a pair at {b.path}:{b.line}")
        if opt.show and words(opt.show) == words(r.name):
            print(f"── {opt.rust / r.path}:{r.line} ({r.count})\n{r.body}\n── {b.path}:{b.line} ({b.count})\n{b.body}\n")
        if name in even and r.count <= even[name][0] and b.count >= even[name][1] and not opt.all:
            continue
        if r.count - b.count >= 2 and b.count < r.count * 0.67:
            weak.append((r.count - b.count, r.count / max(b.count, 1), name, r, b))
    if opt.show:
        return 0

    for name in listed:
        if name not in names:
            stale.append(f"tools/unpaired.md lists {name}, which isn't a Rust test")
    for name in [*even, *called]:
        if name not in names:
            stale.append(f"tools/test_pairs.txt lists {name}, which isn't a Rust test")

    weak.sort(key=lambda w: (-w[0] * min(w[1], 4), w[2]))
    print(f"{len(rust)} Rust tests: {paired} paired, {len(names) - paired - len(missing)} that can't carry over, {len(missing)} missing; {len(weak)} pairs look weak")
    shown = weak[: opt.worst] if opt.worst else weak
    if shown:
        print("\nThe port asserts fewer (Rust, port):")
    for _, _, name, r, b in shown:
        print(f"  {r.count:3} {b.count:3}  {name}\n           {r.path}:{r.line}  {b.path}:{b.line}")
    if len(weak) > len(shown):
        print(f"  and {len(weak) - len(shown)} more (--worst 0)")
    if missing:
        print("\nNo pair, and not in tools/unpaired.md's list:")
    sentences = list(by_name)
    for name, r in missing:
        near = difflib.get_close_matches(words(r.name), sentences, 1, 0.72)
        like = f"  (like {by_name[near[0]][0].path}: {by_name[near[0]][0].name!r})" if near else ""
        print(f"  {r.count:3}  {name}  {r.path}:{r.line}{like}")
    if stale:
        print("\nOut of date:")
        for s in stale:
            print(f"  {s}")
    return 1 if weak or missing or stale else 0


if __name__ == "__main__":
    sys.exit(main())
