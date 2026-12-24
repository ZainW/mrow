#!/usr/bin/env python3
"""Lists the port's definitions that nothing uses, or that only their own tests do.

    python3 -I tools/dead.py --blood <Blood's checkout> [--rust apps/desktop/src] [--lint saved.json]

What the program reaches is `blood lint --dead`'s to say, and who calls what `blood show --callers`'s.
This leaves out Blood's own packages but for what Mrow's patches added to them, and sorts the rest:
  - `unused`: nothing reaches it, tests included;
  - `tests only`: with the tests that do, none of them the pair of a Rust test (`test_pairs.py`).
    Some are what tests of live code are written with, so read each before removing it;
  - `kept`: one of those tests has a Rust pair, or a script names it;
  - `cases`: enum cases never made outside tests, by name alone: a case that shares its name with
    one that is made is missed, and one made by a parser or a derive is listed.
"""
import argparse
import json
import re
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.dont_write_bytecode = True
import test_pairs as pairs  # noqa: E402

HERE = pairs.HERE
OWN = ("app", "kit", "data", "ask", "pkg/dbus", "pkg/desktop", "pkg/diagrams", "pkg/spell", "pkg/grammars", "pkg/highlights")
VENDORED = ("pkg/ui", "pkg/svg", "pkg/tree_sitter")
START = re.compile(r"^(?:pub |priv )?(fn|test|const|linear struct|struct|enum|trait|layer|extern service|service|impl)\b ?([\w.]*)", re.M)


def blood(*args):
    return json.loads(subprocess.run(["blood", *args], cwd=HERE, capture_output=True, text=True).stdout)


def blocks(path):
    """Each definition's kind, name, first line and text, without comments."""
    text = re.sub(r"^\s*//.*$", "", path.read_text(), flags=re.M)
    found = list(START.finditer(text))
    for m, after in zip(found, [*found[1:], None]):
        yield m[1], m[2], text.count("\n", 0, m.start()) + 1, text[m.start() : after.start() if after else len(text)]


def as_written(name):
    """A name as its file writes it: without the namespaces."""
    parts = name.split(".")
    return ".".join(parts[next((i for i, p in enumerate(parts) if p[:1].isupper()), len(parts) - 1) :])


def tests_of(names):
    """For each name, the tests that call it or call a helper that does."""
    callers, todo = {}, set(names)
    while todo:
        for item in blood("show", "--callers", "--json", *sorted(todo))["items"]:
            callers[item["target"]] = item.get("callers", [])
        for n in todo:
            callers.setdefault(n, [])
        todo = {c["name"] for n in todo for c in callers[n] if c["kind"] != "test"} - callers.keys()

    def walk(name, seen, out):
        if name not in seen:
            seen.add(name)
            for c in callers[name]:
                if c["kind"] == "test":
                    out[(c["file"], c["line"])] = c
                else:
                    walk(c["name"], seen, out)
        return out

    return {n: walk(n, set(), {}) for n in names}


def unmade_cases():
    code = [(f, *b) for p in OWN for f in sorted((HERE / p).rglob("*.blood")) if "_tests" not in f.name for b in blocks(f)]
    made = Counter()
    for *_, text in code:
        for line in text.split("\n"):
            for m in re.finditer(r"\.([A-Z]\w*)\b", line):
                before, after = line[: m.start()], line[m.end() :]
                tested = re.search(r"\bis\s*!?[^&|{(,]*(\([^{]*)?$", before)
                arm = "=>" not in before and re.match(r"[^={]*(\([^)]*\)|\{[^}]*\})?[^=]*=>", after)
                made[m[1]] += not (tested or arm)
    for f, kind, name, line, text in code:
        if kind == "enum":
            body = text[text.index("{") + 1 : text.rindex("}")]
            while re.search(r"\([^()]*\)|\{[^{}]*\}", body):
                body = re.sub(r"\([^()]*\)|\{[^{}]*\}", "", body)
            for case in re.findall(r"(?<!@derive)\b[A-Z]\w*", body):
                if not made[case]:
                    yield f"{f.relative_to(HERE)}:{line} {name}.{case}"


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--rust", type=Path, default=HERE.parent / "desktop/src")
    ap.add_argument("--blood", type=Path, required=True, help="Blood's own checkout, for what its packages came with")
    ap.add_argument("--lint", type=Path, help="what `blood lint --dead --json` printed for this tree")
    opt = ap.parse_args()
    dead = (json.loads(opt.lint.read_text()) if opt.lint else blood("lint", "--dead", "--json"))["dead"]

    theirs = {}
    for p in VENDORED:
        if not (opt.blood / p).is_dir():
            print(f"{p} isn't in {opt.blood}: skipped", file=sys.stderr)
            continue
        theirs[p] = {name for f in (opt.blood / p).rglob("*.blood") for _, name, _, _ in blocks(f)}

    def ours(d):
        if "_tests" in d["file"]:
            return False
        return d["file"].startswith(tuple(p + "/" for p in OWN)) or any(
            d["file"].startswith(p + "/") and as_written(d["name"]) not in names for p, names in theirs.items())

    scripts = "\n".join(f.read_text() for f in HERE.rglob("*") if f.suffix in {".py", ".sh"} and ".blood" not in f.relative_to(HERE).parts and f != Path(__file__).resolve())

    def named(d):
        last = d["name"].split(".")[-1]
        return bool(re.search(rf"\b{re.escape(d['name'])}\b", scripts) or ("_" in last and len(last) > 9 and re.search(rf"\b{last}\b", scripts)))

    rust = {pairs.words(t.name) for t in pairs.read(opt.rust, sorted(opt.rust.rglob("*.rs")), True)}
    for line in (HERE / "tools/test_pairs.txt").read_text().splitlines():
        if " = " in line.split("|")[0]:
            rust.add(pairs.words(line.rsplit("|", 1)[0].split(" = ", 1)[1]))

    def paired(c):
        parts = c["name"].split(".")
        return any(pairs.words(".".join(parts[i:])) in rust for i in range(1, len(parts)))

    unused, only = [d for d in dead["dead"] if ours(d)], [d for d in dead["test_only"] if ours(d)]
    built = {d["file"] for d in unused if named(d)}
    tests = tests_of([d["name"] for d in only])
    lists = defaultdict(list)
    for d in unused + only:
        where = f"{d['file']}:{d['line']} {d['kind']} {d['name']} ({d['lines']})"
        by = list(tests.get(d["name"], {}).values())
        pair = next((c["name"] for c in by if paired(c)), None)
        if named(d) or d["file"] in built:
            lists["kept"].append(f"{where}: a script names it")
        elif pair:
            lists["kept"].append(f"{where}: {len(by)} tests, one paired: {pair!r}")
        elif by:
            more = f"\n      and {len(by) - 4} more" if len(by) > 4 else ""
            lists["tests only"].append(where + "".join(f"\n      {c['file']}: {c['name']!r}" for c in by[:4]) + more)
        else:
            lists["tests only" if d in only else "unused"].append(where)
    lists["cases"] = list(unmade_cases())
    for title in ("unused", "tests only", "cases", "kept"):
        print(f"── {title}: {len(lists[title])}")
        for line in lists[title]:
            print(f"  {line}")


if __name__ == "__main__":
    main()
