//! Experimental (Settings → Experimental → Comment on several lines): one comment on a run of
//! lines of a diff. A press on a line's number, or on its comment button, dragged up or down
//! over other lines picks them, and so does a Shift-click on another number; letting go opens the
//! comment box under the last of them. The button's own press (a click, a screen reader's) still
//! comments on its one line.
//!
//! The gesture is rune-kit's `line_selection` machine, kept on `App`. A line's gutter holds the
//! press (not the list around the rows: a drag held by anything around the code takes the code's
//! own text selection), but only to hear the pointer: each row says which lines it shows
//! (`RowLines`), and the range is of those lines, whatever rows are mounted, so it goes on when
//! the row it began on has scrolled out of the list. A press that's taken away (the window left)
//! ends as letting go does: the lines so far stay picked, and a Shift-click goes on from them.
//! A range keeps to the side and the hunk it began in, since GitHub takes a comment only on lines
//! of one hunk: a move past that leaves it where it last was.

use rune::{Drag, DragAutoScroll, El, Phase, Picked, Tx, el, row, text};
use rune_kit::line_selection::{Column, LineEffect, LineEvent, LinePoint, LineSelection, Lines};

use super::{Page, Tab, slot};
use crate::app::{App, DraftKey};
use crate::data::diff::{DiffLine, LineKind};
use crate::data::models::{CommentRange, Discussion, FileDiff, Position, fnv1a};
use crate::data::prefs;
use crate::data::store::{Loadable, Store};
use crate::ui::theme::{MEDIUM, Pal, ui};

pub fn enabled() -> bool {
    prefs::read(|p| p.experimental_line_ranges)
}

/// A line of one side of a file's diff, by its number there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Point {
    /// The merge request and the file, hashed: a point has to be `Copy`.
    file: i64,
    old: bool,
    number: i64,
}

impl LinePoint for Point {
    fn joins(&self, other: &Point) -> bool {
        self.file == other.file && self.old == other.old
    }
}

/// A row's line on one side, and the box a comment on it is written in (none where the line
/// takes no comment).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct End {
    at: Point,
    key: Option<DraftKey>,
}

impl End {
    fn of(item: &str, file: &FileDiff, line: &DiffLine, old: bool, key: Option<DraftKey>) -> Option<End> {
        let number = if old { line.old_number } else { line.new_number }?;
        Some(End { at: Point { file: file_of(item, file), old, number }, key })
    }
}

fn file_of(item: &str, file: &FileDiff) -> i64 {
    fnv1a(&format!("{item}|{}", file.id()))
}

/// What a diff row tells the gesture, as `El::data` on its view: its line on each side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowLines {
    old: Option<End>,
    new: Option<End>,
    /// Whether the row draws them side by side, the old on the left.
    split: bool,
}

impl RowLines {
    /// A row of one line: a removed line is the old side's, an added one the new side's, and an
    /// unchanged one both's.
    pub fn line(item: &str, file: &FileDiff, line: &DiffLine, key: Option<DraftKey>) -> RowLines {
        let side = |old: bool| End::of(item, file, line, old, key.clone());
        match line.kind {
            LineKind::Removed => RowLines { old: side(true), ..RowLines::default() },
            LineKind::Added => RowLines { new: side(false), ..RowLines::default() },
            LineKind::Context => RowLines { old: side(true), new: side(false), split: false },
            LineKind::Hunk | LineKind::Note => RowLines::default(),
        }
    }

    /// A row of an old line and a new one, either missing: Split's halves, Inline's changed line.
    pub fn sides(item: &str, file: &FileDiff, old: Option<(&DiffLine, Option<DraftKey>)>, new: Option<(&DiffLine, Option<DraftKey>)>) -> RowLines {
        RowLines {
            old: old.and_then(|(line, key)| End::of(item, file, line, true, key)),
            new: new.and_then(|(line, key)| End::of(item, file, line, false, key)),
            split: false,
        }
    }
}

/// A line's gutter with the experiment on: it hears a press on its numbers (`drag`), and takes
/// one over from its comment button once that press drags up or down. The button keeps its own
/// press, so a click, the keyboard or a screen reader comments on the one line as ever.
pub fn presses(gutter: El) -> El {
    if !enabled() {
        return gutter;
    }
    gutter.on_drag(drag).claims_drag_axis(false)
}

/// Lines `from..=to` of one side of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    file: i64,
    old: bool,
    pub from: i64,
    pub to: i64,
}

impl Span {
    fn of(lines: Lines<Point>) -> Span {
        let (a, b) = (lines.start.number, lines.end.number);
        Span { file: lines.start.file, old: lines.start.old, from: a.min(b), to: a.max(b) }
    }

    fn has(&self, at: Point) -> bool {
        at.file == self.file && at.old == self.old && (self.from..=self.to).contains(&at.number)
    }

    /// "Lines 12–18".
    fn label(&self) -> String {
        label(self.old, self.from, self.to)
    }
}

fn label(old: bool, from: i64, to: i64) -> String {
    format!("{} {from}–{to}", if old { "Old lines" } else { "Lines" })
}

/// The lines of the comment being written in a box: the box, under the last of them, the box
/// of the first, and the lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub key: DraftKey,
    first: DraftKey,
    pub span: Span,
}

/// The lines picked, the gesture picking them, and the range of the comment being written.
#[derive(Default)]
pub struct State {
    lines: LineSelection<Point>,
    /// The selection the press under way found, which cancelling it puts back.
    before: Option<Lines<Point>>,
    /// The ends of those two selections, for their boxes: a `Point` can't carry one.
    seen: Vec<End>,
    pub written: Option<Written>,
}

impl State {
    /// Whether a press on a line is held.
    pub fn tracking(&self) -> bool {
        self.lines.tracking()
    }

    /// The lines picked, top to bottom.
    pub fn picked(&self) -> Option<Span> {
        self.lines.selected().map(Span::of)
    }

    fn key(&self, at: Point) -> Option<DraftKey> {
        self.seen.iter().find(|e| e.at == at).and_then(|e| e.key.clone())
    }

    fn see(&mut self, end: End) {
        if !self.seen.iter().any(|e| e.at == end.at) {
            self.seen.push(end);
        }
    }

