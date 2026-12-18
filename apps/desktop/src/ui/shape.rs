//! The experimental Shape tab: a request read as projections instead of lines.
//!
//! One projection extracts an aspect of the change (its files, its imports), a comparator says
//! what was added, changed or removed, and this file draws that as a ledger the reviewer runs
//! down with j/k. The extraction and comparison live in `data::shape`; nothing here decides what
//! changed, it only says it.
//!
//! Behind Settings → Experimental → Shape, so the tab bar only grows for someone who asked for it.

use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::headless::Disclosure;
use rune_kit::{Callout, Kit, Skeleton};

use crate::app::App;
use crate::data::diff::LineKind;
use crate::data::models::FileDiff;
use crate::data::shape::{self, Change, Kind, Projection};
use crate::data::store::Loadable;
use crate::ui::detail::{self, Tab};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, mono, ui};

/// The keyboard and the virtual list use the same order, computed once per diff.
struct Ledger {
    projection: Projection,
    counts: (usize, usize, usize),
    version: u64,
}

impl Ledger {
    fn new(mut projection: Projection) -> Self {
        projection.group();
        let counts = projection.counts();
        let mut keys = DefaultHasher::new();
        projection.id.hash(&mut keys);
        for change in &projection.changes {
            change.id.hash(&mut keys);
        }
        Self { projection, counts, version: keys.finish() }
    }
}

thread_local! {
    /// The projections of one diff, kept until the store hands out another: reading a big change
    /// is not free, and the tab rebuilds on every frame and every j or k.
    static CACHE: RefCell<Option<(Rc<Vec<FileDiff>>, Rc<Vec<Ledger>>)>> = const { RefCell::new(None) };
}

/// `files` as projections, worked out once per diff.
fn projections(files: &Rc<Vec<FileDiff>>) -> Rc<Vec<Ledger>> {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((cached, made)) = cache.as_ref() {
            if Rc::ptr_eq(cached, files) {
                return made.clone();
            }
        }
        let mut projections = shape::of(files);
        projections.push(shape::exports(files));
        let made = Rc::new(projections.into_iter().map(Ledger::new).collect::<Vec<_>>());
        *cache = Some((files.clone(), made.clone()));
        made
    })
}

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
        Some(Loadable::Failed(e)) => return view.child(failed(k, e)),
        _ => return view.child(loading(p, k)),
    };

    let projections = projections(files);
    let index = s.shape.projection.min(projections.len().saturating_sub(1));
    let ledger = &projections[index];
    let projection = &ledger.projection;

    view = view.child(chooser(k, &projections, index)).child(meta(p, ledger));

    if projection.is_quiet() {
        let (title, hint) = match projection.id {
            "imports" => ("No changed Rust imports", "Repository map lists the files in this request."),
            "exports" => ("No public declarations matched", "Check the diff for multiline signatures and other languages."),
            _ => ("No changes to show", "Open Changes to inspect the full request."),
        };
        return view.child(quiet(p, title, hint)).child(colophon(p, projection));
    }
    // The growth stack must end the scroll view, so its last row is the colophon.
    let keys = projections.clone();
    let rows = projections.clone();
    let request = id.to_owned();
    let pal = *p;
    let count = projection.changes.len();
    let list = col()
        .key("shape-rows")
        .role("list")
        .label(format!("{} changes", projection.name))
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows_version(ledger.version)
        .virtual_rows(
            count + 1,
            32.0,
            move |_: &App, i| {
                if i == count { "shape-colophon".into() } else { format!("shape-entry-{}", keys[index].projection.changes[i].id).into() }
            },
            move |s: &App, i| {
                if i == count { colophon(&pal, &rows[index].projection) } else { ledger_row(s, &pal, &request, &rows[index], i) }
            },
        );
    view.child(list)
}

