use rune::Tx;

use crate::app::App;
use crate::ui::detail::diff_view;

const LARGE: usize = 5_000;

#[derive(Default)]
pub struct Watch {
    showing: Option<String>,
}

pub fn rest(s: &mut App, _: &mut Tx) -> bool {
    diff_view::rest(s);
    false
}

fn lines(s: &App, id: &str) -> usize {
    s.store.diffs.get(id).and_then(|l| l.value()).map_or(0, |files| files.iter().map(|f| f.lines.len()).sum())
}

pub fn follow(s: &mut App, tx: &mut Tx) {
    if s.rest.showing == s.store.selected_id {
        return;
    }
    let left = std::mem::replace(&mut s.rest.showing, s.store.selected_id.clone());
    let Some(left) = left else { return };
    if s.store.tabs.contains(&left) || s.store.windowed.contains(&left) || lines(s, &left) < LARGE {
        return;
    }
    tx.request_cold_trim();
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rune::{Env, Runtime};

    use super::*;
    use crate::data::store::Loadable;
    use crate::ui::detail::{Jump, Tab};

    fn window(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(Default::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(move |s, _| scene(s));
        frames(&mut rt);
        rt
    }

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn next_request(rt: &mut Runtime<App>) -> String {
        let s = &rt.state;
        let at = s.store.visible_items().iter().position(|m| Some(&m.id) == s.store.selected_id.as_ref()).expect("one is selected");
        let next = s.store.visible_items()[at + 1].id.clone();
        rt.update({
            let next = next.clone();
            move |s, _| {
                s.store.diffs.insert(next.clone(), Loadable::Loaded(Arc::new(crate::fixtures::big_diff(3, 40))));
                s.store.select(Some(next));
                s.pending_jump = Some(Jump::Tab(Tab::Changes));
            }
        });
        frames(rt);
        next
    }

    #[test]
    fn the_request_left_behind_gives_its_diff_back_and_the_one_on_screen_keeps_its_own() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_big_diff);
        let first = rt.state.store.selected_id.clone().expect("a request");
        assert!(lines(&rt.state, &first) >= LARGE, "{} lines", lines(&rt.state, &first));
        assert!(rt.state.diff_view.of(&first).is_some_and(|diff| diff.row_count() > LARGE));
        let next = next_request(&mut rt);
        assert!(rt.state.diff_view.of(&first).is_none());
        rt.update(|s, tx| assert!(!rest(s, tx), "nothing on screen changes"));
        frames(&mut rt);
        assert!(rt.state.diff_view.of(&next).is_some_and(|diff| diff.row_count() > 0));
    }
}