    /// Lets go of the ends a long drag passed over.
    fn prune(&mut self) {
        let kept = [self.lines.selected(), self.before];
        self.seen.retain(|e| kept.iter().flatten().any(|l| l.start == e.at || l.end == e.at));
    }

    fn step(&mut self, event: LineEvent<Point>) -> Option<Option<Lines<Point>>> {
        let mut ended = None;
        for LineEffect::Ended(selected) in self.lines.step(event, |at| u32::try_from(at.number).ok()) {
            ended = Some(selected);
        }
        ended
    }

    /// The button went down on `end`'s number. Shift goes on from the lines picked, when `near`
    /// says `end` is in their hunk.
    pub fn press(&mut self, end: End, shift: bool, near: impl Fn(&DraftKey, &DraftKey) -> bool) {
        let Some(key) = end.key.clone() else { return };
        let picked = self.lines.selected();
        let extends = shift && picked.and_then(|l| self.key(l.start)).is_some_and(|from| near(&from, &key));
        self.before = picked;
        let at = end.at;
        self.see(end);
        self.step(LineEvent::Press { at, column: Column::Numbers, shift: extends });
        self.prune();
    }

    /// The held pointer is over `row`. The range goes there when the row has a line of the side
    /// it began on, in the same file and (`near`) the same hunk; else it stays where it was.
    /// Whether it moved.
    pub fn move_to(&mut self, row: &RowLines, near: impl Fn(&DraftKey, &DraftKey) -> bool) -> bool {
        let Some(was) = self.lines.selected().filter(|_| self.tracking()) else { return false };
        let Some(end) = (if was.start.old { &row.old } else { &row.new }).clone() else { return false };
        let (Some(from), Some(to)) = (self.key(was.start), &end.key) else { return false };
        if !was.start.joins(&end.at) || !(end.at == was.start || near(&from, to)) {
            return false;
        }
        let at = end.at;
        self.see(end);
        self.step(LineEvent::Move { at });
        self.prune();
        self.lines.selected() != Some(was)
    }

    /// The button came up. Several lines ask for the box under the last of them; one line stays
    /// picked for a Shift-click to go on from, or is let go of by a click on it.
    pub fn release(&mut self) -> Option<Written> {
        self.before = None;
        let lines = self.step(LineEvent::Release)?.filter(|lines| lines.start != lines.end);
        self.prune();
        let lines = lines?;
        let (first, last) = if lines.start.number <= lines.end.number { (lines.start, lines.end) } else { (lines.end, lines.start) };
        self.key(first).zip(self.key(last)).map(|(first, key)| Written { key, first, span: Span::of(lines) })
    }

    /// The press ended some other way (Escape, the window left): the lines are as it found them.
    pub fn cancel(&mut self) {
        self.step(LineEvent::Cancel);
        self.before = None;
        self.prune();
    }

    /// Lets go of the lines picked, as Escape does. Whether any were.
    pub fn clear(&mut self) -> bool {
        let had = self.lines.selected().is_some();
        self.step(LineEvent::Set(None));
        self.before = None;
        self.seen.clear();
        had
    }

    /// A line's box was opened by its own button: it's a comment on that line, and the lines
    /// picked are let go.
    pub fn alone(&mut self) {
        self.written = None;
        self.clear();
    }

    /// The box under `key` closed, or its comment went out: its range goes with it.
    pub fn forget(&mut self, key: &DraftKey) {
        if self.written.as_ref().is_some_and(|w| &w.key == key) {
            self.written = None;
            self.clear();
        }
    }

    /// Picks lines `first` to `last` of `file` (indices of two lines of one side and one hunk,
    /// top first) as a drag over them would, for a scene. The box to open under the last.
    pub fn pick(&mut self, item: &str, file: &FileDiff, first: usize, last: usize) -> Option<DraftKey> {
        let old = file.lines.get(first)?.kind == LineKind::Removed;
        let row = |l: usize| RowLines::line(item, file, &file.lines[l], Some(DraftKey::Line(item.into(), file.id(), l)));
        let from = if old { row(first).old } else { row(first).new }?;
        self.press(from, false, |_, _| true);
        self.move_to(&row(last), |_, _| one_hunk(file, first, last));
        let written = self.release()?;
        self.written = Some(written.clone());
        Some(written.key)
    }

    /// The range of the comment written under `key`.
    pub fn written(&self, key: &DraftKey) -> Option<&Written> {
        self.written.as_ref().filter(|w| &w.key == key)
    }

    /// What posting the comment under `key`, on a line of `file`, says of its range: nothing
    /// for a comment on one line, the first line of one on several, or an error when the diff
    /// has changed under it since the lines were picked.
    pub fn range(&self, key: &DraftKey, file: &FileDiff) -> Result<Option<CommentRange>, ()> {
        let Some(written) = self.written(key) else { return Ok(None) };
        let (DraftKey::Line(_, in_file, first), DraftKey::Line(_, _, last)) = (&written.first, &written.key) else { return Err(()) };
        let number = |l: &usize| file.lines.get(*l).and_then(|line| if written.span.old { line.old_number } else { line.new_number });
        if in_file != &file.id()
            || first >= last
            || number(first) != Some(written.span.from)
            || number(last) != Some(written.span.to)
            || !one_hunk(file, *first, *last)
        {
            return Err(());
        }
        Ok(Some(CommentRange { first: file.lines[*first].clone(), old_side: written.span.old }))
    }
}

/// Whether lines `a` and `b` of `file` are in one hunk.
fn one_hunk(file: &FileDiff, a: usize, b: usize) -> bool {
    file.lines.get(a.min(b)..=a.max(b)).is_some_and(|run| run.iter().all(|l| l.kind != LineKind::Hunk))
}

/// Whether two lines, by their comment boxes, can be ends of one range: lines of one file's
/// diff, in one hunk. A line shown from a gap is in none, so it takes a comment only alone.
fn near(store: &Store, a: &DraftKey, b: &DraftKey) -> bool {
    let (DraftKey::Line(item, file, a), DraftKey::Line(other, other_file, b)) = (a, b) else { return false };
    if item != other || file != other_file {
        return false;
    }
    let files = store.diffs.get(item).and_then(Loadable::value);
    files.and_then(|files| files.iter().find(|f| &f.id() == file)).is_some_and(|file| one_hunk(file, *a, *b))
}

