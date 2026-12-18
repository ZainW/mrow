//! Snoozing until a picked day. Experimental: behind Settings → Experimental → Snooze until a
//! date (`prefs.experimental_snooze_date`), and nothing here runs while that's off.
//!
//! Pick a Date… ends the snooze menus. It opens a small calendar, and the day picked holds the
//! request until 9:00 that morning, as Snooze Until Tomorrow does for tomorrow's: the same
//! `snooze::morning_on`, the same confirmation, the same line in the snoozed fold. The calendar
//! is rune-kit's `DatePicker` in its `Popover`, hung from the row or the button the menu came
//! from; from the menu bar or the palette, which have neither, it sits centred under the header.

use chrono::{Datelike, Local, NaiveDate};
use rune::{Cx, El, Key, KeyEvent, Tx, el, text};
use rune_kit::{DatePicker, DatePickerState, DateValue, Kit, Placement, Popover, Weekday};

use crate::app::App;
use crate::data::prefs;
use crate::data::snooze;
use crate::ui::theme::{HEADER_HEIGHT, Pal, ui};

/// The pick's id in the snooze menus, and the command's in `actions::COMMANDS`.
pub const PICK: &str = "snooze-date";
/// The popover's key: its surface is "snooze-date-content".
const PANEL: &str = "snooze-date";
/// The popover's surface, and the close button in its header.
const SURFACE: &str = "snooze-date-content";
const CLOSE: &str = "close";
/// The calendar's key: a day is "snooze-date-calendar-day-2026-12-18".
const CALENDAR: &str = "snooze-date-calendar";
/// The list of requests, which gets the keyboard back when the calendar came from one of its
/// rows, or from no control at all.
const LIST: &str = "queue";
/// What the command says while the experiment is off.
pub const TURN_ON: &str = "Turn on Snooze until a date in Settings → Experimental.";

/// Where the menu with Pick a Date… was: what the calendar hangs from, and what has the keyboard
/// again once it closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    /// The request's row in the list.
    Row,
    /// A button, by its key.
    Button(&'static str),
    /// The menu bar or the palette.
    Command,
}

/// The calendar and the request it's open for.
#[derive(Default)]
pub struct State {
    open: Option<Open>,
    picker: DatePickerState,
    /// The day to put the keyboard on once the calendar shows, for callers without a `Tx`
    /// (scenes): `follow` asks for it on the next frame.
    focus: Option<String>,
}

struct Open {
    /// The request being snoozed.
    id: String,
    from: From,
}

impl State {
    /// Whether the calendar is up.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

pub fn enabled() -> bool {
    prefs::read(|p| p.experimental_snooze_date)
}

/// A calendar day as the kit's picker holds it.
fn to_value(day: NaiveDate) -> Option<DateValue> {
    DateValue::new(day.year(), u8::try_from(day.month()).ok()?, u8::try_from(day.day()).ok()?)
}

/// A day of the kit's picker as chrono's, which the snooze is worked out in. These two are the
/// only place the kit's dates and chrono's meet.
fn to_day(value: DateValue) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(value.year(), value.month().into(), value.day().into())
}

fn day_key(value: DateValue) -> String {
    format!("{CALENDAR}-day-{:04}-{:02}-{:02}", value.year(), value.month(), value.day())
}

/// Opens the calendar for the request `id`, with the keyboard on the morning Snooze Until
/// Tomorrow would pick, so Return alone snoozes until then.
pub fn open(s: &mut App, tx: &mut Tx, id: &str, from: From) {
    show(s, id, from);
    if let Some(day) = s.snooze_date.focus.take() {
        tx.focus_when_shown(day, true);
    }
}

/// `open` without a `Tx`: the keyboard reaches the calendar on the next frame.
pub fn show(s: &mut App, id: &str, from: From) {
    if !enabled() || !s.store.item(id).is_some_and(|item| offered(s, item)) {
        return;
    }
    let now = Local::now();
    let start = snooze::morning_after(&now).with_timezone(&Local).date_naive().max(snooze::first_day(&now));
    let Some(start) = to_value(start) else { return };
    s.snooze_date = State { open: Some(Open { id: id.to_string(), from }), picker: DatePickerState::with_focus(None, start), focus: Some(day_key(start)) };
    // One panel at a time: the calendar has nothing to do with the inbox it would open over.
    s.inbox_open = false;
}

