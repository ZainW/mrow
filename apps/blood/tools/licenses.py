#!/usr/bin/env python3
"""Writes packaging/linux/THIRD-PARTY.txt: the licences of what's in the Linux package that isn't
Mrow's own. Run it when Blood, bgpu, a grammar or a vendored package changes:
    python3 -I tools/licenses.py BLOOD_CHECKOUT [WGPU_NATIVE_CHECKOUT]
The second is only for a release with wgpu-native in place of bgpu (tools/setup.sh). It's
gfx-rs/wgpu-native at the commit in tools/wgpu.sh, after `cargo fetch --locked`: its library has some
fifty crates built in, and its own release names none of them.
"""

import json
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-linux-gnu"


def texts(folder, spdx=""):
    """The licence files of a crate: the MIT one alone where it's offered."""
    found = sorted(p for p in folder.iterdir() if re.match(r"(?i)(licen[sc]e|copying|notice|copyright)", p.name) and p.is_file())
    offered = " AND " not in spdx and "MIT" in spdx
    mit = [p for p in found if "mit" in p.name.lower()] if offered else []
    return [p.read_text(errors="replace").strip() for p in (mit or found)]


def crates(checkout):
    run = ["cargo", "metadata", "--locked", "--offline", "--format-version", "1", "--filter-platform", TARGET]
    meta = json.loads(subprocess.run(run, cwd=checkout, check=True, capture_output=True, text=True).stdout)
    tree = subprocess.run(["cargo", "tree", "--locked", "--offline", "--no-default-features", "--features", "wgsl,vulkan", "-e", "normal", "--target", TARGET, "--prefix", "none", "-f", "{p}"],
                          cwd=checkout, check=True, capture_output=True, text=True).stdout
    used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    for p in sorted(meta["packages"], key=lambda p: p["name"]):
        if (p["name"], "v" + p["version"]) in used:
            yield f"{p['name']} {p['version']}", p["license"] or "", Path(p["manifest_path"]).parent


def add_wgpu_native(sections, checkout):
    missing, same = [], {}
    for name, spdx, folder in crates(checkout):
        said = texts(folder, spdx)
        if not said:
            missing.append(f"{name} ({spdx})")
        for text in said:
            same.setdefault(re.sub(r"\s+", " ", text), (text, []))[1].append(f"{name} ({spdx})")
    for text, names in same.values():
        sections.append(("In wgpu-native: " + ", ".join(names), [text]))
    missing.append("the Rust standard library (MIT OR Apache-2.0), by the Rust Project's contributors")
    if missing:
        sections.append(("In wgpu-native, with no licence file of their own", ["\n".join(missing)]))
    return missing


def main():
    blood, *wgpu = (Path(a).resolve() for a in sys.argv[1:3])
    lock = (HERE / "../desktop/Cargo.lock").read_text()
    registry = next((Path.home() / ".cargo/registry/src").iterdir())
    sections = [("Blood, its standard library and packages", [(blood / n).read_text() for n in ("LICENSE", "THIRD-PARTY-NOTICES.md", "UNICODE-LICENSE.txt")]),
                ("Highlights (pkg/highlights)", [(HERE / "pkg/highlights/LICENSE.md").read_text()]),
                ("spell (pkg/spell)", [(HERE / "pkg/spell/LICENSE").read_text()])]
    if not wgpu:
        sections.append(("bgpu (pkg/bgpu)", [(HERE / "pkg/bgpu" / n).read_text() for n in ("LICENSE", "THIRD-PARTY-NOTICES.md")]))
    for name in ("tree-sitter", "tree-sitter-rust", "tree-sitter-typescript", "tree-sitter-javascript"):
        version = re.search(rf'name = "{name}"\nversion = "([^"]+)"', lock)[1]
        folder = registry / f"{name}-{version}"
        sections.append((f"{name} {version}", texts(folder)))
    headers = {}
    for p in sorted((HERE / "pkg/ui/linux/third_party").glob("*-protocol.c")):
        said = re.search(r"/\*.*?\*/", p.read_text(), re.S)[0]
        said = "\n".join(re.sub(r"^\s*\*? ?", "", line.strip("/*")) for line in said.splitlines()).strip()
        if "opyright" in said:
            headers.setdefault(said, []).append(p.name.removesuffix("-protocol.c"))
    for said, names in headers.items():
        sections.append(("Wayland protocols: " + ", ".join(names), [said]))

    missing = add_wgpu_native(sections, wgpu[0]) if wgpu else []

    bar = "=" * 80
    out = ["What Mrow for Linux is built with and ships, and under what terms. The fonts' licences are the",
           "OFL files beside this one."]
    for title, parts in sections:
        out += ["", bar, title, bar, ""] + [p.strip() + "\n" for p in parts]
    (HERE / "packaging/linux/THIRD-PARTY.txt").write_text("\n".join(out))
    print(len(sections), "sections; no file:", missing)


main()
