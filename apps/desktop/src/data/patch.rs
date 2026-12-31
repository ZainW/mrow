//! Mrow's changed files as rune-kit's diff model, which `ui::detail::diff_view` draws.
//!
//! The kit's `FileDiff`, `Hunk` and `Line` can't be built by hand (they're `#[non_exhaustive]`),
//! so a file goes through `rune_kit::diff::parse` as a patch. That patch is written from the
//! lines Mrow already parsed rather than from the forge's text: each hunk's header gets the
//! counts of the lines under it, so the kit numbers every line as Mrow does whatever the forge
//! wrote there, and the paths and the kind of change are put on the result afterwards, so no
//! path has to survive git's quoting.
//!
//! For Inline, a removed line and the added one that edits it are made one unchanged line
//! holding the new text, so the kit gives them one row with both numbers. Which lines pair is the
//! kit's to say, as it is for Split.
//!
//! One thing the kit's parser does that Mrow's doesn't: it strips terminal escape sequences from
//! the patch, so a changed line holding a raw ESC byte reads differently here.

use std::fmt::Write as _;

use rune_kit::diff::{self as kit, FileStatus, LineRef, Side};

use super::diff::{DiffLine, LineKind, hunk_range};
use super::models::FileDiff;
use super::styler;

const HEADER: &str = "diff --git a/f b/f\n";

pub fn has_lines(file: &FileDiff) -> bool {
    !(file.missing || file.too_large || (file.diff.is_empty() && file.collapsed) || file.lines.is_empty())
}

fn hunks(file: &FileDiff) -> String {
    let mut out = String::with_capacity(file.diff.len() + 64);
    for (at, line) in file.lines.iter().enumerate() {
        match line.kind {
            LineKind::Hunk => {
                let (old_start, _, new_start, _) = hunk_range(&line.text).unwrap_or((0, 0, 0, 0));
                let body = file.lines[at + 1..].iter().take_while(|l| l.kind != LineKind::Hunk);
                let (old, new) = body.fold((0u32, 0u32), |(old, new), l| match l.kind {
                    LineKind::Context => (old + 1, new + 1),
                    LineKind::Removed => (old + 1, new),
                    LineKind::Added => (old, new + 1),
                    _ => (old, new),
                });
                let section = line.text.splitn(3, "@@").nth(2).unwrap_or("").trim();
                let _ = write!(out, "@@ -{old_start},{old} +{new_start},{new} @@");
                if !section.is_empty() {
                    out.push(' ');
                    out.push_str(section);
                }
                out.push('\n');
            }
            LineKind::Context => push(&mut out, ' ', line),
            LineKind::Added => push(&mut out, '+', line),
            LineKind::Removed => push(&mut out, '-', line),
            LineKind::Note => out.push_str("\\ No newline at end of file\n"),
        }
    }
    out
}

/// Marks each changed word of a line and its pair. The kit marks one run, from the first to the
/// last.
fn mark(hunk: &mut kit::Hunk) {
    for at in 0..hunk.lines.len() {
        let Some(on) = hunk.lines[at].pair.filter(|&on| on > at) else { continue };
        let (removed, added) = styler::changed_ranges(&hunk.lines[at].text, &hunk.lines[on].text).unwrap_or_default();
        (hunk.lines[at].changes, hunk.lines[on].changes) = (removed, added);
    }
}

/// `file` as Inline has it: a removed line and the added one that edits it are one unchanged line
/// of both numbers, holding the new text.
pub fn inline(file: &kit::FileDiff) -> kit::FileDiff {
    let mut file = file.clone();
    file.hunks.iter_mut().for_each(merge);
    file
}

/// What's left of a block goes between its edited lines by where it stood on its own side, so
/// each side's numbers still run down the hunk.
fn merge(hunk: &mut kit::Hunk) {
    let lines = std::mem::take(&mut hunk.lines);
    let edited = |(at, was): (usize, &kit::Line)| {
        let on = was.pair.filter(|&on| on > at)?;
        let now = &lines[on];
        // Two lines with no marks are too unlike to be one, or the same.
        let marked = !was.changes.is_empty() || !now.changes.is_empty();
        styler::place(&was.text, &now.text, &was.changes, &now.changes).filter(|_| marked).map(|_| (at, on, was.old))
    };
    let edits: Vec<_> = lines.iter().enumerate().filter_map(edited).collect();
    let mut rows = Vec::with_capacity(lines.len());
    for (at, mut line) in lines.into_iter().enumerate() {
        let removed = line.kind == kit::LineKind::Removed;
        let over = edits.partition_point(|&(old, new, _)| if removed { old < at } else { new < at });
        let edit = edits.get(over).filter(|&&(old, new, _)| old == at || new == at);
        if removed && edit.is_some() {
            continue;
        }
        if let Some(&(_, _, old)) = edit {
            (line.kind, line.old) = (kit::LineKind::Context, old);
        }
        line.pair = None;
        line.changes.clear();
        rows.push((2 * over + usize::from(edit.is_some()), line));
    }
    rows.sort_by_key(|&(place, _)| place);
    hunk.lines = rows.into_iter().map(|(_, line)| line).collect();
}

