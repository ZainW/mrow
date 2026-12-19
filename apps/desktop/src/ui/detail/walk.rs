//! Tab through a review's page, past the rows that are built, and focus that outlives its row.
//!
//! A page is one virtual list: only the rows near the screen exist, and Rune's Tab walks the
//! controls that exist. So Tab from the last control built would go round to the window's header
//! (and ⇧Tab from the first, back up into the card's bar) though the page has more to stop at
//! further on: the next file's head, a long diff away. `watch` hears a Tab that left the page that
//! way and sends it on instead, to the next row with something to stop at, scrolled into view.
//! Which rows those are it reads from the rows the page was last drawn from, as the file list's
//! keys do; it names only rows sure to hold a stop, and one it leaves out costs an early trip
//! round the window, never a lost key.
//!
//! `fold_takes_focus` is for a row that goes from under the keyboard: a file folded while a
//! control among its lines had focus hands focus to its head.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use rune::{El, Key, KeyEvent, Tx};

use super::{LINE_ROOM, PAGE_ROWS, Placed, Row, Tab, commits, land, resolved, since, takes_replies, threads};
use crate::app::{App, DraftKey};
use crate::data::models::{Discussion, FileDiff};
use crate::data::store::Loadable;

/// A Tab pressed with focus in a page: the path of what had focus, which way it goes, and the
/// input it is (`stamp`), so that only focus leaving as that very key is handled reads it.
struct Leaving {
    from: String,
    back: bool,
    at: Stamp,
}

/// One piece of input, as a handler sees it: when it arrived (none in a headless run) and the
/// frame it's handled in. A later key, press or command has another.
type Stamp = (Option<rune::time::Instant>, u64);

fn stamp(tx: &Tx) -> Stamp {
    (tx.input_time(), tx.frame_id())
}

thread_local! {
    static LEAVING: RefCell<Option<Leaving>> = const { RefCell::new(None) };
}

/// The rows of a tab as the page last drew them, and what says which of them hold a stop.
struct Drawn {
    rows: Rc<Vec<Row>>,
    keys: Rc<Vec<String>>,
    /// The threads under the changes' lines; none in commit mode or a comparison, which show none.
    placed: Option<Rc<Placed>>,
    files: Rc<Vec<FileDiff>>,
    threads: Rc<Vec<Discussion>>,
    /// The line a comment is being written on: its file's id and its index.
    writing: Option<(String, usize)>,
    /// The threads (by id) folded to their row on the changes, which has one stop of its own.
    folded: HashSet<String>,
    /// What changed since my review, which puts a thread to go to on some rows of the file list.
    since: Option<Rc<crate::data::since::Since>>,
}

impl Drawn {
    /// None on the overview, whose few rows Rune's own Tab reaches, and before a page is drawn.
    fn now(s: &App, id: &str, tab: Tab) -> Option<Drawn> {
        let files = s.store.review_files(id).and_then(Loadable::value).cloned().unwrap_or_default();
        let threads = s.store.discussions.get(id).and_then(Loadable::value).cloned().unwrap_or_default();
        let writing = match &s.line_comment {
            Some(DraftKey::Line(on, file, line)) if on == id => Some((file.clone(), *line)),
            _ => None,
        };
        let threaded = !commits::on() && !s.store.scoped(id);
        let folded = match s.store.item(id) {
            Some(item) if threaded && tab == Tab::Changes => threads.iter().filter(|t| !threads::shows_open(s, item, t)).map(|t| t.id.clone()).collect(),
            _ => HashSet::new(),
        };
        PAGE_ROWS.with(|cache| {
            let cache = cache.borrow();
            let (_, page) = cache.as_ref().filter(|(inputs, _)| inputs.item == id)?;
            let (rows, keys, placed, since) = match tab {
                Tab::Changes => (page.rows.clone(), page.keys.clone(), threaded.then(|| page.placed.clone()), page.since.clone()),
                Tab::Conversation => (page.talk_rows.clone(), page.talk_keys.clone(), None, None),
                Tab::Overview => return None,
            };
            Some(Drawn { rows, keys, placed, files, threads, writing, folded, since })
        })
    }

    /// The lines a row of the changes shows, with its file.
    fn lines(&self, i: usize) -> Option<(usize, Vec<usize>)> {
        match &self.rows[i] {
            Row::Line(f, l) => Some((*f, vec![*l])),
            Row::Merged(f, old, new) => Some((*f, vec![*old, *new])),
            Row::Split(f, old, new) => Some((*f, old.iter().chain(new).copied().collect())),
            _ => None,
        }
    }

    /// The threads under row `i` of the changes, in the order they're drawn.
    fn under(&self, i: usize) -> Vec<&Discussion> {
        let (Some(placed), Some((f, lines))) = (&self.placed, self.lines(i)) else { return Vec::new() };
        let mut lines = lines;
        lines.dedup();
        lines.iter().flat_map(|&l| placed.on(f, l)).filter_map(|&t| self.threads.get(t)).collect()
    }

    /// Whether a comment is being written under row `i`.
    fn written(&self, i: usize) -> bool {
        let Some((f, lines)) = self.lines(i) else { return false };
        self.writing.as_ref().is_some_and(|(file, line)| lines.contains(line) && self.files.get(f).is_some_and(|d| d.id() == *file))
    }

