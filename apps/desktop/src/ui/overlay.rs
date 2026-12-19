//! What floats over the window, on rune-kit's overlays: a sheet centred over a scrim (the kit's
//! `Dialog`) and a panel hanging from the control that opened it (the kit's popover surface,
//! placement and modal dismissal). The kit brings the surface, its hairline and shadow, the
//! scrim, the focus trap, Escape and a press outside, and hands focus back on the way out; the
//! colours and shadows are `Pal::kit`'s. This adds Mrow's motion.

use rune::{Align, El, Side, Transition, Tx, Vec2};
use rune_kit::headless::{Dismiss, FloatingPlacement};
use rune_kit::{Dialog, Kit, Placement, popover};

use crate::app::App;
use crate::ui::motion::{self, PRESENCE};

/// A panel's corners.
const PANEL_RADIUS: f32 = 10.0;

/// A sheet over the window: `dialog`'s body edge to edge on the kit's surface, under no header
/// of the kit's, since each sheet draws its own. The scrim fades and the sheet grows about the
/// window's centre, where it sits, on one pair of springs.
pub fn sheet(k: &Kit, dialog: Dialog) -> Vec<El> {
    let mut layers = Vec::new();
    dialog.open(true).header(false).build(k, &mut layers);
    // The kit mounts the scrim, then the layer the sheet is centred in.
    let presence = [Transition::opacity(), Transition::scale(0.96)];
    layers.into_iter().zip(presence).map(|(layer, t)| layer.transition(t.springs(PRESENCE))).collect()
}

/// The padding the kit puts around a sheet's footer, for a footer that lines up with the body.
pub fn footer_padding(k: &Kit) -> f32 {
    k.metrics.dialog.as_ref().map_or(16.0, |m| m.padding)
}

/// How a panel arrives and leaves.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    /// With the commit that opens it, which lands at once when the panel is opened all day.
    Plain,
    /// Growing from the corner nearest its control.
    Grows,
    /// Growing even when the commit that opens it lands at once.
    GrowsAlways,
}

/// A panel hanging from the control that opened it.
pub struct Panel {
    pub key: &'static str,
    /// What a screen reader calls it.
    pub label: &'static str,
    /// The key of the control it hangs from, and hands focus back to.
    pub anchor: &'static str,
    pub placement: Placement,
    /// The space between the control and the panel.
    pub gap: f32,
    pub arrival: Arrival,
}

impl Panel {
    /// The panel's layers: `content` on the kit's popover surface beside its control, kept in
    /// the window, with the keyboard to itself until `close`: Escape, or a press outside it.
    /// What changes inside it lands at once.
    pub fn layers(self, k: &Kit, content: El, close: impl Fn(&mut App, &mut Tx) + 'static) -> Vec<El> {
        let surface = popover::raised(k, content, PANEL_RADIUS).key(self.key).role("dialog").label(self.label).instant_changes().focus_return(self.anchor);
        let grows = motion::popover(origin(self.placement));
        let surface = match self.arrival {
            Arrival::Plain => surface,
            Arrival::Grows => surface.transition(grows),
            Arrival::GrowsAlways => surface.transition(grows).enter_in_instant(),
        };
        let mut layers = Vec::new();
        let surface = Dismiss::modal_tx(format!("{}-scrim", self.key), close).mount(surface, &mut layers);
        layers.push(FloatingPlacement::new(self.placement).gap(self.gap).apply(surface, self.anchor));
        layers
    }
}

/// Closes a panel left without the button it hangs from: the review panel and the reviewer
/// picker are drawn only over their own request's card, so once the card shows another request
/// (the next review, a clicked banner), or theirs was merged, closed or dropped by a refresh,
/// one still open would wait out of sight, keeping Escape from the card and coming back with
/// the request. Once a poll, after everything that can move the selection, in each window for
/// its own. True when one closed.
pub fn follow(s: &mut App) -> bool {
    let mut closed = false;
    if s.review_panel.is_some() && crate::ui::detail::reviewing(s).is_none() {
        s.review_panel = None;
        closed = true;
    }
    if s.reviewer_picker.is_some() && crate::ui::manage::picker_request(s).is_none() {
        s.reviewer_picker = None;
        s.reviewer_removing = None;
        closed = true;
    }
    closed
}

