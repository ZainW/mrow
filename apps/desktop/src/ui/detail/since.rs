//! "Since your review": the card over the Changes tab's file list on a return visit after the
//! author pushed. It says how much there is to revisit and lists the files with why, the most
//! pressing first; past three, the rest wait behind "N more" so the code stays near the top.

use std::cell::RefCell;
use std::collections::HashSet;

use rune::{El, Tx, col, el, row, text};

use super::moved::strip_button;
use super::{I, Jump, Page, Room, Row, Tab, commits, icon, land, pick_thread};
use crate::app::App;
use crate::data::models::MergeRequest;
use crate::data::since::{File, Patch, Since, Update};
use crate::ui::components::reach_within;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, ui};

thread_local! {
    /// The requests whose card shows every file: "N more" was pressed on them.
    static OPEN: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// How many files the card lists before the rest go behind "N more".
const LISTED: usize = 3;

/// Whether request `id`'s card shows every file.
pub(super) fn open(id: &str) -> bool {
    OPEN.with(|open| open.borrow().contains(id))
}

fn revisits(file: &File) -> bool {
    file.current.is_some() || file.reply.is_some() || file.older_thread.is_some()
}

/// What most needs a look comes first, since only the first few show: a reply I haven't seen, a
/// patch that changed, a thread left behind on older lines, then what came and went.
fn rank(file: &File) -> u8 {
    match (file.reply.is_some(), file.patch, file.older_thread.is_some()) {
        (true, ..) => 0,
        (_, Some(Patch::Changed), _) => 1,
        (_, _, true) => 2,
        (_, Some(Patch::New), _) => 3,
        (_, Some(Patch::Gone), _) => 4,
        _ => 5,
    }
}

/// The rows over the file list on a return visit: the card's head, its first files and "N more"
/// for the rest, or one quiet line when all there is to say is that nothing can be compared.
pub(super) fn rows(since: Option<&Since>, item: &MergeRequest, open: bool) -> Vec<Row> {
    let update = match since {
        Some(Since::Updated(update)) => update,
        // Worth a line only when the forge says commits came after my review.
        Some(Since::NoVerdict) if item.pushed_since_review.is_some() => return vec![Row::SinceNote],
        Some(Since::UnknownHead) => return vec![Row::SinceNote],
        _ => return Vec::new(),
    };
    let mut files: Vec<(&String, &File)> = update.files.iter().collect();
    files.sort_by_key(|(path, file)| (rank(file), *path));
    let listed = if open { files.len() } else { LISTED.min(files.len()) };
    let mut rows = vec![Row::SinceHead];
    rows.extend(files[..listed].iter().map(|(path, file)| Row::SinceFile((*path).clone(), revisits(file))));
    if listed < files.len() {
        rows.push(Row::SinceMore(files.len() - listed));
    }
    rows
}

/// Whether the card names files, which the line over the file list then needn't count again.
pub(super) fn lists_files(since: Option<&Since>) -> bool {
    matches!(since, Some(Since::Updated(update)) if !update.files.is_empty())
}

pub(super) fn sentence(since: &Since) -> String {
    match since {
        Since::NoVerdict => "New changes since your review. It wasn’t sent from this device, so Mrow can’t say which files they touch.".into(),
        Since::UnknownHead => "Mrow couldn’t work out what changed since your review.".into(),
        Since::SameHead => unreachable!("the section is hidden at the reviewed head"),
        Since::Updated(update) => {
            let count = update.files.values().filter(|file| revisits(file)).count();
            match (count, update.unchanged) {
                (0, 0) => "New changes since your review.".into(),
                (0, 1) => "New changes since your review; 1 viewed patch is unchanged.".into(),
                (0, n) => format!("New changes since your review; {n} viewed patches are unchanged."),
                (n, same) => {
                    let revisit = if n == 1 { "1 file to revisit".into() } else { format!("{n} files to revisit") };
                    match same {
                        0 => format!("{revisit} since your review."),
                        1 => format!("{revisit}; 1 viewed patch is unchanged."),
                        n => format!("{revisit}; {n} viewed patches are unchanged."),
                    }
                }
            }
        }
    }
}

fn detail(update: &Update) -> String {
    let mut notes = Vec::new();
    if !update.files_loaded {
        notes.push("The changes aren’t loaded yet.");
    } else if !update.files_complete {
        notes.push("The full file list couldn’t be confirmed.");
    }
    if !update.has_marks {
        notes.push("No Viewed marks were saved, so Mrow can’t compare patches.");
    } else if update.files.values().any(|file| file.patch == Some(Patch::Changed)) {
        notes.push("Rebases can also change patches.");
    }
    if !update.paths_recorded {
        notes.push("The earlier file list wasn’t saved, so new or dropped files can’t be identified.");
    }
    if !update.threads_loaded {
        notes.push("The conversation isn’t loaded yet.");
    }
    notes.join(" ")
}

pub(super) fn show_files(s: &mut App, tx: &mut Tx, id: &str, top: bool) {
    if s.store.selected_id.as_deref() != Some(id) {
        return;
    }
    super::history::remember(s);
    if commits::on() {
        crate::data::prefs::update(|p| p.commits_mode = false);
    }
    s.store.scope = None;
    s.spies.remove(id);
    super::go_untracked(s, tx, Jump::File(None));
    if !top {
        let key = if s.store.diffs.get(id).and_then(crate::data::store::Loadable::value).is_some_and(|files| !files.is_empty()) { "files" } else { "empty" };
        land(tx, Tab::Changes, key.into(), 0.0);
    }
}

/// The one quiet line there is when nothing can be compared: no card, and nothing to press.
pub(super) fn note(p: &Pal, since: &Since) -> El {
    el().w_full().pb(GAP).child(text(sentence(since)).font(ui(12.0, 400.0)).color(p.tertiary).wrap())
}

/// The space under the card, as under the file list's.
const GAP: f32 = 14.0;
const HEAD_HEIGHT: f32 = 36.0;
const ROW_HEIGHT: f32 = 30.0;
/// A file's row with its reasons under its path (`stacks`), 8 points over and under the two lines.
const ROW_HEIGHT_STACKED: f32 = 50.0;
const MORE_HEIGHT: f32 = 28.0;

/// How tall the list should take a row of the card to be before it's built. The head is taken at
/// its words on one line (Wide) or one line each (below it), which is what they come to unless
/// a long note wraps.
pub(super) fn estimate(page: &Page, row: &Row, last: bool) -> Option<f32> {
    let wide = page.room == Room::Wide;
    let height = match row {
        Row::SinceHead if wide => HEAD_HEIGHT,
        Row::SinceHead => {
            let noted = matches!(page.since.as_deref(), Some(Since::Updated(update)) if !detail(update).is_empty());
            // Its padding, the title's line, and a line each of 13 and 12 point words.
            16.0 + 24.0 + 2.0 + 16.25 + if noted { 2.0 + 15.0 } else { 0.0 }
        }
        Row::SinceFile(path, _) => {
            let file = match page.since.as_deref() {
                Some(Since::Updated(update)) => update.files.get(path),
                _ => None,
            };
            if file.is_some_and(|file| stacks(page, file)) { ROW_HEIGHT_STACKED } else { ROW_HEIGHT }
        }
        Row::SinceMore(_) => MORE_HEIGHT,
        Row::SinceNote => return Some(15.0 + GAP),
        _ => return None,
    };
    Some(height + if last { GAP } else { 0.0 })
}

/// The card's head: "Since your review", how much there is to revisit, and the way past it to the
/// file list. One line where there's room for it.
pub(super) fn head(p: &Pal, page: &Page, since: &Since, last: bool) -> El {
    let id = page.item.id.clone();
    let all = strip_button(p, "since-all", None, "All Changes", "All Changes").on_press(move |s: &mut App, tx: &mut Tx| {
        show_files(s, tx, &id, false);
        if tx.focus_visible() {
            tx.focus_when_shown_in(Tab::Changes.list_key(), "files", true);
        }
    });
    let wide = page.room == Room::Wide;
    let title = text("Since your review").font(ui(13.0, SEMIBOLD)).color(p.text).single_line().role("heading");
    let said = text(sentence(since)).font(ui(13.0, 400.0)).color(p.text).wrap().shrink().min_w(0.0);
    let noted = match since {
        Since::Updated(update) => Some(detail(update)).filter(|note| !note.is_empty()),
        _ => None,
    };
    let noted = noted.map(|note| text(note).font(ui(12.0, 400.0)).color(p.secondary).wrap().shrink().min_w(0.0));
    let line = row().w_full().min_h(HEAD_HEIGHT).pl(14.0).pr(6.0).py(if wide { 6.0 } else { 8.0 }).gap(12.0);
    let line = if wide {
        line.center_y().child(row().grow(1.0).min_w(0.0).flex_wrap().gaps(2.0, 10.0).center_y().child(title).child(said).children(noted)).child(all)
    } else {
        // The title's line is as tall as the button beside it, so the words under it start level.
        let top = row().w_full().h(24.0).gap(12.0).center_y().child(title).child(el().grow(1.0)).child(all);
        line.child(col().grow(1.0).min_w(0.0).gap(2.0).child(top).child(said).children(noted))
    };
    row().w_full().pb(if last { GAP } else { 0.0 }).child(line.fill(p.well).corners(if last { [10.0; 4] } else { [10.0, 10.0, 0.0, 0.0] }).border(1.0, p.line))
}

fn reasons(file: &File) -> Vec<&'static str> {
    let patch = match file.patch {
        Some(Patch::Changed) => Some("Changed again"),
        Some(Patch::New) => Some("New in the diff"),
        Some(Patch::Gone) => Some("No longer in the diff"),
        Some(Patch::Unviewed) => Some("Not marked viewed"),
        Some(Patch::Unavailable) => Some("Patch unavailable to compare"),
        None => None,
    };
    [patch, file.reply.as_ref().map(|_| "Unseen reply"), file.older_thread.as_ref().map(|_| "Thread on older lines")].into_iter().flatten().collect()
}

