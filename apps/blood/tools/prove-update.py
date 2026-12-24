#!/usr/bin/env python3
"""Proves the updater on real packages, over HTTPS, without a release or the real key:
    python3 -I tools/prove-update.py WORK_FOLDER [--window | --only-window]

Builds the committed tree twice with tools/package-linux.sh, as it is and as the next version, both
trusting a signing key made up here. A server on this machine then offers the new one, whole and in
every broken way, to an installed copy of the old. It also kills the update at a hundred moments, and
with --window restarts into it from the window (tools/live.sh). Takes about 2 GB of the work folder;
the builds in it are reused.
"""

import hashlib
import http.server
import json
import os
from pathlib import Path
import random
import re
import shutil
import signal
import ssl
import subprocess
import sys
import threading
import time

HERE = Path(__file__).resolve().parents[1]
ROOT = Path(sys.argv[1]).resolve()
ARCH = os.uname().machine
FAILED = []


def run(*args, **more):
    return subprocess.run([str(a) for a in args], check=True, capture_output=True, text=True, **more).stdout


def check(what, ok, said=""):
    print(("ok    " if ok else "FAIL  ") + what + (f": {said}" if said else ""), flush=True)
    if not ok:
        FAILED.append(what)


def make_keys():
    keys = ROOT / "keys"
    if keys.exists():
        return keys
    keys.mkdir(parents=True)
    for who in ("release", "stranger"):
        run("openssl", "genpkey", "-algorithm", "ed25519", "-out", keys / f"{who}.pem")
        public = subprocess.run(["openssl", "pkey", "-in", keys / f"{who}.pem", "-pubout", "-outform", "DER"], check=True, capture_output=True).stdout
        (keys / f"{who}.hex").write_text(public[-32:].hex() + "\n")
    run("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
        "-keyout", keys / "tls.pem", "-out", keys / "tls.crt")
    return keys


def build(keys):
    """The committed tree's package and the next version's. Their versions and archives."""
    commit = run("git", "-C", HERE, "rev-parse", "HEAD").strip()
    top = Path(run("git", "-C", HERE, "rev-parse", "--show-toplevel").strip())
    tree = ROOT / "tree"
    if not tree.exists():
        run("git", "clone", "-q", "--shared", top, tree)
    if run("git", "-C", tree, "log", "-1", "--format=%b").strip() != commit:
        run("git", "-C", tree, "fetch", "-q", "origin", commit)
        run("git", "-C", tree, "checkout", "-qf", "--detach", commit)
        shutil.copy(keys / "release.hex", tree / "apps/desktop/packaging/update-key.hex")
        run("git", "-C", tree, "-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qam", f"another key\n\n{commit}")
        shutil.rmtree(tree / "apps/blood/dist", ignore_errors=True)
    cargo = tree / "apps/desktop/Cargo.toml"
    was = re.search(r'^version = "(.*)"', run("git", "-C", tree, "show", "HEAD:apps/desktop/Cargo.toml"), re.M)[1]
    major, minor, patch = was.split(".")
    made = []
    for version in (was, f"{major}.{minor}.{int(patch) + 1}"):
        archive = tree / f"apps/blood/dist/mrow-blood-{version}-linux-{ARCH}.tar.gz"
        if not archive.exists():
            print(f"building {version}…", flush=True)
            cargo.write_text(re.sub(r'^version = ".*"', f'version = "{version}"', cargo.read_text(), count=1, flags=re.M))
            run("blood", "pkg", "lock", "--offline", cwd=tree / "apps/blood")
            run("tools/package-linux.sh", cwd=tree / "apps/blood")
        made.append((version, archive))
    return made


class Server:
    """Serves `files`, by path. A value of (bytes, length) claims `length` and stops short."""

    def __init__(self, keys):
        outer = self
        self.files = {}

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                body = outer.files.get(self.path)
                if body is None:
                    self.send_error(404)
                    return
                body, length = body if isinstance(body, tuple) else (body, len(body))
                self.send_response(200)
                self.send_header("Content-Length", str(length))
                self.end_headers()
                try:
                    self.wfile.write(body)
                except OSError:
                    pass

            def log_message(self, *_):
                pass

        self.http = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(keys / "tls.crt", keys / "tls.pem")
        self.http.socket = tls.wrap_socket(self.http.socket, server_side=True)
        self.url = f"https://localhost:{self.http.server_port}"
        threading.Thread(target=self.http.serve_forever, daemon=True).start()


