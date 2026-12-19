//! The keyboard in the Changes tab's file list, and the experimental filter that narrows it
//! (Settings → Experimental → Filter changed files).
//!
//! The list is rows of the page's one virtual list, so nothing stands around it to hold the
//! keyboard the way rune-kit's `Tree` view holds its own. Focus roves instead: every row can take
//! it, one of them is the Tab stop (the row the keyboard was last on, or the first), and the keys
//! move it as a tree's do. What a key means is rune-kit's (`headless::tree::decode_tree_key`), and
//! so is how a row tells a screen reader what it is (`TreeItemAria`). Which rows there are is
//! still `data::file_tree`'s, and what's open stays where it was, in `App::folders`.
//!
//! The filter narrows the list only. The diffs under it stay whole, and so do the viewed count
//! and the keys through the files. Off, none of it is drawn or read.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rune::text::Span;
use rune::{El, Key, KeyEvent, LiveRegion, Mods, TextEdit, Tx, el, rich, row, text};
use rune_kit::headless::tree::{TreeItemAria, TreeNavAction, TreeNodeState, decode_tree_key};
use rune_kit::search::Fold;
use rune_kit::{Kit, TextInput};

use super::{Jump, Page, Row, Tab, commits, filter, folder_key, folder_open, go, guide, kept_page, list_edge, set_viewed};
use crate::app::App;
use crate::data::file_tree::{FileTree, Node};
use crate::data::models::{FileDiff, MergeRequest};
use crate::data::prefs;
use crate::data::store::{Loadable, Viewed};
use crate::ui::icons as I;
use crate::ui::theme::{Pal, ui};

/// The key of the filter's field, which the keys go to and come back from.
const FIELD: &str = "file-filter";

/// Where the keyboard is in each request's file list, and what each list is narrowed to.
#[derive(Default)]
pub struct State {
    /// For each request, the path of the row the keyboard was last on. A folder's ends in a slash.
    cursor: HashMap<String, String>,
    /// For each request, what the filter's field holds.
    find: HashMap<String, TextEdit>,
    /// For each request, the folders closed by hand while its list is narrowed. Other words open
    /// them again: a filter shows what it found.
    closed: HashMap<String, HashSet<String>>,
    /// A scene asked for the keyboard on the cursor's row, to draw it there.
    show: bool,
}

impl State {
    /// Puts the keyboard on the row at `path` of request `id`'s list once it's drawn, as the
    /// arrows would: for scenes, which have no keys to press.
    pub fn show(&mut self, id: &str, path: &str) {
        self.cursor.insert(id.to_string(), path.to_string());
        self.show = true;
    }

    /// Narrows request `id`'s list to `words`, as typing them in the field would.
    pub fn narrow(&mut self, id: &str, words: &str) {
        self.find.insert(id.to_string(), TextEdit::new(words.to_string()));
        self.closed.remove(id);
    }
}

/// What a narrowed list is made of, for the page's rows to be worked out again when it changes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Narrowing {
    words: String,
    closed: Vec<String>,
}

/// Whether the experiment is on where it has a say: Commits mode lists no files.
pub(super) fn on() -> bool {
    !commits::on() && prefs::read(|p| p.experimental_file_filter)
}

/// The words request `id`'s list is narrowed by, if any.
fn words<'a>(s: &'a App, id: &str) -> Option<&'a str> {
    let words = s.file_list.find.get(id)?.text.trim();
    (!words.is_empty() && on()).then_some(words)
}

pub(super) fn narrowing(s: &App, id: &str) -> Option<Narrowing> {
    let words = words(s, id)?.to_string();
    let mut closed: Vec<String> = s.file_list.closed.get(id).into_iter().flatten().cloned().collect();
    closed.sort();
    Some(Narrowing { words, closed })
}

/// Which of `files` have `words` somewhere in their path, whatever the case.
fn has_words(files: &[FileDiff], words: &str) -> Vec<bool> {
    let fold = Fold::default();
    files.iter().map(|file| !fold.find(file.path(), words).is_empty()).collect()
}

/// Which of `files` a narrowed list keeps.
pub(super) fn matching(files: &[FileDiff], find: &Narrowing) -> Vec<bool> {
    has_words(files, &find.words)
}

/// What a folder's row says of the folder: its files, and their lines.
pub(super) struct Listed {
    pub files: Vec<usize>,
    pub added: usize,
    pub removed: usize,
}

/// Folder `d` as its row counts it: every file in it, or in a narrowed list the files the words
/// keep, since a row over one listed file that said "2 files" would count what isn't shown.
pub(super) fn folder(page: &Page, d: usize) -> Listed {
    let folder = &page.tree.folders[d];
    match &page.kept {
        None => Listed { files: folder.files.clone(), added: folder.added, removed: folder.removed },
        Some(kept) => {
            let files: Vec<usize> = folder.files.iter().copied().filter(|&f| kept[f]).collect();
            let (added, removed) = files.iter().fold((0, 0), |(added, removed), &f| (added + page.files[f].added, removed + page.files[f].removed));
            Listed { files, added, removed }
        }
    }
}

