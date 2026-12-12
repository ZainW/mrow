//! Explicit, read-only comparisons of two pinned commits. All Git and parser work runs on a worker.
use super::models::FileDiff;
use super::shape::Kind;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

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

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args(args)
        .env("PATH", super::paths::child_path())
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match super::cli::run_within(&mut cmd, None, Duration::from_secs(15)) {
        Ok((Some(status), out, _)) if status.success() => Ok(out),
        Ok((None, ..)) => Err("Git timed out. Try again with a smaller comparison.".into()),
        _ => Err("Couldn’t read both revisions. Fetch them in your local clone and try again.".into()),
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

pub fn compare(dir: &Path, range: &Range) -> Result<Comparison, String> {
    for sha in [&range.from, &range.to] {
        if !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Missing a complete commit ID. Refresh the request.".into());
        }
    }
    let paths = git(dir, &["diff", "--name-only", "-z", "--no-renames", &range.from, &range.to, "--"])?;
    let paths = std::str::from_utf8(&paths).map_err(|_| "This comparison contains a non-UTF-8 path.")?;
    let paths: Vec<_> = paths.split_terminator('\0').collect();
    if paths.len() > 100 {
        return Err("This comparison touches over 100 files. Choose a closer checkpoint.".into());
    }
    let mut report = Report::default();
    let mut budget = 12_000_000usize;
    let started = std::time::Instant::now();
    for path in paths {
        if started.elapsed() > Duration::from_secs(45) {
            return Err("Local comparison took too long. Choose a closer checkpoint.".into());
        }
        let patch = git(
            dir,
            &["--literal-pathspecs", "diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--no-color", "--unified=3", &range.from, &range.to, "--", path],
        )?;
        budget = budget.checked_sub(patch.len()).ok_or("This comparison exceeds the 12 MB analysis budget.")?;
        let patch = String::from_utf8_lossy(&patch);
        report.patch(path, &patch)?;
        if report.hunks > 200 {
            return Err("More than 200 hunks. Choose a closer checkpoint.".into());
        }
        let Some(language) = language(path) else { continue };
        for (side, sha) in [&range.from, &range.to].into_iter().enumerate() {
            if side == 0 && patch.lines().nth(1).is_some_and(|s| s.starts_with("new file mode "))
                || side == 1 && patch.lines().nth(1).is_some_and(|s| s.starts_with("deleted file mode "))
            {
                continue;
            }
            let object = format!("{sha}:{path}");
            let size = git(dir, &["cat-file", "-s", &object])?;
            let len = String::from_utf8_lossy(&size).trim().parse::<usize>().unwrap_or(usize::MAX);
            if len > 1_000_000 || len > budget {
                report.skipped += 1;
                continue;
            }
            budget -= len;
            let bytes = git(dir, &["cat-file", "blob", &object])?;
            let Ok(text) = std::str::from_utf8(&bytes) else {
                report.skipped += 1;
                continue;
            };
            report.parse(side, path, text, &language);
        }
    }
    Ok(report.finish())
}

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
        use sha2::{Digest, Sha256};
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
            if self.functions[side].len() >= 10_000 || self.calls.len() >= 25_000 {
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
                        body: Sha256::digest(&text.as_bytes()[body.byte_range()]).into(),
                        code: Sha256::digest(code.as_bytes()).into(),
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
            let (kind, title) = match previous.map(|j| &old[j]) {
                Some(was) if was.code == f.code && was.source.file == f.source.file => continue,
                Some(was) if was.name != f.name || was.source.file != f.source.file => (
                    Kind::Changed,
                    if was.source.file == f.source.file {
                        format!("{} → {}", was.name, f.name)
                    } else {
                        format!("{} · {} → {} · {}", was.source.file, was.name, f.source.file, f.name)
                    },
                ),
                Some(_) => (Kind::Changed, f.name.clone()),
                None => (Kind::Added, f.name.clone()),
            };
            if let Some(j) = previous {
                let was = &old[j];
                touched.entry(was.name.clone()).or_default().insert(f.source.file.clone());
            }
            touched.entry(f.name.clone()).or_default().insert(f.source.file.clone());
            result.notes.entry(f.source.file.clone()).or_default().push(Note {
                label: format!("{} {title}", if kind == Kind::Added { "Added" } else { "Changed" }),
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
    #[test]
    fn compares_committed_blobs_and_ignores_dirty_worktree() {
        let dir = std::env::temp_dir().join(format!("mrow-analysis-{}-{}", std::process::id(), chrono::Utc::now().timestamp_nanos_opt().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let run = |args: &[&str]| String::from_utf8(git(&dir, args).unwrap()).unwrap().trim().to_string();
        run(&["init", "-q"]);
        let commit = || {
            run(&["add", "-A"]);
            run(&["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "Fixture"]);
            run(&["rev-parse", "HEAD"])
        };
        std::fs::write(dir.join("old.rs"), "pub fn load(x: i32) -> i32 { x + 10 }\n").unwrap();
        let from = commit();
        std::fs::remove_file(dir.join("old.rs")).unwrap();
        std::fs::write(dir.join("new file.rs"), "pub fn fetch(x: i32) -> i32 { x + 10 }\n").unwrap();
        std::fs::write(dir.join("caller.rs"), "fn test() { fetch(1); }\n").unwrap();
        std::fs::write(dir.join("api.ts"), "export function setup() { return 42; }\n").unwrap();
        let to = commit();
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
    fn separates_hunks_and_preserves_both_line_numbers() {
        let mut report = Report::default();
        report.patch("a.ts", "@@ -1 +1 @@\n-a\n+b\n@@ -99 +100 @@\n-old\n+new\n").unwrap();
        assert_eq!(report.hunks, 2);
        let lines = &report.files[0].lines[4..];
        assert_eq!((lines[0].old_number, lines[1].new_number), (Some(99), Some(100)));
    }
}