/// The sheet or panel in front, by the key of its surface, while one is on screen: the topmost
/// first, as the window stacks them. Each is a modal, so this is what the toasts join to stay
/// within reach over it (`toasts::layer`), and half of what covers the review (`hover::covered`).
/// A new sheet or panel goes here, under the key its modal surface has.
pub fn front(s: &App) -> Option<&'static str> {
    if s.whats_new.is_some() {
        Some("whats-new")
    } else if s.settings_open {
        Some("settings")
    } else if crate::ui::insights::is_open(s) {
        Some("insights")
    } else if s.inbox_open && s.sidebar_visible {
        Some("inbox")
    } else if crate::ui::manage::picker_request(s).is_some() {
        Some("reviewer-picker")
    } else if crate::ui::detail::reviewing(s).is_some() {
        Some("review-panel")
    } else {
        None
    }
}

/// The point of a panel nearest the control it hangs from, which it grows from.
fn origin(placement: Placement) -> Vec2 {
    let (side, align) = placement.split();
    let along = match align {
        Align::Start => 0.0,
        Align::Center => 0.5,
        Align::End => 1.0,
    };
    match side {
        Side::Top => Vec2::new(along, 1.0),
        Side::Bottom => Vec2::new(along, 0.0),
        Side::Left => Vec2::new(1.0, along),
        Side::Right => Vec2::new(0.0, along),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Key, KeyEvent, Runtime};

    use super::*;
    use crate::data::prefs::{self, Prefs};

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn click_at(rt: &mut Runtime<App>, (x, y): (f32, f32)) {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let at = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        click_at(rt, at);
    }

    fn escape(rt: &mut Runtime<App>) {
        rt.key(KeyEvent::from(Key::Escape));
        frames(rt);
    }

    /// The window as `main` builds it, on a made-up scene and settings that are never saved.
    fn window(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt);
        rt
    }

    /// Whether each overlay is open: the three sheets, then the three panels.
    fn open(s: &App) -> [bool; 6] {
        [s.settings_open, s.whats_new.is_some(), s.insights.is_some(), s.inbox_open, s.review_panel.is_some(), s.reviewer_picker.is_some()]
    }

    /// A scene with each overlay open, and a key only that overlay has.
    const SCENES: [(fn(&mut App), &str); 6] = [
        (crate::scene_settings, "settings-layer"),
        (crate::scene_whats_new, "whats-new-layer"),
        (crate::scene_insights, "insights-layer"),
        (crate::scene_inbox, "inbox"),
        (crate::scene_submit_review, "review-panel"),
        (crate::scene_reviewers, "reviewer-picker"),
    ];

    #[test]
    fn a_panel_grows_from_the_corner_at_its_control() {
        assert_eq!(origin(Placement::BottomEnd), Vec2::new(1.0, 0.0));
        assert_eq!(origin(Placement::BottomStart), Vec2::new(0.0, 0.0));
        assert_eq!(origin(Placement::Top), Vec2::new(0.5, 1.0));
        assert_eq!(origin(Placement::RightStart), Vec2::new(0.0, 0.0));
    }

    #[test]
    fn escape_closes_every_overlay() {
        let _serial = crate::test_support::serial();
        for (i, (scene, key)) in SCENES.into_iter().enumerate() {
            let mut rt = window(scene);
            assert!(open(&rt.state)[i] && rt.find(key).is_some(), "{key} is open");
            escape(&mut rt);
            assert_eq!(open(&rt.state), [false; 6], "Escape closes {key}");
            assert!(rt.find(key).is_none(), "and takes {key} off the window");
        }
    }

    #[test]
    fn escape_closes_the_topmost_overlay_and_nothing_behind_it() {
        let _serial = crate::test_support::serial();
        // The palette opens over the settings sheet.
        let mut rt = window(crate::scene_settings);
        rt.update(|s, tx| crate::ui::palette::toggle(s, tx));
        frames(&mut rt);
        assert!(rt.state.palette.open);
        escape(&mut rt);
        assert!(!rt.state.palette.open);
        assert!(rt.state.settings_open, "the sheet under the palette stays");
        escape(&mut rt);
        assert!(!rt.state.settings_open);

        // A question waiting on the card behind a panel keeps waiting.
        let mut rt = window(crate::scene_mine_confirm);
        rt.update(|s, tx| crate::ui::inbox::toggle(s, tx));
        frames(&mut rt);
        assert!(rt.state.inbox_open && rt.state.confirm.is_some());
        escape(&mut rt);
        assert!(!rt.state.inbox_open);
        assert!(rt.state.confirm.is_some(), "the panel took the key");
        escape(&mut rt);
        assert!(rt.state.confirm.is_none(), "and the next one reaches the card");
    }

    /// A held comment in the review panel is a way to it: the panel closes, keeping the summary
    /// for when it comes back, and Changes is where the comment's line is.
    #[test]
    fn a_held_comment_in_the_review_panel_opens_its_line_and_keeps_the_summary() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_review_outbox);
        let id = rt.state.store.selected_id.clone().expect("a request is open");
        assert!(rt.find("review-panel").is_some() && rt.find("outbox-21").is_some(), "the panel lists what's held");
        rt.update(|s, _| {
            s.detail_tabs.insert(id.clone(), crate::ui::detail::Tab::Conversation);
        });
        frames(&mut rt);
        let at = rt.find("outbox-21").expect("its row");
        click_at(&mut rt, at);
        assert_eq!(rt.state.review_panel, None, "the panel is put away");
        assert!(rt.find("review-panel").is_none());
        assert_eq!(rt.state.tab(&id), crate::ui::detail::Tab::Changes);
        assert!(rt.state.draft_text(&crate::app::DraftKey::Summary(id)).contains("Nice work overall"), "the summary waits");
    }

    /// A panel hangs from a button on its request's card. Once the card shows another request,
    /// or that one can no longer be reviewed, the panel is closed, not waiting out of sight
    /// with Escape still set aside for it.
    #[test]
    fn a_panel_doesnt_outlive_the_request_it_hangs_from() {
        let _serial = crate::test_support::serial();
        // Next Review, from the menu bar, with the review panel open.
        let mut rt = window(crate::scene_submit_review);
        let first = rt.state.store.selected_id.clone().expect("a request is open");
        assert!(rt.find("review-panel").is_some());
        rt.update(|s, tx| crate::ui::actions::next_item(s, tx));
        frames(&mut rt);
        let second = rt.state.store.selected_id.clone().expect("the next request");
        assert_ne!(second, first);
        assert!(rt.find("review-panel").is_none());
        // Escape is the new card's: it takes back a comment's Delete, asked about first.
        rt.update(|s, _| s.confirm_delete = Some((second.clone(), "t1".into(), 7)));
        escape(&mut rt);
        assert_eq!(rt.state.confirm_delete, None, "Escape reaches the card");
        assert_eq!(rt.state.review_panel, None, "the panel closed with the request it was on");
        // And going back to the first request doesn't find its panel open again.
        rt.update(|s, tx| crate::ui::actions::previous_item(s, tx));
        frames(&mut rt);
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&first));
        assert!(rt.find("review-panel").is_none());

        // The reviewer picker, when its request is merged under it.
        let mut rt = window(crate::scene_reviewers);
        let mine = rt.state.store.selected_id.clone().expect("a request is open");
        assert!(rt.find("reviewer-picker").is_some());
        rt.update(|s, _| {
            s.reviewer_removing = Some("maya".into());
            let requests = s.store.accounts.values_mut().flat_map(|a| a.mine.iter_mut());
            requests.filter(|m| m.id == mine).for_each(|m| m.state = "merged".into());
        });
        frames(&mut rt);
        assert!(rt.find("reviewer-picker").is_none());
        rt.update(|s, _| s.confirm = Some((mine.clone(), crate::app::Confirm::Close)));
        escape(&mut rt);
        assert_eq!(rt.state.confirm, None, "Escape reaches the card");
        assert_eq!((rt.state.reviewer_picker.clone(), rt.state.reviewer_removing.clone()), (None, None));
    }

    #[test]
    fn an_overlay_takes_the_keyboard_and_gives_it_back() {
        let _serial = crate::test_support::serial();
        let typed = |rt: &mut Runtime<App>, letter: &str| {
            rt.key(KeyEvent::from(Key::Text(letter.into())));
            frames(rt);
        };

        // A panel opens with focus inside it, and leaves none behind on what it took away.
        for (scene, control, panel) in [
            (crate::scene_to_review as fn(&mut App), "inbox-bell", "inbox"),
            (crate::scene_discussion, "review-button", "review-panel"),
            (crate::scene_mine_quiet, "edit-reviewers", "reviewer-picker"),
        ] {
            let mut rt = window(scene);
            click(&mut rt, control);
            assert!(rt.find(panel).is_some(), "{control} opens {panel}");
            assert!(rt.presented_focus_key().is_some(), "focus moves into {panel}");
            escape(&mut rt);
            assert!(rt.find(panel).is_none());
            // A button holds focus only with the system's keyboard navigation on.
            assert!(rt.presented_focus_key().is_none_or(|at| at == control), "{panel} leaves focus on nothing it held");
        }

        // A sheet keeps typing from the field behind it, which has the caret again once it closes.
        let mut rt = window(crate::scene_to_review);
        click(&mut rt, "filter");
        typed(&mut rt, "a");
        assert_eq!(rt.state.filter.text, "a");
        rt.update(|s, tx| crate::ui::actions::show_settings(s, tx));
        frames(&mut rt);
        typed(&mut rt, "b");
        assert_eq!(rt.state.filter.text, "a", "the sheet has the keyboard");
        escape(&mut rt);
        assert!(!rt.state.settings_open);
        typed(&mut rt, "c");
        assert_eq!(rt.state.filter.text, "ac", "and hands it back where it was");
    }

    #[test]
    fn sheets_and_panels_move_as_they_did() {
        let _serial = crate::test_support::serial();
        let width = |rt: &Runtime<App>, key: &str| rt.presented(key).map(|(rect, _)| rect[2]).unwrap_or_else(|| panic!("no element {key}"));
        let opacity = |rt: &Runtime<App>, key: &str| rt.presented(key).map(|(_, opacity)| opacity).unwrap_or_else(|| panic!("no element {key}"));
        let step = |rt: &mut Runtime<App>| {
            for _ in 0..3 {
                rt.frame(1.0 / 60.0);
            }
        };

        // A sheet grows a little while it and its scrim fade in together.
        let mut rt = window(crate::scene_to_review);
        rt.update(|s, tx| crate::ui::actions::show_settings(s, tx));
        step(&mut rt);
        let (early, fading) = (width(&rt, "settings-layer"), opacity(&rt, "settings-scrim"));
        assert!(fading > 0.0 && fading < 1.0, "the scrim is fading in: {fading}");
        frames(&mut rt);
        let full = width(&rt, "settings-layer");
        assert_eq!(full, 1240.0, "the layer the sheet is centred in fills the window");
        assert!(early >= 0.96 * full && early < full, "the sheet grows from 0.96 about the centre: {early}");
        assert!(opacity(&rt, "settings-scrim") > 0.99, "and the scrim is in within half a second");

        // The review panel grows from the corner at its button, its right edge staying put.
        let mut rt = window(crate::scene_discussion);
        rt.update(|s, tx| crate::ui::actions::review(s, tx));
        step(&mut rt);
        let (rect, _) = rt.presented("review-panel").expect("the panel");
        frames(&mut rt);
        let (rest, _) = rt.presented("review-panel").expect("the panel");
        assert!(rect[2] >= 0.96 * rest[2] && rect[2] < rest[2], "the panel grows from 0.96: {} of {}", rect[2], rest[2]);
        assert!((rect[0] + rect[2] - (rest[0] + rest[2])).abs() < 0.01 && (rect[1] - rest[1]).abs() < 0.01, "from its top right corner");

        // The inbox is opened all day: it's there, whole, on the next frame.
        let mut rt = window(crate::scene_to_review);
        rt.update(|s, tx| crate::ui::inbox::toggle(s, tx));
        rt.frame(1.0 / 60.0);
        let (rect, shown) = rt.presented("inbox").expect("the inbox");
        frames(&mut rt);
        assert_eq!(rt.presented("inbox"), Some((rect, shown)));
        assert_eq!(shown, 1.0);
    }

    #[test]
    fn a_press_or_a_scroll_outside_an_overlay_stops_at_it() {
        let _serial = crate::test_support::serial();
        for (i, (scene, key)) in SCENES.into_iter().enumerate() {
            let mut rt = window(scene);
            let selected = rt.state.store.selected_id.clone().expect("a request is open");
            let other = rt.state.store.visible_items().into_iter().map(|m| m.id).find(|id| *id != selected).expect("another request");
            let row = rt.find(&format!("rows/{other}")).expect("its row in the sidebar");
            let scroller = crate::ui::detail::scroll_key(&selected, rt.state.tab(&selected));
            let before = rt.scroll_offset_f64(&scroller);
            let (w, h) = (1240.0, 820.0);

            // A scroll over the card behind it moves nothing.
            rt.wheel(w - 40.0, h - 40.0, -240.0);
            frames(&mut rt);
            assert_eq!(rt.scroll_offset_f64(&scroller), before, "{key}: the card behind stays where it was");
            assert!(open(&rt.state)[i], "{key} is still open");

            // A press on a row of the queue closes it and opens nothing.
            click_at(&mut rt, row);
            assert_eq!(open(&rt.state), [false; 6], "{key}: a press outside closes it");
            assert_eq!(rt.state.store.selected_id.as_deref(), Some(selected.as_str()), "{key}: and doesn't reach the row under it");
        }
    }
}
