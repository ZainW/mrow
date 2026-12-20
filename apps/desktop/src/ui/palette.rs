//! The command palette (⇧⌘P): every command in `actions::COMMANDS` that would do something now,
//! found by typing part of its title, and below them the requests of every account, in any of its
//! lists, found by title or number. It opens and closes at once: it's opened many times a day.

use std::rc::Rc;

use rune::{El, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{KeybindMetrics, Kit, TextInput};

use crate::app::App;
use crate::data::forge::Forge;
use crate::data::models::MergeRequest;
use crate::data::store::QueueMode;
use crate::ui::actions::{self, Listed};
use crate::ui::components::{forge_mark, rule};
use crate::ui::icons as I;
use crate::ui::listnav;
use crate::ui::theme::{MEDIUM, Pal, mono, ui};
use crate::ui::tips;

/// The query's field, focused when the palette opens.
const FIELD: &str = "palette-query/input";
/// The list the rows sit in.
const LIST: &str = "palette-list";
/// What the list scrolls in, for revealing the row the keyboard is on.
const SCROLL: &str = "palette-scroll";
/// A row's height.
const ROW: f32 = 32.0;
/// The list's height in a panel at its tallest, which Page Up and Page Down cross a screenful
/// of: the panel's 460 less the field above the list and the keys under it.
const LIST_HEIGHT: f32 = 374.0;
/// The most requests it lists: enough to find one by a word, few enough to read.
const MOST_REQUESTS: usize = 20;

/// The keys the palette itself answers to, under its list, as this platform names them. What
/// Return does is said of the row the keyboard is on: it runs a command and opens a request.
fn footer(on_request: bool) -> [(&'static [&'static str], &'static str); 3] {
    let does = if on_request { "to open" } else { "to run" };
    if crate::platform::keys_as_mac() {
        [(&["↑", "↓"], "to choose"), (&["↩"], does), (&["esc"], "to close")]
    } else {
        [(&["↑", "↓"], "to choose"), (&["Enter"], does), (&["Esc"], "to close")]
    }
}

/// From the window's top to the palette's: under the header and clear of a review's own bar of
/// tabs and buttons, which the panel's edge would otherwise cut through.
const TOP: f32 = 96.0;
/// What a digit of a request's reference is wide, in the 12-point mono it's set in, and the
/// most characters the column for references grows to.
const REFERENCE_CHAR: f32 = 7.2;
const REFERENCE_MOST: usize = 12;

/// How wide the column of references is: as wide as the longest among the requests showing, so
/// every title starts at one edge.
fn reference_width(list: &[Entry]) -> f32 {
    let longest = list.iter().filter_map(|e| if let Entry::Request { reference, .. } = e { Some(reference.chars().count()) } else { None }).max().unwrap_or(0);
    (longest.min(REFERENCE_MOST) as f32 * REFERENCE_CHAR).ceil()
}

/// What's typed, and the row the keyboard is on.
pub struct Palette {
    pub query: TextEdit,
    pub pick: usize,
    pub open: bool,
}

/// One row: a command, or a request in any list to go to.
pub enum Entry {
    Command(Listed),
    Request {
        id: String,
        reference: String,
        title: String,
        forge: Forge,
        /// The list it's in.
        mode: QueueMode,
        /// Whether to draw its forge's mark: there's more than one account to tell apart.
        mark: bool,
    },
}

/// A row of the list as it's drawn: a caption over a kind of entry, or the entry at an index.
enum Line {
    Caption(&'static str),
    Entry(usize),
}

impl Entry {
    fn key(&self) -> String {
        match self {
            Entry::Command(c) => format!("cmd-{}", c.id),
            Entry::Request { id, .. } => format!("go-{id}"),
        }
    }
}

pub fn toggle(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if s.palette.open {
        s.palette.open = false;
        return;
    }
    s.palette.query = TextEdit::new("");
    s.palette.pick = 0;
    s.palette.open = true;
    tx.focus(FIELD, false);
}

fn close(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.palette.open = false;
}

pub(crate) fn field_query(s: &mut App) -> &mut TextEdit {
    &mut s.palette.query
}

/// How well `query` fits `hay`, higher is better; None when it doesn't. In order: `hay` starts
/// with it, a word in `hay` does, its letters start the words ("cl" for Copy Link), it's
/// somewhere inside, or its letters are, in order, with word starts counting for more.
pub fn fit(query: &str, hay: &str) -> Option<i32> {
    let q: Vec<char> = query.trim().to_lowercase().chars().collect();
    if q.is_empty() {
        return Some(0);
    }
    let h: Vec<char> = hay.to_lowercase().chars().collect();
    let starts_word = |i: usize| i == 0 || !h[i - 1].is_alphanumeric();
    let at = |i: usize| h[i..].starts_with(&q);
    let found: Vec<usize> = (0..h.len()).filter(|&i| at(i)).collect();
    if found.first() == Some(&0) {
        return Some(5000);
    }
    if let Some(&i) = found.iter().find(|&&i| starts_word(i)) {
        return Some(4000 - i as i32);
    }
    let letters: Vec<char> = q.iter().copied().filter(|c| !c.is_whitespace()).collect();
    let mut words = (0..h.len()).filter(|&i| starts_word(i) && h[i].is_alphanumeric());
    if letters.iter().all(|c| words.any(|i| h[i] == *c)) {
        return Some(3000);
    }
    if let Some(&i) = found.first() {
        return Some(2000 - i as i32);
    }
    // Letters in order, each taken at the next word start it can be, else the next place.
    let (mut from, mut score, mut last) = (0, 1000, None::<usize>);
    for c in letters {
        let word = (from..h.len()).find(|&i| h[i] == c && starts_word(i));
        let any = (from..h.len()).find(|&i| h[i] == c)?;
        let i = word.filter(|&w| w == any || last.is_none_or(|l| w - l < 4)).unwrap_or(any);
        if starts_word(i) {
            score += 10;
        }
        if let Some(l) = last {
            score -= (i - l - 1).min(10) as i32;
        }
        last = Some(i);
        from = i + 1;
    }
    Some(score)
}

/// How well `query` names a request: by its number ("231", "!231"), or by its title.
fn request_fit(query: &str, reference_mark: &str, iid: &str, title: &str) -> Option<i32> {
    let number = query.trim().trim_start_matches(reference_mark);
    if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) && iid.starts_with(number) {
        return Some(if iid == number { 5100 } else { 5000 });
    }
    fit(query, title)
}

/// Best first, keeping the given order between equals, and dropping what doesn't fit.
fn ranked<T>(items: Vec<T>, score: impl Fn(&T) -> Option<i32>) -> Vec<T> {
    let mut scored: Vec<(i32, T)> = items.into_iter().filter_map(|t| score(&t).map(|n| (n, t))).collect();
    scored.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    scored.into_iter().map(|(_, t)| t).collect()
}

/// How well `query` finds a request: by its number, its title, or its reference ("web#42").
fn found_fit(query: &str, m: &MergeRequest) -> Option<i32> {
    let by_name = request_fit(query, m.kind().reference_mark(), &m.iid, &m.title);
    by_name.max(fit(query, &m.short_reference()).map(|n| n - 500))
}

/// Where a list comes in a tie: the lists that need me before the ones that don't.
fn list_rank(mode: QueueMode) -> u8 {
    match mode {
        QueueMode::ToReview => 0,
        QueueMode::Mine => 1,
        QueueMode::Reviewed => 2,
        QueueMode::Done => 3,
    }
}

/// The requests of every list that `query` finds, best fit first and at most `MOST_REQUESTS`,
/// each with its score. Equal fits go by list (to review first), then the latest activity.
pub fn search<'a>(pool: Vec<(&'a MergeRequest, QueueMode)>, query: &str) -> Vec<(i32, &'a MergeRequest, QueueMode)> {
    let mut found: Vec<(i32, &MergeRequest, QueueMode)> = pool.into_iter().filter_map(|(m, mode)| Some((found_fit(query, m)?, m, mode))).collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(list_rank(a.2).cmp(&list_rank(b.2))).then(b.1.updated_at.cmp(&a.1.updated_at)));
    found.truncate(MOST_REQUESTS);
    found
}

