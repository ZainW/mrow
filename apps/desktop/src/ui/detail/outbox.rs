//! What the review panel lets me reread before it goes out: every comment held in my review,
//! in the order Changes shows its files, how far through the files I've been, and the keys that
//! end the review. Nothing here blocks a verdict; it only tells.

use std::rc::Rc;

use rune::{El, Key, KeyEvent, TextEdit, Tx, col, el, icon, row, text};

use super::{filter, ranges};
use crate::app::App;
use crate::data::ask::review::{self, Held};
use crate::data::models::{Discussion, FileDiff, MergeRequest, Verdict};
use crate::data::store::Loadable;
use crate::ui::components::{ChromeButton, chip, reach_within, rule};
use crate::ui::icons as I;
use crate::ui::theme::{Pal, mono, ui};

/// The panel's width, and the tallest it grows before its list scrolls.
pub const WIDTH: f32 = 440.0;
pub const MAX_HEIGHT: f32 = 600.0;

/// The keys that give `verdict`, for its button's tip.
pub fn keys_of(verdict: Verdict) -> Option<rune::Shortcut> {
    crate::ui::tips::keys(match verdict {
        Verdict::Comment => "mod+enter",
        Verdict::Approve => "mod+shift+enter",
        Verdict::RequestChanges => "mod+alt+enter",
    })
}

/// One comment held in my review, as the panel lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub thread: String,
    pub note: i64,
    /// The file it was left on; none for a comment on the whole request.
    pub path: Option<String>,
    /// Where in the file, as a path reads it: ":28" or ":12–18".
    pub line: Option<String>,
    /// The first line or two of its text.
    pub excerpt: String,
    /// It names a line the current diff no longer has.
    pub stale: bool,
    /// Its file's place among the diff's files, when the diff has the file.
    pub file: Option<usize>,
    /// It sits under a line of the diff, so Changes can go straight to it.
    pub placed: bool,
}

/// Where Return on an entry goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Its line in Changes.
    Line(String),
    /// Its file's header in Changes: the line is gone, the file is still there.
    File(usize),
    /// Its thread in the conversation, which has every comment.
    Thread(String),
}

impl Entry {
    pub fn target(&self) -> Target {
        match (self.placed, self.file) {
            (true, _) => Target::Line(self.thread.clone()),
            (false, Some(f)) => Target::File(f),
            (false, None) => Target::Thread(self.thread.clone()),
        }
    }

    /// What a screen reader says of the row.
    fn said(&self) -> String {
        let place = match (&self.path, &self.line) {
            (Some(path), Some(line)) => format!("{path}{line}"),
            (Some(path), None) => path.clone(),
            _ => "On the request".to_string(),
        };
        let gone = if self.stale { ", its line has changed" } else { "" };
        format!("{place}{gone}: {}", self.excerpt)
    }
}

