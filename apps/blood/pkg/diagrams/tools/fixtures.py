"""Check the saved expectations against pinned Rune without updating them."""
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import zlib

scratch = Path.home()/'.cache/mrow-blood-parity/scratch/diagrams'
target = Path(__file__).resolve().parent.parent/'testdata'
files = sorted(target.glob('*.json'))
assert len(files) == 17
for path in files:
    cases = json.loads(path.read_text())
    assert len(cases) == 9
    for i, (src, expected) in enumerate(cases):
        case = scratch/(path.stem+str(i))
        case.write_text(src)
        scene = subprocess.check_output([scratch/'oracle', case, 'dark' if i%2 else 'light'])
        case.with_suffix('.scene').write_bytes(scene)
        if i == 8:
            assert 'sha256:'+hashlib.sha256(scene).hexdigest() == expected, case
        else:
            assert zlib.decompress(base64.b64decode(expected)) == scene, case
    print(path.stem, len(cases))
total = sum(p.stat().st_size for p in files)
print(total, 'bytes')
assert total < 250000
