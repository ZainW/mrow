use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use rune::{El, TextEdit, TextHighlight, Tx};
use rune_kit::search::Fold;
use rune_kit::{FindBar, FindBarAppearance, Highlight, Kit};

use super::order::Order;
use super::{Page, Room, Tab, changed_files, commits, diff_view, guide, page_rows};
use crate::app::App;
use crate::data::file_category::Filtered;
use crate::data::find::{self, Hits, LIMIT};
use crate::data::models::{FileDiff, MergeRequest};
use crate::data::patch;
use crate::data::prefs;
use crate::data::store::Loadable;
use crate::ui::{actions, markdown};

const BAR: &str = "find-bar";
const CURRENT: &str = "find-current";
const TOP: f32 = 52.0;
const RIGHT: f32 = 16.0;
pub(super) const ROOM: f32 = 48.0;
/// What parts the words taken out of a line where they're searched as one text.
pub(super) const BETWEEN: &str = "\n";

pub struct Find {
    item: String,
    tab: Tab,
    pub query: TextEdit,
    back: Option<String>,
    found: Found,
    current: Option<usize>,
    stamp: Option<Stamp>,
    aim: bool,
    current_shown: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    query: String,
    tab: Tab,
    version: (u64, u64),
}

#[derive(Default)]
enum Found {
    #[default]
    Nothing,
    Code(Code),
    Prose(Prose),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Site {
    Line(usize),
    /// The words Inline strikes in the row of the line that replaced this removed one.
    Struck(usize),
    Shown(u32),
}

struct Cell {
    f: usize,
    site: Site,
    place: usize,
}

struct Hay {
    version: (u64, u64),
    files: Rc<Vec<FileDiff>>,
    order: Order,
    cells: Vec<Cell>,
    texts: HashMap<(usize, Site), String>,
}

impl Hay {
    fn text(&self, cell: &Cell) -> &str {
        match cell.site {
            Site::Line(l) => &self.files[cell.f].lines[l].text,
            site => self.texts.get(&(cell.f, site)).map_or("", String::as_str),
        }
    }
}

struct Code {
    hay: Rc<Hay>,
    hits: Hits,
    by_site: HashMap<(usize, Site), (usize, usize)>,
}

struct Part {
    part: markdown::Part,
    row: String,
    thread: usize,
}

struct Pages {
    version: (u64, u64),
    tab: Tab,
    parts: Vec<Part>,
}

struct Prose {
    pages: Rc<Pages>,
    hits: Vec<(usize, Vec<Range<usize>>)>,
    more: bool,
    by_part: HashMap<String, (usize, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Place {
    Code { f: usize, site: Site, start: usize },
    Prose { part: String, start: usize },
}

impl Found {
    fn total(&self) -> usize {
        match self {
            Found::Nothing => 0,
            Found::Code(code) => code.hits.hits.len(),
            Found::Prose(prose) => prose.hits.len(),
        }
    }

    fn more(&self) -> bool {
        match self {
            Found::Nothing => false,
            Found::Code(code) => code.hits.more,
            Found::Prose(prose) => prose.more,
        }
    }

    fn place(&self, i: usize) -> Option<Place> {
        match self {
            Found::Nothing => None,
            Found::Code(code) => {
                let hit = code.hits.hits.get(i)?;
                let cell = &code.hay.cells[hit.cell];
                Some(Place::Code { f: cell.f, site: cell.site, start: hit.range.start })
            }
            Found::Prose(prose) => {
                let (part, ranges) = prose.hits.get(i)?;
                Some(Place::Prose { part: prose.pages.parts[*part].part.key.clone(), start: ranges.first().map_or(0, |r| r.start) })
            }
        }
    }

    fn at_or_after(&self, place: &Place) -> Option<usize> {
        let (at, total) = match (self, place) {
            (Found::Code(code), Place::Code { f, site, start }) => {
                let cell = code.hay.cells.iter().position(|c| c.f == *f && c.site == *site)?;
                (code.hits.hits.partition_point(|h| (h.cell, h.range.start) < (cell, *start)), code.hits.hits.len())
            }
            (Found::Prose(prose), Place::Prose { part, start }) => {
                let part = prose.pages.parts.iter().position(|p| p.part.key == *part)?;
                (prose.hits.partition_point(|(p, ranges)| (*p, ranges.first().map_or(0, |r| r.start)) < (part, *start)), prose.hits.len())
            }
            _ => return None,
        };
        Some(if at == total { 0 } else { at })
    }

    fn from_reader(&self, s: &App, id: &str) -> usize {
        let Some(spy) = s.spies.get(id) else { return 0 };
        let (at, total) = match self {
            Found::Nothing => return 0,
            Found::Code(code) => {
                let Some(f) = spy.top else { return 0 };
                let (cells, rank) = (&code.hay.cells, |f| code.hay.order.rank(f));
                let from = cells.partition_point(|c| (rank(c.f), c.place) < (rank(f), spy.row));
                (code.hits.hits.partition_point(|h| h.cell < from), code.hits.hits.len())
            }
            Found::Prose(prose) => (prose.hits.partition_point(|(p, _)| prose.pages.parts[*p].thread < spy.talk), prose.hits.len()),
        };
        if at == total { 0 } else { at }
    }
}

pub fn enabled() -> bool {
    prefs::read(|p| p.experimental_find)
}

fn searchable(s: &App) -> bool {
    enabled() && s.store.selected_id.is_some()
}

pub fn offered(s: &App) -> bool {
    searchable(s) && !crate::ui::hover::covered(s)
}

pub fn offered_from_palette(s: &App) -> bool {
    searchable(s) && !crate::ui::hover::covered_behind_palette(s)
}

pub fn is_open(s: &App) -> bool {
    s.find.is_some()
}

pub(super) fn open_on(s: &App, id: &str) -> bool {
    s.find.as_ref().is_some_and(|find| find.item == id)
}

pub fn open(s: &mut App, tx: &mut Tx) -> bool {
    if !offered(s) {
        return false;
    }
    let Some(id) = s.store.selected_id.clone() else { return false };
    tx.instant();
    if !open_on(s, &id) {
        let back = tx.focused().map(str::to_string);
        s.find = Some(Find {
            tab: s.tab(&id),
            item: id,
            query: TextEdit::new(""),
            back,
            found: Found::Nothing,
            current: None,
            stamp: None,
            aim: false,
            current_shown: false,
        });
    }
    if let Some(find) = &mut s.find {
        let end = find.query.text.len();
        find.query.set_selection(0, end);
    }
    tx.focus_when_shown(BAR, false);
    true
}

pub fn close(s: &mut App, tx: &mut Tx) -> bool {
    let Some(find) = s.find.take() else { return false };
    tx.instant();
    if tx.focus_within(BAR) {
        match find.back {
            Some(back) => tx.focus(back, false),
            None => tx.blur(),
        }
    }
    true
}

pub fn step(s: &mut App, tx: &mut Tx, forward: bool) -> bool {
    let Some(find) = &mut s.find else { return false };
    if find.current_shown || find.current.is_none() {
        find.current = find::step(find.current, find.found.total(), forward);
    }
    if find.current.is_some() {
        super::history::remember(s);
    }
    aim(s, tx, true);
    true
}

fn changed(s: &mut App, tx: &mut Tx) {
    let Some((id, tab)) = s.find.as_ref().map(|find| (find.item.clone(), find.tab)) else { return };
    let Some(item) = s.store.item(&id).cloned() else { return };
    let stamp = stamp(s, &item, tab);
    search(s, &item, stamp);
    aim(s, tx, false);
}

pub fn poll(s: &mut App, tx: &mut Tx) -> bool {
    let Some(find) = &s.find else { return false };
    let item = s.store.selected().filter(|item| item.id == find.item && enabled()).cloned();
    let Some(item) = item else {
        s.find = None;
        return true;
    };
    let tab = s.tab(&item.id);
    let stamp = stamp(s, &item, tab);
    let moved = find.tab != tab;
    let aims = find.aim;
    if find.stamp.as_ref() == Some(&stamp) && !aims {
        return false;
    }
    search(s, &item, stamp);
    if moved || aims {
        aim(s, tx, aims);
    }
    true
}

fn stamp(s: &App, item: &MergeRequest, tab: Tab) -> Stamp {
    let version = if tab == Tab::Overview {
        let mut hash = DefaultHasher::new();
        item.description.hash(&mut hash);
        hash.finish()
    } else {
        page_rows(s, item).version
    };
    let revision = if tab == Tab::Changes { diff_view::revision(s, &item.id) } else { 0 };
    Stamp { query: s.find.as_ref().map(|find| find.query.text.clone()).unwrap_or_default(), tab, version: (version, revision) }
}

fn search(s: &mut App, item: &MergeRequest, stamp: Stamp) {
    let Some(find) = &s.find else { return };
    let was = find.current.map(|i| (i, find.found.place(i)));
    let found = if stamp.query.is_empty() {
        Found::Nothing
    } else if stamp.tab == Tab::Changes {
        let hay = match &find.found {
            Found::Code(code) if code.hay.version == stamp.version => code.hay.clone(),
            _ => Rc::new(hay(s, item, stamp.version)),
        };
        Found::Code(code(hay, &stamp.query))
    } else {
        let pages = match &find.found {
            Found::Prose(prose) if prose.pages.version == stamp.version && prose.pages.tab == stamp.tab => prose.pages.clone(),
            _ => Rc::new(pages(s, item, stamp.tab, stamp.version)),
        };
        Found::Prose(prose(pages, &stamp.query))
    };
    let total = found.total();
    let current = match was {
        _ if total == 0 => None,
        Some((i, place)) => place.and_then(|place| found.at_or_after(&place)).or(Some(i.min(total - 1))),
        None => Some(found.from_reader(s, &item.id)),
    };
    let Some(find) = &mut s.find else { return };
    find.tab = stamp.tab;
    find.found = found;
    find.current = current;
    find.stamp = Some(stamp);
}

fn hay(s: &App, item: &MergeRequest, version: (u64, u64)) -> Hay {
    let files = changed_files(s, &item.id).cloned().unwrap_or_default();
    let order: Vec<usize> = if commits::on() { (0..files.len()).collect() } else { guide::in_order(s, item, &files, &Filtered::off(files.len())) };
    let mut cells = Vec::new();
    let mut texts = HashMap::new();
    for &f in &order {
        match diff_view::cells(s, &item.id, f) {
            Some(rows) => {
                for cell in rows {
                    texts.extend(cell.shown.map(|text| ((f, cell.site), text)));
                    cells.push(Cell { f, site: cell.site, place: cell.row });
                }
            }
            None => {
                let lines = files[f].lines.iter().enumerate().filter(|(_, line)| patch::at(line).is_some());
                cells.extend(lines.map(|(l, _)| Cell { f, site: Site::Line(l), place: l + 1 }));
            }
        }
    }
    Hay { version, files, order: Order::of(&order), cells, texts }
}

fn code(hay: Rc<Hay>, query: &str) -> Code {
    let hits = find::hits(hay.cells.iter().map(|cell| hay.text(cell)), query, LIMIT);
    let mut by_site = HashMap::new();
    for (i, hit) in hits.hits.iter().enumerate() {
        let cell = &hay.cells[hit.cell];
        by_site.entry((cell.f, cell.site)).or_insert((i, 0)).1 += 1;
    }
    Code { hay, hits, by_site }
}

fn pages(s: &App, item: &MergeRequest, tab: Tab, version: (u64, u64)) -> Pages {
    let base = item.project_url();
    let mut parts = Vec::new();
    let mut read = |row: &str, thread: usize, key: &str, source: &str| {
        parts.extend(markdown::parts(key, source, base.as_deref()).into_iter().map(|part| Part { part, row: row.to_string(), thread }));
    };
    if tab == Tab::Overview {
        if s.editing_request(&item.id).is_none() {
            read("description", 0, &item.id, &item.description);
        }
    } else {
        let threads = s.store.discussions.get(&item.id).and_then(Loadable::value).cloned().unwrap_or_default();
        for (t, thread) in threads.iter().enumerate() {
            let row = format!("thread:{}", thread.id);
            for note in thread.notes.iter().filter(|note| !note.system) {
                read(&row, t, &format!("note-{}", note.id), &note.body);
            }
        }
    }
    Pages { version, tab, parts }
}

fn prose(pages: Rc<Pages>, query: &str) -> Prose {
    let fold = Fold::default();
    let mut hits = Vec::new();
    let mut by_part = HashMap::new();
    let mut more = false;
    'parts: for (p, part) in pages.parts.iter().enumerate() {
        let source = &part.part.source;
        let found: Vec<Vec<Range<usize>>> =
            if part.part.summary { fold.find(source, query).into_iter().map(|range| vec![range]).collect() } else { part.part.find(query, fold) };
        for ranges in found {
            if hits.len() == LIMIT {
                more = true;
                break 'parts;
            }
            by_part.entry(part.part.key.clone()).or_insert((hits.len(), 0)).1 += 1;
            hits.push((p, ranges));
        }
    }
    Prose { pages, hits, more, by_part }
}

enum Target {
    Code { f: usize, site: Site, files: Rc<Vec<FileDiff>> },
    Prose { tab: Tab, row: String, inside: Rc<[(String, bool)]> },
}

fn aim(s: &mut App, tx: &mut Tx, reveal: bool) {
    tx.instant();
    let Some(find) = &mut s.find else { return };
    find.aim = false;
    find.current_shown = false;
    let Some(at) = find.current else { return };
    let id = find.item.clone();
    let target = match &find.found {
        Found::Nothing => return,
        Found::Code(code) => {
            let Some(cell) = code.hits.hits.get(at).map(|hit| &code.hay.cells[hit.cell]) else { return };
            Target::Code { f: cell.f, site: cell.site, files: code.hay.files.clone() }
        }
        Found::Prose(prose) => {
            let Some(part) = prose.hits.get(at).map(|(p, _)| &prose.pages.parts[*p]) else { return };
            Target::Prose { tab: prose.pages.tab, row: part.row.clone(), inside: part.part.inside.clone() }
        }
    };
    let (tab, row) = match target {
        Target::Code { f, site, files } => {
            if diff_view::folded(s, &id, f) {
                if !reveal {
                    return;
                }
                super::open_file(s, &id, &files, f);
            }
            if let Site::Line(l) | Site::Struck(l) = site
                && reveal
            {
                super::hunks::aim_at_line(s, &id, &files, f, l);
            }
            diff_view::to_found(s, tx, &id, f, site);
            if let Some(find) = &mut s.find {
                find.current_shown = true;
            }
            return;
        }
        Target::Prose { tab, row, inside } => {
            let folded = inside.iter().any(|(section, open)| !s.details.get(section).copied().unwrap_or(*open));
            if folded && !reveal {
                return;
            }
            if folded {
                s.details.extend(inside.iter().map(|(section, _)| (section.clone(), true)));
            }
            (tab, row)
        }
    };
    if let Some(find) = &mut s.find {
        find.current_shown = true;
    }
    tx.scroll_center_highlight_unless_visible_in_instant(super::scroll_key(&id, tab), row, CURRENT);
}

pub(super) fn on_line(s: &App, page: &Page, f: usize, site: Site) -> Vec<TextHighlight> {
    let Some(Find { found: Found::Code(code), current, item, .. }) = &s.find else { return Vec::new() };
    if *item != page.item.id || !Rc::ptr_eq(&code.hay.files, &page.files) {
        return Vec::new();
    }
    let Some(&(first, count)) = code.by_site.get(&(f, site)) else { return Vec::new() };
    (first..first + count).map(|i| highlight(&page.look.k, code.hits.hits[i].range.clone(), Some(i) == *current)).collect()
}

fn highlight(k: &Kit, range: Range<usize>, current: bool) -> TextHighlight {
    let mark = crate::ui::theme::find_colors(k).highlight(range, current);
    if current { mark.key(CURRENT) } else { mark }
}

pub fn in_block(s: &App, doc: &str, index: usize) -> Vec<(Vec<Range<usize>>, Highlight)> {
    let Some(Find { found: Found::Prose(prose), current, .. }) = &s.find else { return Vec::new() };
    let Some(&(first, count)) = prose.by_part.get(&markdown::block_key(doc, index)) else { return Vec::new() };
    (first..first + count).map(|i| (prose.hits[i].1.clone(), if Some(i) == *current { Highlight::current().key(CURRENT) } else { Highlight::new() })).collect()
}

pub fn in_summary(s: &App, k: &Kit, key: &str) -> Vec<TextHighlight> {
    let Some(Find { found: Found::Prose(prose), current, .. }) = &s.find else { return Vec::new() };
    let Some(&(first, count)) = prose.by_part.get(key) else { return Vec::new() };
    (first..first + count).filter_map(|i| Some(highlight(k, prose.hits[i].1.first()?.clone(), Some(i) == *current))).collect()
}

fn query(s: &mut App) -> Option<&mut TextEdit> {
    s.find.as_mut().map(|find| &mut find.query)
}

fn placeholder(tab: Tab) -> &'static str {
    match tab {
        Tab::Changes => "Find in the changes",
        Tab::Conversation => "Find in the conversation",
        _ => "Find in the description",
    }
}

pub(super) fn bar(s: &App, page: &Page, open: Tab, room: Room) -> Option<El> {
    let find = s.find.as_ref().filter(|find| find.item == page.item.id)?;
    let (total, more) = (find.found.total(), find.found.more());
    let mut bar = FindBar::new(&find.query)
        .key(BAR)
        .appearance(FindBarAppearance::Floating)
        .width(Some(if room == Room::Tight { 300.0 } else { 340.0 }))
        .label("Find in review")
        .placeholder(placeholder(open))
        .matches(find.current, total)
        // A shortcut's name, not a label: the kit writes it as this platform does (⎋, Esc).
        .close_shortcut("escape")
        .on_edit_opt(query)
        .on_change(changed)
        .on_step(|s: &mut App, forward, tx: &mut Tx| {
            step(s, tx, forward);
        })
        .on_close(|s: &mut App, tx: &mut Tx| {
            close(s, tx);
        });
    // The kit counts "3 of 17" itself; a count in the thousands is written with them apart, and
    // one cut short says so.
    if total >= 1000 {
        bar = bar.status_text(find::status(false, find.current, total, more));
    }
    let (next, previous) = (actions::keys_label("find-next"), actions::keys_label("find-previous"));
    if !next.is_empty() {
        bar = bar.next_shortcut(next);
    }
    if !previous.is_empty() {
        bar = bar.previous_shortcut(previous);
    }
    Some(bar.build(&page.look.k).pin(None, Some(TOP), Some(RIGHT), None))
}

pub fn scene(s: &mut App, tab: Tab, query: &str, nth: usize) {
    let mut p = prefs::get();
    p.experimental_find = true;
    prefs::set_ephemeral(Some(p));
    let Some(item) = s.store.selected_id.clone() else { return };
    s.pending_jump = Some(super::Jump::Tab(tab));
    s.find = Some(Find {
        item,
        tab,
        query: TextEdit::new(query),
        back: None,
        found: Found::Nothing,
        current: Some(nth),
        stamp: None,
        aim: true,
        current_shown: false,
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use super::*;

    fn window(on: bool, scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(move |s, _| {
            scene(s);
            let mut p = prefs::get();
            p.experimental_find = on;
            prefs::set_ephemeral(Some(p));
        });
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut Runtime<App>) {
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn run(rt: &mut Runtime<App>, id: &str) {
        let run = actions::listed(&rt.state).into_iter().find(|c| c.id == id).unwrap_or_else(|| panic!("the command {id} is offered")).run;
        rt.update(move |s, tx| run(s, tx));
        settle(rt);
    }

    fn press(rt: &mut Runtime<App>, key: Key, shift: bool) {
        rt.key(KeyEvent { key, mods: Mods { shift, ..Mods::default() } });
        settle(rt);
    }

    fn type_in(rt: &mut Runtime<App>, text: &str) {
        for c in text.chars() {
            rt.key(KeyEvent { key: Key::Text(c.to_string().into()), mods: Mods::default() });
            rt.frame(1.0 / 60.0);
        }
        settle(rt);
    }

    fn find(rt: &Runtime<App>) -> &Find {
        rt.state.find.as_ref().expect("find is open")
    }

    fn status(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.role == "status" && e.path.contains(BAR)).and_then(|e| e.label)
    }

    fn on_screen(rt: &Runtime<App>, line: &str) -> bool {
        rt.elements().into_iter().any(|e| e.text.is_some_and(|t| t.replace('\u{200b}', "") == line) && e.rect[1] > 100.0 && e.rect[1] + e.rect[3] < 820.0)
    }

    fn title_of_find(rt: &Runtime<App>) -> String {
        actions::listed(&rt.state).into_iter().find(|c| c.id == "find").expect("⌘F is always a command").title
    }

    #[test]
    fn a_search_starts_from_the_first_match_drawn_below_the_top_of_the_view() {
        use super::super::diff_view::tests::{diff, files};
        use super::super::order::tests::{PLACES, reading, scroll, settle};
        let _serial = crate::test_support::serial();
        let mut rt = super::super::diff_view::tests::window(reading);
        let all = files(&rt);
        for y in PLACES {
            rt.update(|s, tx| {
                prefs::update(|p| p.experimental_find = true);
                close(s, tx);
            });
            scroll(&mut rt, y);
            let top = diff(&rt).visible_rows().start;
            let row = |f: usize, l: usize| {
                let e = diff(&rt).files().iter().position(|file| file.path() == all[f].path())?;
                let at = patch::at(&all[f].lines[l])?;
                diff(&rt).row_of_line(e, at.side, at.line)
            };
            let matches = all.iter().enumerate().flat_map(|(f, file)| (0..file.lines.len()).map(move |l| (f, l)));
            let matches = matches.filter(|&(f, l)| all[f].lines[l].text.starts_with("added")).filter_map(|(f, l)| Some((row(f, l)?, f, l)));
            let want = matches.filter(|(row, ..)| *row >= top).min().map(|(_, f, l)| (f, l));
            rt.update(|s, tx| {
                open(s, tx);
                s.find.as_mut().unwrap().query = TextEdit::new("added");
                changed(s, tx);
            });
            let find = rt.state.find.as_ref().unwrap();
            let Some(Place::Code { f, site: Site::Line(l), .. }) = find.current.and_then(|i| find.found.place(i)) else { panic!("a match") };
            assert_eq!(Some((f, l)), want, "from row {top}, {y} points down");
            settle(&mut rt);
        }
    }

    #[test]
    fn find_doesnt_open_behind_what_floats_over_the_review() {
        let _serial = crate::test_support::serial();
        let covers: [(&str, fn(&mut App)); 5] = [
            ("the inbox", |s| s.inbox_open = true),
            ("the review panel", |s| s.review_panel = s.store.selected_id.clone()),
            ("the palette", |s| s.palette.open = true),
            ("What’s New", |s| crate::scene_whats_new(s)),
            ("a picture opened large", |s| crate::scene_lightbox(s)),
        ];
        for (what, open) in covers {
            let mut rt = window(true, crate::scene_changes);
            assert!(offered(&rt.state), "find is the review's until something covers it");
            rt.update(move |s, _| {
                open(s);
                let mut p = prefs::get();
                p.experimental_find = true;
                prefs::set_ephemeral(Some(p));
            });
            settle(&mut rt);
            rt.update(|s, tx| actions::find(s, tx));
            settle(&mut rt);
            assert!(rt.state.find.is_none() && !rt.elements().iter().any(|e| e.path.contains(BAR)), "no bar behind {what}");
        }

        let mut rt = window(true, crate::scene_changes);
        rt.update(|s, tx| crate::ui::palette::toggle(s, tx));
        settle(&mut rt);
        assert!(rt.state.palette.open && !offered(&rt.state));
        assert_eq!(title_of_find(&rt), "Find in Review");
        rt.update(|s, tx| crate::ui::palette::toggle(s, tx));
        run(&mut rt, "find");
        assert!(rt.state.find.is_some(), "and it opens once the palette has closed");
    }

    #[test]
    fn with_the_experiment_off_find_is_the_queues_filter_as_it_was() {
        let _serial = crate::test_support::serial();
        let mut rt = window(false, crate::scene_changes);
        assert_eq!(title_of_find(&rt), "Find in the List");
        assert!(!actions::listed(&rt.state).iter().any(|c| c.id == "find-next" || c.id == "find-previous"), "nothing to step through");
        run(&mut rt, "find");
        assert!(rt.state.find.is_none());
        assert!(rt.elements().iter().any(|e| e.focused && e.path.contains("filter")), "the caret is in the queue's filter");
        assert!(!rt.elements().iter().any(|e| e.path.contains(BAR)), "no bar is drawn");
    }

    #[test]
    fn find_counts_the_matches_in_the_changes_and_steps_round_them() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_changes);
        assert_eq!(title_of_find(&rt), "Find in Review");
        run(&mut rt, "find");
        assert!(rt.state.find.is_some());
        assert_eq!(status(&rt), None, "an empty query says nothing");

        type_in(&mut rt, "CURSOR");
        assert_eq!(find(&rt).query.text, "CURSOR");
        let total = find(&rt).found.total();
        assert!(total > 2, "the fixture's export has a cursor in several lines, found {total}");
        assert_eq!(find(&rt).current, Some(0));
        assert_eq!(status(&rt), Some(format!("1 of {total}")));

        press(&mut rt, Key::Enter, false);
        assert_eq!(status(&rt), Some(format!("2 of {total}")));
        press(&mut rt, Key::Enter, true);
        press(&mut rt, Key::Enter, true);
        assert_eq!(status(&rt), Some(format!("{total} of {total}")), "back from the first is the last");
        run(&mut rt, "find-next");
        assert_eq!(status(&rt), Some(format!("1 of {total}")), "and on from the last is the first");
        run(&mut rt, "find-previous");
        assert_eq!(find(&rt).current, Some(total - 1));

        run(&mut rt, "find");
        type_in(&mut rt, "zzzz");
        assert_eq!(find(&rt).query.text, "zzzz");
        assert_eq!(find(&rt).current, None);
        assert_eq!(status(&rt).as_deref(), Some("No matches"));

        press(&mut rt, Key::Escape, false);
        assert!(rt.state.find.is_none(), "Escape closes it");
        assert!(!rt.elements().iter().any(|e| e.path.contains(BAR)));
    }

    #[test]
    fn the_find_bar_leaves_the_diff_toolbar_clear() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_changes);
        run(&mut rt, "find");
        type_in(&mut rt, "cursor");
        let bar = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(BAR)).expect("the find bar is on screen").rect;
        let overlaps = |a: [f32; 4], b: [f32; 4]| a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3];
        let controls: Vec<_> =
            rt.elements().into_iter().filter(|e| matches!(e.label.as_deref(), Some("Hide Files" | "Unified" | "Inline" | "Split"))).collect();
        assert!(!controls.is_empty(), "the diff toolbar is on screen");
        for control in controls {
            assert!(!overlaps(bar, control.rect), "{} at {:?} sits under the find bar at {bar:?}", control.label.unwrap_or_default(), control.rect);
        }
    }

    #[test]
    fn the_current_match_is_marked_apart_from_the_others() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_changes);
        run(&mut rt, "find");
        type_in(&mut rt, "cursor");
        let Found::Code(code) = &find(&rt).found else { panic!("the changes are code") };
        let hit = &code.hits.hits[0];
        let cell = &code.hay.cells[hit.cell];
        let text = code.hay.text(cell);
        assert!(text[hit.range.clone()].eq_ignore_ascii_case("cursor"), "{text}");
        assert!(on_screen(&rt, text), "the first match's line is in view");
        assert!(rt.find(CURRENT).is_some(), "its highlight answers to the key");
    }

    #[test]
    fn stepping_reaches_a_folded_file_and_rows_not_built_yet() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_big_diff);
        let id = rt.state.store.selected_id.clone().expect("a review");
        let files = rt.state.store.diffs.get(&id).and_then(Loadable::value).cloned().expect("the big diff");
        let last = files.len() - 1;
        let unique = files[last].lines.iter().rev().find(|l| l.text.contains("fn entry_")).expect("an entry").text.clone();
        let needle = unique.split('(').next().expect("its name").trim().to_string();
        let has = |f: &FileDiff| f.lines.iter().any(|l| l.text.contains(&needle));
        let wanted = files.iter().flat_map(|f| &f.lines).filter(|l| l.text.contains(&needle)).count();
        let first = files.iter().position(has).expect("a file with it");
        assert!(first < last && wanted > 1, "the first match and the last are in different files");
        let folds = [first, last].map(|f| rt.state.fold_key(&id, &files[f].id()));
        rt.update({
            let folds = folds.clone();
            move |s, _| s.collapsed.extend(folds)
        });
        settle(&mut rt);

        run(&mut rt, "find");
        type_in(&mut rt, &needle);
        assert_eq!(find(&rt).found.total(), wanted, "folded files count too");
        assert_eq!(find(&rt).current, Some(0));
        assert!(rt.state.collapsed.contains(&folds[0]), "typing unfolds nothing");

        press(&mut rt, Key::Enter, false);
        assert_eq!(find(&rt).current, Some(0));
        assert!(!rt.state.collapsed.contains(&folds[0]), "reaching it unfolds the file");
        assert!(rt.find(CURRENT).is_some(), "and marks it");

        press(&mut rt, Key::Enter, true);
        assert_eq!(find(&rt).current, Some(wanted - 1));
        assert!(!rt.state.collapsed.contains(&folds[1]));
        assert!(on_screen(&rt, &unique), "its line is scrolled into view");
        assert_eq!(status(&rt), Some(format!("{wanted} of {wanted}")), "unfolding kept the count and the place");
    }

    fn walk(rt: &mut Runtime<App>, query: &str, what: &str) -> usize {
        run(rt, "find");
        type_in(rt, query);
        let total = find(rt).found.total();
        assert!(total > 0, "{query} is in the {what}");
        for i in 0..total {
            assert_eq!(find(rt).current, Some(i), "{what}");
            let at = rt.find(CURRENT).unwrap_or_else(|| panic!("match {} of {total} is marked in the {what}", i + 1));
            assert!(at.1 > 90.0 && at.1 < 820.0, "match {} of {total} is in view in the {what}, at {at:?}", i + 1);
            press(rt, Key::Enter, false);
        }
        assert_eq!(find(rt).current, Some(0), "and round to the first");
        total
    }

    #[test]
    fn every_match_is_marked_in_each_diff_view() {
        use crate::data::diff::DiffMode;
        let _serial = crate::test_support::serial();
        for mode in DiffMode::ALL {
            let mut rt = window(true, crate::scene_changes);
            rt.update(move |_, _| prefs::update(|p| p.diff_mode = mode));
            settle(&mut rt);
            walk(&mut rt, "cursor", &format!("{mode:?} diff"));
        }
    }

    #[test]
    fn lines_shown_from_a_gap_are_searched_as_the_diffs_own_are() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_diff_context);
        let id = rt.state.store.selected_id.clone().expect("a review");
        let cells = diff_view::cells(&rt.state, &id, 0).expect("the first file is open");
        assert!(cells.iter().any(|cell| matches!(cell.site, Site::Shown(_))), "the scene shows lines from a gap");
        walk(&mut rt, "self", "diff with its context shown");
        let Found::Code(code) = &find(&rt).found else { panic!("the changes are code") };
        assert!(code.hits.hits.iter().any(|hit| matches!(code.hay.cells[hit.cell].site, Site::Shown(_))), "some of the matches are in the shown lines");
    }

    #[test]
    fn find_in_the_conversation_marks_every_match_in_the_comments() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_discussion);
        walk(&mut rt, "the", "conversation");
        assert!(matches!(find(&rt).found, Found::Prose(_)));
    }

    #[test]
    fn find_on_the_overview_reads_the_description_and_opens_a_folded_section() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_to_review);
        assert!(rt.state.details.is_empty(), "the description's section starts folded");
        let total = walk(&mut rt, "the", "description");
        let Found::Prose(prose) = &find(&rt).found else { panic!("the description is prose") };
        let folded = prose.hits.iter().filter(|(p, _)| !prose.pages.parts[*p].part.inside.is_empty()).count();
        assert!(folded > 0 && folded < total, "some of its matches are in the folded section");
        assert!(rt.state.details.values().any(|&open| open), "which stepping to them opened");
    }

    #[test]
    fn closing_hands_the_keyboard_back() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_changes);
        let focused = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| e.focused).map(|e| e.path);
        run(&mut rt, "filter");
        let before = focused(&rt).expect("the filter has the caret");
        assert!(before.contains("filter"), "{before}");
        if cfg!(not(target_os = "macos")) {
            rt.key(KeyEvent { key: Key::Text("f".into()), mods: Mods { ctrl: true, ..Mods::default() } });
            settle(&mut rt);
            assert!(rt.state.find.is_some(), "Ctrl+F opens find from a text field");
            assert!(focused(&rt).is_some_and(|path| path.contains(BAR)), "with the caret in its field");
            press(&mut rt, Key::Escape, false);
            assert!(rt.state.find.is_none());
            assert_eq!(focused(&rt), Some(before), "and Escape puts it back where it was");
        }
        run(&mut rt, "find");
        assert!(actions::listed(&rt.state).iter().any(|c| c.id == "find-next"), "an open find can be stepped through");
        rt.update(|_, tx| tx.blur());
        settle(&mut rt);
        press(&mut rt, Key::Escape, false);
        assert!(rt.state.find.is_none(), "Escape closes it from the page too");
        assert_eq!(focused(&rt), None);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_job_logs_search_keeps_its_keys_while_the_caret_is_in_it() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 2300.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            crate::scene_pipeline_log_search(s);
            prefs::update(|p| p.experimental_find = true);
        });
        settle(&mut rt);
        let shown = |rt: &Runtime<App>, words: &str| rt.elements().iter().any(|e| e.text.as_deref() == Some(words));
        let in_log = |rt: &Runtime<App>| rt.elements().into_iter().any(|e| e.focused && e.path.contains("log-query"));
        let ctrl = |rt: &mut Runtime<App>, c: &str, shift: bool| {
            rt.key(KeyEvent { key: Key::Text(c.into()), mods: Mods { ctrl: true, shift, ..Mods::default() } });
            settle(rt);
        };
        assert!(shown(&rt, "2 of 6"), "the log's search is on its second match");
        let (x, y) = rt.find("log-query").expect("the log's search field");
        rt.pointer_move(x + 4.0, y + 4.0);
        rt.pointer_down(x + 4.0, y + 4.0);
        rt.pointer_up(x + 4.0, y + 4.0);
        settle(&mut rt);
        assert!(in_log(&rt));

        ctrl(&mut rt, "g", false);
        assert!(shown(&rt, "3 of 6"));
        ctrl(&mut rt, "G", true);
        assert!(shown(&rt, "2 of 6"));
        ctrl(&mut rt, "f", false);
        assert!(rt.state.find.is_none() && in_log(&rt), "no second bar opens over the page");

        rt.update(|s, tx| assert!(open(s, tx)));
        settle(&mut rt);
        let (x, y) = rt.find("log-query").expect("the log's search field");
        rt.pointer_move(x + 4.0, y + 4.0);
        rt.pointer_down(x + 4.0, y + 4.0);
        rt.pointer_up(x + 4.0, y + 4.0);
        settle(&mut rt);
        press(&mut rt, Key::Escape, false);
        assert!(rt.state.log_finds.is_empty(), "Escape closed the log's search");
        assert!(rt.state.find.is_some(), "and not the review's");
        ctrl(&mut rt, "f", false);
        assert!(rt.elements().into_iter().any(|e| e.focused && e.path.contains(BAR)));
        press(&mut rt, Key::Escape, false);
        assert!(rt.state.find.is_none());
    }

    #[test]
    fn find_closes_when_the_review_changes_or_the_experiment_is_turned_off() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_changes);
        run(&mut rt, "find");
        type_in(&mut rt, "cursor");
        let other =
            rt.state.store.visible_items().iter().map(|m| m.id.clone()).find(|id| Some(id) != rt.state.store.selected_id.as_ref()).expect("another review");
        rt.update(move |s, _| s.store.select(Some(other)));
        settle(&mut rt);
        assert!(rt.state.find.is_none(), "another review has no find open");

        run(&mut rt, "find");
        assert!(rt.state.find.is_some());
        rt.update(|_, _| prefs::update(|p| p.experimental_find = false));
        settle(&mut rt);
        assert!(rt.state.find.is_none(), "and without the experiment there is none");
    }

    #[test]
    fn find_follows_the_reader_to_the_conversation_and_marks_its_comments() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_discussion);
        let id = rt.state.store.selected_id.clone().expect("a review");
        let threads = rt.state.store.discussions.get(&id).and_then(Loadable::value).cloned().expect("its threads");
        let bodies: Vec<String> = threads.iter().flat_map(|t| &t.notes).filter(|n| !n.system).map(|n| n.body.to_lowercase()).collect();
        let word = bodies.iter().flat_map(|b| b.split(|c: char| !c.is_ascii_alphabetic())).find(|w| w.len() > 5).expect("a long word").to_string();
        run(&mut rt, "find");
        type_in(&mut rt, &word);
        let Found::Prose(prose) = &find(&rt).found else { panic!("the conversation is prose") };
        assert!(!prose.hits.is_empty(), "{word} is in a comment");
        let total = prose.hits.len();
        assert_eq!(status(&rt), Some(format!("1 of {total}")));

        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Tab(Tab::Changes)));
        settle(&mut rt);
        assert!(matches!(find(&rt).found, Found::Code(_) | Found::Nothing));
        assert_eq!(find(&rt).tab, Tab::Changes);
        assert_eq!(find(&rt).query.text, word, "the query stays");
    }
}
