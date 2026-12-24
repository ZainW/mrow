"""Runs every check Blood has over the workspace, a piece at a time, and writes one table.

    tools/verify.sh                                  # all of it, what's cheap and likely to find something first
    tools/verify.sh --only seeds,fuzz data pkg/svg   # some checks, over some packages
    tools/verify.sh --logs DIR                       # keep the receipts in DIR; run it again to go on from there
    tools/verify.sh --jobs 12 --leave 10             # up to 12 pieces at once, while 10 GB of memory stay free

A piece is one check over one package. Its receipt is used again until the compiler, the package or
something the package uses changes. `table.md` and `results.json` in DIR are written after each piece.
"""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import signal
import subprocess
import sys
import tempfile
import threading
import time

PACKAGES = """pkg/dbus pkg/desktop pkg/spell pkg/svg pkg/diagrams pkg/grammars pkg/tree_sitter pkg/highlights
    data ask pkg/abi pkg/bgpu/bnaga pkg/bgpu/bgpu-types pkg/bgpu/bgpu-vk pkg/bgpu/bgpu-gl pkg/bgpu/bgpu-d3d12 pkg/bgpu/bgpu-metal
    pkg/bgpu/bgpu-hal pkg/bgpu/bgpu-core pkg/webgpu pkg/ui/tokens pkg/ui/doc pkg/ui/authority pkg/ui/handoff pkg/ui/render_plan pkg/ui pkg/ui/app
    kit app kit/sheet tools/tables""".split()
VENDORED = ("pkg/abi", "pkg/bgpu", "pkg/svg", "pkg/tree_sitter", "pkg/ui")

CHECKS = {
    "lock": ("the packages used are the ones the lock names", None, 0),
    "check": ("types, ownership, failures and what each package may ask of the system", None, 0),
    "lint": ("Blood's lints, and definitions nothing reaches", None, 0),
    "test": ("every test, each on the engine Blood picks", [], 180),
    "seeds": ("seeded tests over many seeds", ["--seeds", "0:{seeds}"], 180),
    "fuzz": ("tests with a tape or made-up arguments, searched by coverage", ["--fuzz", "{fuzz}"], 180),
    "vm": ("the same tests in the interpreter, which checks every read, move and release", ["--engine", "vm"], 180),
    "budget": ("limits on steps, allocations and copies", [], 180),
    "model": ("models explored through every state", [], 180),
    "c": ("the toolkit's C tests, under each of Clang's sanitizers", None, 0),
    "asan": ("reads and writes outside an allocation, or after it's freed", ["--asan"], 600),
    "ubsan": ("undefined behaviour in the C a package has", ["--ubsan"], 600),
    "scrub": ("freed memory filled with 0xDD, no allocation kept for reuse", [], 600),
    "tsan": ("data races between threads", ["--tsan"], 600),
    "release": ("the tests as a release is compiled", ["--release"], 180),
}
ENV = {"scrub": {"BLOOD_RT_SCRUB": "1", "BLOOD_RT_NOCACHE": "1"}, "asan": {"LSAN_OPTIONS": "suppressions=tools/lsan.supp"}}
SANITIZERS = ("asan", "tsan", "ubsan")
NONE = {
    "seeds": "no seeded test", "fuzz": "no test with a tape or made-up arguments that runs on the VM",
    "vm": "every test needs the system", "budget": "no @budget test", "model": "no verify.Model",
    "ubsan": "no C of its own: Blood checks its own arithmetic and bounds",
}
CANNOT = [
    ("a leak of what's kept for the whole run", "`asan` calls lost what LeakSanitizer can't see is held: 147,456 bytes in any program that forks on Blood's thread pool, the toolkit's one text planner, 430 KB, and its table of the characters in each font file, under 2 KB. `tools/lsan.supp` sets aside the five functions that make them and no other"),
    ("proof of a whole program", "Blood 0.0.22 has no `verify` verb. Its prover runs inside every build and leaves a runtime check where it can't prove one (`blood profile --prove` counts them)"),
    ("memory never written", "Blood has no MemorySanitizer. The VM traps on such a read (`empty_read`)"),
    ("undefined behaviour in Blood code", "UBSan sees only C. Blood traps on overflow, bounds, division and shifts in every build"),
    ("races between simulated fibers", "they run on the VM, one at a time, where TSan can't see them"),
]