/// Whether `item` can be snoozed until a day: as the menus' other snoozes, not while it's muted.
fn offered(s: &App, item: &crate::data::models::MergeRequest) -> bool {
    s.store.can_snooze(item) && !s.store.hold_of(&item.id).is_some_and(|h| h.hold.muted())
}

fn close(s: &mut App, _: &mut Tx) {
    s.snooze_date.open = None;
    s.snooze_date.focus = None;
}

/// A day picked: the request is held until its morning, and the calendar closes.
fn pick(s: &mut App, value: DateValue, tx: &mut Tx) {
    let Some(open) = s.snooze_date.open.take() else { return };
    match to_day(value).and_then(|day| snooze::until_day(day, &Local::now())) {
        Some(hold) => crate::ui::menus::hold(s, tx, &open.id, hold),
        // Left open past 9:00, then today picked: the calendar stays, with today now dimmed.
        None => {
            s.snooze_date.picker.set_selected(None);
            s.snooze_date.open = Some(open);
            s.store.show("That morning has passed.");
        }
    }
}

/// The calendar belongs to one request: takes it down when that request leaves the lists, is
/// muted or stops being one that can be snoozed, or when the experiment is switched off. True
/// when it did.
pub fn follow(s: &mut App, tx: &mut Tx) -> bool {
    let Some(open) = &s.snooze_date.open else { return false };
    let stays = enabled() && s.store.item(&open.id).is_some_and(|item| offered(s, item));
    if !stays {
        close(s, tx);
    } else if let Some(day) = s.snooze_date.focus.take() {
        tx.focus_when_shown(day, true);
    }
    !stays
}

/// The first column of the calendar: the system's, Monday where it doesn't say.
fn week_starts(locale: Option<&str>) -> Weekday {
    locale.and_then(Weekday::try_first_day_from_locale).unwrap_or(Weekday::Monday)
}

/// While the calendar is open it has the keyboard, as a menu does: the review behind it hears
/// nothing, and Tab goes round inside it (the kit's popover would let it walk out into the page).
/// Escape goes on to close it.
fn keys(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Escape => return false,
        Key::Tab => {
            let on_day = tx.focused().is_some_and(|key| key.starts_with(CALENDAR) && key.contains("-day-"));
            let on_close = tx.focused() == Some(CLOSE);
            if !ev.mods.shift && on_day {
                // The days are the last stop: on to the first, the close button.
                tx.focus_in(SURFACE, CLOSE, true);
            } else if ev.mods.shift && on_close {
                tx.focus(day_key(s.snooze_date.picker.focused()), true);
            } else if ev.mods.shift {
                tx.focus_previous_in(SURFACE, true);
            } else {
                tx.focus_next_in(SURFACE, true);
            }
        }
        _ => {}
    }
    true
}

/// A key that reached the window with the calendar open: the keyboard isn't in it (a press took
/// it away, or it never arrived). Escape closes it all the same, and any other key brings the
/// keyboard back to the day it was on. False while the calendar is closed.
pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.snooze_date.open.is_none() {
        return false;
    }
    if ev.key == Key::Escape {
        close(s, tx);
    } else {
        tx.focus(day_key(s.snooze_date.picker.focused()), true);
    }
    true
}