/// How many of the listed files a narrowed list keeps ("14 of 40"), at the end of the field as
/// a find bar counts its matches. The viewed count beside the field stays of every file, so this
/// is the one number that follows the words. It sits inside the field because the head has no
/// room to spare: beside it, the first letter typed would wrap the head onto a second line.
fn found(p: &Pal, page: &Page) -> Option<El> {
    let kept = page.kept.as_ref()?;
    let listed = page.filter.shown();
    let found = listed.iter().filter(|&&f| kept[f]).count();
    let all = listed.len();
    let spoken = if found == 1 { format!("1 of {all} files matches") } else { format!("{found} of {all} files match") };
    Some(text(format!("{found} of {all}")).key("files-found").label(spoken).font(ui(11.5, 400.0).features("'tnum' 1")).color(p.tertiary).single_line())
}

/// The file list's rows between its head and its end: the walkthrough's `guided` order when it
/// has one, else the tree's rows as its folders are open; narrowed to what `find` matches, and
/// one row saying so when that's nothing.
pub(super) fn rows(s: &App, item: &MergeRequest, tree: &FileTree, guided: Option<&[usize]>, find: Option<&[bool]>) -> Vec<Row> {
    let kept = |f: usize| find.is_none_or(|keep| keep[f]);
    let rows: Vec<Row> = match guided {
        Some(order) => order.iter().copied().filter(|&f| kept(f)).map(Row::Entry).collect(),
        None => tree
            .rows_of(|d| folder_open(s, item, tree, d), kept)
            .into_iter()
            .map(|node| match node {
                Node::Folder(d) => Row::Folder(d),
                Node::File(f) => Row::Entry(f),
            })
            .collect(),
    };
    // With every file hidden by the quick filter, that says so in its own row.
    if rows.is_empty() && find.is_some() && !tree.roots.is_empty() { vec![Row::NoMatch] } else { rows }
}

/// Whether the folder at `path` shows open in a narrowed list: every folder that leads to a match
/// does until it's closed by hand. None when the list isn't narrowed, and `App::folders` decides.
pub(super) fn narrowed_open(s: &App, id: &str, path: &str) -> Option<bool> {
    words(s, id)?;
    Some(!s.file_list.closed.get(id).is_some_and(|closed| closed.contains(path)))
}

/// Opens or closes the folder at `path` of request `id`'s list, at once: by hand for good, or in
/// a narrowed list until the words change.
pub(super) fn set_open(s: &mut App, tx: &mut Tx, id: &str, path: &str, open: bool) {
    tx.instant();
    if words(s, id).is_some() {
        let closed = s.file_list.closed.entry(id.to_string()).or_default();
        if open {
            closed.remove(path);
        } else {
            closed.insert(path.to_string());
        }
    } else {
        s.folders.insert(folder_key(id, path), open);
    }
    // A row the keyboard was on inside a folder that closes is gone: the folder takes its place.
    if !open && s.file_list.cursor.get(id).is_some_and(|at| at.len() > path.len() && at.starts_with(path)) {
        s.file_list.cursor.insert(id.to_string(), path.to_string());
    }
}

/// A press on a row: the keyboard, when it next comes to the list, starts from there.
pub(super) fn pressed(s: &mut App, id: &str, path: &str) {
    s.file_list.cursor.insert(id.to_string(), path.to_string());
}

/// Where a row stands with the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Seat {
    /// The keyboard was last on this row.
    on: bool,
    /// Tab stops here: on that row, or on the list's first while there is none.
    stop: bool,
}

/// Where row `i` of `rows`, a row of the file list, stands with the keyboard.
pub(super) fn seat(s: &App, page: &Page, rows: &[Row], i: usize) -> Seat {
    fn path<'a>(page: &'a Page, row: &Row) -> Option<&'a str> {
        match row {
            Row::Folder(d) => Some(page.tree.folders[*d].path.as_str()),
            Row::Entry(f) => Some(page.files[*f].path()),
            _ => None,
        }
    }
    let cursor = s.file_list.cursor.get(&page.item.id).map(String::as_str);
    let on = cursor.is_some() && path(page, &rows[i]) == cursor;
    // The first row stands in while the keyboard hasn't been here, or was on a row that has gone
    // (its folder closed, the list narrowed): one look down the list, for that row alone.
    let first = i > 0 && rows[i - 1] == Row::ListHead;
    let stop = on || (first && !cursor.is_some_and(|at| rows[i..].iter().map_while(|row| path(page, row)).any(|p| p == at)));
    Seat { on, stop }
}

/// A row of the list as an item of a tree: `depth` folders in, a folder `expanded` or not. It can
/// take the keyboard, which shows on it as a ring and never from a click, and Tab reaches the one
/// its `seat` says.
pub(super) fn item(e: El, p: &Pal, seat: Seat, depth: usize, expanded: Option<bool>) -> El {
    TreeItemAria { label: None, level: depth as u32 + 1, expanded, selected: seat.on, pos_in_set: None }
        .apply(e)
        .focusable(true)
        .keyboard_focus_only()
        .tab_index(if seat.stop { 0 } else { -1 })
        .tab_always(seat.stop)
        .focus_ring(2.0, -3.0, p.accent)
        .focus_ring_radius(5.0)
        .on_key(on_key)
}