def save(path, text):
    part = path.with_suffix(".part")
    part.write_text(text)
    part.replace(path)


def manifests():
    """Each package's folder, with its name and the packages it uses."""
    members = re.findall(r'^\s*"([^"]+)",?$', Path("workspace.blood").read_text(), re.M)
    found = {}
    for member in members:
        text = Path(member, "package.blood").read_text()
        found[member] = (re.search(r'\bname:\s*"([^"]+)"', text)[1], set(re.findall(r'Dep\s*\{\s*name:\s*"([^"]+)"', text)))
    return found


def files_of(member, members):
    """A package's own files: not those of a package in a folder of its own inside it."""
    for folder, dirs, names in os.walk(member):
        dirs[:] = sorted(d for d in dirs if d not in (".blood", "bin", "third_party") and str(Path(folder, d)) not in members)
        yield from (Path(folder, name) for name in sorted(names))


def digest_of(member, members):
    """What a piece over `member` depends on: the compiler, the tools, the package and all it uses."""
    used, folders = {member}, {name: folder for folder, (name, _) in members.items()}
    while True:
        more = {folders[dep] for m in used for dep in members[m][1] if dep in folders} - used
        if not more:
            break
        used |= more
    digest = hashlib.sha256(subprocess.check_output(["blood", "-V"]))
    for path in ["tools/test.sh", "tools/cc", "package.lock", *(f for m in sorted(used) for f in files_of(m, members))]:
        digest.update(os.fsencode(path))
        digest.update(Path(path).read_bytes())
    return digest.hexdigest()


def family(root):
    """The processes under `root`, itself first, with the memory each has to itself in bytes."""
    children, own = {}, {}
    for entry in os.scandir("/proc"):
        if not entry.name.isdigit():
            continue
        try:
            stat = Path(entry.path, "stat").read_text()
            status = Path(entry.path, "status").read_text()
        except OSError:
            continue
        children.setdefault(int(stat.rpartition(")")[2].split()[1]), []).append(int(entry.name))
        own[int(entry.name)] = sum(int(n) for n in re.findall(r"^(?:RssAnon|VmSwap):\s*(\d+)", status, re.M)) * 1024
    out, at = [root], 0
    while at < len(out):
        out.extend(children.get(out[at], []))
        at += 1
    return {pid: own.get(pid, 0) for pid in out}


def born(pid):
    """When a process started, which tells it from a later one with its number. None once it has ended."""
    try:
        fields = Path(f"/proc/{pid}/stat").read_text().rpartition(")")[2].split()
    except OSError:
        return None
    return None if fields[0] in "ZX" else fields[19]


def end(process):
    """Ends a command and all it started, and nothing else."""
    started = {pid: born(pid) for pid in family(process.pid)}
    for sign in (signal.SIGTERM, signal.SIGKILL):
        left = [pid for pid, at in started.items() if at and born(pid) == at]
        for pid in left:
            try:
                os.kill(pid, sign)
            except ProcessLookupError:
                pass
        until = time.monotonic() + 10
        while time.monotonic() < until and any(born(pid) == started[pid] for pid in left):
            process.poll()
            time.sleep(0.1)
    process.wait()


def at_work(process):
    """Whether the compiler itself runs yet, and not only the wrapper that waits for a build slot."""
    for pid in family(process.pid):
        try:
            if os.readlink(f"/proc/{pid}/exe").endswith("/blood"):
                return True
        except OSError:
            pass
    return False


def free_gb():
    return int(re.search(r"MemAvailable:\s*(\d+)", Path("/proc/meminfo").read_text())[1]) / 2**20


