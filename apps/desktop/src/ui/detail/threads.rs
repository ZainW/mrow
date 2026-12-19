//! A thread under a line of the changes: anchored to the line it's about, and foldable.
//!
//! A mark in the line's gutter (the line's own, drawn by `diff::gutter`) says there's a thread
//! here: in the accent when it has a note I haven't seen or one of mine still pending, quiet
//! otherwise. A thin rule runs from it down the left of the thread, whose card starts where the
//! line's code does, so the thread reads as hanging from its line.
//!
//! A thread folds to one row of its people, its first words, its replies and its state. The state
//! is per thread and kept while the app runs, under "request id|thread id" in
//! `App::thread_folds` (true is open): a thread nobody has touched is as `starts_open` says, which
//! is every thread but a resolved one with nothing unseen, pending or being written. A jump to a
//! thread (N and P, the Conversation tab's location, the inbox, the review outbox, "Since your
//! review") and R open it; the Conversation tab's cards are never folded.

use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::{Head, I, Page, Row, Tab, down_the_page, is_here, resolved, takes_replies, thread_card};
use crate::app::App;
use crate::data::models::{Discussion, MergeRequest, Note};
use crate::ui::components::{avatar, reach_within};
use crate::ui::diff::{self, MARK_ROOM, MARK_TARGET};
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, ui};
use crate::ui::tips::Tip;

/// How tall a folded thread's row is.
const FOLDED_HEIGHT: f32 = 30.0;
/// The space above and below a thread's card or folded row.
const MARGIN: f32 = 8.0;
const FOLDED_MARGIN: f32 = 4.0;

/// Which part of the row's width a thread hangs in: all of it, or one column of a split row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Whole,
    Left,
    Right,
}

impl Side {
    /// How many line numbers the gutter its code starts after holds.
    fn columns(self) -> usize {
        if self == Side::Whole { 2 } else { 1 }
    }
}

fn state_key(item: &str, thread: &str) -> String {
    format!("{item}|{thread}")
}

/// A note in the thread I haven't seen, or one of mine not yet posted.
pub(super) fn wants_eyes(s: &App, item: &MergeRequest, thread: &Discussion) -> bool {
    thread.notes.iter().any(|n| !n.system && (n.pending || s.store.is_fresh(item, n)))
}

/// Whether a thread no one has folded or unfolded shows open: all but a resolved one with
/// nothing unseen or pending in it and no box being written in.
pub(super) fn starts_open(s: &App, item: &MergeRequest, thread: &Discussion) -> bool {
    resolved(thread) != Some(true) || wants_eyes(s, item, thread) || s.is_replying(item, thread)
}

/// Whether the thread shows open on the Changes tab.
pub(super) fn shows_open(s: &App, item: &MergeRequest, thread: &Discussion) -> bool {
    s.thread_folds.get(&state_key(&item.id, &thread.id)).copied().unwrap_or_else(|| starts_open(s, item, thread))
}

pub(super) fn set_open(s: &mut App, item: &str, thread: &str, open: bool) {
    s.thread_folds.insert(state_key(item, thread), open);
    s.thread_folds_version += 1;
}

/// Opens the thread if it's folded, as a jump to it does.
pub(super) fn unfold(s: &mut App, item: &str, thread: &str) {
    let folded =
        s.store.item(item).zip(s.store.discussions.get(item).and_then(|t| t.value())).and_then(|(it, ts)| ts.iter().find(|t| t.id == thread).map(|t| (it, t)));
    if folded.is_some_and(|(it, t)| !shows_open(s, it, t)) {
        set_open(s, item, thread, true);
    }
}

/// Keeps the thread as it shows now, before a change to it that would flip what it starts as: a
/// thread being resolved stays open under the pointer instead of folding away.
pub(super) fn stay(s: &mut App, item: &MergeRequest, thread: &Discussion) {
    let open = shows_open(s, item, thread);
    set_open(s, &item.id, &thread.id, open);
}

