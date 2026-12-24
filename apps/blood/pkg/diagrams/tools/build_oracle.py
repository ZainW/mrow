"""Build the offline native reference with a fixed text measurer."""
import os
import re
import subprocess
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
root = Path(sys.argv[1]).resolve()
assert subprocess.check_output(['git', '-C', root, 'rev-parse', 'HEAD'], text=True).strip() == 'ebedb253f7053833a1dc6d0c00513977654bf944'
scratch = Path.home()/'.cache/mrow-blood-parity/scratch/diagrams'
scratch.mkdir(parents=True, exist_ok=True)
os.chdir(scratch)
src = root/'crates/rune-mermaid/src'

def read(name):
    return (src/name).read_text()

def write(name, text):
    path = Path(name)
    path.parent.mkdir(exist_ok=True, parents=True)
    path.write_text(text)

for group in ['graph', 'layout', 'chart', 'sequence', 'canvas']:
    for file in (src/group).rglob('*.rs'):
        if 'test' in file.stem:
            continue
        if group == 'canvas' and file.stem not in 'builder code cut geometry hover ink model parts shape'.split():
            continue
        if file.stem == 'steady':
            continue
        s = file.read_text()
        if file.stem == 'builder':
            s = re.sub(r'    #\[cfg\(all\(target_arch.*?\n    \}\n', '', s, flags=re.S)
            s = re.sub(r'    #\[cfg\(not\(all\(target_arch.*\n', '', s)
        if file.stem == 'layered':
            s = re.sub(r'    #\[cfg\(all\(target_arch.*?\n    \}\n', '', s, flags=re.S)
        if file.stem == 'shape':
            # Mrow uses the polygon outlines. Analytic GPU paths are opt-in.
            s = re.sub(r'let curve = \|\| \{.*?\n    \};', 'let curve = || None;', s, flags=re.S)
            s = re.sub(r'paint\.analytic_fills\.then\(.*?\);', 'None;', s)
        write(file.relative_to(src), s)
write('layout/steady.rs', '''
pub(crate) use crate::steady_mem::SteadyMemo as Memo;
pub(crate) fn layout<T>(_: &[String], place: impl FnOnce(Option<&Memo>) -> Option<(T, Memo)>) -> Option<T> {
    place(None).map(|p| p.0)
}
pub(crate) fn turned() -> bool { false }
pub(crate) fn set_turned(_: bool) {}
pub(crate) fn origin(b: [f32; 4], _: bool) -> [f32; 2] { [b[0], b[1]] }
''')
write('canvas/mod.rs', '\n'.join(line for line in read('canvas/mod.rs').splitlines()
      if not line.startswith('#[cfg') and not re.search(r'mod (curves|drawing|fences|scene|scenes|svg);', line)))
for name in ['parser', 'error', 'syntax', 'header', 'sheet', 'style', 'steady_mem']:
    write(name+'.rs', read(name+'.rs'))
motion = read('../../rune-motion/src/value.rs')
write('rune_motion.rs', motion[motion.index('const PREMUL_ALPHA_EPS'):].split('impl Animatable for Color')[0])
color = read('../../rune-core/src/color.rs').split('impl rune_motion::Animatable')[0]
write('color.rs', color.replace('use rune_motion::', 'use crate::rune_motion::'))
lib = read('lib.rs')
scene = lib[lib.index('pub(crate) fn try_scene('):]
scene = scene.replace('let layered =', 'lay_out(&parsed,paint,hover)\n}\nfn lay_out(parsed:&Parsed,paint:&DiagramStyle,hover:Option<(Hover,Color)>)->Result<Scene,MermaidError>{\n    let layered =')
scene = scene.replace('diagram: parsed.kind,', 'diagram: parsed.kind.clone(),').replace('with_title(parsed.title)', 'with_title(parsed.title.clone())')
base = (here/'native.rs').read_text()
flags = ['rustup', 'run', '1.99.1', 'rustc', '--edition=2024', '-Awarnings', '-Cpanic=abort', '-Ccodegen-units=1', 'main.rs']
tok = read('../../rune-core/src/tok.rs')
theme = tok[tok.index('pub fn theme(dark:'):].split('\n}')[0] + '\n}'
fields = ['bg','card','text','text_secondary','separator']
theme = '\n'.join(line for line in theme.splitlines() if ':' not in line or 'fn theme' in line or line.strip().split(':')[0] in fields)
neutral = lib[lib.index('    pub fn neutral(dark:'):].split('\n}')[0]
neutral = neutral.replace('tok::theme', 'theme').replace('rune::shape::PathBudget::DEFAULT','shape::PathBudget').replace('TextStyle::new(13.0, 400.0).lh(18.0)','TextStyle{size:13.,weight:400.,line_height:18.,italic:false}')
palette = '\nuse color::oklcha;\nstruct Theme {' + ','.join(k+':Color' for k in fields) + '}\n' + theme + '\nimpl DiagramStyle {\n' + neutral + '\n}\n'
layout_only = scene[scene.index('fn lay_out('):]
write('main.rs', base + '\n' + lib[lib.index('pub(crate) fn try_scene('):] + layout_only + palette + (here/'oracle.rs').read_text())
subprocess.run(flags+['-O','-o','oracle'],check=True)
