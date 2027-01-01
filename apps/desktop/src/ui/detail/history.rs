use std::collections::VecDeque;

use super::*;
use crate::data::analysis;

const LIMIT: usize = 16;
pub(super) const ANCHORS: usize = 16;

#[derive(Default)]
pub(crate) struct State {
    scrolls: RefCell<HashMap<(String, Tab), Rc<Cell<Scroll>>>>,
    past: HashMap<String, VecDeque<Place>>,
    showing: Option<String>,
    left: HashMap<(String, Tab), Left>,
}

struct Left {
    row: LeftAt,
    top: f64,
    /// The reader's scrolls in the tab when it came back on screen.
    seen: Option<u64>,
}

enum LeftAt {
    Row(String),
    Diff(diff_view::Spot),
}

#[derive(Clone, Copy, Default)]
struct Scroll {
    offset: [f32; 2],
    user_turn: u64,
    /// Where a key that may scroll found it, until the frame that shows whether it did.
    keyed: Option<[f32; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    tab: Tab,
    offset: [f32; 2],
    commits: bool,
    scope: Option<analysis::Range>,
    hunk: Option<hunks::Place>,
}

impl State {
    pub(super) fn watch(&self, id: &str, tab: Tab) -> impl Fn(rune::ScrollPos) + 'static {
        let offset = self.scrolls.borrow_mut().entry((id.to_owned(), tab)).or_default().clone();
        move |pos| {
            let mut scroll = offset.get();
            if scroll.offset != pos.offset && matches!(pos.source, rune::ScrollSource::Direct | rune::ScrollSource::Momentum) {
                scroll.user_turn += 1;
            }
            scroll.offset = pos.offset;
            offset.set(scroll);
        }
    }

    /// Counts a key that moves the diff's cursor as the reader's turn if the view scrolls after it, which Rune
    /// reports as the app's scroll.
    pub(super) fn keyed(&self, id: &str, tx: &mut Tx) {
        let at = self.scrolls.borrow_mut().entry((id.to_owned(), Tab::Changes)).or_default().clone();
        let scroll = at.get();
        at.set(Scroll { keyed: scroll.keyed.or(Some(scroll.offset)), ..scroll });
        // Asks for no highlights: it's the read that comes after the frame has scrolled.
        tx.read_highlights_after_layout(diff_view::scroll_key(id), [""; 0], move |_: &mut App, _, tx| {
            tx.live_only();
            let mut scroll = at.get();
            if scroll.keyed.take().is_some_and(|from| from != scroll.offset) {
                scroll.user_turn += 1;
            }
            at.set(scroll);
        });
    }

    pub(super) fn user_turn(&self, id: &str) -> u64 {
        self.turn_in(&(id.to_owned(), Tab::Changes))
    }

    fn turn_in(&self, tab: &(String, Tab)) -> u64 {
        self.scrolls.borrow().get(tab).map_or(0, |scroll| scroll.get().user_turn)
    }

    pub(super) fn waits(&self, id: &str, tab: Tab) -> bool {
        self.left.contains_key(&(id.to_owned(), tab))
    }

    fn leave(&mut self, id: String, tab: Tab, row: LeftAt, top: f64) {
        self.left.insert((id, tab), Left { row, top, seen: None });
    }
}

/// Reads where each tab of the request now going off screen is, while its rows are still there to ask.
pub(crate) fn follow(s: &mut App, tx: &mut Tx) {
    let closed = std::mem::take(&mut s.store.closed);
    let history = &mut s.review_history;
    history.left.retain(|(id, _), _| !closed.contains(id));
    if history.showing == s.store.selected_id {
        return;
    }
    let was = std::mem::replace(&mut history.showing, s.store.selected_id.clone());
    let Some(id) = was.filter(|id| !closed.contains(id)) else { return };
    for tab in Tab::ALL {
        if let Some(left) = s.review_history.left.get_mut(&(id.clone(), tab)) {
            left.seen = None;
            continue;
        }
        if tab == Tab::Changes {
            diff_view::read_spot(s, tx, &id, |s, id, spot, top| s.review_history.leave(id, Tab::Changes, LeftAt::Diff(spot), top));
            continue;
        }
        let id = id.clone();
        tx.read_anchors(format!("{}/{}", scroll_key(&id, tab), tab.list_key()), ANCHORS, move |s: &mut App, rows, tx| {
            tx.live_only();
            let row = rows.iter().find(|row| row.viewport_relative_start() >= 0.0).or(rows.first());
            if let Some(row) = row {
                s.review_history.leave(id, tab, LeftAt::Row(row.key.clone()), row.viewport_relative_start());
            }
        });
    }
}

