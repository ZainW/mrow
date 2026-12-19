//! The Changes tab's quick filter. Chips beside the Files and Commits switch, or in a row under
//! it where the toolbar has no room, hide tests,
//! stories and generated files, in the file list and in the diffs under it, until a chip is
//! pressed again or Show All is.
//!
//! It only leaves files out. Every row still speaks of a file by its place among all the
//! request's files, so viewed marks, threads and the keys agree with the tab as it is with no
//! chip pressed. The viewed count and its bar stay the whole request's: hiding a file never
//! makes the diff look read.
//!
//! In Commits mode the filter has no say: a commit's files are shown whole, and the chips
//! aren't drawn there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rune::{El, LiveRegion, Tx, col, el, icon, row, text};

use super::{Page, commits, list_edge};
use crate::app::App;
use crate::data::exports;
use crate::data::file_category::{self, Category, EXPORTED_CHANGES, Filtered, Hide};
use crate::data::models::{Discussion, FileDiff, MergeRequest};
use crate::data::prefs;
use crate::ui::components::{action_button, rule};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, ui};

thread_local! {
    /// What was read from the last diff asked about, kept while the store hands out the same
    /// diff: working it out reads every path, and the keys and the overview ask on every press
    /// and every frame.
    static READ: RefCell<Option<Read>> = const { RefCell::new(None) };
    /// The files of a request's diff that a jump revealed, as indices, kept while the diff and the
    /// reveals stay as they were.
    static REVEALED: RefCell<Option<Resolved>> = const { RefCell::new(None) };
}

struct Read {
    files: Rc<Vec<FileDiff>>,
    categories: Rc<Vec<Option<Category>>>,
    /// Each path to the first file it names, old or new; made when threads are counted.
    paths: Option<Rc<HashMap<String, usize>>>,
}

struct Resolved {
    item: String,
    files: Rc<Vec<FileDiff>>,
    version: u64,
    indices: Vec<usize>,
}

/// What the quick filter hides on the tab as it's drawn now: none in Commits mode, where a
/// commit's files are shown whole.
pub(super) fn hide() -> Option<Hide> {
    if commits::on() {
        return None;
    }
    Some(prefs::read(|p| p.quick_hide()))
}

/// What's cached of `files`, which is read afresh when the store hands out another diff.
fn read<T>(files: &Rc<Vec<FileDiff>>, from: impl FnOnce(&mut Read) -> T) -> T {
    READ.with(|cache| {
        let mut cache = cache.borrow_mut();
        if !cache.as_ref().is_some_and(|r| Rc::ptr_eq(&r.files, files)) {
            *cache = Some(Read { files: files.clone(), categories: Rc::new(file_category::categories(files)), paths: None });
        }
        from(cache.as_mut().expect("just made"))
    })
}

/// Each file's category, worked out once for a diff.
pub(super) fn categories(files: &Rc<Vec<FileDiff>>) -> Rc<Vec<Option<Category>>> {
    read(files, |r| r.categories.clone())
}

pub(super) fn filtered(files: &Rc<Vec<FileDiff>>, hide: Hide, revealed: &[usize]) -> Filtered {
    Filtered::new(&categories(files), &exports::by_file(files), hide, revealed)
}

/// How many open threads were left on the files `filter` hides, on a line the diff shows or not,
/// outdated or not. Looked up through a path map made once per diff, and not at all when no file
/// is hidden, so nothing is counted while every file shows.
pub(super) fn threads_on_hidden(files: &Rc<Vec<FileDiff>>, threads: &[Discussion], filter: &Filtered) -> usize {
    if filter.hidden_count() == 0 || threads.is_empty() {
        return 0;
    }
    let paths = read(files, |r| {
        r.paths
            .get_or_insert_with(|| {
                let mut paths = HashMap::new();
                for (f, file) in files.iter().enumerate() {
                    for path in [&file.new_path, &file.old_path].into_iter().filter(|p| !p.is_empty()) {
                        paths.entry(path.clone()).or_insert(f);
                    }
                }
                Rc::new(paths)
            })
            .clone()
    });
    threads
        .iter()
        .filter(|thread| {
            if !super::is_open(thread) {
                return false;
            }
            let position = thread.notes.iter().find(|n| !n.system).and_then(|n| n.position.as_ref());
            let named = position.into_iter().flat_map(|p| [&p.new_path, &p.old_path]).flatten();
            named.filter_map(|path| paths.get(path)).next().is_some_and(|&f| filter.is_hidden(f))
        })
        .count()
}

