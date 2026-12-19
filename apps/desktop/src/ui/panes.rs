//! The window's two dividers: the sidebar's edge and the Ask pane's. Each is a separator the
//! pointer drags, the keyboard steps and a screen reader sets, made of what rune-kit's own split
//! view is made of: `PaneState` for a width in its range, the headless split drag for the pointer
//! and the keys, and `Grip` for a drag whose release never comes. The shell around them, and how a
//! pane opens and closes, stay Mrow's (`motion::dock`).

use rune::{Cursor, Direction, Drag, El, Key, KeyEvent, Orientation, Phase, PointerEvent, PointerHandler, Transition, Tx, el};
use rune_kit::Grip;
use rune_kit::headless::split_drag::{
    DragDirection, SplitDragConfig, SplitDragEffect, SplitDragEvent, SplitDragState, SplitKeyConfig, SplitKeyOutcome, step_key,
};
use rune_kit::shell::PaneState;

use crate::app::App;
use crate::data::prefs;
use crate::ui::theme::{GUTTER, Pal};
use crate::ui::tips::{self, Tip};

/// Points an arrow key moves a divider, and Shift with it.
const STEP: f32 = 8.0;
const COARSE: f32 = 32.0;
/// How far the pointer travels before a press on a divider is a drag: a click, or the two of a
/// double-click, leaves the width alone.
const SLOP: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Sidebar,
    Ask,
}

const PANES: [Pane; 2] = [Pane::Sidebar, Pane::Ask];

/// The drags on the two dividers, each from the width it started at.
#[derive(Default)]
pub struct Grips {
    sidebar: Grip<SplitDragState>,
    ask: Grip<SplitDragState>,
}

impl Grips {
    fn held(&self) -> bool {
        self.sidebar.is_held() || self.ask.is_held()
    }
}

impl Pane {
    /// The pane at `width`: its range, and the width a fresh install starts at, which a
    /// double-click on the divider goes back to. A drag stops at the narrowest: closing a pane
    /// stays with its button and its shortcut.
    fn state(self, s: &App, width: f32) -> PaneState {
        let (default, min, max) = match self {
            Pane::Sidebar if s.sidebar_capped() => (prefs::SIDEBAR_WIDTH, 240.0, crate::ui::COMPACT_SIDEBAR),
            // Beside Ask, no wider than leaves the review's card its floor with Ask at its
            // narrowest: a drag never takes the window to where the sidebar would be held.
            Pane::Sidebar if s.asking() && s.window_width.get() > 0.0 => {
                let room = s.window_width.get() - 2.0 * GUTTER - crate::app::CARD_FLOOR - crate::app::ASK_NARROWEST;
                (prefs::SIDEBAR_WIDTH, 240.0, room.floor().clamp(crate::ui::COMPACT_SIDEBAR, 520.0))
            }
            Pane::Sidebar => (prefs::SIDEBAR_WIDTH, 240.0, 520.0),
            // No wider than leaves the review's card its floor.
            Pane::Ask => (prefs::ASK_WIDTH, crate::app::ASK_NARROWEST, s.fit().ask.map_or(680.0, |room| room.min(680.0))),
        };
        PaneState::new(default as f32).range(min, max).with_width(width)
    }

    /// `width` within the pane's range, on a whole point.
    fn fit(self, s: &App, width: f32) -> f32 {
        self.state(s, width).width()
    }

    /// The width the pane is drawn at, which is where a drag or a step starts from.
    fn width(self, s: &App) -> f32 {
        match self {
            Pane::Sidebar => s.sidebar_shown(),
            Pane::Ask => s.ask_shown(),
        }
    }

    /// Whether the pane is drawn narrower than the width chosen for it, in a window with no room
    /// for that: its divider then moves the drawn width, and the chosen one is neither changed
    /// nor saved.
    fn held(self, s: &App) -> bool {
        match self {
            Pane::Sidebar => s.sidebar_capped(),
            Pane::Ask => s.ask_squeezed(),
        }
    }

    /// True when the width changed.
    fn set(self, s: &mut App, width: f32) -> bool {
        if self.held(s) {
            if self.width(s) == width {
                return false;
            }
            match self {
                Pane::Sidebar => s.compact_sidebar_width.set(Some(width)),
                Pane::Ask => s.squeezed_ask_width.set(Some(width)),
            }
            return true;
        }
        match self {
            Pane::Sidebar => {
                let changed = s.sidebar_width != width;
                s.sidebar_width = width;
                changed
            }
            Pane::Ask => {
                let changed = s.ask_width != width;
                s.ask_width = width;
                changed
            }
        }
    }

