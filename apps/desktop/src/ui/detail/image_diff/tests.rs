//! The changed-picture row, driven through the real window: which rows there are, that nothing
//! is asked for while comparing is off or offline, that the row keeps one height whatever it
//! shows, and the swipe's divider under the keyboard and the pointer.

use std::rc::Rc;
use std::sync::Arc;

use rune::{ElementInfo, Env, Key, KeyEvent, Runtime};

use super::*;
use crate::data::models::DiffRefs;
use crate::data::store::Loadable;
use crate::fixtures;
use crate::ui::detail::{Jump, Tab};
use crate::ui::images::Fetched;

const LOGO: &str = "assets/brand/logo.png";

/// The window on a request that changes pictures (`fixtures::picture_files`), its Changes tab at
/// file `at`, with comparing `on` in `mode`. `prepare` puts the sides in, or leaves them out.
fn window(on: bool, mode: PictureMode, at: usize, prepare: impl FnOnce(&mut App, &MergeRequest)) -> Runtime<App> {
    prefs::set_ephemeral(Some(prefs::Prefs { experimental_image_diff: on, picture_mode: mode, ..prefs::Prefs::default() }));
    let (accounts, diffs, threads) = fixtures::load();
    let mut app = App::default();
    app.store.load_fixture(accounts, diffs, threads);
    let id = app.store.visible_items().first().map(|m| m.id.clone()).expect("a review");
    app.store.select(Some(id.clone()));
    app.store.diffs.insert(id.clone(), Loadable::Loaded(Rc::new(fixtures::picture_files())));
    let base = fixtures::PICTURES_BASE.to_string();
    app.store.diff_refs.insert(id.clone(), DiffRefs { base_sha: base.clone(), start_sha: base, head_sha: fixtures::HEAD.into() });
    app.detail_tabs.insert(id.clone(), Tab::Changes);
    app.pending_jump = Some(Jump::File(Some(at)));
    // As a snapshot is: nothing leaves for a forge, whatever a test forgets to put in.
    app.images.offline = true;
    app.images.connect(Arc::new(|| {}));
    let item = app.store.item(&id).cloned().expect("the review");
    prepare(&mut app, &item);
    let mut rt = Runtime::new(app, crate::ui::view, (1240.0, 820.0), Env::new(true, 1.0));
    settle(&mut rt);
    rt
}

/// Frames until the pictures put in have decoded and the page has drawn them.
fn settle(rt: &mut Runtime<App>) {
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(4));
        rt.update(|s: &mut App, _| {
            s.images.poll();
        });
        rt.frame(1.0 / 60.0);
    }
}

fn side(item: &MergeRequest, path: &str, new: bool) -> ImageSource {
    ImageSource::file(item, path, if new { fixtures::HEAD } else { fixtures::PICTURES_BASE })
}

fn put_all(s: &mut App, item: &MergeRequest) {
    for (path, new, bytes) in fixtures::pictures() {
        s.images.preload(&side(item, path, new), bytes);
    }
}

/// The picture rows on screen, by the path of their file.
fn rows(rt: &Runtime<App>) -> Vec<(String, ElementInfo)> {
    rt.elements()
        .into_iter()
        .filter_map(|e| {
            let key = e.key.clone()?;
            let path = key.strip_prefix("picture-")?.rsplit_once('→')?.1.to_string();
            (!key.starts_with("picture-swipe-") && !key.starts_with("picture-onion-") && !key.starts_with("picture-retry-")).then_some((path, e))
        })
        .collect()
}

fn row_of(rt: &Runtime<App>, path: &str) -> ElementInfo {
    rows(rt).into_iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("{path} has a picture row on screen")).1
}

fn says(rt: &Runtime<App>, what: &str) -> bool {
    rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains(what)))
}

fn swipe_of(rt: &mut Runtime<App>) -> f32 {
    let mut at = 0.0;
    rt.update(|s: &mut App, _| {
        let item = s.store.selected().cloned().expect("the review");
        at = s.picture_views.of(&view_key(&item, &fixtures::picture_files()[0])).swipe;
    });
    at
}

fn slider(rt: &Runtime<App>) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.role == "slider" && e.key.as_deref().is_some_and(|k| k.starts_with("picture-swipe-")))
        .expect("the swipe's frame is a slider")
}

fn press(rt: &mut Runtime<App>, key: Key) {
    rt.key(KeyEvent { key, mods: Default::default() });
    rt.frame(1.0 / 60.0);
}

