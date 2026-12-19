//! The places jumps left behind in each review. Kept only in this session.

use std::collections::VecDeque;

use super::*;
use crate::data::analysis;

const LIMIT: usize = 16;

#[derive(Default)]
pub(crate) struct State {
    scrolls: RefCell<HashMap<(String, Tab, bool), Rc<Cell<Scroll>>>>,
    past: HashMap<String, VecDeque<Place>>,
}

#[derive(Clone, Copy, Default)]
struct Scroll {
    offset: [f32; 2],
    user_turn: u64,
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
    pub(super) fn watch(&self, id: &str, tab: Tab, kit: bool) -> impl Fn(rune::ScrollPos) + 'static {
        let offset = self.scrolls.borrow_mut().entry((id.to_owned(), tab, kit)).or_default().clone();
        move |pos| {
            let mut scroll = offset.get();
            if scroll.offset != pos.offset && matches!(pos.source, rune::ScrollSource::Direct | rune::ScrollSource::Momentum) {
                scroll.user_turn += 1;
            }
            scroll.offset = pos.offset;
            offset.set(scroll);
        }
    }

    pub(super) fn user_turn(&self, id: &str, kit: bool) -> u64 {
        self.scrolls.borrow().get(&(id.to_owned(), Tab::Changes, kit)).map_or(0, |scroll| scroll.get().user_turn)
    }
}

pub(super) fn remember(s: &mut App) {
    let Some(item) = s.store.selected() else { return };
    let id = item.id.clone();
    let tab = s.tab(&id);
    let kit = tab == Tab::Changes && kit_diff::shows(s, item);
    let Some(offset) = s.review_history.scrolls.borrow().get(&(id.clone(), tab, kit)).map(|p| p.get().offset) else { return };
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
    if place.tab == Tab::Changes && commits::on() != place.commits {
        prefs::update(|p| p.commits_mode = place.commits);
    }
    s.store.scope = place.scope;
    go_untracked(s, tx, Jump::Tab(place.tab));
    let kit = s.store.selected().is_some_and(|item| place.tab == Tab::Changes && kit_diff::shows(s, item));
    let key = if kit { kit_diff::scroll_key(&id) } else { scroll_key(&id, place.tab) };
    let user_turn = s.review_history.user_turn(&id, kit);
    s.spies.entry(id).or_default().hunks.restore(place.hunk, user_turn);
    tx.scroll_to_instant(key, place.offset[0], place.offset[1]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Runtime};

    fn window(scene: fn(&mut App), kit: bool) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs { experimental_kit_diff: kit, experimental_find: true, ..Default::default() }));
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
        let key = if tab == Tab::Changes && kit_diff::shows(s, item) { kit_diff::scroll_key(&item.id) } else { scroll_key(&item.id, tab) };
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
    fn go_back_after_the_thread_link_and_thread_keys_in_either_renderer() {
        let _serial = crate::test_support::serial();
        for kit in [false, true] {
            let mut rt = window(crate::scene_discussion, kit);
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
                    let scroll = if kit { kit_diff::scroll_key(id) } else { scroll_key(id, Tab::Changes) };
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
    }

    #[test]
    fn go_back_after_since_your_review_and_an_outbox_row() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_since_review, false);
        let since = place(&rt);
        click(&mut rt, "since-reply");
        assert_ne!(place(&rt), since);
        back_to(&mut rt, since);
        let mut rt = window(crate::scene_review_outbox, false);
        let outbox = place(&rt);
        click(&mut rt, "outbox-22");
        assert!(rt.state.review_panel.is_none());
        back_to(&mut rt, outbox);
    }

    #[test]
    fn go_back_after_find_steps_to_a_match_and_keeps_only_sixteen_places() {
        let _serial = crate::test_support::serial();
        for kit in [false, true] {
            let mut rt = window(crate::scene_changes, kit);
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
                let scroll = if kit { kit_diff::scroll_key(id) } else { scroll_key(id, Tab::Changes) };
                tx.scroll_to_instant(scroll, 0.0, 0.0);
            });
            settle(&mut rt);
            let before = place(&rt);
            rt.update(|s, tx| {
                find::step(s, tx, true);
            });
            settle(&mut rt);
            assert_ne!(place(&rt), before, "Find stepped to a match below the viewport, kit={kit}");
            back_to(&mut rt, before);
            rt.update(|s, _| {
                let id = s.store.selected_id.clone().unwrap();
                let scroll = s.review_history.scrolls.borrow()[&(id.clone(), Tab::Changes, kit)].clone();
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
    }
}