    /// Whether Tab is sure of somewhere to stop in row `i`: a file's head (its fold and Viewed), a
    /// long file's "Show the diff", a thread (its Reply, or its comment box; a thread folded to
    /// its row is one stop whatever it takes), a comment being
    /// written, the end's comment box, the head of the file list or of a commit, a failed load's
    /// Try again.
    fn stops(&self, i: usize) -> bool {
        match &self.rows[i] {
            Row::SinceHead
            | Row::ListHead
            | Row::ModeBar
            | Row::CommitSection(_)
            | Row::Failed(_)
            | Row::FileHeader(_)
            | Row::Exports(_)
            | Row::Export(..)
            | Row::Composer => true,
            // A file's row in the list whose reason since my review is a thread to go to.
            Row::Entry(f) => self.files.get(*f).and_then(|file| since::of(self.since.as_deref(), file.path())).is_some_and(since::stops),
            Row::Notice(_, _, expands) => *expands,
            Row::Thread(t) => self.threads.get(*t).is_some_and(takes_replies),
            Row::Line(..) | Row::Merged(..) | Row::Split(..) => {
                self.written(i) || self.under(i).into_iter().any(|t| self.folded.contains(&t.id) || takes_replies(t))
            }
            _ => false,
        }
    }

    /// The row with a stop next after row `from`, or with `back` the last before it.
    fn onward(&self, from: usize, back: bool) -> Option<usize> {
        if back { (0..from).rev().find(|&i| self.stops(i)) } else { (from + 1..self.rows.len()).find(|&i| self.stops(i)) }
    }

    /// Where ⇧Tab comes into row `i`: its last stop, as (what it's in, its key), where that's
    /// known for sure. Elsewhere the row is entered at its first.
    fn last_stop(&self, s: &App, id: &str, i: usize) -> Option<(String, &'static str)> {
        let open = s.store.item(id).is_some_and(|item| item.is_open());
        let foot = |thread: &Discussion| {
            if self.folded.contains(&thread.id) {
                return Some((format!("thread-{}", thread.id), "fold"));
            }
            // A thread being replied to ends in its comment box's buttons, which come and go.
            let replying = s.replying.contains(&format!("{id}|{}", thread.id));
            let key = if resolved(thread).is_some() && open { "resolve" } else { "reply" };
            (takes_replies(thread) && !replying).then(|| (format!("thread-{}", thread.id), key))
        };
        match &self.rows[i] {
            Row::SinceHead => Some(("since-review".into(), "since-all")),
            Row::FileHeader(f) => Some((format!("file-{f}"), "viewed")),
            Row::Thread(t) => foot(self.threads.get(*t)?),
            Row::Line(..) | Row::Merged(..) | Row::Split(..) if !self.written(i) => foot(self.under(i).last()?),
            _ => None,
        }
    }
}

/// A key as Rune writes it in an element's path: itself, or `#!` and the key with its `%` and `/`
/// escaped when it holds either or could be read as a place (`#3`).
fn in_path(key: &str) -> String {
    if key.contains(['/', '%']) || key.starts_with('#') { format!("#!{}", key.replace('%', "%25").replace('/', "%2F")) } else { key.to_string() }
}

/// The row of `tab`'s list the element at `path` is in: its index among `keys`.
fn row_of(path: &str, tab: Tab, keys: &[String]) -> Option<usize> {
    let mut parts = path.split('/').skip_while(|part| *part != tab.list_key());
    let row = parts.nth(1)?;
    keys.iter().position(|key| in_path(key) == row)
}

/// Makes `view`, request `id`'s open `tab`, send a Tab on to rows that aren't built yet.
pub(super) fn watch(view: El, id: &str, tab: Tab) -> El {
    let id = id.to_string();
    view.on_key_preview(|_: &mut App, ev: &KeyEvent, tx: &mut Tx| {
        let tab = ev.key == Key::Tab && !ev.mods.ctrl && !ev.mods.alt && !ev.mods.cmd;
        let leaving = tx.focused_path().filter(|_| tab).map(|from| Leaving { from: from.to_string(), back: ev.mods.shift, at: stamp(tx) });
        LEAVING.with(|l| *l.borrow_mut() = leaving);
        false
    })
    .on_focus_within_change(move |s: &mut App, within: bool, tx: &mut Tx| {
        // Focus that leaves by a click, a command or a later key isn't this Tab's doing.
        let Some(leaving) = LEAVING.with(|l| l.borrow_mut().take()).filter(|leaving| !within && leaving.at == stamp(tx)) else { return };
        let Some(drawn) = Drawn::now(s, &id, tab) else { return };
        let Some(to) = row_of(&leaving.from, tab, &drawn.keys).and_then(|from| drawn.onward(from, leaving.back)) else { return };
        // At once, as Tab moves: the row comes up the page with the lines before it, and the
        // ring is on it once it's built.
        tx.instant();
        land(tx, tab, drawn.keys[to].clone(), LINE_ROOM);
        match drawn.last_stop(s, &id, to).filter(|_| leaving.back) {
            Some((within, key)) => tx.focus_when_shown_in(within, key, true),
            // The row's first control.
            None => tx.focus_when_shown_in(tab.list_key(), drawn.keys[to].clone(), true),
        }
    })
}

/// Before file `f` of request `id` folds, or its notice gives way to its lines: if the keyboard
/// is on a control among its rows (a thread's Reply, a comment being written, the notice itself),
/// it goes to the file's fold head, which stays. With the keyboard anywhere else, nothing.
pub(super) fn fold_takes_focus(s: &App, tx: &mut Tx, id: &str, f: usize) {
    let Some(path) = tx.focused_path().map(str::to_string) else { return };
    let Some(drawn) = Drawn::now(s, id, Tab::Changes) else { return };
    let Some(row) = row_of(&path, Tab::Changes, &drawn.keys) else { return };
    if drawn.rows[row] != Row::FileHeader(f) && drawn.rows[row].file() == Some(f) {
        tx.focus_in(format!("file-{f}"), "fold", tx.focus_visible());
    }
}

