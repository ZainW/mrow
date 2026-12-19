use rune::{El, Tx, col, el, icon, row, text};

use crate::app::App;
use crate::data::models::MergeRequest;
use crate::data::stack::{Direction, Part};
use crate::ui::components::reach_within;
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, READING_WIDTH, mono, ui};
use crate::ui::tips::Tip;

/// A request's place in its stack as a row's chip says it: "2 of 4", or "2/4" on a row with no
/// room for the words.
fn place_words(at: usize, of: usize, short: bool) -> String {
    if short { format!("{at}/{of}") } else { format!("{at} of {of}") }
}

fn place_font() -> rune::TextStyle {
    ui(11.0, MEDIUM).features("'tnum' 1")
}

/// How wide [`place_chip`] draws, for a row working out what else fits beside it.
pub fn place_chip_width(at: usize, of: usize, short: bool) -> f32 {
    rune::text::measure(&place_words(at, of, short), &[], place_font(), None).0.ceil() + 10.0
}

pub fn place_chip(p: &Pal, at: usize, of: usize, short: bool) -> El {
    el().h(16.0)
        .px(5.0)
        .radius(4.0)
        .fill(p.hover)
        .center()
        .help(if short { format!("{at} of {of} in its stack, from the bottom") } else { "Its place in a stack, from the bottom".to_string() })
        .child(text(place_words(at, of, short)).font(place_font()).color(p.secondary).single_line())
        .a11y_hidden()
}

pub fn section(s: &App, p: &Pal, item: &MergeRequest) -> Option<El> {
    let chain = s.store.review_stack(item);
    let heading = if let Some((at, of)) = chain.place(&item.iid) {
        format!("Stack · {at} of {of}")
    } else if !chain.possible.is_empty() {
        "Possible dependencies".into()
    } else {
        return None;
    };
    let mut list = col().key("review-stack").w_full().padding(3.0).radius(10.0).border(1.0, p.line);
    for part in chain.parts.iter().chain(&chain.possible) {
        list = list.child(part_row(s, p, item, part));
    }
    let mut section = col().w_full().max_w(READING_WIDTH).gap(8.0).child(text(heading).font(ui(12.0, MEDIUM)).color(p.secondary));
    if !chain.possible.is_empty() {
        section = section.child(text("The branch names don’t establish a single stack.").font(ui(12.0, 400.0)).color(p.secondary).wrap());
    }
    Some(section.child(list))
}

fn part_row(s: &App, p: &Pal, item: &MergeRequest, part: &Part) -> El {
    let here = part.iid == item.iid;
    let loaded = s.store.loaded_stack_part(item, part);
    let relation = if loaded.is_some_and(|part| s.store.asked_to_review(part)) { "Your review" } else { "Context" };
    let reference = format!("{}{}", item.kind().reference_mark(), part.iid);
    let meta = format!("{} · {relation}", part.state_label());
    let line = row()
        .key(part.iid.clone())
        .w_full()
        .h(42.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(7.0)
        .child(text(reference.clone()).font(mono(12.0, 400.0)).color(p.secondary).single_line().min_w(42.0))
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(text(part.title.clone()).font(ui(13.0, MEDIUM)).color(p.text).single_line().truncate())
                .child(text(meta.clone()).font(ui(11.0, 400.0)).color(p.secondary).single_line()),
        );
    if here {
        return line.fill(p.selected).child(text("Current").font(ui(11.0, MEDIUM)).color(p.accent).single_line());
    }
    let (glyph, tip) =
        if loaded.is_some() { (&I::CHEVRON_RIGHT, "Open in Mrow".to_string()) } else { (&I::ARROW_UP_RIGHT, format!("Open on {}", item.kind().name())) };
    let origin = item.id.clone();
    let part = part.clone();
    reach_within(
        p,
        Tip::new(tip)
            .on(line.role("button").label(format!("{reference}, {}, {meta}", part.title)))
            .hover(p.hover)
            .press(p.hover)
            .child(icon(glyph, 13.0).color(p.secondary))
            .on_press(move |s: &mut App, tx: &mut Tx| open(s, tx, &origin, &part)),
    )
}

pub fn adjacent(s: &App, item: &MergeRequest, direction: Direction) -> Option<Part> {
    if s.store.is_mine(item) {
        let (_, parts) = s.store.stack_of(item)?;
        let at = parts.iter().position(|p| p.id == item.id)?;
        let next = match direction {
            Direction::Below => at.checked_sub(1)?,
            Direction::Above => at + 1,
        };
        return parts.get(next).map(Part::from);
    }
    s.store.review_stack(item).adjacent(&item.iid, direction).cloned()
}

pub fn step(s: &mut App, tx: &mut Tx, direction: Direction) {
    let Some(item) = s.store.selected() else { return };
    if let Some(part) = adjacent(s, item, direction) {
        let origin = item.id.clone();
        open(s, tx, &origin, &part);
    }
}

fn open(s: &mut App, tx: &mut Tx, origin: &str, part: &Part) {
    let id = s.store.item(origin).and_then(|item| s.store.loaded_stack_part(item, part)).map(|m| m.id.clone());
    tx.instant();
    match id {
        Some(id) if s.windows.here().is_some() => crate::ui::windows::open(s, tx, &id),
        Some(id) => {
            s.store.open_request(&id);
            tx.scroll_into_view(format!("rows/{id}"));
        }
        None => {
            let _ = tx.open_url(&part.url);
        }
    }
}