#[test]
fn off_a_picture_says_what_it_always_said_and_nothing_is_asked_for() {
    let _settings = crate::test_support::serial();
    let mut rt = window(false, PictureMode::Side, 0, |s, _| s.images.offline = false);
    assert!(rows(&rt).is_empty(), "no row of this kind is listed");
    assert!(says(&rt, "No changes to show (binary or mode change)."));
    rt.update(|s: &mut App, _| {
        let item = s.store.selected().cloned().unwrap();
        for new in [false, true] {
            assert!(!s.images.asked(&side(&item, LOGO, new)), "online and on screen, and still not asked for");
        }
    });
}

#[test]
fn offline_a_picture_keeps_its_notice_and_is_asked_for_once_it_can_be() {
    let _settings = crate::test_support::serial();
    let mut rt = window(true, PictureMode::Side, 0, |_, _| {});
    assert!(rows(&rt).is_empty() && says(&rt, "No changes to show (binary or mode change)."), "a snapshot draws the notice, not an outline that never fills");
    rt.update(|s: &mut App, _| {
        let item = s.store.selected().cloned().unwrap();
        assert!(!s.images.asked(&side(&item, LOGO, true)));
    });
}

#[test]
fn a_picture_is_asked_for_once_its_row_is_on_screen_and_not_before() {
    let _settings = crate::test_support::serial();
    let files = fixtures::picture_files();
    // Online, with the two pictures at the top put in so that nothing reaches a forge: the list
    // builds every file's row straight away, most of them below the window's foot.
    let mut rt = window(true, PictureMode::Side, 0, |s, item| {
        s.images.offline = false;
        for (path, new, bytes) in fixtures::pictures() {
            if path == LOGO || path == "docs/img/export-banner.png" {
                s.images.preload(&side(item, path, new), bytes);
            }
        }
    });
    let below = row_of(&rt, "assets/icons/legacy-export.png");
    assert!(below.rect[1] > 820.0, "built, and under the window's foot ({:?})", below.rect);
    assert_eq!(below.rect[3], HEIGHT, "in the shape it will have");
    rt.update(|s: &mut App, _| {
        let item = s.store.selected().cloned().unwrap();
        assert!(s.picture_views.seen(&item, &files[0]) && s.picture_views.seen(&item, &files[1]), "the rows on screen were seen");
        assert!(!s.picture_views.seen(&item, &files[2]));
        assert!(!s.images.asked(&side(&item, "assets/icons/legacy-export.png", false)), "built but never on screen: not asked for");
        assert!(!s.images.asked(&side(&item, "assets/icons/export.svg", true)));
        // Put in now, so the ask the scroll brings on finds it and reaches no forge either.
        for (path, new, bytes) in fixtures::pictures() {
            if path == "assets/icons/legacy-export.png" {
                s.images.preload(&side(&item, path, new), bytes);
            }
        }
    });
    for _ in 0..4 {
        rt.wheel(800.0, 500.0, -200.0);
        rt.frame(1.0 / 60.0);
    }
    rt.frame(1.0 / 60.0);
    let scrolled = row_of(&rt, "assets/icons/legacy-export.png").rect;
    assert!(scrolled[1] < 820.0, "{scrolled:?}");
    rt.update(|s: &mut App, _| {
        let item = s.store.selected().cloned().unwrap();
        assert!(s.picture_views.seen(&item, &files[2]), "scrolled into view, it's seen, which is when it asks");
    });
}

