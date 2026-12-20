//! Explicit, read-only comparisons of two pinned commits. All Git and parser work runs on a worker.
use super::models::FileDiff;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    pub id: String,
    pub from: String,
    pub to: String,
}

impl Range {
    pub fn label(&self) -> String {
        format!("{} → {}", self.from.chars().take(8).collect::<String>(), self.to.chars().take(8).collect::<String>())
    }
}

const BUDGET: usize = 12_000_000;
const TOO_LARGE: &str = "This comparison exceeds the 12 MB analysis budget.";
const UNREADABLE: &str = "Couldn’t read both revisions. Fetch them in your local clone and try again.";

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    run_git(dir, args, None, BUDGET)
}

fn run_git(dir: &Path, args: &[&str], input: Option<&[u8]>, cap: usize) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args(args)
        .env("PATH", super::paths::child_path())
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match super::cli::run_capped(&mut cmd, input, Duration::from_secs(15), cap) {
        Ok((_, _, _, true)) => Err(TOO_LARGE.into()),
        Ok((Some(status), out, _, false)) if status.success() => Ok(out),
        Ok((None, ..)) => Err("Git timed out. Try again with a smaller comparison.".into()),
        _ => Err(UNREADABLE.into()),
    }
}

#[derive(Default)]
pub struct Comparison {
    pub files: Vec<FileDiff>,
    pub notes: BTreeMap<String, Vec<Note>>,
    pub skipped: usize,
}

pub struct Note {
    pub label: String,
    pub path: String,
    pub line: Option<i64>,
    pub caller: bool,
}

/// `git diff --raw -z --no-renames` gives one header and one literal path per file.
/// Only object IDs go through cat-file's line protocol: paths can contain newlines.
struct Change<'a> {
    path: &'a str,
    blobs: [Option<&'a str>; 2],
    type_change: bool,
}

fn changes(raw: &[u8]) -> Result<Vec<Change<'_>>, String> {
    let raw = std::str::from_utf8(raw).map_err(|_| "This comparison contains a non-UTF-8 path.")?;
    let mut fields = raw.split_terminator('\0');
    let mut changes = Vec::new();
    while let Some(header) = fields.next() {
        if changes.len() == 100 {
            return Err("This comparison touches over 100 files. Choose a closer checkpoint.".into());
        }
        let mut parts = header.strip_prefix(':').ok_or(UNREADABLE)?.split_ascii_whitespace();
        let modes = [parts.next().ok_or(UNREADABLE)?, parts.next().ok_or(UNREADABLE)?];
        let mut blobs = [None; 2];
        for (mode, blob) in modes.into_iter().zip(&mut blobs) {
            let id = parts.next().ok_or(UNREADABLE)?;
            // Absent sides and submodule commits have no blob in this repository.
            if !matches!(mode, "000000" | "160000") {
                *blob = Some(id);
            }
        }
        let type_change = parts.next().ok_or(UNREADABLE)? == "T";
        changes.push(Change { path: fields.next().ok_or(UNREADABLE)?, blobs, type_change });
    }
    Ok(changes)
}

pub fn compare(dir: &Path, range: &Range) -> Result<Comparison, String> {
    for sha in [&range.from, &range.to] {
        if !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Missing a complete commit ID. Refresh the request.".into());
        }
    }
    let raw = git(dir, &["diff", "--raw", "--no-abbrev", "-z", "--no-renames", "--no-ext-diff", "--no-textconv", "--no-color", &range.from, &range.to, "--"])?;
    let changes = changes(&raw)?;
    if changes.is_empty() {
        return Ok(Comparison::default());
    }
    let started = Instant::now();
    let patches =
        git(dir, &["diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--no-color", "--submodule=short", "--unified=3", &range.from, &range.to, "--"])?;
    let patch_bytes = patches.len();
    let mut report = Report::default();
    let sources = report.patches(changes, &patches)?;
    drop(patches);
    if !sources.is_empty() {
        parse_sources(dir, &mut report, sources, patch_bytes, started)?;
    }
    Ok(report.finish())
}

struct Source<'a> {
    path: &'a str,
    side: usize,
    id: &'a str,
    lang: tree_sitter::Language,
    patch_end: usize,
}