/// Fold Thread: folds the thread N or P is on, or opens it if it's folded.
pub(super) fn toggle_picked(s: &mut App, tx: &mut Tx) -> bool {
    let Some(item) = s.store.selected().cloned() else { return false };
    tx.instant();
    let picked = super::picked_thread(s, &item.id).filter(|_| s.tab(&item.id) == Tab::Changes);
    let thread = picked.and_then(|id| s.store.discussions.get(&item.id).and_then(|t| t.value()).and_then(|ts| ts.iter().find(|t| t.id == id)).cloned());
    match thread {
        Some(thread) => {
            let open = shows_open(s, &item, &thread);
            set_open(s, &item.id, &thread.id, !open);
        }
        None => s.store.show("Press N to pick a thread on the changes to fold."),
    }
    true
}

/// Fold All Threads, or with `open` Unfold All Threads: every thread of the request on a line of
/// the changes.
pub(super) fn set_all(s: &mut App, tx: &mut Tx, open: bool) -> bool {
    let Some(item) = s.store.selected().cloned() else { return false };
    tx.instant();
    let threads = s.store.discussions.get(&item.id).and_then(|t| t.value()).cloned().unwrap_or_default();
    let files = s.store.diffs.get(&item.id).and_then(|f| f.value()).cloned().unwrap_or_default();
    let head = s.store.diff_refs.get(&item.id).map(|r| r.head_sha.clone());
    let placed = super::Placed::new(&threads, head.as_deref(), &files);
    for (t, at) in placed.at.iter().enumerate() {
        if at.is_some() {
            set_open(s, &item.id, &threads[t].id, open);
        }
    }
    true
}

/// Where a thread is, for a name: "src/ledger/export.rs line 28" or "lines 24 to 28".
fn named(thread: &Discussion) -> String {
    let Some(position) = thread.position() else { return "a line".into() };
    let path = position.new_path.clone().or_else(|| position.old_path.clone()).unwrap_or_default();
    let at = match position.lines() {
        Some((_, from, to)) => format!("lines {from} to {to}"),
        None => format!("line {}", position.new_line.or(position.old_line).unwrap_or(0)),
    };
    format!("{path} {at}")
}

/// The mark of the threads on one line, for the line's gutter. A press folds them, or opens them
/// if every one is folded. None when no thread is on the line.
pub(super) fn mark(s: &App, p: &Pal, page: &Page, f: usize, l: usize) -> Option<El> {
    let item = &page.item;
    if s.store.scoped(&item.id) {
        return None;
    }
    let on = page.placed.on(f, l);
    let threads: Vec<&Discussion> = on.iter().map(|&t| &page.threads[t]).collect();
    let first = threads.first()?;
    let open = threads.iter().any(|t| shows_open(s, item, t));
    let attention = threads.iter().any(|t| wants_eyes(s, item, t));
    let ink = if attention { p.accent } else { p.secondary };
    let glyph = if attention { &I::BUBBLE_12 } else { &I::BUBBLE_LINE_12 };
    let name = if threads.len() > 1 { format!("{} threads on {}", threads.len(), named(first)) } else { format!("Thread on {}", named(first)) };
    let ids: Vec<String> = threads.iter().map(|t| t.id.clone()).collect();
    let id = item.id.clone();
    Some(
        el().key("thread-mark")
            .role("button")
            .label(name)
            .expanded(open)
            .size(MARK_TARGET, MARK_TARGET)
            .center()
            .radius(4.0)
            .hover(p.hover)
            .help(if open { "Fold the thread" } else { "Show the thread" })
            .child(icon(glyph, 11.0).color(ink))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                for thread in &ids {
                    set_open(s, &id, thread, !open);
                }
            }),
    )
}

/// The marks of a row's lines: the old line's and the new line's, or the left's and the right's.
pub(super) fn marks(s: &App, p: &Pal, page: &Page, f: usize, (first, second): (Option<usize>, Option<usize>)) -> (Option<El>, Option<El>) {
    (first.and_then(|l| mark(s, p, page, f, l)), second.and_then(|l| mark(s, p, page, f, l)))
}

