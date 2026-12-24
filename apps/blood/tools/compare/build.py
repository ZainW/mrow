"""Building both from nothing and after a one-line change, and what comes out.

Each is built in a copy of its commit with caches of its own: this machine's `cargo` may be a wrapper
that shares builds between checkouts, and Blood keeps finished objects for every workspace, so a build
"from nothing" with either in reach is no such thing. Sources are fetched beforehand and not timed.
Both make their graphics library in a build from nothing: Rust as one of its crates, Blood with
tools/setup.sh before the app."""

import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import threading
import time

LINE = "Gathering your reviews…"
PAGE = os.sysconf("SC_PAGE_SIZE")


def out(*args, **more):
    return subprocess.run([str(a) for a in args], check=True, capture_output=True, text=True, **more).stdout


def disk(path):
    """Megabytes on disk, holes and shared names counted once."""
    return round(int(out("du", "-s", "--block-size=1024", path).split()[0]) / 1024, 1) if Path(path).exists() else 0


class Sampler(threading.Thread):
    """The most memory a session's processes held at once, of their own (not files they map)."""

    def __init__(self, session):
        super().__init__(daemon=True)
        self.session, self.most, self.over = session, 0, threading.Event()

    def run(self):
        while not self.over.wait(0.1):
            held = 0
            for p in os.scandir("/proc"):
                if p.name.isdigit():
                    try:
                        with open(f"/proc/{p.name}/stat") as f:
                            if int(f.read().rsplit(")", 1)[1].split()[3]) != self.session:
                                continue
                        with open(f"/proc/{p.name}/statm") as f:
                            size = f.read().split()
                        held += (int(size[1]) - int(size[2])) * PAGE
                    except (OSError, IndexError, ValueError):
                        pass
            self.most = max(self.most, held)


def timed(cmd, cwd, env, log):
    with open(log, "ab") as f:
        begun = time.monotonic()
        p = subprocess.Popen([str(c) for c in cmd], cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=f, stderr=f, start_new_session=True)
        watch = Sampler(p.pid)
        watch.start()
        _, status, used = os.wait4(p.pid, 0)
        wall = time.monotonic() - begun
        watch.over.set()
        watch.join()
    if status:
        raise SystemExit(f"{' '.join(map(str, cmd))} failed: see {log}")
    return {"wall": round(wall, 1), "cpu": round(used.ru_utime + used.ru_stime, 1), "memory_mb": round(watch.most / 1e6)}


class Tree:
    """One app's sources at a commit, and how it's built there."""

    def __init__(self, name, repo, commit, work):
        self.name, self.at, self.caches = name, work / f"tree-{name}", work / f"built-{name}"
        if not self.at.exists():
            out("git", "clone", "-q", "--shared", "--no-checkout", repo, self.at)
        out("git", "-C", self.at, "fetch", "-q", repo, commit)
        out("git", "-C", self.at, "checkout", "-qf", "--detach", commit)
        self.log = work / f"build-{name}.log"
        self.stamp = work / f"built-{name}.commit"
        home = os.environ["HOME"]
        self.env = {"HOME": home, "LANG": "C.UTF-8", "PATH": f"{home}/.cargo/bin:{home}/.blood/bin:/usr/bin"}
        if name == "rust":
            self.dir, self.edits = self.at / "apps/desktop", self.at / "apps/desktop/src/ui/mod.rs"
            self.env |= {"CARGO_TARGET_DIR": str(self.caches), "CARGO_NET_OFFLINE": "true", "RUSTC_WRAPPER": ""}
        else:
            self.dir, self.edits = self.at / "apps/blood", self.at / "apps/blood/app/mod.blood"
            self.env |= {"BLOOD_CACHE_DIR": str(self.caches), "LD_LIBRARY_PATH": "/nonexistent"}
        self.library = None
        assert LINE in self.edits.read_text()
        # What another commit left isn't this one's.
        if not self.stamp.exists() or self.stamp.read_text() != commit:
            for made in ("bin", "dist"):
                shutil.rmtree(self.dir / made, ignore_errors=True)
            self.forget()
            self.stamp.write_text(commit)

    def binary(self, kind):
        return self.caches / {"dev": "debug"}.get(kind, kind) / "mrow" if self.name == "rust" else self.dir / f"bin/{kind}/mrow"

    def forget(self):
        shutil.rmtree(self.caches, ignore_errors=True)
        if self.name == "blood":
            shutil.rmtree(self.dir / ".blood", ignore_errors=True)
            self.library = None
            out("blood", "pkg", "fetch", cwd=self.dir, env=self.env)

    def build(self, kind):
        if self.name == "rust":
            return timed(["cargo", "build", "--locked", *{"release": ["--release"], "perf": ["--profile", "perf", "--features", "profile"]}.get(kind, [])], self.dir, self.env, self.log)
        self.binary(kind).parent.mkdir(parents=True, exist_ok=True)
        # As package-linux.sh builds what ships.
        flags = "--dev" if kind == "dev" else "--release --opt=s"
        library = "" if self.library == kind else "tools/setup.sh && " if kind == "dev" else "tools/setup.sh --small && "
        self.library = kind
        return timed(["sh", "-c", f'{library}blood build app -o "$0" {flags}', self.binary(kind)], self.dir, self.env, self.log)

    def cache(self):
        return disk(self.caches) + (disk(self.dir / ".blood") if self.name == "blood" else 0)

    def edit(self, n):
        """Another word on the page before the queue is there: a change in both apps' own code."""
        text = self.edits.read_text()
        self.edits.write_text(re.sub(re.escape(LINE[:-1]) + r"[ \d]*…", f"{LINE[:-1]} {n}…", text, count=1))


