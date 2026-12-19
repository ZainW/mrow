//! Experimental (Settings → Experimental → Rune's diff view): the Changes tab's diffs drawn by
//! rune-kit's `DiffView`, as a trial beside Mrow's own renderer (`ui::diff`, `data::styler` and
//! the rows of `detail.rs`). Off, none of this runs and the tab is drawn as it always was.
//!
//! # How it sits on the page
//!
//! Mrow's Changes tab is one virtual list: the file list, then every file's lines, scrolling as
//! one page. `DiffView` is its own scroller (its other shape, `whole(true)`, builds every row at
//! once, which a big diff can't afford), so with the experiment on the tab is two parts that
//! don't scroll together: Mrow's own list head and file list on top, the list held to
//! `FILES_ROOM` and scrolling in itself past that, and one `DiffView` under it over every file,
//! taking the rest of the tab. It reads as a file list over an editor. A click in the list, J, K,
//! N, P and V all go through `detail::go`, which drives the kit's `scroll_to_file` and
//! `scroll_to_line` here instead of scrolling the page.
//!
//! The kit's state for a request (`Shown`) is built once per version of its diff (the store's
//! files and the head commit) from `data::kit_diff`, in `follow`, which `poll` runs before every
//! view; after that a poll only compares. Threads arriving change its annotations and nothing
//! else. A request off screen keeps none.
//!
//! # What was found (see the tests at the end for the ones marked *tested*)
//!
//! What the kit's view does that Mrow's doesn't:
//! - Lines picked by their numbers on any file, across both sides (`DiffState::selection`),
//!   and ⌘C copying them (`selected_text`). Mrow's own range picking is one side, one hunk.
//! - A keyboard line cursor: arrows, Home, End, Page Up and Down, Shift to extend, Space to pick,
//!   Return to comment (`DiffState::handle_key`; *tested*). Mrow's diff has no cursor.
//! - A file's header that sticks to the top while its lines scroll (`sticky_headers`).
//! - Unwrapped lines with a horizontal scroll, the two sides of Split in step (`set_wrap(false)`).
//!   Not used here: Mrow wraps, so the trial does.
//! - Editing the new side in place (`start_edit`). Not used: a review reads.
//! - Split draws an added or a deleted file as one column (`single_column`; *tested*).
//! - A row marked for its threads (`marked_line`), and Split's threads under their own side.
//!
//! What Mrow's does that the kit's can't, and so falls back to Mrow's or goes without:
//! - Inline mode: `DiffMode` is `Unified | Split`. Mrow's renderer draws it.
//! - Changed words: Mrow marks each changed word of a pair (`styler::changed_ranges`); the kit
//!   keeps one range per line, first changed word to last (`Line::changes`; *tested*).
//! - A file list order of its own (the guided review) and files left out (the quick filter):
//!   `DiffState` draws its files in order, all of them (`show_only` is one or all). Commits mode
//!   and a comparison between checkpoints are other sets of files with rules of their own. All
//!   four keep Mrow's renderer.
//! - One page with the file list: see above. The list no longer scrolls away with the diff.
//! - A file folded until asked for (a long or generated one) has a line saying so in Mrow's; here
//!   it is folded, and its header unfolds it.
//! - Text selected across lines copies each line's code in Mrow's (all of them, built or not:
//!   `virtual_document_copy`), either side in Split. The kit's rows are a selection group whose
//!   lines are selectable only on the side the pointer is over (`copy_side`), so Select All and
//!   Copy gives the new side's code of the rows it has built, without numbers, and leaves the
//!   removed lines out (*tested*); what's scrolled out of the list isn't copied.
//! - Per-line buttons beyond "+": none. `decorate_row` wraps a whole row and can't reach its gutter.
//! - The sign column ("+", "−"): the kit draws a 3 pt bar instead, and its "+" button sits at the
//!   gutter's right edge, over the end of the new line's number.
//! - A thread in Split spans the row in Mrow's; the kit puts it under its own side, half as wide.
//! - A hunk's header is a line in Mrow's and part of the fold row in the kit's, shown only while
//!   lines above it are folded.
//!
//! What only half works in this trial:
//! - Folding: `set_collapsed` lays out every row again for each file, and there's no way to fold
//!   several at once, so a request opened with its files viewed pays once per file: 58 ms for a
//!   thousand files of sixteen thousand lines, 1.2 ms for forty of nine thousand (the ignored
//!   test `folding_every_file_lays_the_rows_out_once_per_file`, on an optimized build).
//! - A file's header stuck at the top is part of the view, not a row, so each file scrolled past
//!   rebuilds the whole window's view: on a thousand small files that is what the slowest frames
//!   of a scroll are (see the numbers below).
//! - A line with a thread is drawn as a picked line (`marked_line` has no colour of its own), so
//!   it loses its added or removed wash.
//! - Changed words are drawn as rounded marks a little taller than the line, whose lower edge
//!   shows under the stuck header when the line above is just out of sight.
//! - Lines shown from the unchanged ones around a hunk are the kit's own state: Mrow's Find
//!   doesn't search them, and they fold again when the diff is rebuilt (a refresh that changes it).
//! - A comment on several lines needs Comment on several lines switched on too, and keeps Mrow's
//!   rule (one side, one hunk); picked otherwise, the comment goes on the last line alone.
//! - The same request in the main window and a window of its own shares one `Shown`, and so one
//!   scroll position's bookkeeping.
//! - Tab reaches what the kit's view has built (a file's fold head and Viewed, a thread's Reply
//!   and Resolve) and then goes on round the window: the page's own walk (`detail::walk`), which
//!   sends a Tab on to the next row with a stop however far down, reads Mrow's rows and isn't on
//!   this view. A fold does hand the keyboard to its file's head, as there (*tested*).
//! - With Compare changed pictures on, a picture with no lines is compared where the kit has a
//!   file's note (*tested*); an SVG's pictures, which Mrow's page draws over its lines, have no
//!   row to go in.
//! - A changed line holding a raw ESC byte loses it: the kit's parser strips terminal escapes.
//!
//! # What it costs
//!
//! Measured headless on Linux (an optimized `perf` build with the `profile` feature,
//! `RUNE_FRAME_LOG`, a scripted scroll of 13,000 points through the diff; seven runs a side,
//! alternating, on a machine busy with other work; medians, the range in brackets):
//!
//! | | `big-diff` (40 files, 9k lines) | | `huge-diff` (1,000 files, 16k lines) | |
//! |---|---|---|---|---|
//! | | Mrow's | the kit's | Mrow's | the kit's |
//! | first frame | 28.1 ms (27.2–31.5) | 30.2 ms (29.0–31.2) | 27.4 ms (25.6–28.2) | 33.3 ms (32.6–34.7) |
//! | scroll frame, p50 | 1.49 ms (1.47–1.68) | 1.33 ms (1.26–1.42) | 1.50 ms (1.47–1.55) | 1.26 ms (1.22–1.30) |
//! | scroll frame, p95 | 2.45 ms (2.16–3.80) | 2.35 ms (2.13–2.76) | 2.01 ms (1.93–2.28) | 3.55 ms (3.48–3.77) |
//! | peak resident | 77.4 MiB | 68.8 MiB | 76.1 MiB | 73.1 MiB |
//!
//! Neither comes near a frame's 16.7 ms. The kit's first frame carries the conversion (2.5 ms for
//! the 9k lines, 5.9 ms for the 16k; `MROW_KIT_DIFF_TIMING=1` prints it), which is why it's built
//! in `poll` rather than off the thread. A frame that builds rows is half building them and half
//! painting, in both. What a headless run leaves out: presenting to a real surface, a real wheel's
//! cadence and momentum, the pointer's hover, and the pixels of a Retina window. The resident size
//! is the whole process's peak, renderer included.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rune::{Color, El, GrowthSpec, Key, KeyEvent, ScrollSpec, TextStyle, Tx, col, el, row, text};
use rune_kit::Kit;
use rune_kit::diff::{self as kit, Annotation, DiffAction, DiffLook, DiffRowKind, DiffRowMeta, DiffState, DiffView, LineRange, LineRef, PreparedDiff, Side};

use super::{
    Head, PAGE_WIDTH, Page, PageRows, Row, Tab, commits, composer, exports, file_bar, filter, find, guide, hunks, image_diff, is_here, ranges, row_content,
    thread_card, unshown,
};
use crate::app::{App, DraftKey};
use crate::data::diff::{DiffMode, Gap, LineKind, Reveal};
use crate::data::kit_diff as model;
use crate::data::models::{Discussion, FileDiff, MergeRequest, fnv1a};
use crate::data::prefs;
use crate::data::store::Loadable;
use crate::ui::theme::{Pal, mono, ui};

/// How tall the file list gets over the diff before it scrolls in itself: nine of its rows.
const FILES_ROOM: f32 = 234.0;
/// The least the diff keeps of the tab's height, which the file list gives way to.
const DIFF_ROOM: f32 = 220.0;
/// A file's header in the kit's view: Mrow's bar and the hairline under it.
const HEADER: f32 = 37.0;
/// How many rows over a line a jump to it leaves in view.
const LEAD: usize = 4;
/// The key of the scroller the file list is in, and of the card the diff is in.
const FILES: &str = "kit-diff-files";
const CARD: &str = "kit-diff";