/// While a press on a line is held, the changes' scroll view scrolls when the pointer nears its
/// top or bottom, so a range can run past what's on screen.
pub(super) fn scrolls(s: &App, view: El) -> El {
    if !(enabled() && s.line_range.tracking()) {
        return view;
    }
    view.scroll_drag_auto_scroll(DragAutoScroll::new(DragAutoScroll::DEFAULT_EDGE_ZONE, DragAutoScroll::DEFAULT_MAX_SPEED).on_pointer_drag(true))
}

/// The row's lines under a point, from what was picked there.
fn row_at(stack: &[Picked]) -> Option<&RowLines> {
    stack.iter().find_map(|p| p.data::<RowLines>())
}

/// The line a press at `x` on a row's gutter is on. Side by side, the left half's is the old
/// one; else a row has the one gutter, which is the new line's unless the row has only an old.
fn pressed(stack: &[Picked], x: f32) -> Option<End> {
    // The row's own element is the outermost that says its lines.
    let view = stack.iter().rfind(|p| p.data::<RowLines>().is_some())?;
    let row = view.data::<RowLines>()?;
    let [left, _, width, _] = view.rect();
    let old = if row.split { x < left + width / 2.0 } else { row.new.is_none() };
    if old { row.old.clone() } else { row.new.clone() }
}

/// A press on a line's gutter (`presses`), with the experiment on. The gutter holds the
/// press, since a drag held by anything around the code would take the code's text selection
/// with it; the lines are read from whatever rows are under the pointer as it moves.
fn drag(s: &mut App, d: &mut Drag, tx: &mut Tx) {
    let [x, y] = d.window_point();
    match d.phase {
        Phase::Down => {
            let shift = tx.mods().shift;
            // Held still while the page scrolls under it, the pointer is over other lines: ask again.
            tx.drag_repeat_next_frame();
            tx.elements_at(x, y, move |s: &mut App, stack: Vec<Picked>, tx: &mut Tx| {
                let Some(end) = pressed(&stack, x).filter(|e| e.key.is_some()) else { return tx.live_only() };
                let App { line_range, store, .. } = s;
                line_range.press(end, shift, |a, b| near(store, a, b));
            });
        }
        Phase::Move => {
            if !s.line_range.tracking() {
                return tx.live_only();
            }
            // Every frame of the hold comes here, and most find the pointer on the line it was on.
            tx.live_only();
            tx.drag_repeat_next_frame();
            tx.elements_at(x, y, |s: &mut App, stack: Vec<Picked>, tx: &mut Tx| {
                let App { line_range, store, .. } = s;
                if !row_at(&stack).is_some_and(|row| line_range.move_to(row, |a, b| near(store, a, b))) {
                    tx.live_only();
                }
            });
        }
        Phase::Up => {
            if !s.line_range.tracking() {
                return tx.live_only();
            }
            if d.escaped() {
                return s.line_range.cancel();
            }
            // A press taken away some other way (the window left, something else took the
            // pointer) ends as letting go there does: the lines stay picked.
            released(s, tx);
        }
    }
}

/// The press ended: several lines open the one box under the last of them, the caret in it.
fn released(s: &mut App, tx: &mut Tx) {
    let Some(written) = s.line_range.release() else { return };
    super::focus_draft(s, tx, &written.key);
    s.line_comment = Some(written.key.clone());
    s.line_range.written = Some(written);
}

/// What posting the comment under `key`, on a line of `file`, says of its lines (`State::range`):
/// nothing with the experiment off, whatever was picked while it was on.
pub fn posting(s: &App, key: &DraftKey, file: &FileDiff) -> Result<Option<CommentRange>, ()> {
    if !enabled() {
        return Ok(None);
    }
    s.line_range.range(key, file)
}

/// Escape lets go of the lines picked, when no box has the keyboard. Whether it had any to.
pub fn escape(s: &mut App) -> bool {
    enabled() && s.line_range.written.is_none() && s.line_range.clear()
}

/// The lines of the thread N or P went to in the changes, when it's on several of file `f`.
fn thread_span(s: &App, page: &Page, f: usize) -> Option<Span> {
    let here = s.spies.get(&page.item.id)?.thread[slot(Tab::Changes)].as_ref()?;
    let position = page.threads.iter().find(|t| t.id == here.what)?.position()?;
    let (old, from, to) = position.lines()?;
    let file = &page.files[f];
    let path = if old { (&position.old_path, &file.old_path) } else { (&position.new_path, &file.new_path) };
    (path.0.as_ref() == Some(path.1)).then(|| Span { file: file_of(&page.item.id, file), old, from, to })
}

/// The tint of a picked line: its amber stripe, and a wash faint enough that an added or removed
/// line under it keeps its own colour. Amber, where a text selection is the accent's and the
/// thread the keys are on is outlined in it.
fn tint(p: &Pal, lit: bool) -> El {
    let cell = el().grow(1.0).min_w(0.0).h_full();
    if !lit {
        return cell;
    }
    cell.fill(p.amber.alpha(if p.dark { 0.055 } else { 0.05 })).child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(3.0).fill(p.amber))
}

/// Dresses a diff row's `view` for the experiment: what it tells the gesture, and the tint of
/// its lines when they're picked, being commented on, or those of the thread the keys are on.
/// `split` rows tint a half each. Nothing changes with the experiment off.
pub(super) fn dress(s: &App, p: &Pal, page: &Page, f: usize, split: bool, view: El, lines: impl FnOnce() -> RowLines) -> El {
    if !enabled() {
        return view;
    }
    let lines = RowLines { split, ..lines() };
    let spans = [s.line_range.picked(), s.line_range.written.as_ref().map(|w| w.span), thread_span(s, page, f)];
    let lit = |side: &Option<End>| side.as_ref().is_some_and(|e| spans.iter().flatten().any(|span| span.has(e.at)));
    let (old, new) = (lit(&lines.old), lit(&lines.new));
    let view = view.data(lines);
    if !(old || new) {
        return view;
    }
    // Over the row and out of its flow, so the code under it keeps its place and its selection.
    let over = row().key("lines-picked").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).inert();
    view.child(if split { over.child(tint(p, old)).child(el().w(1.0)).child(tint(p, new)) } else { over.child(tint(p, true)) })
}

