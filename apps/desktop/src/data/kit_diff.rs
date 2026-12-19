//! Mrow's changed files as rune-kit's diff model, for the experimental Rune's diff view
//! (`ui::detail::kit_diff`).
//!
//! The kit's `FileDiff`, `Hunk` and `Line` can't be built by hand (they're `#[non_exhaustive]`),
//! so a file goes through `rune_kit::diff::parse` as a patch. That patch is written from the
//! lines Mrow already parsed rather than from the forge's text: each hunk's header gets the
//! counts of the lines under it, so the kit numbers every line as Mrow does whatever the forge
//! wrote there, and the paths and the kind of change are put on the result afterwards, so no
//! path has to survive git's quoting.
//!
//! One thing the kit's parser does that Mrow's doesn't: it strips terminal escape sequences from
//! the patch, so a changed line holding a raw ESC byte reads differently here.

use std::fmt::Write as _;

use rune_kit::diff::{self as kit, FileStatus, LineRef, Side};

use super::diff::{DiffLine, LineKind, hunk_range};
use super::models::FileDiff;

/// The stand-in path the patch is parsed under; the real ones are set on the result.
const HEADER: &str = "diff --git a/f b/f\n";

/// Whether the Changes tab draws `file`'s lines at all: not for one too large to show, or with
/// none (a rename, a binary file, a mode change).
pub fn has_lines(file: &FileDiff) -> bool {
    !(file.too_large || (file.diff.is_empty() && file.collapsed) || file.lines.is_empty())
}