    /// Keeps the width for the next launch, where it has always been kept.
    fn save(self, s: &App) {
        // A drag on a pane held narrower than chosen is its own; the chosen width stays.
        if self.held(s) {
            return;
        }
        let width = f64::from(self.width(s));
        let saved = prefs::read(|p| match self {
            Pane::Sidebar => p.sidebar_width,
            Pane::Ask => p.ask_width,
        });
        if saved != width {
            prefs::update(|p| match self {
                Pane::Sidebar => p.sidebar_width = width,
                Pane::Ask => p.ask_width = width,
            });
        }
    }

    fn grip(self, s: &mut App) -> &mut Grip<SplitDragState> {
        match self {
            Pane::Sidebar => &mut s.grips.sidebar,
            Pane::Ask => &mut s.grips.ask,
        }
    }

    /// Which way widens the pane: toward the card, so a divider goes where the pointer or the
    /// arrow does.
    fn direction(self, flow: Direction) -> DragDirection {
        DragDirection::from_reversed((self == Pane::Ask) ^ (flow == Direction::Rtl))
    }

    /// A width from the keyboard or a screen reader: there at once, and saved.
    fn resize(self, s: &mut App, width: f32, tx: &mut Tx) {
        let width = self.fit(s, width);
        if self.set(s, width) {
            tx.instant();
            self.save(s);
        } else {
            tx.live_only();
        }
    }

    /// Back to the width it came with. From a double-click the edge travels there on the panes'
    /// spring, the card's contents with it; from the keyboard it's there at once.
    fn reset(self, s: &mut App, tx: &mut Tx, glide: bool) {
        let default = self.state(s, self.width(s)).default_width();
        if !self.set(s, default) {
            return tx.live_only();
        }
        if glide {
            s.panes_move();
        } else {
            tx.instant();
        }
        self.save(s);
    }

    fn drag(self, s: &mut App, d: &mut Drag, tx: &mut Tx) {
        match d.phase {
            // The view runs after this one, which is what puts `watch` on the root.
            Phase::Down => {
                let at = self.state(s, self.width(s));
                let mut held = SplitDragState::Idle;
                held.step(SplitDragEvent::press(0.0, self.width(s), at.min_width(), at.max_width()), &SplitDragConfig::points());
                // A drag still held never heard its release: the width it left is the pane's.
                if self.grip(s).press(held, Some(d.window_point())).is_some() {
                    self.save(s);
                }
            }
            Phase::Move => {
                let cfg = SplitDragConfig::points().threshold(SLOP).direction(self.direction(d.direction()));
                let live = self.grip(s).moved(d.window_point()).and_then(|held| held.step(SplitDragEvent::Moved { position: d.dx }, &cfg).live());
                // Against a stop, or within a point, nothing on the page moves.
                if !live.is_some_and(|width| {
                    let width = self.fit(s, width);
                    self.set(s, width)
                }) {
                    tx.live_only();
                }
            }
            Phase::Up => {
                let ended = self.grip(s).release().and_then(|mut held| {
                    let event = if d.cancelled() { SplitDragEvent::Cancel } else { SplitDragEvent::Release };
                    held.step(event, &SplitDragConfig::points()).effect
                });
                match ended {
                    // Escape, or the pointer taken away: the width the drag started from, which
                    // is the one that was saved. The edge goes back on the panes' spring.
                    Some(SplitDragEffect::Cancel { restore, .. }) => {
                        if self.set(s, restore) {
                            s.panes_move();
                        }
                    }
                    Some(_) => self.save(s),
                    None => tx.live_only(),
                }
            }
        }
    }

    fn key(self, s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let at = self.state(s, self.width(s));
        let cfg = SplitKeyConfig::horizontal(self.direction(tx.key_direction()), STEP, COARSE, at.min_width(), at.max_width())
            .home(at.min_width())
            .end(at.max_width());
        match step_key(self.width(s), ev, &cfg) {
            SplitKeyOutcome::Set { value, .. } => self.resize(s, value, tx),
            // Return and Space are the keyboard's double-click. Held, they're still one.
            SplitKeyOutcome::Unhandled if plain(ev) && (ev.key == Key::Enter || matches!(&ev.key, Key::Text(t) if t == " ")) => {
                if tx.key_repeat() {
                    tx.live_only();
                } else {
                    self.reset(s, tx, false);
                }
            }
            // The app's shortcuts, and Tab.
            SplitKeyOutcome::Unhandled => return false,
        }
        true
    }
}

fn plain(ev: &KeyEvent) -> bool {
    let m = ev.mods;
    !(m.cmd || m.ctrl || m.alt || m.logo || m.shift)
}