def release(url, keys, version, archive, *, signer="release", name=None, key=None, after=None, served=None):
    """What a release's page serves: as the workflow makes it, but for what's asked otherwise."""
    name = name or f"mrow-blood-{version}-linux-{ARCH}.tar.gz"
    assets = {key or f"blood-{version}-linux-{ARCH}": {"url": f"{url}/{name}", "sha256": hashlib.sha256(archive).hexdigest()}}
    latest = json.dumps({"version": version, "notes_url": "https://example.com", "assets": assets}).encode()
    (ROOT / "latest.json").write_bytes(latest)
    signature = subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", keys / f"{signer}.pem", "-in", ROOT / "latest.json"], check=True, capture_output=True).stdout
    return {"/latest.json": after(latest) if after else latest, "/latest.json.sig": signature.hex().encode(), f"/{name}": archive if served is None else served}


class Copy:
    """An installed app, with a home of its own."""

    def __init__(self, name, archive, server, keys):
        self.home = ROOT / "home" / name
        shutil.rmtree(self.home, ignore_errors=True)
        self.app = self.home / ".local/lib/mrow-blood"
        self.app.parent.mkdir(parents=True)
        run("tar", "-xzf", archive, "-C", self.home)
        (self.home / f"mrow-blood-linux-{ARCH}/bin").rename(self.app)
        self.link = self.home / ".local/bin/mrow-blood"
        self.link.parent.mkdir()
        self.link.symlink_to("../lib/mrow-blood/mrow-blood")
        self.env = {"HOME": str(self.home), "PATH": "/usr/bin", "LANG": "C.UTF-8", "MROW_UPDATE_FEED": server.url, "CURL_CA_BUNDLE": str(keys / "tls.crt")}

    def says(self):
        return run(self.link, "--version", env={}).strip().removeprefix("mrow ")

    def update(self):
        p = subprocess.run([self.link, "--update"], env=self.env, capture_output=True, text=True)
        return p.returncode, (p.stdout + p.stderr).strip().replace("\n", " / ")

    def left(self):
        """What an update that ended badly mustn't leave."""
        return [str(p.relative_to(self.home)) for p in [*self.app.parent.glob(".*"), *(self.home / ".cache/mrow-blood/updates").glob("*")]]


def digest(folder):
    said = hashlib.sha256()
    for p in sorted(folder.rglob("*")):
        said.update(f"{p.relative_to(folder)} {p.lstat().st_mode:o}\n".encode())
        if p.is_file():
            said.update(p.read_bytes())
    return said.hexdigest()


