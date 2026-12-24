"""Time the same scenes with the offline Rust oracle and the release Blood package."""
import json
import os
import shutil
import statistics
import subprocess
from pathlib import Path

root = Path(__file__).resolve().parent.parent
scratch = Path.home()/'.cache/mrow-blood-parity/scratch/diagrams'
bench = scratch/'bench'
bench.mkdir(exist_ok=True)
for path in bench.rglob('*.blood'):
    if path.is_file() and '.blood' not in path.parts:
        path.unlink()
for path in root.rglob('*.blood'):
    if path.name.endswith('_tests.blood') and path.name != 'oracle_tests.blood':
        continue
    dst = bench/path.relative_to(root)
    dst.parent.mkdir(exist_ok=True, parents=True)
    shutil.copy(path, dst)
shutil.copy(root/'tools/timing.blood.in',bench/'timing_tests.blood')
cases = {}
for path in sorted((root/'testdata').glob('*.json')):
    rows = json.loads(path.read_text())
    cases[path.stem+'-small'] = rows[0][0]
    cases[path.stem+'-large'] = rows[8][0]
cases['flowchart-small'] = 'flowchart LR\nSeed --> Leaf'
cases['sequence-small'] = 'sequenceDiagram\nA->>B: Tea?'
cases['pie-small'] = 'pie\n"Red":1\n"Green":2'
assert len(cases) == 34
for name,src in cases.items():
    path = bench/name
    path.write_text(src)
    scene = subprocess.check_output([scratch/'oracle',path])
    assert b'\np' in scene and b'\nl' in scene
    path.with_suffix('.scene').write_bytes(scene)
(bench/'cases').write_text('\n'.join(cases))
env = dict(os.environ, BLOOD_NO_VERDICT_CACHE='1', BLOOD_CC=str(root.parents[1]/'tools/cc'))
results = {key: [] for key in cases}
for _ in range(5):
    (bench/'times').unlink(missing_ok=True)
    subprocess.run(['blood','test','--release'],cwd=bench,env=env,check=True)
    rows = (bench/'times').read_text().splitlines()
    for i,name in enumerate(cases):
        rust = subprocess.check_output([scratch/'oracle',bench/name,'time'],text=True).splitlines()
        for j in range(2):
            key,blood = rows[2*i+j].split()
            assert key == name
            results[name].append((int(blood), int(rust[j].split()[0])))
print('nanoseconds: median and range of 5 batch medians (25 samples each)')
for name,rows in results.items():
    for j,mode in enumerate(['layout','total']):
        blood,rust = zip(*rows[j::2])
        def report(v):
            return f'{statistics.median(v)} ({min(v)}..{max(v)})'
        ratio = statistics.median(blood)/statistics.median(rust)
        print(name,mode,'Blood',report(blood),'Rust',report(rust),f'{ratio:.2f}x')
