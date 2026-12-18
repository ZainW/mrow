//! Memory given back when what it holds isn't on screen.
//!
//! Rune rests a window that has drawn nothing for ten seconds, or that's hidden or covered, and
//! by then has given back what its renderer and its own caches kept for frames to come. What Mrow
//! keeps beside them is every file it has coloured since launch (up to four hundred, with their
//! Inline and Split layouts) and the whole files a diff's gaps were read from. At rest, only the
//! requests on screen (the selected one, and any in a window of its own) keep their own: the others are coloured again when they're next drawn, in the
//! frame that draws them, so coming back to the window changes nothing in it.
//!
//! A request with a very large diff gives its share back as soon as it's left for another, and
//! Rune is asked to do the same with the rows and text it laid out for it, without waiting.
//!
//! Pictures stay: letting one go means fetching it from the forge again, which shows.

use std::collections::HashSet;

use rune::Tx;

use crate::app::App;
use crate::ui::diff;

/// A diff of this many lines or more is given back as it's left.
const LARGE: usize = 5_000;

/// The request last on screen.
#[derive(Default)]
pub struct Watch {
    showing: Option<String>,
}

/// `App::on_rest`: the window is idle, hidden or covered. Nothing drawn changes.
pub fn rest(s: &mut App, _: &mut Tx) -> bool {
    trim(s);
    crate::ui::detail::kit_diff::rest(s);
    false
}

/// Lets go of what's kept for requests that aren't on screen. How many entries went.
pub fn trim(s: &App) -> usize {
    let heads: Vec<&str> = on_screen(s).into_iter().filter_map(|id| s.store.diff_refs.get(id)).map(|refs| refs.head_sha.as_str()).collect();
    diff::forget_all_but(&showing(s), &heads)
}

/// The requests on screen: the selected one, and each in a review window of its own.
fn on_screen(s: &App) -> Vec<&str> {
    crate::ui::windows::on_screen(s)
}

/// The keys of every file the requests on screen can draw: their changes, those of a comparison
/// between two checkpoints, and each of their commits' own.
fn showing(s: &App) -> HashSet<String> {
    let mut keys = HashSet::new();
    for id in on_screen(s) {
        let lists = [s.store.diffs.get(id), s.store.review_files(id)];
        for files in lists.into_iter().flatten().filter_map(|l| l.value()) {
            keys.extend(files.iter().map(diff::file_key));
        }
        if let Some(set) = s.store.commits.get(id).and_then(|l| l.value()) {
            keys.extend(set.files.iter().map(diff::file_key));
        }
    }
    keys
}

/// How many lines the changes of `id` have, as far as they've loaded.
fn lines(s: &App, id: &str) -> usize {
    s.store.diffs.get(id).and_then(|l| l.value()).map_or(0, |files| files.iter().map(|f| f.lines.len()).sum())
}