/// A pane's divider, a child of the card's wrap: the sidebar's astride its edge, Ask's the
/// gutter before it. The keyboard comes to each between the two panes it parts and shows where it
/// is as a line down the edge; a press on one leaves the keyboard where it was, so a comment
/// being written keeps its caret through a resize.
pub fn grip(s: &App, p: &Pal, pane: Pane) -> El {
    let at = pane.state(s, pane.width(s));
    let (key, label, of) = match pane {
        Pane::Sidebar => ("sidebar-resize", "Resize Sidebar", "sidebar"),
        Pane::Ask => ("ask-resize", "Resize Ask", "ask"),
    };
    let e = el()
        .key(key)
        .role("separator")
        .orientation(Orientation::Vertical)
        .label(label)
        .controls(of)
        // Its value is the pane's width, which a reader's increment and decrement step.
        .range_value(f64::from(pane.width(s)), f64::from(at.min_width()), f64::from(at.max_width()))
        .range_step(f64::from(STEP))
        .w(GUTTER)
        .transition(Transition::none())
        .cursor(Cursor::ResizeColumn)
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| pane.drag(s, d, tx))
        .on_double_press(move |s: &mut App, tx: &mut Tx| pane.reset(s, tx, true))
        .on_step(move |s: &mut App, steps: i32, tx: &mut Tx| pane.resize(s, pane.width(s) + steps as f32 * STEP, tx))
        .on_set_value(move |s: &mut App, value: f64, tx: &mut Tx| pane.resize(s, value as f32, tx))
        .on_key(move |s: &mut App, ev: &KeyEvent, tx: &mut Tx| pane.key(s, ev, tx))
        .focusable(true)
        .keyboard_focus_only()
        .preserve_focus_on_press(true)
        .tab_always(true)
        // A ring drawn in to the strip's middle is a line: two points wide, down the edge.
        .focus_ring(1.0, -GUTTER / 2.0, p.accent);
    // Two tips: the keyboard arriving is told its own keys, and the pointer its gestures, on a
    // layer over the divider that takes no focus.
    let e = Tip::new("Resize with the arrow keys").row("Default width").keys(tips::keys("enter")).on(e);
    let e = e.child(Tip::new("Drag to resize").row("Double-click for the default width").cover());
    // A gutter wide, and as tall as the card: the card's wrap has a gutter under it too.
    match pane {
        // Before the card in the tree, which is where Tab finds it, and over the card's edge on
        // the page, which is where the pointer does.
        Pane::Sidebar => e.pin(Some(-GUTTER / 2.0), Some(0.0), None, Some(GUTTER)).paint_order(1),
        Pane::Ask => e.pin(None, Some(0.0), Some(0.0), Some(GUTTER)),
    }
}

/// While a divider is held the root hears the pointer too. A second move the drag never heard
/// means its release was lost (the divider left the window mid-drag, with its pane), and the
/// pane keeps the width the drag left it at.
pub fn watch(s: &App, root: El) -> El {
    if !s.grips.held() {
        return root;
    }
    root.chain_on_pointer_move_local_handler(PointerHandler::new(|s: &mut App, at: PointerEvent, tx: &mut Tx| {
        let mut let_go = false;
        for pane in PANES {
            if pane.grip(s).pointer([at.window_x, at.window_y]).is_some() {
                pane.save(s);
                let_go = true;
            }
        }
        if !let_go {
            tx.live_only();
        }
    }))
}

#[cfg(test)]
mod tests {
    use rune::a11y::{Action, ActionData};
    use rune::rune_json::Value;
    use rune::{ElementInfo, Env, Mods, Runtime};

    use super::*;
    use crate::data::prefs::Prefs;
    use crate::ui::theme::HEADER_HEIGHT;

    const SIDEBAR: &str = "sidebar-resize";
    const ASK: &str = "ask-resize";

