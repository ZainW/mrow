#!/usr/bin/env python3
"""Compare the pictures the port draws with the Rust app's own.

    python3 -I tools/pictures.py              draw them with both and score them
    python3 -I tools/pictures.py --write      and write the figures data's tests go by
    python3 -I tools/pictures.py --look neon  one drawing: Rust's, Blood's, and where they differ

The drawings are of data/fixtures/svg/*.svg, at one and two pixels to their own, and go to
~/.cache/mrow-blood-parity/svg/{rust,blood}. The animated files are made by
data/images_motion_tests.blood and go to ~/.cache/mrow-blood-parity/svg/motion. No picture goes in
the repo: data's tests know the drawings by figures (rust.txt) and the frames by hashes (rune.txt).
"""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
BLOOD = HERE.parent
DESKTOP = BLOOD.parent / "desktop"
FIXTURES = BLOOD / "data/fixtures"
OUT = Path.home() / ".cache/mrow-blood-parity/svg"
MOST_APART_PER_10K = 30


def rune():
    """Builds main.rs with the Rune the Rust app is built with; the program."""
    said = re.search(r'^rune = \{ git = "([^"]+)", rev = "([^"]+)"', (DESKTOP / "Cargo.toml").read_text(), re.M)
    git, rev = said.groups()
    crate = OUT / "crate"
    (crate / "src").mkdir(parents=True, exist_ok=True)
    needs = "".join(f'{name} = {{ git = "{git}", rev = "{rev}" }}\n' for name in ("rune-image", "rune-codecs", "rune-webp"))
    features = '[features]\ndefault = ["gif", "webp", "png"]\ngif = []\nwebp = []\npng = []\n'
    (crate / "Cargo.toml").write_text(
        f'[package]\nname = "pictures"\nversion = "0.0.0"\nedition = "2024"\n[workspace]\n{features}[lints.rust]\nunexpected_cfgs = "allow"\n[dependencies]\n{needs}')
    for name in ("rust-toolchain.toml", "Cargo.lock"):
        shutil.copy(DESKTOP / name, crate / name)
    (crate / "src/main.rs").write_text("fn main() {}\n")
    about = json.loads(subprocess.run(["cargo", "metadata", "--format-version=1"], cwd=crate, check=True, stdout=subprocess.PIPE).stdout)
    source = next(Path(p["manifest_path"]).parent for p in about["packages"] if p["name"] == "rune-image")
    (crate / "src/main.rs").write_text((HERE / "pictures/main.rs").read_text().replace("@RUNE@", str(source)))
    subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=crate, check=True)
    return Path(about["target_directory"]) / "release/pictures"


def fresh(name):
    folder = OUT / name
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    return folder


def blood(folder, test):
    """Has one of data's tests write what it makes to `folder`."""
    env = dict(os.environ, MROW_PICTURES=str(folder), BLOOD_NO_VERDICT_CACHE="1")
    done = subprocess.run([HERE / "test.sh", f"data.images.{test}"], env=env, capture_output=True, text=True)
    if not any(folder.iterdir()):
        sys.exit(f"Blood wrote nothing:\n{done.stdout[-2000:]}{done.stderr[-2000:]}")


def look(name):
    for scale in (1, 2):
        shown = []
        for who in ("rust", "blood"):
            file = OUT / who / f"{name}@{scale}.rgba"
            raw = file.read_bytes()
            w, h = (int.from_bytes(raw[at:at + 4], "little") for at in (0, 4))
            png = file.with_suffix(".png")
            subprocess.run(["magick", "-size", f"{w}x{h}", "-depth", "8", "rgba:-", png], input=raw[8:], check=True)
            shown.append(png)
        out = OUT / f"{name}@{scale}.png"
        subprocess.run(["magick", *shown, "(", *shown, "-compose", "difference", "-composite", "-alpha", "off", "-auto-level", ")",
                        "-filter", "point", "-resize", f"{400 // scale}%", "+append", out], check=True)
        print(out)


def main():
    ask = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ask.add_argument("--write", action="store_true", help="write rust.txt and rune.txt")
    ask.add_argument("--look", metavar="NAME", help="draw one side by side, as PNG in the cache")
    args = ask.parse_args()
    if args.look:
        return look(args.look)

    program = rune()
    say = lambda *a: subprocess.run([program, *a], check=True, stdout=subprocess.PIPE, text=True).stdout
    theirs, ours, motion = fresh("rust"), fresh("blood"), fresh("motion")
    say("draw", FIXTURES / "svg", theirs)
    blood(ours, "SVGs look as they do in the Rust app")
    blood(motion, "animated pictures play as they do in the Rust app, frame for frame")

    scores = dict(line.split(" ", 1) for line in say("score", theirs, ours).splitlines())
    wrong = {name: said for name, said in scores.items() if not said.isdigit() or int(said) > MOST_APART_PER_10K}
    good = sorted(((int(said), name) for name, said in scores.items() if name not in wrong), reverse=True)
    print(f"{len(scores)} drawings; of 10,000 pixels, the most apart:")
    for apart, name in good[:5]:
        print(f"  {name:26} {apart}")
    for name, said in wrong.items():
        print(f"  {name:26} {said}  APART")
    if wrong:
        return 1

    told = {FIXTURES / "svg/rust.txt": say("figures", theirs, ours), FIXTURES / "motion/rune.txt": say("motion", motion)}
    for file, text in told.items():
        if file.exists() and file.read_text() == text:
            continue
        if args.write:
            file.write_text(text)
        print(f"{file.relative_to(BLOOD)} {'written' if args.write else 'is out of date: run with --write'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