/// A row's name, `path` from `label_at` on, with what the filter found of its words marked.
pub(super) fn name(s: &App, p: &Pal, id: &str, path: &str, label_at: usize) -> El {
    let label = path[label_at..].to_string();
    let spans: Vec<Span> = words(s, id)
        .into_iter()
        .flat_map(|words| Fold::default().find(path, words))
        // A match can start in the folders above the row: the row marks the part it shows.
        .filter(|found| found.end > label_at)
        .map(|found| Span {
            color: Some(p.text),
            weight: Some(650.0),
            bg: Some(p.accent.alpha(0.22)),
            bg_pad: 1.0,
            ..Span::new(found.start.max(label_at) - label_at, found.end - label_at)
        })
        .collect();
    if spans.is_empty() { text(label) } else { rich(label, spans) }
}

/// The rows of the list as the page last drew them, for the keys to walk.
struct Listing {
    nodes: Vec<Node>,
    tree: Rc<FileTree>,
    files: Rc<Vec<FileDiff>>,
}

impl Listing {
    /// Request `id`'s list, read from the rows the page keeps; none in Commits mode, before the
    /// changes arrive, or with no file to list.
    fn now(id: &str) -> Option<Listing> {
        kept_page(id, |inputs, page| {
            let files = inputs.diffs.as_ref().and_then(Loadable::value)?.clone();
            let nodes: Vec<Node> = page
                .rows
                .iter()
                .skip_while(|row| **row != Row::ListHead)
                .skip(1)
                .map_while(|row| match row {
                    Row::Folder(d) => Some(Node::Folder(*d)),
                    Row::Entry(f) => Some(Node::File(*f)),
                    _ => None,
                })
                .collect();
            (!nodes.is_empty()).then(|| Listing { nodes, tree: page.tree.clone(), files })
        })
    }

    fn path(&self, node: Node) -> &str {
        match node {
            Node::Folder(d) => &self.tree.folders[d].path,
            Node::File(f) => self.files[f].path(),
        }
    }

    /// The row the keyboard is on: the one it was last on, or the first, which Tab reaches while
    /// there is none.
    fn at(&self, s: &App, id: &str) -> usize {
        let cursor = s.file_list.cursor.get(id);
        cursor.and_then(|at| self.nodes.iter().position(|&node| self.path(node) == at)).unwrap_or(0)
    }

    /// What the arrows need to know of row `r`: a folder, open or not, and the folder it's in. In
    /// the walkthrough's flat list no row is in one.
    fn state(&self, s: &App, item: &MergeRequest, r: usize) -> TreeNodeState {
        let node = self.nodes[r];
        let expanded = matches!(node, Node::Folder(d) if folder_open(s, item, &self.tree, d));
        let depth = self.tree.depth_of(node);
        let parent_row = (0..r).rev().find(|&above| matches!(self.nodes[above], Node::Folder(d) if self.tree.folders[d].depth < depth));
        TreeNodeState { is_branch: matches!(node, Node::Folder(_)), expanded, has_visible_children: expanded, parent_row }
    }

    /// Moves the keyboard to row `r`, scrolling the page only as far as shows it.
    fn go(&self, s: &mut App, tx: &mut Tx, id: &str, r: usize) {
        let node = self.nodes[r];
        s.file_list.cursor.insert(id.to_string(), self.path(node).to_string());
        tx.instant();
        let (row, element) = match node {
            Node::Folder(d) => (Row::Folder(d), format!("folder-{d}")),
            Node::File(f) => (Row::Entry(f), format!("file-entry-{f}")),
        };
        let list = Tab::Changes.list_key();
        tx.scroll_into_view_in(list, row.key(&self.files, &[]));
        tx.focus_when_shown_in(list, element, true);
    }
}

/// The keys on a row of the list, as a tree's: Up and Down move, Right opens a folder or goes into
/// it, Left closes it or goes to the folder it's in, Home and End go to the ends, Return and
/// Space open a folder or go to a file's diff. Letters stay the review's (V marks the row's file),
/// and Page Up and Page Down the page's: the list is part of it, with no screen of its own.
fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(item) = s.store.selected().cloned() else { return false };
    let id = &item.id;
    let Some(list) = Listing::now(id) else { return false };
    match &ev.key {
        Key::PageUp | Key::PageDown => return false,
        Key::Escape if ev.mods == Mods::NONE && words(s, id).is_some() => {
            clear(s, tx, id);
            return true;
        }
        Key::Text(t) if t == "/" && ev.mods == Mods::NONE && on() => {
            tx.focus(FIELD, true);
            return true;
        }
        _ => {}
    }
    // Return and Space on a control inside a row (a reason that goes to its thread) are that
    // control's own.
    if matches!(&ev.key, Key::Enter) || matches!(&ev.key, Key::Text(t) if t == " ") {
        let on_row = tx.focused().is_some_and(|key| key.starts_with("file-entry-") || key.starts_with("folder-"));
        if !on_row {
            return false;
        }
    }
    let at = list.at(s, id);
    match decode_tree_key(ev, list.nodes.len(), Some(at), 1, false, false, |r| list.state(s, &item, r)) {
        TreeNavAction::Ignored | TreeNavAction::TypeAhead(_) | TreeNavAction::SelectAll => false,
        TreeNavAction::Consume => true,
        TreeNavAction::Move { row, .. } => {
            list.go(s, tx, id, row);
            true
        }
        TreeNavAction::Expand { row } | TreeNavAction::Collapse { row } => {
            if let Node::Folder(d) = list.nodes[row] {
                let open = folder_open(s, &item, &list.tree, d);
                set_open(s, tx, id, &list.tree.folders[d].path, !open);
            }
            true
        }
        // A held key goes on moving; it doesn't go on opening.
        TreeNavAction::Activate { .. } if tx.key_repeat() => true,
        TreeNavAction::Activate { row } => {
            match list.nodes[row] {
                Node::Folder(d) => {
                    let open = folder_open(s, &item, &list.tree, d);
                    set_open(s, tx, id, &list.tree.folders[d].path, !open);
                }
                Node::File(f) => {
                    pressed(s, id, list.path(list.nodes[row]));
                    // The reader is in the diff now: the arrows are the page's again, and Tab
                    // comes back to this row.
                    tx.blur();
                    go(s, tx, Jump::File(Some(f)));
                }
            }
            true
        }
    }
}

