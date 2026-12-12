//! The experimental Shape tab: a request read as projections instead of lines.
//!
//! One projection extracts an aspect of the change (its files, its imports), a comparator says
//! what was added, changed or removed, and this file draws that as a ledger the reviewer runs
//! down with j/k. The extraction and comparison live in `data::shape`; nothing here decides what
//! changed, it only says it.
//!
//! Behind Settings → Experimental → Shape, so the tab bar only grows for someone who asked for it.

use std::cell::RefCell;
use std::rc::Rc;

use rune::{El, ScrollSpec, Tx, col, icon, row, text};
use rune_kit::{Kit, Spinner};

use crate::app::App;
use crate::data::diff::LineKind;
use crate::data::models::FileDiff;
use crate::data::shape::{self, Change, Kind, Projection};
use crate::data::store::Loadable;
use crate::ui::detail::{self, Tab};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, mono, ui};

thread_local! {
    /// The projections of one diff, kept until the store hands out another: reading a big change
    /// is not free, and the tab rebuilds on every frame and every j or k.
    static CACHE: RefCell<Option<(Rc<Vec<FileDiff>>, Rc<Vec<Projection>>)>> = const { RefCell::new(None) };
}

/// `files` as projections, worked out once per diff.
fn projections(files: &Rc<Vec<FileDiff>>) -> Rc<Vec<Projection>> {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((cached, made)) = cache.as_ref() {
            if Rc::ptr_eq(cached, files) {
                return made.clone();
            }
        }
        let mut projections = shape::of(files);
        projections.push(shape::exports(files));
        let made = Rc::new(projections);
        *cache = Some((files.clone(), made.clone()));
        made
    })
}

/// The most rows the ledger draws at once: it is built row by row, not virtualized.
const ROWS_SHOWN: usize = 200;

/// What the reviewer is looking at in the Shape tab. One surface at a time, so it isn't keyed by
/// request; a selection that no longer exists falls back to the first row.
#[derive(Default)]
pub struct State {
    /// Which projection of the request is showing.
    pub projection: usize,
    /// The row the keyboard is on.
    pub row: Option<String>,
    /// The row whose source is open.
    pub open: Option<String>,
    pub source_page: usize,
}

