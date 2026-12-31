//! What a selection in the diff copies: the lines themselves, however many there are and whether
//! or not they're drawn. By itself Rune copies what the rows draw, and stops at 10,000 it hasn't
//! built or at 4 MiB.
//!
//! A selection that reaches code copies code alone, so what stands between the lines (a thread, an
//! author's note) isn't among them. One inside a note copies the note's words.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Color, El, PointerButton, Tx, VirtualDocumentCopyRange, VirtualDocumentEndpoint};
use rune_kit::diff::{DiffRowKind, DiffState, LineRef, Side};

use super::diff_view::{self, Entries};
use super::line_rows;
use crate::app::App;
use crate::data::diff::DiffMode;
use crate::data::models::FileDiff;
use crate::data::patch::Lines;
use crate::ui::theme::Pal;

/// The line a row shows: its entry and its number on each side.
#[derive(Clone, Copy)]
struct Row {
    entry: usize,
    old: Option<u32>,
    new: Option<u32>,
}

/// The diff's rows as they were laid out, with what their text is read from.
pub(super) struct Code {
    pub files: Rc<Vec<FileDiff>>,
    pub entries: Rc<Entries>,
    pub lines: Rc<Vec<Lines>>,
    pub mode: DiffMode,
    rows: Vec<Row>,
    texts: HashMap<usize, Arc<str>>,
}

/// Where a selection ends in a line of code, `at` counting what's drawn.
struct End {
    side: Option<Side>,
    at: usize,
}

fn end(end: &VirtualDocumentEndpoint) -> Option<End> {
    let path = end.child_path().strip_suffix("code/text").filter(|path| !path.contains("notes/"))?;
    let side = match path.trim_end_matches('/').rsplit('/').next() {
        Some("old") => Some(Side::Old),
        Some("new") => Some(Side::New),
        _ => None,
    };
    Some(End { side, at: end.byte_offset() })
}

/// Has a selection take the column it began in, and Select All the one last clicked, or the only
/// one there is.
pub(super) fn picks_a_column(rows: El, code: Rc<Code>) -> El {
    rows.on_selection_change(move |s: &mut App, change, tx: &mut Tx| {
        let side = change.virtual_document_selection().and_then(|range| if change.dragging() { end(range.anchor())?.side } else { code.only() });
        if !side.is_some_and(|side| diff_view::pick(s, side)) {
            tx.live_only();
        }
    })
}

/// Makes both columns of a row selectable, since the kit has only the one the pointer is over, and
/// lights a selection in the `picked` one alone.
pub(super) fn columns(p: &Pal, line: &mut El, picked: Side) {
    for (side, key) in [(Side::Old, "old"), (Side::New, "new")] {
        let Some(code) = line_rows::part(line, &[key, "code", "text"]) else { continue };
        let ink = if side == picked { p.selection() } else { Color::TRANSPARENT };
        line_rows::change(code, |code| {
            code.selectable(true).selection_color(ink).on_any_press(move |s: &mut App, button, at, tx: &mut Tx| {
                let inside = (0.0..at.w).contains(&at.x) && (0.0..at.h).contains(&at.y);
                if button != PointerButton::Primary || !inside || tx.mods().shift || !diff_view::pick(s, side) {
                    tx.live_only();
                }
            })
        });
    }
}

impl Code {
    pub fn of(diff: &DiffState, files: &Rc<Vec<FileDiff>>, entries: &Rc<Entries>, lines: &Rc<Vec<Lines>>, mode: DiffMode) -> Code {
        let rows = (0..diff.row_count()).filter_map(|r| diff.row_meta(r)).map(|meta| {
            let line = |n: Option<u32>| n.filter(|_| meta.kind == DiffRowKind::Line);
            Row { entry: meta.file, old: line(meta.old_line), new: line(meta.new_line) }
        });
        Code {
            files: files.clone(),
            entries: entries.clone(),
            lines: lines.clone(),
            mode,
            rows: rows.collect(),
            texts: (0..diff.files().len()).filter_map(|e| Some((e, diff.attached_text(e)?.clone()))).collect(),
        }
    }