    /// The window on a review with both panes open, on settings that are never saved.
    fn window_with(prefs: Prefs) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_ask(s));
        frames(&mut rt, 30);
        rt
    }

    fn window() -> Runtime<App> {
        window_with(Prefs::default())
    }

    fn frames(rt: &mut Runtime<App>, n: usize) {
        for _ in 0..n {
            rt.frame(1.0 / 60.0);
        }
    }

    fn resize(rt: &mut Runtime<App>, size: (f32, f32)) {
        rt.set_viewport(size, 1.0);
        frames(rt, 30);
    }

    fn named(rt: &Runtime<App>, key: &str) -> ElementInfo {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no element {key}"))
    }

    /// How wide the review's card is drawn.
    fn card(rt: &Runtime<App>) -> f32 {
        rt.elements().into_iter().find(|e| e.path.ends_with("card-wrap/card")).expect("the card").rect[2]
    }

    fn on_screen(rt: &Runtime<App>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key) && !e.exiting)
    }

    /// The widths of the sidebar and of Ask.
    fn widths(rt: &Runtime<App>) -> (f32, f32) {
        (rt.state.sidebar_width, rt.state.ask_width)
    }

    /// The widths the next launch would open with.
    fn saved() -> (f64, f64) {
        prefs::read(|p| (p.sidebar_width, p.ask_width))
    }

    fn key(rt: &mut Runtime<App>, key: Key, shift: bool) {
        rt.key(KeyEvent { key, mods: Mods { shift, ..Mods::default() } });
        rt.frame(1.0 / 60.0);
    }

    fn focus(rt: &mut Runtime<App>, key: &str) {
        assert!(rt.accessibility_action(key, Action::Focus, None), "{key} takes focus");
        rt.frame(1.0 / 60.0);
        assert!(named(rt, key).focused);
    }

    /// Presses the middle of `key` and leaves the button down.
    fn grab(rt: &mut Runtime<App>, key: &str) -> (f32, f32) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        (x, y)
    }

    fn node<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
        if tree.get("key").and_then(|v| v.as_str()) == Some(key) {
            return Some(tree);
        }
        tree.get("children").and_then(|c| c.as_array()).into_iter().flatten().find_map(|child| node(child, key))
    }

    #[test]
    fn the_arrows_step_a_divider_within_its_range() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        assert_eq!(widths(&rt), (300.0, 400.0));
        focus(&mut rt, SIDEBAR);
        key(&mut rt, Key::Right, false);
        assert_eq!(widths(&rt).0, 308.0, "an arrow is a small step");
        assert_eq!(named(&rt, "sidebar-slot").rect[2], 308.0, "and the edge is there at once");
        key(&mut rt, Key::Right, true);
        assert_eq!(widths(&rt).0, 340.0, "with Shift, a large one");
        key(&mut rt, Key::Left, false);
        assert_eq!(widths(&rt).0, 332.0);
        assert_eq!(saved().0, 332.0, "each step is kept");
        key(&mut rt, Key::End, false);
        key(&mut rt, Key::Right, false);
        assert_eq!(widths(&rt).0, 520.0, "End is the widest, and it stops there");
        key(&mut rt, Key::Home, false);
        key(&mut rt, Key::Left, true);
        assert_eq!(widths(&rt).0, 240.0, "Home is the narrowest, and it stops there");
        assert!(rt.state.sidebar_visible, "the keyboard doesn't close a pane from its divider");
        key(&mut rt, Key::Enter, false);
        assert_eq!((widths(&rt).0, saved().0), (300.0, 300.0), "Return goes back to the default width");

        // Ask's divider is on its left: the arrows move the divider, so Left widens the pane.
        focus(&mut rt, ASK);
        key(&mut rt, Key::Left, false);
        assert_eq!(widths(&rt).1, 408.0);
        assert_eq!(named(&rt, "ask").rect[2], 408.0);
        key(&mut rt, Key::Left, true);
        key(&mut rt, Key::Right, false);
        assert_eq!((widths(&rt).1, saved().1), (432.0, 432.0));
        key(&mut rt, Key::Home, false);
        assert_eq!(widths(&rt).1, 320.0);
        key(&mut rt, Key::End, false);
        assert_eq!(widths(&rt).1, 564.0, "End is as wide as leaves the review's card its floor");
        assert_eq!(card(&rt), crate::app::CARD_FLOOR);
        key(&mut rt, Key::Text(" ".into()), false);
        assert_eq!((widths(&rt).1, saved().1), (400.0, 400.0), "Space does too");
        assert_eq!(widths(&rt).0, 300.0, "and the sidebar was never touched");
    }

    #[test]
    fn tab_comes_to_each_divider_between_the_panes_it_parts() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let mut stops: Vec<String> = Vec::new();
        for _ in 0..200 {
            key(&mut rt, Key::Tab, false);
            let Some(at) = rt.elements().into_iter().find(|e| e.focused) else { continue };
            if stops.first() == Some(&at.path) {
                break;
            }
            stops.push(at.path);
        }
        let at = |key: &str| stops.iter().position(|path| path.ends_with(key)).unwrap_or_else(|| panic!("Tab never reached {key}: {stops:?}"));
        let (sidebar, ask) = (at(SIDEBAR), at(ASK));
        assert!(stops[sidebar - 1].contains("sidebar-slot"), "after the sidebar: {}", stops[sidebar - 1]);
        assert!(stops[sidebar + 1].contains("card-wrap/card"), "before the page: {}", stops[sidebar + 1]);
        assert!(stops[ask - 1].contains("card-wrap/card"), "after the page: {}", stops[ask - 1]);
        assert!(stops[ask + 1].contains("ask-column"), "before Ask: {}", stops[ask + 1]);
        // Where the keyboard is shows; a press on a divider leaves the keyboard where it was.
        focus(&mut rt, SIDEBAR);
        key(&mut rt, Key::Right, false);
        assert!(named(&rt, SIDEBAR).focus_visible);
        focus(&mut rt, ASK);
        let (x, y) = grab(&mut rt, SIDEBAR);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert!(named(&rt, ASK).focused && !named(&rt, SIDEBAR).focused);
    }

    #[test]
    fn a_drag_follows_the_pointer_and_stops_at_the_ends() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let (x, y) = grab(&mut rt, SIDEBAR);
        rt.pointer_move(x + 60.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(widths(&rt).0, 360.0);
        assert_eq!(named(&rt, "sidebar-slot").rect[2], 360.0, "the edge is under the pointer, not springing after it");
        assert_eq!(saved().0, 300.0, "nothing is kept until the drag ends");
        rt.pointer_move(x + 600.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(widths(&rt).0, 520.0);
        rt.pointer_move(x - 600.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(widths(&rt).0, 240.0);
        assert!(rt.state.sidebar_visible && on_screen(&rt, SIDEBAR), "however far it's dragged, the sidebar stays open");
        rt.pointer_move(x - 20.5, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(widths(&rt).0, 280.0, "a width is a whole point");
        rt.pointer_up(x - 20.5, y);
        frames(&mut rt, 4);
        assert_eq!((widths(&rt).0, saved().0), (280.0, 280.0), "the release keeps it");
        assert!(!rt.state.grips.held());

        // Ask's divider widens it to the left.
        let (x, y) = grab(&mut rt, ASK);
        rt.pointer_move(x - 50.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!((widths(&rt).1, named(&rt, "ask").rect[2]), (450.0, 450.0));
        rt.pointer_move(x + 500.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(widths(&rt).1, 320.0);
        assert!(rt.state.ask_visible);
        rt.pointer_up(x + 500.0, y);
        frames(&mut rt, 4);
        assert_eq!(saved(), (280.0, 320.0));
    }

    #[test]
    fn a_click_leaves_the_width_and_a_double_click_goes_back_to_the_default() {
        let _serial = crate::test_support::serial();
        // Widths the window has room for beside the review's card: wider, Ask would be drawn
        // narrower than chosen, and its divider would move that and not the width chosen.
        let mut rt = window_with(Prefs { sidebar_width: 420.0, ask_width: 440.0, ..Prefs::default() });
        assert_eq!(widths(&rt), (420.0, 440.0), "the widths it opens with are the ones kept");
        // A press that wobbles a point is still a click.
        let (x, y) = grab(&mut rt, SIDEBAR);
        rt.pointer_move(x + 1.0, y);
        rt.pointer_up(x + 1.0, y);
        frames(&mut rt, 120);
        assert_eq!(widths(&rt).0, 420.0);
        for key in [SIDEBAR, ASK] {
            let (x, y) = rt.find(key).expect(key);
            for _ in 0..2 {
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                rt.frame(1.0 / 60.0);
            }
        }
        assert_eq!((widths(&rt), saved()), ((300.0, 400.0), (300.0, 400.0)));
        let mid = named(&rt, "sidebar-slot").rect[2];
        assert!(mid > 300.0 && mid < 420.0, "the edge travels there: {mid}");
        assert!(rt.state.now < rt.state.panes_moving_until, "and the card's contents travel with it");
        frames(&mut rt, 60);
        assert_eq!((named(&rt, "sidebar-slot").rect[2], named(&rt, "ask").rect[2]), (300.0, 400.0));
    }

    #[test]
    fn escape_puts_a_drag_back_where_it_started() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let (x, y) = grab(&mut rt, ASK);
        rt.pointer_move(x - 120.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(widths(&rt).1, 520.0);
        key(&mut rt, Key::Escape, false);
        assert_eq!((widths(&rt).1, saved().1), (400.0, 400.0));
        assert!(!rt.state.grips.held());
        assert!(rt.state.ask_visible, "Escape ended the drag and nothing else");
        let mid = named(&rt, "ask").rect[2];
        assert!(mid > 400.0 && mid < 520.0, "the edge travels back: {mid}");
        assert!(rt.state.now < rt.state.panes_moving_until, "and the card's contents travel with it");
        rt.pointer_up(x - 120.0, y);
        frames(&mut rt, 60);
        assert_eq!((widths(&rt).1, named(&rt, "ask").rect[2]), (400.0, 400.0));
    }

    #[test]
    fn a_drag_cut_short_or_never_released_lets_go() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let (x, y) = grab(&mut rt, SIDEBAR);
        rt.pointer_move(x + 60.0, y);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.grips.held() && widths(&rt).0 == 360.0);
        // The sidebar closes under the drag (its shortcut) and takes the divider with it: Rune
        // ends the drag as cancelled, so the width is the one it started from.
        rt.update(|s, tx| crate::ui::actions::toggle_sidebar(s, tx));
        frames(&mut rt, 60);
        assert!(!on_screen(&rt, SIDEBAR) && !rt.state.grips.held());
        assert_eq!((widths(&rt).0, saved().0), (300.0, 300.0));
        rt.pointer_up(x + 60.0, y);
        frames(&mut rt, 4);

        // A grip left held with nothing to hear its release: two moves it never heard let go.
        rt.update(|s, tx| crate::ui::actions::toggle_sidebar(s, tx));
        frames(&mut rt, 60);
        rt.update(|s, _| {
            s.grips.sidebar.press(SplitDragState::Idle, Some([300.0, 400.0]));
            s.sidebar_width = 372.0;
        });
        frames(&mut rt, 2);
        rt.pointer_move(500.0, 300.0);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.grips.held(), "one move may only be ahead of the drag");
        rt.pointer_move(520.0, 300.0);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.grips.held());
        assert_eq!((widths(&rt).0, saved().0), (372.0, 372.0), "the pane stays where the drag left it");
        // And the divider drags again.
        let (x, y) = grab(&mut rt, SIDEBAR);
        rt.pointer_move(x + 20.0, y);
        rt.pointer_up(x + 20.0, y);
        frames(&mut rt, 4);
        assert_eq!((widths(&rt).0, saved().0), (392.0, 392.0));
    }

    #[test]
    fn a_screen_reader_hears_two_separators_and_sets_their_widths() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let tree = rt.accessibility_json();
        for (key, name, range, of) in
            [(SIDEBAR, "Resize Sidebar", [300.0, 240.0, 520.0, 8.0], "sidebar"), (ASK, "Resize Ask", [400.0, 320.0, 564.0, 8.0], "ask")]
        {
            let at = node(&tree, key).unwrap_or_else(|| panic!("{key} is in the tree"));
            assert_eq!((at["role"].as_str(), at["name"].as_str(), at["orientation"].as_str()), (Some("splitter"), Some(name), Some("vertical")), "{key}");
            let said: Vec<f64> = at["range"].as_array().expect("a range").iter().filter_map(Value::as_f64).collect();
            assert_eq!(said, range, "{key}: its width, the narrowest, the widest and a step");
            assert_eq!(at["controls"].as_array().map(|c| c.len()), Some(1), "{key} names the pane it sizes");
            assert!(node(&tree, of).is_some());
            let e = named(&rt, key);
            assert!(e.focusable && e.help.is_some(), "{key}");
        }
        assert!(rt.accessibility_action(SIDEBAR, Action::Increment, None));
        rt.frame(1.0 / 60.0);
        assert_eq!(widths(&rt).0, 308.0);
        assert!(rt.accessibility_action(ASK, Action::Decrement, None));
        assert!(rt.accessibility_action(ASK, Action::SetValue, Some(ActionData::NumericValue(351.4))));
        rt.frame(1.0 / 60.0);
        assert_eq!((widths(&rt), saved()), ((308.0, 351.0), (308.0, 351.0)));
        let tree = rt.accessibility_json();
        assert_eq!(node(&tree, ASK).and_then(|at| at["range"][0].as_f64()), Some(351.0), "and the new width is its value");
        assert!(rt.accessibility_action(SIDEBAR, Action::SetValue, Some(ActionData::NumericValue(900.0))));
        rt.frame(1.0 / 60.0);
        assert_eq!(widths(&rt).0, 520.0, "a value past the range stops at its end");
        assert_eq!(saved(), (520.0, 351.0));
    }

    #[test]
    fn a_closed_pane_has_no_divider_and_the_header_above_one_still_moves_the_window() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        // The dividers start under the header, so a press in the header at a divider's x is the
        // header's: it moves the window and no width.
        for key in [SIDEBAR, ASK] {
            let grip = named(&rt, key).rect;
            assert!(grip[1] >= HEADER_HEIGHT, "{key} starts under the header: {grip:?}");
            let (x, y) = (grip[0] + grip[2] / 2.0, HEADER_HEIGHT / 2.0);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(x + 80.0, y);
            rt.frame(1.0 / 60.0);
            assert!(!rt.state.grips.held(), "{key}");
            rt.pointer_up(x + 80.0, y);
            frames(&mut rt, 2);
        }
        assert_eq!(widths(&rt), (300.0, 400.0));
        // Closing a pane takes its divider at once, and the pane still leaves on its spring.
        rt.update(|s, tx| {
            crate::ui::actions::toggle_sidebar(s, tx);
            crate::ui::actions::toggle_ask(s, tx);
        });
        frames(&mut rt, 3);
        assert!(!on_screen(&rt, SIDEBAR) && !on_screen(&rt, ASK));
        let (sidebar, ask) = (named(&rt, "sidebar-slot").rect[2], named(&rt, "ask-column").rect[2]);
        assert!(sidebar > 0.0 && sidebar < 300.0 && ask > 0.0 && ask < 408.0, "mid-way: {sidebar}, {ask}");
        frames(&mut rt, 60);
        assert_eq!((named(&rt, "sidebar-slot").rect[2], named(&rt, "ask-column").rect[2]), (0.0, 0.0));
        assert_eq!(widths(&rt), (300.0, 400.0), "closed, a pane keeps its width");
    }

    #[test]
    fn the_panes_fit_a_window_by_what_the_reviews_card_needs() {
        use crate::app::Fit;
        // No Ask, or a window not yet measured: nothing is held.
        assert_eq!(Fit::of(900.0, Some(300.0), None), Fit::default());
        assert_eq!(Fit::of(0.0, Some(300.0), Some(400.0)), Fit::default());
        // Room for everything: Ask may be as wide as leaves the card 360.
        assert_eq!(Fit::of(1240.0, Some(300.0), Some(400.0)), Fit { ask: Some(564.0), sidebar_capped: false });
        // Less: Ask gives way first, down to its narrowest.
        assert_eq!(Fit::of(1000.0, Some(300.0), Some(400.0)), Fit { ask: Some(324.0), sidebar_capped: false });
        // Then the sidebar is held to its compact width.
        assert_eq!(Fit::of(900.0, Some(300.0), Some(400.0)), Fit { ask: Some(320.0), sidebar_capped: true });
        // A sidebar already that narrow, or closed, isn't held.
        assert_eq!(Fit::of(900.0, Some(240.0), Some(400.0)), Fit { ask: Some(320.0), sidebar_capped: false });
        assert_eq!(Fit::of(700.0, None, Some(400.0)), Fit { ask: Some(320.0), sidebar_capped: false });
    }

    #[test]
    fn ask_gives_the_reviews_card_room_in_a_small_window_and_keeps_the_width_chosen() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let drawn = |rt: &Runtime<App>| (named(rt, "sidebar-slot").rect[2], card(rt), named(rt, "ask").rect[2]);
        assert_eq!(drawn(&rt), (300.0, 524.0, 400.0));
        resize(&mut rt, (1000.0, 820.0));
        assert_eq!(drawn(&rt), (300.0, 360.0, 324.0), "Ask is as wide as leaves the card its floor");
        assert_eq!((widths(&rt), saved()), ((300.0, 400.0), (300.0, 400.0)), "and neither chosen width changed");
        let tree = rt.accessibility_json();
        let said: Vec<f64> = node(&tree, ASK).expect("Ask's divider")["range"].as_array().expect("a range").iter().filter_map(Value::as_f64).collect();
        assert_eq!(said, vec![324.0, 320.0, 324.0, 8.0], "a screen reader hears the width drawn, and how far it goes");

        // A drag starts from the drawn edge, goes no wider, and leaves the chosen width alone.
        let (x, y) = grab(&mut rt, ASK);
        rt.pointer_move(x + 3.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!((rt.state.ask_shown(), named(&rt, "ask").rect[2]), (321.0, 321.0), "the edge follows the pointer from where it was drawn");
        rt.pointer_move(x - 200.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.ask_shown(), 324.0, "no wider than leaves the card its floor");
        rt.pointer_move(x + 2.0, y);
        rt.pointer_up(x + 2.0, y);
        frames(&mut rt, 4);
        assert_eq!(rt.state.ask_shown(), 322.0);
        assert_eq!((widths(&rt).1, saved().1), (400.0, 400.0), "the drag neither changes nor saves the width chosen");

        // Smaller still, Ask is at its narrowest and the sidebar is held to its compact width.
        resize(&mut rt, (900.0, 820.0));
        assert!(!rt.state.compact.get() && rt.state.sidebar_capped());
        assert_eq!(drawn(&rt), (250.0, 314.0, 320.0));
        let (x, y) = grab(&mut rt, SIDEBAR);
        rt.pointer_move(x - 6.0, y);
        rt.pointer_up(x - 6.0, y);
        frames(&mut rt, 4);
        assert_eq!((rt.state.sidebar_shown(), widths(&rt).0, saved().0), (244.0, 300.0, 300.0), "its divider moves the drawn width, as in a compact window");

        // Ask closed, the window has room for the sidebar chosen; wide again, for both.
        rt.update(|s, tx| crate::ui::actions::toggle_ask(s, tx));
        frames(&mut rt, 60);
        assert_eq!(named(&rt, "sidebar-slot").rect[2], 300.0);
        rt.update(|s, tx| crate::ui::actions::toggle_ask(s, tx));
        resize(&mut rt, (1240.0, 820.0));
        frames(&mut rt, 60);
        assert_eq!(drawn(&rt), (300.0, 524.0, 400.0));
    }

    #[test]
    fn a_compact_drag_starts_at_the_drawn_edge_and_keeps_the_chosen_width() {
        let _serial = crate::test_support::serial();
        let mut rt = window_with(Prefs { sidebar_width: 420.0, ask_width: 520.0, ..Prefs::default() });
        resize(&mut rt, (760.0, 820.0));
        assert!(rt.state.compact.get());
        assert_eq!((rt.state.sidebar_shown(), named(&rt, "sidebar-slot").rect[2]), (250.0, 250.0), "in a compact window the sidebar holds at its widest");
        let (x, y) = grab(&mut rt, SIDEBAR);
        rt.pointer_move(x - 4.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!((rt.state.sidebar_shown(), named(&rt, "sidebar-slot").rect[2]), (246.0, 246.0), "the edge follows the pointer from where it was drawn");
        assert_eq!(rt.state.sidebar_width, 420.0, "the wide width is untouched");
        rt.pointer_move(x + 100.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.sidebar_shown(), 250.0, "a compact drag goes no wider than the compact maximum");
        rt.pointer_move(x - 200.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.sidebar_shown(), 240.0);
        rt.pointer_up(x - 200.0, y);
        frames(&mut rt, 4);
        assert_eq!((rt.state.sidebar_width, saved().0), (420.0, 420.0), "the drag neither changes nor saves the wide width");
        resize(&mut rt, (1240.0, 820.0));
        frames(&mut rt, 30);
        assert!(!rt.state.compact.get());
        assert_eq!((rt.state.sidebar_shown(), named(&rt, "sidebar-slot").rect[2]), (420.0, 420.0), "wide again, it is the width chosen");
        resize(&mut rt, (760.0, 820.0));
        assert_eq!(rt.state.sidebar_shown(), 250.0, "back in a compact window, it starts from the compact maximum");
    }

    #[test]
    fn the_arrows_and_reset_in_a_compact_window_follow_the_compact_range_and_keep_the_chosen_width() {
        let _serial = crate::test_support::serial();
        let mut rt = window_with(Prefs { sidebar_width: 420.0, ask_width: 520.0, ..Prefs::default() });
        resize(&mut rt, (760.0, 820.0));
        focus(&mut rt, SIDEBAR);
        key(&mut rt, Key::Left, false);
        assert_eq!(rt.state.sidebar_shown(), 242.0, "stepped from the drawn 250, not the chosen 420");
        assert_eq!((rt.state.sidebar_width, saved().0), (420.0, 420.0));
        key(&mut rt, Key::End, false);
        assert_eq!(rt.state.sidebar_shown(), 250.0, "End stops at the compact maximum");
        key(&mut rt, Key::Home, false);
        assert_eq!(rt.state.sidebar_shown(), 240.0);
        let tree = rt.accessibility_json();
        let at = node(&tree, SIDEBAR).unwrap_or_else(|| panic!("{SIDEBAR} is in the tree"));
        let said: Vec<f64> = at["range"].as_array().expect("a range").iter().filter_map(Value::as_f64).collect();
        assert_eq!(said, vec![240.0, 240.0, 250.0, 8.0], "a screen reader hears the compact range");
        key(&mut rt, Key::Enter, false);
        assert_eq!(rt.state.sidebar_shown(), 250.0, "Return goes back to the default, held to the compact maximum");
        assert_eq!((rt.state.sidebar_width, saved().0), (420.0, 420.0));
        // A double-click on the divider follows the same rule.
        key(&mut rt, Key::Home, false);
        assert_eq!(rt.state.sidebar_shown(), 240.0);
        let (x, y) = rt.find(SIDEBAR).expect(SIDEBAR);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
        }
        frames(&mut rt, 60);
        assert_eq!((rt.state.sidebar_shown(), named(&rt, "sidebar-slot").rect[2]), (250.0, 250.0), "the edge goes back to the compact default");
        assert_eq!((rt.state.sidebar_width, saved().0), (420.0, 420.0), "and the wide width stays chosen");
    }
}