/// Puts the open tab where it was left, once what it shows is there.
pub(crate) fn land(s: &mut App, tx: &mut Tx) {
    let Some(id) = s.store.selected_id.clone().filter(|_| !s.review_history.left.is_empty()) else { return };
    let tab = s.tab(&id);
    let key = (id.clone(), tab);
    let turn = s.review_history.turn_in(&key);
    let Some(mut left) = s.review_history.left.remove(&key) else { return };
    let back = left.seen.is_none();
    if *left.seen.get_or_insert(turn) != turn {
        return;
    }
    let ready = match tab {
        Tab::Overview => {
            let read = s.store.offline || matches!(s.store.diffs.get(&id), Some(Loadable::Loaded(_) | Loadable::Failed(_)));
            read && !s.store.item(&id).is_some_and(|item| destination::jobs_loading(s, item))
        }
        Tab::Changes => matches!(&left.row, LeftAt::Diff(spot) if diff_view::unfold(s, tx, &id, spot)),
        Tab::Conversation => s.store.discussions.get(&id).is_some_and(|threads| threads.value().is_some()),
    };
    // The Overview has its first rows before the rest of it has loaded.
    if ready || (back && tab == Tab::Overview) {
        match &left.row {
            LeftAt::Row(row) => tx.scroll_key_to(format!("{}/{}/{row}", scroll_key(&id, tab), tab.list_key()), left.top as f32),
            LeftAt::Diff(spot) => diff_view::to_spot(s, tx, &id, spot, left.top as f32),
        }
    }
    if !ready {
        s.review_history.left.insert(key, left);
    }
}

pub(crate) fn let_go(s: &mut App, id: &str, tab: Tab) {
    // The next scroll is the jump's.
    if let Some(at) = s.review_history.scrolls.borrow().get(&(id.to_owned(), tab)) {
        at.set(Scroll { keyed: None, ..at.get() });
    }
    if s.windows.here().is_none() {
        s.review_history.left.remove(&(id.to_owned(), tab));
    }
}

pub(super) fn remember(s: &mut App) {
    let Some(item) = s.store.selected() else { return };
    let id = item.id.clone();
    let tab = s.tab(&id);
    let Some(offset) = s.review_history.scrolls.borrow().get(&(id.clone(), tab)).map(|p| p.get().offset) else { return };
    let place = Place {
        tab,
        offset,
        commits: tab == Tab::Changes && commits::on(),
        scope: s.store.scope.as_ref().filter(|scope| scope.id == id).cloned(),
        hunk: (tab == Tab::Changes).then(|| hunks::current(s).ok()).flatten(),
    };
    let past = s.review_history.past.entry(id).or_default();
    if past.back() == Some(&place) {
        return;
    }
    if past.len() == LIMIT {
        past.pop_front();
    }
    past.push_back(place);
}

pub(crate) fn unavailable(s: &App) -> Option<String> {
    let Some(id) = &s.store.selected_id else { return Some("Open a review first.".into()) };
    (!s.review_history.past.get(id).is_some_and(|past| !past.is_empty())).then(|| "No earlier place in this review.".into())
}