/// V with the keyboard on a row of the list: marks that row's file viewed, or not, and stays in
/// the list. A folder's row has no one file to mark. False with the keyboard elsewhere, where V
/// is for the file the reader is on.
pub(super) fn toggle_viewed(s: &mut App, tx: &Tx, item: &MergeRequest, files: &[FileDiff]) -> bool {
    let Some(focused) = tx.focused() else { return false };
    if focused.strip_prefix("folder-").is_some_and(|d| d.parse::<usize>().is_ok()) {
        return true;
    }
    let Some(file) = focused.strip_prefix("file-entry-").and_then(|f| f.parse::<usize>().ok()).and_then(|f| files.get(f)) else { return false };
    let now = guide::viewed(s, file, item) != Viewed::Yes;
    set_viewed(s, item, file, now);
    true
}

/// Puts the keyboard on the row a scene asked for, once the page has drawn its rows.
pub fn settle(s: &mut App, tx: &mut Tx) -> bool {
    if !s.file_list.show {
        return false;
    }
    let Some(id) = s.store.selected_id.clone() else { return false };
    let Some(list) = Listing::now(&id) else { return false };
    s.file_list.show = false;
    list.go(s, tx, &id, list.at(s, &id));
    true
}

/// The words changed: the list narrows at once, the folders closed under the old words open, and
/// a screen reader hears how many files are left.
fn changed(s: &mut App, tx: &mut Tx, id: &str) {
    tx.instant();
    s.file_list.closed.remove(id);
    let Some(item) = s.store.selected().filter(|item| item.id == id).cloned() else { return };
    let Some(files) = s.store.review_files(id).and_then(Loadable::value).cloned() else { return };
    let said = match words(s, id) {
        None => "Showing every file".to_string(),
        Some(words) => {
            let keep = has_words(&files, words);
            match filter::current(s, &item, &files).shown().into_iter().filter(|&f| keep[f]).count() {
                0 => "No file matches".to_string(),
                1 => "1 file matches".to_string(),
                n => format!("{n} files match"),
            }
        }
    };
    tx.announce(said, LiveRegion::Polite);
}

fn clear(s: &mut App, tx: &mut Tx, id: &str) {
    if let Some(field) = s.file_list.find.get_mut(id) {
        field.clear();
    }
    changed(s, tx, id);
}

/// From the field into the list: the row the keyboard was last on, or the first.
fn into_list(s: &mut App, tx: &mut Tx, id: &str) {
    if let Some(list) = Listing::now(id) {
        list.go(s, tx, id, list.at(s, id));
    }
}

/// How wide the filter's field is on the list's toolbar.
pub(super) const FIELD_WIDTH: f32 = 190.0;

/// The filter's field in the list's head, with the experiment on: what's typed narrows the list
/// to the paths that have it. Escape empties it, Down and Return go on into the list.
pub(super) fn field(s: &App, p: &Pal, k: &Kit, page: &Page) -> Option<El> {
    if !on() || page.files.is_empty() {
        return None;
    }
    let id = page.item.id.clone();
    let blank = TextEdit::default();
    let (edits, changes, clears, keys, submits) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
    let input = TextInput::new(s.file_list.find.get(&id).unwrap_or(&blank))
        .label("Filter changed files")
        .placeholder("Filter files")
        .leading_icon(&I::FILTER)
        .clear_button()
        .clear_button_label("Clear the filter")
        .width(Some(FIELD_WIDTH))
        .height(26.0)
        .text_style(ui(12.0, 400.0))
        .on_edit(move |s: &mut App| s.file_list.find.entry(edits.clone()).or_default())
        .on_change(move |s: &mut App, tx: &mut Tx| changed(s, tx, &changes))
        .on_action(move |s: &mut App, tx: &mut Tx| changed(s, tx, &clears))
        .on_key(move |s: &mut App, ev: &KeyEvent, tx: &mut Tx| match ev.key {
            Key::Escape if s.file_list.find.get(&keys).is_some_and(|field| !field.text.is_empty()) => {
                clear(s, tx, &keys);
                true
            }
            Key::Down => {
                into_list(s, tx, &keys);
                true
            }
            _ => false,
        })
        .on_submit(move |s: &mut App, tx: &mut Tx| into_list(s, tx, &submits));
    let input = match found(p, page) {
        Some(found) => input.trailing(found),
        None => input,
    };
    Some(el().key(FIELD).child(input.build(k)))
}