/// My held comments in the order Changes shows their files, then their lines; a comment on a
/// file the diff doesn't have after those, and the ones on the whole request last.
pub fn entries(threads: &[Discussion], head: Option<&str>, files: &[FileDiff]) -> Vec<Entry> {
    let mut found: Vec<((u8, usize, u8, i64, i64), Entry)> = Vec::new();
    for thread in threads {
        let placed = super::line_of(thread, head, files);
        for note in thread.notes.iter().filter(|n| n.pending) {
            let position = note.position.as_ref().or_else(|| thread.position());
            let path = position.and_then(|p| p.new_path.clone().filter(|s| !s.is_empty()).or_else(|| p_old(p)));
            let number = position.and_then(|p| p.new_line.or(p.old_line));
            let line = position.and_then(|p| ranges::place(p).or_else(|| number.map(|n| format!(":{n}"))));
            let file = placed.map(|(f, _)| f).or_else(|| path.as_ref().and_then(|path| files.iter().position(|f| &f.new_path == path || &f.old_path == path)));
            let stale = path.is_some() && number.is_some() && placed.is_none();
            let key = match (&path, file) {
                (None, _) => (2, 0, 0, 0, note.id),
                (Some(_), None) => (1, 0, 0, number.unwrap_or(0), note.id),
                (Some(_), Some(f)) => (0, f, u8::from(placed.is_none()), placed.map_or(number.unwrap_or(0), |(_, l)| l as i64), note.id),
            };
            let entry = Entry { thread: thread.id.clone(), note: note.id, path, line, excerpt: excerpt(&note.body), stale, file, placed: placed.is_some() };
            found.push((key, entry));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.into_iter().map(|(_, e)| e).collect()
}

fn p_old(p: &crate::data::models::Position) -> Option<String> {
    p.old_path.clone().filter(|s| !s.is_empty())
}

/// My held comments with their whole text, in the panel's order, for Ask to read.
pub fn held(threads: &[Discussion], head: Option<&str>, files: &[FileDiff]) -> Vec<Held> {
    entries(threads, head, files)
        .into_iter()
        .filter_map(|e| {
            let thread = threads.iter().find(|t| t.id == e.thread)?;
            let note = thread.notes.iter().find(|n| n.pending && n.id == e.note)?;
            let reply_to = thread.notes.iter().find(|n| !n.pending && !n.system).map(|n| n.author.username.clone());
            Some(Held { path: e.path, line: e.line, reply_to, body: note.body.clone() })
        })
        .collect()
}

/// "Check my review": puts my held comments in Ask's composer as an attachment, with the question
/// in the box. Nothing is sent: they stay private until I press Return, and the attachment is
/// there to read and remove first.
fn check(s: &mut App, tx: &mut Tx, id: &str) {
    if attach_review(s, id) {
        s.review_panel = None;
        s.set_ask_visible(true);
        crate::ui::ask::focus_composer(tx);
    }
}

/// Attaches my held comments to `id`'s Ask chat and puts the question in its box (kept as it is
/// when something is already typed there). False when nothing is held. Sends nothing.
pub(crate) fn attach_review(s: &mut App, id: &str) -> bool {
    let threads = s.store.discussions.get(id).and_then(Loadable::value).map(|t| t.as_slice()).unwrap_or_default();
    let files = s.store.diffs.get(id).and_then(Loadable::value).map(|f| f.as_slice()).unwrap_or_default();
    let head = s.store.diff_refs.get(id).map(|r| r.head_sha.as_str());
    let Some(attachment) = review::attachment(&held(threads, head, files)) else { return false };
    let chat = s.ask.chat_mut(id);
    chat.attachment = Some(attachment);
    if chat.draft.text.trim().is_empty() {
        chat.draft = TextEdit::new(review::CHECK_REVIEW.to_string());
    }
    true
}

fn check_button(p: &Pal, id: &str, count: usize) -> El {
    let id = id.to_string();
    let tip = format!(
        "Attaches your {count} held {} to Ask, with a question about them, and sends nothing: read it there, then press Return. Your drafts stay private until you do.",
        if count == 1 { "comment" } else { "comments" }
    );
    ChromeButton::new("check-review", "Check my review")
        .style(crate::ui::components::Chrome::Text)
        .icon(&I::BUBBLE_TEXT, 13.0)
        .build(p)
        .help(tip)
        .on_press(move |s: &mut App, tx: &mut Tx| check(s, tx, &id))
}

/// The first two lines of a comment's text that say something, run together: the row shows them
/// as far as it has room for.
pub fn excerpt(body: &str) -> String {
    let words: Vec<&str> = body.lines().map(str::trim).filter(|l| !l.is_empty()).take(2).collect();
    let joined = words.join(" ");
    if joined.chars().count() > 240 { format!("{}…", joined.chars().take(239).collect::<String>().trim_end()) } else { joined }
}

/// How much of the change the review has been over, in plain words: "12 of 16 files viewed ·
/// 3 hidden · 1 diff too large to show". None when the request has no files.
pub fn coverage(total: usize, viewed: usize, hidden: usize, unshown: usize) -> Option<String> {
    if total == 0 {
        return None;
    }
    let mut parts = vec![format!("{viewed} of {total} {} viewed", if total == 1 { "file" } else { "files" })];
    if hidden > 0 {
        parts.push(format!("{hidden} hidden"));
    }
    if unshown > 0 {
        parts.push(if unshown == 1 { "1 diff too large to show".to_string() } else { format!("{unshown} diffs too large to show") });
    }
    Some(parts.join(" · "))
}

/// A file whose diff the forge or the app wouldn't give lines for.
fn unshown(file: &FileDiff) -> bool {
    file.too_large || (file.diff.is_empty() && file.collapsed)
}

/// The coverage line of `item`'s review, from the files of its whole diff.
fn coverage_of(s: &App, item: &MergeRequest) -> Option<String> {
    let files: Rc<Vec<FileDiff>> = s.store.diffs.get(&item.id).and_then(Loadable::value).cloned()?;
    let hidden = filter::current(s, item, &files).hidden_count();
    coverage(files.len(), s.store.viewed_count(&files, item), hidden, files.iter().filter(|f| unshown(f)).count())
}

/// The key of a row's own control, which Return on it opens.
fn row_key(note: i64) -> String {
    format!("outbox-{note}")
}

/// The key of the summary box, where the keyboard goes when no row is left to stand on.
const SUMMARY: &str = "review-summary";

/// The verdict the keys in `ev` give, if they give one: ⌘↩ comments, ⌘⇧↩ approves and ⌘⌥↩
/// requests changes. All three need ⌘ and Return, so no word typed in the summary sends one.
pub fn verdict_of(ev: &KeyEvent) -> Option<Verdict> {
    if ev.key != Key::Enter || !ev.mods.cmd {
        return None;
    }
    match (ev.mods.shift, ev.mods.alt) {
        (false, false) => Some(Verdict::Comment),
        (true, false) => Some(Verdict::Approve),
        (false, true) => Some(Verdict::RequestChanges),
        (true, true) => None,
    }
}

/// Whether `verdict` can be given now: a review needs something in it, and a request of mine
/// can only be commented on.
pub fn allowed(verdict: Verdict, idle: bool, said: bool, mine: bool) -> bool {
    idle && match verdict {
        Verdict::Comment => said,
        Verdict::RequestChanges => said && !mine,
        Verdict::Approve => !mine,
    }
}

/// Whether the review of `id` has anything in it to send as a comment or a request for changes.
fn said(s: &App, id: &str) -> bool {
    let Some(item) = s.store.item(id) else { return false };
    s.store.pending_count(item) > 0 || !s.draft_text(&crate::app::DraftKey::Summary(id.to_string())).trim().is_empty()
}

/// The verdict keys, from the summary box or from anywhere in the panel.
pub fn on_key(s: &mut App, id: &str, ev: &KeyEvent) -> bool {
    let Some(verdict) = verdict_of(ev) else { return false };
    let Some(item) = s.store.item(id) else { return false };
    let mine = s.store.is_mine(item);
    if allowed(verdict, s.store.busy.is_none(), said(s, id), mine) {
        s.submit_review(id, verdict);
    }
    true
}

/// Opens the place `entry` is at and puts the panel away, its summary kept for when it comes back.
fn open(s: &mut App, tx: &mut Tx, entry: &Entry) {
    s.review_panel = None;
    match entry.target() {
        Target::Line(thread) => super::go(s, tx, super::Jump::Line(thread)),
        Target::File(f) => super::go(s, tx, super::Jump::File(Some(f))),
        Target::Thread(thread) => super::go(s, tx, super::Jump::Thread(thread)),
    }
}

/// The list of held comments with the coverage line under it; none while nothing is held.
pub fn list(s: &App, p: &Pal, item: &MergeRequest, entries: &[Entry]) -> Option<El> {
    if entries.is_empty() {
        return None;
    }
    let idle = s.store.busy.is_none();
    let mut rows = col().key("review-outbox").role("list").label("Comments in your review").w_full().radius(8.0).border(1.0, p.line).clip_rounded(8.0);
    for (i, entry) in entries.iter().enumerate() {
        if i > 0 {
            rows = rows.child(rule(p));
        }
        // After a delete the keyboard goes to the row that takes its place, or the summary.
        let after = entries.get(i + 1).or_else(|| i.checked_sub(1).and_then(|j| entries.get(j))).map_or_else(|| SUMMARY.to_string(), |e| row_key(e.note));
        rows = rows.child(entry_row(s, p, item, entry, idle, after));
    }
    let mut c = col().w_full().gap(6.0).child(rows);
    if let Some(words) = coverage_of(s, item) {
        c = c.child(text(words).key("review-coverage").font(ui(12.0, 400.0)).color(p.secondary).wrap());
    }
    c = c.child(row().w_full().child(check_button(p, &item.id, entries.len())).child(el().grow(1.0)));
    Some(c)
}

fn entry_row(s: &App, p: &Pal, item: &MergeRequest, entry: &Entry, idle: bool, after: String) -> El {
    let _ = s;
    let mut place = row().w_full().gap(6.0).center_y();
    match &entry.path {
        Some(path) => {
            let at = entry.line.clone().unwrap_or_default();
            place = place
                .child(icon(&I::DOC_ARROW, 11.0).color(p.secondary))
                .child(text(format!("{path}{at}")).font(mono(12.0, 400.0)).color(p.text).single_line().truncate().shrink().min_w(0.0));
        }
        None => place = place.child(text("On the request").font(ui(12.0, 500.0)).color(p.text).single_line()),
    }
    if entry.stale {
        place = place
            .child(el().grow(1.0))
            .child(chip(p, None, "Line changed", p.secondary, None, false).help("The line this was left on is no longer in the diff"));
    }
    let face = col().w_full().gap(3.0).child(place).child(text(entry.excerpt.clone()).font(ui(13.0, 400.0)).color(p.secondary).wrap().max_lines(2).w_full());
    let go = {
        let entry = entry.clone();
        move |s: &mut App, tx: &mut Tx| open(s, tx, &entry)
    };
    let main = reach_within(p, col().key(row_key(entry.note)).role("button").label(entry.said()).grow(1.0).shrink().min_w(0.0).px(12.0).py(9.0).child(face))
        .hover(p.hover)
        .on_press(go);
    let edit = {
        let (id, entry) = (item.id.clone(), entry.clone());
        ChromeButton::new(format!("outbox-edit-{}", entry.note), "Edit")
            .icon(&I::PENCIL_SQUARE, 13.0)
            .enabled(idle)
            .build(p)
            .label("Edit this comment")
            .on_press(move |s: &mut App, tx: &mut Tx| {
                let Some(note) = s.pending_note(&id, entry.note) else { return };
                open(s, tx, &entry);
                s.edit_pending(&id, &note);
                super::focus_draft(s, tx, &crate::app::DraftKey::Edit(id.clone(), note.id));
            })
    };
    // As the Delete beside the comment: it asks nothing, since the comment was never sent.
    let delete = {
        let (it, note) = (item.clone(), entry.note);
        ChromeButton::new(format!("outbox-delete-{note}"), "Delete from Review").icon(&I::TRASH, 13.0).enabled(idle).build(p).on_press(
            move |s: &mut App, tx: &mut Tx| {
                let Some(held) = s.pending_note(&it.id, note) else { return };
                if s.store.busy.is_none() {
                    s.store.delete_draft(&it, &held);
                    tx.instant();
                    tx.focus_when_shown(after.clone(), false);
                }
            },
        )
    };
    row().w_full().center_y().pr(6.0).gap(2.0).child(main).child(edit).child(delete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::models::{Note, Person, Position};

    fn file(path: &str) -> FileDiff {
        FileDiff {
            old_path: path.into(),
            new_path: path.into(),
            diff: "@@ -1,3 +1,3 @@\n a\n-b\n+c\n d\n".into(),
            new_file: false,
            renamed_file: false,
            deleted_file: false,
            too_large: false,
            collapsed: false,
            generated_file: false,
            lines: vec![],
            added: 0,
            removed: 0,
            digest: 0,
        }
        .prepared()
    }

    fn held(id: i64, body: &str, position: Option<Position>) -> Discussion {
        Discussion {
            id: format!("d{id}"),
            individual_note: position.is_none(),
            notes: vec![Note {
                id,
                body: body.into(),
                author: Person::new("robin", "Robin"),
                created_at: crate::data::models::Date::default(),
                system: false,
                resolvable: None,
                resolved: None,
                position,
                pending: true,
                node_id: None,
            }],
            node_id: None,
        }
    }

    fn at(path: &str, line: i64) -> Option<Position> {
        Some(Position { new_path: Some(path.into()), old_path: Some(path.into()), new_line: Some(line), old_line: None, head_sha: None, line_range: None })
    }

    #[test]
    fn comments_follow_the_files_then_their_lines_and_the_request_comes_last() {
        let files = [file("a.rs"), file("b.rs")];
        let threads = [
            held(1, "whole", None),
            held(2, "b line 3", at("b.rs", 3)),
            held(3, "gone file", at("zzz.rs", 4)),
            held(4, "a line 3", at("a.rs", 3)),
            held(5, "a line 1", at("a.rs", 1)),
            held(6, "a stale", at("a.rs", 90)),
        ];
        let order: Vec<i64> = entries(&threads, None, &files).iter().map(|e| e.note).collect();
        assert_eq!(order, [5, 4, 6, 2, 3, 1]);
    }

    #[test]
    fn a_line_the_diff_no_longer_has_is_marked_and_goes_to_its_file() {
        let files = [file("a.rs")];
        let threads = [held(1, "ok", at("a.rs", 2)), held(2, "moved", at("a.rs", 90)), held(3, "gone", at("x.rs", 1)), held(4, "all", None)];
        let list = entries(&threads, None, &files);
        let by = |n| list.iter().find(|e| e.note == n).unwrap();
        assert!(!by(1).stale && by(1).placed);
        assert_eq!(by(1).target(), Target::Line("d1".into()));
        assert!(by(2).stale);
        assert_eq!(by(2).target(), Target::File(0));
        assert!(by(3).stale, "a file the diff doesn't have has no such line");
        assert_eq!(by(3).target(), Target::Thread("d3".into()));
        assert!(!by(4).stale && by(4).path.is_none());
        assert_eq!(by(4).target(), Target::Thread("d4".into()));
    }

    #[test]
    fn an_outdated_thread_is_stale_though_its_line_number_exists() {
        let files = [file("a.rs")];
        let mut position = at("a.rs", 2).unwrap();
        position.head_sha = Some("old".into());
        let threads = [held(1, "old version", Some(position))];
        assert!(entries(&threads, Some("new"), &files)[0].stale);
        assert!(!entries(&threads, Some("old"), &files)[0].stale);
    }

    #[test]
    fn only_held_comments_are_listed() {
        let mut posted = held(1, "sent", at("a.rs", 2));
        posted.notes[0].pending = false;
        assert!(entries(&[posted], None, &[file("a.rs")]).is_empty());
    }

    #[test]
    fn an_excerpt_is_the_first_two_lines_that_say_something() {
        assert_eq!(excerpt("\n  one \n\ntwo\nthree"), "one two");
        assert_eq!(excerpt(&"x".repeat(300)).chars().count(), 240);
    }

    #[test]
    fn coverage_says_what_was_viewed_hidden_and_unshown() {
        assert_eq!(coverage(16, 12, 3, 0).as_deref(), Some("12 of 16 files viewed · 3 hidden"));
        assert_eq!(coverage(1, 0, 0, 0).as_deref(), Some("0 of 1 file viewed"));
        assert_eq!(coverage(16, 16, 0, 1).as_deref(), Some("16 of 16 files viewed · 1 diff too large to show"));
        assert_eq!(coverage(9, 2, 1, 2).as_deref(), Some("2 of 9 files viewed · 1 hidden · 2 diffs too large to show"));
        assert_eq!(coverage(0, 0, 0, 0), None);
    }

    #[test]
    fn verdict_keys_need_cmd_and_return() {
        let key = |shift, alt, cmd| {
            let mut ev = KeyEvent::from(Key::Enter);
            ev.mods.cmd = cmd;
            ev.mods.shift = shift;
            ev.mods.alt = alt;
            verdict_of(&ev)
        };
        assert_eq!(key(false, false, true), Some(Verdict::Comment));
        assert_eq!(key(true, false, true), Some(Verdict::Approve));
        assert_eq!(key(false, true, true), Some(Verdict::RequestChanges));
        assert_eq!(key(true, true, true), None);
        assert_eq!(key(false, false, false), None, "a Return in the summary is a new line");
        assert_eq!(key(true, false, false), None);
        assert_eq!(verdict_of(&KeyEvent::from(Key::Text("a".into()))), None);
    }

    #[test]
    fn a_verdict_needs_what_it_needs() {
        assert!(!allowed(Verdict::Comment, true, false, false));
        assert!(allowed(Verdict::Comment, true, true, true));
        assert!(allowed(Verdict::Approve, true, false, false));
        assert!(!allowed(Verdict::Approve, true, true, true), "never on my own");
        assert!(!allowed(Verdict::RequestChanges, true, false, false));
        assert!(!allowed(Verdict::RequestChanges, true, true, true));
        assert!(!allowed(Verdict::Approve, false, true, false), "not while something is in flight");
    }
}