pub fn enabled() -> bool {
    prefs::read(|p| p.experimental_kit_diff)
}

/// Whether the Changes tab of `item` is the kit's now: the experiment is on, the diff has
/// loaded with files in it, and nothing the kit's view can't draw is asked for.
pub(super) fn shows(s: &App, item: &MergeRequest) -> bool {
    enabled()
        && prefs::read(|p| p.diff_mode) != DiffMode::Inline
        && !commits::on()
        && !s.store.scoped(&item.id)
        && !guide::enabled(s, item)
        && filter::hide().is_none_or(|hide| hide == crate::data::file_category::Hide::default())
        && s.store.review_files(&item.id).and_then(Loadable::value).is_some_and(|files| !files.is_empty())
}

/// The kit's diffs of the requests on screen, by request.
#[derive(Default)]
pub struct State {
    shown: HashMap<String, Shown>,
    /// What a view reads when its request has none (it never draws one).
    none: DiffState,
}

/// One request's diff as the kit has it, and what it was made from.
struct Shown {
    /// The store's files it was built from, and the commit they're at.
    files: Rc<Vec<FileDiff>>,
    head: Option<String>,
    diff: DiffState,
    /// Mrow's hunk-header indices, in the kit's ordinal order.
    headers: Vec<Vec<usize>>,
    /// Diff indices for the two line numbers reported by the kit's virtual rows.
    indices: Vec<HashMap<(Side, u32), usize>>,
    /// What its annotations were made from: the threads, and the line being commented on.
    threads: Option<Rc<Vec<Discussion>>>,
    composing: Option<DraftKey>,
    /// The lines with a thread on them.
    marked: HashSet<(usize, Side, u32)>,
    /// Files whose text was asked for, for the lines around their hunks, and hasn't come.
    asked: HashSet<usize>,
    /// Whether a file waits for a click (a long or a generated one), or was folded last time.
    waits: bool,
    folded: bool,
}

fn line_indices(file: &FileDiff) -> HashMap<(Side, u32), usize> {
    let mut indices = HashMap::new();
    for (l, line) in file.lines.iter().enumerate() {
        for (side, number) in [(Side::New, line.new_number), (Side::Old, line.old_number)] {
            if let Some(n) = number.and_then(|n| u32::try_from(n).ok()) {
                indices.entry((side, n)).or_insert(l);
            }
        }
    }
    indices
}

impl State {
    fn diff(&self, id: &str) -> &DiffState {
        self.shown.get(id).map_or(&self.none, |shown| &shown.diff)
    }

    fn diff_mut(&mut self, id: &str) -> &mut DiffState {
        match self.shown.get_mut(id) {
            Some(shown) => &mut shown.diff,
            None => &mut self.none,
        }
    }

    /// The kit's state for request `id`, for the tests.
    #[cfg(test)]
    pub fn of(&self, id: &str) -> Option<&DiffState> {
        self.shown.get(id).map(|shown| &shown.diff)
    }
}

/// A file's key among those folded: a comparison between checkpoints has its own, and never shows here.
fn fold_key(id: &str, file: &FileDiff) -> String {
    format!("{id}|{}", file.id())
}

/// Each poll, before the view: the kit's state of every request on screen is what the store
/// has now. Whether anything drawn changed.
pub fn follow(s: &mut App, tx: &mut Tx) -> bool {
    if !enabled() {
        // Off: nothing is kept, and nothing below runs.
        if !s.kit_diff.shown.is_empty() {
            s.kit_diff.shown.clear();
        }
        return false;
    }
    let ids: Vec<String> = crate::ui::windows::on_screen(s).into_iter().map(str::to_string).collect();
    s.kit_diff.shown.retain(|id, _| ids.contains(id));
    let mut changed = false;
    for id in &ids {
        // A request is converted when its Changes tab is first shown, not while it's read elsewhere.
        if s.tab(id) == Tab::Changes || s.kit_diff.shown.contains_key(id) {
            changed |= sync(s, tx, id);
        }
    }
    changed
}

/// Brings request `id`'s state up to the store, building it the first time.
fn sync(s: &mut App, tx: &mut Tx, id: &str) -> bool {
    let Some(item) = s.store.item(id).filter(|item| shows(s, item)) else {
        return s.kit_diff.shown.remove(id).is_some();
    };
    let outside = item.is_open() && item.kind().comments_outside_diff();
    let mode = if prefs::read(|p| p.diff_mode) == DiffMode::Split { kit::DiffMode::Split } else { kit::DiffMode::Unified };
    let mut said = None;
    let App { store, kit_diff, collapsed, expanded_large, line_comment, .. } = s;
    let Some(files) = store.review_files(id).and_then(Loadable::value) else { return false };
    let head = store.diff_refs.get(id).map(|refs| refs.head_sha.as_str());
    let mut changed = false;
    if !kit_diff.shown.get(id).is_some_and(|shown| Rc::ptr_eq(&shown.files, files) && shown.head.as_deref() == head) {
        // `MROW_KIT_DIFF_TIMING=1` says what building it took, for comparing the two renderers.
        let timed = std::env::var_os("MROW_KIT_DIFF_TIMING").map(|_| std::time::Instant::now());
        let converted = model::files(files);
        let parsed = timed.map(|t| t.elapsed());
        // Mrow wraps a diff's lines, so the kit's do: the same lines are on screen in both.
        let diff = PreparedDiff::with_options(converted, mode, true, None).into_state();
        if let (Some(t), Some(parsed)) = (timed, parsed) {
            let lines: usize = files.iter().map(|f| f.lines.len()).sum();
            let (parsed, all) = (parsed.as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 1e3);
            eprintln!(
                "kit-diff: {} files, {lines} lines, {} rows: parsed and paired in {parsed:.2} ms, laid out in {:.2} ms",
                files.len(),
                diff.row_count(),
                all - parsed
            );
        }
        let shown = Shown {
            files: files.clone(),
            head: head.map(str::to_string),
            diff,
            headers: files
                .iter()
                .map(|file| file.lines.iter().enumerate().filter_map(|(l, line)| (line.kind == LineKind::Hunk).then_some(l)).collect())
                .collect(),
            indices: files.iter().map(line_indices).collect(),
            threads: None,
            composing: None,
            marked: HashSet::new(),
            asked: HashSet::new(),
            waits: files.iter().any(super::waits_for_click),
            folded: false,
        };
        kit_diff.shown.insert(id.to_string(), shown);
        changed = true;
    }
    let Some(shown) = kit_diff.shown.get_mut(id) else { return changed };
    if shown.diff.mode() != mode {
        shown.diff.set_mode(mode);
        changed = true;
    }
    // Folds are Mrow's (`collapsed`, and the long files asked for): one key per file serves
    // both, and with nothing folded there is nothing to look up.
    if shown.waits || shown.folded || !collapsed.is_empty() {
        let mut any = false;
        for (f, file) in files.iter().enumerate() {
            let key = fold_key(id, file);
            let folded = collapsed.contains(&key) || (super::waits_for_click(file) && !expanded_large.contains(&key));
            any |= folded;
            if shown.diff.collapsed(f) != folded {
                // Folded from its header stuck at the top, the file's own header comes back there.
                let stuck = folded && shown.diff.sticky_file() == Some(f);
                // Hand focus back to the file header if folding removes the focused control.
                let under = format!("/rows/df{f}.");
                let loses_focus = folded
                    && tx.focused_path().is_some_and(|path| {
                        (path.contains(&under) && path.contains("/notes/"))
                            || (path.contains("/kit-diff/")
                                && (path.ends_with(&format!("/exports-{f}-trigger")) || path.contains(&format!("/export-jump-{f}-"))))
                    });
                if loses_focus {
                    tx.focus_when_shown_in(format!("file-{f}"), "fold", tx.focus_visible());
                }
                shown.diff.set_collapsed(f, folded);
                if stuck || loses_focus {
                    tx.instant();
                    shown.diff.scroll_to_file(f, tx);
                }
                changed = true;
            }
        }
        shown.folded = any;
    }
    // Threads and the comment being written sit under their lines as annotations.
    let threads = store.discussions.get(id).and_then(Loadable::value);
    let composing = line_comment.as_ref().filter(|key| key.item() == id);
    let same_threads = match (&shown.threads, threads) {
        (Some(was), Some(now)) => Rc::ptr_eq(was, now),
        (None, None) => true,
        _ => false,
    };
    if !same_threads || shown.composing.as_ref() != composing {
        if shown.composing.is_some() && composing.is_none() {
            // The box closed, or its comment went out: the lines picked for it are let go.
            shown.diff.set_selection(None);
        }
        let (notes, marked) = annotations(files, threads.map_or(&[], |t| t.as_slice()), head, composing, outside);
        shown.diff.set_annotations(notes);
        shown.marked = marked;
        shown.threads = threads.cloned();
        shown.composing = composing.cloned();
        changed = true;
    }
    // A file's text asked for from a fold of unchanged lines: in, or failed.
    if !shown.asked.is_empty() {
        let asked: Vec<usize> = shown.asked.iter().copied().collect();
        for f in asked {
            let Some(file) = files.get(f) else { continue };
            let text = head.and_then(|sha| store.file_texts.get(&format!("{sha}|{}", file.new_path)));
            match text {
                Some(Loadable::Loaded(lines)) => {
                    shown.diff.attach_file_text(f, lines.join("\n"));
                }
                Some(Loadable::Loading) => continue,
                Some(Loadable::Failed(e)) => {
                    shown.diff.fail_file_text(f);
                    said = Some(format!("Couldn’t load the file: {e}"));
                }
                _ => shown.diff.fail_file_text(f),
            }
            shown.asked.remove(&f);
            changed = true;
        }
    }
    if let Some(said) = said {
        s.store.show(&said);
    }
    changed
}

