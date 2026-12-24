use rune::{Align, Beat, Easing, El, Key, KeyEvent, LiveRegion, MotionIntent, Sequence, Side, Spring, SpringPair, TextStyle, Transition, Tx, el};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Toast, ToastEntry, ToastEvent, ToastPage, ToastRegion, ToastStack, toast_stack};

use crate::app::App;
use crate::data::store::{Reversal, Said};
use crate::ui::theme::{GUTTER, shade};

const MAX_WIDTH: f32 = 360.0;
const PAD_Y: f32 = 5.0;
const PAD_X: f32 = 14.0;
const RADIUS: f32 = 15.0;
const GAP: f32 = 8.0;
const UNDO_WIDTH: f32 = 46.0;
const UNDO_INSET: f32 = 5.0;
const UNDO_GAP: f32 = 10.0;
const ROOM: f32 = 200.0;
const ACTION_SECS: f64 = 6.0;
const MOVED_ON: &str = "It’s changed since. There’s nothing to undo.";
pub const NOTHING_TO_UNDO: &str = "There’s nothing to undo.";

static RING: [Beat; 3] =
    [Beat::new(0.0).opacity(0.0), Beat::new(0.12).opacity(1.0).easing(Easing::EASE_OUT), Beat::new(0.6).opacity(0.0).easing(Easing::EASE_OUT)];

pub struct Shown {
    said: Said,
    secs: f64,
    rung: u32,
}

#[derive(Default)]
pub struct Toasts {
    stack: ToastStack<Shown>,
    hovered: bool,
    focused: bool,
}

impl Toasts {
    pub fn is_empty(&self) -> bool {
        self.stack.entries().is_empty()
    }

    fn step(&mut self, event: ToastEvent<Shown>, now: f64) -> bool {
        let before: Vec<(u64, u32)> = self.marks();
        drop(self.stack.step(event));
        if self.is_empty() {
            (self.hovered, self.focused) = (false, false);
        } else if (self.hovered || self.focused) && !self.stack.stack().expanded() {
            // The kit folds a stack down to its last toast, as Sonner does, where the next
            // pointer move opens it again. Nothing has to move here: it's still attended.
            drop(self.stack.step(ToastEvent::PointerOver { now }));
        }
        before != self.marks()
    }

    fn marks(&self) -> Vec<(u64, u32)> {
        self.stack.entries().iter().map(|e| (e.id, e.options.rung)).collect()
    }

    fn attend(&mut self, now: f64) {
        let event = if self.hovered || self.focused { ToastEvent::PointerOver { now } } else { ToastEvent::PointerLeft { now } };
        self.step(event, now);
    }

    fn arm(&self, tx: &mut Tx) {
        if let Some(due) = self.stack.next_due() {
            tx.wake_at(due);
        }
    }

    fn undoable(&self) -> Option<(u64, &Reversal)> {
        self.stack.entries().iter().rev().find_map(|e| Some((e.id, e.options.said.undo.as_ref()?)))
    }
}

pub fn undo_title(s: &App) -> Option<String> {
    let (_, Reversal::Hold { was, set, .. }) = s.toasts.undoable()?;
    let what = match (set, was) {
        (Some((hold, _)), _) if hold.muted() => "Mute",
        (Some(_), _) => "Snooze",
        (None, Some(was)) if was.hold.muted() => "Unmute",
        (None, _) => "Unsnooze",
    };
    Some(format!("Undo {what}"))
}

pub fn undo(s: &mut App, tx: &mut Tx) {
    match s.toasts.undoable().map(|(id, undo)| (id, undo.clone())) {
        Some((id, undo)) => take_back(s, id, &undo, tx),
        None => s.store.show(NOTHING_TO_UNDO),
    }
}

pub fn undo_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let ours =
        !tx.text_focused() && s.toasts.undoable().is_some() && crate::ui::actions::keys_for("undo").is_some_and(|keys| keys.to_chord().matches_tx(ev, tx));
    if ours {
        crate::ui::actions::dispatch(s, tx, "undo", undo);
    }
    ours
}

fn room(height: f32) -> usize {
    ((height / ROOM) as usize).clamp(1, toast_stack::VISIBLE)
}

fn seconds(said: &Said) -> f64 {
    let words = said.text.split_whitespace().count() as f64;
    let read = (1.5 + words * 0.3).clamp(2.5, 8.0);
    if said.undo.is_some() { read.max(ACTION_SECS) } else { read }
}

fn key(said: &Said) -> String {
    match &said.undo {
        Some(Reversal::Hold { id, .. }) => format!("{}\u{1f}{id}", said.text),
        None => said.text.clone(),
    }
}