/// In place of the list when the filter's words are in no file's path.
pub(super) fn no_match(s: &App, p: &Pal, page: &Page) -> El {
    let words = words(s, &page.item.id).unwrap_or_default();
    let said = text(format!("No changed file has \u{201c}{words}\u{201d} in its path.")).font(ui(12.0, 400.0)).color(p.tertiary).single_line().truncate();
    list_edge(p, false).child(row().key("files-no-match").role("status").h(26.0).px(12.0).center_y().child(said.shrink().min_w(0.0)))
}

#[cfg(test)]
mod tests {
    use rune::Runtime;

    use super::super::kept_pages;
    use super::*;

    /// The window on the first review's changes: forty files in folders, short enough to draw fast.
    fn window(prefs: prefs::Prefs, files: Vec<FileDiff>) -> (Runtime<App>, String) {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| {
            crate::scene_changes(s);
            let id = s.store.selected_id.clone().expect("a review");
            s.store.diffs.insert(id, Loadable::Loaded(Rc::new(files)));
        });
        frames(&mut rt);
        let id = rt.state.store.selected_id.clone().expect("a review");
        (rt, id)
    }

    fn big() -> Vec<FileDiff> {
        crate::fixtures::big_diff(40, 20)
    }

    fn filtering() -> prefs::Prefs {
        prefs::Prefs { experimental_file_filter: true, ..Default::default() }
    }

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn key(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent::from(key));
        frames(rt);
    }

    fn press(rt: &mut Runtime<App>, key: &str) {
        let at = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is on screen")).rect;
        let (x, y) = (at[0] + at[2] / 2.0, at[1] + at[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    /// Puts the keyboard on the row at `path`, as the arrows would.
    fn on_row(rt: &mut Runtime<App>, id: &str, path: &str) {
        rt.update(|s, tx| {
            s.file_list.show(id, path);
            assert!(settle(s, tx), "the list is drawn");
        });
        frames(rt);
    }

    /// The paths of the list's rows, top to bottom.
    fn listed(id: &str) -> Vec<String> {
        Listing::now(id).map(|list| list.nodes.iter().map(|&node| list.path(node).to_string()).collect()).unwrap_or_default()
    }

    /// The key of whatever has the keyboard.
    fn focus(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key)
    }

    /// The path of the row the keyboard is on, if it's on one.
    fn focused(rt: &Runtime<App>, id: &str) -> Option<String> {
        let key = focus(rt)?;
        let list = Listing::now(id)?;
        let node = match (key.strip_prefix("folder-"), key.strip_prefix("file-entry-")) {
            (Some(d), _) => Node::Folder(d.parse().ok()?),
            (_, Some(f)) => Node::File(f.parse().ok()?),
            _ => return None,
        };
        Some(list.path(node).to_string())
    }

    fn ringed(rt: &Runtime<App>) -> bool {
        rt.elements().iter().any(|e| e.focused && e.focus_visible && e.role == "treeitem")
    }

    const AT_REST: [&str; 6] = ["Cargo.toml", "docs/exports.md", "migrations/", "src/", "tests/", "web/"];

    #[test]
    fn tab_stops_once_in_the_list_and_the_arrows_walk_it_as_a_tree() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(prefs::Prefs::default(), big());
        assert_eq!(listed(&id), AT_REST, "forty files fold to their top level");
        // Tab comes to the list's first row, and the next Tab is out of the list again.
        let mut stops = Vec::new();
        for _ in 0..60 {
            key(&mut rt, Key::Tab);
            stops.extend(focused(&rt, &id));
            if !stops.is_empty() && focused(&rt, &id).is_none() {
                break;
            }
        }
        assert_eq!(stops, ["Cargo.toml"], "one stop, on the first row");
        on_row(&mut rt, &id, "Cargo.toml");
        assert!(ringed(&rt), "the keyboard shows where it is");
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Down);
        assert_eq!(focused(&rt, &id).as_deref(), Some("migrations/"));
        // Right opens a folder, then goes into it; Left comes back out, then closes it.
        key(&mut rt, Key::Right);
        assert_eq!(rt.state.folders.get(&format!("{id}|migrations/")), Some(&true), "where a click remembers it");
        assert_eq!(focused(&rt, &id).as_deref(), Some("migrations/"));
        assert_eq!(listed(&id).len(), AT_REST.len() + 2);
        key(&mut rt, Key::Right);
        assert_eq!(focused(&rt, &id).as_deref(), Some("migrations/0042_cursor_columns.sql"));
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Left);
        assert_eq!(focused(&rt, &id).as_deref(), Some("migrations/"), "from a file to the folder it's in");
        key(&mut rt, Key::Left);
        assert_eq!(rt.state.folders.get(&format!("{id}|migrations/")), Some(&false));
        assert_eq!(listed(&id), AT_REST);
        key(&mut rt, Key::End);
        assert_eq!(focused(&rt, &id).as_deref(), Some("web/"));
        key(&mut rt, Key::Down);
        assert_eq!(focused(&rt, &id).as_deref(), Some("web/"), "it stops at the end");
        key(&mut rt, Key::Home);
        assert_eq!(focused(&rt, &id).as_deref(), Some("Cargo.toml"));
        // Tab away and back: the stop is the row the keyboard was last on.
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Tab);
        assert_eq!(focused(&rt, &id), None);
        rt.key(KeyEvent { key: Key::Tab, mods: Mods::SHIFT });
        frames(&mut rt);
        assert_eq!(focused(&rt, &id).as_deref(), Some("docs/exports.md"));
    }

    #[test]
    fn return_goes_to_the_files_diff_and_space_opens_a_folder() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(prefs::Prefs::default(), big());
        on_row(&mut rt, &id, "docs/exports.md");
        key(&mut rt, Key::Enter);
        let spy = &rt.state.spies[&id];
        assert_eq!(spy.file.as_ref().map(|picked| picked.what).or(spy.aimed), Some(1), "as a click on the row does");
        assert_eq!(focus(&rt), None, "the arrows are the page's again");
        on_row(&mut rt, &id, "tests/");
        key(&mut rt, Key::Text(" ".into()));
        assert_eq!(rt.state.folders.get(&format!("{id}|tests/")), Some(&true));
        assert_eq!(focused(&rt, &id).as_deref(), Some("tests/"));
        // Page Down is the page's: the list has no screen of its own to move by.
        let before = focused(&rt, &id);
        key(&mut rt, Key::PageDown);
        assert_eq!(focused(&rt, &id), before);
    }

    #[test]
    fn v_marks_the_file_whose_row_the_keyboard_is_on() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(prefs::Prefs::default(), big());
        let files = rt.state.store.diffs[&id].value().unwrap().clone();
        let item = rt.state.store.selected().unwrap().clone();
        on_row(&mut rt, &id, "docs/exports.md");
        key(&mut rt, Key::Text("v".into()));
        assert_eq!(rt.state.store.viewed(&files[1], &item), Viewed::Yes);
        assert_eq!(rt.state.store.viewed_count(&files, &item), 1, "that file alone");
        assert_eq!(focused(&rt, &id).as_deref(), Some("docs/exports.md"), "and the keyboard stays in the list");
        key(&mut rt, Key::Text("v".into()));
        assert_eq!(rt.state.store.viewed(&files[1], &item), Viewed::No);
        // A folder's row has no one file to mark.
        on_row(&mut rt, &id, "src/");
        key(&mut rt, Key::Text("v".into()));
        assert_eq!(rt.state.store.viewed_count(&files, &item), 0);
    }

    #[test]
    fn rows_read_as_a_tree_and_a_click_shows_no_ring() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(prefs::Prefs::default(), big());
        let role = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.role);
        assert_eq!(role(&rt, "folder-0"), Some("treeitem"));
        assert_eq!(role(&rt, "file-entry-0"), Some("treeitem"));
        press(&mut rt, "folder-0");
        assert_eq!(rt.state.folders.get(&format!("{id}|migrations/")), Some(&true), "a click opens it, as ever");
        assert!(!ringed(&rt), "the ring is the keyboard's");
        assert_eq!(focused(&rt, &id), None);
        // The keyboard starts from the row last pressed.
        on_row(&mut rt, &id, "migrations/");
        key(&mut rt, Key::Down);
        assert_eq!(focused(&rt, &id).as_deref(), Some("migrations/0042_cursor_columns.sql"));
        // What a screen reader is told of a row: its role, its level, whether it's open, and
        // whether the keyboard is on it.
        let told = |rt: &Runtime<App>, key: &str| {
            let tree = rt.a11y_json();
            let at = tree.find(&format!("/{key}\",")).unwrap_or_else(|| panic!("{key} is in the tree"));
            tree[at..].split_once('}').map(|(node, _)| node.to_string()).unwrap_or_default()
        };
        let folder = told(&rt, "folder-0");
        assert!(
            folder.contains(r#""o":"treeitem""#) && folder.contains(r#""l":1"#) && folder.contains(r#""x":true"#) && folder.contains(r#""se":false"#),
            "{folder}"
        );
        let file = told(&rt, "file-entry-2");
        assert!(file.contains(r#""o":"treeitem""#) && file.contains(r#""l":2"#) && !file.contains(r#""x":"#) && file.contains(r#""se":true"#), "{file}");
        key(&mut rt, Key::Left);
        key(&mut rt, Key::Left);
        assert!(told(&rt, "folder-0").contains(r#""x":false"#), "closed, it says so");
    }

    #[test]
    fn a_folder_that_closes_takes_the_keyboard_from_a_row_inside_it() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(prefs::Prefs::default(), big());
        on_row(&mut rt, &id, "migrations/");
        key(&mut rt, Key::Right);
        key(&mut rt, Key::Right);
        assert_eq!(focused(&rt, &id).as_deref(), Some("migrations/0042_cursor_columns.sql"));
        press(&mut rt, "folder-0");
        assert_eq!(listed(&id), AT_REST);
        assert_eq!(rt.state.file_list.cursor.get(&id).map(String::as_str), Some("migrations/"));
    }

    /// With a second request in a window of its own, each window's keys walk its own rows:
    /// what the other window drew last is not in their way.
    #[test]
    fn the_arrows_walk_the_list_whatever_another_window_has_drawn() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(prefs::Prefs { experimental_windows: true, ..Default::default() }, big());
        // Another request's changes in a window of its own, drawn after the main window's.
        let other = rt.state.store.visible_items().iter().map(|m| m.id.clone()).find(|other| *other != id).expect("a second request");
        rt.update(|s, tx| {
            s.store.diffs.insert(other.clone(), Loadable::Loaded(Rc::new(crate::fixtures::filter_files(&["src/a.rs", "src/b.rs"]))));
            s.detail_tabs.insert(other.clone(), Tab::Changes);
            crate::ui::windows::open(s, tx, &other);
        });
        let both = |rt: &mut Runtime<App>| {
            for _ in 0..12 {
                rt.frame(1.0 / 60.0);
                rt.with_window(&crate::ui::windows::key_of(&other), |w| w.frame(1.0 / 60.0)).expect("the review window is open");
            }
        };
        both(&mut rt);
        assert_eq!(listed(&id), AT_REST, "the main window's list is still its own");
        assert_eq!(listed(&other), ["src/a.rs", "src/b.rs"], "and the review window's is the other request's");
        // The keyboard on a row of the main window's list, then an arrow, with the other
        // window drawing between every key.
        rt.update(|s, tx| {
            s.file_list.show(&id, "Cargo.toml");
            assert!(settle(s, tx), "the list is drawn");
        });
        both(&mut rt);
        rt.key(KeyEvent::from(Key::Down));
        both(&mut rt);
        assert_eq!(focused(&rt, &id).as_deref(), Some("docs/exports.md"), "Down moved in the main window");
        rt.key(KeyEvent::from(Key::End));
        both(&mut rt);
        assert_eq!(focused(&rt, &id).as_deref(), Some("web/"));
    }

    /// The rows kept are those of the requests on screen, and no others.
    #[test]
    fn rows_are_kept_only_for_the_requests_on_screen() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(prefs::Prefs::default(), big());
        let others: Vec<String> = rt.state.store.visible_items().iter().map(|m| m.id.clone()).filter(|other| *other != id).collect();
        for other in &others {
            rt.update(|s, _| {
                s.store.diffs.insert(other.clone(), Loadable::Loaded(Rc::new(crate::fixtures::filter_files(&["src/a.rs", "src/b.rs"]))));
                s.detail_tabs.insert(other.clone(), Tab::Changes);
                s.store.select(Some(other.clone()));
            });
            frames(&mut rt);
            assert_eq!(listed(other), ["src/a.rs", "src/b.rs"]);
            assert_eq!(kept_pages(), 1, "one window, one request's rows");
        }
        assert!(listed(&id).is_empty(), "the first request's went when it left the screen");
    }

    #[test]
    fn a_short_flat_list_walks_file_by_file() {
        let _serial = crate::test_support::serial();
        let files = crate::fixtures::filter_files(&["src/export.rs", "src/export.test.ts", "web/Button.stories.tsx", "pnpm-lock.yaml"]);
        let (mut rt, id) = window(prefs::Prefs::default(), files);
        on_row(&mut rt, &id, "src/export.rs");
        key(&mut rt, Key::Down);
        assert_eq!(focused(&rt, &id).as_deref(), Some("src/export.test.ts"));
        // No folders to open, close or climb to.
        key(&mut rt, Key::Left);
        key(&mut rt, Key::Right);
        assert_eq!(focused(&rt, &id).as_deref(), Some("src/export.test.ts"));
        assert!(rt.state.folders.is_empty());
        key(&mut rt, Key::End);
        assert_eq!(focused(&rt, &id).as_deref(), Some("pnpm-lock.yaml"));
    }

    #[test]
    fn the_walkthroughs_flat_list_walks_in_its_own_order() {
        let _serial = crate::test_support::serial();
        let files = crate::fixtures::big_diff(12, 20);
        let first = files[7].path().to_owned();
        let (mut rt, id) = window(prefs::Prefs::default(), files);
        rt.update(|s, _| {
            let item = s.store.selected().unwrap().clone();
            let request = s.store.accounts.get_mut(&item.forge).unwrap().open.iter_mut().find(|m| m.id == item.id).unwrap();
            request.description = format!("## Review guide\n- `{first}` — start here\n");
        });
        frames(&mut rt);
        let rows = listed(&id);
        assert_eq!(rows[0], first, "the walkthrough's file leads");
        assert_eq!(rows.len(), 12, "every file, and no folder");
        assert!(rows.iter().all(|path| !path.ends_with('/')));
        on_row(&mut rt, &id, &rows[0]);
        key(&mut rt, Key::Down);
        assert_eq!(focused(&rt, &id).as_ref(), Some(&rows[1]));
        key(&mut rt, Key::Left);
        assert_eq!(focused(&rt, &id).as_ref(), Some(&rows[1]), "no row is in a folder there");
        key(&mut rt, Key::End);
        assert_eq!(focused(&rt, &id).as_ref(), Some(&rows[11]));
    }

    #[test]
    fn the_filter_is_not_there_until_it_is_turned_on() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(prefs::Prefs::default(), big());
        assert!(rt.find(FIELD).is_none());
        // Words left from when it was on narrow nothing.
        rt.update(|s, _| s.file_list.narrow(&id, "export"));
        frames(&mut rt);
        assert_eq!(listed(&id), AT_REST);
        assert!(narrowing(&rt.state, &id).is_none());
        on_row(&mut rt, &id, "Cargo.toml");
        key(&mut rt, Key::Text("/".into()));
        assert_eq!(focused(&rt, &id).as_deref(), Some("Cargo.toml"), "and no key goes looking for its field");
    }

    #[test]
    fn typed_words_narrow_the_list_and_leave_the_diffs_whole() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(filtering(), big());
        assert!(rt.find(FIELD).is_some());
        assert_eq!(listed(&id), AT_REST, "empty, it narrows nothing");
        // Slash on a row goes to the field; what's typed there narrows the list.
        on_row(&mut rt, &id, "Cargo.toml");
        key(&mut rt, Key::Text("/".into()));
        key(&mut rt, Key::Text("Ledger".into()));
        assert_eq!(rt.state.file_list.find[&id].text, "Ledger");
        let rows = listed(&id);
        assert_eq!(
            rows,
            [
                "src/",
                "src/ledger/",
                "src/ledger/entry.rs",
                "src/ledger/mod.rs",
                "src/ledger/paging.rs",
                "src/ledger/totals.rs",
                "tests/",
                "tests/fixtures/",
                "tests/fixtures/ledger_small.csv",
                "tests/fixtures/ledger_wide.csv",
            ],
            "the matches, whatever their case, under the folders that lead to them, open"
        );
        assert!(rt.state.folders.is_empty(), "nothing is remembered as opened by hand");
        let headers = kept_page(&id, |_, page| Some(page.rows.iter().filter(|r| matches!(r, Row::FileHeader(_))).count()));
        assert_eq!(headers, Some(40), "every file's diff is still under the list");
        let says = |rt: &Runtime<App>, said: &str| rt.elements().iter().any(|e| e.text.as_deref() == Some(said));
        assert!(says(&rt, "0 of 40 viewed"), "and the count is of every file");
        // The head says how many files the words keep, and a folder counts those alone.
        assert!(says(&rt, "6 of 40"), "of the forty listed");
        let src = kept_page(&id, |_, page| page.tree.folders.iter().position(|folder| folder.path == "src/")).unwrap();
        assert!(rt.a11y_json().contains("src/, 4 files"), "folder {src} counts the four it lists, not the twenty-two it holds");
        assert!(says(&rt, "4 files") && !says(&rt, "22 files"));
        // Down from the field goes into the list; Escape there empties the field.
        key(&mut rt, Key::Down);
        assert_eq!(focused(&rt, &id).as_deref(), Some("src/"));
        key(&mut rt, Key::Down);
        key(&mut rt, Key::Down);
        assert_eq!(focused(&rt, &id).as_deref(), Some("src/ledger/entry.rs"));
        key(&mut rt, Key::Escape);
        assert_eq!(rt.state.file_list.find[&id].text, "");
        assert_eq!(listed(&id), AT_REST);
    }

    #[test]
    fn a_folder_closed_in_a_narrowed_list_opens_again_with_other_words() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(filtering(), big());
        rt.update(|s, _| s.file_list.narrow(&id, "ledger"));
        frames(&mut rt);
        on_row(&mut rt, &id, "src/");
        key(&mut rt, Key::Left);
        assert_eq!(listed(&id), ["src/", "tests/", "tests/fixtures/", "tests/fixtures/ledger_small.csv", "tests/fixtures/ledger_wide.csv"]);
        assert!(rt.state.folders.is_empty(), "closed for these words, not for good");
        rt.update(|s, tx| {
            s.file_list.find.insert(id.clone(), TextEdit::new("ledger_".to_string()));
            changed(s, tx, &id);
        });
        frames(&mut rt);
        assert_eq!(listed(&id), ["tests/", "tests/fixtures/", "tests/fixtures/ledger_small.csv", "tests/fixtures/ledger_wide.csv"]);
        rt.update(|s, tx| clear(s, tx, &id));
        frames(&mut rt);
        assert_eq!(listed(&id), AT_REST);
    }

    #[test]
    fn words_in_no_path_say_so() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window(filtering(), big());
        rt.update(|s, _| s.file_list.narrow(&id, "zebra"));
        frames(&mut rt);
        assert!(listed(&id).is_empty());
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("No changed file has \u{201c}zebra\u{201d} in its path.")));
        assert!(
            rt.find("file:Cargo.toml→Cargo.toml").is_some() || rt.elements().iter().any(|e| e.text.as_deref() == Some("Cargo.toml")),
            "the diffs are still there"
        );
    }

    #[test]
    fn a_match_is_marked_in_the_part_of_the_path_a_row_shows() {
        let spans = |path: &str, label_at: usize, words: &str| -> Vec<(usize, usize)> {
            Fold::default().find(path, words).into_iter().filter(|f| f.end > label_at).map(|f| (f.start.max(label_at) - label_at, f.end - label_at)).collect()
        };
        assert_eq!(spans("src/ledger/entry.rs", 0, "ledger"), [(4, 10)]);
        assert_eq!(spans("src/ledger/entry.rs", "src/ledger/".len(), "ledger"), [], "the folder's row shows it");
        assert_eq!(spans("src/ledger/entry.rs", "src/ledger/".len(), "ENTRY"), [(0, 5)]);
        assert_eq!(spans("src/ledger/entry.rs", "src/ledger/".len(), "ger/en"), [(0, 2)], "a match across the slash marks each row's part");
        assert_eq!(has_words(&crate::fixtures::filter_files(&["src/Export.rs", "docs/notes.md"]), "export"), [true, false]);
    }
}