/// The annotations of a request's threads and of the comment being written, and the lines with
/// a thread on them. A thread's is named by its index among the request's ("t3"), the comment
/// box's "c".
fn annotations(
    files: &[FileDiff],
    threads: &[Discussion],
    head: Option<&str>,
    composing: Option<&DraftKey>,
    outside: bool,
) -> (Vec<Annotation>, HashSet<(usize, Side, u32)>) {
    let mut notes = Vec::new();
    let mut marked = HashSet::new();
    for (t, thread) in threads.iter().enumerate() {
        let Some((f, l)) = super::line_of(thread, head, files) else { continue };
        let Some(at) = model::at(&files[f].lines[l]) else { continue };
        marked.insert((f, at.side, at.line));
        notes.push(Annotation::new(f, at, format!("t{t}")));
    }
    let on = |file: &str| files.iter().position(|f| f.id() == file);
    match composing {
        Some(DraftKey::Line(_, file, l)) => {
            if let Some((f, at)) = on(file).and_then(|f| Some((f, model::at(files[f].lines.get(*l)?)?))) {
                notes.push(Annotation::new(f, at, "c"));
            }
        }
        Some(DraftKey::Context(_, file, new)) if outside => {
            if let Some((f, line)) = on(file).zip(u32::try_from(*new).ok()) {
                notes.push(Annotation::new(f, LineRef::new(Side::New, line), "c"));
            }
        }
        _ => {}
    }
    (notes, marked)
}

/// `App::on_rest`: the kit's coloured chunks and its other layout go; they're made again when drawn.
pub fn rest(s: &App) {
    for shown in s.kit_diff.shown.values() {
        shown.diff.rest();
    }
}

/// What a comment box of request `id` is found in when the Changes tab is the kit's: the card of
/// its diff, where a thread's reply and a line's comment are annotations. None on another tab,
/// or when the tab is Mrow's own, whose boxes are in the page's list.
pub(super) fn holds(s: &App, id: &str) -> Option<&'static str> {
    (s.tab(id) == Tab::Changes && s.kit_diff.shown.contains_key(id)).then_some(CARD)
}

/// The state of `id`'s Changes tab, made now if a jump got here before the poll did.
fn ready<'a>(s: &'a mut App, tx: &mut Tx, id: &str) -> Option<&'a mut Shown> {
    if !enabled() {
        return None;
    }
    sync(s, tx, id);
    s.kit_diff.shown.get_mut(id)
}

/// J, K, a click in the file list: file `f`'s header at the top of the kit's view. False when the
/// tab isn't the kit's, and the page scrolls as it always did.
pub(super) fn to_file(s: &mut App, tx: &mut Tx, id: &str, f: usize) -> bool {
    let Some(shown) = ready(s, tx, id) else { return false };
    shown.diff.scroll_to_file(f, tx);
    true
}

/// The top of the tab: the file list's, and the first file's header.
pub(super) fn to_top(s: &mut App, tx: &mut Tx, id: &str) {
    if to_file(s, tx, id, 0) {
        tx.scroll_to_instant(FILES, 0.0, 0.0);
    }
}

/// N, P, a thread's link: line `l` of file `f` (its index in the file's diff), a few lines under
/// the header so the lines before it show too, as Mrow's own jump leaves them.
pub(super) fn to_line(s: &mut App, tx: &mut Tx, id: &str, f: usize, l: usize) -> bool {
    let Some(shown) = ready(s, tx, id) else { return false };
    let diff = &mut shown.diff;
    let Some(at) = shown.files.get(f).and_then(|file| model::at(file.lines.get(l)?)) else {
        diff.scroll_to_file(f, tx);
        return true;
    };
    // First to the line itself, which unfolds its file; then to the line a few rows over it.
    diff.scroll_to_line(f, at, tx);
    let over = diff.row_of_line(f, at.side, at.line).and_then(|r| {
        let rows = (r.saturating_sub(LEAD)..r).filter_map(|r| diff.row_meta(r));
        let mut lines = rows.skip_while(|m| m.file != f || m.kind != DiffRowKind::Line);
        lines.next().and_then(|m| m.new_line.map(|n| LineRef::new(Side::New, n)).or(m.old_line.map(|n| LineRef::new(Side::Old, n))))
    });
    if let Some(over) = over {
        diff.scroll_to_line(f, over, tx);
    }
    true
}

pub(super) fn to_hunk(s: &mut App, tx: &mut Tx, id: &str, f: usize, l: usize) -> bool {
    let Some(shown) = ready(s, tx, id) else { return false };
    if let Some((ordinal, at)) = shown.headers[f].binary_search(&l).ok().and_then(|h| Some((h, first_line(shown, f, h)?))) {
        shown.diff.scroll_to_line(f, at, tx);
        if shown.diff.hidden(f, ordinal).is_some_and(|n| n > 0) {
            // A kit hunk header is part of its gap row, above the first line. The gap has
            // no public scroll target; address the same virtual row the kit gives its gap.
            let root = view_key(id);
            let gap = format!("df{f}.g{ordinal}");
            tx.scroll_into_view_in(root.clone(), gap.clone());
            tx.scroll_key_to(format!("{root}/scroll-scroll-area/scroll/rows/{gap}"), HEADER);
        }
    }
    true
}

fn first_line(shown: &Shown, f: usize, h: usize) -> Option<LineRef> {
    let line = shown.diff.files().get(f)?.hunks.get(h)?.lines.first()?;
    line.new.map(|n| LineRef::new(Side::New, n)).or(line.old.map(|n| LineRef::new(Side::Old, n)))
}

pub(super) fn hidden(s: &App, id: &str, f: usize, gap: usize) -> Option<i64> {
    s.kit_diff.shown.get(id)?.diff.hidden(f, gap).map(i64::from)
}

pub(super) fn reveal_context(s: &mut App, tx: &mut Tx, id: &str, f: usize, gaps: &[(usize, Gap, Reveal)]) -> bool {
    let Some(shown) = ready(s, tx, id) else { return false };
    let mut needs_text = false;
    for &(gap, _, how) in gaps {
        let how = match how {
            Reveal::Down => kit::Expand::Down,
            Reveal::Up => kit::Expand::Up,
            Reveal::All => kit::Expand::All,
        };
        needs_text |= shown.diff.request_expand(f, gap, how);
    }
    if needs_text {
        fetch(s, id, f);
    }
    true
}

/// Find's current match, on line `l` of file `f`: scrolled to unless it's on screen already.
pub(super) fn to_found(s: &mut App, tx: &mut Tx, id: &str, f: usize, l: usize) -> bool {
    let Some(shown) = ready(s, tx, id) else { return false };
    let Some(at) = shown.files.get(f).and_then(|file| model::at(file.lines.get(l)?)) else { return true };
    let on_screen = shown.diff.row_of_line(f, at.side, at.line).is_some_and(|r| {
        let rows = shown.diff.visible_rows();
        // The rows at the ends are behind the header and the find bar, or cut by the bottom.
        r > rows.start + 2 && r + 2 < rows.end
    });
    if !on_screen {
        shown.diff.scroll_to_line(f, at, tx);
    }
    true
}

/// The comment box under the lines `range` names, as the kit's "+" and Return ask for it. Several
/// lines get one comment when Mrow can post it (one side, one hunk, the experiment on); else the
/// box goes under the last of them.
fn comment(s: &mut App, tx: &mut Tx, id: &str, range: LineRange) {
    let Some(shown) = s.kit_diff.shown.get(id) else { return };
    let files = shown.files.clone();
    let Some(file) = files.get(range.file) else { return };
    let Some(item) = s.store.item(id) else { return };
    if !item.is_open() {
        return;
    }
    let outside = item.kind().comments_outside_diff();
    let (first, last) = if (range.start.side, range.start.line) <= (range.end.side, range.end.line) || range.start.side != range.end.side {
        (range.start, range.end)
    } else {
        (range.end, range.start)
    };
    tx.instant();
    if ranges::enabled() && first != last && first.side == last.side {
        if let (Some(a), Some(b)) = (model::index(file, first), model::index(file, last)) {
            if let Some(key) = s.line_range.pick(id, file, a.min(b), a.max(b)) {
                super::focus_draft(s, tx, &key);
                s.line_comment = Some(key);
                return;
            }
            s.line_range.clear();
        }
    }
    let key = match model::index(file, last) {
        Some(l) => DraftKey::Line(id.to_string(), file.id(), l),
        // A line shown from the unchanged ones around a hunk, where the forge takes a comment there.
        None if outside && last.side == Side::New => DraftKey::Context(id.to_string(), file.id(), i64::from(last.line)),
        None => return,
    };
    super::comment_on_line(s, tx, key);
}