    /// The one column that has lines, when the other has none.
    fn only(&self) -> Option<Side> {
        match (self.rows.iter().any(|row| row.old.is_some()), self.rows.iter().any(|row| row.new.is_some())) {
            (true, false) => Some(Side::Old),
            (false, true) => Some(Side::New),
            _ => None,
        }
    }

    /// The lines of `range`, in Split those of the `picked` column, or nothing for a selection
    /// inside a row that has no code, whose drawn text is copied.
    pub fn copied(&self, range: &VirtualDocumentCopyRange, picked: Side) -> Option<String> {
        let (first, last) = (end(range.start()), end(range.end()));
        let (from, to) = (range.start().row_index(), range.end().row_index());
        let split = self.mode == DiffMode::Split;
        if from == to && first.is_none() && last.is_none() {
            return None;
        }
        let mut opened: Option<(usize, Vec<&str>)> = None;
        let mut lines = Vec::new();
        // A note a selection begins or ends in stands over the line of its row.
        for r in from..self.rows.len().min(to + usize::from(last.is_some())) {
            let row = self.rows[r];
            let number = |side| Some(LineRef::new(side, if side == Side::Old { row.old? } else { row.new? }));
            let at = if split { number(picked) } else { number(Side::New).or(number(Side::Old)) };
            let Some((at, f)) = at.zip(self.entries.file(row.entry)) else { continue };
            let known = self.lines[f].index(at);
            let text = match known {
                Some(l) => self.files[f].lines[l].text.as_str(),
                None => {
                    if opened.as_ref().is_none_or(|(entry, _)| *entry != row.entry) {
                        opened = Some((row.entry, self.texts.get(&row.entry).map_or_else(Vec::new, |text| text.split('\n').collect())));
                    }
                    // The text is the head's, so it's read by the new number in the old column too.
                    opened.as_ref().zip(row.new).and_then(|((_, lines), new)| lines.get(new as usize - 1).copied()).unwrap_or_default()
                }
            };
            let was = number(Side::Old).and_then(|old| self.lines[f].index(old)).filter(|_| self.mode == DiffMode::Inline && known.is_some());
            let was = was.filter(|&was| Some(was) != known).map(|was| self.files[f].lines[was].text.as_str());
            // An end in the other column is before this line when that's the old one, and after it
            // when it's the new.
            let within = |end: &End| match end.side {
                Some(Side::Old) if picked == Side::New => 0,
                Some(Side::New) if picked == Side::Old => text.len(),
                _ => line_rows::offset(text, was, end.at),
            };
            let start = first.as_ref().filter(|_| r == from).map_or(0, within);
            let stop = last.as_ref().filter(|_| r == to).map_or(text.len(), within);
            lines.push(&text[start.min(stop)..stop]);
        }
        Some(lines.join("\n"))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use rune::{Key, KeyEvent, Mods, PhysicalInput, PointerButton, Runtime};

    use super::super::diff_view::tests::*;
    use super::*;
    use crate::app::App;
    use crate::data::diff::{DiffLine, LineKind};
    use crate::data::prefs;
    use crate::data::store::Loadable;
    use crate::ui::theme::Pal;

    const JOB: &str = "src/export/job.rs";
    const FIRST: &str = "/// Writes a ledger out as CSV.";
    const SECOND: &str = "pub struct ExportJob {";
    const LAST: &str = "impl ExportJob {";
    const BEFORE: &str = "/// Writes a ledger out as CSV.\npub struct ExportJob {\n    ledger: LedgerId,\n    cursor: Option<RowId>,\n}\n\nimpl ExportJob {";
    const AFTER: &str =
        "/// Writes a ledger out as CSV.\npub struct ExportJob {\n    ledger: LedgerId,\n    cursor: Cursor,\n    batch: Batch,\n}\n\nimpl ExportJob {";

    fn showing(files: Vec<FileDiff>, mode: DiffMode) -> Runtime<App> {
        let mut rt = window(crate::scene_changes);
        let id = id(&rt);
        rt.update(move |s, _| {
            s.store.diffs.insert(id, Loadable::Loaded(Rc::new(files)));
            prefs::update(|p| p.diff_mode = mode);
        });
        frames(&mut rt);
        rt
    }

    fn job(mode: DiffMode) -> Runtime<App> {
        job_with(mode, |_| {})
    }

    fn job_with(mode: DiffMode, change: impl FnOnce(&mut FileDiff)) -> Runtime<App> {
        let (_, diffs, _) = crate::fixtures::load();
        let mut file = diffs.into_values().flatten().find(|f| f.new_path == JOB).expect("the fixture has the job");
        change(&mut file);
        file.digest += 1;
        showing(vec![file], mode)
    }

    fn cells(rt: &Runtime<App>, line: &str) -> Vec<[f32; 4]> {
        let plain = |text: &str| text.replace('\u{200b}', "");
        let on = rt.elements().into_iter().filter(|e| e.path.ends_with("code/text") && e.text.as_deref().map(plain).as_deref() == Some(line));
        let mut found: Vec<_> = on.map(|e| e.rect).collect();
        found.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        found.dedup_by(|later, first| later[0] == first[0]);
        assert!(!found.is_empty(), "no line {line:?} on screen");
        found
    }

    fn command(rt: &mut Runtime<App>, c: char) {
        rt.key(KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ..Mods::default() } });
        rt.frame(1.0 / 60.0);
    }

    pub(crate) fn copy_over(rt: &mut Runtime<App>) -> String {
        let clipboard = rune::clipboard::memory();
        clipboard.set_text("before");
        rt.use_clipboard(&clipboard);
        command(rt, 'c');
        clipboard.text().expect("the clipboard holds text").to_string()
    }

    fn press_and_drag(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32), steps: usize) -> String {
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            rt.pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(to.0, to.1);
        frames(rt);
        copy_over(rt)
    }

    fn drag(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) -> String {
        press_and_drag(rt, from, to, 4)
    }

    fn click(rt: &mut Runtime<App>, at: (f32, f32), button: PointerButton) {
        rt.pointer_move(at.0, at.1);
        rt.button_down(at.0, at.1, button);
        rt.button_up(at.0, at.1, button);
        frames(rt);
    }

    fn start(cell: [f32; 4]) -> (f32, f32) {
        (cell[0] + 0.5, cell[1] + 9.0)
    }

    fn end(cell: [f32; 4]) -> (f32, f32) {
        (cell[0] + cell[2] - 1.0, cell[1] + 9.0)
    }

    fn code_lines(files: &[FileDiff], kept: fn(&DiffLine) -> bool) -> String {
        let code = |l: &&DiffLine| matches!(l.kind, LineKind::Added | LineKind::Context | LineKind::Removed) && kept(l);
        files.iter().flat_map(|f| &f.lines).filter(code).map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_drag_copies_the_lines_it_crossed_removed_ones_too() {
        let _serial = crate::test_support::serial();
        let both = AFTER.replace("    cursor: Cursor", "    cursor: Option<RowId>,\n    cursor: Cursor");
        for (mode, want) in [(DiffMode::Inline, AFTER), (DiffMode::Unified, both.as_str())] {
            let mut rt = job(mode);
            let (first, last) = (cells(&rt, FIRST)[0], cells(&rt, LAST)[0]);
            assert_eq!(drag(&mut rt, start(first), end(last)), want);
            assert_eq!(drag(&mut rt, end(last), start(first)), want, "dragged up");
            command(&mut rt, 'a');
            let all = copy_over(&mut rt);
            assert!(all.starts_with(want) && all.contains("Ok(written)") && !all.contains("@@"), "{all}");
        }
    }

    #[test]
    fn a_selection_that_ends_in_a_removed_line_copies_it_wherever_the_pointer_goes_next() {
        let _serial = crate::test_support::serial();
        let mut rt = job(DiffMode::Unified);
        let (first, removed, added) = (cells(&rt, FIRST)[0], cells(&rt, "    cursor: Option<RowId>,")[0], cells(&rt, "    batch: Batch,")[0]);
        let want = "/// Writes a ledger out as CSV.\npub struct ExportJob {\n    ledger: LedgerId,\n    cursor: Option<RowId>,";
        assert_eq!(drag(&mut rt, start(first), end(removed)), want);
        rt.pointer_move(added[0] + 5.0, added[1] + 9.0);
        frames(&mut rt);
        assert_eq!(copy_over(&mut rt), want);
    }

    #[test]
    fn a_drag_keeps_the_line_breaks_at_its_ends() {
        let _serial = crate::test_support::serial();
        let mut rt = job(DiffMode::Inline);
        let (first, second) = (cells(&rt, FIRST)[0], cells(&rt, SECOND)[0]);
        assert_eq!(drag(&mut rt, end(first), end(second)), format!("\n{SECOND}"));
        assert_eq!(drag(&mut rt, end(second), end(first)), format!("\n{SECOND}"), "dragged up");
        assert_eq!(drag(&mut rt, end(first), start(second)), "\n", "the break alone");
        let (brace, last) = (cells(&rt, "}")[0], cells(&rt, LAST)[0]);
        assert_eq!(drag(&mut rt, end(brace), start(last)), "\n\n");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_middle_click_pastes_what_a_copy_takes() {
        let _serial = crate::test_support::serial();
        for (mode, want) in [(DiffMode::Inline, AFTER), (DiffMode::Split, BEFORE)] {
            let mut rt = job(mode);
            let (first, last) = (cells(&rt, FIRST)[0], cells(&rt, LAST)[0]);
            assert_eq!(press_and_drag(&mut rt, start(first), end(last), 1), want);
            let pasted = Rc::new(RefCell::new(None));
            let kept = pasted.clone();
            rt.update(move |_, tx| tx.read_primary_selection(move |_: &mut App, text, _| *kept.borrow_mut() = text));
            frames(&mut rt);
            assert_eq!(pasted.borrow_mut().take().as_deref(), Some(want));
        }
    }

    #[test]
    fn select_all_copies_every_line_of_a_big_diff() {
        let _serial = crate::test_support::serial();
        // More lines than Rune collects from unbuilt rows by itself.
        let files = crate::fixtures::big_diff(60, 300);
        let new_side = |l: &DiffLine| l.kind != LineKind::Removed;
        for (mode, kept) in [(DiffMode::Unified, (|_: &DiffLine| true) as fn(&DiffLine) -> bool), (DiffMode::Split, new_side)] {
            let want = code_lines(&files, kept);
            assert!(want.lines().count() > 10_000);
            let mut rt = showing(files.clone(), mode);
            let at = rt.elements().into_iter().filter(|e| e.path.ends_with("code/text")).map(|e| e.rect).max_by(|a, b| a[0].total_cmp(&b[0]));
            click(&mut rt, start(at.expect("a line is on screen")), PointerButton::Primary);
            command(&mut rt, 'a');
            let copied = copy_over(&mut rt);
            assert_eq!(copied.lines().count(), want.lines().count(), "{mode:?}");
            assert!(copied == want, "{mode:?}: the lines, in order");
        }
    }

    #[test]
    fn a_drag_copies_lines_that_have_scrolled_away() {
        let _serial = crate::test_support::serial();
        let files = crate::fixtures::big_diff(3, 300);
        let mut rt = showing(files.clone(), DiffMode::Unified);
        let first = files[0].lines.iter().find(|l| l.kind == LineKind::Context && !l.text.trim().is_empty()).unwrap().text.clone();
        let from = start(cells(&rt, &first)[0]);
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        for _ in 0..60 {
            rt.wheel(from.0 + 60.0, 600.0, -300.0);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_move(from.0 + 60.0, 610.0);
        frames(&mut rt);
        rt.pointer_up(from.0 + 60.0, 610.0);
        frames(&mut rt);
        assert!(!rt.elements().iter().any(|e| e.path.contains("/rows/df0.")), "the line it began on isn't drawn any more");
        let (all, copied) = (code_lines(&files, |_| true), copy_over(&mut rt));
        assert!(copied.lines().count() > 300, "{}", copied.lines().count());
        assert!(all[all.find(&first).unwrap()..].starts_with(&copied), "every line it crossed, in order: {copied}");
    }

    #[test]
    fn a_split_selection_takes_the_column_it_began_in() {
        let _serial = crate::test_support::serial();
        let mut rt = job(DiffMode::Split);
        let (first, last) = (cells(&rt, FIRST)[0], cells(&rt, LAST)[0]);
        assert_eq!(press_and_drag(&mut rt, start(first), end(last), 1), BEFORE);
        command(&mut rt, 'a');
        assert!(copy_over(&mut rt).starts_with(BEFORE), "and then Select All takes it");

        let mut rt = job(DiffMode::Split);
        let (old, new) = (cells(&rt, FIRST)[0], cells(&rt, SECOND)[1]);
        drag(&mut rt, start(old), end(old));
        rt.physical_input(PhysicalInput::Modifiers(Mods { shift: true, ..Mods::default() }));
        assert_eq!(press_and_drag(&mut rt, end(new), end(new), 1), format!("{FIRST}\n{SECOND}"));
    }

    #[test]
    fn a_split_selection_outlives_the_pointer_crossing_the_other_column() {
        let _serial = crate::test_support::serial();
        let mut rt = job(DiffMode::Split);
        for (side, want) in [(0, BEFORE), (1, AFTER), (0, BEFORE)] {
            let (first, last) = (cells(&rt, FIRST), cells(&rt, LAST));
            assert_eq!(drag(&mut rt, start(first[side]), end(last[side])), want, "side {side}");
            let over = start(first[1 - side]);
            rt.pointer_move(over.0, over.1);
            frames(&mut rt);
            assert_eq!(copy_over(&mut rt), want, "side {side}, the pointer over the other");
        }
    }

    #[test]
    fn each_column_of_split_copies_the_unchanged_lines_opened_between_hunks() {
        let _serial = crate::test_support::serial();
        let diff = "@@ -1,2 +1,4 @@\n first\n+added a\n+added b\n second\n@@ -6,2 +8,2 @@\n-was sixth\n+is eighth\n last\n";
        let mut rt = job_with(DiffMode::Split, |file| (file.diff, file.lines) = (diff.into(), DiffLine::parse(diff)));
        let id = id(&rt);
        rt.update(move |s, tx| {
            at_head(s, &id);
            s.store.insert_file_text(crate::fixtures::HEAD, JOB, "first\nadded a\nadded b\nsecond\nfifth\nsixth\nseventh\nis eighth\nlast\n");
            diff_view::reveal_context(s, tx, &id, 0, &[(1, rune_kit::diff::Expand::All)]);
        });
        frames(&mut rt);
        let (first, last) = (cells(&rt, "first"), cells(&rt, "last"));
        assert_eq!(drag(&mut rt, start(first[0]), end(last[0])), "first\nsecond\nfifth\nsixth\nseventh\nwas sixth\nlast");
        let new = "first\nadded a\nadded b\nsecond\nfifth\nsixth\nseventh\nis eighth\nlast";
        assert_eq!(drag(&mut rt, start(first[1]), end(last[1])), new);
    }

    #[test]
    fn a_split_selection_is_drawn_in_its_own_column_alone() {
        let _serial = crate::test_support::serial();
        let mut rt = job(DiffMode::Split);
        // Linear colours, so a highlight is told by the one it was given.
        rt.set_srgb_blend(false);
        rt.frame(1.0 / 60.0);
        let wash = Pal::new(true).selection().premul(1.0);
        let drawn = |rt: &Runtime<App>| -> Vec<f32> { rt.core().instances.iter().filter(|i| i.fill == wash).map(|i| i.rect[0]).collect() };
        assert!(drawn(&rt).is_empty(), "nothing is selected yet");
        for column in [0, 1] {
            let (first, last) = (cells(&rt, FIRST)[column], cells(&rt, LAST)[column]);
            let middle = cells(&rt, FIRST)[1][0] - 20.0;
            drag(&mut rt, start(first), end(last));
            let lit = drawn(&rt);
            assert!(!lit.is_empty(), "column {column}: the highlight shows");
            assert!(lit.iter().all(|x| (*x < middle) == (column == 0)), "column {column}: {lit:?}");
        }
    }

    #[test]
    fn select_all_of_a_diff_that_only_removes_takes_the_old_column() {
        let _serial = crate::test_support::serial();
        let mut rt = job_with(DiffMode::Split, |file| file.lines.retain(|l| matches!(l.kind, LineKind::Hunk | LineKind::Removed)));
        command(&mut rt, 'a');
        frames(&mut rt);
        assert!(copy_over(&mut rt).contains("cursor: Option<RowId>,"));
    }

    #[test]
    fn a_click_on_split_code_picks_the_column_select_all_takes() {
        let _serial = crate::test_support::serial();
        let mut rt = job(DiffMode::Split);
        let (old, new) = (cells(&rt, FIRST)[0], cells(&rt, FIRST)[1]);
        for (at, want) in [(old, BEFORE), (new, AFTER), (old, BEFORE)] {
            click(&mut rt, start(at), PointerButton::Primary);
            command(&mut rt, 'a');
            frames(&mut rt);
            assert!(copy_over(&mut rt).starts_with(want));
        }
    }

    #[test]
    fn a_split_drag_over_everything_is_not_select_all() {
        let _serial = crate::test_support::serial();
        let short = |file: &mut FileDiff| {
            let last = file.lines.iter().position(|l| l.text == LAST).expect("the job has its impl");
            file.lines.truncate(last + 1);
        };
        let mut rt = job_with(DiffMode::Split, short);
        let (first, last) = (cells(&rt, FIRST)[0], cells(&rt, LAST)[1]);
        assert_eq!(press_and_drag(&mut rt, start(first), end(last), 1), BEFORE);
    }

    #[test]
    fn an_authors_note_over_the_first_line_is_not_copied_with_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes_reading);
        frames(&mut rt);
        let note = "Start with the client: it asks for one batch at a time";
        let find = |rt: &Runtime<App>, text: &str| {
            rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with(text))).expect("it's on screen").rect
        };
        let (over, line) = (find(&rt, note), find(&rt, "import { startExport, exportStatus }"));
        assert_eq!(drag(&mut rt, start(over), end(over)), note);
        let first = "import { startExport } from \"./api\";\nimport { startExport, exportStatus } from \"./api\";";
        assert_eq!(drag(&mut rt, start(over), end(line)), first);
        command(&mut rt, 'a');
        let all = copy_over(&mut rt);
        assert!(all.starts_with(first) && !all.contains(note), "{all}");
    }

    #[test]
    fn a_selection_of_no_code_copies_none_of_the_drawn_text() {
        let _serial = crate::test_support::serial();
        let mut rt = job(DiffMode::Split);
        let (old, new) = (cells(&rt, "    cursor: Option<RowId>,")[0], cells(&rt, "    batch: Batch,")[0]);
        let copied = drag(&mut rt, end(old), end(new));
        assert!(copied.is_empty() || copied == "before", "copied {copied:?}");
    }

    #[test]
    fn a_line_that_goes_on_is_set_in_and_takes_its_operator_whole() {
        let _serial = crate::test_support::serial();
        let mut rt = job(DiffMode::Split);
        let line = "    pub async fn run(&mut self, out: &mut Writer) -> Result<()> {";
        let [x, y, w, h] = cells(&rt, line)[0];
        assert_eq!(h, 40.0, "it takes two rows");
        assert_eq!(drag(&mut rt, (x + 14.5, y + 30.0), (x + w - 1.0, y + 30.0)), "-> Result<()> {");
        let copied = drag(&mut rt, (x + 14.5 + 7.2, y + 30.0), (x + w - 1.0, y + 30.0));
        assert_eq!(copied, "> Result<()> {", "the second row begins fourteen points in");
    }

    fn reading(mode: DiffMode) -> Runtime<App> {
        let mut rt = window(crate::scene_commits_reading);
        rt.update(move |s, _| {
            prefs::update(|p| p.diff_mode = mode);
            let id = s.store.selected_id.clone().unwrap();
            if let Some(Loadable::Loaded(set)) = s.store.commits.get_mut(&id) {
                Rc::make_mut(set).early = true;
            }
        });
        frames(&mut rt);
        rt
    }

    fn land(rt: &mut Runtime<App>, n: usize) {
        rt.update(|s, _| crate::land_commits_reading(s, n));
        frames(rt);
    }

    const OLD_TOKIO: &str = "tokio = { version = \"1.37\", features = [\"rt-multi-thread\", \"macros\"] }";
    const OLD_SQLX: &str = "sqlx = { version = \"0.7\", features = [\"postgres\", \"runtime-tokio\"] }";

    fn selection_survives_landing(mode: DiffMode) {
        let mut rt = reading(mode);
        let (first, last) = (cells(&rt, OLD_TOKIO)[0], cells(&rt, OLD_SQLX)[0]);
        let copied = drag(&mut rt, start(first), end(last));
        assert!(copied.contains("tokio = { version = \"1.37\"") && copied.contains("sqlx = { version = \"0.7\""), "{copied:?}");
        // Rune joins drawn text with \u{200b} when every selected row is drawn and plain text when some aren't.
        let plain = |text: Option<String>| text.map(|t| t.replace('\u{200b}', ""));
        let selected = rt.selected_text();
        assert!(selected.as_deref().is_some_and(|t| !t.is_empty()), "{selected:?}");
        land(&mut rt, 1);
        assert_eq!(plain(rt.selected_text()), plain(selected.clone()), "{mode:?}: the selection survives the first landing");
        assert_eq!(copy_over(&mut rt), copied, "{mode:?}: and copies the same text");
        land(&mut rt, 2);
        assert_eq!(plain(rt.selected_text()), plain(selected), "{mode:?}: the selection survives the second landing");
        assert_eq!(copy_over(&mut rt), copied, "{mode:?}: and copies the same text");
    }

    #[test]
    fn a_text_selection_in_a_commit_survives_files_landing_in_two_steps() {
        let _serial = crate::test_support::serial();
        selection_survives_landing(DiffMode::Unified);
    }

    #[test]
    fn a_split_text_selection_in_a_commit_survives_files_landing_in_two_steps() {
        let _serial = crate::test_support::serial();
        selection_survives_landing(DiffMode::Split);
    }

    #[test]
    fn a_selection_after_files_land_reaches_the_new_commit_files() {
        let _serial = crate::test_support::serial();
        let mut rt = reading(DiffMode::Unified);
        land(&mut rt, 3);
        let line = cells(&rt, "axum = \"0.7\"")[0];
        click(&mut rt, start(line), PointerButton::Primary);
        command(&mut rt, 'a');
        let copied = copy_over(&mut rt);
        assert!(copied.contains("axum = \"0.7\""), "{copied}");
        assert!(copied.contains("Rows read from the replica a batch at a time."), "the new commit's file is copied: {copied}");
    }

    #[test]
    fn part_of_a_line_is_copied_as_it_is_written_not_as_its_drawn() {
        assert_eq!(line_rows::offset("\tlet x = a.b(c);", None, 0), 0);
        assert_eq!(line_rows::offset("\tlet x = a.b(c);", None, 4), 1, "past a tab's four columns");
        assert_eq!(line_rows::offset("a.b(c)", None, 4), 2, "past the break after the dot");
        assert_eq!(line_rows::offset("a. b", None, 2), 2, "a dot before a space has none");
        let (old, new) = ("price(count, tax)", "price(quantity, tax)");
        let struck = "price(\u{200b}count".len();
        assert_eq!(line_rows::offset(new, Some(old), struck), "price(".len());
        assert_eq!(line_rows::offset(new, Some(old), struck + "quantity".len()), "price(quantity".len());
        let long = "é.x".repeat(3_000);
        assert_eq!(line_rows::offset(&long, None, 4_099), long.len(), "the kit draws no more of it");
    }
}
