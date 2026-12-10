//! The Changes tab's quick filter (experimental; Settings → Experimental). A row of chips under
//! the Files and Commits switch hides tests, stories and generated files, in the file list and
//! in the diffs under it, until a chip is pressed again or Show all is.
//!
//! It only leaves files out. Every row still speaks of a file by its place among all the
//! request's files, so viewed marks, threads and the keys agree with the tab as it is without
//! the filter, which is what's drawn with the experiment off. The viewed count and its bar stay
//! the whole request's: hiding a file never makes the diff look read.
//!
//! In Commits mode the filter has no say: a commit's files are shown whole, and the chips
//! aren't drawn there.

use std::cell::RefCell;
use std::rc::Rc;

use rune::{El, LiveRegion, Tx, col, el, icon, row, text};

use super::{Page, commits, list_edge};
use crate::app::App;
use crate::data::file_category::{self, Category, Filtered, Hide};
use crate::data::models::{FileDiff, MergeRequest};
use crate::data::prefs;
use crate::ui::components::{action_button, rule};
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, ui};

thread_local! {
    /// The categories of the last diff asked about, kept while the store hands out the same
    /// diff: working them out reads every path, and the keys and the overview ask on every press
    /// and every frame.
    static CATEGORIES: RefCell<Option<(Rc<Vec<FileDiff>>, Rc<Vec<Option<Category>>>)>> = const { RefCell::new(None) };
    /// The files of a request's diff that a jump revealed, as indices, kept while the diff and the
    /// reveals stay as they were.
    static REVEALED: RefCell<Option<Resolved>> = const { RefCell::new(None) };
}

struct Resolved {
    item: String,
    files: Rc<Vec<FileDiff>>,
    version: u64,
    indices: Vec<usize>,
}

/// What the experiment hides on the tab as it's drawn now: none while it's off, and none in
/// Commits mode, where a commit's files are shown whole.
pub(super) fn hide() -> Option<Hide> {
    if commits::on() {
        return None;
    }
    prefs::read(|p| p.experimental_quick_filter.then(|| p.quick_hide()))
}

/// Each file's category, worked out once for a diff.
pub(super) fn categories(files: &Rc<Vec<FileDiff>>) -> Rc<Vec<Option<Category>>> {
    CATEGORIES.with(|cache| {
        let mut cache = cache.borrow_mut();
        match cache.as_ref() {
            Some((was, categories)) if Rc::ptr_eq(was, files) => categories.clone(),
            _ => {
                let categories = Rc::new(file_category::categories(files));
                *cache = Some((files.clone(), categories.clone()));
                categories
            }
        }
    })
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
        Some(hide) if hide != Hide::default() => Filtered::new(&categories(files), hide, &revealed(s, item, files)),
        _ => Filtered::off(files.len()),
    }
}

/// A jump to file `f` brings it back if the filter hides it, so the row it lands on is there.
/// Commits mode has no filter, so there is nothing to bring back.
pub(super) fn reveal(s: &mut App, item_id: &str, files: &Rc<Vec<FileDiff>>, f: usize) {
    let Some(hide) = hide() else { return };
    let Some(file) = files.get(f) else { return };
    if categories(files)[f].is_some_and(|c| hide.hides(c)) {
        s.revealed.insert(item_id, file.id());
    }
}

/// A chip or Show all changed what's hidden: at once, and said aloud.
fn change(s: &mut App, tx: &mut Tx, f: impl FnOnce(Hide) -> Hide) {
    tx.instant();
    prefs::update(|p| p.quick_filter_hidden = f(Hide::from_keys(&p.quick_filter_hidden)).keys());
    s.revealed.clear();
    let Some(item) = s.store.selected().cloned() else { return };
    // A file an earlier jump went to may be hidden now: the keys start from what's on screen.
    if let Some(spy) = s.spies.get_mut(&item.id) {
        spy.file = None;
        spy.aimed = None;
    }
    let files = s.store.diffs.get(&item.id).and_then(crate::data::store::Loadable::value).cloned().unwrap_or_default();
    let n = current(s, &item, &files).hidden_count();
    tx.announce(if n == 0 { "Showing every file".to_string() } else { format!("{} hidden", files_word(n)) }, LiveRegion::Polite);
}