fn caption_text(p: &Pal, words: String) -> El {
    text(words).font(ui(11.0, MEDIUM).features("'tnum' 1")).color(p.secondary).single_line()
}

/// "Lines 12–18", over the box of a comment on several lines.
pub fn caption(s: &App, p: &Pal, key: &DraftKey) -> Option<El> {
    let written = s.line_range.written(key).filter(|_| enabled())?;
    Some(caption_text(p, written.span.label()).key("line-range").pb(6.0))
}

/// What the box under `key`, on line `number`, says while it's empty.
pub fn placeholder(s: &App, key: &DraftKey, number: i64) -> String {
    match s.line_range.written(key).filter(|_| enabled()) {
        Some(written) => format!("Comment on lines {}–{}. Markdown works.", written.span.from, written.span.to),
        None => format!("Comment on line {number}. Markdown works."),
    }
}

/// The lines of a thread on several, as its place reads after the path: ":12–18".
pub fn place(position: &Position) -> Option<String> {
    let (_, from, to) = position.lines().filter(|_| enabled())?;
    Some(format!(":{from}–{to}"))
}

/// "Lines 12–18", heading a thread on several lines where it sits under the last of them.
pub fn thread_caption(p: &Pal, thread: &Discussion) -> Option<El> {
    let (old, from, to) = thread.position()?.lines().filter(|_| enabled())?;
    Some(el().w_full().px(14.0).pt(10.0).child(caption_text(p, label(old, from, to))))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::data::models::MergeRequest;

    const ITEM: &str = "mr";

    /// A file of two hunks. Lines 1–6 are the first's: two unchanged (1 and 2 on both sides),
    /// old line 3 removed, new lines 3 and 4 added, one unchanged (old 4, new 5). Lines 8–10 are
    /// the second's: one unchanged (old 20, new 21), one removed, one added.
    fn two_hunks() -> FileDiff {
        let diff = "@@ -1,4 +1,5 @@\n one\n two\n-three\n+THREE\n+three and a half\n four\n@@ -20,2 +21,2 @@\n twenty\n-twenty-one\n+TWENTY-ONE\n";
        let mut file = crate::fixtures::big_diff(1, 8).remove(0);
        file.diff = diff.into();
        file.lines = DiffLine::parse(diff);
        file
    }

    fn key(file: &FileDiff, l: usize) -> DraftKey {
        DraftKey::Line(ITEM.into(), file.id(), l)
    }

    /// Line `l` of `file` as a row of the unified diff, taking comments.
    fn row_of(file: &FileDiff, l: usize) -> RowLines {
        RowLines::line(ITEM, file, &file.lines[l], Some(key(file, l)))
    }

    /// The end a press on line `l`'s number lands on: a removed line's is the old side's.
    fn end(file: &FileDiff, l: usize) -> End {
        let row = row_of(file, l);
        if file.lines[l].kind == LineKind::Removed { row.old } else { row.new }.expect("a line with a number")
    }

    /// `near`, as the store says it for `file`.
    fn hunks(file: &FileDiff) -> impl Fn(&DraftKey, &DraftKey) -> bool + '_ {
        move |a, b| match (a, b) {
            (DraftKey::Line(_, fa, a), DraftKey::Line(_, fb, b)) => fa == fb && fa == &file.id() && one_hunk(file, *a, *b),
            _ => false,
        }
    }

    fn several(written: Option<Written>) -> Written {
        written.expect("several lines")
    }

    #[test]
    fn a_drag_down_the_numbers_picks_the_lines_it_crosses_and_ends_under_the_last() {
        let file = two_hunks();
        let mut s = State::default();
        s.press(end(&file, 1), false, hunks(&file));
        assert!(s.tracking());
        assert_eq!(s.picked().map(|p| (p.from, p.to)), Some((1, 1)), "the pressed line is picked at once");
        assert!(s.move_to(&row_of(&file, 2), hunks(&file)));
        // The removed line is the old side's: the range began on the new side.
        assert!(!s.move_to(&row_of(&file, 3), hunks(&file)), "a line of the other side leaves the range where it was");
        assert_eq!(s.picked().map(|p| (p.from, p.to)), Some((1, 2)));
        assert!(s.move_to(&row_of(&file, 6), hunks(&file)));
        let written = several(s.release());
        assert_eq!((written.span.from, written.span.to, written.span.old), (1, 5, false));
        assert_eq!(written.key, key(&file, 6), "the box opens under the last line");
        assert_eq!(written.span.label(), "Lines 1–5");
        assert!(!s.tracking());
        assert_eq!(s.picked(), Some(written.span), "the lines stay picked while their comment is written");
        assert_eq!(s.written, None, "the caller keeps the range once the box is open");
    }

    #[test]
    fn a_drag_up_still_ends_under_the_bottom_line() {
        let file = two_hunks();
        let mut s = State::default();
        s.press(end(&file, 6), false, hunks(&file));
        assert!(s.move_to(&row_of(&file, 5), hunks(&file)));
        assert!(s.move_to(&row_of(&file, 1), hunks(&file)));
        let written = several(s.release());
        assert_eq!((written.span.from, written.span.to), (1, 5));
        assert_eq!((written.key.clone(), written.first.clone()), (key(&file, 6), key(&file, 1)));
    }

    #[test]
    fn a_click_on_a_number_picks_its_line_and_a_shift_click_goes_on_from_it() {
        let file = two_hunks();
        let mut s = State::default();
        s.press(end(&file, 2), false, hunks(&file));
        assert_eq!(s.release(), None, "one line opens no box");
        assert_eq!(s.picked().map(|p| (p.from, p.to)), Some((2, 2)));
        s.press(end(&file, 6), true, hunks(&file));
        let written = several(s.release());
        assert_eq!((written.span.from, written.span.to), (2, 5));
        assert_eq!(written.first, key(&file, 2));
        // Shift again, above the range: it goes on from the end the click leaves in place.
        s.press(end(&file, 1), true, hunks(&file));
        let written = several(s.release());
        assert_eq!((written.span.from, written.span.to), (1, 5));
        // A click on the one line picked lets go of it.
        let mut s = State::default();
        s.press(end(&file, 2), false, hunks(&file));
        s.release();
        s.press(end(&file, 2), false, hunks(&file));
        assert_eq!(s.release(), None);
        assert_eq!(s.picked(), None);
    }

    #[test]
    fn a_range_keeps_to_the_side_the_file_and_the_hunk_it_began_in() {
        let file = two_hunks();
        let mut other = two_hunks();
        other.new_path = "src/other.rs".into();
        other.old_path = "src/other.rs".into();
        let mut s = State::default();
        // From the removed line, on the old side: unchanged lines join it, added ones don't.
        s.press(end(&file, 3), false, hunks(&file));
        assert_eq!(s.picked().map(|p| p.old), Some(true));
        assert!(!s.move_to(&row_of(&file, 4), hunks(&file)), "an added line isn't on the old side");
        assert!(s.move_to(&row_of(&file, 2), hunks(&file)));
        assert_eq!(s.picked().map(|p| (p.old, p.from, p.to)), Some((true, 2, 3)));
        assert_eq!(s.picked().map(|p| p.label()).as_deref(), Some("Old lines 2–3"));
        // Another file's line with the same number, and a line of the next hunk.
        assert!(!s.move_to(&row_of(&other, 1), hunks(&file)));
        assert!(!s.move_to(&row_of(&file, 8), hunks(&file)), "the next hunk is another run of lines");
        let written = several(s.release());
        assert_eq!((written.span.from, written.span.to), (2, 3), "it ends where it last was");
        // Shift-clicking into the next hunk starts over there.
        s.press(end(&file, 8), true, hunks(&file));
        assert_eq!(s.release(), None);
        assert_eq!(s.picked().map(|p| (p.old, p.from, p.to)), Some((false, 21, 21)));
    }

    #[test]
    fn escape_puts_back_what_a_drag_found_and_lets_go_of_what_is_picked() {
        let file = two_hunks();
        let mut s = State::default();
        s.press(end(&file, 1), false, hunks(&file));
        s.move_to(&row_of(&file, 2), hunks(&file));
        let first = several(s.release());
        // A second drag, cancelled: the first range is picked again, and can still be gone on from.
        s.press(end(&file, 6), false, hunks(&file));
        s.move_to(&row_of(&file, 5), hunks(&file));
        s.cancel();
        assert!(!s.tracking());
        assert_eq!(s.picked(), Some(first.span));
        s.press(end(&file, 6), true, hunks(&file));
        assert_eq!(several(s.release()).first, key(&file, 1));
        assert!(s.clear());
        assert_eq!(s.picked(), None);
        assert!(!s.clear(), "nothing left to let go of");
    }

    #[test]
    fn a_line_that_takes_no_comment_starts_nothing_and_a_box_of_its_own_lets_go_of_the_lines() {
        let file = two_hunks();
        let mut s = State::default();
        s.press(End { key: None, ..end(&file, 5) }, false, hunks(&file));
        assert!(!s.tracking());
        // Lines picked, then a line's own button opens its box: a comment on that one line.
        s.press(end(&file, 1), false, hunks(&file));
        s.move_to(&row_of(&file, 2), hunks(&file));
        s.written = s.release();
        assert!(s.written.is_some() && s.picked().is_some());
        s.alone();
        assert!(s.written.is_none() && s.picked().is_none());
    }

    #[test]
    fn the_range_is_of_lines_whatever_rows_the_list_has_mounted() {
        let file = crate::fixtures::big_diff(1, 600).remove(0);
        let lines: Vec<usize> = (0..file.lines.len()).filter(|&l| file.lines[l].kind == LineKind::Context).collect();
        let mut s = State::default();
        let near = |_: &DraftKey, _: &DraftKey| true;
        let row = |l: usize| RowLines::line(ITEM, &file, &file.lines[l], Some(DraftKey::Line(ITEM.into(), file.id(), l)));
        s.press(row(lines[0]).new.unwrap(), false, near);
        // The pointer hears only the rows under it: one far down, with none between, is enough.
        assert!(s.move_to(&row(lines[100]), near));
        for &l in &lines[1..100] {
            s.move_to(&row(l), near);
            assert!(s.seen.len() <= 2, "the ends passed over are let go");
        }
        let written = several(s.release());
        let number = |l: usize| file.lines[l].new_number.unwrap();
        assert_eq!((written.span.from, written.span.to), (number(lines[0]), number(lines[99])));
        assert_eq!(written.first, DraftKey::Line(ITEM.into(), file.id(), lines[0]));
    }

    #[test]
    fn posting_says_the_first_line_or_that_the_diff_moved() {
        let file = two_hunks();
        let mut s = State::default();
        assert_eq!(s.range(&key(&file, 6), &file), Ok(None), "a comment on one line has no range");
        s.press(end(&file, 3), false, hunks(&file));
        s.move_to(&row_of(&file, 2), hunks(&file));
        let written = several(s.release());
        s.written = Some(written.clone());
        assert_eq!(written.key, key(&file, 3));
        let range = s.range(&written.key, &file).expect("the lines are where they were").expect("a range");
        assert_eq!((range.first.clone(), range.old_side), (file.lines[2].clone(), true));
        assert_eq!(s.range(&key(&file, 6), &file), Ok(None), "another line's box isn't this range's");
        // The diff changed under it: the lines aren't the ones picked.
        let mut moved = file.clone();
        moved.lines.insert(1, file.lines[1].clone());
        assert_eq!(s.range(&written.key, &moved), Err(()));
        // The box closed, or the comment went out.
        s.forget(&key(&file, 6));
        assert!(s.written.is_some(), "another box closing leaves it");
        s.forget(&written.key);
        assert!(s.written.is_none() && s.picked().is_none());
    }

    // The gesture, driven through the window.

    /// The window on the first review's changes, showing one long file, with the experiment `on`.
    fn changes(on: bool) -> (rune::Runtime<App>, MergeRequest, FileDiff) {
        let mut settings = prefs::Prefs::default();
        settings.experimental_line_ranges = on;
        prefs::set_ephemeral(Some(settings));
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        let files = crate::fixtures::big_diff(1, 600);
        let shown = files.clone();
        rt.update(move |app, _| {
            let (accounts, diffs, threads) = crate::fixtures::load();
            app.store.load_fixture(accounts, diffs, threads);
            let id = app.store.visible_items().first().map(|m| m.id.clone()).expect("a review");
            app.store.select(Some(id.clone()));
            app.store.diffs.insert(id.clone(), Loadable::Loaded(Rc::new(shown)));
            app.store.discussions.insert(id.clone(), Loadable::Loaded(Rc::new(Vec::new())));
            app.detail_tabs.insert(id, Tab::Changes);
        });
        frames(&mut rt, 30);
        let item = rt.state.store.selected_id.as_deref().and_then(|id| rt.state.store.item(id)).cloned().expect("the review");
        (rt, item, files.into_iter().next().unwrap())
    }

    fn frames(rt: &mut rune::Runtime<App>, n: usize) {
        for _ in 0..n {
            rt.frame(1.0 / 60.0);
        }
    }

    /// Where line `l` of `file` is on screen: its code's left edge and its middle, if it's drawn.
    fn line_at(rt: &rune::Runtime<App>, file: &FileDiff, l: usize) -> Option<(f32, f32)> {
        let text = &file.lines[l].text;
        let code = rt.elements().into_iter().find(|e| e.rect[1] > 150.0 && e.rect[1] < 780.0 && e.text.as_deref() == Some(text.as_str()))?;
        Some((code.rect[0], code.rect[1] + code.rect[3] / 2.0))
    }

    /// A point on line `l`'s numbers, or with `plus` on its comment button.
    fn gutter(rt: &rune::Runtime<App>, file: &FileDiff, l: usize, plus: bool) -> (f32, f32) {
        let (x, y) = line_at(rt, file, l).unwrap_or_else(|| panic!("line {l} is on screen"));
        let rect = rt
            .elements()
            .into_iter()
            .find_map(|el| {
                let [left, top, w, h] = el.rect;
                (el.key.as_deref() == Some("gutter") && (left + w - x).abs() < 1.0 && (top..top + h).contains(&y)).then_some(el.rect)
            })
            .expect("the gutter beside the line");
        (if plus { rect[0] + 15.0 } else { rect[0] + rect[2] - 30.0 }, y)
    }

    /// The unchanged lines of `file`, each with words of its own (`fn entry_N`).
    fn plain(file: &FileDiff) -> Vec<usize> {
        (0..file.lines.len()).filter(|&l| file.lines[l].kind == LineKind::Context).collect()
    }

    fn drag(rt: &mut rune::Runtime<App>, from: (f32, f32), to: (f32, f32)) {
        rt.pointer_move(from.0, from.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(from.0, from.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(to.0, to.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(to.0, to.1);
        frames(rt, 3);
    }

    fn caption(rt: &rune::Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some("line-range")).and_then(|e| e.text)
    }

    #[test]
    fn dragging_down_the_numbers_opens_one_box_under_the_last_line() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        let lines = plain(&file);
        let (first, last) = (lines[2], lines[5]);
        let (from, to) = (gutter(&rt, &file, first, false), gutter(&rt, &file, last, false));
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(to.0, to.1);
        frames(&mut rt, 2);
        let tinted = rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("lines-picked")).count();
        let between = file.lines[first..=last].iter().filter(|l| l.kind != LineKind::Removed).count();
        assert_eq!(tinted, between, "the new side's lines from the first to the last are tinted as the pointer crosses them");
        rt.pointer_up(to.0, to.1);
        frames(&mut rt, 3);
        let key = DraftKey::Line(item.id.clone(), file.id(), last);
        assert_eq!(rt.state.line_comment, Some(key.clone()), "the box is under the last line");
        let number = |l: usize| file.lines[l].new_number.unwrap();
        let written = rt.state.line_range.written(&key).expect("the box's range");
        assert_eq!((written.span.from, written.span.to), (number(first), number(last)));
        assert_eq!(caption(&rt), Some(format!("Lines {}–{}", number(first), number(last))));
        // Escape in the box closes it, and the lines are let go.
        let field = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("input") && e.path.contains("changes-rows")).expect("the box").rect;
        rt.pointer_down(field[0] + 20.0, field[1] + 12.0);
        rt.pointer_up(field[0] + 20.0, field[1] + 12.0);
        rt.frame(1.0 / 60.0);
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        frames(&mut rt, 2);
        assert!(rt.state.line_comment.is_none() && rt.state.line_range.picked().is_none() && caption(&rt).is_none());
    }

    #[test]
    fn a_drag_goes_on_when_the_row_it_began_on_has_left_the_list() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        let lines = plain(&file);
        let first = lines[2];
        let from = gutter(&rt, &file, first, false);
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.line_range.tracking());
        // The page scrolls under the held pointer, far enough that the pressed row is unmounted.
        for _ in 0..40 {
            rt.wheel(800.0, 500.0, -300.0);
            rt.frame(1.0 / 60.0);
        }
        frames(&mut rt, 20);
        assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some(file.lines[first].text.as_str())), "the row the press began on is gone");
        assert!(rt.state.line_range.tracking(), "and the press is still held");
        // Held still, the pointer is over another line by now: the range has followed it there.
        let under = rt.state.line_range.picked().expect("the lines so far");
        assert!(under.to > under.from + 50, "it reached the lines scrolled under it: {under:?}");
        let last = *lines.iter().find(|&&l| line_at(&rt, &file, l).is_some_and(|(_, y)| y > 400.0)).expect("a line on screen");
        let to = gutter(&rt, &file, last, false);
        rt.pointer_move(to.0, to.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(to.0, to.1);
        frames(&mut rt, 3);
        let key = DraftKey::Line(item.id.clone(), file.id(), last);
        let written = rt.state.line_range.written(&key).expect("the range ends on the line let go over");
        assert_eq!((written.span.from, written.span.to), (file.lines[first].new_number.unwrap(), file.lines[last].new_number.unwrap()));
        assert_eq!(rt.state.line_comment, Some(key));
    }

    #[test]
    fn a_press_held_at_the_edge_scrolls_the_page_and_one_held_still_rebuilds_nothing() {
        let _serial = crate::test_support::serial();
        let (mut rt, _, file) = changes(true);
        rt.check_live_only(false);
        let at = gutter(&rt, &file, plain(&file)[2], false);
        rt.pointer_move(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        frames(&mut rt, 3);
        let commits = rt.stats.commits;
        frames(&mut rt, 20);
        assert_eq!(rt.stats.commits, commits, "the pointer is asked for every frame, and the view isn't");
        let key = crate::ui::detail::scroll_key(&rt.state.store.selected_id.clone().unwrap(), Tab::Changes);
        let offset = |rt: &rune::Runtime<App>| rt.scroll_offset_f64(&key).unwrap().1;
        let top = offset(&rt);
        rt.pointer_move(at.0, 805.0);
        frames(&mut rt, 30);
        assert!(offset(&rt) > top + 100.0, "the page scrolls under a press held at its bottom edge");
        let picked = rt.state.line_range.picked().expect("the lines so far");
        assert!(picked.to - picked.from > 20, "and the range goes on with it: {picked:?}");
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        frames(&mut rt, 2);
        assert!(!rt.state.line_range.tracking() && rt.state.line_range.picked().is_none(), "Escape ends the press and puts back what it found");
        let rest = offset(&rt);
        frames(&mut rt, 10);
        assert_eq!(offset(&rt), rest, "and the page is still");
    }

    #[test]
    fn shift_click_picks_through_to_another_number_and_escape_lets_go() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        let lines = plain(&file);
        let at = gutter(&rt, &file, lines[1], false);
        drag(&mut rt, at, at);
        assert!(rt.state.line_comment.is_none(), "a click on a number opens nothing");
        assert_eq!(rt.state.line_range.picked().map(|p| p.to - p.from), Some(0));
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        frames(&mut rt, 2);
        assert_eq!(rt.state.line_range.picked(), None, "Escape lets go of the line");
        drag(&mut rt, at, at);
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods { shift: true, ..Default::default() }));
        let to = gutter(&rt, &file, lines[4], false);
        drag(&mut rt, to, to);
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()));
        let key = DraftKey::Line(item.id.clone(), file.id(), lines[4]);
        let written = rt.state.line_range.written(&key).expect("the range");
        assert_eq!(written.span.from, file.lines[lines[1]].new_number.unwrap());
        assert_eq!(rt.state.line_comment, Some(key));
    }

    #[test]
    fn a_click_on_the_comment_button_comments_on_its_line_as_ever() {
        let _serial = crate::test_support::serial();
        for on in [true, false] {
            let (mut rt, item, file) = changes(on);
            let line = plain(&file)[3];
            let at = gutter(&rt, &file, line, true);
            drag(&mut rt, at, at);
            let key = DraftKey::Line(item.id.clone(), file.id(), line);
            assert_eq!(rt.state.line_comment, Some(key), "experiment {on}");
            assert!(rt.state.line_range.written.is_none() && rt.state.line_range.picked().is_none() && caption(&rt).is_none());
        }
    }

    #[test]
    fn in_a_split_diff_each_column_picks_its_own_side() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        rt.update(|_, _| prefs::update(|p| p.diff_mode = crate::data::diff::DiffMode::Split));
        frames(&mut rt, 10);
        let lines = plain(&file);
        let (first, last) = (lines[2], lines[4]);
        // An unchanged line is drawn twice: its numbers are 56 points wide, left of each code.
        let column = |rt: &rune::Runtime<App>, l: usize, old: bool| {
            let text = file.lines[l].text.as_str();
            let mut codes: Vec<[f32; 4]> =
                rt.elements().into_iter().filter(|e| e.rect[1] > 150.0 && e.rect[1] < 780.0 && e.text.as_deref() == Some(text)).map(|e| e.rect).collect();
            codes.sort_by(|a, b| a[0].total_cmp(&b[0]));
            assert_eq!(codes.len(), 2, "line {l} on both sides");
            let code = codes[usize::from(!old)];
            (code[0] - 20.0, code[1] + 8.0)
        };
        for old in [true, false] {
            let (from, to) = (column(&rt, first, old), column(&rt, last, old));
            drag(&mut rt, from, to);
            let key = DraftKey::Line(item.id.clone(), file.id(), last);
            let written = rt.state.line_range.written(&key).unwrap_or_else(|| panic!("a range on the {} side", if old { "old" } else { "new" }));
            let number = |l: usize| if old { file.lines[l].old_number } else { file.lines[l].new_number }.unwrap();
            assert_eq!((written.span.old, written.span.from, written.span.to), (old, number(first), number(last)));
            let said = if old { "Old lines" } else { "Lines" };
            assert_eq!(caption(&rt), Some(format!("{said} {}–{}", number(first), number(last))));
            assert_eq!(rt.state.line_range.range(&key, &file).map(|r| r.map(|r| r.old_side)), Ok(Some(old)));
        }
    }

    #[test]
    fn a_comment_that_lands_lets_go_of_its_lines() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        let lines = plain(&file);
        let (from, to) = (gutter(&rt, &file, lines[2], false), gutter(&rt, &file, lines[3], false));
        drag(&mut rt, from, to);
        let key = DraftKey::Line(item.id.clone(), file.id(), lines[3]);
        assert!(rt.state.line_range.written(&key).is_some());
        // As `App::send` leaves it once the forge has answered: nothing is sent here.
        rt.update(move |s, _| {
            s.posting.insert(7, key);
            s.store.finished.insert(7, true);
            s.settle_posts();
        });
        frames(&mut rt, 2);
        assert!(rt.state.line_comment.is_none() && rt.state.line_range.written.is_none() && rt.state.line_range.picked().is_none());
        assert_eq!(caption(&rt), None);
    }

    #[test]
    fn a_thread_on_several_lines_names_them_where_the_experiment_is_on() {
        let _serial = crate::test_support::serial();
        let end = |line: i64| crate::data::models::RangeEnd { line_code: None, kind: Some("new".into()), old_line: None, new_line: Some(line) };
        let position = Position {
            new_path: Some("a.rs".into()),
            old_path: Some("a.rs".into()),
            new_line: Some(18),
            old_line: None,
            head_sha: None,
            line_range: Some(crate::data::models::LineRange { start: end(12), end: end(18) }),
        };
        for on in [true, false] {
            let mut settings = prefs::Prefs::default();
            settings.experimental_line_ranges = on;
            prefs::set_ephemeral(Some(settings));
            assert_eq!(place(&position), on.then(|| ":12–18".to_string()), "experiment {on}");
        }
        assert_eq!(label(false, 12, 18), "Lines 12–18");
    }

    #[test]
    fn the_comment_button_keeps_its_own_press_and_a_drag_from_it_picks_lines() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        let lines = plain(&file);
        // A screen reader's press, which no pointer makes: the button's own, as with the experiment off.
        let line = lines[3];
        let pressed = rt.accessibility_action_by_role_in(&format!("line:0:{line}"), "button", "Comment on this line", rune::a11y::Action::Click, None);
        assert_eq!(pressed.ok(), Some(true), "the button takes a press of its own");
        frames(&mut rt, 3);
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(item.id.clone(), file.id(), line)));
        assert!(rt.state.line_range.written.is_none() && rt.state.line_range.picked().is_none());
        // Dragged down from the button, the press is the gutter's: the lines it crosses, one box.
        let (first, last) = (lines[0], lines[2]);
        let (from, to) = (gutter(&rt, &file, first, true), gutter(&rt, &file, last, true));
        rt.pointer_move(from.0, from.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(from.0, from.1);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.line_range.tracking(), "the press is the button's until it drags");
        // Down the gutter, past the few points a click may wander.
        for step in 1..=8 {
            let t = step as f32 / 8.0;
            rt.pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(to.0, to.1);
        frames(&mut rt, 3);
        let key = DraftKey::Line(item.id.clone(), file.id(), last);
        let written = rt.state.line_range.written(&key).expect("a range from the button's line");
        assert_eq!((written.span.from, written.span.to), (file.lines[first].new_number.unwrap(), file.lines[last].new_number.unwrap()));
        assert_eq!(rt.state.line_comment, Some(key), "and the button's own press didn't fire");
    }

    #[test]
    fn escape_lets_go_of_the_lines_picked_before_it_closes_find() {
        let _serial = crate::test_support::serial();
        let (mut rt, _, file) = changes(true);
        rt.update(|s, _| crate::ui::detail::find::scene(s, Tab::Changes, "entry_", 0));
        rt.update(|_, _| prefs::update(|p| p.experimental_line_ranges = true));
        frames(&mut rt, 20);
        assert!(crate::ui::detail::find::is_open(&rt.state));
        // A line with a match in it, picked by its number: the row takes both the tint and the marks.
        let line = *plain(&file).iter().find(|&&l| line_at(&rt, &file, l).is_some()).expect("a line on screen");
        let at = gutter(&rt, &file, line, false);
        drag(&mut rt, at, at);
        assert!(rt.state.line_range.picked().is_some() && crate::ui::detail::find::is_open(&rt.state), "picking a line leaves find open");
        assert_eq!(rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("lines-picked")).count(), 1);
        // The lines were picked last, and go first; the bar is still there for the next Escape.
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        frames(&mut rt, 2);
        assert!(rt.state.line_range.picked().is_none() && crate::ui::detail::find::is_open(&rt.state));
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        frames(&mut rt, 2);
        assert!(!crate::ui::detail::find::is_open(&rt.state));
    }

    #[test]
    fn a_press_on_a_number_takes_a_hover_card_down_and_none_opens_while_it_is_held() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| {
            crate::scene_line_range_thread(s);
            prefs::update(|p| p.experimental_hover_cards = true);
        });
        frames(&mut rt, 40);
        let card = |rt: &rune::Runtime<App>| rt.elements().into_iter().any(|e| e.key.as_deref() == Some(crate::ui::hover::SURFACE) && !e.exiting);
        let face =
            rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("hover-person-note-t1-"))).expect("a picture in the thread").rect;
        let face = (face[0] + face[2] / 2.0, face[1] + face[3] / 2.0);
        rt.pointer_move(face.0, face.1);
        frames(&mut rt, 60);
        assert!(card(&rt), "resting on a picture opens its card");
        // A line's number, under the thread.
        let code = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.trim() == "out.flush()?;")).expect("a line on screen").rect;
        let number = (code[0] - 30.0, code[1] + 8.0);
        rt.pointer_move(number.0, number.1);
        rt.pointer_down(number.0, number.1);
        frames(&mut rt, 3);
        assert!(rt.state.line_range.tracking());
        assert!(!card(&rt), "the press takes the card down");
        rt.pointer_move(face.0, face.1);
        frames(&mut rt, 60);
        assert!(!card(&rt) && rt.state.hover.idle(), "and none opens while the lines are being picked");
        rt.pointer_up(face.0, face.1);
        frames(&mut rt, 3);
        assert!(!rt.state.line_range.tracking());
    }

    #[test]
    fn with_the_experiment_off_the_numbers_pick_nothing() {
        let _serial = crate::test_support::serial();
        let (mut rt, _, file) = changes(false);
        let lines = plain(&file);
        let (from, to) = (gutter(&rt, &file, lines[2], false), gutter(&rt, &file, lines[5], false));
        drag(&mut rt, from, to);
        assert!(rt.state.line_comment.is_none() && rt.state.line_range.picked().is_none() && !rt.state.line_range.tracking());
    }

    #[test]
    fn the_code_still_selects_as_text_with_the_experiment_on() {
        let _serial = crate::test_support::serial();
        let (mut rt, _, file) = changes(true);
        let lines = plain(&file);
        let (a, b) = (lines[2], lines[3]);
        let (from, to) = (line_at(&rt, &file, a).unwrap(), line_at(&rt, &file, b).unwrap());
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        rt.pointer_move(from.0 + 0.5, from.1);
        rt.pointer_down(from.0 + 0.5, from.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(to.0 + 400.0, to.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(to.0 + 400.0, to.1);
        rt.frame(1.0 / 60.0);
        rt.key(rune::KeyEvent { key: rune::Key::Command('c'), mods: rune::Mods { cmd: true, ..Default::default() } });
        rt.frame(1.0 / 60.0);
        let copied = clipboard.text().expect("copying wrote the clipboard").to_string();
        assert!(copied.starts_with(file.lines[a].text.as_str()), "{copied:?}");
        assert!(copied.lines().count() >= 2 && rt.state.line_range.picked().is_none() && rt.state.line_comment.is_none());
    }
}