/// Keep the heading with its first entry and the source with its trigger as rows remount.
fn ledger_row(s: &App, p: &Pal, request: &str, ledger: &Ledger, i: usize) -> El {
    let changes = &ledger.projection.changes;
    let change = &changes[i];
    let mut entry = col().w_full();
    if i == 0 || changes[i - 1].kind != change.kind {
        entry = entry.child(section(p, ledger, change.kind));
    }
    let selected = s.shape.row.as_deref() == Some(&change.id);
    let opened = s.shape.open.as_deref() == Some(&change.id);
    let target = change.id.clone();
    // The row is the kit's disclosure with the ledger's own face: it says whether its source is
    // open and names the region it opens, and the keys that press a button press it.
    let mut fold = Disclosure::new(format!("shape-{}", change.id), opened)
        .trigger_key(format!("shape-toggle-{}", change.id))
        .label(format!("{} {}", change.kind.name(), change.title))
        .trigger(col().w_full().child(row_of(p, change, selected, opened)))
        .on_toggle_tx(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.shape.row = Some(target.clone());
            toggle(s, &target);
        });
    if opened {
        // A rename or binary file may have no source lines, but still has a file in Changes.
        let mut inside = col().w_full();
        let (path, line) = match &change.source {
            Some(source) => {
                inside = inside.child(source_of(p, &change.id, source, s.shape.source_page));
                (source.file.clone(), if change.kind == Kind::Removed { None } else { source.line })
            }
            None => (change.title.clone(), None),
        };
        let request = request.to_owned();
        let open = crate::ui::components::action_button(p, "shape-open-file", None, "Open in Changes", false, true)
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
        fold = fold.content(inside.child(row().w_full().px(12.0).py(4.0).child(open)));
    }
    let (button, inside) = fold.build_parts();
    entry.child(button).children(inside)
}