/// Whether a file's reasons go under its path, on a line of their own: below the Wide room,
/// where more than one doesn't fit beside a path.
fn stacks(page: &Page, file: &File) -> bool {
    page.room != Room::Wide && reasons(file).len() > 1
}

/// A slice of the card under its head: its sides, a hairline over it, and with `last` its
/// rounded foot.
fn slice(p: &Pal, last: bool) -> El {
    row()
        .w_full()
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(p.well)
        .corners(if last { [0.0, 0.0, 10.0, 10.0] } else { [0.0; 4] })
        .border_sides([0.0, 1.0, 1.0, 1.0], p.line)
}

pub(super) fn file(p: &Pal, page: &Page, path: &str, file: &File, last: bool) -> El {
    let stacked = stacks(page, file);
    let why = reasons(file).join("  ·  ");
    let id = page.item.id.clone();
    let current = file.current;
    let thread = file.reply.clone().or_else(|| file.older_thread.clone());
    let jumps = thread.is_some() || current.is_some();
    let destination = if thread.is_some() { "Show thread" } else { "Show file" };
    let name = text(path.to_owned()).font(mono(12.0, 400.0)).color(p.text).single_line().truncate_head().help_when_truncated(path).shrink().min_w(0.0);
    let said = text(why.clone()).font(ui(12.0, 400.0)).color(p.secondary).single_line();
    let chevron = el().w(10.0).children(jumps.then(|| icon(&I::CHEVRON_RIGHT, 10.0).color(p.tertiary)));
    let line = if stacked {
        let said = said.truncate().help_when_truncated(why.clone()).shrink().min_w(0.0);
        slice(p, last).h(ROW_HEIGHT_STACKED).py(8.0).child(col().grow(1.0).min_w(0.0).gap(2.0).child(name).child(said)).child(chevron)
    } else {
        slice(p, last).h(ROW_HEIGHT).child(name.grow(1.0)).child(said).child(chevron)
    };
    let line = if jumps {
        let label = format!("{destination}: {path}, {}", why.replace("  ·  ", ", "));
        reach_within(
            p,
            line.key("revisit").role("button").label(label).cursor(rune::Cursor::Pointer).hover_fill(p.hover).on_press(move |s: &mut App, tx: &mut Tx| {
                if s.store.selected_id.as_deref() != Some(&id) {
                    return;
                }
                super::history::remember(s);
                if commits::on() {
                    crate::data::prefs::update(|p| p.commits_mode = false);
                }
                s.store.scope = None;
                let jump = thread
                    .as_deref()
                    .and_then(|thread| pick_thread(s, Tab::Changes, thread).or_else(|| pick_thread(s, Tab::Conversation, thread)))
                    .or_else(|| current.map(|f| Jump::File(Some(f))));
                if let Some(jump) = jump {
                    super::go_untracked(s, tx, jump);
                }
            }),
        )
    } else {
        line
    };
    el().w_full().pb(if last { GAP } else { 0.0 }).child(line)
}