/// Whether the "+" shows on line `at` of `file`: any line of the diff, and one outside it where
/// the forge takes a comment there.
fn takes_comment(file: Option<&FileDiff>, at: LineRef, outside: bool) -> bool {
    file.is_some_and(|file| model::index(file, at).is_some() || (outside && at.side == Side::New))
}

/// The kit's own keys on the diff: the line cursor (arrows, Home, End, Page Up and Down, with
/// Shift to pick lines), Space, Return to comment, Escape and ⌘C. Its j, k, ] and [ are left
/// out: J and K are Mrow's next and previous file, and the brackets its commits.
fn key(s: &mut App, ev: &KeyEvent, tx: &mut Tx, id: &str) -> bool {
    if let Key::Text(t) = &ev.key
        && matches!(t.as_str(), "j" | "k" | "[" | "]")
    {
        return false;
    }
    let Some(shown) = s.kit_diff.shown.get_mut(id) else { return false };
    match shown.diff.handle_key(ev, tx) {
        DiffAction::Ignored => false,
        DiffAction::Comment(range) => {
            let outside = s.store.item(id).is_some_and(|item| item.kind().comments_outside_diff());
            let file = s.kit_diff.shown.get(id).and_then(|shown| shown.files.get(range.file));
            if takes_comment(file, range.end, outside) {
                comment(s, tx, id, range);
            }
            true
        }
        // A cursor's step is as frequent as a scroll: it lands at once.
        _ => {
            tx.instant();
            true
        }
    }
}

/// The window's keys, after Mrow's own: the kit's on the request in front, when its Changes tab
/// is the kit's and nothing else has the keyboard.
pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !enabled() {
        return false;
    }
    let Some(id) = s.store.selected_id.clone().filter(|id| s.tab(id) == Tab::Changes && s.kit_diff.shown.contains_key(id)) else { return false };
    key(s, ev, tx, &id)
}

/// The key of a request's `DiffView`: a request's id has slashes, which a key's path can't.
fn view_key(id: &str) -> String {
    format!("kit-diff-{:x}", fnv1a(id))
}

pub(super) fn scroll_key(id: &str) -> String {
    format!("{}/scroll-scroll-area/scroll", view_key(id))
}

/// A translucent `tint` over `under`, as the renderer blends one: in sRGB's own encoding. The
/// kit flattens a tint itself, but in linear light, which comes out brighter than the same tint
/// painted by Mrow's rows; flattened here first, a line is the colour it is in Mrow's.
fn flat(tint: Color, under: Color) -> Color {
    let encode = |c: f32| if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    let decode = |c: f32| if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let mix = |over: f32, under: f32| decode(encode(under) + (encode(over) - encode(under)) * tint.a);
    Color { r: mix(tint.r, under.r), g: mix(tint.g, under.g), b: mix(tint.b, under.b), a: 1.0 }
}

/// Mrow's colours on the kit's diff: the paper, the added and removed washes and their words,
/// the well for what's folded or missing, the accent for the comment button.
fn look(p: &Pal, k: &Kit) -> DiffLook {
    let (added, removed) = (flat(p.added_line, p.paper), flat(p.removed_line, p.paper));
    let picked = flat(p.amber.alpha(if p.dark { 0.16 } else { 0.14 }), p.paper);
    DiffLook::from_kit(k)
        .bg(p.paper)
        .text(p.text)
        .muted(p.secondary)
        .faint(p.tertiary)
        .border(p.line)
        .header(p.paper)
        .hover(p.hover)
        .added(added, added, flat(p.added_word, added))
        .added_bar(p.green)
        .added_number(p.secondary)
        .added_count(p.green)
        .removed(removed, removed, flat(p.removed_word, removed))
        .removed_bar(p.red)
        .removed_number(p.secondary)
        .removed_count(p.removed)
        .gap(p.well)
        .separator(p.well)
        .empty(p.well)
        .selected(picked, picked)
        .selection(k.selection())
        .accent(p.accent, p.paper)
}

/// The face of the code: Mrow's, on rows as tall as Mrow's (its 18 pt line and a point over and under).
fn code_font() -> TextStyle {
    TextStyle { line_height: 20.0, ..mono(12.0, 400.0) }
}

/// The Changes tab with the kit's view in it, or None when the tab is Mrow's own.
pub(super) fn page(s: &App, page: &Rc<Page>, lists: &PageRows, open: Tab) -> Option<El> {
    let item = &page.item;
    if !shows(s, item) || !s.kit_diff.shown.contains_key(&item.id) {
        return None;
    }
    let id = item.id.clone();
    let panel = col().key(super::scroll_key(&id, Tab::Changes)).w_full().min_h(0.0);
    let rows = lists.rows.clone();
    // The list's rows are Mrow's: its head, the files and folders, and its closing edge.
    let head = rows.iter().position(|row| *row == Row::ListHead)?;
    if rows.last() != Some(&Row::ListEnd) {
        return None;
    }
    let last = rows.len() - 1;
    // On a return visit the summary and the file list scroll together. The All changes button
    // can land at the file list's toolbar even if many files are listed above it.
    let start = if head == 0 { 1 } else { 0 };
    let files = {
        let (page, rows, keys) = (page.clone(), rows.clone(), lists.keys.clone());
        let list = col().key(Tab::Changes.list_key()).w_full().growth(GrowthSpec::default()).virtual_rows_version(&(id.as_str(), lists.version)).virtual_rows(
            last - start,
            26.0,
            move |_: &App, i| std::borrow::Cow::Owned(keys[i + start].clone()),
            move |s: &App, i| row_content(s, &page, Tab::Changes, &rows, i + start),
        );
        col().key(FILES).w_full().max_h(FILES_ROOM).min_h(0.0).shrink().child(list).scroll(ScrollSpec { stick_bottom: false })
    };
    let body = col()
        .w_full()
        .max_w(PAGE_WIDTH)
        .grow(1.0)
        .min_h(0.0)
        .children((head == 0).then(|| row_content(s, page, Tab::Changes, &rows, 0)))
        .child(files)
        .child(row_content(s, page, Tab::Changes, &rows, last))
        .child(card(s, page));
    let body = row().w_full().grow(1.0).min_h(0.0).px(44.0).pt(14.0).pb(16.0).justify_center().child(body);
    if open != Tab::Changes {
        // Kept in the tree, as Mrow's tabs are: the diff is where it was left when it shows again.
        return Some(panel.hidden(true).child(body));
    }
    Some(panel.grow(1.0).role("tabpanel").label(Tab::Changes.title()).child(body))
}

/// The kit's view in its card: one diff over every file, with Mrow's header, threads and
/// comment box in it.
fn card(s: &App, page: &Rc<Page>) -> El {
    let p = &page.look.p;
    let k = &*page.look.k;
    let item = &page.item;
    let id = item.id.clone();
    let outside = item.is_open() && item.kind().comments_outside_diff();
    let (get, get_mut) = (id.clone(), id.clone());
    let mut view = DiffView::new(move |s: &App| s.kit_diff.diff(&get), move |s: &mut App| s.kit_diff.diff_mut(&get_mut))
        .key(view_key(&id))
        .look(look(p, k))
        .code_font(code_font())
        .header_height(HEADER)
        .scroll_bar(true)
        .on_scroll_offset(s.review_history.watch(&id, Tab::Changes, true))
        .file_header({
            let page = page.clone();
            move |s: &App, f, collapsed| header(s, &page, f, collapsed)
        })
        .file_note({
            let page = page.clone();
            move |s: &App, f| note(s, &page, f)
        })
        .annotation({
            let page = page.clone();
            move |s: &App, a: &Annotation| under_line(s, &page, a)
        })
        .marked_line({
            let id = id.clone();
            move |s: &App, f, side, line| s.kit_diff.shown.get(&id).is_some_and(|shown| shown.marked.contains(&(f, side, line)))
        })
        .on_fetch_text({
            let id = id.clone();
            move |s: &mut App, f, _: &mut Tx| fetch(s, &id, f)
        })
        // Not `on_visible_file`: the kit rebuilds the whole view each time that reports, and the
        // file at the top is read from the rows here, which rebuilds only when a mark goes.
        .on_visible_rows({
            let id = id.clone();
            move |s: &mut App, rows| spied(s, &id, rows)
        });
    if item.is_open() {
        let files = page.files.clone();
        let on = id.clone();
        view = view
            .on_comment(move |s: &mut App, range, tx: &mut Tx| comment(s, tx, &on, range))
            .comment_filter(move |f, at| takes_comment(files.get(f), at, outside));
    }
    if find::open_on(s, &id) {
        let page = page.clone();
        view = view.text_highlights(move |s: &App, f, at| match model::index(&page.files[f], at) {
            Some(l) => find::on_line(s, &page, f, l),
            None => Vec::new(),
        });
    }
    let keys = id.clone();
    let exported = crate::data::exports::by_file(&page.files);
    {
        let page = page.clone();
        view = view.decorate_row(move |s, meta, header| {
            let f = meta.file;
            let lines = &exported[f];
            if meta.kind != DiffRowKind::FileHeader || lines.is_empty() {
                return hunk_header(s, &page, meta, header);
            }
            let mut row = col().w_full().child(header);
            if s.kit_diff.diff(&page.item.id).collapsed(f) {
                return row;
            }
            let p = &page.look.p;
            let key = s.fold_key(&page.item.id, &page.files[f].id());
            row = row.child(exports::disclosure(s, p, &page, f));
            if s.expanded_exports.contains(&key) {
                row = row.children(lines.iter().map(|&l| exports::item(p, &page, f, l)));
            }
            row
        });
    }
    // The card is the diff's Tab stop: the kit's own would take j and k for its hunks.
    col()
        .key(CARD)
        .role("group")
        .label("Changed lines")
        .w_full()
        .grow(1.0)
        .min_h(DIFF_ROOM)
        .radius(10.0)
        .border(1.0, p.strong_line)
        .clip_rounded(10.0)
        .fill(p.paper)
        .focusable(true)
        .keyboard_focus_only()
        .focus_ring(2.0, 1.0, p.accent)
        // A line's tint and its comment button follow the pointer down the diff at once, as
        // Mrow's do: the kit's would fade out behind it, leaving a trail.
        .hover_motion_within(rune::Anim::INSTANT, rune::Anim::INSTANT)
        .on_key(move |s: &mut App, ev: &KeyEvent, tx: &mut Tx| key(s, ev, tx, &keys))
        .child(view.build(s, k))
}