fn chooser(k: &Kit, projections: &[Ledger], index: usize) -> El {
    let labels: Vec<_> = projections.iter().map(|p| p.projection.name).collect();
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

fn meta(p: &Pal, ledger: &Ledger) -> El {
    let projection = &ledger.projection;
    let (added, changed, removed) = ledger.counts;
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

fn section(p: &Pal, ledger: &Ledger, kind: Kind) -> El {
    let (added, changed, removed) = ledger.counts;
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
        .child(icon(if opened { &I::CHEVRON_DOWN } else { &I::CHEVRON_RIGHT }, 11.0).color(p.tertiary))
        .child(text(sigil).font(mono(12.0, MEDIUM)).color(ink).w(9.0).shrink())
        .child(
            text(change.title.clone())
                .font(if change.mono { mono(12.0, 400.0) } else { ui(12.5, 400.0) })
                .color(p.text)
                .single_line()
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .help_when_truncated(change.title.clone()),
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

/// The diff is still on its way: the ledger's outline where the ledger will be, so the chooser,
/// the heading and the first rows don't push anything aside when they arrive.
fn loading(p: &Pal, k: &Kit) -> El {
    let bar = |w: f32, h: f32| Skeleton::new().size(w, h).build(k);
    let line = |w: f32| {
        row().w_full().h(32.0).pl(12.0).pr(16.0).gap(8.0).center_y().child(bar(11.0, 11.0)).child(bar(w, 11.0)).child(el().grow(1.0)).child(bar(64.0, 11.0))
    };
    col()
        .key("shape-loading")
        .role("status")
        .label("Loading the changes…")
        .w_full()
        .child(row().w_full().px(16.0).pt(12.0).pb(4.0).child(bar(292.0, 24.0)))
        .child(row().w_full().px(16.0).pt(8.0).pb(6.0).min_h(31.0).center_y().child(bar(248.0, 12.0)).child(el().grow(1.0)).child(bar(196.0, 12.0)))
        .child(rune::rule(1.0, p.strong_line))
        .child(row().w_full().h(28.0).px(16.0).center_y().child(bar(52.0, 10.0)))
        .child(line(168.0))
        .child(line(232.0))
        .child(line(196.0))
}

/// The diff failed to load. Says what happened and how back, rather than waiting forever.
fn failed(k: &Kit, error: &str) -> El {
    let said = format!("Couldn’t load the changes: {}. Switch to Files and back to try again.", error.trim_end_matches('.'));
    el().key("shape-failed").w_full().max_w(592.0).px(16.0).py(22.0).child(Callout::danger().role("alert").description(said).build(k))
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
    let Some(ledger) = projections.get(s.shape.projection.min(projections.len().saturating_sub(1))) else { return false };
    let rows = &ledger.projection.changes;
    if rows.is_empty() {
        return false;
    }
    let at = || rows.iter().position(|c| Some(c.id.as_str()) == s.shape.row.as_deref());
    let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
    let next = match &ev.key {
        rune::Key::Down => at().map_or(0, |i| (i + 1).min(rows.len() - 1)),
        rune::Key::Up => at().map_or(0, |i| i.saturating_sub(1)),
        rune::Key::Text(t) if plain && t == "j" => at().map_or(0, |i| (i + 1).min(rows.len() - 1)),
        rune::Key::Text(t) if plain && t == "k" => at().map_or(0, |i| i.saturating_sub(1)),
        rune::Key::Text(t) if plain && t == "g" => 0,
        rune::Key::Text(t) if plain && t == "G" => rows.len() - 1,
        key if matches!(key, rune::Key::Enter) || matches!(key, rune::Key::Text(t) if t == " ") => {
            let Some(i) = at() else { return false };
            toggle(s, &rows[i].id);
            return true;
        }
        rune::Key::Escape if s.shape.open.is_some() => {
            s.shape.open = None;
            return true;
        }
        _ => return false,
    };
    let id = &rows[next].id;
    tx.instant();
    tx.focus_when_shown(format!("shape-toggle-{id}"), false);
    tx.scroll_into_view_in(detail::scroll_key(&item.id, Tab::Shape), format!("shape-entry-{id}"));
    s.shape.row = Some(id.clone());
    true
}

/// Return on the row the keyboard is on: open its source, or close it again.
fn toggle(s: &mut App, id: &str) {
    s.shape.source_page = 0;
    s.shape.open = if s.shape.open.as_deref() == Some(id) { None } else { Some(id.to_owned()) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::prefs::{self, Prefs};
    use rune::{Env, Key, KeyEvent, Runtime};
    use std::sync::atomic::Ordering;

    fn settle(rt: &mut Runtime<App>) {
        for _ in 0..20 {
            if !rt.frame(1.0 / 60.0) {
                break;
            }
        }
    }

    #[test]
    fn jump_to_an_unmounted_change_and_open_its_source() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1000.0, 600.0), Env::new(true, 1.0));
        let files = Rc::new(crate::fixtures::big_diff(350, 6));
        let last = projections(&files)[0].projection.changes.last().unwrap().id.clone();
        let button = format!("shape-toggle-{last}");
        rt.update(|s, _| {
            crate::scene_shape(s);
            s.store.diffs.insert(s.store.selected_id.clone().unwrap(), Loadable::Loaded(files));
        });
        settle(&mut rt);
        assert!(rt.find(&button).is_none());
        rt.key(KeyEvent::from(Key::Text("G".into())));
        settle(&mut rt);
        assert_eq!(rt.state.shape.row.as_ref(), Some(&last));
        let (_, y) = rt.find(&button).expect("the last change mounted");
        assert!((0.0..600.0).contains(&y), "last row at {y}");
        rt.key(KeyEvent::from(Key::Enter));
        settle(&mut rt);
        assert!(rt.find("shape-open-file").is_some());
        let row = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(button.as_str())).unwrap();
        assert_eq!((row.role, row.expanded, row.focusable), ("button", Some(true), true));
        assert!(rt.elements().iter().any(|e| e.role == "region" && e.label == row.label), "its source is the region it names");
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);
        assert!(rt.state.shape.open.is_none());
    }

    #[test]
    fn a_diff_on_its_way_or_lost_is_said_to_a_screen_reader() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1000.0, 600.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            crate::scene_shape(s);
            s.store.diffs.insert(s.store.selected_id.clone().unwrap(), Loadable::Loading);
        });
        settle(&mut rt);
        let outline = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("shape-loading")).expect("the ledger's outline");
        assert_eq!((outline.role, outline.label.as_deref()), ("status", Some("Loading the changes…")));
        rt.update(|s, _| {
            s.store.diffs.insert(s.store.selected_id.clone().unwrap(), Loadable::Failed("no network.".into()));
        });
        settle(&mut rt);
        assert!(rt.find("shape-loading").is_none());
        assert!(rt.elements().iter().any(|e| e.role == "alert"));
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Couldn’t load the changes: no network. Switch to Files and back to try again.")));
    }
}