/// Each poll, after everything that can move the selection: when a request with a very large
/// diff has just been left, gives back what was kept for it now.
pub fn follow(s: &mut App, tx: &mut Tx) {
    if s.rest.showing == s.store.selected_id {
        return;
    }
    let left = std::mem::replace(&mut s.rest.showing, s.store.selected_id.clone());
    let Some(left) = left else { return };
    // Still in a tab, it's a click away, and what's kept for it is why that click lands at once.
    // In a window of its own, it's still on screen.
    if s.store.tabs.contains(&left) || s.store.windowed.contains(&left) || lines(s, &left) < LARGE {
        return;
    }
    trim(s);
    tx.request_cold_trim();
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use rune::{Env, Runtime};

    use super::*;
    use crate::data::store::Loadable;
    use crate::ui::detail::{Jump, Tab};

    /// The window as `main` builds it on `scene`, on settings that are never saved.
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

    /// Selects the request after the selected one in the list, on its Changes tab, with a few
    /// files of its own to draw.
    fn next_request(rt: &mut Runtime<App>) -> String {
        let s = &rt.state;
        let at = s.store.visible_items().iter().position(|m| Some(&m.id) == s.store.selected_id.as_ref()).expect("one is selected");
        let next = s.store.visible_items()[at + 1].id.clone();
        rt.update({
            let next = next.clone();
            move |s, _| {
                s.store.diffs.insert(next.clone(), Loadable::Loaded(Rc::new(crate::fixtures::big_diff(3, 40))));
                s.store.select(Some(next));
                s.pending_jump = Some(Jump::Tab(Tab::Changes));
            }
        });
        frames(rt);
        next
    }

    #[test]
    fn at_rest_only_the_request_on_screen_keeps_its_colours() {
        let _serial = crate::test_support::serial();
        diff::forget_all_but(&HashSet::new(), &[]);
        let mut rt = window(crate::scene_changes);
        let first = diff::kept().0;
        assert!(first > 0, "the files on screen were coloured as they were drawn");
        next_request(&mut rt);
        let both = diff::kept().0;
        assert!(both > first, "and the next request's beside them: {both} after {first}");

        let on_screen = rt.find("rows").or(rt.find("changes")).is_some();
        rt.update(|s, tx| assert!(!rest(s, tx), "nothing on screen changes"));
        assert_eq!(both - diff::kept().0, first, "the request left behind gave its files back");
        assert_eq!(diff::kept().0, both - first, "and the one on screen kept its own");

        // Back at the window, it draws as it did, colouring nothing again.
        frames(&mut rt);
        assert_eq!(diff::kept().0, both - first);
        assert_eq!(rt.find("rows").or(rt.find("changes")).is_some(), on_screen);
        assert_eq!(trim(&rt.state), 0, "and resting again finds nothing to give back");
    }

    #[test]
    fn a_very_large_diff_is_given_back_as_its_left_unless_its_in_a_tab() {
        let _serial = crate::test_support::serial();
        diff::forget_all_but(&HashSet::new(), &[]);
        let mut rt = window(crate::scene_big_diff);
        let big = rt.state.store.selected_id.clone().expect("a request");
        assert!(lines(&rt.state, &big) >= LARGE, "{} lines", lines(&rt.state, &big));
        let coloured = diff::kept().0;
        assert!(coloured > 0);

        // In a tab, it's kept for the click back.
        rt.update({
            let big = big.clone();
            move |s, _| s.store.open_tab(&big, false)
        });
        let next = next_request(&mut rt);
        assert!(diff::kept().0 > coloured, "both are kept while the first is a tab away");

        // Back on it, out of its tab, and on to the next: its files go as it's left.
        rt.update({
            let big = big.clone();
            move |s, _| {
                s.store.select(Some(big.clone()));
                s.store.close_tab(&big);
                s.store.select(Some(big));
            }
        });
        frames(&mut rt);
        rt.update(move |s, _| s.store.select(Some(next)));
        frames(&mut rt);
        let keys = showing(&rt.state);
        assert!(!keys.is_empty());
        assert!(diff::kept().0 <= keys.len(), "only the request on screen has files kept: {} of {}", diff::kept().0, keys.len());
    }

    #[test]
    fn a_small_diff_is_kept_until_the_window_rests() {
        let _serial = crate::test_support::serial();
        diff::forget_all_but(&HashSet::new(), &[]);
        let mut rt = window(crate::scene_changes);
        let small = rt.state.store.selected_id.clone().expect("a request");
        assert!(lines(&rt.state, &small) < LARGE);
        let coloured = diff::kept().0;
        next_request(&mut rt);
        assert!(diff::kept().0 > coloured, "going back to it costs nothing");
    }

    #[test]
    fn a_requests_commits_count_as_on_screen() {
        let _serial = crate::test_support::serial();
        diff::forget_all_but(&HashSet::new(), &[]);
        let mut rt = window(crate::scene_commits_fresh);
        let keys = showing(&rt.state);
        let id = rt.state.store.selected_id.clone().expect("a request");
        let set = rt.state.store.commits.get(&id).and_then(|l| l.value()).cloned().expect("commits");
        assert!(!set.files.is_empty());
        for file in set.files.iter() {
            assert!(keys.contains(&diff::file_key(file)), "{}", file.new_path);
        }
        // So resting on the commits gives back none of what they've drawn.
        frames(&mut rt);
        let coloured = diff::kept().0;
        assert!(coloured > 0);
        trim(&rt.state);
        assert_eq!(diff::kept().0, coloured);
    }
}