fn push(out: &mut String, sign: char, line: &DiffLine) {
    out.push(sign);
    out.push_str(&line.text);
    out.push('\n');
}

pub fn file(file: &FileDiff) -> kit::FileDiff {
    let mut patch = String::from(HEADER);
    if has_lines(file) && file.lines.first().is_some_and(|l| l.kind == LineKind::Hunk) {
        patch.push_str("--- a/f\n+++ b/f\n");
        patch.push_str(&hunks(file));
    }
    let mut parsed = kit::parse(&patch);
    let mut out = if parsed.len() == 1 { parsed.remove(0) } else { blank() };
    out.hunks.iter_mut().for_each(mark);
    out.old_path = (!file.new_file).then(|| file.old_path.clone());
    out.new_path = (!file.deleted_file).then(|| file.new_path.clone());
    out.status = if file.new_file {
        FileStatus::Added
    } else if file.deleted_file {
        FileStatus::Deleted
    } else if file.renamed_file && file.old_path != file.new_path {
        FileStatus::Renamed
    } else {
        FileStatus::Modified
    };
    out
}

pub fn blank() -> kit::FileDiff {
    kit::parse(HEADER).remove(0)
}

pub fn at(line: &DiffLine) -> Option<LineRef> {
    let (side, number) = match line.kind {
        LineKind::Added | LineKind::Context => (Side::New, line.new_number?),
        LineKind::Removed => (Side::Old, line.old_number?),
        LineKind::Hunk | LineKind::Note => return None,
    };
    Some(LineRef::new(side, u32::try_from(number).ok()?))
}

/// Where a file's lines are: its hunk headers, and each numbered line by side.
#[derive(Clone, Debug, Default)]
pub struct Lines {
    pub headers: Vec<usize>,
    old: Vec<(u32, usize)>,
    new: Vec<(u32, usize)>,
}

impl Lines {
    pub fn of(file: &FileDiff) -> Lines {
        let mut lines = Lines::default();
        for (l, line) in file.lines.iter().enumerate() {
            let number = |n: Option<i64>| Some((u32::try_from(n?).ok()?, l));
            match line.kind {
                LineKind::Hunk => lines.headers.push(l),
                LineKind::Note => {}
                LineKind::Context | LineKind::Added | LineKind::Removed => {
                    lines.old.extend(number(line.old_number).filter(|_| line.kind != LineKind::Added));
                    lines.new.extend(number(line.new_number).filter(|_| line.kind != LineKind::Removed));
                }
            }
        }
        lines.old.sort_by_key(|&(n, _)| n);
        lines.new.sort_by_key(|&(n, _)| n);
        lines
    }

