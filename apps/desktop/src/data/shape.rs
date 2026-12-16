//! Experimental: a request's change read as structure instead of lines.
//!
//! A projection extracts one aspect of a codebase at two states, compares them, and hands the
//! difference to a view. This module is the extractor and comparator; `ui/shape.rs` is the only
//! renderer. Both are behind Settings → Experimental → Shape.
//!
//! Both projections here read the request's *diff*, not the repository on disk: the forge gives
//! us the changed files and their hunks, and nothing else. That is a real limit, and each
//! projection says so where a reviewer will see it (`Projection::blind`). The upside is that it
//! works for every repository and host, with no checkout, no config and no network.

use super::diff::LineKind;
use super::models::FileDiff;

/// What happened to one entity between base and head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Changed,
    Removed,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Added => "Added",
            Kind::Changed => "Changed",
            Kind::Removed => "Removed",
        }
    }

    /// The list's order: what arrives first, what leaves last.
    pub fn rank(self) -> u8 {
        match self {
            Kind::Added => 0,
            Kind::Changed => 1,
            Kind::Removed => 2,
        }
    }
}

/// One value of an entity before and after: `lines 208 → 296`, `path old.rs → new.rs`.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub before: Option<String>,
    pub after: Option<String>,
    pub mono: bool,
}

impl Field {
    fn changed(name: &'static str, before: impl ToString, after: impl ToString) -> Field {
        Field { name, before: Some(before.to_string()), after: Some(after.to_string()), mono: true }
    }
}

/// One number a row carries at its edge: a line count with its direction, or a repeat count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Num {
    pub n: i64,
    /// "L", "fn", "×" — the unit the row is measured in, blank for a bare count.
    pub unit: &'static str,
    /// Some for a movement (`+120`, `−8`), none for a size.
    pub sign: Option<bool>,
}

impl Num {
    fn movement(n: i64, unit: &'static str) -> Num {
        Num { n: n.abs(), unit, sign: Some(n >= 0) }
    }

    fn size(n: i64, unit: &'static str) -> Num {
        Num { n, unit, sign: None }
    }

    /// `+120`, `−8`, `452 L`, `×3`.
    pub fn text(self) -> String {
        match self.sign {
            Some(true) => format!("+{}{}", self.n, suffix(self.unit)),
            Some(false) => format!("−{}{}", self.n, suffix(self.unit)),
            None => format!("{}{}", self.n, suffix(self.unit)),
        }
    }
}

fn suffix(unit: &str) -> String {
    if unit.is_empty() { String::new() } else { format!(" {unit}") }
}

/// `+120 L` is a movement, a bare `×3` a count; the view sets both in tabular mono.
impl std::fmt::Display for Num {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

/// One line of a change's source, as the diff had it.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceLine {
    pub kind: LineKind,
    pub number: Option<i64>,
    pub text: String,
}

/// Where a change is, and the lines to prove it.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// Repository-relative path.
    pub file: String,
    /// The new side's line number of the first line, when it has one.
    pub line: Option<i64>,
    pub lines: Vec<SourceLine>,
}

/// One thing that changed in a projection.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// Stable within a projection, so a selection survives a refresh.
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// Set in the mono face: a path, an edge.
    pub mono: bool,
    pub fields: Vec<Field>,
    pub numbers: Vec<Num>,
    pub source: Option<Source>,
}

/// One aspect of the change, with everything the ledger needs to draw it.
#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    pub id: &'static str,
    pub name: &'static str,
    pub blurb: &'static str,
    /// Singular noun for one row's entity: "file", "import".
    pub entity: &'static str,
    /// How many entities the extractor looked at, changed or not.
    pub compared: usize,
    /// What this projection cannot see. Shown as the surface's colophon, not a warning.
    pub blind: &'static str,
    pub changes: Vec<Change>,
}

impl Projection {
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut n = [0usize; 3];
        for c in &self.changes {
            n[c.kind.rank() as usize] += 1;
        }
        (n[0], n[1], n[2])
    }

    /// The changes in the ledger's order: added, changed, removed, biggest first inside a group.
    pub fn group(&mut self) {
        self.changes.sort_by(|a, b| a.kind.rank().cmp(&b.kind.rank()).then_with(|| weight(b).cmp(&weight(a))).then_with(|| a.title.cmp(&b.title)));
    }

    pub fn is_quiet(&self) -> bool {
        self.changes.is_empty()
    }
}

fn weight(c: &Change) -> i64 {
    c.numbers.iter().map(|n| n.n).sum()
}