class Runner:
    def __init__(self, logs, opts, commit=""):
        self.logs, self.opts, self.commit = logs, opts, commit
        self.running, self.lock, self.stopping = {}, threading.Lock(), threading.Event()

    def admit(self, name, expected):
        """Waits until a piece fits in memory beside those at work, which may still grow."""
        while True:
            with self.lock:
                room = free_gb() - sum(max(0, most - now) for most, now in self.running.values()) - expected
                if not self.running or room >= self.opts.leave:
                    self.running[name] = [expected, 0]
                    return
            if self.stopping.wait(0.5):
                raise KeyboardInterrupt

    def run(self, name, args, key, env=None, expected=4):
        """Runs a command within the limits, or gives the receipt of the last time it ran on the same files."""
        out, meta = self.logs / f"{name}.json", self.logs / f"{name}.done"
        asked, limits = [key, args, env or {}], [self.opts.memory, self.opts.minutes]
        if meta.exists() and out.exists():
            done = json.loads(meta.read_text())
            if done["asked"] == asked and (not done["stopped"] or done["limits"] == limits):
                return done, load(out)
        self.admit(name, json.loads(meta.read_text())["gb"] if meta.exists() else expected)
        try:
            return self.run_now(name, args, env, asked, limits, out, meta)
        finally:
            with self.lock:
                del self.running[name]

    def run_now(self, name, args, env, asked, limits, out, meta):
        meta.unlink(missing_ok=True)
        full = {k: v for k, v in os.environ.items() if not k.startswith(("BLOOD_RT_", "BLOOD_TEST_"))}
        full.update({"BLOOD_NO_VERDICT_CACHE": "1", **(env or {})})
        print(f"{name} …", file=sys.stderr, flush=True)
        began, started, peak, stopped = time.monotonic(), None, 0, ""
        with out.open("wb") as stdout, (self.logs / f"{name}.err").open("wb") as stderr:
            process = subprocess.Popen(args, stdout=stdout, stderr=stderr, env=full)
            try:
                while process.poll() is None:
                    if self.stopping.wait(0.5):
                        raise KeyboardInterrupt
                    if started is None and (args[0] == "sh" or at_work(process)):
                        started = time.monotonic()
                    now = sum(family(process.pid).values())
                    peak = max(peak, now)
                    self.running[name][1] = now / 2**30
                    if peak > self.opts.memory * 2**30:
                        stopped = f"stopped: over {self.opts.memory} GB"
                    elif started and time.monotonic() - started > self.opts.minutes * 60:
                        stopped = f"stopped: over {self.opts.minutes} minutes"
                    if stopped:
                        end(process)
            except BaseException:
                end(process)
                raise
        now, doc = time.monotonic(), load(out)
        said = (self.logs / f"{name}.err").read_text(errors="replace").strip().splitlines()
        done = {"asked": asked, "limits": limits, "said": said[-1][:300] if said and not doc else "", "rc": process.returncode, "seconds": round(now - (started or began), 1),
                "waited": round((started or began) - began, 1), "gb": round(peak / 2**30, 1), "stopped": stopped, "commit": self.commit}
        with (self.logs / "commands").open("a") as f:
            print(f"{name}: {done['seconds']}s {done['gb']}GB exit={done['rc']} {stopped}", "" if args[0] == "sh" else shlex.join(args), file=f)
        if stopped or (doc and not dropped(doc)) or args[0] == "sh":
            save(meta, json.dumps(done))
        return done, doc


def dropped(doc):
    """Whether Blood gave up a run because another command in the same folder read other packages."""
    return any("superseded" in r["why"] for r in doc.get("refusals", []))


def load(path):
    try:
        return json.loads(path.read_bytes())
    except ValueError:
        return {}