/// The files a jump asked for though the filter hides them, by their index in `files`: they
/// show until a chip changes.
pub(super) fn revealed(s: &App, item: &MergeRequest, files: &Rc<Vec<FileDiff>>) -> Vec<usize> {
    let Some(ids) = s.revealed.of(&item.id) else { return Vec::new() };
    let version = s.revealed.version();
    let cached = REVEALED.with(|cache| {
        let cache = cache.borrow();
        cache.as_ref().filter(|r| r.version == version && r.item == item.id && Rc::ptr_eq(&r.files, files)).map(|r| r.indices.clone())
    });
    if let Some(indices) = cached {
        return indices;
    }
    let indices: Vec<usize> = (0..files.len()).filter(|&f| ids.contains(&files[f].id())).collect();
    REVEALED.with(|cache| *cache.borrow_mut() = Some(Resolved { item: item.id.clone(), files: files.clone(), version, indices: indices.clone() }));
    indices
}

/// What the filter leaves of `files` as the tab draws them now, for the keys to walk. It carries
/// no chips' counts: that is for `page_rows`.
pub(super) fn current(s: &App, item: &MergeRequest, files: &Rc<Vec<FileDiff>>) -> Filtered {
    match hide() {
        Some(hide) if hide != Hide::default() => filtered(files, hide, &revealed(s, item, files)),
        _ => Filtered::off(files.len()),
    }
}

/// The files the filter leaves, by index, when it hides any; None with nothing hidden, which is
/// the tab with every file showing and costs it no pass over the files.
pub(super) fn shown(s: &App, item: &MergeRequest, files: &Rc<Vec<FileDiff>>) -> Option<Vec<usize>> {
    let hide = hide().filter(|&hide| hide != Hide::default())?;
    let filter = filtered(files, hide, &revealed(s, item, files));
    (filter.hidden_count() > 0).then(|| filter.shown())
}

/// A jump to file `f` brings it back if the filter hides it, so the row it lands on is there.
/// Commits mode has no filter, so there is nothing to bring back.
pub(super) fn reveal(s: &mut App, item_id: &str, files: &Rc<Vec<FileDiff>>, f: usize) {
    let Some(hide) = hide() else { return };
    let Some(file) = files.get(f) else { return };
    let exported = hide.only_exports && !exports::by_file(files)[f].is_empty();
    if hide.excludes(categories(files)[f], exported) {
        s.revealed.insert(item_id, file.id());
    }
}

/// A chip or Show All changed what's hidden: at once, and said aloud.
fn change(s: &mut App, tx: &mut Tx, f: impl FnOnce(Hide) -> Hide) {
    tx.instant();
    prefs::update(|p| p.quick_filter_hidden = f(Hide::from_keys(&p.quick_filter_hidden)).keys());
    s.revealed.clear();
    let Some(item) = s.store.selected().cloned() else { return };
    // A file an earlier jump went to may be hidden now: the keys start from what's on screen.
    if let Some(spy) = s.spies.get_mut(&item.id) {
        spy.file = None;
        spy.aimed = None;
        spy.hunks.clear();
    }
    let files = s.store.review_files(&item.id).and_then(crate::data::store::Loadable::value).cloned().unwrap_or_default();
    let n = current(s, &item, &files).hidden_count();
    tx.announce(if n == 0 { "Showing every file".to_string() } else { format!("{} hidden", files_word(n)) }, LiveRegion::Polite);
}

pub(super) fn show_all(s: &mut App, tx: &mut Tx) {
    change(s, tx, |_| Hide::default());
}

/// "1 open thread", "3 open threads".
fn open_threads(n: usize) -> String {
    if n == 1 { "1 open thread".into() } else { format!("{n} open threads") }
}

fn files_word(n: usize) -> String {
    if n == 1 { "1 file".into() } else { format!("{n} files") }
}

/// What a chip's tip says it takes in.
fn describes(c: Category) -> &'static str {
    match c {
        Category::Tests => "Test files, snapshots and fixtures",
        Category::Stories => "Storybook stories",
        Category::Generated => "Lockfiles, generated code, and files the forge marks as generated",
    }
}