/// `file`'s hunks as a patch's, from its parsed lines. Each header keeps where its hunk starts
/// and what follows the second `@@`, with the counts of the lines Mrow read under it.
pub fn hunks(file: &FileDiff) -> String {
    let mut out = String::with_capacity(file.diff.len() + 64);
    let lines = &file.lines;
    for (at, line) in lines.iter().enumerate() {
        match line.kind {
            LineKind::Hunk => {
                let (old_start, _, new_start, _) = hunk_range(&line.text).unwrap_or((0, 0, 0, 0));
                let body = lines[at + 1..].iter().take_while(|l| l.kind != LineKind::Hunk);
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
            LineKind::Context => push(&mut out, ' ', &line.text),
            LineKind::Added => push(&mut out, '+', &line.text),
            LineKind::Removed => push(&mut out, '-', &line.text),
            LineKind::Note => {
                out.push_str("\\ No newline at end of file\n");
            }
        }
    }
    out
}

fn push(out: &mut String, sign: char, text: &str) {
    out.push(sign);
    out.push_str(text);
    out.push('\n');
}

/// `file` as the kit's: its hunks parsed and its changed words paired, under Mrow's paths.
pub fn file(file: &FileDiff) -> kit::FileDiff {
    let mut patch = String::from(HEADER);
    // Lines before a first hunk have no numbers to stand on: the kit would read them as prose.
    if has_lines(file) && file.lines.first().is_some_and(|l| l.kind == LineKind::Hunk) {
        patch.push_str("--- a/f\n+++ b/f\n");
        patch.push_str(&hunks(file));
    }
    let mut parsed = kit::parse(&patch);
    let mut out = if parsed.len() == 1 { parsed.remove(0) } else { kit::parse(HEADER).remove(0) };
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

/// A request's files as the kit's, one for one and in the same order: the kit's index of a file
/// is Mrow's.
pub fn files(files: &[FileDiff]) -> Vec<kit::FileDiff> {
    files.iter().map(file).collect()
}

/// Where the kit has a line of Mrow's: an added or unchanged one by its number on the new side,
/// a removed one by its number on the old. None for a hunk's header or git's note.
pub fn at(line: &DiffLine) -> Option<LineRef> {
    let (side, number) = match line.kind {
        LineKind::Added | LineKind::Context => (Side::New, line.new_number?),
        LineKind::Removed => (Side::Old, line.old_number?),
        LineKind::Hunk | LineKind::Note => return None,
    };
    Some(LineRef::new(side, u32::try_from(number).ok()?))
}

/// The line of `file`'s diff the kit has at `at`, by its index in `file.lines`. None for a line
/// the diff leaves out (one shown from the unchanged lines around a hunk).
pub fn index(file: &FileDiff, at: LineRef) -> Option<usize> {
    let number = Some(i64::from(at.line));
    file.lines.iter().position(|l| match (l.kind, at.side) {
        (LineKind::Added | LineKind::Context, Side::New) => l.new_number == number,
        (LineKind::Removed | LineKind::Context, Side::Old) => l.old_number == number,
        _ => false,
    })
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
            collapsed: false,
            generated_file: false,
            lines: Vec::new(),
            added: 0,
            removed: 0,
            digest: 0,
        }
        .prepared()
    }

    /// Every file of every fictional request.
    fn changes() -> Vec<FileDiff> {
        let mut all: Vec<FileDiff> = fixtures::load().1.into_values().flatten().collect();
        all.sort_by_key(|f| f.id());
        all
    }

    /// Every line of the diff, as (kind, old number, new number, text): what both models agree on.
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
        // The header says two lines a side; five follow. Mrow reads the lines, so the kit must.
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
        // The removed line and the one that replaced it are a pair, with the word that changed.
        assert!(!last.changes.is_empty());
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
        // A binary file, or a mode change: the forge gives no patch.
        let binary = made("logo.png", "logo.png", "");
        assert!(!has_lines(&binary));
        assert!(super::file(&binary).hunks.is_empty());
        // A rename with nothing changed.
        let mut moved = made("a.rs", "b.rs", "");
        moved.renamed_file = true;
        let kit = super::file(&moved);
        assert!(kit.hunks.is_empty());
        assert_eq!(kit.status, FileStatus::Renamed);
        // Too large to show: its lines aren't drawn even when the forge sent some.
        let mut large = made("big.rs", "big.rs", "@@ -1 +1 @@\n-a\n+b\n");
        large.too_large = true;
        assert!(super::file(&large).hunks.is_empty());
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
        // A removed "-- a/x" reads "--- a/x", an added "++ b/y" reads "+++ b/y", and a context
        // line can start with "@@ ": inside a hunk they are its lines.
        let file = made("a.patch", "a.patch", "@@ -1,3 +1,3 @@\n--- a/x\n+++ b/y\n @@ -1 +1 @@\n diff --git a/z b/z\n");
        let kit = super::file(&file);
        assert_eq!(kit.hunks.len(), 1);
        assert_eq!(kit_lines(&kit), mrow_lines(&file));
    }

    #[test]
    fn every_line_is_found_again_by_where_the_kit_has_it() {
        for file in changes() {
            for (l, line) in file.lines.iter().enumerate() {
                let Some(at) = at(line) else {
                    assert!(matches!(line.kind, LineKind::Hunk | LineKind::Note));
                    continue;
                };
                assert_eq!(index(&file, at), Some(l), "{} line {l}", file.path());
            }
            // A line the diff leaves out is none of its lines.
            assert_eq!(index(&file, LineRef::new(Side::New, 9_999)), None);
        }
    }

    #[test]
    fn an_unchanged_line_is_found_from_either_side() {
        let file = made("a.rs", "a.rs", "@@ -5,3 +7,3 @@\n same\n-old\n+new\n after\n");
        assert_eq!(index(&file, LineRef::new(Side::Old, 5)), Some(1));
        assert_eq!(index(&file, LineRef::new(Side::New, 7)), Some(1));
        assert_eq!(index(&file, LineRef::new(Side::Old, 6)), Some(2));
        assert_eq!(index(&file, LineRef::new(Side::New, 8)), Some(3));
        // The removed line has no number on the new side, nor the added one on the old.
        assert_eq!(index(&file, LineRef::new(Side::New, 6)), None);
        assert_eq!(at(&file.lines[1]), Some(LineRef::new(Side::New, 7)));
        assert_eq!(at(&file.lines[2]), Some(LineRef::new(Side::Old, 6)));
    }
}
