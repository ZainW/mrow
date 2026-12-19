//! "Since your review": what a return visit after the author pushed says over the Changes tab.
//! The card is one line, how much there is to revisit and the way to every change; why each file
//! wants another look is on that file's own row of the list under it (`marks`), the most pressing
//! first, so the files are named once and the code stays near the top.

use rune::{El, Tx, col, el, row, text};

use super::moved::strip_button;
use super::{I, Jump, Page, Room, Row, Tab, commits, icon, land, pick_thread};
use crate::app::App;
use crate::data::models::MergeRequest;
use crate::data::since::{File, Patch, Reason, Since, Update};
use crate::ui::components::reach;
use crate::ui::theme::{Pal, SEMIBOLD, ui};
use crate::ui::tips::Tip;

/// The row over the file list on a return visit: the card, or one quiet line when all there is
/// to say is that nothing can be compared.
pub(super) fn rows(since: Option<&Since>, item: &MergeRequest) -> Vec<Row> {
    match since {
        Some(Since::Updated(_)) => vec![Row::SinceHead],
        // Worth a line only when the forge says commits came after my review.
        Some(Since::NoVerdict) if item.pushed_since_review.is_some() => vec![Row::SinceNote],
        Some(Since::UnknownHead) => vec![Row::SinceNote],
        _ => Vec::new(),
    }
}

/// Whether the list's rows say why their files want another look, which the line over the list
/// then needn't count again.
pub(super) fn marks_files(since: Option<&Since>) -> bool {
    matches!(since, Some(Since::Updated(update)) if !update.files.is_empty())
}

