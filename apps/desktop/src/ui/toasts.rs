//! Short messages over the window's foot. The store says them (`Store::show`) and knows nothing of
//! how they look or how long they stay: the window keeps them in rune-kit's `ToastStack`, which
//! stacks them, folds a message said again into the one in front, and holds every timer while
//! the pointer or the keyboard is on the stack or the window is out of sight.

use rune::{Align, Beat, Easing, El, Key, KeyEvent, LiveRegion, MotionIntent, Sequence, Side, Spring, SpringPair, Transition, Tx, el, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Toast, ToastEntry, ToastEvent, ToastPage, ToastRegion, ToastStack, toast_stack};

use crate::app::App;
use crate::data::store::{Reversal, Said};
use crate::ui::theme::GUTTER;

/// Wide enough that most messages stay on a line; the long ones wrap.
const WIDTH: f32 = 360.0;
/// A message with something to press stays at least this long.
const ACTION_SECS: f64 = 6.0;
/// What Undo says when the change it offered to take back is no longer how things stand.
const MOVED_ON: &str = "It’s changed since. There’s nothing to undo.";

/// A message said again while it's in front rings its toast once, as rune-kit rings a tab: a
/// line around it, in over 120 ms and gone by 600.
static RING: [Beat; 3] =
    [Beat::new(0.0).opacity(0.0), Beat::new(0.12).opacity(1.0).easing(Easing::EASE_OUT), Beat::new(0.6).opacity(0.0).easing(Easing::EASE_OUT)];

/// One message on the stack.
pub struct Shown {
    said: Said,
    /// The seconds it was given, which its countdown is measured against.
    secs: f64,
    /// How often it was said again while in front.
    rung: u32,
}

/// The window's messages, newest in front.
#[derive(Default)]
pub struct Toasts {
    stack: ToastStack<Shown>,
    /// The pointer is over the stack, or the keyboard is in it. Either holds its timers, and
    /// they overlap, so each is kept on its own.
    hovered: bool,
    focused: bool,
}

impl Toasts {
    pub fn is_empty(&self) -> bool {
        self.stack.entries().is_empty()
    }

    /// Feeds the stack one event. True when a toast came, went or rang. The wakes it asks for
    /// are armed by `poll`, which runs after every handler.
    fn step(&mut self, event: ToastEvent<Shown>, now: f64) -> bool {
        let before: Vec<(u64, u32)> = self.marks();
        drop(self.stack.step(event));
        if self.is_empty() {
            // Its region is gone, and with it the leave that would have said so.
            (self.hovered, self.focused) = (false, false);
        } else if (self.hovered || self.focused) && !self.stack.stack().expanded() {
            // The kit folds a stack down to its last toast, as Sonner does, where the next
            // pointer move opens it again. Nothing has to move here: it's still attended.
            drop(self.stack.step(ToastEvent::PointerOver { now }));
        }
        before != self.marks()
    }

    /// What's on the stack and how often each rang: what the view draws from.
    fn marks(&self) -> Vec<(u64, u32)> {
        self.stack.entries().iter().map(|e| (e.id, e.options.rung)).collect()
    }

    /// The pointer or the keyboard came onto the stack or left it.
    fn attend(&mut self, now: f64) {
        let event = if self.hovered || self.focused { ToastEvent::PointerOver { now } } else { ToastEvent::PointerLeft { now } };
        self.step(event, now);
    }

    fn arm(&self, tx: &mut Tx) {
        if let Some(due) = self.stack.next_due() {
            tx.wake_at(due);
        }
    }
}

/// How long a message stays: long enough to read ("Copied" goes in a couple of seconds, an error
/// stays longer), and longer with something to press.
fn seconds(said: &Said) -> f64 {
    let words = said.text.split_whitespace().count() as f64;
    let read = (1.5 + words * 0.3).clamp(2.5, 8.0);
    if said.undo.is_some() { read.max(ACTION_SECS) } else { read }
}

/// What makes two messages the same one. The same words about two requests are two messages,
/// each with its own undo.
fn key(said: &Said) -> String {
    match &said.undo {
        Some(Reversal::Hold { id, .. }) => format!("{}\u{1f}{id}", said.text),
        None => said.text.clone(),
    }
}