/// The rows for what's typed: the commands that fit (all of them, in the table's order, before
/// anything is typed), then the requests of every account that do.
pub fn entries(s: &App) -> Vec<Entry> {
    let query = if s.palette.open { s.palette.query.text.trim() } else { "" };
    let requests = if query.is_empty() { vec![] } else { search(s.store.listed_everywhere(), query) };
    // A request whose title starts with what's typed beats a command its letters only scatter through.
    let strong = query.chars().count() >= 3 && requests.first().is_some_and(|(n, ..)| *n >= 4000);
    let commands = ranked(actions::listed(s), |c| fit(query, &c.title).filter(|&n| !strong || n >= 2000));
    let mark = s.store.forges().len() > 1;
    let mut out: Vec<Entry> = commands.into_iter().map(Entry::Command).collect();
    out.extend(requests.into_iter().map(|(_, m, mode)| Entry::Request {
        id: m.id.clone(),
        reference: m.reference(),
        title: m.title.clone(),
        forge: m.kind(),
        mode,
        mark,
    }));
    out
}

fn picked(s: &App, count: usize) -> usize {
    if s.palette.open { s.palette.pick } else { 0 }.min(count.saturating_sub(1))
}

/// Closes the palette, then runs the row at `index`.
fn run(s: &mut App, tx: &mut Tx, index: usize) {
    let Some(entry) = entries(s).into_iter().nth(index) else { return };
    close(s, tx);
    match entry {
        Entry::Command(c) => crate::ui::actions::dispatch(s, tx, c.id, c.run),
        Entry::Request { id, mode, .. } => {
            // Picked over a sheet, it shows rather than opening behind it.
            crate::ui::settings::close(s, tx);
            s.inbox_open = false;
            s.store.go_to(&id, mode);
            // A filter that hid it was put away by the store; the field says so too.
            if s.store.filter.is_empty() {
                s.filter.clear();
            }
            tx.scroll_into_view(format!("rows/{id}"));
        }
    }
}