fn ordinal(shown: &Shown, meta: DiffRowMeta) -> Option<usize> {
    let hunks = &shown.diff.files().get(meta.file)?.hunks;
    if let DiffRowKind::Gap(gap) = meta.kind {
        return (!hunks.is_empty()).then(|| gap.min(hunks.len() - 1));
    }
    let (side, n) = meta.new_line.map(|n| (Side::New, n)).or(meta.old_line.map(|n| (Side::Old, n)))?;
    hunks.partition_point(|h| h.first(side) <= n).checked_sub(1)
}

fn header_on(shown: &Shown, meta: DiffRowMeta) -> Option<(usize, usize)> {
    let h = ordinal(shown, meta)?;
    match meta.kind {
        DiffRowKind::Gap(g) => (g == h).then_some((h, *shown.headers.get(meta.file)?.get(h)?)),
        DiffRowKind::Line if shown.diff.hidden(meta.file, h) == Some(0) => {
            let first = first_line(shown, meta.file, h)?;
            let here = match first.side {
                Side::New => meta.new_line,
                Side::Old => meta.old_line,
            };
            (here == Some(first.line)).then_some((h, *shown.headers.get(meta.file)?.get(h)?))
        }
        _ => None,
    }
}

fn hunk_header(s: &App, page: &Page, meta: DiffRowMeta, body: El) -> El {
    let id = &page.item.id;
    let Some((_, l)) = s.kit_diff.shown.get(id).and_then(|shown| header_on(shown, meta)) else { return body };
    let p = &page.look.p;
    let picked = hunks::is_current(s, id, meta.file, l);
    if matches!(meta.kind, DiffRowKind::Gap(_)) {
        return el().w_full().child(body).children(hunks::header_mark(p, picked));
    }
    let title = &page.files[meta.file].lines[l].text;
    col().w_full().child(el().w_full().child(super::diff::hunk(p, title)).children(hunks::header_mark(p, picked))).child(body)
}

/// A file's header in the kit's view: Mrow's bar, flat, with a hairline under it while its lines show.
fn header(s: &App, page: &Page, f: usize, collapsed: bool) -> El {
    let p = &page.look.p;
    let Some(file) = page.files.get(f) else { return el() };
    let (id, fid, waits) = (page.item.id.clone(), file.id(), super::waits_for_click(file));
    let bar = file_bar(s, p, page, f, !collapsed, move |s: &mut App| {
        let key = s.fold_key(&id, &fid);
        // A long or a generated file is folded until its lines are asked for.
        if waits && !s.collapsed.contains(&key) && !s.expanded_large.contains(&key) {
            s.expanded_large.insert(key);
        } else {
            s.toggle_collapsed(&id, &fid);
        }
    });
    col().w_full().h_full().fill(p.paper).child(bar.h(HEADER - 1.0)).child(el().w_full().h(1.0).fill(p.line))
}

/// What stands in for the lines of a file with none: Mrow's words for it, or with Compare changed
/// pictures on, a picture's old and new versions as Mrow's own page shows them. (An SVG's, which
/// Mrow's page draws over its lines, has no row here: the kit has one only where there are none.)
fn note(s: &App, page: &Page, f: usize) -> El {
    let p = &page.look.p;
    if image_diff::enabled() && page.files.get(f).is_some_and(|file| file.lines.is_empty() && image_diff::compares(file)) {
        return image_diff::compare(s, p, &page.look.k, page, f);
    }
    let said = page.files.get(f).and_then(|file| unshown(&page.item, file)).unwrap_or_else(|| "No changes to show.".into());
    row().w_full().py(14.0).center().fill(p.paper).role("note").label(said.clone()).child(text(said).font(ui(12.0, 400.0)).color(p.secondary))
}

/// What hangs under a line: a thread's card, or the comment box, as Mrow's own rows hang them.
fn under_line(s: &App, page: &Page, a: &Annotation) -> El {
    let p = &page.look.p;
    let k = &*page.look.k;
    let item = &page.item;
    if let Some(thread) = a.id.strip_prefix('t').and_then(|t| page.threads.get(t.parse::<usize>().ok()?)) {
        let here = is_here(s, item, Tab::Changes, thread);
        return el().w_full().px(14.0).py(8.0).fill(p.well).child(thread_card(s, p, k, item, thread, Head::Bare, here).max_w(760.0));
    }
    let Some(key) = s.line_comment.clone().filter(|key| key.item() == item.id) else { return el() };
    let number = match (&key, page.files.get(a.file)) {
        (DraftKey::Line(_, _, l), Some(file)) => file.lines.get(*l).and_then(|line| line.new_number.or(line.old_number)).unwrap_or(0),
        _ => i64::from(a.at.line),
    };
    let says = ranges::placeholder(s, &key, number);
    col().w_full().px(14.0).py(10.0).fill(p.well).children(ranges::caption(s, p, &key)).child(composer(s, p, k, key, &says, "Comment", true).max_w(760.0))
}

/// A fold of unchanged lines was opened and the kit has no text for file `f`: the store loads
/// it, as Mrow's own "20 more" does, and `sync` hands it over when it's in.
fn fetch(s: &mut App, id: &str, f: usize) {
    let Some(file) = s.kit_diff.shown.get(id).and_then(|shown| shown.files.get(f)).cloned() else { return };
    let Some(item) = s.store.item(id).cloned() else { return };
    if s.store.expandable(&item, &file) {
        s.store.load_file_text(&item, &file);
    }
    // Asked or not (offline, or no commit to read it at), the poll settles it: a fold never waits forever.
    if let Some(shown) = s.kit_diff.shown.get_mut(id) {
        shown.asked.insert(f);
    }
}