impl Report {
    fn patches<'a>(&mut self, changes: Vec<Change<'a>>, patches: &[u8]) -> Result<Vec<Source<'a>>, String> {
        // Only headers start this way: every hunk line has a prefix. Git emits a deletion
        // and an addition for a type change, both belonging to the same raw record.
        let header = b"\ndiff --git ";
        let mut ends = patches.windows(header.len()).enumerate().filter_map(|(i, w)| (w == header).then_some(i + 1)).chain([patches.len()]);
        let mut start = 0;
        let mut sources = Vec::new();
        for change in changes {
            let end = ends.nth(usize::from(change.type_change)).ok_or(UNREADABLE)?;
            let patch = &patches[start..end];
            if !patch.starts_with(b"diff --git ") {
                return Err(UNREADABLE.into());
            }
            start = end;
            self.patch(change.path, &String::from_utf8_lossy(patch))?;
            if self.hunks > 200 {
                return Err("More than 200 hunks. Choose a closer checkpoint.".into());
            }
            if let Some(lang) = language(change.path) {
                for (side, id) in change.blobs.into_iter().enumerate() {
                    let Some(id) = id else { continue };
                    sources.push(Source { path: change.path, side, id, lang: lang.clone(), patch_end: end });
                }
            }
        }
        if ends.next().is_some() {
            return Err(UNREADABLE.into());
        }
        Ok(sources)
    }
}

fn parse_sources(dir: &Path, report: &mut Report, sources: Vec<Source<'_>>, patch_bytes: usize, started: Instant) -> Result<(), String> {
    let ids: String = sources.iter().map(|s| format!("{}\n", s.id)).collect();
    let sizes = run_git(dir, &["cat-file", "--batch-check=%(objectsize)"], Some(ids.as_bytes()), BUDGET)?;
    let mut sizes = std::str::from_utf8(&sizes).map_err(|_| UNREADABLE)?.lines();
    let mut requests = String::new();
    let mut selected = Vec::new();
    let mut bytes = 0;
    let mut response_bytes = 0;
    for source in sources {
        let len = sizes.next().and_then(|s| s.parse::<usize>().ok()).ok_or(UNREADABLE)?;
        // Charge each patch before its two blobs, in the same order as the review.
        if len > 1_000_000 || len + bytes + source.patch_end > BUDGET {
            report.skipped += 1;
            continue;
        }
        bytes += len;
        requests.push_str(source.id);
        requests.push('\n');
        let header = format!("{} blob {len}\n", source.id);
        response_bytes += header.len() + len + 1;
        selected.push((source, header, len));
    }
    if bytes + patch_bytes > BUDGET {
        return Err(TOO_LARGE.into());
    }
    if selected.is_empty() {
        return Ok(());
    }
    // The default batch response is "<id> blob <size>\n<bytes>\n" per request.
    let data = run_git(dir, &["cat-file", "--batch", "--buffer"], Some(requests.as_bytes()), response_bytes)?;
    let mut rest = data.as_slice();
    let mut blobs = Vec::new();
    for (source, header, len) in selected {
        let (blob, tail) = rest.strip_prefix(header.as_bytes()).and_then(|r| r.split_at_checked(len)).ok_or(UNREADABLE)?;
        rest = tail.strip_prefix(b"\n").ok_or(UNREADABLE)?;
        match std::str::from_utf8(blob) {
            Ok(text) => blobs.push((source, text)),
            Err(_) => report.skipped += 1,
        }
    }
    if !rest.is_empty() {
        return Err(UNREADABLE.into());
    }
    report.parse_blobs(&blobs, started)
}

const FUNCTIONS: usize = 10_000;
const CALLS: usize = 25_000;

fn language(path: &str) -> Option<tree_sitter::Language> {
    Some(match path.rsplit_once('.')?.1 {
        "rs" => tree_sitter_rust::LANGUAGE.into(),
        "ts" | "mts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
        "js" | "jsx" | "mjs" => tree_sitter_javascript::LANGUAGE.into(),
        _ => return None,
    })
}

#[derive(Default)]
struct Report {
    hunks: usize,
    functions: [Vec<Function>; 2],
    calls: Vec<(String, Location)>,
    skipped: usize,
    files: Vec<FileDiff>,
}

struct Function {
    name: String,
    body: [u8; 32],
    code: [u8; 32],
    substantial: bool,
    source: Location,
}