/// Takes what the store said since the last poll onto the stack and closes the toasts whose time
/// is up. True when the stack changed. `snapped` is a poll that asked to land at once, which a
/// toast's own motion mustn't undo.
pub fn poll(s: &mut App, clock: f64, tx: &mut Tx, snapped: bool) -> bool {
    let toasts = &mut s.toasts;
    // Nobody reads a toast in a window they can't see. Rune runs a poll each time that changes.
    let page = if tx.window_visible() { ToastPage::Shown } else { ToastPage::Hidden };
    if page != toasts.stack.page() {
        toasts.step(ToastEvent::Page { page, now: clock }, clock);
    }
    let mut changed = false;
    // What the store said goes on the stack of the window that asked: the one in front.
    let said = if s.windows.hears() { s.store.take_said() } else { Vec::new() };
    for said in said {
        // Said to a screen reader here and nowhere else: the toast itself is a status that
        // doesn't speak (`toast`), so a message is heard once, and heard when it rings or
        // waits behind the ones that show.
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

/// Go to the Message: the keyboard's way onto the stack, to the newest toast's Undo or its close
/// button. Its timers wait while the keyboard is there (the region hears the focus arrive, so a
/// focus that doesn't land holds nothing), and Escape leaves.
pub fn focus(s: &mut App, tx: &mut Tx) {
    let Some(front) = s.toasts.stack.front() else { return };
    let control = if front.options.said.undo.is_some() { "undo" } else { "close" };
    tx.focus_in(element(front.id), control, true);
}

fn close(s: &mut App, id: u64) {
    let now = s.now;
    s.toasts.step(ToastEvent::Dismissed { id: Some(id), now }, now);
}

/// Undo on a toast: the change is taken back and the toast goes with it, at once, as the row
/// left its list. A change that has moved on since (unsnoozed by hand, snoozed again, woken)
/// can't be taken back: the toast still goes, and the press is answered in words.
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

/// Rises a little and fades in; fades out, quicker.
fn presence() -> Transition {
    let rise = Transition::offset(0.0, 8.0).combined(Transition::opacity());
    Transition::asymmetric(rise, Transition::opacity()).springs(SpringPair::new(Spring::new(0.22, 0.0), Spring::new(0.15, 0.0)))
}

/// The stack over the window's foot, centred, newest lowest: where the old single toast sat, and
/// clear of the composer and the buttons in the window's corners. Nothing while it's empty.
pub fn layer(s: &App, k: &Kit, window: (f32, f32)) -> Option<El> {
    let entries = s.toasts.stack.entries();
    if entries.is_empty() {
        return None;
    }
    let (left, foot) = (((window.0 - WIDTH) / 2.0).max(0.0), GUTTER + 20.0);
    // A sheet or a panel is a modal: what's outside it hears nothing, and a press there closes
    // it. So while one is open the stack is placed as one of its own (`anchored_scope`), in the
    // same spot, and Undo over it is still Undo.
    let front = crate::ui::overlay::front(s);
    let mut region = ToastRegion::new();
    if front.is_none() {
        region = region.pin(Some(left), None, None, Some(foot));
    }
    // The newest few; older ones wait behind them, their time still running.
    for entry in &entries[entries.len().saturating_sub(toast_stack::VISIBLE)..] {
        region = region.toast(toast(k, entry, s.now));
    }
    // On the region, so the gaps between toasts hold the timers too.
    let region = region
        .build(k)
        // Not the kit's "Notifications": those are Settings' and the inbox's.
        .label("Messages")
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
            if ev.key != Key::Escape || ev.mods != Default::default() {
                return false;
            }
            // Out of the stack, and its timers run again unless the pointer is still on it.
            tx.blur();
            let now = tx.clock();
            s.toasts.focused = false;
            s.toasts.step(ToastEvent::Escape { now }, now);
            s.toasts.attend(now);
            s.toasts.arm(tx);
            true
        });
    Some(match front {
        // Its foot on the same line over the window's foot, growing upwards from there.
        Some(front) => region.anchored_rect([left, window.1 - foot, WIDTH, 0.0], Side::Top, Align::Start, 0.0).anchored_margin(0.0).anchored_scope(front),
        None => region,
    })
}