/// The rows on screen changed: where the reader is, for J, K, N, P and V, and whether a mark
/// went with the row it was on (which rebuilds).
fn spied(s: &mut App, id: &str, rows: std::ops::Range<usize>) -> bool {
    let Some(shown) = s.kit_diff.shown.get(id) else { return false };
    let (diff, files) = (&shown.diff, &shown.files);
    let spy = s.spies.entry(id.to_string()).or_default();
    let metas = || rows.clone().filter_map(|r| diff.row_meta(r));
    let first = diff.row_meta(rows.start);
    spy.top = first.map(|m| m.file);
    let top_hunk = first.and_then(|m| Some((m.file, *shown.headers.get(m.file)?.get(ordinal(shown, m)?)?)));
    let mut unmarked = spy.hunks.observe(top_hunk, s.review_history.user_turn(id, true));
    // Where the first row sits in the order N and P go: its file, and its line in the file's diff.
    spy.first[0] = match first {
        Some(m) => {
            let at = m.new_line.map(|n| LineRef::new(Side::New, n)).or(m.old_line.map(|n| LineRef::new(Side::Old, n)));
            let line = at.and_then(|at| shown.indices.get(m.file)?.get(&(at.side, at.line)).copied());
            (m.file, line.unwrap_or(if m.kind == DiffRowKind::FileHeader { 0 } else { usize::MAX }))
        }
        None => (0, 0),
    };
    let header = |f: usize| metas().any(|m| m.file == f && m.kind == DiffRowKind::FileHeader);
    if let Some(aim) = spy.aimed {
        // Kept only while the view's end stops its header reaching the top.
        if !(rows.end >= diff.row_count() && header(aim)) {
            spy.aimed = None;
        }
    }
    if let Some(picked) = &mut spy.file {
        let here = spy.top == Some(picked.what) || header(picked.what);
        picked.shown |= here;
        if !here && picked.shown {
            spy.file = None;
            unmarked = true;
        }
    }
    if let Some(picked) = &mut spy.thread[0] {
        let on = match picked.row {
            Row::Line(f, l) | Row::Merged(f, _, l) => Some((f, l)),
            Row::Split(f, old, new) => new.or(old).map(|l| (f, l)),
            _ => None,
        };
        let at = on.and_then(|(f, l)| Some((f, model::at(files.get(f)?.lines.get(l)?)?)));
        let here = at.and_then(|(f, at)| diff.row_of_line(f, at.side, at.line)).is_some_and(|r| rows.contains(&r));
        picked.shown |= here;
        if !here && picked.shown {
            spy.thread[0] = None;
            unmarked = true;
        }
    }
    unmarked
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Mods, Runtime};

    use super::*;
    use crate::data::diff::LineKind;

    /// The window as `main` builds it on `scene`, on settings that are never saved.
    fn window(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(move |s, _| scene(s));
        frames(&mut rt);
        rt
    }

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn id(rt: &Runtime<App>) -> String {
        rt.state.store.selected_id.clone().expect("a request is open")
    }

    fn diff(rt: &Runtime<App>) -> &DiffState {
        rt.state.kit_diff.of(&id(rt)).expect("the kit's view shows the request")
    }

    fn files(rt: &Runtime<App>) -> Rc<Vec<FileDiff>> {
        rt.state.store.diffs.get(&id(rt)).and_then(Loadable::value).cloned().expect("its changes")
    }

    /// Whether an element's text starts with `start`. The kit's wrapped code has zero-width
    /// spaces where a long line may break, which aren't the line's.
    fn starts(text: Option<&str>, start: &str) -> bool {
        text.is_some_and(|t| t.replace('\u{200b}', "").starts_with(start))
    }

    /// The first element whose text starts with `start`.
    fn text_at(rt: &Runtime<App>, start: &str) -> Option<[f32; 4]> {
        rt.elements().into_iter().find(|e| starts(e.text.as_deref(), start)).map(|e| e.rect)
    }

    fn has_key(rt: &Runtime<App>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn press(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent::from(key));
        frames(rt);
    }

    fn letter(rt: &mut Runtime<App>, c: &str) {
        press(rt, Key::Text(c.into()));
    }

    #[test]
    fn off_the_tab_is_mrows_and_nothing_is_kept() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_changes);
        assert!(!enabled());
        assert!(rt.state.kit_diff.shown.is_empty());
        assert!(!has_key(&rt, "kit-diff") && !has_key(&rt, FILES));
        // Mrow's own rows draw the lines.
        assert!(rt.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("line:0:"))));
    }

    #[test]
    fn exported_changes_disclosure_is_under_the_kits_file_header() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            crate::scene_kit_diff_top(s);
            let id = s.store.selected_id.clone().unwrap();
            s.store.diffs.insert(id, Loadable::Loaded(Rc::new(crate::fixtures::exported_changes())));
        });
        assert!(has_key(&rt, CARD) && has_key(&rt, "exports-0-trigger"));
        rt.update(|_, tx| tx.focus("exports-0-trigger", true));
        press(&mut rt, Key::Enter);
        assert!(has_key(&rt, "export-jump-0-1"));
        rt.update(|_, tx| tx.focus("export-jump-0-1", true));
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.spies[&id(&rt)].file.as_ref().unwrap().row, Row::Line(0, 1));
    }

    #[test]
    fn on_one_diff_view_draws_every_file_under_mrows_file_list() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_kit_diff_top);
        assert!(has_key(&rt, "kit-diff") && has_key(&rt, FILES));
        // The page lists no line of its own: the kit draws them.
        assert!(!rt.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("line:"))));
        let all = files(&rt);
        let st = diff(&rt);
        assert_eq!(st.files().len(), all.len());
        for (kit, mrow) in st.files().iter().zip(all.iter()) {
            assert_eq!(kit.path(), mrow.path());
        }
        // The list is over the diff, and both are on screen.
        let list = text_at(&rt, "0 of 3 viewed").expect("the list's head");
        let code = text_at(&rt, "pub struct ExportJob").expect("the first file's code");
        assert!(list[1] < code[1]);
        // A file's header is Mrow's: its Viewed checkbox is in it.
        assert!(rt.elements().iter().any(|e| e.role == "checkbox" && e.label.as_deref() == Some("Viewed")));
    }

    #[test]
    fn inline_and_commits_keep_mrows_renderer() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        assert!(has_key(&rt, "kit-diff"));
        rt.update(|_, _| prefs::update(|p| p.diff_mode = DiffMode::Inline));
        frames(&mut rt);
        assert!(!has_key(&rt, "kit-diff"));
        assert!(rt.state.kit_diff.shown.is_empty());
        assert!(rt.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("line:0:"))));
        // Back in a mode the kit has, it's the kit's again.
        rt.update(|_, _| prefs::update(|p| p.diff_mode = DiffMode::Split));
        frames(&mut rt);
        assert!(has_key(&rt, "kit-diff"));
        assert_eq!(diff(&rt).mode(), kit::DiffMode::Split);
        rt.update(|_, _| prefs::update(|p| p.commits_mode = true));
        frames(&mut rt);
        assert!(!has_key(&rt, "kit-diff"));
    }

    /// Where the kit has each annotation: (file, side, line, name).
    fn notes(rt: &Runtime<App>) -> Vec<(usize, Side, u32, String)> {
        let mut notes: Vec<_> = diff(rt).annotations().iter().map(|a| (a.file, a.at.side, a.at.line, a.id.clone())).collect();
        notes.sort();
        notes
    }

    #[test]
    fn threads_and_a_pending_draft_sit_under_their_lines_in_both_modes() {
        let _serial = crate::test_support::serial();
        for scene in [crate::scene_kit_diff as fn(&mut App), crate::scene_kit_diff_split_thread] {
            let rt = window(scene);
            let all = files(&rt);
            let threads = rt.state.store.discussions.get(&id(&rt)).and_then(Loadable::value).cloned().unwrap();
            let on = |thread: &str| threads.iter().position(|t| t.id == thread).map(|t| format!("t{t}")).unwrap();
            // The fixture's threads: two on job.rs (new lines 28 and 31), one on exports.ts.
            let notes = notes(&rt);
            assert!(notes.contains(&(0, Side::New, 28, on("t1"))), "{notes:?}");
            assert!(notes.iter().any(|(f, side, line, _)| (*f, *side, *line) == (0, Side::New, 31)), "{notes:?}");
            assert!(notes.iter().all(|(f, side, line, _)| model::index(&all[*f], LineRef::new(*side, *line)).is_some()));
            // The jump put the thread's line under the header, with the thread under the line.
            let line = text_at(&rt, "        while let Some(rows)").expect("the thread's line is on screen");
            let thread = text_at(&rt, "Should the flush be optional?").expect("the thread is on screen");
            assert!(thread[1] > line[1] && thread[1] - line[1] < 90.0, "{line:?} {thread:?}");
            // The reply held in my review is in it, marked: under the thread's first comments,
            // which in Split's half a row is past the window's end.
            if std::ptr::fn_addr_eq(scene, crate::scene_kit_diff as fn(&mut App)) {
                let pending = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.text.as_deref().is_some_and(|t| t.contains("comment there would settle")))
                    .expect("the pending reply")
                    .rect;
                assert!(pending[1] > thread[1]);
                assert!(text_at(&rt, "Pending").is_some());
            }
            // The lines with a thread on them are marked.
            let shown = &rt.state.kit_diff.shown[&id(&rt)];
            assert!(shown.marked.contains(&(0, Side::New, 28)) && !shown.marked.contains(&(0, Side::New, 27)));
        }
    }

    /// The kit's "+" on the row whose code starts with `start`, pressed.
    fn press_plus(rt: &mut Runtime<App>, start: &str, right: bool) {
        let line = rt
            .elements()
            .into_iter()
            .filter(|e| starts(e.text.as_deref(), start))
            .map(|e| e.rect)
            .reduce(|a, b| if (b[0] > a[0]) == right { b } else { a })
            .expect("the line is on screen");
        let plus = rt
            .elements()
            .into_iter()
            .filter(|e| e.role == "button" && e.label.as_deref() == Some("Comment on this line"))
            .filter(|e| (e.rect[1] - line[1]).abs() < 6.0 && e.rect[0] < line[0])
            .map(|e| e.rect)
            .reduce(|a, b| if b[0] > a[0] { b } else { a })
            .expect("the line has a comment button");
        let (x, y) = (plus[0] + plus[2] / 2.0, plus[1] + plus[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    #[test]
    fn the_plus_opens_mrows_box_on_the_line_it_is_on() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        let all = files(&rt);
        press_plus(&mut rt, "    cursor: Option<RowId>,", false);
        // The removed line, old line 15.
        let l = all[0].lines.iter().position(|l| l.kind == LineKind::Removed && l.old_number == Some(15)).unwrap();
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(id(&rt), all[0].id(), l)));
        assert!(notes(&rt).contains(&(0, Side::Old, 15, "c".into())));
        // Mrow's own box is under it, as the kit's annotation "c".
        let line = text_at(&rt, "    cursor: Option<RowId>,").unwrap();
        let hint = rt.elements().into_iter().find(|e| e.role == "button" && e.label.as_deref() == Some("Cancel")).expect("the box's Cancel").rect;
        assert!(hint[1] > line[1]);
        assert!(rt.elements().iter().any(|e| e.path.contains("/a.c/") && e.path.ends_with("/input")));
        // The caret is in it: `focus_draft` looks in the kit's card, not in the page's list.
        let caret = focused(&rt).expect("the box has the keyboard");
        assert!(caret.contains("/kit-diff/") && caret.contains("/a.c/"), "{caret}");
        // Cancel closes it, and the annotation goes.
        rt.update(|s, _| {
            let key = s.line_comment.clone().unwrap();
            super::super::cancel(s, &key);
        });
        frames(&mut rt);
        assert_eq!(rt.state.line_comment, None);
        assert!(!notes(&rt).iter().any(|n| n.3 == "c"));
    }

    /// The path of what has the keyboard.
    fn focused(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.focused && !e.exiting).map(|e| e.path)
    }

    /// N as the keys pick a thread: `thread` of the changes, with the view on its line.
    fn pick(rt: &mut Runtime<App>, thread: &'static str) {
        rt.update(move |s, tx| {
            let jump = super::super::pick_thread(s, Tab::Changes, thread).expect("the thread is on a line");
            super::super::go(s, tx, jump);
        });
        frames(rt);
    }

    #[test]
    fn e_and_r_act_on_the_thread_the_keys_are_on_under_its_line() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        pick(&mut rt, "t1");
        // The thread is drawn under its line in the kit's view, and it's the one the keys are on.
        assert!(text_at(&rt, "Should the flush be optional?").is_some());
        letter(&mut rt, "e");
        assert_eq!(rt.state.store.asked_resolved, [("t1".to_string(), true)]);
        // R opens its reply box there, with the caret in it.
        letter(&mut rt, "r");
        let caret = focused(&rt).expect("the reply box has the keyboard");
        assert!(caret.contains("/kit-diff/") && caret.contains("reply-"), "{caret}");
        assert!(text_at(&rt, "Add to Review").is_some());
        assert!(text_at(&rt, "Reply Now").is_some());
        let key = DraftKey::Reply(id(&rt), "t1".into());
        rt.update(move |s, _| {
            s.draft_mut(&key).text = "I'll take another look.".into();
            s.store.answer = Some(Ok(()));
            s.store.bg.inert = true;
        });
        rt.key(KeyEvent { key: Key::Enter, mods: Mods { cmd: true, ..Default::default() } });
        frames(&mut rt);
        assert_eq!(rt.state.store.busy.as_deref(), Some("Adding to your review…"));
    }

    #[test]
    fn tab_reaches_a_files_head_and_a_fold_hands_the_keyboard_back_to_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff);
        // A file's bar is Mrow's, with what its controls gained: the fold head and Viewed are stops.
        let stops = |rt: &Runtime<App>, key: &str| rt.elements().iter().any(|e| e.focusable && e.key.as_deref() == Some(key) && e.path.contains("/kit-diff/"));
        assert!(stops(&rt, "fold") && stops(&rt, "viewed") && stops(&rt, "reply"));
        // The keyboard on the thread's Reply, under a line of the first file: folded, the file's
        // head has it, as in Mrow's own page.
        rt.update(|_, tx| tx.focus_in("thread-t1", "reply", true));
        frames(&mut rt);
        assert!(focused(&rt).is_some_and(|path| path.contains("/notes/") && path.ends_with("/reply")), "{:?}", focused(&rt));
        let (item, all) = (rt.state.store.selected().cloned().unwrap(), files(&rt));
        rt.update(move |s, _| s.toggle_collapsed(&item.id, &all[0].id()));
        frames(&mut rt);
        assert!(diff(&rt).collapsed(0));
        assert!(focused(&rt).is_some_and(|path| path.contains("file-0") && path.ends_with("/fold")), "{:?}", focused(&rt));
        // Tab from the last stop the view has built goes on as Rune's own Tab does: the page's walk
        // (`detail::walk`) isn't asked, and nothing scrolls.
        let rows = diff(&rt).visible_rows();
        for _ in 0..40 {
            rt.key(KeyEvent::from(Key::Tab));
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(diff(&rt).visible_rows(), rows);
        assert!(focused(&rt).is_some());
    }

    #[test]
    fn undo_and_a_bare_escape_are_left_to_the_window() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        rt.update(|s, tx| {
            let undo = KeyEvent { key: Key::Command('z'), mods: Mods { cmd: true, ..Default::default() } };
            assert!(!on_key(s, &undo, tx), "⌘Z is the window's: a snooze's Undo");
            assert!(!on_key(s, &KeyEvent::from(Key::Escape), tx), "with no lines picked, Escape is nothing of the kit's");
            assert!(!on_key(s, &KeyEvent::from(Key::Tab), tx));
        });
    }

    #[test]
    fn a_changed_picture_is_compared_where_the_kit_has_a_files_note() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_kit_diff_picture);
        assert!(has_key(&rt, CARD));
        // Mrow's own row for it, in the kit's view: its three ways of comparing, and both sides.
        let inside = |start: &str| rt.elements().iter().any(|e| e.path.contains("/kit-diff/") && starts(e.text.as_deref(), start));
        assert!(inside("Side by Side") && inside("Before") && inside("After"));
        // Its captions are under its control, the pictures between.
        let drawn = |start: &str| {
            rt.elements().into_iter().find(|e| e.rect[3] > 0.0 && e.path.contains("/kit-diff/") && starts(e.text.as_deref(), start)).map(|e| e.rect)
        };
        let (control, caption) = (drawn("Side by Side").unwrap(), drawn("Before").unwrap());
        assert!(caption[1] > control[1] + 100.0, "{control:?} {caption:?}");
        // A file that isn't a picture after all keeps the notice it always had.
        assert_eq!(rt.state.kit_diff.of(&id(&rt)).map(|st| st.files().len()), Some(5));
    }

    #[test]
    fn in_split_the_plus_of_each_side_comments_on_that_side() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_split);
        let all = files(&rt);
        // Old line 15 and new line 15 share a row: the left button is the old line's.
        press_plus(&mut rt, "    cursor: Option<RowId>,", false);
        let old = all[0].lines.iter().position(|l| l.kind == LineKind::Removed && l.old_number == Some(15)).unwrap();
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(id(&rt), all[0].id(), old)));
        press_plus(&mut rt, "    cursor: Cursor,", true);
        let new = all[0].lines.iter().position(|l| l.kind == LineKind::Added && l.new_number == Some(15)).unwrap();
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(id(&rt), all[0].id(), new)));
        assert!(notes(&rt).contains(&(0, Side::New, 15, "c".into())));
    }

    #[test]
    fn several_lines_get_one_comment_when_mrow_can_post_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        let (id, all) = (id(&rt), files(&rt));
        let range = LineRange { file: 0, start: LineRef::new(Side::New, 24), end: LineRef::new(Side::New, 27) };
        let line = |n: i64| all[0].lines.iter().position(|l| l.new_number == Some(n) && l.kind == LineKind::Added).unwrap();
        // With Comment on several lines off, the box goes under the last line alone.
        rt.update({
            let id = id.clone();
            move |s, tx| comment(s, tx, &id, range)
        });
        frames(&mut rt);
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(id.clone(), all[0].id(), line(27))));
        assert!(rt.state.line_range.written.is_none());
        // With it on, the comment is on the four of them, as Mrow's own drag makes it.
        rt.update({
            let id = id.clone();
            move |s, tx| {
                prefs::update(|p| p.experimental_line_ranges = true);
                comment(s, tx, &id, range)
            }
        });
        frames(&mut rt);
        let key = DraftKey::Line(id.clone(), all[0].id(), line(27));
        assert_eq!(rt.state.line_comment, Some(key.clone()));
        let written = rt.state.line_range.written(&key).expect("the lines are the comment's");
        assert_eq!((written.span.from, written.span.to), (24, 27));
        let posted = ranges::posting(&rt.state, &key, &all[0]).expect("the range still stands").expect("a range");
        assert_eq!(posted.first.new_number, Some(24));
        assert!(text_at(&rt, "Lines 24–27").is_some());
    }

    #[test]
    fn a_new_thread_is_one_annotation_more_and_the_diff_is_not_built_again() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        let id = id(&rt);
        let (built, before) = (diff(&rt).files_ptr(), notes(&rt).len());
        // The store hands out the threads again with one more, on new line 20 of job.rs.
        rt.update({
            let id = id.clone();
            move |s, _| {
                let mut threads = s.store.discussions.get(&id).and_then(Loadable::value).map(|t| t.as_ref().clone()).unwrap();
                let mut thread = threads[0].clone();
                thread.id = "t-new".into();
                for note in &mut thread.notes {
                    note.id += 9_000;
                    if let Some(position) = &mut note.position {
                        position.new_line = Some(20);
                    }
                }
                threads.push(thread);
                s.store.discussions.insert(id, Loadable::Loaded(Rc::new(threads)));
            }
        });
        frames(&mut rt);
        assert_eq!(notes(&rt).len(), before + 1);
        assert!(notes(&rt).iter().any(|(f, side, line, _)| (*f, *side, *line) == (0, Side::New, 20)));
        assert_eq!(diff(&rt).files_ptr(), built, "the kit's files are the ones it was built with");
    }

    #[test]
    fn j_and_k_are_mrows_files_and_the_arrows_move_the_kits_cursor() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        assert_eq!((diff(&rt).cursor(), diff(&rt).visible_file()), (None, 0));
        // The first file's header is at the top of the view: J goes on to the second's, as
        // Mrow's step does, on the kit's scroller.
        letter(&mut rt, "j");
        assert_eq!(diff(&rt).visible_file(), 1);
        assert!(diff(&rt).visible_rows().start > 20);
        assert_eq!(diff(&rt).cursor(), None, "j is not the kit's next hunk");
        letter(&mut rt, "k");
        assert_eq!((diff(&rt).visible_file(), diff(&rt).visible_rows().start), (0, 0));
        // Down puts the kit's cursor on a line; Shift-Down picks two.
        press(&mut rt, Key::Down);
        let at = diff(&rt).cursor().expect("a line has the cursor");
        assert_eq!(at.file, 0);
        rt.key(KeyEvent { key: Key::Down, mods: Mods { shift: true, ..Default::default() } });
        frames(&mut rt);
        let picked = diff(&rt).selection().expect("two lines are picked");
        assert_eq!(picked.start, at.at);
        assert_ne!(picked.end, at.at);
        // Escape lets go of them.
        press(&mut rt, Key::Escape);
        assert_eq!(diff(&rt).selection(), None);
    }

    #[test]
    fn v_folds_the_file_in_the_kits_view_and_goes_on() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        let rows = diff(&rt).row_count();
        assert!(!diff(&rt).collapsed(0));
        // V on the file at the top marks it viewed and folds it, in the kit's view too.
        letter(&mut rt, "v");
        assert!(diff(&rt).collapsed(0), "viewed, the file is folded");
        assert!(diff(&rt).row_count() < rows);
        let (item, all) = (rt.state.store.selected().cloned().unwrap(), files(&rt));
        assert_eq!(rt.state.store.viewed(&all[0], &item), crate::data::store::Viewed::Yes);
        // Its header unfolds it again.
        rt.update(move |s, _| s.toggle_collapsed(&item.id, &all[0].id()));
        frames(&mut rt);
        assert!(!diff(&rt).collapsed(0));
        assert_eq!(diff(&rt).row_count(), rows);
    }

    #[test]
    fn a_fold_of_unchanged_lines_opens_from_the_file_the_store_has() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_context);
        let rows = diff(&rt).row_count();
        assert!(!diff(&rt).can_expand(0), "the kit has only the patch");
        let hidden = diff(&rt).hidden(0, 0).expect("the lines over the first hunk are counted");
        assert!(hidden > 0);
        // Its own button asks for the lines, the store's text is handed over, and they show.
        let show = rt
            .elements()
            .into_iter()
            .find(|e| e.role == "button" && e.label.as_deref().is_some_and(|l| l.starts_with("Show ") && l.contains("hidden line")))
            .expect("the fold's button")
            .rect;
        let (x, y) = (show[0] + show[2] / 2.0, show[1] + show[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(&mut rt);
        assert!(diff(&rt).can_expand(0));
        assert_eq!(diff(&rt).hidden(0, 0), Some(0));
        assert!(diff(&rt).row_count() >= rows + hidden as usize - 1, "the fold's lines are rows now");
        assert!(text_at(&rt, "//! The ledger export").is_some(), "the file's first line is drawn");
    }

    #[test]
    fn a_file_whose_text_cannot_be_had_folds_back_instead_of_waiting() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        let id = id(&rt);
        // Offline, and nothing kept: the fold says so and stays as it was.
        rt.update({
            let id = id.clone();
            move |s, _| {
                s.kit_diff.diff_mut(&id).request_expand(0, 0, kit::Expand::All);
                fetch(s, &id, 0);
            }
        });
        assert!(diff(&rt).gap_pending(0, 0));
        frames(&mut rt);
        assert!(!diff(&rt).gap_pending(0, 0));
        assert!(rt.state.kit_diff.shown[&id].asked.is_empty());
    }

    #[test]
    fn find_paints_its_matches_and_stepping_scrolls_the_kits_view() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        rt.update(|s, tx| {
            prefs::update(|p| p.experimental_find = true);
            find::open(s, tx);
        });
        frames(&mut rt);
        for c in "exportStatus".chars() {
            rt.key(KeyEvent::from(Key::Text(c.to_string())));
        }
        frames(&mut rt);
        // "exportStatus" is in the second file only: its line isn't on screen until Return goes there.
        let (id, all) = (id(&rt), files(&rt));
        let l = all[1].lines.iter().position(|l| l.text.contains("exportStatus")).expect("the fixture has the word");
        let at = model::at(&all[1].lines[l]).unwrap();
        rt.update(|s, tx| {
            find::step(s, tx, true);
        });
        frames(&mut rt);
        let row = diff(&rt).row_of_line(1, at.side, at.line).expect("the line has a row");
        assert!(diff(&rt).visible_rows().contains(&row), "{row} in {:?}", diff(&rt).visible_rows());
        assert!(rt.state.find.is_some() && id == rt.state.store.selected_id.clone().unwrap());
    }

    #[test]
    fn split_draws_an_added_file_as_one_column_and_a_changed_one_as_two() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_kit_diff_split);
        let all = files(&rt);
        let added = all.iter().position(|f| f.new_file).expect("the fixture adds a file");
        assert_eq!(diff(&rt).single_column(added), Some(Side::New));
        assert_eq!(diff(&rt).single_column(0), None);
    }

    #[test]
    fn the_kit_marks_one_run_of_changed_words_where_mrow_marks_each() {
        let _serial = crate::test_support::serial();
        // Two words change, far apart on the line.
        let file = crate::fixtures::big_diff(1, 2).remove(0);
        let file =
            FileDiff { diff: "@@ -1 +1 @@\n-let total = price * count + tax; // old\n+let sum = price * count + tax; // new\n".into(), ..file }.prepared();
        let kit = model::file(&file);
        let added = kit.hunks[0].lines.iter().find(|l| l.kind == kit::LineKind::Added).unwrap();
        assert_eq!(added.changes.len(), 1, "one range, first changed word to last");
        let (_, mrow) = crate::data::styler::changed_ranges(&file.lines[1].text, &file.lines[2].text).expect("the lines pair");
        assert_eq!(mrow.len(), 2, "Mrow marks `sum` and `new` each");
        assert!(added.changes[0].start <= mrow[0].start && added.changes[0].end >= mrow[1].end);
    }

    /// What folding costs in the kit: `set_collapsed` lays every row out again, and there is no
    /// way to fold several files in one go. Run with `--ignored --nocapture` on an optimized
    /// build to see it; it asserts nothing about time.
    #[test]
    #[ignore = "a measurement: run it on an optimized build"]
    fn folding_every_file_lays_the_rows_out_once_per_file() {
        for (count, lines) in [(40, 300), (1000, 20)] {
            let files = crate::fixtures::big_diff(count, lines);
            let started = std::time::Instant::now();
            let mut st = PreparedDiff::with_options(model::files(&files), kit::DiffMode::Unified, true, None).into_state();
            let built = started.elapsed();
            let rows = st.row_count();
            let started = std::time::Instant::now();
            for f in 0..files.len() {
                st.set_collapsed(f, true);
            }
            let folded = started.elapsed();
            assert_eq!(st.row_count(), files.len());
            let started = std::time::Instant::now();
            for f in 0..files.len() {
                st.set_collapsed(f, false);
            }
            let unfolded = started.elapsed();
            assert_eq!(st.row_count(), rows);
            eprintln!(
                "{count} files, {rows} rows: built in {:.2} ms; every file folded in {:.2} ms, unfolded in {:.2} ms",
                built.as_secs_f64() * 1e3,
                folded.as_secs_f64() * 1e3,
                unfolded.as_secs_f64() * 1e3
            );
        }
    }

    #[test]
    fn select_all_and_copy_takes_the_new_sides_code_without_numbers() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_kit_diff_top);
        let line = text_at(&rt, "pub struct ExportJob").expect("a line of code");
        let (x, y) = (line[0] + 2.0, line[1] + 8.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        for c in ['a', 'c'] {
            rt.key(KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ..Default::default() } });
            rt.frame(1.0 / 60.0);
        }
        let copied = clipboard.text().expect("copying wrote the clipboard").to_string();
        // What Mrow's own page copies is every line of code of every file; the kit's virtual
        // list copies the rows it has built, on the side the pointer is over.
        assert!(copied.contains("pub struct ExportJob {"), "{copied}");
        assert!(copied.contains("    cursor: Cursor,"), "the new side's line: {copied}");
        assert!(!copied.contains("Option<RowId>"), "the old side's is left out: {copied}");
        assert!(!copied.lines().any(|l| l.trim().parse::<u32>().is_ok()), "no line numbers: {copied}");
    }
}
