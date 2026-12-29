/// A file's place among those a view goes through, counted in the order it goes through them. Its
/// place in the request's own list is a bare `usize`, and the two only compare through an `Order`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Rank(usize);

#[derive(Default)]
pub(super) struct Order(Vec<Option<Rank>>);

impl Order {
    pub(super) fn of(order: &[usize]) -> Order {
        let mut ranks = vec![None; order.iter().max().map_or(0, |last| last + 1)];
        for (at, &f) in order.iter().enumerate() {
            ranks[f] = Some(Rank(at));
        }
        Order(ranks)
    }

    pub(super) fn rank(&self, f: usize) -> Option<Rank> {
        self.0.get(f).copied().flatten()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Arc;

    use rune::{Key, KeyEvent, Runtime};

    use super::super::diff_view::tests::{diff, frames, id, notes, window};
    use super::super::*;
    use crate::data::diff::DiffLine;

    const PATHS: [&str; 5] = ["src/a.rs", "src/b.test.ts", "src/c.rs", "src/d.png", "src/e.rs"];

    /// How far down the page to try from: the top, inside a file, near a file's end and its start.
    pub const PLACES: [f32; 5] = [10.0, 900.0, 1_900.0, 3_400.0, 5_100.0];

    /// Three hunks to a file, each of thirty lines, and a picture among them that has none.
    fn files() -> Vec<FileDiff> {
        let hunk = |from: usize| {
            let lines = (0..30).map(|at| if at % 5 == 0 { format!("+added {}\n", from + at) } else { format!(" line {}\n", from + at) });
            format!("@@ -{from},24 +{from},30 @@\n{}", lines.collect::<String>())
        };
        let mut files = crate::fixtures::filter_files(&PATHS);
        for (f, file) in files.iter_mut().enumerate().filter(|(_, file)| !file.path().ends_with(".png")) {
            file.diff = [1, 101, 201].map(hunk).concat();
            file.lines = DiffLine::parse(&file.diff);
            file.digest = f as i64;
        }
        (files[3].diff, files[3].lines) = (String::new(), Vec::new());
        files
    }

    fn scene(s: &mut App) {
        crate::scene_changes(s);
        fill(s);
    }

    fn fill(s: &mut App) {
        let id = s.store.selected_id.clone().unwrap();
        let files = files();
        let first = s.store.discussions[&id].value().unwrap()[0].clone();
        let threads = files.iter().filter(|file| !file.lines.is_empty()).flat_map(|file| [6, 116, 226].map(|line| (file.path().to_string(), line)));
        let threads = threads.enumerate().map(|(t, (path, line))| {
            let mut thread = first.clone();
            thread.id = format!("on-{t}");
            for note in &mut thread.notes {
                note.id += 1_000 * (t as i64 + 1);
                if let Some(position) = &mut note.position {
                    (position.new_path, position.new_line, position.old_line) = (Some(path.clone()), Some(line), None);
                }
            }
            thread
        });
        let threads = threads.collect();
        s.store.discussions.insert(id.clone(), Loadable::Loaded(Rc::new(threads)));
        s.store.diffs.insert(id, Loadable::Loaded(Arc::new(files)));
    }

    pub fn reading(s: &mut App) {
        scene(s);
        let id = s.store.selected_id.clone().unwrap();
        let request = s.store.accounts.values_mut().flat_map(|account| account.open.iter_mut()).find(|m| m.id == id).unwrap();
        request.description = "## Review guide\n- `src/d.png` — The new picture\n- `src/c.rs` — Start here\n- `src/e.rs` — Then this".into();
    }

    fn filtered(s: &mut App) {
        scene(s);
        prefs::update(|p| p.quick_filter_hidden = vec!["tests".into()]);
    }

    fn both(s: &mut App) {
        reading(s);
        prefs::update(|p| p.quick_filter_hidden = vec!["tests".into()]);
    }

    pub fn settle(rt: &mut Runtime<App>) {
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
    }

    /// Scrolls there as the wheel does, with no thread picked.
    pub fn scroll(rt: &mut Runtime<App>, y: f32) {
        let id = id(rt);
        rt.update(move |s, tx| {
            s.spies.get_mut(&id).unwrap().thread = Default::default();
            tx.blur();
            tx.scroll_to_instant(diff_view::scroll_key(&id), 0.0, y - 2.0);
        });
        settle(rt);
        rt.wheel(800.0, 600.0, -2.0);
        settle(rt);
    }

    fn key(rt: &mut Runtime<App>, key: &str) {
        rt.key(KeyEvent::from(Key::Text(key.into())));
        settle(rt);
    }

    #[test]
    fn n_and_p_go_to_the_nearest_thread_drawn_below_and_above_the_top_of_the_view() {
        let _serial = crate::test_support::serial();
        for (scene, mode, count) in [(filtered as fn(&mut App), DiffMode::Unified, 9), (reading, DiffMode::Inline, 12)] {
            let mut rt = window(scene);
            rt.update(move |_, _| prefs::update(|p| p.diff_mode = mode));
            frames(&mut rt);
            let row = |(e, side, line, note): (usize, _, u32, String)| (diff(&rt).row_of_line(e, side, line).unwrap(), note[1..].to_string());
            let drawn: Vec<(usize, String)> = notes(&rt).into_iter().map(row).collect();
            assert_eq!(drawn.len(), count);
            for y in PLACES {
                for (letter, down) in [("n", true), ("p", false)] {
                    scroll(&mut rt, y);
                    let top = diff(&rt).visible_rows().start;
                    let want = if down { drawn.iter().filter(|(r, _)| *r >= top).min() } else { drawn.iter().filter(|(r, _)| *r < top).max() };
                    key(&mut rt, letter);
                    assert_eq!(picked(&rt).as_ref(), want.map(|(_, thread)| thread), "{mode:?}, {letter} from row {top}, {y} points down");
                }
            }
        }
    }

    fn picked(rt: &Runtime<App>) -> Option<String> {
        rt.state.spies[&id(rt)].thread[0].as_ref().map(|picked| picked.what.clone())
    }

    #[test]
    fn n_and_p_leave_a_comparison_for_the_first_and_last_thread_of_all_changes() {
        let _serial = crate::test_support::serial();
        for down in [true, false] {
            let mut rt = window(|s| {
                crate::scene_comparison(s);
                fill(s);
                let item = s.store.selected().cloned().unwrap();
                let head = s.store.diff_refs[&item.id].head_sha.clone();
                let mut threads = s.store.discussions[&item.id].value().unwrap().as_ref().clone();
                for position in threads.iter_mut().flat_map(|thread| &mut thread.notes).filter_map(|note| note.position.as_mut()) {
                    position.head_sha = Some(head.clone());
                }
                s.store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(threads)));
                let all = files();
                s.store.set_viewed(true, &all[0], &item);
                let mut again = all[4].clone();
                again.digest += 100;
                s.store.set_viewed(true, &again, &item);
                s.store.scoped_files = Some(Loadable::Loaded(Arc::new(vec![all[2].clone(), all[0].clone()])));
            });
            assert!(rt.state.store.scoped(&id(&rt)));
            key(&mut rt, if down { "n" } else { "p" });
            frames(&mut rt);
            assert!(!rt.state.store.scoped(&id(&rt)));
            let files = diff(&rt).files().iter().map(|file| file.path()).collect::<Vec<_>>();
            assert_eq!(files, ["src/e.rs", "src/b.test.ts", "src/c.rs", "src/d.png", "src/a.rs"], "changed again first, viewed last");
            let end = if down { "on-9" } else { "on-2" };
            assert_eq!(picked(&rt).as_deref(), Some(end));
        }
    }

    #[test]
    fn the_next_open_thread_is_found_from_one_just_resolved() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            scene(s);
            let id = s.store.selected_id.clone().unwrap();
            let mut threads = s.store.discussions[&id].value().unwrap().as_ref().clone();
            for (t, line) in [6, 7, 8].into_iter().enumerate() {
                threads[t].notes.iter_mut().filter_map(|note| note.position.as_mut()).for_each(|position| position.new_line = Some(line));
            }
            s.store.discussions.insert(id, Loadable::Loaded(Rc::new(threads)));
        });
        rt.update(|s, tx| {
            step_thread(s, tx, true, true);
        });
        settle(&mut rt);
        rt.update(|s, tx| {
            step_thread(s, tx, true, true);
        });
        settle(&mut rt);
        assert_eq!(picked(&rt).as_deref(), Some("on-1"));
        rt.update(|s, tx| {
            let id = s.store.selected_id.clone().unwrap();
            let mut threads = s.store.discussions[&id].value().unwrap().as_ref().clone();
            threads[1].notes.iter_mut().for_each(|note| note.resolved = Some(true));
            s.store.discussions.insert(id, Loadable::Loaded(Rc::new(threads)));
            step_thread(s, tx, true, true);
        });
        assert_eq!(picked(&rt).as_deref(), Some("on-2"), "and not the one above it");
    }

    #[test]
    fn l_and_h_go_to_the_next_hunk_drawn_and_go_back_returns() {
        let _serial = crate::test_support::serial();
        let mut rt = window(both);
        let all = diff_view::tests::files(&rt);
        // Each hunk's row, the one its header is on, and its place among the request's files.
        let mut drawn = Vec::new();
        for (e, file) in diff(&rt).files().iter().enumerate() {
            let f = all.iter().position(|ours| ours.path() == file.path()).unwrap();
            let headers = all[f].lines.iter().enumerate().filter(|(_, line)| line.kind == LineKind::Hunk).map(|(l, _)| l);
            for (h, l) in headers.enumerate() {
                let at = patch_at(&all[f].lines[l + 1]);
                let row = diff(&rt).row_of_line(e, at.side, at.line).unwrap();
                drawn.push((row - usize::from(diff(&rt).hidden(e, h) != Some(0)), e, (f, l)));
            }
        }
        for y in PLACES {
            for (letter, down) in [("l", true), ("h", false)] {
                scroll(&mut rt, y);
                let top = diff(&rt).visible_rows().start;
                let under = diff(&rt).row_meta(top).unwrap().file;
                let on = drawn.iter().rfind(|(row, e, _)| *row <= top && *e == under).map_or(top, |(row, ..)| *row);
                let want = if down { drawn.iter().find(|(row, ..)| *row > on) } else { drawn.iter().rfind(|(row, ..)| *row < on) };
                let was = (hunks::current(&rt.state).ok(), rt.scroll_offset_f64(&diff_view::scroll_key(&id(&rt))).unwrap().1);
                key(&mut rt, letter);
                let Some((.., place)) = want else { continue };
                assert_eq!(hunks::current(&rt.state), Ok(*place), "{letter} from row {top}, {y} points down");
                rt.update(history::back);
                settle(&mut rt);
                assert_eq!((hunks::current(&rt.state).ok(), rt.scroll_offset_f64(&diff_view::scroll_key(&id(&rt))).unwrap().1), was);
            }
        }
    }

    fn patch_at(line: &DiffLine) -> rune_kit::diff::LineRef {
        crate::data::patch::at(line).unwrap()
    }

    #[test]
    fn j_and_k_go_to_the_next_file_drawn() {
        let _serial = crate::test_support::serial();
        let mut rt = window(both);
        let all = diff_view::tests::files(&rt);
        for y in PLACES {
            for (letter, by) in [("j", 1), ("k", -1)] {
                scroll(&mut rt, y);
                let on = diff(&rt).row_meta(diff(&rt).visible_rows().start).unwrap().file;
                let Some(want) = on.checked_add_signed(by).and_then(|e| diff(&rt).files().get(e)).map(|file| file.path().to_string()) else { continue };
                key(&mut rt, letter);
                let spy = &rt.state.spies[&id(&rt)];
                assert_eq!(all[spy.aimed.or(spy.top).unwrap()].path(), want, "{letter} from file {on} of the view");
            }
        }
    }

    /// A comparison of `of`, by their places in the whole diff, over [`files`].
    fn compared(s: &mut App, of: &[usize]) {
        crate::scene_comparison(s);
        fill(s);
        let all = files();
        s.store.scoped_files = Some(Loadable::Loaded(Arc::new(of.iter().map(|&f| all[f].clone()).collect())));
    }

    /// The path of the file at the top of the view.
    fn at_top(rt: &Runtime<App>) -> String {
        let e = diff(rt).row_meta(diff(rt).visible_rows().start).unwrap().file;
        diff(rt).files()[e].path().to_string()
    }

    /// The path of the file that's marked, whose header is lit.
    fn marked(rt: &Runtime<App>) -> Option<String> {
        let s = &rt.state;
        let shown = s.store.review_files(&id(rt)).and_then(Loadable::value).unwrap();
        s.spies[&id(rt)].file.as_ref().map(|picked| shown[picked.what].path().to_string())
    }

    #[test]
    fn the_review_panel_goes_to_its_file_from_a_comparison_and_from_commits() {
        let _serial = crate::test_support::serial();
        for commits in [false, true] {
            let mut rt = window(|s| compared(s, &[2, 0]));
            rt.update(move |s, tx| {
                prefs::update(|p| p.commits_mode = commits);
                let id = s.store.selected_id.clone().unwrap();
                let mut thread = s.store.discussions[&id].value().unwrap()[0].clone();
                thread.notes.truncate(1);
                thread.notes[0].pending = true;
                if let Some(position) = &mut thread.notes[0].position {
                    (position.new_path, position.new_line) = (Some("src/b.test.ts".into()), Some(9_999));
                }
                let entry = outbox::entries(&[thread], None, &files()).remove(0);
                outbox::open(s, tx, &entry);
            });
            frames(&mut rt);
            assert_eq!(at_top(&rt), "src/b.test.ts", "from commits: {commits}");
            assert_eq!(marked(&rt).as_deref(), Some("src/b.test.ts"));
            rt.update(history::back);
            frames(&mut rt);
            assert_eq!((commits::on(), rt.state.store.scoped(&id(&rt))), (commits, !commits), "and back to where it was");
        }
    }

    #[test]
    fn go_back_into_a_comparison_leaves_no_file_marked_by_its_place_in_all_changes() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            compared(s, &[2, 0]);
            let mut short: Vec<FileDiff> = s.store.scoped_files.as_ref().and_then(Loadable::value).unwrap().as_ref().clone();
            for file in &mut short {
                file.lines.truncate(5);
            }
            s.store.scoped_files = Some(Loadable::Loaded(Arc::new(short)));
        });
        rt.update(|s, tx| {
            let jump = pick(s, &s.store.selected_id.clone().unwrap(), Tab::Changes, "on-3");
            go(s, tx, jump);
        });
        frames(&mut rt);
        assert_eq!(marked(&rt).as_deref(), Some("src/b.test.ts"));
        rt.update(history::back);
        frames(&mut rt);
        assert!(rt.state.store.scoped(&id(&rt)));
        assert_eq!(marked(&rt), None);
    }

    #[test]
    fn a_marked_file_stays_marked_when_a_push_adds_one_before_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(scene);
        rt.update(|s, tx| go(s, tx, Jump::File(Some(2))));
        frames(&mut rt);
        assert_eq!(marked(&rt).as_deref(), Some("src/c.rs"));
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let mut files = files();
            let mut added = files[0].clone();
            (added.old_path, added.new_path) = ("src/a0.rs".into(), "src/a0.rs".into());
            files.insert(0, added);
            s.store.diffs.insert(id, Loadable::Loaded(Arc::new(files)));
        });
        frames(&mut rt);
        assert_eq!((at_top(&rt).as_str(), marked(&rt).as_deref()), ("src/c.rs", Some("src/c.rs")));
        key(&mut rt, "j");
        assert_eq!(marked(&rt).as_deref(), Some("src/d.png"), "J goes on from it");
    }

    #[test]
    fn the_overview_counts_and_names_the_files_of_all_changes_during_a_comparison() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            compared(s, &[1, 2]);
            prefs::update(|p| p.quick_filter_hidden = vec!["tests".into()]);
            s.store.discussions.clear();
        });
        assert!(rt.state.store.scoped(&id(&rt)));
        rt.update(|s, tx| {
            let id = s.store.selected_id.clone().unwrap();
            s.store.viewed_files.remove(&id);
            s.store.accounts.values_mut().flat_map(|account| account.open.iter_mut()).find(|m| m.id == id).unwrap().description.clear();
            go(s, tx, Jump::Tab(Tab::Overview));
        });
        frames(&mut rt);
        let said = rt.elements().into_iter().filter_map(|e| e.text).find(|text| text.contains("hidden by"));
        assert_eq!(said.as_deref(), Some("Starts with src/a.rs  ·  1 hidden by the quick filter"));
    }

    #[test]
    fn v_in_a_comparison_goes_on_to_the_files_not_viewed_there() {
        let _serial = crate::test_support::serial();
        for reading_order in [true, false] {
            let mut rt = window(|s| compared(s, &[0, 2, 4]));
            rt.update(move |s, tx| {
                prefs::update(|p| p.reading_order = reading_order);
                let id = s.store.selected_id.clone().unwrap();
                s.store.viewed_files.remove(&id);
                s.store.scoped_marks.clear();
                let mut later: Vec<FileDiff> = s.store.review_files(&id).and_then(Loadable::value).unwrap().as_ref().clone();
                for file in &mut later {
                    file.digest += 1;
                }
                s.store.scoped_files = Some(Loadable::Loaded(Arc::new(later)));
                go(s, tx, Jump::File(Some(1)));
            });
            frames(&mut rt);
            let mut went = vec![marked(&rt)];
            for _ in 0..2 {
                key(&mut rt, "v");
                went.push(marked(&rt));
            }
            let went: Vec<&str> = went.iter().map(|path| path.as_deref().unwrap()).collect();
            assert_eq!(went, ["src/c.rs", "src/e.rs", "src/a.rs"], "reading order: {reading_order}");
            key(&mut rt, "v");
            let open: Vec<usize> = (0..3).filter(|&e| !diff(&rt).collapsed(e)).collect();
            assert_eq!((rt.state.store.scoped_marks.len(), open), (3, vec![]), "reading order: {reading_order}");
        }
    }

    #[test]
    fn n_out_of_a_comparison_starts_with_the_first_file_of_all_changes_viewed_there_or_not() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| compared(s, &[0, 2]));
        rt.update(|s, tx| {
            let id = s.store.selected_id.clone().unwrap();
            s.store.accounts.values_mut().flat_map(|account| account.open.iter_mut()).find(|m| m.id == id).unwrap().description.clear();
            let item = s.store.item(&id).unwrap().clone();
            s.store.viewed_files.remove(&id);
            s.store.scoped_marks.clear();
            s.store.set_viewed(true, &files()[0], &item);
            s.spies.remove(&id);
            tx.blur();
        });
        frames(&mut rt);
        assert!(rt.state.store.scoped(&id(&rt)));
        key(&mut rt, "n");
        frames(&mut rt);
        assert!(!rt.state.store.scoped(&id(&rt)), "a thread is on All Changes");
        assert_eq!(picked(&rt).as_deref(), Some("on-0"));
    }

    #[test]
    fn a_folder_in_a_comparison_counts_the_files_viewed_there() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            compared(s, &[0]);
            prefs::update(|p| p.reading_order = false);
            let paths: Vec<String> = (0..9).map(|n| format!("src/{n}.rs")).collect();
            let files = crate::fixtures::filter_files(&paths.iter().map(String::as_str).collect::<Vec<_>>());
            s.store.viewed_files.clear();
            s.store.scoped_marks = files[..4].iter().map(FileDiff::id).collect();
            s.store.scoped_files = Some(Loadable::Loaded(Arc::new(files)));
        });
        frames(&mut rt);
        let folder = rt.elements().into_iter().filter_map(|e| e.label).find(|label| label.starts_with("src/,"));
        assert_eq!(folder.as_deref(), Some("src/, 4 of 9 viewed"));
    }

    #[test]
    fn what_stands_under_a_header_comes_and_goes_without_moving_the_row_after_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(reading);
        rt.enable_key_warnings();
        rt.update(|s, tx| go(s, tx, Jump::File(Some(2))));
        frames(&mut rt);
        assert!(rt.elements().into_iter().any(|e| e.text.as_deref() == Some("Start here")), "the author's note on it");
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let request = s.store.accounts.values_mut().flat_map(|account| account.open.iter_mut()).find(|m| m.id == id).unwrap();
            request.description = request.description.replace(" — Start here", "");
        });
        frames(&mut rt);
        assert!(!rt.elements().into_iter().any(|e| e.text.as_deref() == Some("Start here")));
        assert_eq!(rt.key_warnings().unwrap_or_default(), &[] as &[String]);
    }
}