fn toast(k: &Kit, entry: &ToastEntry<Shown>, now: f64) -> El {
    let (id, shown) = (entry.id, &entry.options);
    // A status in the tree, and silent: `poll` has said it already.
    let mut toast =
        Toast::new(element(id), shown.said.text.clone()).width(WIDTH).wrap_title(true).live_region(LiveRegion::Off).on_close(move |s: &mut App| close(s, id));
    if let Some(undo) = &shown.said.undo {
        let undo = undo.clone();
        let button = Button::new("Undo")
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut App, tx: &mut Tx| take_back(s, id, &undo, tx))
            .build(k)
            .key("undo");
        // Under the message, on its left edge. The kit's own action row is indented for an icon
        // these toasts don't have. The bar says how long the offer stands.
        toast = toast.child(row().key("actions").child(button)).countdown(entry.timer, shown.secs, now).progress_height(2.0);
    }
    if shown.rung > 0 {
        toast = toast.child(
            el().key(format!("ring-{}", shown.rung))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(8.0)
                .border(1.0, k.c.border_active)
                .sequence(Sequence::new(&RING))
                .motion_intent(MotionIntent::PULSE)
                .inert()
                .a11y_hidden(),
        );
    }
    toast.build(k).transition(presence()).enter_in_instant()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Runtime};

    use super::*;
    use crate::data::prefs::{self, Prefs};

    /// The window as `main` builds it, on the fictional queue and settings that are never saved.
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

    /// Lets `seconds` go by on the window's clock, a frame at a time.
    fn pass(rt: &mut Runtime<App>, seconds: f64) {
        for _ in 0..(seconds * 60.0).round() as usize {
            rt.frame(1.0 / 60.0);
        }
    }

    fn say(rt: &mut Runtime<App>, messages: &[&str]) {
        rt.update(|s, _| messages.iter().for_each(|m| s.store.show(m)));
        pass(rt, 0.1);
    }

    /// The messages on the stack, oldest first.
    fn texts(rt: &Runtime<App>) -> Vec<String> {
        rt.state.toasts.stack.entries().iter().map(|e| e.options.said.text.clone()).collect()
    }

    /// Whether the toast `id` is drawn, once what was leaving has left.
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
        assert_eq!(rt.find_all_by_role("status", "Approved").len(), 1, "each is a status a screen reader hears");

        // Said again while it's in front, it rings instead of stacking a copy.
        assert!(rt.find("toast-2/ring-1").is_none());
        say(&mut rt, &["Approved"]);
        assert_eq!(texts(&rt), ["Copied link", "Approved"]);
        assert!(rt.find("toast-2/ring-1").is_some());
        say(&mut rt, &["Approved"]);
        assert!(rt.find("toast-2/ring-2").is_some(), "and again each time");

        // One behind the front comes forward as a new toast.
        say(&mut rt, &["Copied link"]);
        assert_eq!(texts(&rt), ["Approved", "Copied link"]);

        // The newest three are drawn; the rest wait behind them.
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

        // A long one stays longer, and nothing stays for ever.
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

        // It goes on with the second and a half it had left, not from the start.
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
    fn a_toast_closes_from_its_button_and_the_keyboard_reaches_the_stack() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        say(&mut rt, &["Copied link", "Approved"]);
        rt.click("toast-2/top/close");
        assert_eq!(texts(&rt), ["Copied link"]);
        rt.pointer_move(10.0, 10.0);
        pass(&mut rt, 0.1);
        assert!(!rt.state.toasts.hovered);

        // Go to the Message puts the keyboard on the newest one, which holds the timers.
        rt.update(focus);
        pass(&mut rt, 6.0);
        assert!(rt.state.toasts.focused);
        assert_eq!(texts(&rt), ["Copied link"]);

        // Escape leaves, and time runs again.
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

        // The offer stands for six seconds at least.
        pass(&mut rt, 5.0);
        rt.click("undo");
        assert!(rt.state.store.hold_of(&first).is_none());
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&first), "and came back with it");
        assert_eq!(rt.state.store.visible_items().iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids);
        assert!(rt.state.toasts.is_empty() && !drawn(&mut rt, 1), "the toast goes with the press");

        // The same words about two requests are two toasts, each with its own undo.
        rt.update(|s, _| {
            s.store.snooze(&ids[0], crate::data::snooze::Hold::Change);
            s.store.snooze(&ids[1], crate::data::snooze::Hold::Change);
        });
        pass(&mut rt, 0.1);
        assert_eq!(texts(&rt), ["Snoozed until it changes", "Snoozed until it changes"]);
        rt.click("toast-2/actions/undo");
        assert!(rt.state.store.hold_of(&first).is_none() && rt.state.store.hold_of(&second).is_some());
    }

    /// A toast's offer stands for a few seconds, whatever is opened meanwhile: Undo is pressed
    /// over a panel or a sheet as over the page, and leaves it open. It used to count as a
    /// press outside, which closed the panel and took nothing back.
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
            // Another row than the one on the card, which stays where it is.
            let other = rt.state.store.visible_items()[1].id.clone();
            rt.update(|s, _| s.store.snooze(&other, crate::data::snooze::Hold::Change));
            pass(&mut rt, 0.5);
            let at = rt.presented("toast-1").expect("the toast");
            rt.update(open);
            // On the frame the panel arrives the toast is as it was, not arriving again.
            rt.frame(1.0 / 60.0);
            let now = rt.presented("toast-1").expect("the toast");
            assert!(now.0 == at.0 && now.1 > 0.99, "{what} opening doesn't move the toast or bring it in afresh: {now:?}");
            pass(&mut rt, 0.5);
            assert!(is_open(&rt.state) && rt.state.store.hold_of(&other).is_some(), "{what} is open with the toast still up");
            assert_eq!(rt.presented("toast-1").map(|(rect, _)| rect), Some(at.0), "the toast is where it was");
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
        // The page under the toasts' layer is pressed as ever.
        let at = row(&rt, &ids[1]);
        press(&mut rt, at);
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&ids[1]));

        // With the inbox open, a press outside both still closes it and goes no further.
        rt.update(crate::ui::inbox::toggle);
        pass(&mut rt, 0.3);
        let at = row(&rt, &ids[0]);
        press(&mut rt, at);
        assert!(!rt.state.inbox_open);
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&ids[1]), "the row under the panel's scrim isn't opened");

        // Over Settings, Go to the Message lands on the toast, and Escape leaves it before the sheet.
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
        // Unsnoozed from its menu while the first toast still offers to take the snooze back.
        rt.update(|s, _| s.store.unsnooze(&first));
        pass(&mut rt, 0.1);
        assert_eq!(texts(&rt), ["Snoozed until it changes", "Unsnoozed"]);

        rt.click("toast-1/actions/undo");
        pass(&mut rt, 0.1);
        assert!(rt.state.store.hold_of(&first).is_none(), "nothing is taken back: there is no snooze left to");
        assert_eq!(texts(&rt), ["Unsnoozed", MOVED_ON], "the toast goes, and the press is answered");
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
        // Notifications are Settings' and the inbox's; "toast" is nobody's word but ours.
        assert!(rt.find_all_by_role("region", "Notifications").is_empty());
        let said: Vec<String> =
            listed(&rt).into_iter().chain(crate::ui::actions::unavailable(&rt.state).into_iter().flat_map(|(title, why)| [title, why])).collect();
        assert!(!said.iter().any(|t| t.to_lowercase().contains("toast")), "{said:?}");
    }

    /// The toast `id` as the accessibility tree has it.
    fn told(rt: &Runtime<App>, id: u64) -> rune::rune_json::Value {
        fn find<'a>(v: &'a rune::rune_json::Value, key: &str) -> Option<&'a rune::rune_json::Value> {
            if v["key"] == key {
                return Some(v);
            }
            v["children"].as_array()?.iter().find_map(|c| find(c, key))
        }
        find(&rt.accessibility_json(), &element(id)).cloned().unwrap_or_else(|| panic!("toast {id} is in the accessibility tree"))
    }

    /// A message is said to a screen reader once: `poll` announces it, and its toast is a status
    /// that doesn't speak for itself. What a reader does with either is its own; this is as far
    /// as a run without one can tell.
    #[test]
    fn a_message_is_announced_once() {
        let _serial = crate::test_support::serial();
        let mut rt = window();
        rt.take_announcements();
        say(&mut rt, &["Copied link"]);
        assert_eq!(rt.take_announcements(), [("Copied link".to_string(), LiveRegion::Polite)]);
        // The toast is in the tree as a status, with no live region of its own to say it again.
        assert_eq!(rt.find_all_by_role("status", "Copied link").len(), 1);
        let toast = told(&rt, 1);
        assert_eq!(toast["role"], "status");
        assert!(!toast.to_string().contains("live-"), "{toast}");

        // Said again it rings, and is heard again, once.
        say(&mut rt, &["Copied link"]);
        assert_eq!(texts(&rt), ["Copied link"]);
        assert_eq!(rt.take_announcements(), [("Copied link".to_string(), LiveRegion::Polite)]);
        // Nothing more is said as it sits there or goes.
        pass(&mut rt, 3.0);
        assert!(rt.state.toasts.is_empty());
        assert_eq!(rt.take_announcements(), []);

        // Several at once are each heard, in the order they were said.
        let mut rt = sized((760.0, 460.0));
        rt.take_announcements();
        say(&mut rt, &["One", "Two", "Three"]);
        assert_eq!(rt.take_announcements().into_iter().map(|(said, _)| said).collect::<Vec<_>>(), ["One", "Two", "Three"]);
    }
}