pub(crate) fn sentence(since: &Since) -> String {
    match since {
        Since::NoVerdict => "New changes since your review. It wasn’t sent from this device, so Mrow can’t say which files they touch.".into(),
        Since::UnknownHead => "Mrow couldn’t work out what changed since your review.".into(),
        Since::SameHead => unreachable!("the section is hidden at the reviewed head"),
        Since::Updated(update) => {
            // A file that left the diff has no row to revisit, so it's counted in its own words.
            let revisit = update.files.values().filter(|file| file.current.is_some()).count();
            let gone = update.files.values().filter(|file| file.current.is_none()).count();
            let unchanged = match update.unchanged {
                0 => None,
                1 => Some("1 viewed patch is unchanged".to_string()),
                n => Some(format!("{n} viewed patches are unchanged")),
            };
            let files = |n: usize| if n == 1 { "1 file".to_string() } else { format!("{n} files") };
            let lead = match (revisit, gone) {
                (0, 0) => "New changes since your review".to_string(),
                (0, 1) => "New changes since your review; 1 file is no longer in the diff".to_string(),
                (0, n) => format!("New changes since your review; {n} files are no longer in the diff"),
                (n, 0) if unchanged.is_none() => format!("{} to revisit since your review", files(n)),
                (n, 0) => format!("{} to revisit", files(n)),
                (n, gone) => format!("{} to revisit, {gone} no longer in the diff", files(n)),
            };
            match unchanged {
                Some(unchanged) => format!("{lead}; {unchanged}."),
                None => format!("{lead}."),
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

/// How tall the list should take the card to be before it's built: its words on one line (Wide)
/// or one line each (below it), which is what they come to unless they wrap.
pub(super) fn estimate(page: &Page, row: &Row) -> Option<f32> {
    let height = match row {
        Row::SinceHead if page.room == Room::Wide => HEAD_HEIGHT,
        Row::SinceHead => {
            let noted = matches!(page.since.as_deref(), Some(Since::Updated(update)) if !detail(update).is_empty());
            // Its padding, the title's line, and a line each of 13 and 12 point words.
            16.0 + 24.0 + 2.0 + 16.25 + if noted { 2.0 + 15.0 } else { 0.0 }
        }
        Row::SinceNote => 15.0,
        _ => return None,
    };
    Some(height + GAP)
}

/// The card: "Since your review", how much there is to revisit, and the way to every change. One
/// line where there's room for it.
pub(super) fn head(p: &Pal, page: &Page, since: &Since) -> El {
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
    row().w_full().pb(GAP).child(line.fill(p.well).radius(10.0).border(1.0, p.line))
}

/// What a reason reads as on its file's row.
pub(crate) fn says(reason: Reason) -> &'static str {
    match reason {
        Reason::Reply => "Unseen reply",
        Reason::Changed => "Changed again",
        Reason::OlderThread => "Thread on older lines",
        Reason::New => "New in the diff",
        Reason::Gone => "No longer in the diff",
        Reason::Unviewed => "Not marked viewed",
        Reason::Unavailable => "Patch unavailable to compare",
    }
}

/// What the page's comparison says of the file at `path`, if it wants another look.
pub(super) fn of<'a>(since: Option<&'a Since>, path: &str) -> Option<&'a File> {
    match since {
        Some(Since::Updated(update)) => update.files.get(path),
        _ => None,
    }
}

/// The reasons a file's row writes out. That it was never marked viewed goes unwritten: the
/// empty mark at the row's end says it, on what may be every row of the list.
fn written(file: &File) -> Vec<Reason> {
    file.reasons().into_iter().filter(|reason| *reason != Reason::Unviewed).collect()
}

/// The reasons written in full on a row, in order: two where there's room, one below the Wide
/// room, and there a thread's before any other, so the way to the thread is never the one left
/// out (that the patch changed is still in the mark at the row's end).
fn shown(file: &File, wide: bool) -> Vec<Reason> {
    let written = written(file);
    if wide {
        return written.into_iter().take(2).collect();
    }
    let first = written.iter().copied().find(|reason| file.thread(*reason).is_some()).or(written.first().copied());
    first.into_iter().collect()
}

/// Whether a file's row has a reason to press: one about a thread, which Tab stops at.
pub(super) fn stops(file: &File) -> bool {
    file.reply.is_some() || file.older_thread.is_some()
}

/// Whether the row says its patch changed, so nothing else on the row needs to.
pub(super) fn says_changed(file: &File) -> bool {
    file.patch == Some(Patch::Changed)
}

/// A file's reasons as a screen reader hears them after its path, every one of them.
pub(super) fn spoken(file: &File) -> String {
    file.reasons().into_iter().map(|reason| says(reason).to_lowercase()).collect::<Vec<_>>().join(", ")
}

/// Why the file at `path` wants another look, as the notes of its row in the list: its reasons
/// the most pressing first, then "1 more" for what there's no room to write, with every reason in
/// its tip. A reason about a thread is a button that goes to the thread. None for a file whose
/// row has nothing to write.
pub(super) fn marks(p: &Pal, page: &Page, path: &str, file: &File) -> Option<El> {
    let written = written(file);
    if written.is_empty() {
        return None;
    }
    let shown = shown(file, page.room == Room::Wide);
    let quiet = |says: &str| text(says.to_string()).font(ui(11.5, 400.0).features("'tnum' 1")).color(p.secondary).single_line();
    let mut marks = row().gap(6.0).center_y();
    for (at, reason) in shown.iter().copied().enumerate() {
        if at > 0 {
            marks = marks.child(quiet("·").color(p.tertiary).a11y_hidden());
        }
        marks = marks.child(match file.thread(reason) {
            Some(thread) => thread_mark(p, page, path, file, reason, thread),
            None if reason == Reason::Changed => {
                let mark = row().key("since-changed").center_y().h(18.0).a11y_hidden().child(quiet(says(reason)));
                Tip::new("Its patch isn’t the one you viewed. A rebase can change a patch too.").for_pointer(mark)
            }
            None => quiet(says(reason)).a11y_hidden(),
        });
    }
    if written.len() > shown.len() {
        let mut tip = Tip::new("Since your review");
        for reason in &written {
            tip = tip.row(says(*reason));
        }
        // In words: "+1" beside a row's "+16 −10" read as a third count of lines.
        let more = row().key("since-rest").center_y().h(18.0).a11y_hidden().child(quiet(&format!("{} more", written.len() - shown.len())));
        marks = marks.child(quiet("·").color(p.tertiary).a11y_hidden()).child(tip.for_pointer(more));
    }
    Some(marks)
}

/// A reason about a thread, on a file's row: a press on it goes to the thread, where a press on
/// the rest of the row goes to the file.
fn thread_mark(p: &Pal, page: &Page, path: &str, file: &File, reason: Reason, thread: &str) -> El {
    let (id, thread) = (page.item.id.clone(), thread.to_string());
    let current = file.current;
    let fresh = reason == Reason::Reply;
    let mark = row()
        .key(if fresh { "since-reply" } else { "since-older" })
        .role("button")
        .label(format!("Show thread: {}, {path}", says(reason)))
        .h(18.0)
        .px(4.0)
        .mx(-4.0)
        .gap(4.0)
        .center_y()
        .radius(4.0)
        .cursor(rune::Cursor::Pointer)
        .hover(p.hover)
        .press(p.selected)
        .child(icon(&I::BUBBLE_LINE_12, 11.0).color(if fresh { p.accent } else { p.secondary }).a11y_hidden())
        .child(text(says(reason)).font(ui(11.5, 400.0)).color(p.text).single_line())
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if s.store.selected_id.as_deref() != Some(&id) {
                return;
            }
            super::history::remember(s);
            if commits::on() {
                crate::data::prefs::update(|p| p.commits_mode = false);
            }
            s.store.scope = None;
            let jump =
                pick_thread(s, Tab::Changes, &thread).or_else(|| pick_thread(s, Tab::Conversation, &thread)).or_else(|| current.map(|f| Jump::File(Some(f))));
            if let Some(jump) = jump {
                super::go_untracked(s, tx, jump);
            }
        });
    reach(p, mark).focus_ring_radius(4.0)
}