/// The threads on `lines` of file `f`, each set hanging from its line: a rule down the left, from
/// the line's mark, a card (or the folded row) starting at the line's code. `lines` are the
/// file's line indices with the part of the row each one's thread hangs in.
pub(super) fn hang(s: &App, p: &Pal, k: &Kit, page: &Page, f: usize, lines: &[(usize, Side)]) -> Vec<El> {
    let item = &page.item;
    let digits = page.code.digits[f];
    let mut blocks = Vec::new();
    for &(l, side) in lines {
        let on = page.placed.on(f, l);
        if on.is_empty() {
            continue;
        }
        let threads: Vec<&Discussion> = on.iter().map(|&t| &page.threads[t]).collect();
        let attention = threads.iter().any(|t| wants_eyes(s, item, t));
        let reach = diff::gutter_width(side.columns(), digits);
        let rail_ink = if attention { p.accent.alpha(0.6) } else { p.strong_line };
        let mut cards = col().grow(1.0).shrink().min_w(0.0).pr(14.0);
        for thread in threads {
            let here = is_here(s, item, Tab::Changes, thread);
            if shows_open(s, item, thread) {
                cards = cards.child(el().w_full().py(MARGIN).child(thread_card(s, p, k, item, thread, Head::Bare, here).max_w(760.0)));
            } else {
                cards = cards.child(el().w_full().py(FOLDED_MARGIN).child(folded(s, p, item, thread, here).max_w(760.0)));
            }
        }
        // The rule sits under the mark, which is centred in the room at the gutter's right end.
        let rail = el().w(reach).self_stretch().child(el().pin(Some(reach - MARK_ROOM / 2.0 - 0.5), Some(0.0), None, Some(0.0)).w(1.0).fill(rail_ink));
        let block = row().w_full().child(rail).child(cards);
        blocks.push(place(p, block, side));
    }
    blocks
}

/// `block` where `side` has it: all of a row's width, or a split row's column, with the divider
/// between its columns running on through it.
fn place(p: &Pal, block: El, side: Side) -> El {
    let band = row().w_full().fill(p.well);
    let column = |inside: El| el().grow(1.0).flex_basis(0.0).min_w(0.0).child(inside);
    let spacer = || el().grow(1.0).flex_basis(0.0).min_w(0.0);
    match side {
        Side::Whole => band.child(block),
        Side::Left => band.child(column(block)).child(el().w(1.0).self_stretch().fill(p.line)).child(spacer()),
        Side::Right => band.child(spacer()).child(el().w(1.0).self_stretch().fill(p.line)).child(column(block)),
    }
}

/// A folded thread: its people's faces, the first words of it, how many replied and where it
/// stands. One Tab stop; Return or a click opens it.
fn folded(s: &App, p: &Pal, item: &MergeRequest, thread: &Discussion, here: bool) -> El {
    let notes: Vec<&Note> = thread.notes.iter().filter(|n| !n.system).collect();
    let mut people: Vec<&crate::data::models::Person> = Vec::new();
    for note in &notes {
        if !people.iter().any(|person| person.username == note.author.username) {
            people.push(&note.author);
        }
    }
    let faces = row().gap(2.0).center_y().children(people.iter().take(3).map(|person| avatar(s, p, person, 16.0)));
    let first = notes.first().map(|n| n.body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()).unwrap_or_default();
    let replies = notes.len().saturating_sub(1);
    let mut line = row()
        .key("fold")
        .role("button")
        .label(format!("Show the thread on {}: {first}", named(thread)))
        .expanded(false)
        .w_full()
        .h(FOLDED_HEIGHT)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .fill(p.paper)
        .border(1.0, if here { super::here_line(p) } else { p.strong_line })
        .hover(p.hover)
        .child(icon(&I::CHEVRON_RIGHT, 10.0).color(p.tertiary))
        .child(faces)
        .child(text(first).font(ui(13.0, 400.0)).color(p.secondary).single_line().truncate().grow(1.0).shrink().min_w(0.0));
    if replies > 0 {
        line = line
            .child(text(if replies == 1 { "1 reply".to_string() } else { format!("{replies} replies") }).font(ui(12.0, 400.0)).color(p.tertiary).single_line());
    }
    if notes.iter().any(|n| n.pending) {
        line = line.child(text("Pending").font(ui(12.0, SEMIBOLD)).color(p.accent).single_line());
    }
    if notes.iter().any(|n| s.store.is_fresh(item, n)) {
        line = line.child(
            row()
                .gap(4.0)
                .center_y()
                .child(el().size(5.0, 5.0).radius(2.5).fill(p.accent))
                .child(text("New").font(ui(12.0, SEMIBOLD)).color(p.accent).single_line()),
        );
    }
    if resolved(thread) == Some(true) {
        line = line.child(
            row().gap(4.0).center_y().child(icon(&I::CHECK, 11.0).color(p.green)).child(text("Resolved").font(ui(12.0, MEDIUM)).color(p.green).single_line()),
        );
    }
    let (id, thread_id) = (item.id.clone(), thread.id.clone());
    let line = reach_within(p, down_the_page(Tip::new("Show the thread"), line)).on_press(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        set_open(s, &id, &thread_id, true);
    });
    col().key(format!("thread-{}", thread.id)).w_full().child(line)
}