/// The keys that move through the rows from the field, which keeps the caret: `listnav` says
/// which they are and where each lands.
fn palette_keys(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let Some(step) = listnav::step(ev, &s.palette.query, listnav::page(LIST_HEIGHT, ROW)) else { return false };
    tx.instant();
    let list = entries(s);
    let Some(next) = listnav::land(step, tx.key_repeat(), picked(s, list.len()), list.len()) else { return true };
    if s.palette.open {
        s.palette.pick = next;
    }
    if next == 0 {
        // The first row brings the caption over it along.
        tx.scroll_to_instant(SCROLL, 0.0, 0.0);
    } else {
        tx.scroll_into_view_in(SCROLL, list[next].key());
    }
    true
}

/// What the list says when nothing fits: why, when the query names a command that can't run now
/// (the palette lists only those that can).
fn empty_line(s: &App, query: &str) -> String {
    let hidden = ranked(actions::unavailable(s), |(title, _)| fit(query, title).filter(|&n| n >= 3000));
    match hidden.first() {
        Some((title, why)) => format!("{} can’t run now. {why}", title.trim_end_matches('…')),
        None => format!("Nothing in this list matches “{query}”."),
    }
}

fn caption(p: &Pal, title: &str) -> El {
    el().w_full().px(10.0).pt(8.0).pb(4.0).child(text(title.to_string()).font(ui(12.0, MEDIUM)).color(p.tertiary).single_line())
}

/// The kit as the keys on the selected row read it. A keycap's own fill is the fill of the row
/// the keyboard is on, so there its caps would be lost in the row: they take the panel's own
/// surface instead, and the ink of the row's title.
pub fn picked_kit(k: &Kit) -> Kit {
    let mut picked = k.clone();
    picked.metrics.keybind =
        Some(KeybindMetrics { fill: Some(k.c.surface_float), text_color: Some(k.c.text_base), ..k.metrics.keybind.unwrap_or_else(|| KeybindMetrics::kit(k)) });
    picked
}

/// A row, filled while the keyboard is on it; the pointer's hover is the lighter fill. A
/// command's keys are drawn as keycaps; the row's label says them.
fn entry_row(p: &Pal, k: &Kit, entry: &Entry, on: bool, reference_width: f32) -> El {
    let look = crate::ui::look(p.dark);
    let (label, body) = match entry {
        Entry::Command(c) => {
            let mut r = row()
                .gap(12.0)
                .center_y()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(text(c.title.clone()).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0));
            if let Some(keys) = &c.keys {
                r = r.child(tips::keycaps(if on { &look.picked } else { k }, keys));
            }
            let label = match &c.keys {
                Some(keys) => format!("{}, {}", c.title, tips::menu_written(keys)),
                None => c.title.clone(),
            };
            (label, r)
        }
        Entry::Request { reference, title, forge, mode, mark, .. } => {
            let mut r = row().gap(8.0).center_y().grow(1.0).shrink().min_w(0.0);
            if *mark {
                r = r.child(forge_mark(p, *forge, 14.0));
            }
            let r = r
                .child(text(reference.clone()).font(mono(12.0, MEDIUM).features("'tnum' 1")).color(p.secondary).single_line().truncate().w(reference_width))
                .child(text(title.clone()).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
                .child(text(mode.title()).font(ui(12.0, 400.0)).color(p.tertiary).single_line());
            // A long title truncates: its tip has the rest.
            let on = if *mark { format!(", {}", forge.name()) } else { String::new() };
            (format!("Go to {reference}, {title}{on}, in {}", mode.title()), r.help(title.clone()))
        }
    };
    // Found again by its key when pressed: a row can outlive the place it had in the list.
    let key = entry.key();
    let mut r = row()
        .role("option")
        .label(label)
        .focus_selected(on)
        .w_full()
        .h(ROW)
        .px(10.0)
        .center_y()
        // The panel's 12 less the list's 6 inset, so the corners run parallel.
        .radius(6.0)
        .child(body)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if let Some(index) = entries(s).iter().position(|e| e.key() == key) {
                run(s, tx, index);
            }
        });
    r = if on { r.fill(p.selected) } else { r.hover(p.hover).press(p.hover) };
    r
}