/// Changed declaration lines, not an API compatibility analysis. Keep the guide and
/// the optional Shape projection on the same definition.
fn declarations(file: &FileDiff) -> impl Iterator<Item = &super::diff::DiffLine> {
    let prefix = match file.path().rsplit_once('.').map(|(_, ext)| ext) {
        Some("rs") => Some("pub "),
        Some("ts" | "tsx" | "js" | "jsx" | "mts" | "mjs") => Some("export "),
        _ => None,
    };
    file.lines
        .iter()
        .filter(move |line| matches!(line.kind, LineKind::Added | LineKind::Removed) && prefix.is_some_and(|prefix| line.text.trim_start().starts_with(prefix)))
}

pub fn changes_declaration(file: &FileDiff) -> bool {
    declarations(file).next().is_some()
}

pub fn exports(files: &[FileDiff]) -> Projection {
    let mut changes = Vec::new();
    for file in files {
        for line in declarations(file) {
            let kind = if line.kind == LineKind::Added { Kind::Added } else { Kind::Removed };
            let number = line.new_number.or(line.old_number);
            let path = file.path();
            changes.push(Change {
                id: format!("export:{path}:{}:{number:?}", kind.rank()),
                kind,
                title: line.text.trim().to_owned(),
                mono: true,
                fields: vec![],
                numbers: vec![],
                source: Some(Source {
                    file: path.to_owned(),
                    line: line.new_number,
                    lines: vec![SourceLine { kind: line.kind, number, text: line.text.clone() }],
                }),
            });
        }
    }
    Projection {
        id: "exports",
        name: "Exports",
        blurb: "Public declarations in changed lines.",
        entity: "file",
        compared: files.len(),
        blind: "Matches lines starting with pub in Rust or export in JavaScript and TypeScript. Edits appear as a removal and an addition. Multiline declarations and actual visibility need a closer look.",
        changes,
    }
}

/// The standard projections for `files`.
pub fn of(files: &[FileDiff]) -> Vec<Projection> {
    vec![repository_map(files), imports(files)]
}

/// Files added, changed and removed, by directory: GitHub's "repository map", from the diff.
pub fn repository_map(files: &[FileDiff]) -> Projection {
    let mut changes = Vec::new();
    for file in files.iter().filter(|f| !f.too_large) {
        let path = file.path().to_string();
        let kind = if file.new_file {
            Kind::Added
        } else if file.deleted_file {
            Kind::Removed
        } else {
            Kind::Changed
        };
        let mut fields = Vec::new();
        if file.renamed_file && file.old_path != file.new_path {
            fields.push(Field::changed("path", quote(&file.old_path), quote(&file.new_path)));
        }
        if file.generated_file {
            fields.push(Field { name: "generated", before: None, after: Some("yes".into()), mono: false });
        }
        let numbers = if kind == Kind::Added {
            vec![Num::size(file.added as i64, "L")]
        } else if kind == Kind::Removed {
            vec![Num::size(file.removed as i64, "L")]
        } else {
            let mut nums = Vec::new();
            if file.added > 0 {
                nums.push(Num::movement(file.added as i64, "L"));
            }
            if file.removed > 0 {
                nums.push(Num::movement(-(file.removed as i64), "L"));
            }
            nums
        };
        changes.push(Change { id: path.clone(), kind, title: path, mono: true, fields, numbers, source: source_of(file, None) });
    }
    Projection {
        id: "map",
        name: "Repository map",
        blurb: "Files added, changed and removed, by path.",
        entity: "file",
        compared: files.len(),
        blind: "Reads the request's file list and the lines each file adds and removes. It cannot see inside a file: a function that grew a branch and a function that was rewritten are both one row here.",
        changes,
    }
}