/// How tall a diff row is with its threads hung under it, for the rows not built yet: the row's
/// own height, and for each thread a card as the notes and their words fill it, or the folded
/// row. The built rows are measured; this is only where the list starts from.
pub(super) fn estimate(s: &App, page: &Page, row: &Row) -> Option<f32> {
    let item = &page.item;
    if s.store.scoped(&item.id) || page.placed.is_empty() {
        return None;
    }
    let (f, lines): (usize, Vec<usize>) = match row {
        Row::Line(f, l) => (*f, vec![*l]),
        Row::Merged(f, old, new) => (*f, vec![*old, *new]),
        Row::Split(f, old, new) => (*f, old.iter().chain(new).copied().collect()),
        _ => return None,
    };
    let mut lines = lines;
    lines.dedup();
    let mut extra = 0.0;
    for l in lines {
        for &t in page.placed.on(f, l) {
            let thread = &page.threads[t];
            extra += if shows_open(s, item, thread) { 2.0 * MARGIN + card_height(thread) } else { 2.0 * FOLDED_MARGIN + FOLDED_HEIGHT };
        }
    }
    (extra > 0.0).then(|| LINE_HEIGHT + extra)
}

/// A line's own row: one line of code between its padding.
const LINE_HEIGHT: f32 = 20.0;

/// An open card's height: each note's header and padding and its lines of words, the rules
/// between, the Reply row, and the card's edge.
fn card_height(thread: &Discussion) -> f32 {
    let notes: Vec<&Note> = thread.notes.iter().filter(|n| !n.system).collect();
    let words: f32 = notes.iter().map(|n| n.body.lines().map(|l| (l.chars().count() as f32 / 95.0).ceil().max(1.0)).sum::<f32>() * 22.0).sum();
    let reply = if takes_replies(thread) { 33.0 } else { 0.0 };
    2.0 + notes.len() as f32 * 46.0 + words + notes.len().saturating_sub(1) as f32 + reply
}

/// The side of a split row a thread on line `l` hangs in: the left for a removed line the row
/// pairs with another, else the right.
pub(super) fn split_side(page: &Page, f: usize, l: usize, old: Option<usize>, new: Option<usize>) -> Side {
    let _ = (page, f);
    if old == Some(l) && old != new { Side::Left } else { Side::Right }
}

#[cfg(test)]
mod tests {
    use rune::{ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

    use super::super::{Jump, go, pick_thread, step_thread};
    use super::*;
    use crate::ui::actions;

    /// The whole window on a made-up scene, with settings that are never saved.
    fn app(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt, 30);
        rt
    }

    fn frames(rt: &mut Runtime<App>, n: usize) {
        for _ in 0..n {
            rt.frame(1.0 / 60.0);
        }
    }