def marked(member, members, marker):
    """The names of the tests that follow `marker` in the package's test files."""
    names = set()
    for file in files_of(member, members):
        if not file.name.endswith("_tests.blood") or marker not in (text := file.read_text()):
            continue
        active, namespace = False, ""
        for line in text.splitlines():
            active = active or line.startswith(marker)
            if line.startswith("namespace "):
                namespace = line.split()[1].rstrip(";")
            if active and line.startswith('test "'):
                names.add(f"{namespace}.{json.JSONDecoder().raw_decode(line[5:])[0]}")
    return names


def has_c(member, members):
    """Whether C is linked into the package, which its own test programs and tools are not."""
    return any(f.suffix == ".c" and not f.name.endswith("_test.c") and "tools" not in f.parts for f in files_of(member, members))


def eligible(c, check):
    vm = c["fibers"] or (c["tier"] in ("Pure", "TargetPure") and not c["process"])
    if check == "seeds":
        return bool(c["cases"] > 1 or c["tape"] or c["widths"])
    if check == "fuzz":
        return bool(vm and (c["tape"] or c["widths"]))
    if check == "vm":
        return vm
    # A tape and simulated fibers run on the VM alone.
    return check == "test" or not (c["tape"] or c["fibers"])


def row(check, over, result, note="", tests=0, cases=0, done=None, reruns=()):
    done = done or {}
    return {"check": check, "over": over, "tests": tests, "cases": cases, "result": result,
            "seconds": done.get("seconds", 0), "gb": done.get("gb", 0), "commit": done.get("commit", ""), "note": note, "reruns": list(reruns)}


def joined(parts, why):
    """One row for a piece that was run in parts."""
    worst = next(r for r in ("FAIL", "stopped", "part", "refused", "pass") if any(p["result"] == r for p in parts))
    if worst == "refused" and any(p["tests"] for p in parts):
        worst = "part"
    note = "; ".join([f"in {len(parts)} parts, {why}", *(p["note"] for p in parts if p["note"])])
    total = {k: round(sum(p[k] for p in parts), 1) for k in ("seconds", "tests", "cases")}
    return {**parts[0], **total, "gb": max(p["gb"] for p in parts), "result": worst, "note": note,
            "reruns": [r for p in parts for r in p["reruns"]]}


def reason(detail):
    """Why a test stopped, short enough to count by."""
    for known, short in (("VM byte cap", "the VM's 64 MB for a test is spent"), ("value clone nesting limit", "the VM copies values 64 levels deep at most")):
        if known in detail:
            return short
    lines = [l.strip() for l in detail.splitlines() if re.search(r"\w", l)]
    # A sanitizer draws a rule first, and names what it found after its process's number.
    found = next((l for l in lines if re.search(r"(ERROR|WARNING): \w+Sanitizer", l)), lines[0] if lines else "no reason given")
    return re.sub(r"^==\d+==\s*|^blood failure: ", "", found)[:160]