struct Location {
    file: String,
    line: i64,
}
impl Report {
    fn parse_blobs(&mut self, blobs: &[(Source<'_>, &str)], started: Instant) -> Result<(), String> {
        let workers = std::thread::available_parallelism().map_or(1, usize::from).min(6);
        let mut serial = workers == 1;
        // Bound the number of partial reports in memory. Merge in Git order, not completion order.
        for batch in blobs.chunks(12) {
            if started.elapsed() > Duration::from_secs(45) {
                return Err("Local comparison took too long. Choose a closer checkpoint.".into());
            }
            if serial || batch.len() == 1 {
                for (source, text) in batch {
                    self.parse(source.side, source.path, text, &source.lang);
                }
                continue;
            }
            let parts = super::cli::parallel_map(batch, workers, |(source, text)| {
                let mut part = Report::default();
                part.parse(source.side, source.path, text, &source.lang);
                part
            });
            for ((source, text), mut part) in batch.iter().zip(parts) {
                let side = source.side;
                // At either global limit, traversal order decides which declarations and calls fit.
                serial |= self.functions[side].len() + part.functions[side].len() >= FUNCTIONS || self.calls.len() + part.calls.len() >= CALLS;
                if serial {
                    self.parse(side, source.path, text, &source.lang);
                } else {
                    self.functions[side].append(&mut part.functions[side]);
                    self.calls.append(&mut part.calls);
                    self.skipped += part.skipped;
                }
            }
        }
        Ok(())
    }

    fn patch(&mut self, path: &str, patch: &str) -> Result<(), String> {
        if patch.lines().any(|line| line.len() > 16_384) {
            return Err("A patch line exceeds 16 KB. Inspect this range in Git.".into());
        }
        let diff = patch.lines().skip_while(|l| !l.starts_with("@@ ")).collect::<Vec<_>>().join("\n");
        self.hunks += diff.lines().filter(|l| l.starts_with("@@ ")).count();
        let mode = patch.lines().nth(1).unwrap_or("");
        self.files.push(
            FileDiff {
                old_path: path.into(),
                new_path: path.into(),
                diff,
                new_file: mode.starts_with("new file mode "),
                deleted_file: mode.starts_with("deleted file mode "),
                renamed_file: false,
                collapsed: false,
                too_large: false,
                generated_file: false,
                lines: vec![],
                added: 0,
                removed: 0,
                digest: 0,
            }
            .prepared(),
        );
        Ok(())
    }

    fn parse(&mut self, side: usize, path: &str, text: &str, language: &tree_sitter::Language) {
        use rune_sha::sha256;
        let mut parser = tree_sitter::Parser::new();
        if parser.set_language(language).is_err() {
            self.skipped += 1;
            return;
        }
        let Some(tree) = parser.parse(text, None) else {
            self.skipped += 1;
            return;
        };
        if tree.root_node().has_error() {
            self.skipped += 1;
        }
        let mut stack = vec![tree.root_node()];
        while let Some(node) = stack.pop() {
            if self.functions[side].len() >= FUNCTIONS || self.calls.len() >= CALLS {
                self.skipped += 1;
                break;
            }
            let mut cursor = node.walk();
            stack.extend(node.named_children(&mut cursor));
            if node.has_error() {
                continue;
            }
            match node.kind() {
                "function_item" | "function_declaration" | "method_definition" | "generator_function_declaration" => {
                    let (Some(name), Some(body)) = (node.child_by_field_name("name"), node.child_by_field_name("body")) else { continue };
                    let code = &text[node.byte_range()];
                    self.functions[side].push(Function {
                        name: text[name.byte_range()].into(),
                        body: sha256(&text.as_bytes()[body.byte_range()]),
                        code: sha256(code.as_bytes()),
                        substantial: body.byte_range().len() > 4,
                        source: Location { file: path.into(), line: node.start_position().row as i64 + 1 },
                    });
                }
                "call_expression" if side == 1 => {
                    let Some(fun) = node.child_by_field_name("function") else { continue };
                    let target = fun
                        .child_by_field_name("field")
                        .or_else(|| fun.child_by_field_name("property"))
                        .or_else(|| fun.child_by_field_name("name"))
                        .unwrap_or(fun);
                    if !matches!(target.kind(), "identifier" | "field_identifier" | "property_identifier") {
                        continue;
                    }
                    self.calls.push((text[target.byte_range()].into(), Location { file: path.into(), line: node.start_position().row as i64 + 1 }));
                }
                _ => {}
            }
        }
    }

    fn finish(self) -> Comparison {
        let [old, new] = self.functions;
        let mut result = Comparison { files: self.files, skipped: self.skipped, ..Default::default() };
        let mut touched = BTreeMap::<String, BTreeSet<String>>::new();
        let mut matched = BTreeSet::new();
        let mut by_name = BTreeMap::new();
        let mut by_body = BTreeMap::new();
        for (i, f) in old.iter().enumerate() {
            by_name.entry((&f.source.file, &f.name)).or_insert_with(Vec::new).push(i);
            by_body.entry(&f.body).or_insert_with(Vec::new).push(i);
        }
        // Reserve same-name declarations before pairing a unique body across files.
        let mut pairs = vec![None; new.len()];
        for (i, f) in new.iter().enumerate() {
            if let Some(indices) = by_name.get(&(&f.source.file, &f.name))
                && let Some(&j) =
                    indices.iter().find(|j| !matched.contains(*j) && old[**j].code == f.code).or_else(|| indices.iter().find(|j| !matched.contains(*j)))
            {
                matched.insert(j);
                pairs[i] = Some(j);
            }
        }
        let mut new_bodies = BTreeMap::new();
        for f in &new {
            *new_bodies.entry(&f.body).or_insert(0) += 1;
        }
        for (i, f) in new.iter().enumerate() {
            let previous = pairs[i].or_else(|| {
                let candidates = by_body.get(&f.body)?;
                (f.substantial && candidates.len() == 1 && new_bodies[&f.body] == 1 && matched.insert(candidates[0])).then_some(candidates[0])
            });
            let (change, title) = match previous.map(|j| &old[j]) {
                Some(was) if was.code == f.code && was.source.file == f.source.file => continue,
                Some(was) if was.name != f.name || was.source.file != f.source.file => (
                    "Changed",
                    if was.source.file == f.source.file {
                        format!("{} → {}", was.name, f.name)
                    } else {
                        format!("{} · {} → {} · {}", was.source.file, was.name, f.source.file, f.name)
                    },
                ),
                Some(_) => ("Changed", f.name.clone()),
                None => ("Added", f.name.clone()),
            };
            if let Some(j) = previous {
                let was = &old[j];
                touched.entry(was.name.clone()).or_default().insert(f.source.file.clone());
            }
            touched.entry(f.name.clone()).or_default().insert(f.source.file.clone());
            result.notes.entry(f.source.file.clone()).or_default().push(Note {
                label: format!("{change} {title}"),
                path: f.source.file.clone(),
                line: Some(f.source.line),
                caller: false,
            });
        }
        for (_, f) in old.iter().enumerate().filter(|(i, _)| !matched.contains(i)) {
            touched.entry(f.name.clone()).or_default().insert(f.source.file.clone());
            result.notes.entry(f.source.file.clone()).or_default().push(Note {
                label: format!("Removed {}", f.name),
                path: f.source.file.clone(),
                line: None,
                caller: false,
            });
        }
        for (name, source) in self.calls {
            let Some(targets) = touched.get(&name) else { continue };
            if targets.len() != 1 {
                result.skipped += 1;
                continue;
            }
            let path = targets.first().unwrap();
            result.notes.entry(path.clone()).or_default().push(Note {
                label: format!("{name} called from {}:{}", source.file, source.line),
                path: source.file,
                line: Some(source.line),
                caller: true,
            });
        }
        result
    }
}

/// Fictional comparison for Rune's offline scenes.
pub fn sample() -> Comparison {
    let mut report = Report::default();
    for (path, start, patch) in [
        (
            "src/export/job.rs",
            17,
            "@@ -17,4 +17,4 @@\n pub fn batch_size(limit: usize) -> usize {\n     // Keep the replica responsive.\n-    limit.min(500)\n+    limit.clamp(1, 2000)\n }",
        ),
        ("src/export/cursor.rs", 8, "@@ -8,3 +8,3 @@\n-fn next_page(id: u64) -> u64 {\n+fn advance(id: u64) -> u64 {\n     id + 1\n }"),
        ("tests/export_paging.rs", 1, "@@ -0,0 +1,4 @@\n+fn empty_batch() {\n+    let size = batch_size(0);\n+    assert_eq!(size, 1);\n+}"),
    ] {
        report.patch(path, patch).unwrap();
        let lang = language(path).unwrap();
        // Derive both blobs from the hunk so source links use the displayed line numbers.
        for (side, omit) in ['+', '-'].into_iter().enumerate() {
            let mut blob = "\n".repeat(start - 1);
            for line in patch.lines().skip(1).filter(|line| !line.starts_with(omit)) {
                blob.push_str(&line[1..]);
                blob.push('\n');
            }
            report.parse(side, path, &blob, &lang);
        }
    }
    report.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mrow-analysis-{}-{}", std::process::id(), chrono::Utc::now().timestamp_nanos_opt().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        git(&dir, &["init", "-q"]).unwrap();
        dir
    }

    fn commit(dir: &Path) -> String {
        git(dir, &["add", "-A"]).unwrap();
        commit_index(dir)
    }

    fn commit_index(dir: &Path) -> String {
        git(dir, &["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "Fixture"]).unwrap();
        String::from_utf8(git(dir, &["rev-parse", "HEAD"]).unwrap()).unwrap().trim().to_string()
    }

    #[test]
    #[ignore = "a measurement: run it on an optimized build with --nocapture"]
    fn time_checkpoint_comparison() {
        let dir = repository();
        let revision = |limit| {
            for i in 0..24 {
                let mut source = format!("pub fn batch_{i}(n: usize) -> usize {{\n    n.min({limit})\n}}\n");
                for j in 0..20 {
                    source += &format!("fn read_{j}(n: usize) -> usize {{\n    n + {j}\n}}\n");
                }
                source += &format!("fn run() {{ batch_{i}(10); }}\n");
                std::fs::write(dir.join(format!("job_{i}.rs")), source).unwrap();
            }
            commit(&dir)
        };
        let range = Range { id: "test".into(), from: revision(100), to: revision(200) };
        let start = Instant::now();
        let result = compare(&dir, &range).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(result.skipped, 0);
        assert_eq!(result.files.len(), 24);
        for i in 0..24 {
            let path = format!("job_{i}.rs");
            let file = result.files.iter().find(|file| file.path() == path).unwrap();
            assert!(file.diff.contains("-    n.min(100)\n+    n.min(200)"));
            let notes = &result.notes[&path];
            assert_eq!(notes.len(), 2);
            assert_eq!(notes[0].label, format!("Changed batch_{i}"));
            assert_eq!(notes[1].label, format!("batch_{i} called from {path}:64"));
        }
        eprintln!("24 files, 48 notes: {:.2} ms", elapsed.as_secs_f64() * 1e3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn compares_committed_blobs_and_ignores_dirty_worktree() {
        let dir = repository();
        std::fs::write(dir.join("old.rs"), "pub fn load(x: i32) -> i32 { x + 10 }\n").unwrap();
        let from = commit(&dir);
        std::fs::remove_file(dir.join("old.rs")).unwrap();
        std::fs::write(dir.join("new file.rs"), "pub fn fetch(x: i32) -> i32 { x + 10 }\n").unwrap();
        std::fs::write(dir.join("caller.rs"), "fn test() { fetch(1); }\n").unwrap();
        std::fs::write(dir.join("api.ts"), "export function setup() { return 42; }\n").unwrap();
        let to = commit(&dir);
        std::fs::write(dir.join("caller.rs"), "uncommitted").unwrap();
        let mut range = Range { id: "test".into(), from, to };
        let result = compare(&dir, &range).unwrap();
        assert_eq!(result.files.len(), 4);
        assert!(result.notes.values().flatten().any(|c| c.label.contains("old.rs · load → new file.rs · fetch")));
        assert!(result.notes.values().flatten().any(|c| c.label == "Added setup"));
        assert_eq!(result.notes["new file.rs"][1].label, "fetch called from caller.rs:1");
        assert_eq!(std::fs::read_to_string(dir.join("caller.rs")).unwrap(), "uncommitted");
        range.from = range.to.clone();
        assert!(compare(&dir, &range).unwrap().files.is_empty());
        range.from = "--help".into();
        assert!(compare(&dir, &range).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn source_replaced_by_a_submodule_keeps_the_regular_side_and_other_files() {
        let dir = repository();
        std::fs::write(dir.join("vendor.ts"), "export function vendor() { return 42; }\n").unwrap();
        let from = commit(&dir);
        std::fs::write(dir.join("worker.rs"), "fn work() {}\n").unwrap();
        git(&dir, &["add", "worker.rs"]).unwrap();
        // A submodule's commit need not exist in the parent repository.
        let external = "a".repeat(from.len());
        git(&dir, &["update-index", "--cacheinfo", "160000", &external, "vendor.ts"]).unwrap();
        let to = commit_index(&dir);
        let mut range = Range { id: "test".into(), from, to };
        for (vendor, worker) in [("Removed vendor", "Added work"), ("Added vendor", "Removed work")] {
            let result = compare(&dir, &range).unwrap();
            assert_eq!(result.files.len(), 2);
            assert!(result.files.iter().any(|f| f.path() == "vendor.ts" && f.diff.contains("Subproject commit")));
            assert_eq!(result.notes["vendor.ts"][0].label, vendor);
            assert_eq!(result.notes["worker.rs"][0].label, worker);
            std::mem::swap(&mut range.from, &mut range.to);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeps_patches_and_blobs_with_their_paths_across_skipped_files() {
        let dir = repository();
        let path = "a\nliteral [1].rs";
        let large = "// unchanged\n".repeat(80_000);
        std::fs::write(dir.join(path), "fn count() -> usize { 1 }\n").unwrap();
        std::fs::write(dir.join("big.rs"), format!("{large}fn before() {{}}\n")).unwrap();
        std::fs::write(dir.join("link"), "old\n").unwrap();
        let from = commit(&dir);
        std::fs::write(dir.join(path), "fn count() -> usize { 2 }").unwrap();
        std::fs::write(dir.join("big.rs"), format!("{large}fn after() {{}}\n")).unwrap();
        std::fs::write(dir.join("binary.ts"), b"\0\xff\n").unwrap();
        std::fs::remove_file(dir.join("link")).unwrap();
        std::os::unix::fs::symlink(path, dir.join("link")).unwrap();
        std::fs::write(dir.join("patch.txt"), "diff --git a/x b/x\n").unwrap();
        std::fs::write(dir.join("run.rs"), "fn run() { count(); }\n").unwrap();
        let to = commit(&dir);
        let result = compare(&dir, &Range { id: "test".into(), from, to }).unwrap();
        assert_eq!(result.files.len(), 6);
        let file = |name| result.files.iter().find(|file| file.path() == name).unwrap();
        assert!(file(path).diff.contains("+fn count() -> usize { 2 }"));
        assert!(file("big.rs").diff.contains("+fn after()"));
        assert!(file("binary.ts").diff.is_empty());
        assert!(file("patch.txt").diff.contains("+diff --git a/x b/x"));
        assert!(file("run.rs").new_file);
        assert_eq!(result.skipped, 3);
        assert_eq!(result.notes[path][0].label, "Changed count");
        assert_eq!(result.notes[path][1].label, "count called from run.rs:1");
        assert_eq!(result.notes["run.rs"][0].label, "Added run");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn call_limit_applies_in_file_order_even_when_parsed_together() {
        let mut report = Report::default();
        report.calls.resize_with(CALLS - 2, || (String::new(), Location { file: String::new(), line: 1 }));
        let source = |path| Source { path, side: 1, id: "", lang: language(path).unwrap(), patch_end: 0 };
        let blobs =
            [(source("first.rs"), "fn a() { first(); }"), (source("second.rs"), "fn b() { second(); second(); }"), (source("third.rs"), "fn c() { third(); }")];
        report.parse_blobs(&blobs, Instant::now()).unwrap();
        assert_eq!(report.calls.len(), CALLS);
        assert_eq!(report.calls[CALLS - 2].0, "first");
        assert_eq!(report.calls[CALLS - 1].0, "second");
        assert_eq!(report.skipped, 2);
        assert_eq!(report.functions[1].len(), 2);
    }

    #[test]
    fn separates_hunks_and_preserves_both_line_numbers() {
        let mut report = Report::default();
        report.patch("a.ts", "@@ -1 +1 @@\n-a\n+b\n@@ -99 +100 @@\n-old\n+new\n").unwrap();
        assert_eq!(report.hunks, 2);
        let lines = &report.files[0].lines[4..];
        assert_eq!((lines[0].old_number, lines[1].new_number), (Some(99), Some(100)));
    }
}