    fn item(rt: &Runtime<App>) -> MergeRequest {
        rt.state.store.selected().cloned().expect("a review is open")
    }

    fn thread(rt: &Runtime<App>, id: &str) -> Discussion {
        let item = item(rt);
        rt.state.store.discussions.get(&item.id).and_then(|t| t.value()).and_then(|ts| ts.iter().find(|t| t.id == id)).cloned().expect("the thread")
    }

    fn open(rt: &Runtime<App>, id: &str) -> bool {
        shows_open(&rt.state, &item(rt), &thread(rt, id))
    }

    fn jump_to(rt: &mut Runtime<App>, id: &'static str) {
        rt.update(move |s, tx| {
            let jump = pick_thread(s, Tab::Changes, id).expect("the thread is on a line");
            go(s, tx, jump);
        });
        frames(rt, 6);
    }

    fn press_key(rt: &mut Runtime<App>, letter: &str) {
        rt.update(|s, tx| {
            assert!(actions::on_key(s, &KeyEvent { key: Key::Text(letter.into()), mods: Mods::default() }, tx));
        });
        frames(rt, 6);
    }

    fn command(rt: &mut Runtime<App>, id: &str) {
        let run = actions::listed(&rt.state).into_iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no command {id} offered")).run;
        rt.update(move |s, tx| run(s, tx));
        frames(rt, 6);
    }