#[cfg(test)]
mod tests {
    use rune::{ElementInfo, Env, Mods, Runtime};

    use super::super::{Jump, go, pick_thread};
    use super::*;
    use crate::data::store::Viewed;
    use crate::ui::actions;

    /// The whole window on a made-up scene, with settings that are never saved.
    fn app(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt, 30);
        rt
    }

    fn frames(rt: &mut Runtime<App>, n: usize) {
        for _ in 0..n {
            rt.frame(1.0 / 60.0);
        }
    }

    fn key(rt: &mut Runtime<App>, key: Key, shift: bool) {
        rt.key(KeyEvent { key, mods: Mods { shift, ..Default::default() } });
        frames(rt, 3);
    }

    fn tab(rt: &mut Runtime<App>) {
        key(rt, Key::Tab, false);
    }

    fn back_tab(rt: &mut Runtime<App>) {
        key(rt, Key::Tab, true);
    }

    fn enter(rt: &mut Runtime<App>) {
        key(rt, Key::Enter, false);
    }

    fn space(rt: &mut Runtime<App>) {
        key(rt, Key::Text(" ".into()), false);
    }

    /// Puts the keyboard on `key` inside `within`, as Tab would.
    fn focus(rt: &mut Runtime<App>, within: &str, key: &str) {
        let (within, key) = (within.to_string(), key.to_string());
        rt.update(move |_, tx| tx.focus_in(within, key, true));
        frames(rt, 3);
    }

    /// What has the keyboard.
    fn at(rt: &Runtime<App>) -> ElementInfo {
        rt.elements().into_iter().find(|e| e.focused && !e.exiting).expect("something has focus")
    }

    /// The key of what has the keyboard, and whether `inside` is in its path.
    fn on(rt: &Runtime<App>, inside: &str) -> Option<String> {
        let e = at(rt);
        e.path.contains(inside).then(|| e.key.unwrap_or_default())
    }

    /// The element keyed `key` whose path has `inside` in it.
    fn find(rt: &Runtime<App>, inside: &str, key: &str) -> ElementInfo {
        let found = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && e.path.contains(inside) && e.rect[2] > 0.0);
        found.unwrap_or_else(|| panic!("no {key} in {inside}"))
    }

    /// Tab after Tab until it comes round: every stop, in order.
    fn walk(rt: &mut Runtime<App>) -> Vec<ElementInfo> {
        let mut stops: Vec<ElementInfo> = Vec::new();
        for _ in 0..120 {
            tab(rt);
            let stop = at(rt);
            if stops.first().is_some_and(|first| first.path == stop.path) {
                break;
            }
            stops.push(stop);
        }
        stops
    }

    /// The keys of `stops` from the first keyed `from` on.
    fn keys_from(stops: &[ElementInfo], from: &str) -> Vec<String> {
        stops.iter().map(|e| e.key.clone().unwrap_or_default()).skip_while(|key| key != from).collect()
    }

    /// Every stop says what it is and has a name: nothing Tab lands on is a mute box.
    fn all_named(stops: &[ElementInfo]) {
        for stop in stops {
            assert!(!stop.role.is_empty() && stop.role != "group", "{} has no role", stop.path);
            assert!(stop.accessible_name.as_deref().is_some_and(|name| !name.trim().is_empty()), "{} has no name", stop.path);
        }
    }

    #[test]
    fn tab_reads_the_changes_in_the_order_they_show() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_changes);
        let stops = walk(&mut rt);
        all_named(&stops);
        // The header and the sidebar come first, as on every tab (`components`' own walk).
        let keys: Vec<String> = stops.iter().map(|e| e.key.clone().unwrap_or_default()).collect();
        let place = |key: &str| keys.iter().position(|k| k == key).unwrap_or_else(|| panic!("Tab never reaches {key}: {keys:?}"));
        assert!(place("toggle-sidebar") < place("queue") && place("queue") < place("tab-1") && place("tab-1") < place("approve"), "{keys:?}");
        // Then the page: the file list is one stop, and under it each file's fold, Viewed and any
        // export disclosure. Threads on its lines follow: a comment's own buttons, Reply, Resolve,
        // and for a resolved thread, folded to its row, that row alone.
        let page = keys_from(&stops, "approve");
        let list: Vec<&String> = page.iter().filter(|k| k.starts_with("file-entry-") || k.starts_with("folder-")).collect();
        assert_eq!(list.len(), 1, "{page:?}");
        let files: Vec<&str> = page.iter().skip_while(|k| *k != list[0]).skip(1).map(String::as_str).collect();
        #[rustfmt::skip]
        assert_eq!(files, [
            "fold", "viewed", "exports-0-trigger", "edit-7", "delete-7", "edit-21", "delete-21", "reply", "resolve", "edit-22", "delete-22",
            "fold", "viewed", "fold",
            "fold", "viewed",
        ]);
        // No line of a diff is a stop, nor the comment button on one.
        assert!(stops.iter().all(|e| e.key.as_deref() != Some("comment") && e.key.as_deref() != Some("thread-mark") && !e.path.ends_with("/line")), "{keys:?}");
        let fold = stops.iter().find(|e| e.key.as_deref() == Some("fold")).unwrap();
        assert_eq!((fold.role, fold.expanded, fold.accessible_name.as_deref()), ("button", Some(true), Some("src/export/job.rs")));
        let viewed = stops.iter().find(|e| e.key.as_deref() == Some("viewed")).unwrap();
        assert_eq!((viewed.role, viewed.accessible_name.as_deref()), ("checkbox", Some("Viewed")));
    }

    #[test]
    fn a_return_visits_reasons_are_on_the_files_rows_and_a_threads_goes_to_the_thread() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_since_review);
        // The card is its one line: the files are named once, in the list under it.
        let said = |rt: &Runtime<App>, text: &str| rt.elements().iter().any(|e| e.text.as_deref() == Some(text));
        assert!(said(&rt, "3 files to revisit, 1 no longer in the diff; 1 viewed patch is unchanged."));
        assert!(rt.elements().iter().all(|e| !e.path.contains("since:") && !e.path.contains("since-more")));
        // A row says every reason its file has, the most pressing first, after its path.
        let rows: Vec<String> = rt.elements().into_iter().filter(|e| e.role == "treeitem").filter_map(|e| e.accessible_name).collect();
        assert_eq!(
            rows,
            [
                "src/export/job.rs, 4 exported, unseen reply, changed again, thread on older lines",
                "docs/exports.md, not marked viewed",
                "tests/export_retry.rs, new in the diff",
                "web/src/exports.ts",
            ]
        );
        // It writes two and counts the rest; that a file was never marked is the mark's to say.
        for written in ["Unseen reply", "Changed again", "1 more", "New in the diff"] {
            assert!(said(&rt, written), "{written} is on a row");
        }
        assert!(!said(&rt, "Thread on older lines") && !said(&rt, "Not marked viewed") && !said(&rt, "Changed"));
        // Tab stops once in the list, then at the one reason that goes somewhere: the reply.
        focus(&mut rt, "since-review", "since-all");
        let mut stops = Vec::new();
        for _ in 0..12 {
            tab(&mut rt);
            let stop = at(&rt);
            if stop.key.as_deref() == Some("fold") {
                break;
            }
            stops.push((stop.key.unwrap_or_default(), stop.role, stop.accessible_name.unwrap_or_default()));
        }
        let (key, role, name) = stops.last().unwrap();
        assert_eq!((key.as_str(), *role, name.as_str()), ("since-reply", "button", "Show thread: Unseen reply, src/export/job.rs"), "{stops:?}");
        assert_eq!(stops.iter().filter(|(key, ..)| key.starts_with("file-entry-")).count(), 1, "{stops:?}");
        // Return on it is its own, not the row's: the thread, where the row goes to the file.
        back_tab(&mut rt);
        assert_eq!(at(&rt).key.as_deref(), Some("since-reply"));
        enter(&mut rt);
        let id = rt.state.store.selected_id.clone().unwrap();
        assert_eq!(rt.state.tab(&id), Tab::Conversation);
        assert!(find(&rt, "thread-t1", "reply").rect[1] < 820.0, "the thread on older lines is in view");
    }

    #[test]
    fn the_hidden_files_line_counts_those_that_want_another_look() {
        let _serial = crate::test_support::serial();
        // Both tests are hidden, and both are new since my review.
        let rt = app(crate::scene_changes_stacked);
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("2 hidden · 2 new")));
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("4 files to revisit, 1 no longer in the diff; 1 viewed patch is unchanged.")));
    }

    #[test]
    fn a_press_on_a_rows_reason_goes_to_its_thread_and_on_its_name_to_the_file() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_since_review);
        let id = rt.state.store.selected_id.clone().unwrap();
        let press = |rt: &mut Runtime<App>, [x, y, w, h]: [f32; 4]| {
            let (x, y) = (x + w / 2.0, y + h / 2.0);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            frames(rt, 6);
        };
        let row = find(&rt, "changes-rows", "file-entry-0").rect;
        press(&mut rt, [row[0] + 30.0, row[1], 60.0, row[3]]);
        assert_eq!(rt.state.tab(&id), Tab::Changes, "the name goes to the file's diff");
        let spy = &rt.state.spies[&id];
        assert_eq!(spy.file.as_ref().map(|picked| picked.what).or(spy.aimed), Some(0));
        rt.update(|s, tx| go(s, tx, Jump::File(None)));
        frames(&mut rt, 6);
        let reason = find(&rt, "file-entry-0", "since-reply").rect;
        press(&mut rt, reason);
        assert_eq!(rt.state.tab(&id), Tab::Conversation, "the reason goes to the thread");
        assert!(find(&rt, "thread-t1", "reply").rect[1] < 820.0);
    }

    #[test]
    fn tab_reads_the_conversation_thread_by_thread_down_to_the_comment_box() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_discussion);
        let stops = walk(&mut rt);
        all_named(&stops);
        let page: Vec<String> = keys_from(&stops, "approve").into_iter().skip(1).collect();
        #[rustfmt::skip]
        assert_eq!(page, [
            "show-line", "edit-7", "delete-7", "edit-21", "delete-21", "reply", "resolve",
            "reply", "resolve",
            "show-line", "reply", "resolve",
            "show-line", "edit-22", "delete-22",
            "edit-23", "delete-23",
            "input",
        ]);
        let named = |key: &str| stops.iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.accessible_name.clone()).unwrap_or_default();
        assert_eq!(named("show-line"), "Show src/export/job.rs:28 in the changes");
        assert_eq!((named("reply"), named("resolve")), ("Reply".to_string(), "Resolve Thread".to_string()));
    }

    #[test]
    fn return_and_space_fold_a_file_and_mark_it_viewed_and_the_keyboard_stays() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_changes);
        let item = rt.state.store.selected().cloned().unwrap();
        let file = rt.state.store.diffs[&item.id].value().unwrap()[1].clone();
        focus(&mut rt, "file-1", "fold");
        assert_eq!((on(&rt, "file-1").as_deref(), at(&rt).expanded), (Some("fold"), Some(true)));
        enter(&mut rt);
        assert!(rt.state.is_collapsed(&item, &file.id()));
        assert_eq!((on(&rt, "file-1").as_deref(), at(&rt).expanded), (Some("fold"), Some(false)), "folded, with the keyboard still on its head");
        space(&mut rt);
        assert!(!rt.state.is_collapsed(&item, &file.id()));
        assert_eq!((on(&rt, "file-1").as_deref(), at(&rt).expanded), (Some("fold"), Some(true)));

        tab(&mut rt);
        assert_eq!(on(&rt, "file-1").as_deref(), Some("viewed"));
        enter(&mut rt);
        assert_eq!(rt.state.store.viewed(&file, &item), Viewed::Yes);
        assert!(rt.state.is_collapsed(&item, &file.id()), "a viewed file folds");
        assert_eq!(on(&rt, "file-1").as_deref(), Some("viewed"), "and the keyboard stays on the checkbox");
        space(&mut rt);
        assert_eq!(rt.state.store.viewed(&file, &item), Viewed::No);
        assert_eq!(on(&rt, "file-1").as_deref(), Some("viewed"));
    }

    /// Marks thread `id` of the selected request resolved or not, as the forge's answer would.
    fn settle(rt: &mut Runtime<App>, id: &str, done: bool) {
        rt.update(|s, _| {
            let item = s.store.selected_id.clone().unwrap();
            let mut threads = s.store.discussions[&item].value().unwrap().as_ref().clone();
            for note in threads.iter_mut().find(|t| t.id == id).unwrap().notes.iter_mut().filter(|n| n.resolvable == Some(true)) {
                note.resolved = Some(done);
            }
            s.store.discussions.insert(item, Loadable::Loaded(Rc::new(threads)));
        });
        frames(rt, 3);
    }

    #[test]
    fn return_and_space_resolve_a_thread_and_the_keyboard_stays_as_it_redraws() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_discussion);
        focus(&mut rt, "thread-t1", "resolve");
        assert_eq!((on(&rt, "conversation-rows").as_deref(), at(&rt).accessible_name.as_deref()), (Some("resolve"), Some("Resolve Thread")));
        enter(&mut rt);
        assert_eq!(rt.state.store.asked_resolved, [("t1".to_string(), true)]);
        settle(&mut rt, "t1", true);
        assert_eq!((on(&rt, "thread-t1").as_deref(), at(&rt).accessible_name.as_deref()), (Some("resolve"), Some("Unresolve Thread")));
        space(&mut rt);
        assert_eq!(rt.state.store.asked_resolved.last(), Some(&("t1".to_string(), false)));
        // Reply is the stop before it, and Return there opens the reply with the caret in it.
        back_tab(&mut rt);
        assert_eq!(on(&rt, "thread-t1").as_deref(), Some("reply"));
        enter(&mut rt);
        let id = rt.state.store.selected_id.clone().unwrap();
        assert!(rt.state.replying.contains(&format!("{id}|t1")));
        assert_eq!(at(&rt).role, "textbox");
    }

    #[test]
    fn return_on_a_threads_place_shows_its_line_and_on_the_branch_copies_it() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_discussion);
        let id = rt.state.store.selected_id.clone().unwrap();
        focus(&mut rt, "thread-t1", "show-line");
        assert_eq!(at(&rt).role, "button");
        enter(&mut rt);
        assert_eq!(rt.state.tab(&id), Tab::Changes);

        let mut rt = app(crate::scene_to_review);
        focus(&mut rt, "overview-rows", "branch");
        assert_eq!((at(&rt).role, at(&rt).accessible_name.as_deref()), ("button", Some("Copy branch name maya/batched-exports")));
        enter(&mut rt);
        assert_eq!(rt.state.store.toast.take().as_deref(), Some("Copied maya/batched-exports"));
        space(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some("Copied maya/batched-exports"));
        assert_eq!(on(&rt, "overview-rows").as_deref(), Some("branch"));
    }

    /// The changes, of two files too long to show until asked.
    fn long_files(s: &mut App) {
        crate::scene_changes(s);
        let id = s.store.selected_id.clone().unwrap();
        s.store.diffs.insert(id, Loadable::Loaded(Rc::new(crate::fixtures::big_diff(2, super::super::LARGE_FILE * 2 + 50))));
    }

    #[test]
    fn a_long_files_lines_are_asked_for_from_the_keyboard_which_goes_to_its_head() {
        let _serial = crate::test_support::serial();
        let mut rt = app(long_files);
        focus(&mut rt, "file-0", "viewed");
        tab(&mut rt);
        let notice = at(&rt);
        assert_eq!((notice.key.as_deref(), notice.role), (Some("show-diff"), "button"));
        assert!(notice.accessible_name.as_deref().is_some_and(|name| name.ends_with("Show the diff")), "{:?}", notice.accessible_name);
        enter(&mut rt);
        assert_eq!(rt.state.expanded_large.len(), 1);
        assert_eq!(on(&rt, "file-0").as_deref(), Some("fold"), "the notice went; the file's head has the keyboard");
    }

    #[test]
    fn a_file_folded_from_under_the_keyboard_hands_it_to_its_head() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_changes);
        // The reader is in the first file, with the keyboard on a thread under one of its lines.
        rt.update(|s, tx| go(s, tx, Jump::File(Some(0))));
        frames(&mut rt, 6);
        focus(&mut rt, "thread-t1", "reply");
        assert_eq!(on(&rt, "changes-rows/line:0:23").as_deref(), Some("reply"));
        // V marks the file viewed, which folds it: the thread goes, and its head has the keyboard.
        rt.key(KeyEvent::from(Key::Text("v".into())));
        frames(&mut rt, 6);
        let item = rt.state.store.selected().cloned().unwrap();
        let file = rt.state.store.diffs[&item.id].value().unwrap()[0].clone();
        assert!(rt.state.is_collapsed(&item, &file.id()));
        let head = at(&rt);
        assert_eq!((head.key.as_deref(), head.expanded, head.accessible_name.as_deref()), (Some("fold"), Some(false), Some("src/export/job.rs")));
    }

    #[test]
    fn e_resolves_the_thread_the_keys_are_on_and_says_when_it_cant() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_changes);
        let e = |rt: &mut Runtime<App>| {
            rt.update(|s, tx| assert!(actions::on_key(s, &KeyEvent::from(Key::Text("e".into())), tx)));
            frames(rt, 3);
        };
        let pick = |rt: &mut Runtime<App>, thread: &'static str| {
            rt.update(move |s, tx| {
                let jump = pick_thread(s, Tab::Changes, thread).expect("the thread is on a line");
                go(s, tx, jump);
            });
            frames(rt, 6);
        };
        let offered = |rt: &Runtime<App>| actions::listed(&rt.state).into_iter().find(|c| c.id == "resolve-thread").map(|c| c.title);
        let refused = |rt: &Runtime<App>| actions::unavailable(&rt.state).into_iter().find(|(title, _)| title.ends_with("Resolve Thread")).map(|(_, why)| why);

        // No thread picked: the palette leaves it out and says why, and the key says the same.
        assert_eq!((offered(&rt), refused(&rt).as_deref()), (None, Some("Press N to pick a thread to resolve.")));
        e(&mut rt);
        assert_eq!(rt.state.store.toast.take().as_deref(), Some("Press N to pick a thread to resolve."));
        assert!(rt.state.store.asked_resolved.is_empty());

        // An open thread resolves; a resolved one reopens, and the command says which.
        pick(&mut rt, "t1");
        assert_eq!((offered(&rt).as_deref(), refused(&rt)), (Some("Resolve Thread"), None));
        assert_eq!(actions::keys_for("resolve-thread").map(|keys| keys.to_string()).as_deref(), Some("e"));
        e(&mut rt);
        pick(&mut rt, "t4");
        assert_eq!(offered(&rt).as_deref(), Some("Unresolve Thread"));
        e(&mut rt);
        assert_eq!(rt.state.store.asked_resolved, [("t1".to_string(), true), ("t4".to_string(), false)]);
        assert_eq!(rt.state.store.toast, None);
        // Its button's tip is for the key, while the keys are on its thread.
        assert_eq!(find(&rt, "thread-t4", "resolve").help.as_deref(), Some("Unresolve Thread E"));
        assert_eq!(find(&rt, "thread-t1", "resolve").help, None);

        // A thread of my pending comment alone has nothing to resolve yet.
        pick(&mut rt, "draft-22");
        assert_eq!((offered(&rt), refused(&rt).as_deref()), (None, Some("This thread can’t be resolved.")));
        e(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some("This thread can’t be resolved."));
        assert_eq!(rt.state.store.asked_resolved.len(), 2);
    }

    #[test]
    fn tab_goes_on_to_rows_a_long_diff_hasnt_built_and_shift_tab_back() {
        let _serial = crate::test_support::serial();
        // Forty files of three hundred lines: the next file's head is never built with this one's.
        let mut rt = app(crate::scene_big_diff);
        focus(&mut rt, "file-0", "viewed");
        assert!(rt.elements().iter().all(|e| !e.path.contains("/file-1/")), "the second file isn't built yet");
        tab(&mut rt);
        assert_eq!(on(&rt, "/file-1/").as_deref(), Some("fold"), "not round to the window's header");
        let head = at(&rt);
        assert!(head.focus_visible && head.rect[1] > 80.0 && head.rect[1] < 400.0, "ringed and in view: {:?}", head.rect);
        tab(&mut rt);
        assert_eq!(on(&rt, "/file-1/").as_deref(), Some("viewed"));
        back_tab(&mut rt);
        back_tab(&mut rt);
        assert_eq!(on(&rt, "/file-0/").as_deref(), Some("viewed"), "⇧Tab comes back in at the row's last stop");

        // A Tab that stayed in the page leaves nothing behind for focus that moves by other means.
        tab(&mut rt);
        tab(&mut rt);
        assert_eq!(on(&rt, "/file-1/").as_deref(), Some("viewed"));
        rt.update(|_, tx| tx.focus("refresh", true));
        frames(&mut rt, 3);
        assert_eq!(at(&rt).key.as_deref(), Some("refresh"));

        // A thread under a line far down is a stop on the way, entered backwards at its last.
        rt.update(|s, tx| go(s, tx, Jump::File(Some(0))));
        frames(&mut rt, 6);
        focus(&mut rt, "file-0", "viewed");
        for _ in 0..25 {
            tab(&mut rt);
            if at(&rt).path.contains("thread-t3") {
                break;
            }
        }
        // It's resolved, so it starts folded: its one row is the stop.
        assert_eq!(on(&rt, "thread-t3").as_deref(), Some("fold"));
        tab(&mut rt);
        assert_eq!(on(&rt, "/file-12/").as_deref(), Some("fold"));
        back_tab(&mut rt);
        assert_eq!(on(&rt, "thread-t3").as_deref(), Some("fold"));

        // Past the last file there is nothing more to stop at: Tab leaves the page.
        rt.update(|s, tx| go(s, tx, Jump::File(Some(39))));
        frames(&mut rt, 6);
        focus(&mut rt, "file-39", "viewed");
        tab(&mut rt);
        assert_eq!(at(&rt).key.as_deref(), Some("toggle-sidebar"));
    }

    #[test]
    fn a_failed_load_offers_another_try_from_the_keyboard() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_load_failed);
        let again = find(&rt, "conversation-rows", "load-again");
        assert_eq!((again.role, again.focusable, again.accessible_name.as_deref()), ("button", true, Some("Try loading the conversation again")));
        focus(&mut rt, "conversation-rows", "load-again");
        enter(&mut rt);
        // Offline, as a headless run is, nothing is asked; the keyboard stays on the button.
        assert_eq!(on(&rt, "conversation-rows").as_deref(), Some("load-again"));

        let id = rt.state.store.selected_id.clone().unwrap();
        assert!(matches!(rt.state.store.discussions.get(&id), Some(Loadable::Failed(_))));
    }

    #[test]
    fn the_people_at_the_head_of_a_review_are_stops_while_their_cards_are_on() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_hover_person);
        let stops = walk(&mut rt);
        all_named(&stops);
        let people: Vec<(String, &str, String)> = stops
            .iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("hover-person-")))
            .map(|e| (e.key.clone().unwrap(), e.role, e.accessible_name.clone().unwrap()))
            .collect();
        let expected = [
            ("hover-person-asker", "Maya Lindqvist"),
            ("hover-person-reviewer-robin", "Robin Okafor, Not reviewed"),
            ("hover-person-reviewer-tomas.v", "Tomás Varga, Approved"),
        ];
        assert_eq!(people, expected.map(|(key, name)| (key.to_string(), "img", name.to_string())));
        // The keyboard resting on one opens their card.
        focus(&mut rt, "overview-rows", "hover-person-reviewer-robin");
        assert!(matches!(rt.state.hover.shown().map(|t| &t.subject), Some(crate::ui::hover::Subject::Person { person, .. }) if person.username == "robin"));

        // The faces down the threads stay the pointer's.
        let mut rt = app(|s| {
            crate::scene_hover_person(s);
            s.pending_jump = Some(Jump::Tab(Tab::Conversation));
        });
        let faces: Vec<ElementInfo> = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("hover-person-note-"))).collect();
        assert!(!faces.is_empty() && faces.iter().all(|e| !e.focusable));
        assert!(walk(&mut rt).iter().all(|e| !e.key.as_deref().is_some_and(|k| k.starts_with("hover-person-"))));

        // With the experiment off nobody's picture is a stop: there's no card to open.
        let mut rt = app(crate::scene_to_review);
        assert!(walk(&mut rt).iter().all(|e| e.role != "img"));
    }

    #[test]
    fn a_job_that_opens_on_the_forge_is_a_stop_like_one_with_a_log() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_pipeline);
        let stops = walk(&mut rt);
        all_named(&stops);
        let jobs: Vec<&str> = stops.iter().filter(|e| e.path.contains("/pipeline/")).filter_map(|e| e.accessible_name.as_deref()).collect();
        let at = |name: &str| jobs.iter().position(|j| *j == name).unwrap_or_else(|| panic!("Tab never reaches {name}: {jobs:?}"));
        assert!(at("Log of test:migrations (Running)") < at("Open deploy:review-app on GitLab"));
        assert!(at("Open deploy:review-app on GitLab") < at("Open deploy:staging on GitLab") && at("Open deploy:staging on GitLab") < at("Run deploy:staging"));
        let name = stops.iter().find(|e| e.accessible_name.as_deref() == Some("Open deploy:staging on GitLab")).unwrap();
        assert_eq!((name.role, name.key.as_deref()), ("button", Some("name")));
    }

    #[test]
    fn a_comment_box_opened_from_the_keyboard_has_the_caret_on_either_tab() {
        let _serial = crate::test_support::serial();
        // The first thread is on a line, so both tabs draw it: only the open one builds its box.
        for scene in [crate::scene_discussion as fn(&mut App), crate::scene_changes] {
            for (button, starts) in [("reply", "reply-"), ("edit-7", "revise-"), ("edit-21", "edit-")] {
                let mut rt = app(scene);
                focus(&mut rt, "thread-t1", button);
                enter(&mut rt);
                let field = at(&rt);
                // The box's key is its kind and the request's id; the buttons' own keys have no id in them.
                let boxes = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with(&format!("{starts}gitlab:")))).count();
                assert_eq!((field.role, boxes), ("textbox", 1), "{button}");
                assert!(field.path.contains("thread-t1") && field.path.contains(starts), "{button}: {}", field.path);
            }
        }
        // C and R, the keys for the same.
        let mut rt = app(crate::scene_talk_keys);
        rt.key(KeyEvent::from(Key::Text("r".into())));
        frames(&mut rt, 4);
        assert!(at(&rt).role == "textbox" && at(&rt).path.contains("thread-t4"));
        let mut rt = app(crate::scene_changes);
        rt.key(KeyEvent::from(Key::Text("c".into())));
        frames(&mut rt, 6);
        assert!(at(&rt).role == "textbox" && at(&rt).path.contains("conversation-rows/composer"));
    }

    #[test]
    fn deleting_a_comment_asks_with_the_keyboard_on_cancel_and_gives_it_back() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_discussion);
        focus(&mut rt, "thread-t1", "delete-7");
        enter(&mut rt);
        assert!(rt.state.confirm_delete.is_some());
        assert_eq!(on(&rt, "confirm-delete-7").as_deref(), Some("cancel"), "the safe answer, not Delete");
        key(&mut rt, Key::Escape, false);
        assert!(rt.state.confirm_delete.is_none());
        assert_eq!(on(&rt, "conversation-rows").as_deref(), Some("delete-7"));
        space(&mut rt);
        enter(&mut rt);
        assert!(rt.state.confirm_delete.is_none(), "Return on Cancel takes the question back");
        assert_eq!(on(&rt, "conversation-rows").as_deref(), Some("delete-7"));
    }

    /// The words of the tip on screen, its keycaps after them.
    fn tip(rt: &Runtime<App>) -> Option<String> {
        rt.help_tooltip().map(|(words, _)| words.to_string())
    }

    #[test]
    fn tab_down_a_long_diff_opens_no_tip_at_each_file_and_the_pointer_still_gets_vieweds() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_big_diff);
        focus(&mut rt, "file-0", "fold");
        // Head after head, some of them rows this module sent Tab on to: a ring, never a card.
        let mut heads = Vec::new();
        for _ in 0..9 {
            tab(&mut rt);
            frames(&mut rt, 40);
            heads.push(at(&rt).key.unwrap_or_default());
            assert_eq!(tip(&rt), None, "after {heads:?}");
        }
        assert_eq!(heads, ["viewed", "fold", "viewed", "fold", "viewed", "fold", "viewed", "fold", "viewed"]);
        for _ in 0..4 {
            back_tab(&mut rt);
            frames(&mut rt, 40);
            assert_eq!(tip(&rt), None);
        }
        // The pointer resting on Viewed is told what it does and the key for it, and a screen
        // reader the key, wherever the keyboard is.
        let viewed = at(&rt);
        assert_eq!(viewed.key.as_deref(), Some("viewed"));
        rt.pointer_move(viewed.rect[0] + viewed.rect[2] / 2.0, viewed.rect[1] + viewed.rect[3] / 2.0);
        frames(&mut rt, 45);
        assert_eq!(tip(&rt).as_deref(), Some("Mark as viewed and fold the file V"));
        let tree = rt.accessibility_tree();
        let heard = tree.nodes.iter().map(|(_, n)| n).find(|n| n.author_id() == Some("viewed")).expect("Viewed is in the tree");
        assert_eq!(heard.keyboard_shortcut(), Some("V"));
        // A press still lands on the checkbox under the tip's layer.
        rt.pointer_down(viewed.rect[0] + 10.0, viewed.rect[1] + 10.0);
        rt.pointer_up(viewed.rect[0] + 10.0, viewed.rect[1] + 10.0);
        frames(&mut rt, 4);
        assert_eq!(rt.state.collapsed.len(), 1, "marked viewed, which folds it");
    }

    #[test]
    fn a_threads_place_keeps_its_tip_for_the_pointer_and_resolve_names_e_on_the_picked_thread() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_discussion);
        // Thread after thread has a place: Tab to one opens nothing.
        focus(&mut rt, "thread-t1", "show-line");
        frames(&mut rt, 40);
        assert_eq!(tip(&rt), None);
        let place = at(&rt);
        rt.pointer_move(place.rect[0] + 200.0, place.rect[1] + place.rect[3] / 2.0);
        frames(&mut rt, 45);
        assert_eq!(tip(&rt).as_deref(), Some("Show this line in the changes"));
        rt.pointer_move(700.0, 816.0);
        // Resolve says its word on its face; only the thread the keys are on has a key to add.
        focus(&mut rt, "thread-t1", "resolve");
        frames(&mut rt, 40);
        assert_eq!(tip(&rt), None);
        rt.update(|s, tx| {
            let jump = pick_thread(s, Tab::Conversation, "t1").expect("the thread is there");
            go(s, tx, jump);
        });
        frames(&mut rt, 6);
        focus(&mut rt, "thread-t1", "reply");
        tab(&mut rt);
        frames(&mut rt, 40);
        assert_eq!((at(&rt).key.as_deref(), tip(&rt).as_deref()), (Some("resolve"), Some("Resolve Thread E")));
    }

    #[test]
    fn a_row_is_found_by_its_key_as_rune_writes_it_in_a_path() {
        let keys = ["files".to_string(), "file:src/a.rs→src/a.rs".to_string(), "line:0:3".to_string(), "file:100%.txt→100%.txt".to_string()];
        let at = |path: &str| row_of(path, Tab::Changes, &keys);
        assert_eq!(at("root/card/pages/#!changes-rows-gitlab:a%2Fb!1/changes-rows/#!file:src%2Fa.rs→src%2Fa.rs/#0/#0/file-0/viewed"), Some(1));
        assert_eq!(at("root/card/pages/x/changes-rows/line:0:3/#0/#0/#1/thread-t1/#8/resolve"), Some(2));
        assert_eq!(at("root/card/pages/x/changes-rows/#!file:100%25.txt→100%25.txt/#0/fold"), Some(3));
        assert_eq!(at("root/card/pages/x/changes-rows/files"), Some(0), "the row itself");
        assert_eq!(at("root/card/pages/x/changes-rows"), None, "the list is no row");
        assert_eq!(at("root/header/refresh"), None);
        assert_eq!(row_of("root/card/pages/x/changes-rows/line:0:3/reply", Tab::Conversation, &keys), None, "another tab's list");
    }
}