def refusals(old, new, server, keys):
    (was, archive), (version, fresh) = old, new
    body = fresh.read_bytes()
    flipped = bytearray(body)
    flipped[len(body) // 2] ^= 1
    offer = lambda **odd: release(server.url, keys, version, body, **odd)
    broken = {
        "signed by someone else": offer(signer="stranger"),
        "its manifest changed after signing": offer(after=lambda m: m.replace(version.encode(), b"9.9.9")),
        "no signature": {k: v for k, v in offer().items() if not k.endswith(".sig")},
        "the Rust app's archive, by its name": offer(name=f"mrow-{version}-linux-{ARCH}.tar.gz", key=f"linux-{ARCH}"),
        "the Rust app's archive, under this app's entry": offer(name=f"mrow-{version}-linux-{ARCH}.tar.gz"),
        "a download that stops short": offer(served=(body[: len(body) // 2], len(body))),
        "a file cut short": offer(served=body[: len(body) // 2]),
        "one bit changed": offer(served=bytes(flipped)),
        "signed, but with half an archive": release(server.url, keys, version, body[: len(body) // 2]),
        "an older version": release(server.url, keys, "0.0.1", body),
    }
    copy = Copy("refusals", archive, server, keys)
    whole = digest(copy.app)
    for what, files in broken.items():
        server.files = files
        code, said = copy.update()
        same = digest(copy.app) == whole and copy.says() == was and not copy.left()
        check(what, same and (code == 0) == (what == "an older version"), said)
    server.files = {}
    check("nothing published", copy.update()[0] == 1 and digest(copy.app) == whole)
    server.files = offer()
    code, said = copy.update()
    check("then the real one", code == 0 and copy.says() == version, said)
    check("which is what the package holds", digest(copy.app) == digest(Copy("fresh", fresh, server, keys).app))
    check("and has nothing newer", copy.update()[0] == 0 and copy.says() == version)


def kills(old, new, server, keys, times=100):
    (was, archive), (version, fresh) = old, new
    server.files = release(server.url, keys, version, fresh.read_bytes())
    copy = Copy("kills", archive, server, keys)
    kept = ROOT / "home/kept"
    shutil.rmtree(kept, ignore_errors=True)
    shutil.copytree(copy.app, kept)
    whole = {digest(copy.app): was, digest(Copy("fresh", fresh, server, keys).app): version}
    begun = time.time()
    copy.update()
    lasts = time.time() - begun
    ended, bad, copying = {was: 0, version: 0}, [], 0
    rng = random.Random(1)
    for i in range(times):
        shutil.rmtree(copy.app)
        shutil.copytree(kept, copy.app)
        shutil.rmtree(copy.app.parent / ".mrow-blood.incoming", ignore_errors=True)
        p = subprocess.Popen([copy.link, "--update"], env=copy.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        if i % 2:
            while p.poll() is None and not (copy.app.parent / ".mrow-blood.incoming").exists():
                time.sleep(0.0005)
            time.sleep(rng.random() * 0.12)
        else:
            time.sleep(rng.random() * lasts)
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        p.wait()
        copying += (copy.app.parent / ".mrow-blood.incoming").exists()
        now = whole.get(digest(copy.app))
        if now is None or copy.says() != now:
            bad.append(i)
        else:
            ended[now] += 1
    check(f"killed {times} times, always a whole app", not bad, f"{ended}, {copying} with a copy left beside it; broken {bad}")
    code, said = copy.update()
    check("and the next try works", code == 0 and copy.says() == version, said)


def window(old, new, server, keys):
    (was, archive), (version, fresh) = old, new
    server.files = release(server.url, keys, version, fresh.read_bytes())
    copy = Copy("window", archive, server, keys)
    out = ROOT / "window"
    shutil.rmtree(out, ignore_errors=True)
    at = f"{copy.app}/mrow-blood"
    running = lambda: [int(p.name) for p in Path("/proc").iterdir() if p.name.isdigit() and os.path.exists(p / "exe") and os.readlink(p / "exe").startswith(at)]
    forge = ROOT / "forge"
    forge.mkdir(exist_ok=True)
    for tool in ("gh", "glab"):
        (forge / tool).write_text("#!/bin/sh\nexit 1\n")
        (forge / tool).chmod(0o755)
    p = subprocess.Popen([HERE / "tools/live.sh", "--bin", copy.link, "--forge", forge, "--read-only", "--out", out, "--env", f"MROW_UPDATE_FEED={server.url}", "--env", f"CURL_CA_BUNDLE={keys / 'tls.crt'}"],
                         stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, text=True)
    tell = lambda s: (p.stdin.write(s + "\n"), p.stdin.flush())
    updates = out / "cache/mrow-blood/updates" / version
    for _ in range(600):
        if updates.exists():
            break
        time.sleep(0.1)
    before = running()
    tell("wait 2"), tell("shot ready"), tell("wait 1")
    time.sleep(4)
    check("the window finds and unpacks it by itself", updates.exists() and copy.says() == was)
    tell("click 237 797")
    time.sleep(6)
    after = running()
    check("a press on Restart puts it in place", copy.says() == version)
    check("and the new one runs in the old one's place", len(after) == 1 and not set(after) & set(before), f"{before} → {after}")
    check("which clears up after it", not list(copy.app.parent.glob(".*")) and not updates.exists())
    tell("shot restarted")
    p.stdin.close()
    p.wait()
    time.sleep(1)
    for pid in running():
        os.kill(pid, signal.SIGTERM)


def main():
    ROOT.mkdir(parents=True, exist_ok=True)
    keys = make_keys()
    old, new = build(keys)
    print(f"{old[0]} → {new[0]}", flush=True)
    server = Server(keys)
    if "--only-window" not in sys.argv:
        refusals(old, new, server, keys)
        kills(old, new, server, keys)
    if {"--window", "--only-window"} & set(sys.argv):
        window(old, new, server, keys)
    print("all good" if not FAILED else f"{len(FAILED)} failed: {FAILED}")
    sys.exit(bool(FAILED))


main()