def judge(check, over, expected, doc, done, opts):
    """What a run says about the tests it was asked for. One it says nothing of counts against it."""
    if done["stopped"]:
        return row(check, over, "stopped", done["stopped"], 0, 0, done)
    if not doc:
        # The machine's build queue can turn a command away (75), which says nothing of the code.
        return row(check, over, "not run" if done["rc"] == 75 else "FAIL", done["said"] or f"no receipt (exit {done['rc']})", 0, 0, done)
    if dropped(doc):
        return row(check, over, "not run", "Blood dropped it for another command in the same folder", 0, 0, done)
    seen = {c["name"]: c for c in doc.get("choices", []) if c["name"] in expected}
    wrong, refused, failed, reruns, cases, ran = [], Counter(), {}, [], 0, 0
    if missing := expected - set(seen):
        wrong.append(f"{len(missing)} not run, {min(missing)!r} first")
    if doc.get("listing") or doc.get("omitted") or done["rc"] != doc.get("exit_code"):
        wrong.append(f"an incomplete receipt (exit {done['rc']})")
    if check in SANITIZERS and doc.get("sanitizer") != check:
        wrong.append(f"{check} wasn't on")
    if doc.get("exit_code") and not doc.get("failed") and not doc.get("refused"):
        wrong.append(f"exit {doc['exit_code']} with nothing failed")
    engine = {"vm": "vm", "fuzz": "vm", "release": "release"}.get(check)
    whys = {r["name"]: r["why"] for r in doc.get("refusals", [])}
    if whys.keys() & {"", "selection"}:
        wrong.append(whys.get("") or whys["selection"])
    for name, c in seen.items():
        obs = c["observation"] or {}
        if name in whys or obs.get("stop") == "Gap" or not obs:
            refused[reason(whys.get(name) or obs.get("detail") or c["refusal"])] += 1
            continue
        ran += 1
        cases += obs["ran"]
        want = {"seeds": opts.seeds, "fuzz": opts.fuzz}.get(check, c["cases"])
        if obs["stop"] != "Complete":
            failed[name] = reason(obs["detail"] or obs["stop"])
            if obs.get("rerun"):
                # Blood knows neither the variables a check sets nor what tools/test.sh does for a test to link.
                switches = "".join(f"{k}={v} " for k, v in done.get("asked", (0, 0, ENV.get(check, {})))[2].items())
                reruns.append(switches + obs["rerun"].replace("blood test", "tools/test.sh", 1))
        elif c["cached"] or obs["ran"] != want:
            failed[name] = f"{obs['ran']} of {want} cases" + (", from an earlier run" if c["cached"] else "")
        elif engine and obs["engine"] != engine or check in (*SANITIZERS, "scrub") and obs["engine"] != "native":
            failed[name] = f"ran on {obs['engine']}"
    notes = wrong + [f"`{n}`: {why}" for n, why in failed.items()] + [f"{n} refused: {why}" for why, n in refused.most_common()]
    result = "FAIL" if wrong or failed else "part" if refused and ran else "refused" if refused else "pass"
    return row(check, over, result, "; ".join(notes), ran, cases, done, reruns)


def lint_rows(doc, done, packages, members):
    dead = doc.get("dead", {})
    if done["stopped"] or "findings" not in doc:
        return [row("lint", p, "stopped" if done["stopped"] else "FAIL", done["stopped"] or "no receipt", done=done) for p in packages]
    owner = lambda file: max((m for m in members if file.startswith(m + "/")), key=len, default="")
    notes, errors, unused = {p: Counter() for p in members}, Counter(), {p: [] for p in members}
    for f in doc["findings"]:
        file = f.get("span", {}).get("file", "")
        # A finding about a whole definition has no place, only a name.
        place = owner(file) or max((m for m, (name, _) in members.items() if f["def_name"].startswith(name + ".")), key=lambda m: len(members[m][0]), default="")
        if place:
            notes[place][f["rule"]] += 1
            errors[place] += f.get("severity", "error") not in ("advice", "warning")
    for d in dead.get("dead", []):
        if place := owner(d["file"]):
            unused[place].append(d["name"])
    out = []
    for p in packages:
        said = [f"{n} {kind}" for kind, n in notes[p].most_common()]
        if unused[p]:
            said.append(f"{len(unused[p])} that nothing reaches, `{unused[p][0]}` first")
        vendored = p.startswith(VENDORED)
        out.append(row("lint", p, "FAIL" if errors[p] else "advice" if said else "pass", ", ".join(said) + (" (not Mrow's code)" if said and vendored else ""), done=done))
    return out


def c_script(member):
    """The toolkit's own C tests, which need no window: each under every sanitizer that applies."""
    flags = "-std=c23 -Wall -Wextra -Werror -g -O1 -fno-sanitize-recover=all"
    runs = [f'clang {flags} -fsanitize={s} -I{member} {t} -o "$1/t" -lpthread && "$1/t"'
            for t in sorted(str(f) for f in Path(member).glob("*_test.c")) for s in ("address,undefined", "memory", "thread")]
    return runs