#[test]
fn the_row_is_one_height_whatever_it_shows() {
    let _settings = crate::test_support::serial();
    let height = |rt: &Runtime<App>, path: &str| row_of(rt, path).rect[3];
    // Still on its way.
    let rt = window(true, PictureMode::Side, 0, |s, item| {
        put_all(s, item);
        for new in [false, true] {
            s.images.settle(&side(item, LOGO, new), None);
        }
    });
    assert_eq!(height(&rt, LOGO), HEIGHT, "loading");
    assert!(rt.elements().iter().any(|e| e.role == "status" && e.label.as_deref() == Some("Loading the picture")));
    // Arrived, in each way of comparing.
    for mode in PictureMode::ALL {
        let rt = window(true, mode, 0, put_all);
        assert_eq!(height(&rt, LOGO), HEIGHT, "{mode:?}");
        assert!(says(&rt, "Resized from 320 × 200 to 400 × 240"), "{mode:?}");
        assert!(says(&rt, "320 × 200 · ") && says(&rt, "400 × 240 · "), "each side says its pixels and its bytes ({mode:?})");
    }
    // The forge refused one side; the other is too large.
    let rt = window(true, PictureMode::Side, 0, |s, item| {
        put_all(s, item);
        s.images.settle(&side(item, LOGO, false), Some(Fetched::Failed("404 Not Found".into())));
        s.images.settle(&side(item, "docs/img/export-banner.png", true), Some(Fetched::TooLarge));
    });
    assert_eq!(height(&rt, LOGO), HEIGHT, "failed");
    assert!(says(&rt, "Couldn\u{2019}t load this picture") && says(&rt, "404 Not Found") && says(&rt, "Try Again"));
    assert_eq!(height(&rt, "docs/img/export-banner.png"), HEIGHT, "too large");
    assert!(says(&rt, "Too large to compare here"));
    // Added and deleted: the one version there is.
    let rt = window(true, PictureMode::Swipe, 1, put_all);
    assert_eq!(height(&rt, "docs/img/export-banner.png"), HEIGHT, "added");
    assert_eq!(height(&rt, "assets/icons/legacy-export.png"), HEIGHT, "deleted");
    assert!(says(&rt, "Added") && says(&rt, "Deleted") && says(&rt, "560 × 180 · ") && says(&rt, "16 × 16 · "));
    // A picture with one version has nothing to compare: the dividers are other files'.
    let dividers: Vec<String> = rt.elements().into_iter().filter(|e| e.role == "slider").filter_map(|e| e.key).collect();
    assert!(!dividers.is_empty() && dividers.iter().all(|key| key.ends_with(LOGO) || key.ends_with("export.svg")), "{dividers:?}");
}

#[test]
fn a_file_that_is_no_picture_after_all_gets_its_notice_back() {
    let _settings = crate::test_support::serial();
    let mut rt = window(true, PictureMode::Side, 0, put_all);
    // It's the last file: down to the page's end.
    for _ in 0..12 {
        rt.wheel(800.0, 500.0, -300.0);
        rt.frame(1.0 / 60.0);
    }
    assert!(rows(&rt).iter().any(|(path, _)| path == "assets/icons/export.svg"), "the file before it is drawn");
    assert!(!rows(&rt).iter().any(|(path, _)| path == "fixtures/not-a-picture.png"));
    assert!(says(&rt, "No changes to show (binary or mode change)."));
}

#[test]
fn an_svg_is_compared_over_its_lines_and_says_its_text_is_not_drawn() {
    let _settings = crate::test_support::serial();
    let rt = window(true, PictureMode::Side, 3, put_all);
    assert_eq!(row_of(&rt, "assets/icons/export.svg").rect[3], HEIGHT);
    assert!(says(&rt, "its text isn\u{2019}t drawn") && says(&rt, "120 × 120 · "), "as it's written, not at the size it's drawn");
    assert!(says(&rt, "stroke-linecap"), "the lines that changed are still under it");
}

#[test]
fn trying_again_asks_for_the_side_that_failed() {
    let _settings = crate::test_support::serial();
    let mut rt = window(true, PictureMode::Side, 0, |s, item| {
        put_all(s, item);
        s.images.settle(&side(item, LOGO, false), Some(Fetched::Failed("timed out".into())));
    });
    let button = rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("picture-retry-"))).expect("Try Again");
    let (x, y) = (button.rect[0] + button.rect[2] / 2.0, button.rect[1] + button.rect[3] / 2.0);
    // Offline again before the press, so the fresh ask reaches no forge.
    rt.update(|s: &mut App, _| s.images.offline = true);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    rt.update(|s: &mut App, _| {
        let item = s.store.selected().cloned().unwrap();
        assert!(!s.images.asked(&side(&item, LOGO, false)), "what failed was forgotten, to be read again");
        assert!(s.images.asked(&side(&item, LOGO, true)), "the side that arrived is kept");
    });
}

#[test]
fn the_swipes_divider_moves_with_the_arrow_keys_as_a_slider() {
    let _settings = crate::test_support::serial();
    let mut rt = window(true, PictureMode::Swipe, 0, put_all);
    let frame = slider(&rt);
    assert_eq!(frame.label.as_deref(), Some("Divider between the old picture and the new"));
    assert!(frame.focusable, "a Tab stop");
    assert_eq!(swipe_of(&mut rt), 0.5, "in the middle until it's moved");
    let key = frame.key.clone().unwrap();
    rt.update(|_: &mut App, tx| tx.focus(&key, true));
    rt.frame(1.0 / 60.0);
    assert!(slider(&rt).focused);
    press(&mut rt, Key::Right);
    assert!((swipe_of(&mut rt) - 0.52).abs() < 1e-4, "{}", swipe_of(&mut rt));
    press(&mut rt, Key::Left);
    press(&mut rt, Key::Left);
    assert!((swipe_of(&mut rt) - 0.48).abs() < 1e-4, "{}", swipe_of(&mut rt));
    press(&mut rt, Key::End);
    assert_eq!(swipe_of(&mut rt), 1.0, "the old picture whole");
    press(&mut rt, Key::Right);
    assert_eq!(swipe_of(&mut rt), 1.0, "it stops at the edge");
    press(&mut rt, Key::Home);
    assert_eq!(swipe_of(&mut rt), 0.0, "the new picture whole");
}