/// "2 more files": the card's last row while it lists only its first files. Pressing it lists
/// the rest in place, and they stay listed for this request.
pub(super) fn more(p: &Pal, page: &Page, n: usize) -> El {
    let id = page.item.id.clone();
    let said = if n == 1 { "1 more file".to_string() } else { format!("{n} more files") };
    let line = slice(p, true)
        .key("more")
        .h(MORE_HEIGHT)
        .gap(6.0)
        .role("button")
        .label(format!("Show {said}"))
        .expanded(false)
        .cursor(rune::Cursor::Pointer)
        .hover_fill(p.hover)
        .child(text(said).font(ui(12.0, MEDIUM).features("'tnum' 1")).color(p.secondary).single_line())
        .child(icon(&I::CHEVRON_DOWN, 10.0).color(p.tertiary))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            OPEN.with(|open| open.borrow_mut().insert(id.clone()));
            // The keyboard goes on to the first file this brings, where the row it was on stood.
            let first = s.store.selected().filter(|item| item.id == id).and_then(|item| {
                let page = super::PAGE_ROWS
                    .with(|cache| cache.borrow().as_ref().filter(|(inputs, _)| inputs.item == item.id).map(|(_, page)| page.since.clone()))??;
                rows(Some(&page), item, true).into_iter().skip(1 + LISTED).find_map(|row| match row {
                    Row::SinceFile(path, true) => Some(format!("since:{path}")),
                    _ => None,
                })
            });
            if let Some(key) = first.filter(|_| tx.focus_visible()) {
                tx.focus_when_shown_in(Tab::Changes.list_key(), key, true);
            }
        });
    el().w_full().pb(GAP).child(reach_within(p, line))
}
