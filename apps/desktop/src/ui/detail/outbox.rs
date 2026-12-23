//! What the review panel lets me reread before it goes out: every comment held in my review,
//! in the order Changes shows its files, how far through the files I've been, and the keys that
//! end the review. Nothing here blocks a verdict; it only tells.

use std::rc::Rc;

use rune::{El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};

use super::{filter, ranges};
use crate::app::App;
use crate::data::ask::review::{self, Held};
use crate::data::models::{Discussion, FileDiff, MergeRequest, Verdict};
use crate::data::store::Loadable;
use crate::ui::components::{ChromeButton, chip, reach_within, rule};
use crate::ui::icons as I;
use crate::ui::theme::{Pal, mono, ui};

/// The panel's width, and the tallest it grows before its list scrolls.
pub const WIDTH: f32 = 492.0;
pub const MAX_HEIGHT: f32 = 600.0;
/// The least of the list a short window leaves showing: a comment of one line.
const LIST_MIN: f32 = 56.0;
/// What the panel is made of besides its list and the lines of its summary, and a line of the
/// summary: what a short window has to leave room for.
const PANEL_REST: f32 = 280.0;
const SUMMARY_LINE: f32 = 17.0;
/// What the panel's note (why an approval wasn't sent) takes of that room when it's there:
/// three lines of it, and the gap over them.
pub const NOTE_ROOM: f32 = 62.0;

/// The most lines the summary grows to before it scrolls: eight where there's `room` under the
/// review button, fewer in a short window, so the panel's parts never run into one another, and
/// three at least. `listed` is whether comments are listed over it.
pub fn summary_lines(room: Option<f32>, listed: bool) -> usize {
    let Some(room) = room else { return 8 };
    let spare = room - PANEL_REST - if listed { LIST_MIN } else { 0.0 };
    ((spare / SUMMARY_LINE).floor().max(0.0) as usize).clamp(3, 8)
}

/// The keys that give `verdict`, for its button's tip.
pub fn keys_of(verdict: Verdict) -> Option<rune::Shortcut> {
    crate::ui::tips::keys(match verdict {
        Verdict::Comment => "mod+enter",
        Verdict::Approve => "mod+shift+enter",
        Verdict::RequestChanges => "mod+alt+enter",
    })
}

/// The key of `verdict`'s button in the panel.
pub fn verdict_key(verdict: Verdict) -> String {
    format!("verdict-{}", verdict.event())
}

/// One comment pending in my review, as the panel lists it.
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
    let tip = match count {
        1 => "Attach your pending comment to Ask. Nothing is sent.".to_string(),
        n => format!("Attach your {n} pending comments to Ask. Nothing is sent."),
    };
    // Its icon stands on the panel's text edge: the button's own padding hangs in the margin.
    ChromeButton::new("check-review", "Check My Review")
        .style(crate::ui::components::Chrome::Text)
        .icon(&I::SPARK, 13.0)
        .build(p)
        .ml(-10.0)
        .help(tip)
        .on_press(move |s: &mut App, tx: &mut Tx| check(s, tx, &id))
}

/// The first two lines of a comment's text that say something, run together: the row shows them
/// as far as it has room for.
pub fn excerpt(body: &str) -> String {
    let words: Vec<String> = body.lines().map(plain).filter(|l| !l.is_empty()).take(2).collect();
    let joined = words.join(" ");
    if joined.chars().count() > 240 { format!("{}…", joined.chars().take(239).collect::<String>().trim_end()) } else { joined }
}