/// The palette, near the top of the window, over everything else.
pub fn panel(s: &App, p: &Pal, k: &Kit) -> Option<El> {
    if !s.palette.open {
        return None;
    }
    let palette = &s.palette;
    let list = Rc::new(entries(s));
    let on = picked(s, list.len());
    let noun = s.store.noun();
    let field = TextInput::new(&palette.query)
        .plain()
        .width(None)
        .height(30.0)
        .text_style(ui(14.0, 400.0))
        .spellcheck(false)
        .placeholder(format!("Run a command, or find a {noun} by title or number"))
        .label(format!("Search commands and {noun}s"))
        .active_descendant(list.get(on).map(Entry::key))
        .on_edit(field_query)
        .on_change(|s: &mut App, tx: &mut Tx| {
            if s.palette.open {
                s.palette.pick = 0;
            }
            // The best match is first: the list shows from its top again.
            tx.scroll_to_instant(SCROLL, 0.0, 0.0);
        })
        .on_key(palette_keys)
        .on_submit(move |s: &mut App, tx: &mut Tx| {
            let count = entries(s).len();
            if count > 0 {
                run(s, tx, picked(s, count));
            }
        })
        .build(k);
    let head = row()
        .key("palette-query")
        .w_full()
        .h(48.0)
        .pl(16.0)
        .pr(12.0)
        .gap(10.0)
        .center_y()
        .child(icon(&I::SEARCH, 14.0).color(p.tertiary))
        .child(field.grow(1.0).shrink().min_w(0.0));

    let query = palette.query.text.trim();
    let listbox = col().key(LIST).label(format!("Commands and {noun}s")).w_full().px(6.0).py(6.0);
    let rows = if list.is_empty() {
        let line = text(empty_line(s, query)).font(ui(13.0, 400.0)).color(p.secondary).wrap();
        listbox.role("listbox").child(el().w_full().px(10.0).py(8.0).child(line))
    } else {
        // Captions only once requests join the commands, to tell the two apart.
        let first_request = list.iter().position(|e| matches!(e, Entry::Request { .. }));
        let mut lines = Vec::with_capacity(list.len() + 2);
        if first_request.is_some_and(|i| i > 0) {
            lines.push(Line::Caption("Commands"));
        }
        for i in 0..list.len() {
            if first_request == Some(i) {
                lines.push(Line::Caption("Go to"));
            }
            lines.push(Line::Entry(i));
        }
        let keys = lines
            .iter()
            .map(|line| match line {
                Line::Caption(title) => format!("caption-{}", title.to_lowercase().replace(' ', "-")),
                Line::Entry(i) => list[*i].key(),
            })
            .collect();
        let option: Vec<bool> = lines.iter().map(|line| matches!(line, Line::Entry(_))).collect();
        let (pal, kit, list, reference_width) = (*p, p.kit(), list.clone(), reference_width(&list));
        listnav::rows(listbox, ROW, keys, &option, move |_: &App, i| match lines[i] {
            Line::Caption(title) => caption(&pal, title),
            Line::Entry(n) => entry_row(&pal, &kit, &list[n], n == on, reference_width),
        })
    };
    let scroller =
        col().key(SCROLL).w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).scroll_edge_fade(12.0).scroll_margin(12.0).child(rows);
    let mut hint = row().gap(14.0).center_y();
    for (caps, does) in footer(matches!(list.get(on), Some(Entry::Request { .. }))) {
        let does = text(does).font(ui(12.0, 400.0)).color(p.tertiary).single_line();
        hint = hint.child(row().gap(6.0).center_y().child(tips::keycaps_of(k, caps)).child(does));
    }
    let panel = col()
        .key("palette")
        .role("dialog")
        .label("Command Palette")
        .w_full()
        .max_w(600.0)
        .shrink()
        .min_h(0.0)
        .max_h(460.0)
        .radius(12.0)
        .fill(p.elevated)
        .border(1.0, p.line);
    // The theme's shadow for what floats.
    let panel = k
        .elevate(panel, &k.elevation.md)
        .instant_changes()
        .child(head)
        .child(rule(p))
        .child(scroller)
        .child(rule(p))
        .child(el().w_full().px(16.0).py(9.0).child(hint))
        .modal_tx(true, close);
    // Under the header, centred on the window; the layer gives clicks outside the panel to the
    // modal, which closes it.
    // No fade in or out on any path, Escape and a click outside included: it's opened all day.
    Some(
        col()
            .key("palette-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .items_center()
            .pt(TOP)
            .px(16.0)
            .pb(16.0)
            .transition(rune::Transition::none())
            .child(panel),
    )
}

#[cfg(test)]
mod tests {
    use rune::{Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Runtime};

    use super::*;