def libraries_kept(runner):
    """A library whose `dlclose` does nothing. What a graphics driver still holds as it's unloaded
    looks lost, and has no name: 2 KB for each window."""
    kept = runner.logs.resolve() / "libkept.so"
    with runner.lock:
        if not kept.exists():
            subprocess.run(["clang", "-shared", "-fPIC", "-xc", "-", "-o", str(kept)], input=b"int dlclose(void *h) { (void)h; return 0; }", check=True)
    return {"LD_PRELOAD": str(kept), "ASAN_OPTIONS": "verify_asan_link_order=0"}


def run_tests(runner, check, over, names, whole, key, part=""):
    """Runs a package's tests under a check. A piece that goes over a limit is run again in halves."""
    _, flags, limit = CHECKS[check]
    opts, env = runner.opts, dict(ENV.get(check, {}))
    if check == "asan":
        env.update(libraries_kept(runner))
        key += hashlib.sha256(Path("tools/lsan.supp").read_bytes()).hexdigest()
    args = ["tools/test.sh", over, *(f.format(seeds=opts.seeds, fuzz=opts.fuzz) for f in flags)]
    if check in ("seeds", "fuzz"):
        # Blood takes no --timeout with a source of cases.
        env["BLOOD_TEST_TIMEOUT_MS"] = str(limit * 1000)
    else:
        args += ["--timeout", str(limit)]
    if part or not whole or check != "test":
        args += ["--exact", *(a for n in names for a in ("-k", n))]
    done, doc = runner.run(f"{check}-{over.replace('/', '-')}{part}", [*args, "--json"], key, env)
    if done["stopped"] and len(names) > 1 and len(part) < (1 if "GB" in done["stopped"] else 2) * 2:
        half = len(names) // 2
        parts = [run_tests(runner, check, over, some, False, key, f"{part}-{n}") for n, some in enumerate((names[:half], names[half:]), 1)]
        return joined(parts, f"as a whole {done['stopped']}")
    return judge(check, over, set(names), doc, done, opts)


def listing(runner, p, key, members):
    """A package's tests, or the run that couldn't say what they are."""
    if not marked(p, members, "test "):
        return [], None
    done, doc = runner.run(f"list-{p.replace('/', '-')}", ["tools/test.sh", p, "--list", "--json"], key)
    # A package that doesn't compile lists nothing, which isn't the same as having no test.
    tests = doc.get("choices") or []
    if not tests:
        return [], done
    # One that doesn't compile has no engine and no arguments, so no check would ask for it.
    if broken := [c for c in tests if c["refusal"]]:
        return [], {**done, "said": f"{len(broken)} don't compile, `{broken[0]['name']}` first: {broken[0]['refusal']}"}
    inner = [m for m in members if m.startswith(p + "/")]
    theirs = set().union(*(marked(m, members, "test ") for m in inner))
    return [c for c in tests if c["name"] not in theirs], None


def workspace_piece(runner, check, packages, members, key):
    if check == "lock":
        before = Path("package.lock").read_bytes()
        done, _ = runner.run("lock", ["sh", "-c", "blood pkg lock --offline >&2"], key)
        same = Path("package.lock").read_bytes() == before
        save(Path("package.lock"), before.decode())
        return [row(check, "workspace", "pass" if same and not done["rc"] else "FAIL", "" if same else "the lock would change", done=done)]
    if check == "check":
        done, doc = runner.run("check", ["blood", "check", *members, "--json"], key)
        ok = not done["rc"] and doc.get("ok") and doc.get("defs", 0) > 0
        return [row(check, "workspace", "pass" if ok else "FAIL", f"{doc.get('defs', 0)} definitions" if ok else done["stopped"] or "refused", done=done)]
    done, doc = runner.run("lint", ["blood", "lint", "--dead", *members, "--json"], key)
    return lint_rows(doc, done, packages, members)