/// A line of Markdown as its words alone: no backticks, emphasis marks, link targets, or the
/// mark a heading, quote or list item starts with. What's inside backticks is kept as written.
fn plain(line: &str) -> String {
    let mut rest = line.trim();
    loop {
        let cut = rest.trim_start_matches('#');
        let cut = if cut.len() < rest.len() && cut.starts_with(' ') { cut } else { rest };
        let cut = ["> ", "- ", "* ", "+ "].iter().find_map(|m| cut.strip_prefix(m)).unwrap_or(cut).trim_start();
        if cut.len() == rest.len() {
            break;
        }
        rest = cut;
    }
    let chars: Vec<char> = rest.chars().collect();
    let mut out = String::new();
    let (mut i, mut code) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        let spaced = |j: Option<usize>| j.and_then(|j| chars.get(j)).is_none_or(|c| c.is_whitespace());
        match c {
            '`' => code = !code,
            _ if code => out.push(c),
            // A star or two against a word is emphasis; one with space either side is a star.
            '*' if !(spaced(i.checked_sub(1)) && spaced(Some(i + 1))) => {}
            '~' if chars.get(i + 1) == Some(&'~') => i += 1,
            '_' if chars.get(i + 1) == Some(&'_') => i += 1,
            '!' if chars.get(i + 1) == Some(&'[') => {}
            '[' => match link(&chars[i..]) {
                Some((words, len)) => {
                    out.push_str(&plain(&words));
                    i += len - 1;
                }
                None => out.push(c),
            },
            _ => out.push(c),
        }
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of a link that starts `from` ("[words](target)"), and how many characters it takes.
fn link(from: &[char]) -> Option<(String, usize)> {
    let close = from.iter().position(|c| *c == ']')?;
    if from.get(close + 1) != Some(&'(') || from[1..close].contains(&'[') {
        return None;
    }
    let end = close + 1 + from[close + 1..].iter().position(|c| *c == ')')?;
    Some((from[1..close].iter().collect(), end + 1))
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

/// The height of a row's first line, where the comment is: the "Line changed" mark fits in it.
const PLACE_HEIGHT: f32 = 18.0;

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
    s.store.pending_count(item) > 0 || s.store.verdict_owed(item) || !s.draft_text(&crate::app::DraftKey::Summary(id.to_string())).trim().is_empty()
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
    let mut rows = col().key("review-outbox").role("list").label("Comments in your review").w_full();
    for (i, entry) in entries.iter().enumerate() {
        if i > 0 {
            rows = rows.child(rule(p));
        }
        // After a delete the keyboard goes to the row that takes its place, or the summary.
        let after = entries.get(i + 1).or_else(|| i.checked_sub(1).and_then(|j| entries.get(j))).map_or_else(|| SUMMARY.to_string(), |e| row_key(e.note));
        rows = rows.child(entry_row(s, p, item, entry, idle, after));
    }
    // Only the comments scroll: past what the panel has room for, the list gives way, down to a
    // row and a little of the next, and the rest of the panel stays put around it.
    let scroller = col().key("review-outbox-scroll").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).scroll_margin(8.0).child(rows);
    let boxed = col().w_full().shrink().min_h(LIST_MIN).radius(8.0).border(1.0, p.line).clip_rounded(8.0).child(scroller);
    // It gives way long before the summary under it does.
    let mut c = col().w_full().gap(6.0).shrink_by(1000.0).min_h(0.0).child(boxed);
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
                .child(text(format!("{path}{at}")).font(mono(12.0, 400.0)).color(p.secondary).single_line().truncate().shrink().min_w(0.0));
        }
        None => place = place.child(text("On the request").font(ui(12.0, 500.0)).color(p.secondary).single_line()),
    }
    if entry.stale {
        // As tall as the line it's on, so its row is no taller than the others.
        let mark = chip(p, None, "Line changed", p.secondary, None, false).h(PLACE_HEIGHT).px(6.0).radius(5.0);
        place = place.child(el().grow(1.0)).child(mark.help("The line this was left on is no longer in the diff"));
    }
    // What I wrote is what I'm rereading, so it has the ink; where it goes is the quieter line.
    let words = text(entry.excerpt.clone()).font(ui(13.0, 400.0)).color(p.text).wrap().max_lines(2).w_full();
    let face = col().w_full().gap(3.0).child(place.h(PLACE_HEIGHT)).child(words);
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
    row().w_full().center_y().pr(6.0).gap(2.0).child(main).child(row().gap(8.0).child(edit).child(delete))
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
    fn an_excerpt_is_words_without_their_markdown() {
        assert_eq!(excerpt("`written` counts rows, so rename it `rows_written`?"), "written counts rows, so rename it rows_written?");
        assert_eq!(excerpt("**Must** fix: see [the docs](https://example.com/a_b) and ~~not~~ *this*"), "Must fix: see the docs and not this");
        assert_eq!(excerpt("> quoted\n- an item\n"), "quoted an item");
        assert_eq!(excerpt("## A heading\n#42 is not one"), "A heading #42 is not one");
        assert_eq!(excerpt("2 * 3 stays, `*ptr` and `a__b` too, snake_case too"), "2 * 3 stays, *ptr and a__b too, snake_case too");
        assert_eq!(excerpt("an [unclosed bracket and a ![picture](x.png)"), "an [unclosed bracket and a picture");
    }

    #[test]
    fn the_summary_grows_to_fewer_lines_in_a_short_window() {
        assert_eq!(summary_lines(None, true), 8);
        assert_eq!(summary_lines(Some(700.0), true), 8);
        assert_eq!(summary_lines(Some(380.0), true), 3, "a window 480 points tall");
        assert_eq!(summary_lines(Some(440.0), true), 6);
        assert_eq!(summary_lines(Some(380.0), false), 5, "with no list over it there's more room");
        assert_eq!(summary_lines(Some(100.0), true), 3);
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

    /// The panel in a window, as `main` builds it, on a made-up scene.
    mod in_a_window {
        use std::sync::atomic::Ordering;

        use rune::{Env, Runtime};

        use crate::app::App;
        use crate::data::prefs::{self, Prefs};

        fn frames(rt: &mut Runtime<App>) {
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
        }

        fn window(scene: fn(&mut App), size: (f32, f32)) -> Runtime<App> {
            crate::HEADLESS.store(true, Ordering::Relaxed);
            prefs::set_ephemeral(Some(Prefs::default()));
            let mut rt = crate::window_app().headless_runtime(size, Env::new(true, 1.0));
            rt.update(|s, _| scene(s));
            frames(&mut rt);
            rt
        }

        /// Where the element keyed `key` is: its top and its bottom.
        fn span(rt: &Runtime<App>, key: &str) -> (f32, f32) {
            let found = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).unwrap_or_else(|| panic!("no element {key}"));
            (found.rect[1], found.rect[1] + found.rect[3])
        }

        /// However many comments are pending and however short the window, only the list gives
        /// way: the summary, the keys under it and the verdicts are whole and in the window.
        #[test]
        fn only_the_list_gives_way_in_a_short_window() {
            let _serial = crate::test_support::serial();
            let scenes: [(&str, fn(&mut App)); 3] =
                [("one", crate::scene_review_outbox_one), ("four", crate::scene_review_outbox), ("fifteen", crate::scene_review_outbox_many)];
            for (name, scene) in scenes {
                for size in [(1240.0, 820.0), (1000.0, 480.0), (760.0, 820.0)] {
                    let rt = window(scene, size);
                    let at = format!("{name} pending, in {size:?}");
                    let (panel, list, check) = (span(&rt, "review-panel"), span(&rt, "review-outbox-scroll"), span(&rt, "check-review"));
                    let (summary, keys, comment) = (span(&rt, "review-summary"), span(&rt, "review-keys"), span(&rt, "verdict-COMMENT"));
                    assert!(panel.1 <= size.1, "the panel is in the window: {at}");
                    assert!(list.1 - list.0 >= 50.0, "a comment shows: {at}");
                    assert!(list.1 <= check.0 && check.1 <= summary.0, "the list ends over its foot, and that over the summary: {at}");
                    assert!(summary.1 - summary.0 >= 60.0, "the summary has its three lines: {at}");
                    assert!(summary.1 <= keys.0 && keys.1 <= comment.0 && comment.1 <= panel.1, "the keys and the verdicts follow, whole: {at}");
                }
            }
        }

        /// The panel goes on saying why an approval wasn't sent, between its keys and its
        /// verdicts, and a short window still has the summary and the verdicts whole.
        #[test]
        fn the_panel_keeps_saying_why_an_approval_wasnt_sent() {
            let _serial = crate::test_support::serial();
            for size in [(1240.0, 820.0), (1000.0, 480.0)] {
                let rt = window(crate::scene_review_outbox_earlier, size);
                let (panel, summary, keys) = (span(&rt, "review-panel"), span(&rt, "review-summary"), span(&rt, "review-keys"));
                let (note, comment) = (span(&rt, "review-note"), span(&rt, "verdict-COMMENT"));
                assert!(keys.1 <= note.0 && note.1 <= comment.0 && comment.1 <= panel.1 && panel.1 <= size.1, "in {size:?}: {note:?} {comment:?} {panel:?}");
                assert!(summary.1 - summary.0 >= 60.0, "the summary has its three lines in {size:?}");
            }
        }

        /// Approve on the bar with comments pending opens the panel; pressed again with the panel
        /// open it isn't swallowed: the keyboard goes to the panel's own Approve.
        #[test]
        fn approve_with_the_panel_open_goes_to_the_panels_approve() {
            let _serial = crate::test_support::serial();
            let mut rt = window(crate::scene_to_review, (1240.0, 820.0));
            assert!(rt.state.review_panel.is_none());
            rt.update(|s, tx| crate::ui::actions::approve(s, tx));
            frames(&mut rt);
            assert!(rt.state.review_panel.is_some() && rt.find("review-panel").is_some(), "nothing is approved over pending comments: the panel opens");
            rt.update(|s, tx| crate::ui::actions::approve(s, tx));
            frames(&mut rt);
            assert!(rt.state.review_panel.is_some(), "the panel stays");
            let on = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
            assert_eq!(on(&rt).as_deref(), Some("verdict-APPROVE"));
            // The pointer on the bar's button would be a press outside the panel: with the
            // keyboard back in the summary, it does the same.
            rt.update(|_, tx| tx.focus_when_shown("review-summary", false));
            frames(&mut rt);
            assert_ne!(on(&rt).as_deref(), Some("verdict-APPROVE"));
            let at = rt.find("approve").expect("the bar's Approve");
            rt.pointer_down(at.0, at.1);
            rt.pointer_up(at.0, at.1);
            frames(&mut rt);
            assert!(rt.state.review_panel.is_some() && rt.state.store.busy.is_none(), "it neither closes the panel nor approves");
            assert_eq!(on(&rt).as_deref(), Some("verdict-APPROVE"));
        }

        /// Before a request's changes have loaded there's nothing read to approve: the bar's
        /// Approve and the panel's are switched off, still Tab stops, and a press sends nothing.
        #[test]
        fn approve_waits_for_the_changes_in_the_bar_and_in_the_panel() {
            let _serial = crate::test_support::serial();
            let mut rt = window(crate::scene_approve_waits, (1240.0, 820.0));
            let found = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).expect(key);
            let bar = found(&rt, "approve");
            assert!(bar.disabled && bar.focusable, "switched off, and still a Tab stop for its tip");
            let at = rt.find("approve").expect("the bar's Approve");
            rt.pointer_down(at.0, at.1);
            rt.pointer_up(at.0, at.1);
            frames(&mut rt);
            assert!(rt.state.store.busy.is_none() && rt.state.review_panel.is_none(), "a press does nothing");
            rt.update(|s, tx| crate::ui::actions::review(s, tx));
            frames(&mut rt);
            let (approve, comment) = (found(&rt, "verdict-APPROVE"), found(&rt, "verdict-REQUEST_CHANGES"));
            assert!(approve.disabled && approve.focusable, "the panel's Approve waits too");
            assert!(comment.disabled && !comment.focusable, "Request Changes is off for its own reason: nothing is said yet");
            // Once they're here, both approve.
            rt.update(|s, _| {
                let id = s.store.selected_id.clone().unwrap();
                s.store.diffs.insert(id, crate::data::store::Loadable::Loaded(Default::default()));
            });
            frames(&mut rt);
            assert!(!found(&rt, "approve").disabled && !found(&rt, "verdict-APPROVE").disabled);
        }

        /// On my own request the panel is there for pending comments. Once they've gone out and
        /// the summary hasn't, it's still there for the summary: the button to open it, the
        /// summary in its box, no list, and Comment to send it.
        #[test]
        fn my_own_request_keeps_its_panel_while_a_summary_waits() {
            let _serial = crate::test_support::serial();
            let mut rt = window(crate::scene_review_outbox_mine_summary, (1240.0, 820.0));
            let found = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting);
            assert!(rt.state.review_panel.is_some() && found(&rt, "review-panel").is_some(), "the panel stays open");
            assert!(found(&rt, "review-button").is_some(), "and its button is on the bar");
            assert!(found(&rt, "review-outbox").is_none(), "nothing is pending to list");
            let comment = found(&rt, "verdict-COMMENT").expect("Comment");
            assert!(!comment.disabled, "the summary is there to send");
            assert!(found(&rt, "verdict-APPROVE").is_none() && found(&rt, "verdict-REQUEST_CHANGES").is_none());
            assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("I’ll fix them before this merges"))));
            // Closed and opened again from the bar, it's the same. Emptied and closed, there's
            // nothing left to finish, and the button goes as it always has.
            rt.update(|s, tx| crate::ui::actions::review(s, tx));
            frames(&mut rt);
            assert!(rt.state.review_panel.is_none());
            rt.update(|s, tx| crate::ui::actions::review(s, tx));
            frames(&mut rt);
            assert!(found(&rt, "review-panel").is_some());
            rt.update(|s, tx| {
                let id = s.store.selected_id.clone().unwrap();
                s.drafts.remove(&crate::app::DraftKey::Summary(id));
                crate::ui::actions::review(s, tx);
            });
            frames(&mut rt);
            assert!(found(&rt, "review-button").is_none() && rt.state.review_panel.is_none());
        }

        /// On my own request with nothing pending, the summary is what keeps the review's
        /// button on the bar. Deleting its text to write another must not take the panel from
        /// under the caret: an open panel stays until it's closed.
        #[test]
        fn clearing_the_summary_to_rewrite_it_leaves_the_panel_and_the_caret() {
            let _serial = crate::test_support::serial();
            let mut rt = window(crate::scene_review_outbox_mine_summary, (1240.0, 820.0));
            let id = rt.state.store.selected_id.clone().unwrap();
            let summary = crate::app::DraftKey::Summary(id);
            let shown = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().any(|e| e.key.as_deref() == Some(key) && !e.exiting);
            rt.update(|_, tx| tx.focus_when_shown("review-summary", false));
            frames(&mut rt);
            // Select all of it and delete, as someone about to write it again does.
            rt.key(rune::KeyEvent { key: rune::Key::Text("a".into()), mods: rune::Mods { ctrl: true, ..Default::default() } });
            rt.key(rune::KeyEvent::from(rune::Key::Backspace));
            frames(&mut rt);
            assert_eq!(rt.state.draft_text(&summary), "", "the summary is empty");
            assert!(rt.state.review_panel.is_some() && shown(&rt, "review-panel"), "and the panel is still open");
            assert!(shown(&rt, "review-button"), "with the button it hangs from");
            // The caret never left the box: what's typed next is the new summary.
            for word in ["Fixed", " ", "both."] {
                rt.key(rune::KeyEvent::from(rune::Key::Text(word.into())));
            }
            frames(&mut rt);
            assert_eq!(rt.state.draft_text(&summary), "Fixed both.");
            rt.key(rune::KeyEvent::from(rune::Key::Enter));
            rt.key(rune::KeyEvent::from(rune::Key::Text("Thanks!".into())));
            frames(&mut rt);
            assert_eq!(rt.state.draft_text(&summary), "Fixed both.\nThanks!", "Return is a new line, and sends nothing");
            // Emptied again and the panel closed (Escape): now there's nothing to finish, and
            // the button goes, as it does on a request of mine with nothing pending or written.
            rt.key(rune::KeyEvent { key: rune::Key::Text("a".into()), mods: rune::Mods { ctrl: true, ..Default::default() } });
            rt.key(rune::KeyEvent::from(rune::Key::Backspace));
            frames(&mut rt);
            assert!(shown(&rt, "review-panel"));
            rt.key(rune::KeyEvent::from(rune::Key::Escape));
            frames(&mut rt);
            assert!(rt.state.review_panel.is_none() && !shown(&rt, "review-panel") && !shown(&rt, "review-button"));
        }

        /// On my own request there's nothing to approve or ask for: Comment is the only verdict.
        #[test]
        fn my_own_request_offers_only_comment() {
            let _serial = crate::test_support::serial();
            let rt = window(crate::scene_review_outbox_mine, (1240.0, 820.0));
            assert!(rt.find("review-panel").is_some() && rt.find("verdict-COMMENT").is_some());
            assert!(rt.find("verdict-APPROVE").is_none() && rt.find("verdict-REQUEST_CHANGES").is_none());
        }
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