fn show_all(s: &mut App, tx: &mut Tx) {
    change(s, tx, |_| Hide::default());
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

/// The row under the file list's toolbar: the chips, and what they're hiding. None when the
/// diff has nothing the filter could hide, or the experiment is off.
pub(super) fn bar(p: &Pal, page: &Page) -> Option<El> {
    let filter = &page.filter;
    if !filter.offers() {
        return None;
    }
    let hide = hide()?;
    let mut chips = row()
        .key("quick-filter-chips")
        .role("group")
        .label("Hide files")
        .focus_group()
        .tab_always(true)
        .flex_wrap()
        .shrink()
        .min_w(0.0)
        .gaps(6.0, 6.0)
        .center_y()
        .child(text("Hide").font(ui(12.0, 400.0)).color(p.tertiary).single_line().a11y_hidden());
    for c in Category::ALL.into_iter().filter(|&c| filter.count(c) > 0) {
        chips = chips.child(chip(p, c, filter.count(c), hide.hides(c)));
    }
    // Narrow, each part wraps on its own: the chips among themselves, and the summary above Show all.
    let mut r = row().w_full().flex_wrap().min_h(38.0).px(12.0).py(6.0).gaps(6.0, 12.0).center_y().child(chips);
    let hidden = filter.hidden_count();
    if hidden > 0 && hidden < filter.files() {
        r = r.child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .flex_wrap()
                .gaps(4.0, 8.0)
                .center_y()
                .justify_end()
                .child(summary(p, page))
                .child(show_all_button(p, "quick-filter-show-all")),
        );
    }
    Some(col().w_full().child(el().w_full().px(12.0).pt(4.0).child(rule(p))).child(r))
}

/// "14 files hidden", and what the reader would miss: the threads on those files.
fn summary(p: &Pal, page: &Page) -> El {
    let hidden = page.filter.hidden_count();
    let mut line = row()
        .flex_wrap()
        .gaps(2.0, 8.0)
        .center_y()
        .shrink()
        .min_w(0.0)
        .child(text(format!("{} hidden", files_word(hidden))).font(ui(12.0, MEDIUM).features("'tnum' 1")).color(p.secondary).single_line());
    if let Some(threads) = threads_in(p, page, |f| page.filter.is_hidden(f)) {
        line = line.child(threads);
    }
    line
}

/// "3 threads in them": the comments on the files `among` takes.
fn threads_in(p: &Pal, page: &Page, among: impl Fn(usize) -> bool) -> Option<El> {
    let threads: usize = (0..page.files.len()).filter(|&f| among(f)).map(|f| page.placed.on_file(f)).sum();
    let said = match threads {
        0 => return None,
        1 => "1 thread in them".to_string(),
        n => format!("{n} threads in them"),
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

fn show_all_button(p: &Pal, key: &'static str) -> El {
    row()
        .key(key)
        .role("button")
        .label("Show all files")
        .focusable(true)
        .press_on_return()
        .tab_always(true)
        .h(24.0)
        .px(8.0)
        .center_y()
        .radius(6.0)
        .hover(p.hover)
        .press(p.selected)
        .child(text("Show all").font(ui(12.0, MEDIUM)).color(p.text).single_line())
        .on_press_tx(show_all)
}

/// A toggle button: pressed means the category is hidden. The box in it reads as a checkbox
/// under the word Hide, drawn the same size either way so nothing moves when it flips.
fn chip(p: &Pal, c: Category, n: usize, on: bool) -> El {
    let word = c.name().to_lowercase();
    let mark = el().size(13.0, 13.0).radius(3.5).center().a11y_hidden();
    let mark = if on { mark.fill(p.accent).child(icon(&I::CHECK, 9.0).color(p.paper)) } else { mark.border(1.0, p.strong_line).fill(p.paper) };
    let chip = row()
        .key(format!("quick-filter-{}", c.key()))
        .role("button")
        .label(format!("Hide {word}, {}", files_word(n)))
        .checked(on)
        .help(describes(c))
        .focusable(true)
        .press_on_return()
        .h(26.0)
        .pl(7.0)
        .pr(9.0)
        .gap(6.0)
        .center_y()
        .radius(7.0)
        .border(1.0, if on { p.strong_line } else { p.line })
        .hover(p.hover)
        .press(p.selected)
        .child(mark)
        .child(text(c.name()).font(ui(12.0, MEDIUM)).color(if on { p.text } else { p.secondary }).single_line())
        .child(text(n.to_string()).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.tertiary).single_line())
        .on_press_tx(move |s: &mut App, tx: &mut Tx| change(s, tx, |hide| hide.toggled(c)));
    if on { chip.fill(p.paper) } else { chip }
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
        .child(text(kinds.join(" · ")).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line());
    if let Some(threads) = threads_in(p, page, |_| true) {
        body = body.child(threads);
    }
    let button =
        action_button(p, "quick-filter-show-all-empty", None, "Show all", false, true).focusable(true).tab_always(true).press_on_return().on_press_tx(show_all);
    list_edge(p, false).child(body.child(el().pt(8.0).child(button)))
}