/// What the quick filter's line says of the files it hides that want another look: "1 changed
/// again", "2 new", "1 unseen reply". None when none of them does.
pub(super) fn hidden(page: &Page) -> Option<String> {
    let Some(Since::Updated(update)) = page.since.as_deref() else { return None };
    let files = || page.files.iter().enumerate().filter(|(f, _)| page.filter.is_hidden(*f)).filter_map(|(_, file)| update.files.get(file.path()));
    let count = |reason: Reason| files().filter(|file| file.reasons().contains(&reason)).count();
    let says =
        [(Reason::Changed, "changed again"), (Reason::New, "new"), (Reason::Reply, if count(Reason::Reply) == 1 { "unseen reply" } else { "unseen replies" })];
    let said: Vec<String> = says.into_iter().filter_map(|(reason, words)| Some(count(reason)).filter(|n| *n > 0).map(|n| format!("{n} {words}"))).collect();
    (!said.is_empty()).then(|| said.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(patch: Option<Patch>, reply: bool, older: bool) -> File {
        let thread = |has: bool| has.then(|| "t1".to_string());
        File { patch, current: Some(0), reply: thread(reply), older_thread: thread(older) }
    }

    fn update(files: Vec<(&str, File)>, unchanged: usize) -> Since {
        Since::Updated(Update { files: files.into_iter().map(|(path, file)| (path.to_string(), file)).collect(), unchanged, ..Update::default() })
    }

    #[test]
    fn the_sentence_counts_a_file_that_left_the_diff_apart_from_those_to_revisit() {
        let gone = || File { patch: Some(Patch::Gone), ..File::default() };
        assert_eq!(sentence(&update(vec![], 0)), "New changes since your review.");
        assert_eq!(sentence(&update(vec![], 2)), "New changes since your review; 2 viewed patches are unchanged.");
        assert_eq!(sentence(&update(vec![("a.rs", file(Some(Patch::Changed), false, false))], 0)), "1 file to revisit since your review.");
        assert_eq!(sentence(&update(vec![("a.rs", file(Some(Patch::New), false, false))], 1)), "1 file to revisit; 1 viewed patch is unchanged.");
        assert_eq!(sentence(&update(vec![("gone.rs", gone())], 0)), "New changes since your review; 1 file is no longer in the diff.");
        let both = update(vec![("a.rs", file(Some(Patch::Changed), true, false)), ("b.rs", file(Some(Patch::New), false, false)), ("gone.rs", gone())], 1);
        assert_eq!(sentence(&both), "2 files to revisit, 1 no longer in the diff; 1 viewed patch is unchanged.");
    }

    #[test]
    fn a_row_writes_its_most_pressing_reasons_and_never_leaves_out_the_way_to_a_thread() {
        let all = file(Some(Patch::Changed), true, true);
        assert_eq!(shown(&all, true), [Reason::Reply, Reason::Changed]);
        assert_eq!(shown(&all, false), [Reason::Reply]);
        // Below the Wide room one reason fits: the thread's, since the mark says the patch changed.
        let older = file(Some(Patch::Changed), false, true);
        assert_eq!(shown(&older, true), [Reason::Changed, Reason::OlderThread]);
        assert_eq!(shown(&older, false), [Reason::OlderThread]);
        assert!(stops(&older) && !stops(&file(Some(Patch::Changed), false, false)));
        // Never marked viewed is the empty mark's to say; a screen reader still hears it.
        let unviewed = file(Some(Patch::Unviewed), false, false);
        assert!(written(&unviewed).is_empty());
        assert_eq!(spoken(&unviewed), "not marked viewed");
        assert_eq!(spoken(&all), "unseen reply, changed again, thread on older lines");
    }
}