    fn order<'a>(query: &str, titles: &[&'a str]) -> Vec<&'a str> {
        ranked(titles.to_vec(), |t| fit(query, t))
    }

    #[test]
    fn return_is_said_to_open_a_request_and_to_run_a_command() {
        assert_eq!(footer(true)[1].1, "to open");
        assert_eq!(footer(false)[1].1, "to run");
        assert_eq!((footer(true)[0].1, footer(true)[2].1), ("to choose", "to close"), "the rest is said the same of both");
    }

    #[test]
    fn the_references_column_is_as_wide_as_the_longest_showing() {
        let request = |reference: &str| Entry::Request {
            id: reference.into(),
            reference: reference.into(),
            title: "A title".into(),
            forge: Forge::Gitlab,
            mode: QueueMode::Mine,
            mark: false,
        };
        assert_eq!(reference_width(&[]), 0.0);
        let short = reference_width(&[request("!61")]);
        let mixed = reference_width(&[request("!61"), request("!214"), request("#39")]);
        assert!(mixed > short, "{mixed} against {short}");
        assert_eq!(mixed, reference_width(&[request("!214")]), "the longest sets it");
        assert_eq!(mixed, (4.0 * REFERENCE_CHAR).ceil());
        // One long reference doesn't take the titles' room.
        assert_eq!(reference_width(&[request("platform/fieldnotes-ledger!21400")]), (REFERENCE_MOST as f32 * REFERENCE_CHAR).ceil());
    }

    #[test]
    fn the_keys_on_the_selected_row_stand_out_of_it_in_every_theme() {
        use crate::ui::rex_themes::THEMES;
        for p in THEMES.iter().map(Pal::from_rex).chain([Pal::new(false), Pal::new(true)]) {
            let k = p.kit();
            let caps = picked_kit(&k).metrics.keybind.expect("its own keycaps");
            // The row is the panel's surface under the selection's wash; the caps are that surface.
            assert_eq!(caps.fill, Some(p.elevated));
            assert!(p.selected.a > 0.0 && p.selected != p.elevated, "a wash the surface shows through");
            assert_eq!(caps.text_color, Some(p.text), "in the ink of the row's title");
            let stock = k.metrics.keybind.unwrap_or_else(|| KeybindMetrics::kit(&k));
            assert_eq!((caps.height, caps.padding_x, caps.radius), (stock.height, stock.padding_x, stock.radius), "the same caps, so the row doesn't move");
        }
    }

    #[test]
    fn nothing_typed_keeps_the_table_order() {
        let titles = ["Refresh", "Approve", "Copy Link"];
        assert_eq!(order("", &titles), titles);
        assert_eq!(order("   ", &titles), titles);
    }

    #[test]
    fn matching_ignores_case_and_drops_what_does_not_fit() {
        assert_eq!(order("APPR", &["Refresh", "Approve"]), ["Approve"]);
        assert_eq!(fit("xyz", "Approve"), None);
    }

    #[test]
    fn prefixes_and_word_starts_rank_above_scattered_letters() {
        // A prefix first, then words that start with it, the earlier word first.
        assert_eq!(order("re", &["Mark All as Read", "Finish Review…", "Refresh"]), ["Refresh", "Finish Review…", "Mark All as Read"]);
        // A word's start beats the same letters inside a word.
        assert_eq!(order("view", &["Overview", "Finish Review…", "View Changes"]), ["View Changes", "Overview", "Finish Review…"]);
        // Initials beat letters scattered through a word.
        assert_eq!(order("cl", &["Uncle", "Copy Link"]), ["Copy Link", "Uncle"]);
        // Scattered letters still fit, with word starts counting for more.
        assert!(fit("tsb", "Toggle Sidebar").is_some());
        assert!(fit("nxt", "Show Next Tab") > fit("nxt", "Unexpected Text"));
    }

    #[test]
    fn requests_are_found_by_number_with_or_without_their_mark() {
        assert_eq!(request_fit("231", "!", "231", "Remove the v1 export"), Some(5100));
        assert_eq!(request_fit("!23", "!", "231", "Remove the v1 export"), Some(5000));
        assert_eq!(request_fit("#23", "#", "231", "Remove the v1 export"), Some(5000));
        assert_eq!(request_fit("v1", "!", "231", "Remove the v1 export"), Some(4000 - 11));
        assert_eq!(request_fit("42", "!", "231", "Remove the v1 export"), None);
    }

    /// The fictional queue, with what's typed in an open palette.
    fn app(query: &str) -> App {
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut s = App::default();
        let (accounts, diffs, threads) = crate::fixtures::load();
        s.store.load_fixture(accounts, diffs, threads);
        s.store.forge = crate::data::forge::Forge::Gitlab;
        s.palette = Palette { query: TextEdit::new(query), pick: 0, open: true };
        s
    }

    fn titles(s: &App) -> Vec<String> {
        entries(s)
            .into_iter()
            .map(|e| match e {
                Entry::Command(c) => c.title,
                Entry::Request { reference, .. } => reference,
            })
            .collect()
    }

    #[test]
    fn commands_that_cannot_run_are_left_out_and_say_why_when_asked_for() {
        let _serial = crate::test_support::serial();
        let mut s = app("approve");
        s.store.select(None);
        assert!(titles(&s).is_empty());
        assert_eq!(empty_line(&s, "approve"), "Approve can’t run now. Open a merge request first.");
        assert!(!titles(&app("")).iter().any(|t| t == "Command Palette…"), "the palette doesn't list itself");

        let first = s.store.visible_items().first().map(|m| m.id.clone());
        s.store.select(first);
        assert_eq!(titles(&s).first().map(String::as_str), Some("Approve"));
    }

    #[test]
    fn a_command_lists_the_keys_it_answers_to_now() {
        let _serial = crate::test_support::serial();
        let keys = |s: &App, id: &str| {
            entries(s).into_iter().find_map(|e| matches!(&e, Entry::Command(c) if c.id == id).then_some(e)).map(|e| match e {
                Entry::Command(c) => c.keys.map(|k| k.to_string()),
                Entry::Request { .. } => None,
            })
        };
        let s = app("");
        let own = actions::keys_for("refresh").expect("Refresh has keys").to_string();
        assert_eq!(keys(&s, "refresh"), Some(Some(own)));
        assert_eq!(keys(&s, "mark-read"), Some(None), "a command without keys shows none");
        // Keys of my own show in place of the command's, and a command I took them from shows none.
        let mine = [("refresh", "ctrl+alt+g"), ("inbox", "")].map(|(id, keys)| (id.to_string(), keys.to_string()));
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs { experimental_shortcuts: true, shortcuts: mine.into(), ..Default::default() }));
        assert_eq!(keys(&s, "refresh"), Some(Some("ctrl+alt+g".to_string())));
        assert_eq!(keys(&s, "inbox"), Some(None));
    }

    #[test]
    fn a_field_edit_leaves_a_closed_palette_closed() {
        let _serial = crate::test_support::serial();
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut s = App::default();
        assert!(!s.palette.open);
        field_query(&mut s).text = "Settings".into();
        assert!(!s.palette.open);
        assert_eq!(s.palette.query.text, "Settings");
    }

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    /// The window on the fictional queue with the palette open, as ⇧⌘P opens it.
    fn opened() -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| crate::fixture(s));
        frames(&mut rt);
        rt.update(toggle);
        frames(&mut rt);
        rt
    }

    fn press(rt: &mut Runtime<App>, key: Key) -> usize {
        rt.key(KeyEvent::from(key));
        frames(rt);
        rt.state.palette.pick
    }

    /// ↓ or ↑ as a held key sends it again.
    fn hold(rt: &mut Runtime<App>, code: PhysicalKeyCode, key: Key) -> usize {
        let mods = Mods::default();
        let input = PhysicalInput::Key { key: code, mods, pressed: true, repeat: true, text: None, consumed_mods: mods };
        rt.physical_key_input(input, KeyEvent { key, mods }, None);
        frames(rt);
        rt.state.palette.pick
    }

    fn field_has_the_caret(rt: &Runtime<App>) -> bool {
        rt.find_by_role("textbox", "Search commands and merge requests").is_ok_and(|field| field.focused)
    }

    /// Whether the row keyed `key` is built and wholly inside what the list scrolls in.
    fn in_view(rt: &Runtime<App>, key: &str) -> bool {
        let all = rt.elements();
        let view = all.iter().find(|e| e.key.as_deref() == Some(SCROLL)).expect("the list's viewport").rect;
        all.iter()
            .find(|e| e.key.as_deref() == Some(key))
            .is_some_and(|row| row.rect[1] >= view[1] - 0.5 && row.rect[1] + row.rect[3] <= view[1] + view[3] + 0.5)
    }

    #[test]
    fn arrows_go_round_the_ends_and_a_held_key_stops_at_them() {
        let _serial = crate::test_support::serial();
        let mut rt = opened();
        let last = entries(&rt.state).len() - 1;
        assert!(last > 12, "more commands than the list shows at once");
        assert_eq!(press(&mut rt, Key::Down), 1);
        assert_eq!(press(&mut rt, Key::Up), 0);
        assert_eq!(press(&mut rt, Key::Up), last, "↑ from the first row is the last");
        assert_eq!(hold(&mut rt, PhysicalKeyCode::ArrowDown, Key::Down), last, "a held ↓ stops at the end it ran into");
        assert_eq!(press(&mut rt, Key::Down), 0, "and a press goes round");
        assert_eq!(hold(&mut rt, PhysicalKeyCode::ArrowUp, Key::Up), 0);
        assert_eq!(hold(&mut rt, PhysicalKeyCode::ArrowDown, Key::Down), 1, "a held key still steps");
        // ⌃N and ⌃P are ↓ and ↑.
        let ctrl = Mods { ctrl: true, ..Default::default() };
        rt.key(KeyEvent { key: Key::Command('n'), mods: ctrl });
        frames(&mut rt);
        assert_eq!(rt.state.palette.pick, 2);
        rt.key(KeyEvent { key: Key::Command('p'), mods: ctrl });
        frames(&mut rt);
        assert_eq!(rt.state.palette.pick, 1);
        assert!(field_has_the_caret(&rt), "the caret never left the field");
        assert_eq!(rt.state.palette.query.text, "", "and none of those keys typed anything");
    }

    #[test]
    fn home_end_and_page_keys_move_through_the_list_until_something_is_typed() {
        let _serial = crate::test_support::serial();
        let mut rt = opened();
        let last = entries(&rt.state).len() - 1;
        let page = listnav::page(LIST_HEIGHT, ROW);
        assert_eq!(press(&mut rt, Key::End), last);
        assert_eq!(press(&mut rt, Key::PageDown), last, "a page never goes round");
        assert_eq!(press(&mut rt, Key::Home), 0);
        assert_eq!(press(&mut rt, Key::PageUp), 0);
        assert_eq!(press(&mut rt, Key::PageDown), page);
        assert_eq!(press(&mut rt, Key::PageDown), 2 * page);
        assert_eq!(press(&mut rt, Key::PageUp), page);

        // With text in the field, Home and End are the caret's; the rest still move the row.
        rt.key(KeyEvent::from(Key::Text("e".into())));
        frames(&mut rt);
        assert_eq!(rt.state.palette.pick, 0, "typing starts again from the best match");
        let count = entries(&rt.state).len();
        assert!(count > 2, "several rows fit e");
        assert_eq!(press(&mut rt, Key::Down), 1);
        assert_eq!(press(&mut rt, Key::End), 1);
        assert_eq!(press(&mut rt, Key::Home), 1);
        assert_eq!(press(&mut rt, Key::PageDown), (1 + page).min(count - 1));
        assert!(field_has_the_caret(&rt));
    }

    #[test]
    fn the_row_the_keyboard_reaches_is_brought_into_view() {
        let _serial = crate::test_support::serial();
        let mut rt = opened();
        let list = entries(&rt.state);
        let (first, last) = (list[0].key(), list[list.len() - 1].key());
        assert!(in_view(&rt, &first) && !in_view(&rt, &last), "the list opens at its top, the last row out of sight");
        press(&mut rt, Key::End);
        assert!(in_view(&rt, &last) && !in_view(&rt, &first));
        assert!(field_has_the_caret(&rt));
        press(&mut rt, Key::Down);
        assert!(in_view(&rt, &first), "round to the first row, and the list is at its top again");
        let scrolled = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(first.as_str())).map(|e| e.scrolled[1]);
        assert_eq!(scrolled, Some(0.0));

        // Typing narrows the list from wherever it was scrolled to: it shows from its top.
        press(&mut rt, Key::End);
        rt.key(KeyEvent::from(Key::Text("e".into())));
        frames(&mut rt);
        let list = entries(&rt.state);
        assert!(in_view(&rt, &list[0].key()));
        // The requests that fit follow the commands: ↑ from the top reaches the last of them.
        assert!(matches!(list.last(), Some(Entry::Request { .. })));
        let last = list[list.len() - 1].key();
        assert!(!in_view(&rt, &last));
        press(&mut rt, Key::Up);
        assert!(in_view(&rt, &last));
        let said = rt.a11y_json();
        assert!(said.contains(&format!("\"se\":true,\"n\":[{0},{0}]", list.len())), "the last of the options, captions not counted, and the one selected");
        // A request found by its title is a row to go to, under its caption.
        rt.update(|s, _| s.palette.query = TextEdit::new("ex"));
        frames(&mut rt);
        let rows = rt.elements();
        assert!(rows.iter().any(|e| e.key.as_deref() == Some("caption-go-to")), "requests sit under Go to");
        assert!(rows.iter().any(|e| e.key.as_deref() == Some("caption-commands")));
    }

    /// The header's Search field is the way in for the pointer: a press opens the palette with
    /// the caret in its field, at every width, and the queue's own filter keeps ⌘K.
    #[test]
    fn the_headers_search_field_opens_the_palette() {
        let _serial = crate::test_support::serial();
        for width in [1240.0, 760.0] {
            crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
            crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
            let mut rt = crate::window_app().headless_runtime((width, 820.0), rune::Env::new(true, 1.0));
            rt.update(|s, _| crate::fixture(s));
            frames(&mut rt);
            let button = rt.find_by_role("button", "Search").expect("the header's Search");
            assert_eq!(button.key.as_deref(), Some("search"), "{width}");
            let at = rt.find("search").expect("it's drawn");
            rt.pointer_down(at.0, at.1);
            rt.pointer_up(at.0, at.1);
            frames(&mut rt);
            assert!(rt.state.palette.open && field_has_the_caret(&rt), "{width}: a press opens the palette, ready to type in");
            // What's typed there finds a request and a command alike.
            rt.key(KeyEvent::from(Key::Text("214".into())));
            frames(&mut rt);
            assert!(entries(&rt.state).iter().any(|e| matches!(e, Entry::Request { reference, .. } if reference.contains("214"))), "{width}");
            rt.key(KeyEvent::from(Key::Escape));
            frames(&mut rt);
            assert!(!rt.state.palette.open, "{width}");
            // The queue's filter is still its own keys' business, not this button's.
            rt.update(|s, tx| actions::dispatch(s, tx, "filter", actions::focus_filter));
            frames(&mut rt);
            assert!(!rt.state.palette.open, "{width}: ⌘K doesn't open the palette");
            assert!(rt.find_by_role("textbox", "Filter merge requests").is_ok_and(|field| field.focused), "{width}: it puts the caret in the queue's filter");
        }
    }

    #[test]
    fn a_pressed_row_runs_what_it_names_and_return_runs_the_keyboards() {
        let _serial = crate::test_support::serial();
        let mut rt = opened();
        rt.update(|s, _| s.palette.query = TextEdit::new("214"));
        frames(&mut rt);
        let item = rt.state.store.visible_items().into_iter().find(|m| m.iid == "214").expect("a fixture request");
        rt.update(|s, _| s.store.select(None));
        frames(&mut rt);
        let at = rt.find(&format!("go-{}", item.id)).expect("the request's row");
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        frames(&mut rt);
        assert!(!rt.state.palette.open, "a press runs the row and closes the palette");
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(item.id.as_str()));

        rt.update(|s, _| s.store.select(None));
        rt.update(toggle);
        frames(&mut rt);
        rt.key(KeyEvent::from(Key::Text("214".into())));
        frames(&mut rt);
        rt.key(KeyEvent::from(Key::Enter));
        frames(&mut rt);
        assert!(!rt.state.palette.open);
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(item.id.as_str()));
    }

    /// The fictional queue with GitHub's side filled out, the palette open on `query`.
    fn both(query: &str) -> App {
        let mut s = app(query);
        crate::fixtures::github_extras(&mut s.store.accounts);
        s
    }

    fn requests_found(s: &App) -> Vec<(String, Forge, QueueMode)> {
        entries(s)
            .into_iter()
            .filter_map(|e| match e {
                Entry::Request { reference, forge, mode, .. } => Some((reference, forge, mode)),
                Entry::Command(_) => None,
            })
            .collect()
    }

    #[test]
    fn go_to_finds_requests_of_every_account_in_every_list() {
        let _serial = crate::test_support::serial();
        let s = both("export");
        let found = requests_found(&s);
        let has = |reference: &str, forge: Forge, mode: QueueMode| found.iter().any(|f| f.0 == reference && f.1 == forge && f.2 == mode);
        assert!(has("!214", Forge::Gitlab, QueueMode::ToReview), "{found:?}");
        assert!(has("!61", Forge::Gitlab, QueueMode::Mine), "one of mine, in a list that isn't on show");
        assert!(has("#39", Forge::Github, QueueMode::Done), "the other account's, and one that has ended");
        assert!(s.store.visible_items().iter().all(|m| m.kind() == Forge::Gitlab), "the list on show is GitLab's alone");
        let Some(Entry::Request { mark, .. }) = entries(&s).into_iter().find(|e| matches!(e, Entry::Request { .. })) else { panic!("rows") };
        assert!(mark, "with two accounts each row carries its forge's mark");
    }

    #[test]
    fn go_to_ranks_by_fit_then_list_and_stops_at_twenty() {
        let _serial = crate::test_support::serial();
        let s = both("42");
        let found = requests_found(&s);
        assert_eq!(found.first().map(|f| f.0.as_str()), Some("#42"), "an exact number is first: {found:?}");
        // A title that begins with the word beats one that only holds it.
        let by_title = |q: &str| {
            let s = both(q);
            let order = found_titles(&s);
            (order.first().cloned(), order)
        };
        let (first, order) = by_title("retry");
        assert_eq!(first.as_deref(), Some("Retry flaky registry pulls with a backoff"), "{order:?}");
        assert!(order.iter().any(|t| t.contains("webhook")), "GitLab's too: {order:?}");

        let mut s = both("a");
        let template = s.store.accounts[&Forge::Gitlab].open[0].clone();
        for n in 0..30 {
            let mut m = template.clone();
            m.id = format!("many-{n}");
            m.iid = format!("{}", 9000 + n);
            m.title = format!("Another change {n}");
            s.store.accounts.get_mut(&Forge::Gitlab).unwrap().open.push(m);
        }
        assert_eq!(found_titles(&s).len(), MOST_REQUESTS);
        assert_eq!(requests_found(&s).len(), MOST_REQUESTS);
    }

    fn found_titles(s: &App) -> Vec<String> {
        entries(s)
            .into_iter()
            .filter_map(|e| match e {
                Entry::Request { title, .. } => Some(title),
                Entry::Command(_) => None,
            })
            .collect()
    }

    #[test]
    fn a_found_request_opens_in_its_list_and_its_account() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| {
            crate::fixture(s);
            crate::fixtures::github_extras(&mut s.store.accounts);
            s.filter = TextEdit::new("zzz");
            s.store.filter = "zzz".into();
        });
        frames(&mut rt);
        let done = rt.state.store.item_by_iid(Forge::Github, "39").unwrap();
        let mine = rt.state.store.item_by_iid(Forge::Gitlab, "61").unwrap();
        let go = |rt: &mut Runtime<App>, query: &str| {
            rt.update(toggle);
            frames(rt);
            rt.key(KeyEvent::from(Key::Text(query.into())));
            frames(rt);
            rt.key(KeyEvent::from(Key::Enter));
            frames(rt);
        };
        go(&mut rt, "Export the config");
        let store = &rt.state.store;
        assert_eq!(store.selected_id.as_deref(), Some(done.id.as_str()));
        assert_eq!((store.mode, store.forge), (QueueMode::Done, Forge::Github), "its list, on its account");
        assert!(store.filter.is_empty() && rt.state.filter.text.is_empty(), "a filter that hid it gave way");
        go(&mut rt, "Exports rework 1");
        let store = &rt.state.store;
        assert_eq!(store.selected_id.as_deref(), Some(mine.id.as_str()));
        assert_eq!((store.mode, store.forge), (QueueMode::Mine, Forge::Gitlab));

        // With every account in the list, the account stays where it was.
        rt.update(|s, _| s.store.set_all_accounts(true));
        frames(&mut rt);
        go(&mut rt, "Export the config");
        let store = &rt.state.store;
        assert_eq!(store.selected_id.as_deref(), Some(done.id.as_str()));
        assert_eq!((store.mode, store.forge), (QueueMode::Done, Forge::Gitlab), "only the list changed");
        assert!(store.combined());
    }

    #[test]
    fn requests_in_the_list_follow_the_commands() {
        let _serial = crate::test_support::serial();
        let s = app("214");
        let item = s.store.visible_items().into_iter().find(|m| m.iid == "214").expect("a fixture request");
        assert_eq!(titles(&s), [item.reference()]);
        assert!(matches!(entries(&app("")).last(), Some(Entry::Command(_))), "nothing typed lists commands only");
    }
}