def measure(trees, clean, edits, control, say):
    got = {t.name: {} for t in trees}
    checks = []
    for kind in ("dev", "release"):
        for i in range(clean):
            for t in trees if i % 2 == 0 else trees[::-1]:
                t.forget()
                checks.append(control())
                got[t.name].setdefault(f"{kind}, from nothing", []).append(t.build(kind) | {"cache_mb": t.cache()})
                say(f"{t.name}, {kind}, from nothing: {got[t.name][f'{kind}, from nothing'][-1]}")
        for i in range(edits):
            for t in trees if i % 2 == 0 else trees[::-1]:
                t.edit(i + 1 + (kind == "dev") * 100)
                checks.append(control())
                got[t.name].setdefault(f"{kind}, one line changed", []).append(t.build(kind) | {"cache_mb": t.cache()})
            say(f"{kind}, one line changed, {i + 1}")
    mid = lambda runs, k: round(statistics.median(r[k] for r in runs), 1)
    return {"apps": {n: {what: {k: mid(runs, k) for k in runs[0]} | {"runs": [r["wall"] for r in runs]} for what, runs in v.items()} for n, v in got.items()}, "control_ms": checks}


def sections(binary):
    """Bytes in the file by what they are."""
    kinds = {}
    for m in re.finditer(r"^\s*\[\s*\d+\]\s+(\S+)\s+(\S+)\s+\S+\s+\S+\s+(\S+)", out("readelf", "-SW", binary), re.M):
        name, kind, size = m[1], m[2], int(m[3], 16)
        if kind == "NOBITS":
            continue
        what = ("debug information and symbols" if name.startswith((".debug", ".symtab", ".strtab")) else "code" if name.startswith((".text", ".plt", ".init", ".fini"))
                else "unwinding tables" if name.startswith((".eh_frame", ".gcc_except")) else "constants and embedded files" if ".rodata" in name else "data and relocations")
        kinds[what] = kinds.get(what, 0) + size
    return dict(sorted(kinds.items(), key=lambda k: -k[1]))


def sizes(name, binary, package, work):
    """Of a release build: `binary` as built, `package` the archive people download, if there is one."""
    bare = work / f"{name}.stripped"
    out("strip", "-o", bare, binary)
    needed = re.findall(r"\(NEEDED\).*\[(.+)\]", out("readelf", "-d", binary))
    got = {"binary": binary.stat().st_size, "stripped": bare.stat().st_size, "in_it": sections(bare), "needs": needed}
    bare.unlink()
    if package:
        there = work / f"unpacked-{name}"
        shutil.rmtree(there, ignore_errors=True)
        there.mkdir()
        out("tar", "-xzf", package, "-C", there)
        files = [p for p in there.rglob("*") if p.is_file()]
        got |= {"package": package.stat().st_size, "installed": sum(p.stat().st_size for p in files),
                "installed_files": {str(p.relative_to(there)).split("/", 1)[-1]: p.stat().st_size for p in sorted(files, key=lambda p: -p.stat().st_size)[:12]}}
        shutil.rmtree(there)
    return got