    fn find(rt: &Runtime<App>, inside: &str, key: &str) -> Option<ElementInfo> {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && e.path.contains(inside) && e.rect[2] > 0.0 && !e.exiting)
    }

    fn click(rt: &mut Runtime<App>, e: &ElementInfo) {
        let (x, y) = (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        frames(rt, 1);
        rt.pointer_up(x, y);
        frames(rt, 6);
    }

    #[test]
    fn a_resolved_thread_starts_folded_and_what_wants_eyes_starts_open() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        // Resolved, read, nothing of mine in it: folded. Unresolved, with a note I haven't seen or one pending, or read long ago: open.
        assert!(!open(&rt, "t4"));
        assert!(open(&rt, "t1"), "a new note and a pending one");
        assert!(open(&rt, "draft-22"), "a pending note alone");
        assert!(open(&rt, "t5"), "unresolved and read");
        // A resolved thread with a pending note of mine, or a reply being written, is open.
        let (item, mut resolved_pending) = (item(&rt), thread(&rt, "t4"));
        resolved_pending.notes.push(Note { pending: true, ..resolved_pending.notes[0].clone() });
        assert!(starts_open(&rt.state, &item, &resolved_pending));
        rt.state.replying.insert(format!("{}|t4", item.id));
        assert!(open(&rt, "t4"), "a reply under way keeps it open");
        // What I did by hand outranks the rule, both ways.
        rt.state.replying.clear();
        rt.update(|s, _| set_open(s, &item.id, "t4", true));
        assert!(open(&rt, "t4"));
        rt.update(|s, _| set_open(s, &item.id, "t1", false));
        assert!(!open(&rt, "t1"));
    }

    #[test]
    fn a_jump_to_a_thread_unfolds_it_from_wherever_it_comes() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        assert!(!open(&rt, "t4"));
        // The Conversation tab's location link, the review outbox and "Since your review" all go through this jump.
        rt.update(|s, tx| go(s, tx, Jump::Line("t4".into())));
        frames(&mut rt, 6);
        assert!(open(&rt, "t4"));
        assert!(find(&rt, "thread-t4", "resolve").is_some(), "its card is drawn");
        assert!(find(&rt, "thread-t4", "fold").is_none());
        // A jump to a thread that's open leaves the others as they were.
        rt.update(|s, tx| go(s, tx, Jump::Line("t5".into())));
        frames(&mut rt, 6);
        assert_eq!(rt.state.thread_folds.len(), 1, "only the folded one was written down");
    }

    #[test]
    fn n_and_p_step_onto_a_folded_thread_and_open_it() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        let id = item(&rt).id;
        jump_to(&mut rt, "t5");
        assert!(!open(&rt, "t4"));
        // Shift-N is the next thread of any kind: the resolved one under t5.
        rt.update(|s, tx| assert!(step_thread(s, tx, true, false)));
        frames(&mut rt, 6);
        assert!(open(&rt, "t4"));
        // P goes back up to t5, which I folded in between.
        rt.update(|s, _| set_open(s, &id, "t5", false));
        rt.update(|s, tx| assert!(step_thread(s, tx, false, false)));
        frames(&mut rt, 6);
        assert!(open(&rt, "t5"));
    }

    #[test]
    fn r_on_a_folded_thread_opens_it_and_its_reply_box() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        let id = item(&rt).id;
        jump_to(&mut rt, "t4");
        command(&mut rt, "fold-thread");
        assert!(!open(&rt, "t4"), "Fold Thread folds the thread the keys are on");
        press_key(&mut rt, "r");
        assert!(open(&rt, "t4"));
        assert!(rt.state.replying.contains(&format!("{id}|t4")));
        assert!(find(&rt, "thread-t4", "reply").is_none() && find(&rt, "thread-t4", "fold").is_none(), "the box has the card");
        // Fold Thread again opens a folded thread, and says what it needs when none is picked.
        let mut rt = app(crate::scene_thread_fold);
        command(&mut rt, "fold-thread");
        assert_eq!(rt.state.store.toast.take().as_deref(), Some("Press N to pick a thread on the changes to fold."));
        assert!(rt.state.thread_folds.is_empty());
    }

    #[test]
    fn fold_all_and_unfold_all_take_every_thread_on_a_line() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        command(&mut rt, "fold-threads");
        for id in ["t1", "t4", "t5", "draft-22"] {
            assert!(!open(&rt, id), "{id}");
        }
        // The two that aren't on a line of the changes aren't the Changes tab's to fold.
        let id = item(&rt).id;
        assert!(["t3", "draft-23"].iter().all(|t| !rt.state.thread_folds.contains_key(&format!("{id}|{t}"))));
        command(&mut rt, "unfold-threads");
        for id in ["t1", "t4", "t5", "draft-22"] {
            assert!(open(&rt, id), "{id}");
        }
        let offered: Vec<_> = actions::listed(&rt.state).into_iter().filter(|c| c.id.ends_with("thread") || c.id.ends_with("threads")).collect();
        let titles = |id: &str| offered.iter().find(|c| c.id == id).map(|c| (c.title.clone(), c.keys.is_none()));
        assert_eq!(titles("fold-thread"), Some(("Fold Thread".into(), true)));
        assert_eq!(titles("fold-threads"), Some(("Fold All Threads".into(), true)));
        assert_eq!(titles("unfold-threads"), Some(("Unfold All Threads".into(), true)));
    }

    #[test]
    fn the_folded_row_and_the_gutter_mark_fold_and_unfold_with_a_press() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        rt.update(|s, tx| go(s, tx, Jump::File(Some(1))));
        frames(&mut rt, 8);
        // The resolved thread is one row, a button that says where it is and that it's folded.
        let row = find(&rt, "thread-t4", "fold").expect("the folded row");
        assert_eq!((row.role, row.expanded, row.focusable), ("button", Some(false), true));
        let name = row.accessible_name.clone().unwrap_or_default();
        assert!(name.contains("web/src/exports.ts line 7") && name.contains("Every two seconds"), "{name}");
        assert!((26.0..=34.0).contains(&row.rect[3]), "about thirty points: {:?}", row.rect);
        // Both lines carry a mark, in their own gutters, each naming its thread's place and state.
        let marks: Vec<ElementInfo> = rt
            .elements()
            .into_iter()
            .filter(|e| e.key.as_deref() == Some("thread-mark") && e.rect[2] > 0.0 && e.accessible_name.as_deref().is_some_and(|n| n.contains("exports.ts")))
            .collect();
        assert_eq!(
            marks.iter().map(|m| (m.expanded, m.accessible_name.clone().unwrap_or_default())).collect::<Vec<_>>(),
            [(Some(true), "Thread on web/src/exports.ts line 6".to_string()), (Some(false), "Thread on web/src/exports.ts line 7".to_string()),]
        );
        assert!(marks.iter().all(|m| !m.focusable), "the mark is for the pointer; the folded row and the commands are the keyboard's");
        // A press on the row opens it; a press on the open thread's mark folds it again.
        click(&mut rt, &row);
        assert!(open(&rt, "t4"));
        let mark = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("thread-mark") && e.accessible_name.as_deref().is_some_and(|n| n.ends_with("line 7")))
            .unwrap();
        assert_eq!(mark.expanded, Some(true));
        click(&mut rt, &mark);
        assert!(!open(&rt, "t4"));
        assert!(find(&rt, "thread-t4", "fold").is_some());
    }

    #[test]
    fn a_threads_mark_sits_in_the_gutter_and_its_card_starts_at_the_code() {
        let _serial = crate::test_support::serial();
        for scene in [crate::scene_thread_fold as fn(&mut App), crate::scene_thread_fold_inline, crate::scene_thread_fold_split] {
            let mut rt = app(scene);
            rt.update(|s, tx| go(s, tx, Jump::File(Some(1))));
            frames(&mut rt, 8);
            let mark = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("thread-mark") && e.accessible_name.as_deref().is_some_and(|n| n.ends_with("line 6")))
                .unwrap();
            let card = find(&rt, "thread-t5", "reply").expect("its card").rect;
            let code = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.contains("const done"))).expect("the line's code").rect;
            // The card's left edge is at the code column (its own border and a gap in), never under the gutter.
            assert!(card[0] >= mark.rect[0] + mark.rect[2] && card[0] - code[0] < 20.0, "mark {:?}, card {card:?}, code {code:?}", mark.rect);
            // The mark is on the line's own row: level with its code, not the thread's.
            assert!(mark.rect[1] >= code[1] - 4.0 && mark.rect[1] + mark.rect[3] <= code[1] + code[3] + 4.0, "{:?} {code:?}", mark.rect);
        }
    }

    #[test]
    fn a_rows_height_estimate_is_near_what_it_measures_to_folded_and_open() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        rt.update(|s, tx| go(s, tx, Jump::File(Some(1))));
        frames(&mut rt, 8);
        let (item, folded, open_thread) = (item(&rt), thread(&rt, "t4"), thread(&rt, "t5"));
        let files = rt.state.store.diffs[&item.id].value().cloned().unwrap();
        let key = |thread: &Discussion| {
            let (f, l) = super::super::line_of(thread, None, &files).expect("on a line");
            format!("line:{f}:{l}")
        };
        let row = |rt: &Runtime<App>, line: &str| {
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some(line) && e.path.ends_with(line)).map(|e| e.rect[3]).expect("the row")
        };
        let guess_folded = LINE_HEIGHT + 2.0 * FOLDED_MARGIN + FOLDED_HEIGHT;
        let guess_open = LINE_HEIGHT + 2.0 * MARGIN + card_height(&open_thread);
        let (seen_folded, seen_open) = (row(&rt, &key(&folded)), row(&rt, &key(&open_thread)));
        assert!((seen_folded - guess_folded).abs() <= 3.0, "{seen_folded} against {guess_folded}");
        assert!((seen_open - guess_open).abs() <= guess_open * 0.15, "{seen_open} against {guess_open}");
    }

    #[test]
    fn the_conversation_tab_keeps_every_card_open_and_unmarked() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        rt.update(|s, tx| go(s, tx, Jump::Tab(Tab::Conversation)));
        frames(&mut rt, 8);
        assert!(!open(&rt, "t4"), "folded on the changes");
        assert!(find(&rt, "conversation-rows", "resolve").is_some(), "a card with its Resolve");
        assert!(rt.elements().into_iter().all(|e| e.key.as_deref() != Some("thread-mark") || !e.path.contains("conversation-rows")));
        assert!(rt.elements().into_iter().all(|e| e.key.as_deref() != Some("fold") || !e.path.contains("conversation-rows")));
    }
}