    pub fn index(&self, at: LineRef) -> Option<usize> {
        let side = if at.side == Side::Old { &self.old } else { &self.new };
        let first = side.partition_point(|&(n, _)| n < at.line);
        side.get(first).filter(|&&(n, _)| n == at.line).map(|&(_, l)| l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    fn made(old: &str, new: &str, diff: &str) -> FileDiff {
        FileDiff {
            old_path: old.into(),
            new_path: new.into(),
            diff: diff.into(),
            new_file: false,
            renamed_file: false,
            deleted_file: false,
            too_large: false,
            missing: false,
            collapsed: false,
            generated_file: false,
            lines: Vec::new(),
            added: 0,
            removed: 0,
            digest: 0,
        }
        .prepared()
    }

    fn changes() -> Vec<FileDiff> {
        let mut all: Vec<FileDiff> = fixtures::load().1.into_values().flatten().collect();
        all.sort_by_key(|f| f.id());
        all
    }

    fn mrow_lines(file: &FileDiff) -> Vec<(kit::LineKind, Option<u32>, Option<u32>, String)> {
        file.lines
            .iter()
            .filter_map(|l| {
                let kind = match l.kind {
                    LineKind::Context => kit::LineKind::Context,
                    LineKind::Added => kit::LineKind::Added,
                    LineKind::Removed => kit::LineKind::Removed,
                    _ => return None,
                };
                let number = |n: Option<i64>| n.and_then(|n| u32::try_from(n).ok());
                Some((kind, number(l.old_number), number(l.new_number), l.text.clone()))
            })
            .collect()
    }

    fn kit_lines(file: &kit::FileDiff) -> Vec<(kit::LineKind, Option<u32>, Option<u32>, String)> {
        file.hunks.iter().flat_map(|h| h.lines.iter().map(|l| (l.kind, l.old, l.new, l.text.clone()))).collect()
    }

    #[test]
    fn the_fixtures_lines_keep_their_kinds_numbers_and_text() {
        let mut all = changes();
        all.push(fixtures::job_rs_wide());
        all.extend(fixtures::big_diff(12, 300));
        assert!(all.len() > 12);
        for file in &all {
            let kit = super::file(file);
            assert_eq!(kit_lines(&kit), mrow_lines(file), "{}", file.path());
            assert_eq!((kit.additions(), kit.deletions()), (file.added, file.removed), "{}", file.path());
            assert_eq!(kit.path(), file.path());
            let headers = file.lines.iter().filter(|l| l.kind == LineKind::Hunk).count();
            assert_eq!(kit.hunks.len(), headers, "{}", file.path());
        }
    }

    #[test]
    fn a_header_with_the_wrong_counts_numbers_lines_as_mrow_does() {
        let file = made("a.rs", "a.rs", "@@ -10,2 +10,2 @@ fn main() {\n one\n-two\n+TWO\n three\n four\n+five\n");
        let kit = super::file(&file);
        assert_eq!(kit_lines(&kit), mrow_lines(&file));
        assert_eq!(kit.hunks[0].header(), "@@ -10,4 +10,5 @@ fn main() {");
        assert_eq!(kit.hunks[0].section, "fn main() {");
    }

    #[test]
    fn two_hunks_keep_their_own_numbers() {
        let file = made("a.rs", "a.rs", "@@ -1,2 +1,3 @@\n one\n+one and a half\n two\n@@ -20,2 +21,2 @@\n twenty\n-old\n+new\n");
        let kit = super::file(&file);
        assert_eq!(kit.hunks.len(), 2);
        assert_eq!(kit_lines(&kit), mrow_lines(&file));
        let last = kit.hunks[1].lines.last().unwrap();
        assert_eq!((last.kind, last.new), (kit::LineKind::Added, Some(22)));
    }

    #[test]
    fn each_changed_word_has_a_mark_of_its_own_and_two_unlike_lines_have_none() {
        let file = made("a.rs", "a.rs", "@@ -1,2 +1,2 @@\n-let total = price(count, tax);\n+let sum = price(quantity, tax);\n old\n@@ -9 +9 @@\n-old\n+new\n");
        let kit = super::file(&file);
        let marked = |hunk: usize| -> Vec<Vec<&str>> { kit.hunks[hunk].lines.iter().map(|l| l.changes.iter().map(|r| &l.text[r.clone()]).collect()).collect() };
        assert_eq!(marked(0), [vec!["total", "count"], vec!["sum", "quantity"], vec![]]);
        assert_eq!(marked(1), [Vec::<&str>::new(), vec![]]);
    }

    #[test]
    fn a_rename_an_added_and_a_deleted_file_say_what_they_are() {
        let mut renamed = made("src/old name.rs", "src/new \"name\".rs", "@@ -1 +1 @@\n-a\n+b\n");
        renamed.renamed_file = true;
        let kit = super::file(&renamed);
        assert_eq!(kit.status, FileStatus::Renamed);
        assert_eq!((kit.old_path.as_deref(), kit.new_path.as_deref()), (Some("src/old name.rs"), Some("src/new \"name\".rs")));
        assert_eq!(kit_lines(&kit).len(), 2);

        let mut added = made("new.rs", "new.rs", "@@ -0,0 +1,2 @@\n+one\n+two\n");
        added.new_file = true;
        let kit = super::file(&added);
        assert_eq!(kit.status, FileStatus::Added);
        assert_eq!((kit.old_path.as_deref(), kit.new_path.as_deref()), (None, Some("new.rs")));
        assert_eq!(kit.sole_side(), Some(Side::New));
        assert_eq!(kit_lines(&kit), mrow_lines(&added));

        let mut deleted = made("gone.rs", "gone.rs", "@@ -1,2 +0,0 @@\n-one\n-two\n");
        deleted.deleted_file = true;
        let kit = super::file(&deleted);
        assert_eq!(kit.status, FileStatus::Deleted);
        assert_eq!((kit.old_path.as_deref(), kit.new_path.as_deref()), (Some("gone.rs"), None));
        assert_eq!(kit.sole_side(), Some(Side::Old));
        assert_eq!(kit_lines(&kit), mrow_lines(&deleted));
    }

    #[test]
    fn a_file_with_no_lines_has_no_hunks() {
        let binary = made("logo.png", "logo.png", "");
        assert!(!has_lines(&binary));
        assert!(super::file(&binary).hunks.is_empty());
        let mut moved = made("a.rs", "b.rs", "");
        moved.renamed_file = true;
        let kit = super::file(&moved);
        assert!(kit.hunks.is_empty());
        assert_eq!(kit.status, FileStatus::Renamed);
        let mut large = made("big.rs", "big.rs", "@@ -1 +1 @@\n-a\n+b\n");
        large.too_large = true;
        assert!(super::file(&large).hunks.is_empty());
        let mut missing = made("gone.rs", "gone.rs", "@@ -1 +1 @@\n-a\n+b\n");
        missing.missing = true;
        assert!(!has_lines(&missing));
        assert!(super::file(&missing).hunks.is_empty(), "a missing patch draws no lines");
    }

    #[test]
    fn a_file_ending_without_a_newline_says_so_on_its_last_line() {
        let file = made("a.rs", "a.rs", "@@ -1,2 +1,2 @@\n one\n-two\n\\ No newline at end of file\n+TWO\n\\ No newline at end of file\n");
        let kit = super::file(&file);
        assert_eq!(kit_lines(&kit), mrow_lines(&file));
        let lines = &kit.hunks[0].lines;
        assert_eq!(lines.iter().map(|l| l.no_newline).collect::<Vec<_>>(), [false, true, true]);
    }

    #[test]
    fn lines_that_look_like_a_patchs_own_headers_stay_lines() {
        let file = made("a.patch", "a.patch", "@@ -1,3 +1,3 @@\n--- a/x\n+++ b/y\n @@ -1 +1 @@\n diff --git a/z b/z\n");
        let kit = super::file(&file);
        assert_eq!(kit.hunks.len(), 1);
        assert_eq!(kit_lines(&kit), mrow_lines(&file));
    }

    #[test]
    fn every_line_is_found_again_by_where_the_kit_has_it() {
        for file in changes() {
            let lines = Lines::of(&file);
            for (l, line) in file.lines.iter().enumerate() {
                let Some(at) = at(line) else {
                    assert!(matches!(line.kind, LineKind::Hunk | LineKind::Note));
                    continue;
                };
                assert_eq!(lines.index(at), Some(l), "{} line {l}", file.path());
            }
            assert_eq!(lines.index(LineRef::new(Side::New, 9_999)), None);
        }
    }

    #[test]
    fn an_unchanged_line_is_found_from_either_side() {
        let file = made("a.rs", "a.rs", "@@ -5,3 +7,3 @@\n same\n-old\n+new\n after\n");
        let lines = Lines::of(&file);
        assert_eq!(lines.headers, [0]);
        assert_eq!(lines.index(LineRef::new(Side::Old, 5)), Some(1));
        assert_eq!(lines.index(LineRef::new(Side::New, 7)), Some(1));
        assert_eq!(lines.index(LineRef::new(Side::Old, 6)), Some(2));
        assert_eq!(lines.index(LineRef::new(Side::New, 8)), Some(3));
        assert_eq!(lines.index(LineRef::new(Side::New, 6)), None);
        assert_eq!(at(&file.lines[1]), Some(LineRef::new(Side::New, 7)));
        assert_eq!(at(&file.lines[2]), Some(LineRef::new(Side::Old, 6)));
    }

    fn inline_rows(file: &FileDiff) -> Vec<(char, Option<u32>, Option<u32>, String)> {
        let sign = |kind| match kind {
            kit::LineKind::Context => ' ',
            kit::LineKind::Added => '+',
            kit::LineKind::Removed => '-',
        };
        let kit = inline(&super::file(file));
        kit.hunks.iter().flat_map(|h| h.lines.iter().map(|l| (sign(l.kind), l.old, l.new, l.text.clone()))).collect()
    }

    fn row(sign: char, old: u32, new: u32, text: &str) -> (char, Option<u32>, Option<u32>, String) {
        (sign, (old > 0).then_some(old), (new > 0).then_some(new), text.into())
    }

    #[test]
    fn inline_writes_an_edited_line_once_with_both_its_numbers() {
        let file = made("a.rs", "a.rs", "@@ -5,3 +7,3 @@\n keep\n-let total = price * count;\n+let total = price * quantity;\n tail\n");
        assert_eq!(inline_rows(&file), [row(' ', 5, 7, "keep"), row(' ', 6, 8, "let total = price * quantity;"), row(' ', 7, 9, "tail")]);
    }

    #[test]
    fn inline_leaves_a_pair_that_shares_little_as_two_rows() {
        let file = made("a.rs", "a.rs", "@@ -1 +1 @@\n-abc\n+xyz completely different\n");
        assert_eq!(inline_rows(&file), [row('-', 1, 0, "abc"), row('+', 0, 1, "xyz completely different")]);
    }

    #[test]
    fn inline_keeps_the_extras_of_a_block_on_either_side() {
        let removed = made("a.rs", "a.rs", "@@ -1,4 +1,3 @@\n-let a = 1;\n-let b = 2;\n-let c = 3;\n+let a = 10;\n+let b = 20;\n end\n");
        assert_eq!(inline_rows(&removed), [row(' ', 1, 1, "let a = 10;"), row(' ', 2, 2, "let b = 20;"), row('-', 3, 0, "let c = 3;"), row(' ', 4, 3, "end")]);
        let added = made("a.rs", "a.rs", "@@ -1,2 +1,3 @@\n-let a = 1;\n+let a = 10;\n+let b = 20;\n end\n");
        assert_eq!(inline_rows(&added), [row(' ', 1, 1, "let a = 10;"), row('+', 0, 2, "let b = 20;"), row(' ', 2, 3, "end")]);
        let apart = made("a.rs", "a.rs", "@@ -1,3 +1,3 @@\n-let a = 1;\n-abc\n-let c = 3;\n+let a = 10;\n+xyz completely different\n+let c = 30;\n");
        assert_eq!(
            inline_rows(&apart),
            [row(' ', 1, 1, "let a = 10;"), row('-', 2, 0, "abc"), row('+', 0, 2, "xyz completely different"), row(' ', 3, 3, "let c = 30;")]
        );
        let shifted = made("a.rs", "a.rs", "@@ -1 +1,3 @@\n-let total = 1;\n+// what it comes to\n+// in cents\n+let total = 10;\n");
        assert_eq!(inline_rows(&shifted), [row('+', 0, 1, "// what it comes to"), row('+', 0, 2, "// in cents"), row(' ', 1, 3, "let total = 10;")]);
    }

    #[test]
    fn inline_keeps_every_line_and_its_number_whatever_the_fixture() {
        let mut all = changes();
        all.extend(fixtures::big_diff(4, 300));
        let mut merged = 0;
        for file in &all {
            let kit = inline(&super::file(file));
            let numbered = |old: bool| {
                let mut lines: Vec<(u32, String)> =
                    file.lines.iter().filter_map(|l| Some((u32::try_from(if old { l.old_number } else { l.new_number }?).ok()?, l.text.clone()))).collect();
                lines.sort();
                lines
            };
            let rows = kit_lines(&kit);
            let on_new: Vec<(u32, String)> = rows.iter().filter_map(|(_, _, new, text)| Some(((*new)?, text.clone()))).collect();
            assert_eq!(on_new, numbered(false), "{}", file.path());
            assert_eq!(rows.iter().filter_map(|(_, old, ..)| *old).collect::<Vec<_>>(), numbered(true).iter().map(|(n, _)| *n).collect::<Vec<_>>());
            merged += file.lines.iter().filter(|l| at(l).is_some()).count() - rows.len();
        }
        assert!(merged > 3, "the fixtures have edited lines: {merged}");
    }

    #[test]
    fn inline_merges_a_last_line_with_no_newline_after_it() {
        let both = made("a.rs", "a.rs", "@@ -1 +1 @@\n-let a = 1;\n\\ No newline at end of file\n+let a = 10;\n\\ No newline at end of file\n");
        assert_eq!(inline_rows(&both), [row(' ', 1, 1, "let a = 10;")]);
        let new = made("a.rs", "a.rs", "@@ -1 +1 @@\n-let a = 1;\n+let a = 10;\n\\ No newline at end of file\n");
        assert_eq!(inline_rows(&new), [row(' ', 1, 1, "let a = 10;")]);
        assert!(inline(&super::file(&new)).hunks[0].lines[0].no_newline);
    }
}
