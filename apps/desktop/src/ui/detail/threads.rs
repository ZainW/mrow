//! A thread under a line of the changes, anchored to the line it's about.
//!
//! A mark in the line's gutter (the line's own, drawn by `diff::gutter`) says there's a thread
//! here: in the accent when it has a note I haven't seen or one of mine still pending, quiet
//! otherwise. A thin rule runs from it down the left of the thread, whose card starts where the
//! line's code does, so the thread reads as hanging from its line.

use rune::{El, col, el, icon, row};
use rune_kit::Kit;

use super::{Head, I, Page, Row, Tab, is_here, takes_replies, thread_card};
use crate::app::App;
use crate::data::models::{Discussion, MergeRequest, Note};
use crate::ui::diff::{self, MARK_ROOM};
use crate::ui::theme::Pal;

/// The space above and below a thread's card.
const MARGIN: f32 = 8.0;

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

/// A note in the thread I haven't seen, or one of mine not yet posted.
fn wants_eyes(s: &App, item: &MergeRequest, thread: &Discussion) -> bool {
    thread.notes.iter().any(|n| !n.system && (n.pending || s.store.is_fresh(item, n)))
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

/// The mark of the threads on one line, for the line's gutter. None when no thread is on it.
pub(super) fn mark(s: &App, p: &Pal, page: &Page, f: usize, l: usize) -> Option<El> {
    let item = &page.item;
    if s.store.scoped(&item.id) {
        return None;
    }
    let threads: Vec<&Discussion> = page.placed.on(f, l).iter().map(|&t| &page.threads[t]).collect();
    let first = threads.first()?;
    let attention = threads.iter().any(|t| wants_eyes(s, item, t));
    let ink = if attention { p.accent } else { p.secondary };
    let glyph = if attention { &I::BUBBLE_12 } else { &I::BUBBLE_LINE_12 };
    let name = if threads.len() > 1 { format!("{} threads on {}", threads.len(), named(first)) } else { format!("Thread on {}", named(first)) };
    Some(el().key("thread-mark").label(name).size(MARK_ROOM, 18.0).center().child(icon(glyph, 11.0).color(ink)))
}

/// The marks of a row's lines: the old line's and the new line's, or the left's and the right's.
pub(super) fn marks(s: &App, p: &Pal, page: &Page, f: usize, (first, second): (Option<usize>, Option<usize>)) -> (Option<El>, Option<El>) {
    (first.and_then(|l| mark(s, p, page, f, l)), second.and_then(|l| mark(s, p, page, f, l)))
}

/// The threads on `lines` of file `f`, each set hanging from its line: a rule down the left, from
/// the line's mark, and a card starting at the line's code. `lines` are the file's line indices
/// with the part of the row each one's thread hangs in.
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
            cards = cards.child(el().w_full().py(MARGIN).child(thread_card(s, p, k, item, thread, Head::Bare, here).max_w(760.0)));
        }
        // The rule sits under the mark, which is centred in the room at the gutter's right end.
        let rail = el().w(reach).self_stretch().child(el().pin(Some(reach - MARK_ROOM / 2.0 - 0.5), Some(0.0), None, Some(0.0)).w(1.0).fill(rail_ink));
        blocks.push(place(p, row().w_full().child(rail).child(cards), side));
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

/// How tall a diff row is with its threads hung under it, for the rows not built yet: the row's
/// own height, and for each thread a card as the notes and their words fill it. The built rows
/// are measured; this is only where the list starts from.
pub(super) fn estimate(s: &App, page: &Page, row: &Row) -> Option<f32> {
    if s.store.scoped(&page.item.id) || page.placed.is_empty() {
        return None;
    }
    let (f, mut lines): (usize, Vec<usize>) = match row {
        Row::Line(f, l) => (*f, vec![*l]),
        Row::Merged(f, old, new) => (*f, vec![*old, *new]),
        Row::Split(f, old, new) => (*f, old.iter().chain(new).copied().collect()),
        _ => return None,
    };
    lines.dedup();
    let extra: f32 = lines.iter().flat_map(|&l| page.placed.on(f, l)).map(|&t| 2.0 * MARGIN + card_height(&page.threads[t])).sum();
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

/// The side of a split row a thread hangs in: the left for a removed line the row pairs with
/// another, else the right.
pub(super) fn split_side(l: usize, old: Option<usize>, new: Option<usize>) -> Side {
    if old == Some(l) && old != new { Side::Left } else { Side::Right }
}

#[cfg(test)]
mod tests {
    use rune::{Env, Runtime};

    use super::super::{Jump, go};
    use super::*;

    fn app(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    #[test]
    fn a_threads_mark_sits_in_the_gutter_and_its_card_starts_at_the_code() {
        let _serial = crate::test_support::serial();
        for scene in [crate::scene_thread_line as fn(&mut App), crate::scene_thread_line_inline, crate::scene_thread_line_split] {
            let mut rt = app(scene);
            rt.update(|s, tx| go(s, tx, Jump::Line("t1".into())));
            for _ in 0..8 {
                rt.frame(1.0 / 60.0);
            }
            let els = rt.elements();
            let mark =
                els.iter().find(|e| e.key.as_deref() == Some("thread-mark") && e.accessible_name.as_deref().is_some_and(|n| n.ends_with("line 28"))).unwrap();
            let card = els.iter().find(|e| e.key.as_deref() == Some("reply") && e.path.contains("thread-t1")).expect("its card").rect;
            let code = els.iter().find(|e| e.text.as_deref().is_some_and(|t| t.contains("while let Some(rows)"))).expect("the line's code").rect;
            // The card's left edge is at the code column (its own border and a gap in), never under the gutter.
            assert!(card[0] >= mark.rect[0] + mark.rect[2], "mark {:?}, card {card:?}, code {code:?}", mark.rect);
            // The mark is on the line's own row: level with its code, not the thread's.
            assert!(mark.rect[1] >= code[1] - 4.0 && mark.rect[1] + mark.rect[3] <= code[1] + code[3] + 4.0, "{:?} {code:?}", mark.rect);
            assert!(els.iter().all(|e| e.key.as_deref() != Some("thread-mark") || !e.focusable), "the mark isn't a Tab stop");
        }
    }
}
