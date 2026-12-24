#!/usr/bin/env python3
"""What the library behind webgpu.h costs the app, call by call, with one app and several libraries:
    python3 -I tools/compare/gpu.py [--rounds N] OUT BINARY NAME=LIBRARY.so …

BINARY must load `libwgpu_native.so` (an app built after a plain tools/setup.sh). Each run is a
window on a desktop nobody sees (session.py): it starts, a long diff is scrolled inline and then
side by side, and every call goes through gpu_count.c. The libraries take turns. Instructions are
those outside the kernel, the driver's among them; other work on the machine doesn't change them, as
it does milliseconds. A frame is one that was presented."""

import json
import os
from pathlib import Path
import re
import shutil
import statistics
import struct
import subprocess
import sys
import time

sys.dont_write_bytecode = True
sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[1])]
import forge  # noqa: E402
import live  # noqa: E402
from session import Session, stop, wait_for  # noqa: E402

HERE = Path(__file__).resolve().parents[2]
UI = HERE / "pkg/ui/linux"
START = {"instance": ["wgpuCreateInstance"], "surface": ["wgpuInstanceCreateSurface", "wgpuSurfaceGetCapabilities", "wgpuSurfaceConfigure"],
         "adapter": ["wgpuInstanceRequestAdapter", "wgpuAdapterGetInfo"], "device": ["wgpuAdapterRequestDevice", "wgpuDeviceGetQueue"],
         "shader": ["wgpuDeviceCreateShaderModule"], "pipelines": ["wgpuDeviceCreateRenderPipeline"]}
WAITS = ["wgpuSurfaceGetCurrentTexture", "wgpuSurfacePresent"]


def functions():
    """The functions the renderer calls: name, what it gives, its parameters and their names."""
    used = sorted(set(re.findall(r"\bwgpu[A-Z]\w*(?=\()", (UI / "wgpu_linux.c").read_text())))
    headers = "".join((UI / f"third_party/wgpu/include/webgpu/{h}.h").read_text() for h in ("webgpu", "wgpu"))
    for name in used:
        m = re.search(rf"^(?:WGPU_EXPORT )?([\w ]+?\*?) ?{name}\((.*?)\)(?: WGPU_FUNCTION_ATTRIBUTE)?;", headers, re.M)
        params = m[2].replace("WGPU_NULLABLE ", "")
        yield name, m[1].strip(), params, ", ".join(re.search(r"(\w+)$", p.strip())[1] for p in params.split(","))


def shim(work):
    names = []
    with open(work / "gpu_calls.h", "w") as out:
        for i, (name, ret, params, args) in enumerate(functions()):
            names.append(name)
            out.write(f"CALL_VOID({i}, {name}, ({params}), ({args}))\n" if ret == "void" else f"CALL({i}, {ret}, {name}, ({params}), ({args}))\n")
    (work / "shim").mkdir(exist_ok=True)
    subprocess.run(["cc", "-O2", "-shared", "-fPIC", "-w", f"-I{work}", f"-I{UI}/third_party/wgpu/include", "-o", work / "shim/libwgpu_native.so", HERE / "tools/compare/gpu_count.c"], check=True)
    return names


def read(path, names):
    raw = path.read_bytes()
    return {n: struct.unpack_from("<5Q", raw, i * 40) for i, n in enumerate(names)}


def minus(b, a):
    return {n: tuple(x - y for x, y in zip(b[n], a[n])) for n in b}


def of_frames(spent):
    """Thousands of instructions and cycles, page faults and microseconds a presented frame, by function."""
    frames = spent["wgpuSurfacePresent"][0]
    return {"frames": frames, "calls": round(sum(v[0] for v in spent.values()) / frames, 1), "kinstr": sum(v[1] for v in spent.values()) / frames / 1e3,
            "kcycles": sum(v[2] for v in spent.values()) / frames / 1e3, "faults": sum(v[3] for v in spent.values()) / frames,
            "us": sum(v[4] for n, v in spent.items() if n not in WAITS) / frames / 1e3,
            "by": {n: [round(v[0] / frames, 2), v[1] / frames / 1e3, v[2] / frames / 1e3, v[3] / frames, v[4] / frames / 1e3] for n, v in spent.items() if v[0]}}