pub(crate) fn back(s: &mut App, tx: &mut Tx) {
    if let Some(reason) = unavailable(s) {
        return s.store.show(&reason);
    }
    let id = s.store.selected_id.clone().unwrap();
    let place = s.review_history.past.get_mut(&id).and_then(VecDeque::pop_back).unwrap();
    let was_commits = commits::on();
    if place.tab == Tab::Changes && was_commits != place.commits {
        prefs::update(|p| p.commits_mode = place.commits);
    }
    s.store.scope = place.scope;
    go_untracked(s, tx, Jump::Tab(place.tab));
    let_go(s, &id, place.tab);
    let key = if place.tab == Tab::Changes { diff_view::scroll_key(&id) } else { scroll_key(&id, place.tab) };
    if place.tab == Tab::Changes {
        if was_commits != place.commits {
            diff_view::invalidate_all(s, &id);
        } else {
            diff_view::invalidate(s, &id);
        }
    }
    let user_turn = s.review_history.user_turn(&id);
    s.spies.entry(id).or_default().hunks.restore(place.hunk, user_turn);
    tx.scroll_to_instant(key, place.offset[0], place.offset[1]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Runtime};

    fn window(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs { experimental_find: true, ..Default::default() }));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(move |s, _| scene(s));
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut Runtime<App>) {
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn place(rt: &Runtime<App>) -> (Tab, f32) {
        let s = &rt.state;
        let item = s.store.selected().unwrap();
        let tab = s.tab(&item.id);
        let key = if tab == Tab::Changes { diff_view::scroll_key(&item.id) } else { scroll_key(&item.id, tab) };
        (tab, rt.scroll_offset_f64(&key).unwrap_or_default().1 as f32)
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key) && e.rect[1] > 100.0 && e.rect[1] < 760.0)
            .unwrap_or_else(|| panic!("visible button {key}"))
            .rect;
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        settle(rt);
    }

    #[track_caller]
    fn back_to(rt: &mut Runtime<App>, before: (Tab, f32)) {
        assert_eq!(unavailable(&rt.state), None);
        rt.update(back);
        settle(rt);
        let after = place(rt);
        assert_eq!(after.0, before.0);
        assert!((after.1 - before.1).abs() < 1.0, "went back to {after:?}, expected {before:?}");
    }

    #[test]
    fn go_back_after_the_thread_link_and_thread_keys() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_discussion);
        let talk = place(&rt);
        click(&mut rt, "show-line");
        assert_eq!(place(&rt).0, Tab::Changes);
        back_to(&mut rt, talk);
        assert_eq!(unavailable(&rt.state).as_deref(), Some("No earlier place in this review."));
        rt.update(|s, tx| go(s, tx, Jump::Tab(Tab::Changes)));
        settle(&mut rt);
        for (key, y) in [("n", 0.0), ("p", 10_000.0)] {
            rt.update(move |s, tx| {
                let id = s.store.selected_id.as_deref().unwrap();
                let scroll = diff_view::scroll_key(id);
                tx.blur();
                tx.scroll_to_instant(scroll, 0.0, y);
            });
            settle(&mut rt);
            let changes = place(&rt);
            rt.key(KeyEvent::from(Key::Text(key.to_owned())));
            settle(&mut rt);
            back_to(&mut rt, changes);
        }
    }

    #[test]
    fn go_back_after_since_your_review_and_an_outbox_row() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_since_review);
        let since = place(&rt);
        click(&mut rt, "since-reply");
        assert_ne!(place(&rt), since);
        back_to(&mut rt, since);
        let mut rt = window(crate::scene_review_outbox);
        let outbox = place(&rt);
        click(&mut rt, "outbox-22");
        assert!(rt.state.review_panel.is_none());
        back_to(&mut rt, outbox);
    }

    #[test]
    fn go_back_after_find_steps_to_a_match_and_keeps_only_sixteen_places() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        rt.update(|s, tx| {
            find::open(s, tx);
        });
        settle(&mut rt);
        for c in "exportStatus".chars() {
            rt.key(KeyEvent::from(Key::Text(c.to_string())));
        }
        settle(&mut rt);
        rt.update(move |s, tx| {
            let id = s.store.selected_id.as_deref().unwrap();
            let scroll = diff_view::scroll_key(id);
            tx.scroll_to_instant(scroll, 0.0, 0.0);
        });
        settle(&mut rt);
        let before = place(&rt);
        rt.update(|s, tx| {
            find::step(s, tx, true);
        });
        settle(&mut rt);
        assert_ne!(place(&rt), before, "Find stepped to a match below the viewport");
        back_to(&mut rt, before);
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let scroll = s.review_history.scrolls.borrow()[&(id.clone(), Tab::Changes)].clone();
            for i in 0..20 {
                scroll.set(Scroll { offset: [0.0, i as f32], ..Scroll::default() });
                remember(s);
            }
            let past = &s.review_history.past[&id];
            assert_eq!(past.len(), LIMIT);
            assert_eq!(past.front().unwrap().offset[1], 4.0);
            assert_eq!(past.back().unwrap().offset[1], 19.0);
        });
    }

    /// Every row of the open tab in view, and where it is.
    fn rows(rt: &Runtime<App>) -> Vec<(String, [i32; 4])> {
        let (tab, _) = place(rt);
        let list = if tab == Tab::Changes { "/scroll/rows/".to_owned() } else { format!("/{}/", tab.list_key()) };
        let row = |e: rune::ElementInfo| {
            let (_, row) = e.path.split_once(&list)?;
            let in_view = e.rect[1] + e.rect[3] > 243.0 && e.rect[1] < 800.0;
            (in_view && !row.contains('/')).then(|| (row.to_owned(), e.rect.map(|n| n.round() as i32)))
        };
        let rows: Vec<_> = rt.elements().into_iter().filter_map(row).collect();
        assert!(!rows.is_empty(), "{tab:?} shows nothing");
        rows
    }

    fn scroll_to(rt: &mut Runtime<App>, y: f32) {
        rt.update(move |s, tx| {
            let id = s.store.selected_id.as_deref().unwrap();
            let key = if s.tab(id) == Tab::Changes { diff_view::scroll_key(id) } else { scroll_key(id, s.tab(id)) };
            tx.scroll_to_instant(key, 0.0, y);
        });
        settle(rt);
    }

    fn select(rt: &mut Runtime<App>, id: &str) {
        let id = id.to_owned();
        rt.update(move |s, _| s.store.select(Some(id)));
        rt.frame(1.0 / 60.0);
    }

    /// Shows another request than `id` for a while.
    fn leave(rt: &mut Runtime<App>, id: &str) {
        let other = rt.state.store.visible_items().iter().map(|m| m.id.clone()).find(|other| other != id).unwrap();
        select(rt, &other);
        settle(rt);
    }

    /// How far down the window the line that says `code` is.
    #[track_caller]
    fn line(rt: &Runtime<App>, code: &str) -> f32 {
        let said = |e: &rune::ElementInfo| e.path.contains("/rows/df") && e.accessible_name.as_deref().is_some_and(|name| name.ends_with(code));
        let y = rt.elements().iter().find(|e| said(e)).map(|e| e.rect[1]);
        y.unwrap_or_else(|| panic!("{code:?} is out of view: {:?}", rows(rt)))
    }

    #[test]
    fn coming_back_to_a_review_shows_the_line_it_was_left_on_in_every_layout() {
        let _serial = crate::test_support::serial();
        const CODE: &str = "impl ExportJob {";
        const UNDER_HEADER: f32 = 285.0;
        for (mode, next) in [(DiffMode::Unified, DiffMode::Inline), (DiffMode::Inline, DiffMode::Split), (DiffMode::Split, DiffMode::Unified)] {
            let mut rt = window(crate::scene_changes);
            prefs::update(|p| p.diff_mode = mode);
            settle(&mut rt);
            let id = rt.state.store.selected_id.clone().unwrap();
            scroll_to(&mut rt, 500.0);
            let down = line(&rt, CODE) - UNDER_HEADER;
            scroll_to(&mut rt, 500.0 + down);
            let (was, at) = (rows(&rt), line(&rt, CODE));
            leave(&mut rt, &id);
            select(&mut rt, &id);
            assert_eq!(rows(&rt), was, "{mode:?}, in the first frame");
            settle(&mut rt);
            assert_eq!(rows(&rt), was, "{mode:?}");
            leave(&mut rt, &id);
            rt.update({
                let id = id.clone();
                move |s, _| {
                    let files = s.store.diffs[&id].value().unwrap().as_ref().clone();
                    s.store.diffs.insert(id.clone(), Loadable::Loaded(Rc::new(files)));
                    s.thread_folds.insert(format!("{id}|t1"), false);
                    prefs::update(|p| p.diff_mode = next);
                }
            });
            select(&mut rt, &id);
            assert_eq!(line(&rt, CODE), at, "{mode:?} to {next:?}, the diff read again and a thread over the line folded");
        }
        const UNFOLDED: &str = "pub fn resumable(&self) -> bool {";
        for mode in [DiffMode::Unified, DiffMode::Inline, DiffMode::Split] {
            let mut rt = window(crate::scene_diff_context);
            prefs::update(|p| p.diff_mode = mode);
            settle(&mut rt);
            let id = rt.state.store.selected_id.clone().unwrap();
            let (_, y) = place(&rt);
            let down = line(&rt, UNFOLDED) - UNDER_HEADER;
            scroll_to(&mut rt, y + down);
            let (was, at) = (rows(&rt), line(&rt, UNFOLDED));
            leave(&mut rt, &id);
            select(&mut rt, &id);
            assert_eq!(rows(&rt), was, "{mode:?}, a line unfolded between two hunks");
            leave(&mut rt, &id);
            let (files, text) = {
                let store = &mut rt.state.store;
                let text = store.file_texts.iter_mut().next().map(|(key, text)| (key.clone(), std::mem::replace(text, Loadable::Loading)));
                (store.diffs.insert(id.clone(), Loadable::Loading).unwrap(), text.unwrap())
            };
            select(&mut rt, &id);
            rt.pointer_down(149.0, 325.0);
            rt.pointer_up(149.0, 325.0);
            settle(&mut rt);
            assert_ne!(rt.state.store.selected_id, Some(id.clone()), "the press was on another request");
            rt.state.store.diffs.insert(id.clone(), files);
            select(&mut rt, &id);
            settle(&mut rt);
            rt.state.store.file_texts.insert(text.0, text.1);
            settle(&mut rt);
            assert_eq!(line(&rt, UNFOLDED), at, "{mode:?}, everything loaded again");
        }
    }

    #[test]
    fn coming_back_to_a_review_shows_the_overview_and_the_conversation_where_they_were_left() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_discussion);
        let mut left = Vec::new();
        for (tab, y) in [(Tab::Overview, 250.0), (Tab::Conversation, 420.0)] {
            rt.update(move |s, tx| go(s, tx, Jump::Tab(tab)));
            settle(&mut rt);
            scroll_to(&mut rt, y);
            assert_eq!(place(&rt), (tab, y));
            left.push((tab, rows(&rt)));
        }
        let id = rt.state.store.selected_id.clone().unwrap();
        leave(&mut rt, &id);
        select(&mut rt, &id);
        for (tab, was) in left.into_iter().rev() {
            rt.update(move |s, tx| go(s, tx, Jump::Tab(tab)));
            rt.frame(1.0 / 60.0);
            assert_eq!(rows(&rt), was, "{tab:?}");
        }
    }

    #[test]
    fn a_jump_asked_for_on_the_way_back_wins_over_where_the_review_was_left() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        rt.update(|s, tx| go(s, tx, Jump::File(Some(1))));
        settle(&mut rt);
        let file = rows(&rt);
        scroll_to(&mut rt, 300.0);
        let (id, was) = (rt.state.store.selected_id.clone().unwrap(), rows(&rt));
        leave(&mut rt, &id);
        select(&mut rt, &id);
        assert_eq!(rows(&rt), was, "with no jump");
        leave(&mut rt, &id);
        rt.update(move |s, tx| {
            s.store.select(Some(id));
            go(s, tx, Jump::File(Some(1)));
        });
        settle(&mut rt);
        assert_eq!(rows(&rt), file);
    }

    #[test]
    fn closing_a_reviews_tab_forgets_where_it_was_left() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        let top = rows(&rt);
        let id = rt.state.store.selected_id.clone().unwrap();
        for on_screen in [true, false] {
            scroll_to(&mut rt, 500.0);
            let [open, close] = [id.clone(), id.clone()];
            rt.update(move |s, _| s.store.open_tab(&open, true));
            let was = rows(&rt);
            leave(&mut rt, &id);
            select(&mut rt, &id);
            assert_eq!(rows(&rt), was, "with its tab open");
            if !on_screen {
                leave(&mut rt, &id);
            }
            rt.update(move |s, _| s.store.close_tab(&close));
            leave(&mut rt, &id);
            select(&mut rt, &id);
            settle(&mut rt);
            assert_eq!(rows(&rt), top, "closed on screen: {on_screen}");
        }
    }
}