/// `use crate::…` lines the request adds or removes, as edges between modules.
pub fn imports(files: &[FileDiff]) -> Projection {
    // A moved import can occur in both directions. Count repeats within each direction,
    // keeping the first source line without scanning all earlier edges.
    let mut edges = std::collections::BTreeMap::new();
    let mut compared = 0;
    for file in files.iter().filter(|f| !f.too_large) {
        let mut looked = false;
        for line in &file.lines {
            if !matches!(line.kind, LineKind::Added | LineKind::Removed) {
                continue;
            }
            let Some(target) = use_target(&line.text) else { continue };
            looked = true;
            let from = module_of(file);
            if from == target {
                continue;
            }
            let kind = if line.kind == LineKind::Added { Kind::Added } else { Kind::Removed };
            let edge = edges.entry((kind.rank(), from, target)).or_insert_with(|| {
                let source = Source {
                    file: file.path().to_string(),
                    line: line.new_number,
                    lines: vec![SourceLine { kind: line.kind, number: line.new_number.or(line.old_number), text: line.text.clone() }],
                };
                (kind, 0, source)
            });
            edge.1 += 1;
        }
        if looked {
            compared += 1;
        }
    }

    let changes = edges
        .into_iter()
        .map(|((rank, from, to), (kind, uses, source))| Change {
            id: format!("import:{rank}:{from}→{to}"),
            kind,
            title: format!("{from} → {to}"),
            mono: true,
            fields: vec![],
            numbers: vec![Num::size(uses, "×")],
            source: Some(source),
        })
        .collect();

    Projection {
        id: "imports",
        name: "Imports",
        blurb: "Dependencies the request adds or removes between modules.",
        entity: "import",
        compared,
        blind: "Reads `use crate::…` lines in the changed hunks only, and only in Rust. An import that predates the request is invisible, and a dependency that changed shape without a `use` line changing is not a change here.",
        changes,
    }
}

/// The module a file belongs to: `ui/detail/commits.rs` → `ui/detail`.
fn module_of(file: &FileDiff) -> String {
    let path = file.path();
    let dir = match path.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => return path.trim_end_matches(".rs").to_string(),
    };
    let stem = path.rsplit_once('/').map(|(_, name)| name).unwrap_or(path).trim_end_matches(".rs");
    if stem == "mod" || stem == "main" || stem == "lib" { dir.to_string() } else { format!("{dir}/{stem}") }
}

