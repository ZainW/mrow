"""From apps/blood: python -I app/components/comments.py [gallery-binary]

Without a binary, build and capture the pinned Rust app in scratch first.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import parity

ROOT = parity.CACHE / "scratch/fixtures/comments"
CASES = {
    "overview": "Stream one batch at a time and keep the export cursor on the replica.\n\n## Review guide\n- `web/src/exports.ts` — Start with the client: it asks for one batch at a time\n- `src/export/job.rs` — Check how the job resumes",
    "headings": "# Batch\n\n## Replica\n\n### Cursor\n\n#### Fourth\n\n##### Fifth\n\n###### Sixth",
    "code": "Check `key` and `the cursor` again. `count`.",
    "strong": "**Check** the *same* ~~old~~ ***ledger*** and **`status`**.",
    "link": "[Open `rows`](docs/rows.md) and [read more](https://example.org).",
    "marks": "Review !214 or #33 with @robin. Leave `!88` alone.",
    "breaks": "One line\nand another.  \nA forced break.\n\nLast paragraph.",
    "escapes": r"\*literal\* &amp; `café` &lt; 12 &gt; 2",
    **{k: f"> [!{k}]\n> Check the **last** batch." for k in ("NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION")},
    "quote": "> Plain quote.\n>\n> Another paragraph.\n\nEnd.",
    "nested-quote": "> One\n>\n> > Deeper\n>\n> Three",
    "quote-list": "> - One\n> - Two\n\nAfter.",
    "list": "- Alpha\n- Bravo\n- Charlie",
    "ordered": "9. First\n10. Second\n11. Third",
    "tasks": "- [x] Check batches\n- [ ] Return counts",
    "nested": "- One\n  - Two\n    - Three\n- Four",
    "loose": "- First\n\n  Next paragraph\n\n- Last",
    "rule": "Before\n\n---\n\nAfter",
    "table": "| Batch | Rows read | Held for |\n| :--- | ---: | :---: |\n| First | 5,000 | 40 ms |\n| Last | 312 | 9 ms |",
    "wide": "| Key | Description |\n| --- | --- |\n| `job` | " + "Inspect this job again. " * 6 + "|",
    "rust": "```rust\nfn read() -> usize {\n    42\n}\n```",
    "diff": "```diff\n-    count = 1;\n+    count = 2;\n```",
    "indent": "Before\n\n    plain line\n    continued\n\nAfter",
    "long-code": "```ts\nconst long = '" + "word " * 27 + "';\n```",
    "folded": "<details><summary>Logs</summary>\n\nRead later.\n\n</details>",
    "expanded": "<details open><summary>Logs</summary>\n\nRead `here`.\n\n</details>",
    "deep": "<details open><summary>Logs</summary>\n\n<details open><summary>Job</summary>\n\nStarted.\n\n</details>\n\n</details>",
    "image": "![Export progress](https://example.org/status.png)",
    "mermaid": "```mermaid\nsequenceDiagram\n    Queue->>Replica: read batch\n```",
    "fallback": "```mermaid\nunsupported diagram\n```",
    "math": "Compare $a+b$ and $b+a$.",
    "unicode": "Élodie, München, Καλημέρα and a combining é.",
    "adjacent": "`a``b` and `x`/`y`, `z`!",
    "wrap": "Check the next **batch** and the `cursor` for a stable sort order. " * 4,
    "url": "Read <https://example.org/docs> and send <person@example.org>.",
    "mixed": "## Steps\n\n1. Check `rows`.\n2. Push.\n\n> Ready?\n\nYes.",
}

INJECT = '''
    if let Ok(cases) = std::env::var("MROW_COMMENTS") {
        let mut sheet = col().w_full().fill(p.paper);
        for (i, source) in serde_json::from_str::<Vec<String>>(&cases).unwrap().iter().enumerate() {
            let doc = markdown::Doc {
                key: &format!("case{i}"), source, base: Some("https://example.org/team/ledger".into()),
                forge: crate::data::forge::Forge::Gitlab, size: 16.0, serif: true, streaming: false,
                in_thread: true, secondary: false,
            };
            sheet = sheet.child(col().key(format!("slot{i}")).w(640.0).h(300.0)
                .child(markdown::markdown(s, p, k, doc)));
        }
        return sheet;
    }
'''


def rust():
    dest = ROOT / "desktop"
    shutil.copytree("../desktop", dest, dirs_exist_ok=True, ignore=shutil.ignore_patterns("target", "dist"))
    path = dest / "src/ui/mod.rs"
    line = "    let (p, k) = (&look.p, &*look.k);"
    source = path.read_text()
    assert line in source
    path.write_text(source.replace(line, line + INJECT, 1))
    with (dest / "Cargo.toml").open("a") as manifest:
        manifest.write('\n[[bin]]\nname = "comment-sheet"\npath = "src/main.rs"\n')
    subprocess.run(["cargo", "build", "--locked", "--offline", "--bin", "comment-sheet"],
                   cwd=dest, env=dict(os.environ, CARGO_TARGET_DIR=str(parity.CACHE)), check=True)


def run(theme, binary):
    out = ROOT / theme
    out.mkdir(exist_ok=True)
    for start in range(0, len(CASES), 8):
        keys = list(CASES)[start:start + 8]
        cases = [CASES[k] for k in keys]
        ref = out / f"ref{start}.png"
        got = out / f"got{start}.png"
        if not binary:
            subprocess.run([parity.CACHE / "debug/comment-sheet", "--scene", "discussion", "--size", "640x2400",
                            "--theme", theme, "--snap", ref, "--tree", ref.with_suffix(".json")], check=True,
                           env=dict(os.environ, MROW_COMMENTS=json.dumps(cases)))
            continue
        subprocess.run([binary, got, "comments", theme, *cases], check=True)
        for i, key in enumerate(keys):
            for src, suffix in [(ref, "ref"), (got, "got")]:
                subprocess.run([parity.MAGICK, src, "-crop", f"1280x600+0+{600*i}", "+repage",
                                out / f"{key}-{suffix}.png"], check=True)
            score = parity.pixels(out / f"{key}-ref.png", out / f"{key}-got.png", out / f"{key}.png", 8)
            print(f"{theme} {key:14} {score['mean']:.3f} {score['off']:.2%}")


if __name__ == "__main__":
    ROOT.mkdir(parents=True, exist_ok=True)
    if len(sys.argv) == 1:
        rust()
    for theme in ("light", "dark"):
        run(theme, sys.argv[1] if len(sys.argv) > 1 else None)