/// Whether the file list's head has the row of chips.
pub(super) fn shows_bar(page: &Page) -> bool {
    page.filter.offers() && hide().is_some()
}

/// How wide `chips` is on one line, measured from its words: what the list's toolbar needs free
/// to take it.
pub(super) fn chips_width(page: &Page) -> f32 {
    let filter = &page.filter;
    let measure = |words: &str, font: rune::TextStyle| rune::text::measure(words, &[], font, None).0;
    let chip = |title: &str, n: usize| CHIP_INSIDE + measure(title, ui(12.0, MEDIUM)) + measure(&n.to_string(), ui(12.0, 400.0).features("'tnum' 1"));
    let mut parts: Vec<f32> = Vec::new();
    if Category::ALL.into_iter().any(|c| filter.count(c) > 0) {
        parts.push(measure("Hide", ui(12.0, 400.0)));
    }
    parts.extend(Category::ALL.into_iter().filter(|&c| filter.count(c) > 0).map(|c| chip(c.name(), filter.count(c))));
    if filter.offers_exports() {
        parts.push(measure("Only", ui(12.0, 400.0)) + CHIP_GAP + chip(EXPORTS_TITLE, filter.exported));
    }
    parts.iter().sum::<f32>() + CHIP_GAP * parts.len().saturating_sub(1) as f32
}

/// Between two chips, and a chip's own box around its two texts: its padding, its mark and the
/// gaps either side of its title.
const CHIP_GAP: f32 = 6.0;
const CHIP_INSIDE: f32 = 7.0 + 16.0 + 6.0 + 6.0 + 9.0;
const EXPORTS_TITLE: &str = "Exported changes";

/// The row under the file list's toolbar: the chips, where the toolbar has no room for them.
/// None when the diff has nothing the filter could hide.
pub(super) fn bar(p: &Pal, page: &Page) -> Option<El> {
    let chips_row = row().w_full().flex_wrap().min_h(38.0).px(12.0).py(6.0).gaps(6.0, 12.0).center_y().child(chips(p, page)?);
    Some(col().w_full().child(el().w_full().px(12.0).pt(4.0).child(rule(p))).child(chips_row))
}

/// The chips: one for each kind of file the diff has that the filter can hide, and Only for
/// exported changes. None when the diff has nothing the filter could hide.
pub(super) fn chips(p: &Pal, page: &Page) -> Option<El> {
    let filter = &page.filter;
    if !shows_bar(page) {
        return None;
    }
    let hide = hide()?;
    let mut chips = row()
        .key("quick-filter-chips")
        .role("group")
        .label("Filter files")
        .focus_group()
        .tab_always(true)
        .flex_wrap()
        .shrink()
        .min_w(0.0)
        .gaps(CHIP_GAP, CHIP_GAP)
        .center_y();
    if Category::ALL.into_iter().any(|c| filter.count(c) > 0) {
        chips = chips.child(text("Hide").font(ui(12.0, 400.0)).color(p.tertiary).single_line().a11y_hidden());
    }
    for c in Category::ALL.into_iter().filter(|&c| filter.count(c) > 0) {
        chips = chips.child(chip(p, &page.look.k, Choice::Hide(c), filter.count(c), hide.hides(c)));
    }
    if filter.offers_exports() {
        chips =
            chips.child(row().center_y().gap(CHIP_GAP).child(text("Only").font(ui(12.0, 400.0)).color(p.tertiary).single_line().a11y_hidden()).child(chip(
                p,
                &page.look.k,
                Choice::Exports,
                filter.exported,
                hide.only_exports,
            )));
    }
    Some(chips)
}

/// The line under the review's tabs while the filter hides files: what's hidden, the open
/// threads on those files, and Show All at its end. It stays above the page while the Changes
/// tab scrolls under it, and None when every file shows.
pub(super) fn status(p: &Pal, page: &Page) -> Option<El> {
    if page.filter.hidden_count() == 0 {
        return None;
    }
    Some(super::moved::strip(p, "quick-filter-status", super::moved::strip_words(p, summary(page)), show_all_button(p, "quick-filter-show-all")))
}