def package_piece(runner, check, p, tests, unlisted, key, members):
    if check == "c":
        if not (runs := c_script(p)):
            return []
        script = 'set -eu; d=$(mktemp -d); trap \'rm -rf "$d"\' EXIT; set -- "$d"\n' + "\n".join(runs)
        done, _ = runner.run(f"c-{p.replace('/', '-')}", ["sh", "-c", script], key)
        return [row(check, p, "FAIL" if done["rc"] else "pass", done["stopped"] or (done["said"] if done["rc"] else ""), len(runs) // 3, len(runs), done)]
    if unlisted:
        return [row(check, p, "FAIL", f"its tests can't be listed: {unlisted['stopped'] or unlisted['said'] or unlisted['rc']}", done=unlisted)]
    if check == "ubsan" and not has_c(p, members):
        return [row(check, p, "n/a", NONE[check])]
    expected = {c["name"] for c in tests if eligible(c, check)}
    if check in ("budget", "model"):
        expected &= marked(p, members, "@budget(") if check == "budget" else marked(p, members, "impl verify.Model")
    if not expected:
        return [row(check, p, "n/a", NONE.get(check, "no test") if tests else "no test")]
    return [run_tests(runner, check, p, sorted(expected), len(expected) == len(tests), key)]


def pieces(runner, packages, checks, members, opts):
    """Every row, as it's found out. `order` is its place in the table."""
    keys = {p: digest_of(p, members) for p in packages}
    every = hashlib.sha256("".join(digest_of(p, members) for p in sorted(members)).encode()).hexdigest()
    pool = ThreadPoolExecutor(opts.jobs)
    try:
        # Checking the lock rewrites it for a moment, so nothing else reads it meanwhile.
        if "lock" in checks:
            yield from ({**r, "order": -1} for r in workspace_piece(runner, "lock", packages, members, every))
        tests = {}
        if any(CHECKS[c][1] is not None for c in checks):
            tests = dict(zip(packages, pool.map(lambda p: listing(runner, p, keys[p], members), packages)))
        plan = []
        for check in checks:
            if check in ("check", "lint"):
                plan.append((0, workspace_piece, (runner, check, packages, members, every)))
            elif check == "release" and not opts.release:
                yield {**row(check, "all", "not run", "takes `--release`: other work shares this machine, and a release build is 25 minutes of processor"), "order": len(CHECKS) * len(PACKAGES)}
            elif check != "lock":
                plan += [(len(tests.get(p, [[]])[0]), package_piece, (runner, check, p, *tests.get(p, ([], None)), keys[p], members)) for p in packages]
        turns = list(range(len(plan)))
        if opts.jobs > 1:
            # Blood drops the tests at work in a folder when a command there reads other packages, as
            # these do. Of the rest the longest go first, or the last one runs alone at the end.
            for i in [i for i in turns if plan[i][1] is workspace_piece]:
                yield from ({**r, "order": i} for r in workspace_piece(*plan[i][2]))
                turns.remove(i)
            turns.sort(key=lambda i: -plan[i][0])
        jobs = {pool.submit(plan[i][1], *plan[i][2]): i for i in turns}
        for job in as_completed(jobs):
            yield from ({**r, "order": jobs[job]} for r in job.result())
    finally:
        runner.stopping.set()
        pool.shutdown(cancel_futures=True)


def commit():
    """What's being checked, so that a table can't be taken for another commit's."""
    said = lambda *args: subprocess.check_output(args, text=True).strip()
    changed = len(said("git", "status", "--porcelain", "--untracked-files=no", ".").splitlines())
    return said("git", "rev-parse", "HEAD")[:12] + (f" and {changed} files changed since" if changed else "")


def about(opts, rows, now):
    version = subprocess.check_output(["blood", "-V"], text=True).splitlines()[0]
    earlier = {}
    for r in rows:
        if r["commit"] and r["commit"] != now:
            earlier.setdefault(r["commit"], []).append(f"{r['check']} {r['over']}")
    from_before = "".join(f"\nRun on commit {c}, and the same here to the byte, with all they use and the compiler: {', '.join(over)}.\n" for c, over in earlier.items())
    return (f"Commit {now}, {version}, {opts.seeds} seeds, {opts.fuzz} searched cases, "
            f"at most {opts.memory:g} GB and {opts.minutes:g} minutes a piece.\n{from_before}\n")


def table(rows, checks):
    """What ran, what didn't, and why, with the rows that say the same about several packages as one."""
    out = ["| check | over | tests | cases | result | s | GB | what failed, was refused or can't run |", "|--|--|--:|--:|--|--:|--:|--|"]
    merged = {}
    for r in rows:
        key = (r["check"], r["result"], r["note"]) if r["result"] == "n/a" else len(merged)
        if key in merged:
            merged[key]["over"] += f", {r['over']}"
        else:
            merged[key] = dict(r)
    for r in merged.values():
        note = r["note"].replace("|", "\\|").replace("\n", " ")
        out.append(f"| {r['check']} | {r['over']} | {r['tests'] or ''} | {r['cases'] or ''} | {r['result']} | {r['seconds'] or ''} | {r['gb'] or ''} | {note} |")
    out += [f"| {what} | all |  |  | can't |  |  | {why} |" for what, why in CANNOT]
    out += ["", *(f"- **{c}**: {CHECKS[c][0]}." for c in checks)]
    if reruns := [f"    {r}" for row in rows for r in row["reruns"]]:
        out += ["", "To see a failure again:", "", *reruns]
    return "\n".join(out) + "\n"


def main():
    parser = argparse.ArgumentParser(prog="tools/verify.sh", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("packages", nargs="*", help="workspace paths, e.g. data pkg/svg")
    parser.add_argument("--only", help="checks to run, of " + ",".join(CHECKS))
    parser.add_argument("--seeds", type=int, default=64, help="seeds for each seeded test (64)")
    parser.add_argument("--fuzz", type=int, default=200, help="candidates for each searched test (200)")
    parser.add_argument("--memory", type=float, default=10, help="GB a piece may take before it's stopped (10)")
    parser.add_argument("--minutes", type=float, default=30, help="minutes a piece may run, its wait for a slot apart (30)")
    parser.add_argument("--jobs", type=int, default=1, help="pieces to run at once, while memory allows (1)")
    parser.add_argument("--leave", type=float, default=10, help="GB of memory to leave free with several at once (10)")
    parser.add_argument("--release", action="store_true", help="run the release check too")
    parser.add_argument("--logs", type=Path, help="folder outside the workspace for the receipts")
    opts = parser.parse_args()
    checks = opts.only.split(",") if opts.only else list(CHECKS)
    members = manifests()
    packages = opts.packages or [p for p in PACKAGES if p in members]
    if unknown := (set(checks) - set(CHECKS)) | (set(packages) - set(members)):
        parser.error("no such check or package: " + ", ".join(sorted(unknown)))
    if min(opts.seeds, opts.fuzz, opts.jobs) < 1 or min(opts.memory, opts.minutes) <= 0:
        parser.error("counts start at 1, and limits are more than nothing")
    base = Path.home() / ".cache/mrow-blood-parity/scratch/verify"
    base.mkdir(parents=True, exist_ok=True)
    logs = opts.logs.resolve() if opts.logs else Path(tempfile.mkdtemp(prefix="run-", dir=base))
    if logs.is_relative_to(Path.cwd()):
        parser.error("choose a folder outside apps/blood")
    logs.mkdir(mode=0o700, parents=True, exist_ok=True)
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    rows, now = [], commit()
    for r in pieces(Runner(logs, opts, now), packages, checks, members, opts):
        rows = sorted([*rows, r], key=lambda r: r["order"])
        if r["result"] != "n/a":
            print(f"{r['check']} {r['over']}: {r['result']} {r['tests']}:{r['cases']} {r['note'][:300]}", file=sys.stderr, flush=True)
        text = about(opts, rows, now) + table(rows, checks)
        save(logs / "results.json", json.dumps(rows, indent=1))
        save(logs / "table.md", text)
    print(text + f"\nReceipts: {logs}")
    return int(any(r["result"] in ("FAIL", "stopped") for r in rows))


if __name__ == "__main__":
    sys.exit(main())