/// The page, in the card's pages column. Hidden but built for every other tab, so its scroll
/// position waits where it was left.
pub fn page(s: &App, id: &str, diffs: Option<&Loadable<Rc<Vec<FileDiff>>>>, open: Tab, p: &Pal, k: &Kit) -> El {
    let mut view = col().key(detail::scroll_key(id, Tab::Shape)).w_full().min_h(0.0);
    if open != Tab::Shape {
        // Hidden like the other tabs' pages, not merely narrowed to nothing: a page with no
        // height that keeps its scroller still takes the wheel from the one on screen.
        return view.hidden(true);
    }
    view = view.grow(1.0).scroll(ScrollSpec { stick_bottom: false });

    // The same three states the Changes tab has: on its way, failed, or here.
    let files = match diffs {
        Some(Loadable::Loaded(files)) => files,
        Some(Loadable::Failed(e)) => return view.child(failed(p, e)),
        _ => return view.child(loading(p, k)),
    };

    let projections = projections(files);
    let index = s.shape.projection.min(projections.len().saturating_sub(1));
    let projection = &projections[index];

    view = view.child(chooser(k, &projections, index)).child(meta(p, projection));

    if projection.is_quiet() {
        let (title, hint) = match projection.id {
            "imports" => ("No changed Rust imports", "Repository map lists the files in this request."),
            "exports" => ("No public declarations matched", "Check the diff for multiline signatures and other languages."),
            _ => ("No changes to show", "Open Changes to inspect the full request."),
        };
        view = view.child(quiet(p, title, hint));
    } else {
        let mut list = col().key("shape-rows").role("list").label(format!("{} changes", projection.name)).w_full().pb(8.0);
        let mut kind: Option<Kind> = None;
        let grouped = projection.grouped();
        let total = grouped.len();
        // The ledger is built row by row rather than virtualized, so a monorepo-sized request
        // stops at a screenful of rows and says where the rest are.
        for change in grouped.into_iter().take(ROWS_SHOWN) {
            if kind != Some(change.kind) {
                kind = Some(change.kind);
                list = list.child(section(p, projection, change.kind));
            }
            let selected = s.shape.row.as_deref() == Some(change.id.as_str());
            let opened = s.shape.open.as_deref() == Some(change.id.as_str());
            let target = change.id.clone();
            let item = col()
                .w_full()
                .key(change.id.clone())
                .role("button")
                .label(format!("{} {}", change.kind.name(), change.title))
                .help(change.title.clone())
                .focusable(true)
                .press_on_return()
                .expanded(opened)
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    s.shape.source_page = 0;
                    s.shape.row = Some(target.clone());
                    s.shape.open = if s.shape.open.as_deref() == Some(target.as_str()) { None } else { Some(target.clone()) };
                })
                .child(row_of(p, change, selected, opened));
            list = list.child(item);
            if let Some(source) = change.source.as_ref().filter(|_| opened) {
                list = list.child(source_of(p, &change.id, source, s.shape.source_page));
            }
            if let Some(source) = change.source.as_ref().filter(|_| opened) {
                let path = source.file.clone();
                let request = id.to_owned();
                let line = if change.kind == Kind::Removed { None } else { source.line };
                let available = files.iter().any(|f| f.path() == path);
                let open = crate::ui::components::action_button(p, "shape-open-file", None, "Open in Changes", false, available)
                    .h(30.0)
                    .focusable(true)
                    .press_on_return()
                    .help(path.clone())
                    .on_press(move |s: &mut App, tx: &mut Tx| {
                        if s.store.selected_id.as_ref() == Some(&request)
                            && let Some(files) = s.store.diffs.get(&request).and_then(Loadable::value)
                            && let Some(index) = files.iter().position(|file| file.path() == path)
                        {
                            s.store.scope = None;
                            detail::open_source(s, tx, index, line);
                        }
                    });
                if available {
                    list = list.child(row().w_full().px(12.0).py(4.0).child(open));
                }
            }
        }
        if total > ROWS_SHOWN {
            list = list.child(quiet(
                p,
                &format!("{} more not shown.", total - ROWS_SHOWN),
                "This projection is longer than the ledger draws; Changes lists every file.",
            ));
        }
        view = view.child(list);
    }

    view.child(colophon(p, projection))
}

fn chooser(k: &Kit, projections: &[Projection], index: usize) -> El {
    let labels: Vec<_> = projections.iter().map(|p| p.name).collect();
    row().w_full().px(16.0).pt(12.0).pb(4.0).child(
        rune_kit::SegmentedControl::new(&labels, Some(index))
            .label("Shape")
            .fit()
            .on_pick(|s: &mut App, i, tx: &mut Tx| {
                tx.instant();
                s.shape = State { projection: i, ..Default::default() };
            })
            .build(k),
    )
}

fn meta(p: &Pal, projection: &Projection) -> El {
    let (added, changed, removed) = projection.counts();
    let mut bits = Vec::new();
    if !projection.changes.is_empty() {
        if added > 0 {
            bits.push(format!("{added} added"));
        }
        if changed > 0 {
            bits.push(format!("{changed} changed"));
        }
        if removed > 0 {
            bits.push(format!("{removed} removed"));
        }
    }
    let noun = if projection.compared == 1 { projection.entity.to_string() } else { format!("{}s", projection.entity) };
    bits.push(format!("{} {noun} compared", projection.compared));
    row()
        .key("shape-meta")
        .flex_wrap()
        .w_full()
        .px(16.0)
        .pt(8.0)
        .pb(6.0)
        .gap(10.0)
        .center_y()
        .child(text(projection.blurb).font(ui(13.0, 400.0)).color(p.secondary).wrap().grow(1.0))
        .child(text(bits.join(" · ")).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.secondary).wrap())
}