/// The open calendar's layers over the window.
pub fn layers(s: &App, p: &Pal, k: &Kit, cx: &Cx<App>) -> Vec<El> {
    let mut layers = Vec::new();
    let Some(open) = &s.snooze_date.open else { return layers };
    let Some(item) = s.store.item(&open.id) else { return layers };
    let now = Local::now();
    let picker = &s.snooze_date.picker;
    let mut calendar = DatePicker::new(picker)
        .key(CALENDAR)
        .first_day_of_week(week_starts(cx.locale()))
        // Nobody snoozes by the year: the months' arrows are enough, and ⇧PageUp/PageDown still go.
        .year_navigation(false)
        .on_edit(|s: &mut App| &mut s.snooze_date.picker)
        .on_select_tx(pick)
        .on_escape(close);
    if let Some(today) = to_value(now.date_naive()) {
        calendar = calendar.today(today);
    }
    // Days whose morning has passed can't be picked, today from 9:00 on among them.
    if let Some(first) = to_value(snooze::first_day(&now)) {
        calendar = calendar.min(first);
    }
    // What the snoozed fold will say for the day the keyboard is on, so a day far from today
    // reads as how far.
    let back = to_day(picker.focused()).and_then(|day| snooze::until_day(day, &now)).map(|hold| snooze::back_label(hold, &now));
    let caption = el().w_full().h(20.0).pt(6.0).child(
        text(back.unwrap_or_else(|| format!("Back at {}:00 that morning", snooze::MORNING_HOUR)))
            .key("snooze-date-back")
            .font(ui(12.0, 400.0).features("'tnum' 1"))
            .color(p.secondary)
            .single_line()
            .truncate(),
    );
    let mut popover = Popover::new(PANEL)
        .title(format!("Snooze {}{} until", item.kind().reference_mark(), item.iid))
        .padding(12.0)
        .surface_fill(p.elevated)
        .close_on_escape(true)
        .open(true)
        .child(calendar.build(k))
        .child(caption)
        .on_key(keys)
        .on_close_tx(close);
    // A row scrolled out of the list, or a list that's hidden, leaves nothing to hang from.
    let anchor = match open.from {
        From::Row => Some((open.id.clone(), Placement::RightStart, LIST)),
        From::Button(key) => Some((key.to_string(), Placement::BottomEnd, key)),
        From::Command => None,
    };
    popover = match anchor.filter(|(key, ..)| cx.layout_with(key, |_| ()).is_some()) {
        Some((key, placement, back)) => popover.anchor_key(key).placement(placement).gutter(6.0).focus_return_key(back),
        None => {
            let (width, _) = cx.window_size();
            popover.anchor_rect([width / 2.0, HEADER_HEIGHT + 32.0, 0.0, 0.0]).placement(Placement::Bottom).gutter(0.0).focus_return_key(LIST)
        }
    };
    popover.build_overlay(k, &mut layers);
    layers
}

/// The calendar in the window, driven as a person would: through the menus Linux draws (macOS
/// opens native ones, which a headless run can't), then the keyboard.
#[cfg(all(test, target_os = "linux"))]
mod window_tests {
    use std::sync::atomic::Ordering;

    use chrono::{Duration, Months};
    use rune::{Env, PopupEntry, PopupMenu, Runtime};

    use super::*;
    use crate::data::prefs::Prefs;
    use crate::data::snooze::Hold;
    use crate::ui::{actions, menus};

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    fn secondary(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        frames(rt);
    }