/// "14 hidden · 1 changed again · 3 open threads": what the filter is hiding, which of those
/// files want another look since my review, and the open threads on them. Each goes unsaid when
/// there are none.
fn summary(page: &Page) -> String {
    let hidden = Some(format!("{} hidden", page.filter.hidden_count()));
    let threads = Some(page.placed.on_hidden()).filter(|n| *n > 0).map(open_threads);
    [hidden, super::since::hidden(page), threads].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// "3 open threads in them": the open comments on the hidden files.
fn threads_in(p: &Pal, page: &Page) -> Option<El> {
    let said = match page.placed.on_hidden() {
        0 => return None,
        n => format!("{} in them", open_threads(n)),
    };
    Some(
        row()
            .gap(4.0)
            .center_y()
            .shrink()
            .min_w(0.0)
            .child(icon(&I::BUBBLE_LINE_12, 12.0).color(p.accent))
            .child(text(said).font(ui(12.0, MEDIUM)).color(p.text).single_line().truncate().shrink().min_w(0.0)),
    )
}

pub(super) fn show_all_button(p: &Pal, key: &'static str) -> El {
    super::moved::strip_button(p, key, None, "Show All", "Show all files").on_press(show_all)
}

enum Choice {
    Hide(Category),
    Exports,
}

fn chip(p: &Pal, k: &rune_kit::Kit, choice: Choice, n: usize, on: bool) -> El {
    let (key, title, label, tip) = match choice {
        Choice::Hide(c) => (c.key(), c.name(), format!("Hide {}", c.name().to_lowercase()), describes(c)),
        Choice::Exports => (
            EXPORTED_CHANGES,
            EXPORTS_TITLE,
            "Show only files with exported changes".into(),
            "Show only files with changed Rust, JavaScript or TypeScript export declarations",
        ),
    };
    // The box Settings' checkboxes are: 16 points, the accent filled under its check when on, an
    // empty box edged in the secondary ink when off.
    let mark = el().size(16.0, 16.0).radius(k.radius.sm).center().a11y_hidden();
    let mark = if on {
        mark.fill(p.accent).border(1.0, p.accent).child(icon(k.glyph.check, 10.0).color(crate::ui::settings::on_accent(p)))
    } else {
        mark.border(1.0, p.secondary)
    };
    let chip = row()
        .key(format!("quick-filter-{key}"))
        .role("button")
        .label(format!("{label}, {}", files_word(n)))
        .checked(on)
        .help(tip)
        .focusable(true)
        .press_on_return()
        .h(26.0)
        .pl(7.0)
        .pr(9.0)
        .gap(6.0)
        .center_y()
        .radius(7.0)
        .hover(p.hover)
        .press(p.selected)
        .child(mark)
        .child(text(title).font(ui(12.0, MEDIUM)).color(if on { p.text } else { p.secondary }).single_line())
        .child(text(n.to_string()).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.tertiary).single_line())
        .on_press(move |s: &mut App, tx: &mut Tx| {
            change(s, tx, |mut hide| match choice {
                Choice::Hide(c) => hide.toggled(c),
                Choice::Exports => {
                    hide.only_exports = !hide.only_exports;
                    hide
                }
            });
        });
    if on { chip.fill(p.paper).border(1.0, p.strong_line) } else { chip }
}

/// In place of the file list when the filter leaves no file.
pub(super) fn all_hidden(p: &Pal, page: &Page) -> El {
    let filter = &page.filter;
    let kinds: Vec<String> = Category::ALL.into_iter().filter(|&c| filter.count(c) > 0).map(|c| c.counted(filter.count(c))).collect();
    let title = if filter.files() == 1 { "The one file is hidden".to_string() } else { format!("All {} files are hidden", filter.files()) };
    let mut body = col()
        .w_full()
        .py(28.0)
        .gap(6.0)
        .items_center()
        .child(text(title).font(ui(13.0, MEDIUM).features("'tnum' 1")).color(p.text).single_line())
        .children((!kinds.is_empty()).then(|| text(kinds.join(" · ")).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line()));
    if let Some(threads) = threads_in(p, page) {
        body = body.child(threads);
    }
    let button = action_button(p, "quick-filter-show-all-empty", None, "Show All", false, true).tab_always(true).on_press(show_all);
    list_edge(p, false).child(body.child(el().pt(8.0).child(button)))
}