// MARK: Rows

fn section(p: &Pal, projection: &Projection, kind: Kind) -> El {
    let (added, changed, removed) = projection.counts();
    let count = match kind {
        Kind::Added => added,
        Kind::Changed => changed,
        Kind::Removed => removed,
    };
    col().key(format!("shape-section-{}", kind.name())).w_full().child(rune::rule(1.0, p.strong_line)).child(
        row()
            .w_full()
            .h(28.0)
            .px(16.0)
            .gap(7.0)
            .center_y()
            .child(text(kind.name()).font(ui(11.0, MEDIUM)).color(p.tertiary).single_line())
            .child(text(count.to_string()).font(mono(11.0, 400.0).features("'tnum' 1")).color(p.tertiary).single_line())
            .child(rune::rule(1.0, p.line).grow(1.0)),
    )
}

fn row_of(p: &Pal, change: &Change, selected: bool, opened: bool) -> El {
    let mut line = row().key(format!("shape-row-{}", change.id)).w_full().min_h(32.0).pl(12.0).pr(16.0).gap(8.0).center_y();
    line = if selected { line.fill(p.selected) } else { line.hover(p.hover) };

    let (sigil, ink) = match change.kind {
        Kind::Added => ("+", p.green),
        Kind::Changed => ("~", p.amber),
        Kind::Removed => ("−", p.removed),
    };

    line = line
        .child(text(if opened { "⌄" } else { "›" }).font(mono(11.0, 400.0)).color(p.tertiary).w(9.0).shrink())
        .child(text(sigil).font(mono(12.0, MEDIUM)).color(ink).w(9.0).shrink())
        .child(
            text(change.title.clone())
                .font(if change.mono { mono(12.0, 400.0) } else { ui(12.5, 400.0) })
                .color(p.text)
                .single_line()
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        );

    for field in &change.fields {
        line = line.child(field_of(p, field));
    }

    if let Some(numbers) = numbers_line(p, change) {
        line = line.child(numbers);
    }

    if let Some(source) = &change.source {
        // The title is the path on the repository map, so only the line is news there.
        let path = short_path(&source.file);
        let at = if change.title.contains(&source.file) { String::new() } else { path };
        let at = match source.line {
            Some(n) if at.is_empty() => format!("L{n}"),
            Some(n) => format!("{at}:{n}"),
            None => at,
        };
        line = line.child(text(at).font(mono(12.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line().shrink().max_w(200.0));
    }

    line
}

fn field_of(p: &Pal, field: &shape::Field) -> El {
    let mut line = row().gap(4.0).center_y().shrink();
    line = line.child(text(field.name).font(mono(11.0, 400.0)).color(p.tertiary).single_line());
    let face = if field.mono { mono(11.0, 400.0) } else { ui(11.5, 400.0) };
    match (&field.before, &field.after) {
        (Some(before), Some(after)) if before != after => {
            line = line
                .child(text(before.clone()).font(face).color(p.tertiary).single_line().truncate().max_w(110.0))
                .child(text("→").font(mono(11.0, 400.0)).color(p.tertiary))
                .child(text(after.clone()).font(face).color(p.secondary).single_line().truncate().max_w(150.0));
        }
        (None, Some(after)) | (Some(after), None) => {
            line = line.child(text(after.clone()).font(face).color(p.secondary).single_line().truncate().max_w(160.0));
        }
        _ => {}
    }
    line
}

/// A row's edge numbers: `+120 L  −8 L`, in the diff's own greens and reds.
fn numbers_line(p: &Pal, change: &Change) -> Option<El> {
    if change.numbers.is_empty() {
        return None;
    }
    let mut line = row().key(format!("shape-numbers-{}", change.id)).gap(7.0).center_y().shrink();
    for n in &change.numbers {
        let ink = match n.sign {
            Some(true) => p.green,
            Some(false) => p.removed,
            None => p.tertiary,
        };
        line = line.child(text(n.text()).font(mono(11.0, 400.0).features("'tnum' 1")).color(ink).single_line());
    }
    Some(line)
}

const PAGE_LINES: usize = 80;
fn source_of(p: &Pal, id: &str, source: &shape::Source, page: usize) -> El {
    let pages = source.lines.len().div_ceil(PAGE_LINES);
    let page = page.min(pages.saturating_sub(1));
    let mut block = col().key(format!("shape-source-{id}")).w_full().fill(p.well).px(12.0).py(7.0).gap(1.0);
    if pages > 1 {
        let mut paging = row().center_y().gap(8.0).child(text(format!("Page {} of {pages}", page + 1)).font(ui(12.0, MEDIUM)).color(p.secondary));
        for (title, next) in [("Previous", page.checked_sub(1)), ("Next", (page + 1 < pages).then_some(page + 1))] {
            paging = paging.child(
                crate::ui::components::action_button(p, format!("source-{title}"), None, title, false, next.is_some())
                    .h(30.0)
                    .focusable(next.is_some())
                    .press_on_return()
                    .on_press(move |s: &mut App, tx: &mut Tx| {
                        if let Some(next) = next {
                            tx.instant();
                            s.shape.source_page = next;
                        }
                    }),
            );
        }
        block = block.child(paging);
    }
    for (i, line) in source.lines.iter().enumerate().skip(page * PAGE_LINES).take(PAGE_LINES) {
        let (sign, ink) = match line.kind {
            LineKind::Added => ("+", p.green),
            LineKind::Removed => ("−", p.removed),
            _ => (" ", p.secondary),
        };
        let fill = match line.kind {
            LineKind::Added => p.added_line,
            LineKind::Removed => p.removed_line,
            _ => p.well,
        };
        block = block.child(
            row()
                .fill(fill)
                .key(format!("shape-line-{id}-{i}"))
                .w_full()
                .min_h(22.0)
                .gap(7.0)
                .center_y()
                .child(text(sign).font(mono(11.0, 400.0)).color(ink).w(8.0).shrink())
                .child(
                    text(line.number.map(|n| n.to_string()).unwrap_or_default())
                        .font(mono(11.0, 400.0).features("'tnum' 1"))
                        .color(p.tertiary)
                        .w(40.0)
                        .shrink(),
                )
                .child(text(line.text.clone()).font(mono(12.5, 400.0)).color(p.text).wrap().selectable(true).grow(1.0).min_w(0.0)),
        );
    }
    block
}

// MARK: Ends

fn quiet(p: &Pal, title: &str, body: &str) -> El {
    col()
        .key("shape-quiet")
        .w_full()
        .px(16.0)
        .py(22.0)
        .gap(6.0)
        .child(text(title.to_string()).font(ui(13.0, MEDIUM)).color(p.text))
        .child(text(body.to_string()).font(ui(12.5, 400.0)).color(p.secondary).wrap().max_w(560.0))
}

/// The diff is still on its way, said the way the Changes tab says it.
fn loading(p: &Pal, k: &Kit) -> El {
    row()
        .key("shape-loading")
        .w_full()
        .px(16.0)
        .py(22.0)
        .gap(8.0)
        .center_y()
        .child(Spinner::new().size(14.0).build(k))
        .child(text("Loading the changes…").font(ui(13.0, 400.0)).color(p.secondary))
}

/// The diff failed to load. Says what happened and how back, rather than waiting forever.
fn failed(p: &Pal, error: &str) -> El {
    row().key("shape-failed").w_full().px(16.0).py(22.0).gap(6.0).items_start().max_w(560.0).child(icon(&I::WARNING, 13.0).color(p.red)).child(
        text(format!("Couldn’t load the changes: {}. Switch to Files and back to try again.", error.trim_end_matches('.')))
            .font(ui(13.0, 400.0))
            .color(p.red)
            .wrap()
            .grow(1.0)
            .shrink()
            .min_w(0.0),
    )
}

/// What this projection can and cannot see. Context, set as a colophon, not a warning.
fn colophon(p: &Pal, projection: &Projection) -> El {
    col()
        .key("shape-colophon")
        .w_full()
        .px(16.0)
        .pt(10.0)
        .pb(18.0)
        .gap(3.0)
        .child(rune::rule(1.0, p.line))
        .child(text("What’s included").font(ui(12.0, MEDIUM)).color(p.text).single_line())
        .child(text(projection.blind).font(ui(12.5, 400.0)).color(p.secondary).wrap().max_w(660.0))
}

fn short_path(path: &str) -> String {
    let mut parts = path.rsplit('/');
    match (parts.next(), parts.next()) {
        (Some(name), Some(dir)) => format!("{dir}/{name}"),
        _ => path.to_string(),
    }
}

// MARK: Keys

/// j/k down the ledger, Return to open a row, Escape to close it. False unless the Shape tab is
/// the one in front, so the review keys keep their meaning everywhere else.
pub fn on_key(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if tx.text_focused() {
        return false;
    }
    let Some(item) = s.store.selected() else { return false };
    // The sheet only draws the Shape tab for someone who turned the experiment on; a tab left
    // open when it was turned off falls back to Overview, and its keys must go with it.
    if s.tab(&item.id) != Tab::Shape || !crate::data::prefs::read(|p| p.experimental_shape) {
        return false;
    }
    if matches!(ev.key, rune::Key::Enter) && tx.focused().is_some() {
        return false;
    }
    let Some(files) = s.store.diffs.get(&item.id).and_then(|d| d.value()) else { return false };
    let projections = projections(files);
    let Some(projection) = projections.get(s.shape.projection.min(projections.len().saturating_sub(1))) else { return false };
    let rows: Vec<&Change> = projection.grouped().into_iter().take(ROWS_SHOWN).collect();
    if rows.is_empty() {
        return false;
    }
    let at = |s: &App| rows.iter().position(|c| Some(c.id.as_str()) == s.shape.row.as_deref());
    let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;

    match &ev.key {
        rune::Key::Text(t) if plain && t == "j" => {
            let next = at(s).map_or(0, |i| (i + 1).min(rows.len() - 1));
            reveal(s, tx, &rows, next);
            true
        }
        rune::Key::Text(t) if plain && t == "k" => {
            let next = at(s).map_or(0, |i| i.saturating_sub(1));
            reveal(s, tx, &rows, next);
            true
        }
        rune::Key::Down => {
            let next = at(s).map_or(0, |i| (i + 1).min(rows.len() - 1));
            reveal(s, tx, &rows, next);
            true
        }
        rune::Key::Up => {
            let next = at(s).map_or(0, |i| i.saturating_sub(1));
            reveal(s, tx, &rows, next);
            true
        }
        rune::Key::Text(t) if plain && t == "g" => {
            reveal(s, tx, &rows, 0);
            true
        }
        rune::Key::Text(t) if plain && t == "G" => {
            reveal(s, tx, &rows, rows.len() - 1);
            true
        }
        rune::Key::Enter => {
            open_or_close(s, &rows, at(s));
            true
        }
        rune::Key::Text(t) if t == " " => {
            open_or_close(s, &rows, at(s));
            true
        }
        rune::Key::Escape if s.shape.open.is_some() => {
            s.shape.open = None;
            true
        }
        _ => false,
    }
}

/// Return on the row the keyboard is on: open its source, or close it again.
fn open_or_close(s: &mut App, rows: &[&Change], index: Option<usize>) {
    let Some(i) = index else { return };
    let id = rows[i].id.clone();
    s.shape.source_page = 0;
    s.shape.open = if s.shape.open.as_deref() == Some(id.as_str()) { None } else { Some(id) };
}

fn reveal(s: &mut App, tx: &mut Tx, rows: &[&Change], index: usize) {
    let id = rows[index].id.clone();
    tx.instant();
    tx.focus_when_shown(id.clone(), false);
    s.shape.row = Some(id.clone());
    tx.scroll_into_view_in("shape-rows", id);
}