pub fn poll(s: &mut App, clock: f64, tx: &mut Tx, snapped: bool) -> bool {
    let toasts = &mut s.toasts;
    // Nobody reads a toast in a window they can't see. Rune runs a poll each time that changes.
    let page = if tx.window_visible() { ToastPage::Shown } else { ToastPage::Hidden };
    if page != toasts.stack.page() {
        toasts.step(ToastEvent::Page { page, now: clock }, clock);
    }
    let mut changed = false;
    let said = if s.windows.hears() { s.store.take_said() } else { Vec::new() };
    for said in said {
        tx.announce(said.text.clone(), LiveRegion::Polite);
        let (key, secs) = (key(&said), seconds(&said));
        let rung = toasts.stack.front().filter(|e| e.key == key).map_or(0, |e| e.options.rung + 1);
        changed |= toasts.step(ToastEvent::Shown { key, options: Shown { said, secs, rung }, secs: Some(secs), now: clock }, clock);
    }
    changed |= toasts.step(ToastEvent::Tick { now: clock }, clock);
    toasts.arm(tx);
    // One coming or going on its own plays its transition: nothing in the window asked for
    // this commit, and Rune lands those at once.
    if changed && !snapped {
        tx.animated();
    }
    changed
}

pub fn focus(s: &mut App, tx: &mut Tx) {
    let Some(front) = s.toasts.stack.front() else { return };
    match front.options.said.undo {
        Some(_) => tx.focus_in(element(front.id), "undo", true),
        None => tx.focus(element(front.id), true),
    }
}

fn close(s: &mut App, id: u64) {
    let now = s.now;
    s.toasts.step(ToastEvent::Dismissed { id: Some(id), now }, now);
}

fn take_back(s: &mut App, id: u64, undo: &Reversal, tx: &mut Tx) {
    tx.instant();
    close(s, id);
    if s.store.undo(undo) {
        tx.announce("Undone", LiveRegion::Polite);
        if let Some(selected) = &s.store.selected_id {
            tx.scroll_into_view(format!("rows/{selected}"));
        }
    } else {
        s.store.show(MOVED_ON);
    }
}

fn element(id: u64) -> String {
    format!("toast-{id}")
}

fn pill(id: u64) -> String {
    format!("pill-{id}")
}

fn presence() -> Transition {
    let rise = Transition::offset(0.0, 8.0).combined(Transition::opacity());
    Transition::asymmetric(rise, Transition::opacity()).springs(SpringPair::new(Spring::new(0.22, 0.0), Spring::new(0.15, 0.0)))
}

/// The font the kit sets a toast's title in, which a message is measured in.
fn title_font(k: &Kit) -> TextStyle {
    TextStyle { line_height: k.text_size(20.0), ..k.ty.ui_medium }
}

fn width(k: &Kit, said: &Said) -> f32 {
    let words = rune::text::measure(&said.text, &[], title_font(k), None).0.ceil() + 1.0;
    let wide = (PAD_X + words + trailing(said)).min(MAX_WIDTH);
    (wide / 2.0).ceil() * 2.0
}

fn trailing(said: &Said) -> f32 {
    if said.undo.is_some() { UNDO_GAP + UNDO_WIDTH + UNDO_INSET } else { PAD_X }
}

pub fn layer(s: &App, k: &Kit, window: (f32, f32)) -> Option<El> {
    let entries = s.toasts.stack.entries();
    if entries.is_empty() {
        return None;
    }
    let shown = &entries[entries.len().saturating_sub(room(window.1))..];
    let wide = MAX_WIDTH.min(window.0);
    let (left, foot) = (((window.0 - wide) / 2.0).max(0.0).round(), GUTTER + 20.0);
    let front = crate::ui::overlay::front(s);
    let mut region = ToastRegion::new().gap(GAP);
    if front.is_none() {
        region = region.pin(Some(left), None, None, Some(foot));
    }
    for entry in shown {
        region = region.toast(toast(k, entry, s.now));
    }
    let region = region
        .build(k)
        .label("Messages")
        .w(wide)
        .items_center()
        .on_hover_change(|s: &mut App, over, tx: &mut Tx| {
            s.toasts.hovered = over;
            s.toasts.attend(tx.clock());
            s.toasts.arm(tx);
        })
        .on_focus_within_change(|s: &mut App, within, tx: &mut Tx| {
            s.toasts.focused = within;
            s.toasts.attend(tx.clock());
            s.toasts.arm(tx);
        })
        .on_key(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            if ev.mods != Default::default() {
                return false;
            }
            match ev.key {
                Key::Escape => {
                    tx.blur();
                    let now = tx.clock();
                    s.toasts.focused = false;
                    s.toasts.step(ToastEvent::Escape { now }, now);
                    s.toasts.attend(now);
                    s.toasts.arm(tx);
                    true
                }
                Key::Delete | Key::Backspace => {
                    let Some(id) = s.toasts.stack.entries().iter().map(|e| e.id).find(|id| tx.focus_within(&element(*id))) else { return false };
                    tx.instant();
                    close(s, id);
                    focus(s, tx);
                    true
                }
                _ => false,
            }
        });
    Some(match front {
        Some(front) => {
            region.anchored_rect([left, window.1 - foot, wide, 0.0], Side::Top, Align::Start, 0.0).anchored_margin(0.0).anchored_scope(front).modal_exempt(true)
        }
        None => region,
    })
}

