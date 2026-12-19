use rune::{El, Tx, col, el, row, text};

use super::{I, Jump, Page, Room, Row, Tab, commits, icon, land, pick_thread};
use crate::app::App;
use crate::data::since::{File, Patch, Since, Update};
use crate::ui::components::{action_button, reach_within};
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, ui};

pub(super) fn rows(since: Option<&Since>) -> impl Iterator<Item = Row> + '_ {
    let files = match since {
        Some(Since::Updated(update)) => Some(&update.files),
        _ => None,
    };
    since.into_iter().map(|_| Row::SinceHead).chain(
        files
            .into_iter()
            .flat_map(|files| files.iter())
            .map(|(path, file)| Row::SinceFile(path.clone(), file.current.is_some() || file.reply.is_some() || file.older_thread.is_some())),
    )
}

fn sentence(since: &Since) -> String {
    match since {
        Since::NoVerdict => "There’s no submitted review revision saved on this device.".into(),
        Since::UnknownHead => "Mrow couldn’t identify both revisions to compare them.".into(),
        Since::SameHead => unreachable!("the section is hidden at the reviewed head"),
        Since::Updated(update) => {
            let count = update.files.values().filter(|file| file.current.is_some() || file.reply.is_some() || file.older_thread.is_some()).count();
            match (count, update.unchanged) {
                (0, 0) => "The revision changed since your review.".into(),
                (0, 1) => "The revision changed; 1 viewed patch is unchanged.".into(),
                (0, n) => format!("The revision changed; {n} viewed patches are unchanged."),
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

fn show_files(s: &mut App, tx: &mut Tx, id: &str, top: bool) {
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

pub(super) fn overview(since: &Since, p: &Pal, page: &Page) -> El {
    let id = page.item.id.clone();
    let button = action_button(p, "start-changes", None, "Continue review", false, true).on_press(move |s: &mut App, tx: &mut Tx| {
        let keyboard = tx.focus_visible();
        show_files(s, tx, &id, true);
        if keyboard {
            tx.focus_when_shown_in(Tab::Changes.list_key(), "since-all", true);
        }
    });
    row().w_full().pt(20.0).child(
        row()
            .w_full()
            .px(14.0)
            .py(12.0)
            .gap(12.0)
            .flex_wrap()
            .center_y()
            .radius(10.0)
            .fill(p.well)
            .border(1.0, p.line)
            .child(text(sentence(since)).font(ui(14.0, MEDIUM)).color(p.text).wrap().grow(1.0).shrink().min_w(0.0))
            .child(button),
    )
}

pub(super) fn head(p: &Pal, page: &Page, since: &Since, last: bool) -> El {
    let id = page.item.id.clone();
    let all = action_button(p, "since-all", None, "All changes", false, true).on_press(move |s: &mut App, tx: &mut Tx| {
        show_files(s, tx, &id, false);
        if tx.focus_visible() {
            tx.focus_when_shown_in(Tab::Changes.list_key(), "files", true);
        }
    });
    let mut words = col()
        .gap(4.0)
        .min_w(0.0)
        .grow(1.0)
        .child(text("Since your review").font(ui(14.0, SEMIBOLD)).color(p.text).role("heading"))
        .child(text(sentence(since)).font(ui(13.0, 400.0)).color(p.text).wrap());
    if let Since::Updated(update) = since {
        let note = detail(update);
        if !note.is_empty() {
            words = words.child(text(note).font(ui(12.0, 400.0)).color(p.secondary).wrap());
        }
    }
    row().w_full().pb(if last { 14.0 } else { 0.0 }).child(
        row()
            .w_full()
            .px(14.0)
            .py(12.0)
            .gap(12.0)
            .flex_wrap()
            .center_y()
            .fill(p.well)
            .corners(if last { [10.0; 4] } else { [10.0, 10.0, 0.0, 0.0] })
            .border(1.0, p.line)
            .child(words)
            .child(all),
    )
}

fn reasons(file: &File) -> String {
    let patch = match file.patch {
        Some(Patch::Changed) => Some("Changed again"),
        Some(Patch::New) => Some("New in the diff"),
        Some(Patch::Gone) => Some("No longer in the diff"),
        Some(Patch::Unviewed) => Some("Not marked viewed"),
        Some(Patch::Unavailable) => Some("Patch unavailable to compare"),
        None => None,
    };
    [patch, file.reply.as_ref().map(|_| "Unseen reply"), file.older_thread.as_ref().map(|_| "Thread on older lines")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  ·  ")
}

pub(super) fn file(p: &Pal, page: &Page, path: &str, file: &File, last: bool) -> El {
    let why = reasons(file);
    let id = page.item.id.clone();
    let current = file.current;
    let thread = file.reply.clone().or_else(|| file.older_thread.clone());
    let jumps = thread.is_some() || current.is_some();
    let destination = if thread.is_some() { "Show thread" } else { "Show file" };
    let reason_width = match page.room {
        Room::Wide => 340.0,
        Room::Narrow => 220.0,
        Room::Tight => 140.0,
    };
    let line = row()
        .w_full()
        .min_h(36.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(p.well)
        .corners(if last { [0.0, 0.0, 10.0, 10.0] } else { [0.0; 4] })
        .border_sides([0.0, 1.0, 1.0, 1.0], p.line)
        .child(
            text(path.to_owned()).font(mono(12.0, 400.0)).color(p.text).single_line().truncate_head().help_when_truncated(path).grow(1.0).shrink().min_w(0.0),
        )
        .child(text(why.clone()).font(ui(12.0, 400.0)).color(p.secondary).wrap().max_w(reason_width).shrink())
        .child(el().w(10.0).children(jumps.then(|| icon(&I::CHEVRON_RIGHT, 10.0).color(p.tertiary))));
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
    el().w_full().pb(if last { 14.0 } else { 0.0 }).child(line)
}