/// The module a `use crate::a::b::Thing;` line reaches: `a/b`. Only a top-level import counts:
/// a `use` inside a function is indented, and says nothing about how modules depend on each other.
fn use_target(text: &str) -> Option<String> {
    let rest = text.strip_prefix("use ").or_else(|| text.strip_prefix("pub use "))?.strip_prefix("crate::")?;
    // `use crate::a::b as c;` and `use crate::a::b;` both name `a/b`.
    let rest = rest.split([';', ' ', '{']).next().unwrap_or(rest);
    let mut out: Vec<String> = Vec::new();
    for segment in rest.split("::") {
        let segment = segment.trim();
        if segment.is_empty() {
            break;
        }
        // The last segment names an item, not a module, unless it is a brace group.
        if segment.starts_with('{') || !segment.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            break;
        }
        out.push(segment.to_string());
        if out.len() == 2 {
            break;
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

/// The file's own lines, cut to a readable block for a row that is opened.
fn source_of(file: &FileDiff, line: Option<i64>) -> Option<Source> {
    let lines: Vec<SourceLine> = file
        .lines
        .iter()
        .filter(|l| matches!(l.kind, LineKind::Added | LineKind::Removed))
        .take(60)
        .map(|l| SourceLine { kind: l.kind, number: l.new_number.or(l.old_number), text: l.text.clone() })
        .collect();
    if lines.is_empty() {
        return None;
    }
    let first = line.or_else(|| lines.iter().find_map(|l| l.number));
    Some(Source { file: file.path().to_string(), line: first, lines })
}

/// A quoted value for a field: mono, so it is set as code.
fn quote(path: &str) -> String {
    path.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, diff: &str) -> FileDiff {
        FileDiff {
            old_path: path.into(),
            new_path: path.into(),
            diff: diff.into(),
            new_file: false,
            renamed_file: false,
            deleted_file: false,
            too_large: false,
            collapsed: false,
            generated_file: false,
            lines: Vec::new(),
            added: 0,
            removed: 0,
            digest: 0,
        }
        .prepared()
    }

    #[test]
    fn exports_follow_changed_lines_in_supported_files() {
        let rust = file("src/lib.rs", "@@ -1,2 +1,2 @@\n-pub fn before() {}\n+pub fn after() {}\n pub fn same() {}\n");
        let ts = file("web/view.tsx", "@@ -0,0 +1,1 @@\n+export interface View {}\n");
        let docs = file("README.md", "@@ -0,0 +1,1 @@\n+pub fn example() {}\n");
        assert!(changes_declaration(&rust));
        assert!(!changes_declaration(&docs));
        let projection = exports(&[rust, ts, docs]);
        assert_eq!(projection.counts(), (2, 0, 1));
        assert_ne!(projection.changes[0].id, projection.changes[1].id);
        assert_eq!(projection.changes[2].source.as_ref().unwrap().file, "web/view.tsx");
    }

    #[test]
    fn a_new_file_reads_as_added() {
        let mut f = file("data/new.rs", "@@ -0,0 +1,3 @@\n+fn a() {}\n+fn b() {}\n+fn c() {}\n");
        f.new_file = true;
        let map = repository_map(&[f]);
        assert_eq!(map.changes.len(), 1);
        assert_eq!(map.changes[0].kind, Kind::Added);
        assert_eq!(map.changes[0].numbers[0].text(), "3 L");
    }

    #[test]
    fn a_deleted_file_reads_as_removed() {
        let mut f = file("data/old.rs", "@@ -1,2 +0,0 @@\n-fn a() {}\n-fn b() {}\n");
        f.deleted_file = true;
        assert_eq!(repository_map(&[f]).changes[0].kind, Kind::Removed);
    }

    #[test]
    fn a_rename_carries_both_paths() {
        let mut f = file("data/new.rs", "@@ -1,1 +1,1 @@\n-a\n+b\n");
        f.old_path = "data/old.rs".into();
        f.renamed_file = true;
        let map = repository_map(&[f]);
        let field = &map.changes[0].fields[0];
        assert_eq!(field.name, "path");
        assert_eq!(field.before.as_deref(), Some("data/old.rs"));
        assert_eq!(field.after.as_deref(), Some("data/new.rs"));
    }

    #[test]
    fn a_changed_file_counts_both_directions() {
        let f = file("ui/detail.rs", "@@ -1,1 +1,2 @@\n-a\n+b\n+c\n");
        let change = &repository_map(&[f]).changes[0];
        assert_eq!(change.kind, Kind::Changed);
        assert_eq!(change.numbers.iter().map(|n| n.text()).collect::<Vec<_>>(), vec!["+2 L", "−1 L"]);
    }

    #[test]
    fn an_import_line_becomes_an_edge() {
        let f = file("ui/detail.rs", "@@ -1,1 +1,2 @@\n+use crate::data::prefs;\n+fn x() {}\n");
        let projection = imports(&[f]);
        assert_eq!(projection.changes.len(), 1);
        assert_eq!(projection.changes[0].kind, Kind::Added);
        assert_eq!(projection.changes[0].title, "ui/detail → data/prefs");
    }

    #[test]
    fn replaced_imports_keep_separate_rows_and_count_repeats() {
        let f = file("ui/detail.rs", "@@ -1,1 +1,2 @@\n-use crate::data::store::Old;\n+use crate::data::store::New;\n+use crate::data::store::More;\n");
        let projection = imports(&[f]);
        assert_eq!(projection.counts(), (1, 0, 1));
        let added = projection.changes.iter().find(|c| c.kind == Kind::Added).unwrap();
        assert_eq!(added.numbers[0].n, 2);
        assert_eq!(added.source.as_ref().unwrap().line, Some(1));
        assert_ne!(projection.changes[0].id, projection.changes[1].id);
    }

    #[test]
    fn a_removed_import_is_a_removed_edge() {
        let f = file("ui/detail.rs", "@@ -1,1 +0,0 @@\n-use crate::data::store::Store;\n");
        assert_eq!(imports(&[f]).changes[0].kind, Kind::Removed);
    }

    #[test]
    fn a_use_inside_a_function_is_not_a_module_edge() {
        let f = file("ui/detail.rs", "@@ -1,1 +1,2 @@\n+        use crate::data::prefs;\n");
        assert!(imports(&[f]).changes.is_empty());
    }

    #[test]
    fn the_ledger_orders_added_then_changed_then_removed() {
        let mut new = file("a.rs", "@@ -0,0 +1,1 @@\n+x\n");
        new.new_file = true;
        let changed = file("b.rs", "@@ -1,1 +1,1 @@\n-a\n+b\n");
        let mut gone = file("c.rs", "@@ -1,1 +0,0 @@\n-a\n");
        gone.deleted_file = true;
        let mut map = repository_map(&[gone, changed, new]);
        map.group();
        let order: Vec<&str> = map.changes.iter().map(|c| c.kind.name()).collect();
        assert_eq!(order, vec!["Added", "Changed", "Removed"]);
    }

    #[test]
    fn a_quiet_projection_says_so() {
        assert!(repository_map(&[]).is_quiet());
        assert_eq!(repository_map(&[]).counts(), (0, 0, 0));
    }

    #[test]
    fn a_grouped_path_stops_at_two_segments_like_the_router() {
        assert_eq!(use_target("use crate::next_frame;").as_deref(), Some("next_frame"));
        assert_eq!(use_target("use crate::ui::detail::Tab;").as_deref(), Some("ui/detail"));
        assert_eq!(use_target("use serde::Serialize;"), None);
        assert_eq!(use_target("use crate::{a, b};"), None);
    }
}