fn toast(k: &Kit, entry: &ToastEntry<Shown>, now: f64) -> El {
    let (id, shown) = (entry.id, &entry.options);
    let mut toast = Toast::new(element(id), shown.said.text.clone()).width(width(k, &shown.said)).wrap_title(true).live_region(LiveRegion::Off);
    if let Some(undo) = &shown.said.undo {
        let undo = undo.clone();
        let button = Button::new("Undo")
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Small)
            .shortcut(crate::ui::actions::keys_label("undo"))
            .on_press(move |s: &mut App, tx: &mut Tx| take_back(s, id, &undo, tx))
            .build(k)
            .key("undo")
            .w(UNDO_WIDTH)
            .radius(RADIUS - UNDO_INSET);
        // At the end of the message's line, whose words keep clear of it (`trailing`): the kit's
        // own action row is a second line, indented for an icon these toasts don't have. The
        // bar along the foot says how long the offer stands.
        let actions = el().key("actions").pin(None, Some(0.0), Some(UNDO_INSET), Some(0.0)).center_y().child(button);
        toast = toast.child(actions).countdown(entry.timer, shown.secs, now).progress_height(2.0);
    }
    if shown.rung > 0 {
        toast = toast.child(
            el().key(format!("ring-{}", shown.rung))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(RADIUS)
                .border(1.0, k.c.border_active)
                .sequence(Sequence::new(&RING))
                .motion_intent(MotionIntent::PULSE)
                .inert()
                .a11y_hidden(),
        );
    }
    let mut toast = toast
        .build(k)
        .py(PAD_Y)
        .pl(PAD_X)
        .pr(trailing(&shown.said))
        .radius(RADIUS)
        .clip_rounded(RADIUS)
        .fill(k.c.surface_float)
        .border(1.0, k.c.border_base)
        .transition(Transition::none())
        .a11y_action("dismiss", "Dismiss", move |s: &mut App, _: &mut Tx| close(s, id));
    if shown.said.undo.is_none() {
        toast = toast.focusable(true).tab_index(-1).keyboard_focus_only().no_focus_ring();
    }
    let shadow = shade(if k.dark { 0.4 } else { 0.1 });
    let around = el().key(pill(id)).radius(RADIUS).shadow(4.0, 14.0, shadow).focus_ring_for(element(id), 2.0, 2.0, k.c.border_focus);
    around.child(toast).transition(presence()).enter_in_instant()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Runtime};

    use super::*;
    use crate::data::prefs::{self, Prefs};

    fn window() -> Runtime<App> {
        sized((1240.0, 820.0))
    }

    fn sized(size: (f32, f32)) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime(size, Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_to_review(s));
        pass(&mut rt, 0.5);
        rt
    }

    fn rect(rt: &Runtime<App>, id: u64) -> [f32; 4] {
        rt.presented(&element(id)).unwrap_or_else(|| panic!("toast {id} is drawn")).0
    }

    fn undo_keys() -> KeyEvent {
        let mac = cfg!(target_os = "macos");
        KeyEvent { key: Key::Text("z".into()), mods: rune::Mods { cmd: mac, ctrl: !mac, ..Default::default() } }
    }

    fn pass(rt: &mut Runtime<App>, seconds: f64) {
        for _ in 0..(seconds * 60.0).round() as usize {
            rt.frame(1.0 / 60.0);
        }
    }

    fn say(rt: &mut Runtime<App>, messages: &[&str]) {
        rt.update(|s, _| messages.iter().for_each(|m| s.store.show(m)));
        pass(rt, 0.1);
    }

    fn texts(rt: &Runtime<App>) -> Vec<String> {
        rt.state.toasts.stack.entries().iter().map(|e| e.options.said.text.clone()).collect()
    }

    fn drawn(rt: &mut Runtime<App>, id: u64) -> bool {
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        rt.find(&element(id)).is_some()
    }

    #[test]
    fn messages_stack_and_one_said_again_rings_instead() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        say(&mut rt, &["Copied link", "Approved"]);
        assert_eq!(texts(&rt), ["Copied link", "Approved"]);
        let (older, newer) = (rt.find("toast-1").unwrap(), rt.find("toast-2").unwrap());
        assert!(newer.1 > older.1, "the newest sits lowest: {older:?} {newer:?}");
        assert_eq!(rt.find_all_by_role("status", "Approved").len(), 1, "each is a status in the tree");

        assert!(rt.find("toast-2/ring-1").is_none());
        say(&mut rt, &["Approved"]);
        assert_eq!(texts(&rt), ["Copied link", "Approved"]);
        assert!(rt.find("toast-2/ring-1").is_some());
        say(&mut rt, &["Approved"]);
        assert!(rt.find("toast-2/ring-2").is_some(), "and again each time");

        say(&mut rt, &["Copied link"]);
        assert_eq!(texts(&rt), ["Approved", "Copied link"]);

        say(&mut rt, &["One", "Two"]);
        assert_eq!(texts(&rt), ["Approved", "Copied link", "One", "Two"]);
        assert!(!drawn(&mut rt, 2) && drawn(&mut rt, 3) && drawn(&mut rt, 5));
    }

    #[test]
    fn a_toast_goes_when_its_time_is_up() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        say(&mut rt, &["Copied"]);
        pass(&mut rt, 2.2);
        assert_eq!(texts(&rt), ["Copied"]);
        pass(&mut rt, 0.4);
        assert!(rt.state.toasts.is_empty() && !drawn(&mut rt, 1));

        say(&mut rt, &["Only reviews waiting on you and your own open merge requests can be snoozed."]);
        pass(&mut rt, 5.0);
        assert_eq!(texts(&rt).len(), 1);
        pass(&mut rt, 3.2);
        assert!(rt.state.toasts.is_empty());
    }

    #[test]
    fn only_what_shows_counts_as_a_change() {
        let said = |text: &str| Shown { said: Said { text: text.into(), undo: None }, secs: 3.0, rung: 0 };
        let shown = |text: &str, now: f64| ToastEvent::Shown { key: text.into(), options: said(text), secs: Some(3.0), now };
        let mut toasts = Toasts::default();
        assert!(toasts.step(shown("Copied", 0.0), 0.0));
        assert!(!toasts.step(ToastEvent::Tick { now: 1.0 }, 1.0), "a poll with nothing due redraws nothing");
        assert!(!toasts.step(ToastEvent::Page { page: ToastPage::Hidden, now: 1.0 }, 1.0));
        assert!(!toasts.step(ToastEvent::Tick { now: 60.0 }, 60.0), "held while the window is hidden");
        assert!(!toasts.step(ToastEvent::Page { page: ToastPage::Shown, now: 60.0 }, 60.0));
        assert_eq!(toasts.stack.next_due(), Some(62.0), "the two seconds it had left");
        assert!(toasts.step(ToastEvent::Tick { now: 62.0 }, 62.0));
        assert!(toasts.is_empty());
    }

    #[test]
    fn toasts_come_and_go_under_reduce_motion() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        rt.set_system_reduced_motion(true);
        say(&mut rt, &["Copied"]);
        assert!(drawn(&mut rt, 1));
        say(&mut rt, &["Copied"]);
        assert_eq!(texts(&rt), ["Copied"]);
        pass(&mut rt, 2.8);
        assert!(rt.state.toasts.is_empty() && !drawn(&mut rt, 1));
    }

    #[test]
    fn timers_wait_while_the_pointer_is_on_the_stack() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        say(&mut rt, &["Copied"]);
        pass(&mut rt, 0.9);
        let (x, y) = rt.find("toast-1").unwrap();
        rt.pointer_move(x, y);
        pass(&mut rt, 6.0);
        assert_eq!(texts(&rt), ["Copied"], "read for as long as the pointer rests on it");

        rt.pointer_move(10.0, 10.0);
        pass(&mut rt, 1.2);
        assert_eq!(texts(&rt), ["Copied"]);
        pass(&mut rt, 0.6);
        assert!(rt.state.toasts.is_empty());
    }

    #[test]
    fn timers_wait_while_the_window_is_out_of_sight() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        say(&mut rt, &["Copied"]);
        pass(&mut rt, 0.9);
        rt.set_live_visible(false);
        pass(&mut rt, 6.0);
        assert_eq!(texts(&rt), ["Copied"]);
        rt.set_live_visible(true);
        pass(&mut rt, 1.2);
        assert_eq!(texts(&rt), ["Copied"]);
        pass(&mut rt, 0.6);
        assert!(rt.state.toasts.is_empty());
    }

    #[test]
    fn the_keyboard_reaches_a_message_dismisses_it_and_leaves() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        say(&mut rt, &["Copied link", "Approved", "Refreshed"]);
        assert!(rt.find("toast-3/top/close").is_none(), "no close button to aim at");
        let dismiss = told(&rt, 3)["customActions"]
            .as_array()
            .and_then(|a| a.iter().find(|a| a["description"] == "Dismiss"))
            .and_then(|a| a["id"].as_i64())
            .expect("Dismiss");
        assert!(rt.accessibility_action("toast-3", rune::a11y::Action::CustomAction, Some(rune::a11y::ActionData::CustomAction(dismiss as i32))));
        pass(&mut rt, 0.1);
        assert_eq!(texts(&rt), ["Copied link", "Approved"], "Dismiss is an action a screen reader offers");

        rt.click("toast-2");
        pass(&mut rt, 0.1);
        rt.pointer_move(10.0, 10.0);
        pass(&mut rt, 0.1);
        assert!(!rt.state.toasts.focused && !rt.state.toasts.hovered);

        rt.update(focus);
        pass(&mut rt, 6.0);
        assert!(rt.state.toasts.focused);
        assert_eq!(focused(&rt).as_deref(), Some("toast-2"));
        assert_eq!(texts(&rt), ["Copied link", "Approved"]);

        rt.key(rune::KeyEvent::from(rune::Key::Delete));
        pass(&mut rt, 0.1);
        assert_eq!(texts(&rt), ["Copied link"]);
        assert_eq!(focused(&rt).as_deref(), Some("toast-1"));
        assert!(rt.state.toasts.focused);

        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        pass(&mut rt, 0.1);
        assert!(!rt.state.toasts.focused);
        assert_eq!(texts(&rt), ["Copied link"]);
        pass(&mut rt, 3.0);
        assert!(rt.state.toasts.is_empty());
    }

    #[test]
    fn undo_on_a_snooze_puts_the_request_back() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let ids: Vec<String> = rt.state.store.visible_items().iter().map(|m| m.id.clone()).collect();
        let (first, second) = (ids[0].clone(), ids[1].clone());
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&first));
        rt.update(|s, tx| {
            crate::ui::menus::run_snooze(s, tx, &ids[0], "snooze-change");
        });
        pass(&mut rt, 0.1);
        assert!(rt.state.store.hold_of(&first).is_some());
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&second), "the selection moved on with the row");
        assert_eq!(texts(&rt), ["Snoozed until it changes"]);

        pass(&mut rt, 5.0);
        rt.click("undo");
        assert!(rt.state.store.hold_of(&first).is_none());
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&first), "and came back with it");
        assert_eq!(rt.state.store.visible_items().iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids);
        assert!(rt.state.toasts.is_empty() && !drawn(&mut rt, 1), "the toast goes with the press");

        rt.update(|s, _| {
            s.store.snooze(&ids[0], crate::data::snooze::Hold::Change);
            s.store.snooze(&ids[1], crate::data::snooze::Hold::Change);
        });
        pass(&mut rt, 0.1);
        assert_eq!(texts(&rt), ["Snoozed until it changes", "Snoozed until it changes"]);
        rt.click("toast-2/actions/undo");
        assert!(rt.state.store.hold_of(&first).is_none() && rt.state.store.hold_of(&second).is_some());
    }

    #[test]
    fn undo_is_pressed_over_a_panel_or_a_sheet_and_leaves_it_open() {
        let _serial = crate::test_support::serial();
        let covers: [(&str, fn(&mut App, &mut Tx), fn(&App) -> bool); 5] = [
            ("the inbox", crate::ui::inbox::toggle, |s| s.inbox_open),
            ("the review panel", crate::ui::actions::review, |s| s.review_panel.is_some()),
            ("Settings", crate::ui::actions::show_settings, |s| s.settings_open),
            ("What’s New", crate::ui::whats_new::show, |s| s.whats_new.is_some()),
            (
                "Insights",
                |s, tx| {
                    crate::data::prefs::update(|p| p.experimental_insights = true);
                    crate::ui::insights::show(s, tx)
                },
                crate::ui::insights::is_open,
            ),
        ];
        for (what, open, is_open) in covers {
            let mut rt = window();
            let other = rt.state.store.visible_items()[1].id.clone();
            rt.update(|s, _| s.store.snooze(&other, crate::data::snooze::Hold::Change));
            pass(&mut rt, 0.5);
            let at = rt.presented(&pill(1)).expect("the toast");
            rt.update(open);
            rt.frame(1.0 / 60.0);
            let now = rt.presented(&pill(1)).expect("the toast");
            assert!(now.0 == at.0 && now.1 > 0.99, "{what} opening doesn't move the toast or bring it in afresh: {now:?}");
            pass(&mut rt, 0.5);
            assert!(is_open(&rt.state) && rt.state.store.hold_of(&other).is_some(), "{what} is open with the toast still up");
            assert_eq!(rt.presented(&pill(1)).map(|(rect, _)| rect), Some(at.0), "the toast is where it was");
            rt.click("undo");
            pass(&mut rt, 0.1);
            assert!(rt.state.store.hold_of(&other).is_none(), "Undo is pressed over {what}");
            assert!(is_open(&rt.state), "{what} stays open");
        }
    }

    #[test]
    fn a_toast_takes_only_its_own_presses_and_the_keyboard_reaches_it_over_a_sheet() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let ids: Vec<String> = rt.state.store.visible_items().iter().map(|m| m.id.clone()).collect();
        let row = |rt: &Runtime<App>, id: &str| rt.find(&format!("rows/{id}")).expect("its row");
        let press = |rt: &mut Runtime<App>, (x, y): (f32, f32)| {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            pass(rt, 0.1);
        };
        say(&mut rt, &["Copied link"]);
        let at = row(&rt, &ids[1]);
        press(&mut rt, at);
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&ids[1]));

        rt.update(crate::ui::inbox::toggle);
        pass(&mut rt, 0.3);
        let at = row(&rt, &ids[0]);
        press(&mut rt, at);
        assert!(!rt.state.inbox_open);
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&ids[1]), "the row under the panel's scrim isn't opened");

        rt.update(crate::ui::actions::show_settings);
        pass(&mut rt, 0.5);
        rt.update(focus);
        pass(&mut rt, 0.1);
        assert!(rt.state.toasts.focused, "the keyboard is on the toast");
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        pass(&mut rt, 0.1);
        assert!(!rt.state.toasts.focused && rt.state.settings_open, "Escape leaves the toast, and the sheet stays");
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        pass(&mut rt, 0.1);
        assert!(!rt.state.settings_open, "the next one closes the sheet");
    }

    #[test]
    fn an_undo_that_came_too_late_says_so() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let first = rt.state.store.selected_id.clone().expect("a request is open");
        rt.update(|s, tx| {
            crate::ui::menus::run_snooze(s, tx, &first, "snooze-change");
        });
        pass(&mut rt, 0.1);
        rt.update(|s, _| s.store.unsnooze(&first));
        pass(&mut rt, 0.1);
        assert_eq!(texts(&rt), ["Snoozed until it changes", "Unsnoozed"]);

        rt.click("toast-1/actions/undo");
        pass(&mut rt, 0.1);
        assert!(rt.state.store.hold_of(&first).is_none(), "nothing is taken back: there is no snooze left to");
        assert_eq!(texts(&rt), ["Unsnoozed", MOVED_ON], "the toast goes, and the press is answered");
    }

    fn told(rt: &Runtime<App>, id: u64) -> rune::rune_json::Value {
        fn find<'a>(v: &'a rune::rune_json::Value, key: &str) -> Option<&'a rune::rune_json::Value> {
            if v["key"] == key {
                return Some(v);
            }
            v["children"].as_array()?.iter().find_map(|c| find(c, key))
        }
        find(&rt.accessibility_json(), &element(id)).cloned().unwrap_or_else(|| panic!("toast {id} is in the accessibility tree"))
    }

    fn focused(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key)
    }

    #[test]
    fn a_message_is_a_pill_as_wide_as_its_words_and_no_wider_than_the_limit() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        say(&mut rt, &["Copied", "Copied maya/batched-exports"]);
        let (short, longer) = (rect(&rt, 1), rect(&rt, 2));
        assert_eq!((short[3], longer[3]), (30.0, 30.0), "each a line tall, as the pill it replaced");
        assert!(short[2] < 90.0 && longer[2] > short[2] + 100.0 && longer[2] < 240.0, "as wide as its words: {short:?} {longer:?}");
        for r in [short, longer] {
            assert_eq!(r[0] + r[2] / 2.0, 620.0, "centred over the window's foot: {r:?}");
            assert_eq!((r[0].fract(), r[2].fract()), (0.0, 0.0), "on whole points: {r:?}");
        }
        let words = rt.presented("toast-2/top/content/title").expect("its words").0;
        assert_eq!((words[0] - longer[0], longer[0] + longer[2] - words[0] - words[2]), (PAD_X, PAD_X), "the same space at both ends");

        say(&mut rt, &["Only reviews waiting on you and your own open merge requests can be snoozed."]);
        let long = rect(&rt, 3);
        assert_eq!(long[2], MAX_WIDTH);
        assert_eq!(long[3], 50.0, "two lines");
        assert_eq!(long[0] + long[2] / 2.0, 620.0);
    }

    #[test]
    fn a_wider_message_coming_or_going_moves_the_others_only_up_and_down() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        say(&mut rt, &["Copied"]);
        pass(&mut rt, 0.5);
        let before = rect(&rt, 1);
        rt.update(|s, _| s.store.show("Only reviews waiting on you and your own open merge requests can be snoozed."));
        let mut lowest = before[1];
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
            let now = rect(&rt, 1);
            assert_eq!((now[0], now[2], now[3]), (before[0], before[2], before[3]), "it keeps its place across and its size");
            lowest = lowest.min(now[1]);
            let new = rect(&rt, 2);
            assert_eq!((new[0], new[2], new[3]), (440.0, MAX_WIDTH, 50.0), "it arrives where it stays, at its size");
        }
        assert_eq!(rect(&rt, 1)[1], before[1] - 50.0 - GAP, "and has made room above the new one");
        assert_eq!(lowest, rect(&rt, 1)[1], "without overshooting");
        let long = rect(&rt, 2);
        pass(&mut rt, 2.2);
        assert_eq!(texts(&rt).len(), 1);
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
            assert_eq!(rect(&rt, 2), long);
        }
    }

    #[test]
    fn undo_sits_at_the_end_of_its_messages_line_over_the_countdown() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let first = rt.state.store.selected_id.clone().expect("a request is open");
        rt.update(|s, _| s.store.snooze(&first, crate::data::snooze::Hold::Change));
        say(&mut rt, &["Copied"]);
        let (toast, plain) = (rect(&rt, 1), rect(&rt, 2));
        assert_eq!(toast[3], plain[3], "one row, as tall as a message without it");
        let words = rt.presented("toast-1/top/content/title").expect("its words").0;
        let undo = rt.presented("toast-1/actions/undo").expect("Undo").0;
        assert_eq!(undo[1] + undo[3] / 2.0, words[1] + words[3] / 2.0, "on the words' own line");
        assert_eq!(undo[0] - (words[0] + words[2]), UNDO_GAP, "after them");
        let end = toast[0] + toast[2] - (undo[0] + undo[2]);
        assert_eq!(
            (end, undo[1] - toast[1], toast[1] + toast[3] - undo[1] - undo[3]),
            (UNDO_INSET, UNDO_INSET, UNDO_INSET),
            "as far from the end as from the top and the foot"
        );
        assert_eq!(toast[0] + toast[2] / 2.0, 620.0);
        assert!(rt.find("toast-1/progress-clip/progress").is_some(), "the countdown says how long the offer stands");
        assert!(rt.find("toast-2/progress-clip/progress").is_none(), "a message with nothing to press has none");

        let undo = rt.state.toasts.stack.entries()[0].options.said.undo.clone();
        rt.update(move |s, _| {
            let said = Said { text: "Snoozed until the pipeline on its target branch has finished and passed".into(), undo: undo.clone() };
            let now = s.now;
            s.toasts.step(ToastEvent::Shown { key: "long".into(), options: Shown { said, secs: 6.0, rung: 0 }, secs: Some(6.0), now }, now);
        });
        pass(&mut rt, 0.3);
        let toast = rect(&rt, 3);
        let words = rt.presented("toast-3/top/content/title").expect("its words").0;
        let undo = rt.presented("toast-3/actions/undo").expect("Undo").0;
        assert_eq!((toast[2], toast[3]), (MAX_WIDTH, 50.0), "as wide as a message gets, on two lines");
        assert!(words[0] + words[2] + UNDO_GAP <= undo[0], "{words:?} {undo:?}");
        assert_eq!(undo[1] + undo[3] / 2.0, toast[1] + toast[3] / 2.0);
    }

    #[test]
    fn a_short_window_shows_fewer_messages_at_once() {
        assert_eq!((room(399.0), room(460.0), room(599.0), room(600.0), room(820.0), room(4000.0)), (1, 2, 2, 3, 3, 3));
        let _serial = crate::test_support::serial();
        let mut rt = sized((760.0, 460.0));
        say(&mut rt, &["Copied link", "Approved", "Refreshed"]);
        assert_eq!(texts(&rt).len(), 3, "the oldest waits behind the two that show");
        assert!(!drawn(&mut rt, 1) && drawn(&mut rt, 2) && drawn(&mut rt, 3));
        let (top, foot) = (rect(&rt, 2)[1], rect(&rt, 3)[1] + 30.0);
        assert!(foot - top <= 460.0 / 5.0, "the stack covers under a fifth of the window: {top} to {foot}");
        pass(&mut rt, 2.9);
        assert!(rt.state.toasts.is_empty());
    }

    #[test]
    fn the_region_and_its_command_are_named_for_messages() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let listed = |rt: &Runtime<App>| crate::ui::actions::listed(&rt.state).into_iter().map(|c| c.title).collect::<Vec<_>>();
        let unavailable = crate::ui::actions::unavailable(&rt.state);
        assert!(unavailable.contains(&("Go to the Message".into(), "No message is showing.".into())), "{unavailable:?}");
        say(&mut rt, &["Copied link"]);
        assert!(listed(&rt).iter().any(|t| t == "Go to the Message"));
        assert_eq!(rt.find_all_by_role("region", "Messages").len(), 1);
        assert!(rt.find_all_by_role("region", "Notifications").is_empty());
        let said: Vec<String> =
            listed(&rt).into_iter().chain(crate::ui::actions::unavailable(&rt.state).into_iter().flat_map(|(title, why)| [title, why])).collect();
        assert!(!said.iter().any(|t| t.to_lowercase().contains("toast")), "{said:?}");
    }

    #[test]
    fn the_undo_command_takes_back_the_newest_message_that_offers_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let ids: Vec<String> = rt.state.store.visible_items().iter().map(|m| m.id.clone()).collect();
        let title =
            |rt: &Runtime<App>| crate::ui::actions::listed(&rt.state).into_iter().find(|c| c.id == "undo").map(|c| (c.title, c.keys.map(|k| k.to_string())));
        let why = |rt: &Runtime<App>| crate::ui::actions::unavailable(&rt.state).into_iter().find(|(title, _)| title.starts_with("Undo")).map(|(_, why)| why);
        say(&mut rt, &["Copied link"]);
        assert_eq!((title(&rt), why(&rt).as_deref()), (None, Some(NOTHING_TO_UNDO)), "a message with nothing to take back offers nothing");
        rt.key(undo_keys());
        pass(&mut rt, 0.1);
        assert_eq!(texts(&rt), ["Copied link"], "and ⌘Z leaves it alone");

        let keys = Some(if cfg!(target_os = "macos") { "super+z" } else { "ctrl+z" }.to_string());
        rt.update(|s, _| s.store.snooze(&ids[0], crate::data::snooze::Hold::Mute));
        pass(&mut rt, 0.1);
        assert_eq!(title(&rt), Some(("Undo Mute".into(), keys.clone())));
        rt.update(|s, _| s.store.snooze(&ids[1], crate::data::snooze::Hold::Change));
        say(&mut rt, &["Approved"]);
        assert_eq!(title(&rt), Some(("Undo Snooze".into(), keys)), "the newest that offers it, not the newest message");
        assert_eq!(texts(&rt), ["Copied link", "Muted this merge request", "Snoozed until it changes", "Approved"]);

        rt.take_announcements();
        rt.key(undo_keys());
        pass(&mut rt, 0.1);
        assert!(rt.state.store.hold_of(&ids[1]).is_none() && rt.state.store.hold_of(&ids[0]).is_some());
        assert_eq!(texts(&rt), ["Copied link", "Muted this merge request", "Approved"]);
        assert_eq!(rt.take_announcements(), [("Undone".to_string(), LiveRegion::Polite)]);
        assert_eq!(title(&rt).map(|(title, _)| title).as_deref(), Some("Undo Mute"));
        rt.update(undo);
        pass(&mut rt, 0.1);
        assert!(rt.state.store.hold_of(&ids[0]).is_none());
        assert_eq!((title(&rt), texts(&rt).len()), (None, 2));

        rt.update(|s, _| {
            s.store.snooze(&ids[0], crate::data::snooze::Hold::Change);
            s.store.unsnooze(&ids[0]);
        });
        pass(&mut rt, 0.1);
        assert_eq!(title(&rt).map(|(title, _)| title).as_deref(), Some("Undo Unsnooze"));
        rt.key(undo_keys());
        pass(&mut rt, 0.1);
        assert!(rt.state.store.hold_of(&ids[0]).is_some(), "snoozed again");
    }

    #[test]
    fn undo_in_a_text_field_undoes_typing_and_leaves_the_message_alone() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let other = rt.state.store.visible_items()[1].id.clone();
        rt.update(crate::ui::actions::focus_filter);
        pass(&mut rt, 0.3);
        rt.key(KeyEvent::from(Key::Text("ledger".into())));
        pass(&mut rt, 0.1);
        assert_eq!(rt.state.filter.text, "ledger");
        rt.update(|s, _| s.store.snooze(&other, crate::data::snooze::Hold::Change));
        pass(&mut rt, 0.1);
        assert_eq!(texts(&rt), ["Snoozed until it changes"]);

        rt.key(undo_keys());
        pass(&mut rt, 0.1);
        assert_eq!(rt.state.filter.text, "", "the typing is undone");
        assert!(rt.state.store.hold_of(&other).is_some() && texts(&rt).len() == 1, "and the snooze stands");
        rt.key(undo_keys());
        pass(&mut rt, 0.1);
        assert!(rt.state.store.hold_of(&other).is_some(), "an empty history doesn't hand the key on");

        rt.update(|_, tx| tx.blur());
        pass(&mut rt, 0.1);
        rt.key(undo_keys());
        pass(&mut rt, 0.1);
        assert!(rt.state.store.hold_of(&other).is_none() && rt.state.toasts.is_empty());

        rt.update(undo);
        pass(&mut rt, 0.1);
        assert_eq!(texts(&rt), [NOTHING_TO_UNDO]);
    }

    #[test]
    fn undo_is_keyed_over_a_sheet_and_leaves_it_open() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        let other = rt.state.store.visible_items()[1].id.clone();
        rt.update(|s, _| s.store.snooze(&other, crate::data::snooze::Hold::Change));
        pass(&mut rt, 0.2);
        rt.update(crate::ui::actions::show_settings);
        pass(&mut rt, 0.5);
        rt.key(undo_keys());
        pass(&mut rt, 0.1);
        assert!(rt.state.store.hold_of(&other).is_none() && rt.state.settings_open);
    }

    #[test]
    fn a_message_is_announced_once() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        rt.take_announcements();
        say(&mut rt, &["Copied link"]);
        assert_eq!(rt.take_announcements(), [("Copied link".to_string(), LiveRegion::Polite)]);
        assert_eq!(rt.find_all_by_role("status", "Copied link").len(), 1);
        let toast = told(&rt, 1);
        assert_eq!(toast["role"], "status");
        assert!(!toast.to_string().contains("live-"), "{toast}");

        say(&mut rt, &["Copied link"]);
        assert_eq!(texts(&rt), ["Copied link"]);
        assert_eq!(rt.take_announcements(), [("Copied link".to_string(), LiveRegion::Polite)]);
        pass(&mut rt, 3.0);
        assert!(rt.state.toasts.is_empty());
        assert_eq!(rt.take_announcements(), []);

        let mut rt = sized((760.0, 460.0));
        rt.take_announcements();
        say(&mut rt, &["One", "Two", "Three"]);
        assert_eq!(rt.take_announcements().into_iter().map(|(said, _)| said).collect::<Vec<_>>(), ["One", "Two", "Three"]);
    }

    #[test]
    fn a_press_beside_a_short_message_lands_on_the_page() {
        let _serial = crate::test_support::serial();
        let wide = |height: f32| {
            let mut rt = sized((1240.0, height));
            rt.update(|s, _| s.sidebar_width = 560.0);
            pass(&mut rt, 0.5);
            rt
        };
        let rt = wide(470.0);
        let last = rt.state.store.visible_items().iter().filter_map(|m| rt.presented(&format!("rows/{}", m.id))).map(|(row, _)| row).last().expect("a row");
        let mut rt = wide((last[1] + last[3] / 2.0).round() + 52.0);
        say(&mut rt, &["Copied"]);
        let (region, toast) = (rt.presented("toast-region").expect("the region").0, rect(&rt, 1));
        let beside = (region[0] + 30.0, region[1] + 6.0);
        assert!(beside.0 < toast[0] && beside.1 < region[1] + region[3], "inside the region, off the pill: {region:?} {toast:?}");
        let under = rt.state.store.visible_items().iter().map(|m| m.id.clone()).find(|id| {
            rt.presented(&format!("rows/{id}"))
                .is_some_and(|(row, _)| row[0] < beside.0 && beside.0 < row[0] + row[2] && row[1] < beside.1 && beside.1 < row[1] + row[3])
        });
        let under = under.expect("a row under that point");
        assert_ne!(rt.state.store.selected_id.as_ref(), Some(&under));
        rt.pointer_down(beside.0, beside.1);
        rt.pointer_up(beside.0, beside.1);
        pass(&mut rt, 0.1);
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&under));
    }
}