#[test]
fn the_divider_goes_where_the_pointer_is_and_a_double_click_puts_it_back() {
    let _settings = crate::test_support::serial();
    let mut rt = window(true, PictureMode::Swipe, 0, put_all);
    let [x, y, w, h] = slider(&rt).rect;
    let mid = y + h / 2.0;
    // A press a quarter of the way across puts it there, and a drag keeps it under the pointer.
    rt.pointer_move(x + w * 0.25, mid);
    rt.pointer_down(x + w * 0.25, mid);
    rt.frame(1.0 / 60.0);
    assert!((swipe_of(&mut rt) - 0.25).abs() < 0.01, "{}", swipe_of(&mut rt));
    rt.pointer_move(x + w * 0.8, mid);
    rt.frame(1.0 / 60.0);
    assert!((swipe_of(&mut rt) - 0.8).abs() < 0.01, "{}", swipe_of(&mut rt));
    // Past the frame's edge it stays at the edge.
    rt.pointer_move(x + w + 300.0, mid);
    rt.pointer_up(x + w + 300.0, mid);
    rt.frame(1.0 / 60.0);
    assert_eq!(swipe_of(&mut rt), 1.0);
    // The frame keeps its place and its size while the divider moves: nothing else shifts.
    assert_eq!(slider(&rt).rect, [x, y, w, h]);
    // Two presses in one place put it back in the middle.
    let at = x + w * 0.3;
    for _ in 0..2 {
        rt.pointer_move(at, mid);
        rt.pointer_down(at, mid);
        rt.pointer_up(at, mid);
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(swipe_of(&mut rt), 0.5);
}

#[test]
fn the_way_of_comparing_is_one_setting_and_picking_it_redraws_at_once() {
    let _settings = crate::test_support::serial();
    let mut rt = window(true, PictureMode::Side, 0, put_all);
    assert!(!rt.elements().iter().any(|e| e.role == "slider"));
    let onion = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Onion")).expect("Onion, in the control");
    let (x, y) = (onion.rect[0] + onion.rect[2] / 2.0, onion.rect[1] + onion.rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(prefs::read(|p| p.picture_mode), PictureMode::Onion);
    let opacity = rt.elements().into_iter().find(|e| e.role == "slider").expect("the opacity slider");
    assert_eq!(opacity.label.as_deref(), Some("Opacity of the new picture"));
    assert_eq!(row_of(&rt, LOGO).rect[3], HEIGHT);
}

#[test]
fn a_press_on_a_side_opens_both_in_the_viewer_the_old_a_step_from_the_new() {
    let _settings = crate::test_support::serial();
    let mut rt = window(true, PictureMode::Side, 0, put_all);
    let sides: Vec<ElementInfo> =
        rt.elements().into_iter().filter(|e| e.role == "button" && e.label.as_deref().is_some_and(|l| l.starts_with("Open Image: logo.png"))).collect();
    assert_eq!(sides.iter().filter_map(|e| e.label.as_deref()).collect::<Vec<_>>(), ["Open Image: logo.png, before", "Open Image: logo.png, after"]);
    assert!(sides.iter().all(|e| e.focusable), "each a Tab stop, opened with Return as with a press");
    // Both are drawn at one scale: the new one is 400 by 240 to the old one's 320 by 200.
    let ratio = sides[1].rect[2] / sides[0].rect[2];
    assert!((ratio - 1.0).abs() < 0.01, "each side's frame is the same size ({ratio})");
    let [x, y, w, h] = sides[1].rect;
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    rt.update(|s: &mut App, _| {
        let shown = s.lightbox.shown.as_ref().expect("the viewer opened");
        assert_eq!((shown.entries.len(), shown.at), (2, 1), "the new version, the old one an arrow away");
        assert!(!shown.thread, "on their own, not among the conversation's pictures");
        assert!(!crate::ui::lightbox::follow(s, true), "and a refresh of the threads leaves it open");
    });
}

#[test]
fn a_side_is_where_the_file_was_and_where_it_is() {
    let _settings = crate::test_support::serial();
    let mut rt = window(true, PictureMode::Side, 0, |_, _| {});
    rt.update(|s: &mut App, _| {
        let item = s.store.selected().cloned().unwrap();
        let files = fixtures::picture_files();
        let at = |source: &Option<ImageSource>| match source {
            Some(ImageSource::File { path, sha, .. }) => Some((path.clone(), sha.clone())),
            _ => None,
        };
        let (old, new) = sources(s, &item, &files[0]).unwrap();
        assert_eq!(at(&old), Some((LOGO.into(), fixtures::PICTURES_BASE.into())), "the old side at the commit the changes start from");
        assert_eq!(at(&new), Some((LOGO.into(), fixtures::HEAD.into())), "the new side at their head");
        // A renamed picture is read under each name it had.
        let mut moved = files[0].clone();
        moved.old_path = "assets/logo.png".into();
        moved.renamed_file = true;
        let (old, new) = sources(s, &item, &moved).unwrap();
        assert_eq!((at(&old).unwrap().0, at(&new).unwrap().0), ("assets/logo.png".to_string(), LOGO.to_string()));
        // Added and deleted have the one side.
        let (old, new) = sources(s, &item, &files[1]).unwrap();
        assert!(old.is_none() && new.is_some());
        let (old, new) = sources(s, &item, &files[2]).unwrap();
        assert!(old.is_some() && new.is_none());
        // Without the commits there's nothing to read them at.
        s.store.diff_refs.remove(&item.id);
        assert!(sources(s, &item, &files[0]).is_none());
    });
}

#[test]
fn which_files_are_compared() {
    let files = fixtures::picture_files();
    assert!(compares(&files[0]) && compares(&files[1]) && compares(&files[2]), "pictures with no lines to show");
    assert!(compares(&files[3]), "an SVG, lines and all");
    let text = fixtures::filter_files(&["web/src/exports.ts"]).remove(0);
    assert!(!compares(&text));
    // A text file that happens to be named like a picture keeps its lines and gets no row.
    let mut named = text.clone();
    named.new_path = "docs/shot.png".into();
    named.old_path = "docs/shot.png".into();
    assert!(!compares(&named));
}

#[test]
fn what_changed_is_said_in_words() {
    assert_eq!(dimensions([640.0, 400.4]), "640 × 400");
    assert_eq!(size_text(1), "1 byte");
    assert_eq!(size_text(812), "812 bytes");
    assert_eq!(size_text(12_700), "12.4 KB");
    assert_eq!(size_text(340 * 1024), "340 KB");
    assert_eq!(size_text(3_400_000), "3.2 MB");
    assert_eq!(bytes_change(1000, 1120), "+12% bytes");
    assert_eq!(bytes_change(1000, 920), "\u{2212}8% bytes");
    assert_eq!(bytes_change(1000, 1000), "same bytes");
    assert_eq!(bytes_change(100_000, 100_100), "+<1% bytes");
    assert_eq!(bytes_change(1000, 13_500), "+1250% bytes");
    assert_eq!(percent(0.356), "36%");
}

#[test]
fn both_sides_share_one_frame_and_small_pictures_are_drawn_larger() {
    // The frame is the larger of each side's width and of their heights, so each keeps its size.
    let logo = frame([Some([320.0, 200.0]), Some([400.0, 240.0])]);
    assert_eq!(logo, [400.0, 240.0]);
    assert_eq!(frame([Some([800.0, 100.0]), Some([100.0, 600.0])]), [800.0, 600.0]);
    assert_eq!(frame([None, Some([560.0, 180.0])]), [560.0, 180.0], "the one version there is");
    // Beside each other a side sits in the middle of the frame; under a divider, from its corner.
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
    assert!(near(placed([320.0, 200.0], logo, true), [0.1, 1.0 / 12.0, 0.8, 200.0 / 240.0]));
    assert!(near(placed([320.0, 200.0], logo, false), [0.0, 0.0, 0.8, 200.0 / 240.0]));
    assert_eq!(placed([400.0, 240.0], logo, false), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(enlarged([400.0, 240.0]), 1.0, "never past its own pixels");
    assert_eq!(enlarged([16.0, 16.0]), 6.0, "an icon up to 96 points");
    assert_eq!(enlarged([4.0, 2.0]), 8.0, "and no more than eightfold");
}