    fn press(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent::from(key));
        frames(rt);
    }

    /// The window as `main` builds it, on a made-up scene and settings that are never saved,
    /// with the experiment on or off.
    fn window(scene: fn(&mut App), on: bool) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs { experimental_snooze_date: on, ..Prefs::default() }));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt);
        rt
    }

    fn selected(rt: &Runtime<App>) -> String {
        rt.state.store.selected_id.clone().expect("a selected request")
    }

    fn drawn(rt: &Runtime<App>) -> bool {
        rt.state.snooze_date.open.is_some() && rt.find(SURFACE).is_some()
    }

    fn closed(rt: &Runtime<App>) -> bool {
        rt.state.snooze_date.open.is_none() && rt.find(SURFACE).is_none()
    }

    fn focused(rt: &Runtime<App>, key: &str) -> bool {
        rt.presented_focus_key().is_some_and(|at| at.ends_with(key))
    }

    /// The day the keyboard starts on: the one Snooze Until Tomorrow would pick.
    fn start() -> NaiveDate {
        snooze::morning_after(&Local::now()).with_timezone(&Local).date_naive()
    }

    fn on(day: NaiveDate) -> String {
        day_key(to_value(day).unwrap())
    }

    /// The ids `snooze_items` gives the request `id`, in order.
    fn offers(rt: &Runtime<App>, id: &str) -> Vec<String> {
        let item = rt.state.store.item(id).expect("the request");
        let menu = menus::snooze_items(&rt.state, PopupMenu::new(), item);
        menu.entries()
            .iter()
            .filter_map(|entry| match entry {
                PopupEntry::Item(item) => Some(item.id().to_string()),
                _ => None,
            })
            .collect()
    }

    /// The calendar's caption: what the fold will say for the day the keyboard is on.
    fn caption(rt: &Runtime<App>) -> String {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some("snooze-date-back")).and_then(|e| e.text).expect("the caption")
    }

    #[test]
    fn off_the_menus_and_the_palette_have_no_date_and_nothing_opens() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review, false);
        let id = selected(&rt);
        assert_eq!(offers(&rt, &id), ["snooze-morning", "snooze-change"]);
        secondary(&mut rt, &id);
        assert!(rt.find("popup-menu-item-snooze-morning").is_some(), "the row's menu is drawn");
        assert!(rt.find("popup-menu-item-snooze-date").is_none());
        press(&mut rt, Key::Escape);
        assert!(!actions::listed(&rt.state).iter().any(|c| c.id == PICK), "the palette leaves it out");
        // The menu bar's item, which is always there, says where to turn it on.
        rt.update(|s, tx| actions::snooze_until_a_date(s, tx));
        frames(&mut rt);
        assert!(closed(&rt));
        assert_eq!(rt.state.store.toast.as_deref(), Some(TURN_ON));
        rt.update(|s, tx| open(s, tx, &id, From::Row));
        frames(&mut rt);
        assert!(closed(&rt));
        assert!(rt.state.store.hold_of(&id).is_none());

        // On, it ends the snooze items, and the palette lists it.
        prefs::update(|p| p.experimental_snooze_date = true);
        frames(&mut rt);
        assert_eq!(offers(&rt, &id), ["snooze-morning", "snooze-change", PICK]);
        assert!(actions::listed(&rt.state).iter().any(|c| c.id == PICK));
        secondary(&mut rt, &id);
        assert!(rt.find("popup-menu-item-snooze-date").is_some());
        press(&mut rt, Key::Escape);
        // Switched off with the calendar open, it goes.
        rt.update(|s, tx| open(s, tx, &id, From::Row));
        frames(&mut rt);
        assert!(drawn(&rt));
        prefs::update(|p| p.experimental_snooze_date = false);
        rt.update(|_, _| {});
        frames(&mut rt);
        assert!(closed(&rt));
    }

    #[test]
    fn a_day_picked_with_the_keyboard_snoozes_until_its_morning() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review, true);
        let id = selected(&rt);
        secondary(&mut rt, &id);
        click(&mut rt, "popup-menu-item-snooze-date");
        assert!(rt.state.popup.is_none(), "the menu is gone");
        assert!(drawn(&rt));
        let first = start();
        assert!(focused(&rt, &on(first)), "the keyboard starts on tomorrow morning's day: {:?}", rt.presented_focus_key());
        assert_eq!(caption(&rt), snooze::back_label(snooze::until_day(first, &Local::now()).unwrap(), &Local::now()));

        // The arrows move by days and weeks, PageDown and PageUp by months.
        press(&mut rt, Key::Right);
        assert!(focused(&rt, &on(first + Duration::days(1))));
        press(&mut rt, Key::Down);
        assert!(focused(&rt, &on(first + Duration::days(8))));
        press(&mut rt, Key::Up);
        press(&mut rt, Key::PageDown);
        let day = (first + Duration::days(1)).checked_add_months(Months::new(1)).unwrap();
        assert!(focused(&rt, &on(day)), "{:?}", rt.presented_focus_key());
        press(&mut rt, Key::PageDown);
        press(&mut rt, Key::PageUp);
        assert!(drawn(&rt));
        let now = Local::now();
        let hold = snooze::until_day(day, &now).expect("a morning to come");
        assert_eq!(caption(&rt), snooze::back_label(hold, &now), "the caption follows the keyboard");

        press(&mut rt, Key::Enter);
        assert!(closed(&rt));
        assert_eq!(rt.state.store.hold_of(&id).map(|h| h.hold), Some(hold), "9:00 that morning, as the presets set it");
        let Hold::Time(at) = hold else { panic!("a time") };
        assert_eq!(rt.state.store.toast, Some(format!("Snoozed until {}", snooze::until(at, &now))), "the presets' confirmation");
        assert!(!rt.state.store.visible_items().iter().any(|m| m.id == id), "the row has left the list");
        assert!(focused(&rt, LIST), "the list has the keyboard again: {:?}", rt.presented_focus_key());
    }

    #[test]
    fn days_whose_morning_has_passed_cant_be_picked() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review, true);
        let id = selected(&rt);
        rt.update(|s, tx| open(s, tx, &id, From::Row));
        frames(&mut rt);
        assert!(drawn(&rt));
        let earliest = snooze::first_day(&Local::now());
        // The keyboard stops at the first day that can be picked, however far back it's sent.
        for _ in 0..12 {
            press(&mut rt, Key::Left);
        }
        press(&mut rt, Key::PageUp);
        assert!(focused(&rt, &on(earliest)), "{:?}", rt.presented_focus_key());
        // A press on a day before it does nothing.
        let past = on(earliest - Duration::days(1));
        if rt.find(&past).is_some() {
            let cell = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(past.as_str())).expect("yesterday's cell");
            assert!(cell.disabled, "a day gone by is dimmed and says so");
            click(&mut rt, &past);
            assert!(drawn(&rt));
            assert!(rt.state.store.hold_of(&id).is_none());
        }
        // And a day that slips past while the calendar is open is refused, not snoozed into the past.
        let gone = to_value(earliest - Duration::days(1)).unwrap();
        rt.update(|s, tx| pick(s, gone, tx));
        frames(&mut rt);
        assert!(drawn(&rt));
        assert!(rt.state.store.hold_of(&id).is_none());
        assert_eq!(rt.state.snooze_date.picker.selected(), None);
        // A press on a day to come snoozes.
        click(&mut rt, &on(earliest + Duration::days(2)));
        assert!(closed(&rt));
        assert_eq!(rt.state.store.hold_of(&id).map(|h| h.hold), snooze::until_day(earliest + Duration::days(2), &Local::now()));
    }

    #[test]
    fn escape_closes_it_and_the_keyboard_goes_back_where_the_menu_was() {
        let _serial = crate::test_support::serial();
        // From a row's menu, back to the list.
        let mut rt = window(crate::scene_to_review, true);
        let id = selected(&rt);
        secondary(&mut rt, &id);
        click(&mut rt, "popup-menu-item-snooze-date");
        assert!(drawn(&rt));
        press(&mut rt, Key::Escape);
        assert!(closed(&rt));
        assert!(rt.state.store.hold_of(&id).is_none(), "nothing was snoozed");
        assert!(focused(&rt, LIST), "{:?}", rt.presented_focus_key());

        // From the bar's More, back to that button; and the calendar hangs under it.
        let mut rt = window(crate::scene_mine, true);
        let id = selected(&rt);
        click(&mut rt, crate::ui::manage::MORE_BUTTON);
        click(&mut rt, "popup-menu-item-snooze-date");
        assert!(drawn(&rt));
        let (button, panel) = (rt.find(crate::ui::manage::MORE_BUTTON).unwrap(), rt.find(SURFACE).unwrap());
        let ([left, top, width, _], _) = rt.presented(SURFACE).expect("the calendar");
        assert!((top - (button.1 + 14.0 + 6.0)).abs() < 1.0, "just under the button: {top} and {button:?}");
        assert!(((left + width) - (button.0 + 14.0)).abs() < 1.0, "its right edge on the button's: {panel:?} and {button:?}");
        // Letters and shortcuts stay with the calendar; Tab stays inside it.
        press(&mut rt, Key::Text("j".into()));
        assert_eq!(selected(&rt), id, "the review behind hears nothing");
        let day = on(start());
        let mut stops = Vec::new();
        for _ in 0..8 {
            press(&mut rt, Key::Tab);
            let at = rt.presented_focus_key().unwrap_or_default().to_string();
            let inside = rt.elements().into_iter().any(|e| e.focused && e.path.contains(SURFACE));
            assert!(inside, "Tab left the calendar for {at:?}");
            stops.push(at);
        }
        assert!(stops.iter().any(|at| at.ends_with(CLOSE)) && stops.iter().filter(|at| at.ends_with(&day)).count() >= 2, "Tab goes round: {stops:?}");
        rt.key(KeyEvent { key: Key::Tab, mods: rune::Mods { shift: true, ..Default::default() } });
        frames(&mut rt);
        assert!(drawn(&rt));
        assert!(rt.elements().into_iter().any(|e| e.focused && e.path.contains(SURFACE)), "and back round: {:?}", rt.presented_focus_key());
        press(&mut rt, Key::Escape);
        assert!(closed(&rt));
        assert!(rt.state.store.hold_of(&id).is_none());
        // The button gets the keyboard back if it can hold it; the bar's buttons take none today,
        // and then it's the list's, never lost with the calendar.
        assert!(focused(&rt, crate::ui::manage::MORE_BUTTON) || focused(&rt, LIST), "{:?}", rt.presented_focus_key());

        // With the keyboard somewhere else, a key brings it back and Escape still closes.
        click(&mut rt, crate::ui::manage::MORE_BUTTON);
        click(&mut rt, "popup-menu-item-snooze-date");
        rt.update(|_, tx| tx.blur());
        frames(&mut rt);
        assert_eq!(rt.presented_focus_key(), None);
        press(&mut rt, Key::Down);
        assert!(focused(&rt, &day), "{:?}", rt.presented_focus_key());
        assert_eq!(selected(&rt), id);
        rt.update(|_, tx| tx.blur());
        frames(&mut rt);
        press(&mut rt, Key::Escape);
        assert!(closed(&rt));

        // A press outside closes it too.
        click(&mut rt, crate::ui::manage::MORE_BUTTON);
        click(&mut rt, "popup-menu-item-snooze-date");
        assert!(drawn(&rt));
        rt.pointer_down(5.0, 400.0);
        rt.pointer_up(5.0, 400.0);
        frames(&mut rt);
        assert!(closed(&rt));
    }

    #[test]
    fn the_command_opens_it_centred_and_a_muted_request_gets_none() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review, true);
        let id = selected(&rt);
        rt.update(|s, tx| actions::snooze_until_a_date(s, tx));
        frames(&mut rt);
        assert!(drawn(&rt));
        let (x, y) = rt.find(SURFACE).unwrap();
        assert!((x - 620.0).abs() < 1.0, "centred in the window: {x}");
        assert!(y > HEADER_HEIGHT && y < 410.0, "under the header: {y}");
        assert!(focused(&rt, &on(start())), "{:?}", rt.presented_focus_key());
        press(&mut rt, Key::Enter);
        assert!(closed(&rt));
        assert_eq!(
            rt.state.store.hold_of(&id).map(|h| h.hold),
            Some(Hold::Time(snooze::morning_after(&Local::now()))),
            "Return alone is Snooze Until Tomorrow"
        );

        // Muted, it's refused as the other snoozes are; and muting under an open calendar closes it.
        let id = selected(&rt);
        rt.update(|s, tx| open(s, tx, &id, From::Command));
        frames(&mut rt);
        assert!(drawn(&rt));
        rt.update(|s, _| s.store.snooze(&id, Hold::Mute));
        frames(&mut rt);
        assert!(closed(&rt), "the calendar follows its request");
        rt.update(|s, _| s.store.select(Some(id.clone())));
        rt.update(|s, tx| actions::snooze_until_a_date(s, tx));
        frames(&mut rt);
        assert!(closed(&rt));
        assert_eq!(rt.state.store.toast.as_deref(), Some("It’s muted. Unmute it first."));
        assert_eq!(offers(&rt, &id), Vec::<String>::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_is_the_same_day_in_the_kits_type_and_chronos() {
        for (y, m, d) in [(2026, 12, 17), (2027, 1, 1), (2028, 2, 29), (2026, 3, 29), (2026, 10, 25)] {
            let day = NaiveDate::from_ymd_opt(y, m, d).unwrap();
            let value = to_value(day).expect("a day the picker holds");
            assert_eq!((value.year(), u32::from(value.month()), u32::from(value.day())), (y, m, d));
            assert_eq!(to_day(value), Some(day));
            assert_eq!(day_key(value), format!("snooze-date-calendar-day-{y:04}-{m:02}-{d:02}"));
        }
        // The picker's days stop where chrono's go on.
        assert_eq!(to_value(NaiveDate::from_ymd_opt(12026, 1, 1).unwrap()), None);
        assert_eq!(to_value(NaiveDate::from_ymd_opt(-4, 1, 1).unwrap()), None);
        assert_eq!(to_day(DateValue::new(1, 1, 1).unwrap()), NaiveDate::from_ymd_opt(1, 1, 1));
        assert_eq!(to_day(DateValue::new(9999, 12, 31).unwrap()), NaiveDate::from_ymd_opt(9999, 12, 31));
    }

    #[test]
    fn the_pick_is_the_id_the_command_table_matches_on() {
        // `actions::not_now` matches the id as written.
        assert_eq!(PICK, "snooze-date");
    }

    #[test]
    fn the_week_starts_where_the_system_says_and_on_monday_otherwise() {
        assert_eq!(week_starts(None), Weekday::Monday);
        assert_eq!(week_starts(Some("")), Weekday::Monday);
        assert_eq!(week_starts(Some("C")), Weekday::Monday);
        assert_eq!(week_starts(Some("en-US")), Weekday::Sunday);
        assert_eq!(week_starts(Some("en-GB")), Weekday::Monday);
        assert_eq!(week_starts(Some("ar-EG")), Weekday::Saturday);
    }
}