def sitting(session, app, home, made, counts, names, shots):
    counts.unlink(missing_ok=True)
    run = live.Running(session, app, home, made)
    wait_for(lambda: run.pictures(), 40)
    time.sleep(1.5)
    run.settle()
    out = {"start": read(counts, names)}
    for _ in range(14):
        session.seat.key("ctrl", "alt", "]")
        time.sleep(0.2)
    session.seat.key("ctrl", "alt", "2")
    time.sleep(1)
    run.settle()
    session.seat.move(900, 500)
    session.seat.move(900, 600)
    for view in ("inline", "split"):
        if view == "split":
            # Unified by default; the next two are each a turn of the same command.
            for _ in range(2):
                session.seat.key("ctrl", "shift", "p")
                time.sleep(0.4)
                for c in "cycle":
                    session.seat.key(c)
                time.sleep(0.4)
                session.seat.key("Return")
                time.sleep(1)
            run.settle()
        if shots:
            session.shot(session.work / f"{app.name}-{view}.png")
        before, cpu = read(counts, names), run.cpu()
        live.steps(run, [lambda: session.seat.notch(1)] * 100 + [lambda: session.seat.notch(-1)] * 80, 0.03)
        out[view] = of_frames(minus(read(counts, names), before)) | {"cpu_ms": run.cpu() - cpu}
        out[view]["cpu_ms"] = round(out[view]["cpu_ms"] / out[view]["frames"], 3)
    stop(run.p)
    return out


def main():
    args = sys.argv[1:]
    rounds = int(args.pop(args.index("--rounds") + 1)) if "--rounds" in args else 5
    args = [a for a in args if a != "--rounds"]
    work, binary = Path(args[0]).resolve(), Path(args[1]).resolve()
    work.mkdir(parents=True, exist_ok=True)
    libraries = {n: str(Path(p).resolve()) for n, _, p in (a.partition("=") for a in args[2:])}
    names = shim(work)
    made = work / "forge"
    forge.write(made)
    got = {n: [] for n in libraries}
    with Session(work) as session:
        app = live.App("app", binary, "mrow-blood", str(work / "shim"))
        for i in range(rounds + 1):
            for n in list(libraries)[:: 1 if i % 2 == 0 else -1]:
                counts = work / f"{n}.counts"
                session.env |= {"GPU_COUNT_REAL": libraries[n], "GPU_COUNT_OUT": str(counts)}
                one = sitting(session, app, work / f"home-{n}", made, counts, names, i == 0)
                # The first of each fills the driver's cache.
                if i:
                    got[n].append(one)
            print(f"round {i}", flush=True)
    (work / "gpu.json").write_text(json.dumps(got))
    shutil.rmtree(made, ignore_errors=True)
    show(got)


def show(got):
    mid = lambda xs: statistics.median(xs)
    span = lambda xs: f"{mid(xs):9.1f} ({min(xs):.1f} to {max(xs):.1f})"
    for part, fs in START.items():
        for k, unit, by in ((1, "Minstr", 1e6), (4, "ms", 1e6)):
            print(f"start {part:10} {unit:7}", *(f"{n} {span([sum(s['start'][f][k] for f in fs) / by for s in runs])}" for n, runs in got.items()), sep="  ")
    for view in ("inline", "split"):
        for k in ("frames", "calls", "kinstr", "kcycles", "faults", "us", "cpu_ms"):
            print(f"{view} {k:8}", *(f"{n} {span([s[view][k] for s in runs])}" for n, runs in got.items()), sep="  ")
        first = next(iter(got.values()))
        rank = sorted(first[0][view]["by"], key=lambda f: -max(mid([s[view]["by"].get(f, [0] * 5)[1] for s in runs]) for runs in got.values()))
        for f in rank[:22]:
            of = lambda runs, i: mid([s[view]["by"].get(f, [0] * 5)[i] for s in runs])
            print(f"  {f:38}", *(f"{n} {of(runs, 0):5.1f} calls {of(runs, 1):7.2f} ki {of(runs, 2):7.2f} kc {of(runs, 3):5.1f} faults {of(runs, 4):6.1f} us" for n, runs in got.items()), sep="  ")


if __name__ == "__main__":
    main()
