//! The inbox: a bell at the top of the sidebar counting what's new, and the popover it opens
//! with what changed on your requests and reviews, new first.

use std::rc::Rc;

use rune::{El, GrowthSpec, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::headless::listbox::aria_option;
use rune_kit::list_nav::{self, NavAction, NavPolicy, NavStep};
use rune_kit::{Kit, Placement};

use crate::app::App;
use crate::data::inbox::{Event, Kind};
use crate::ui::components::{Chrome, ChromeButton, long_date, message, rule, short_time};
use crate::ui::icons as I;
use crate::ui::overlay::{Arrival, Panel};
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, ui};
use crate::ui::tips::Tipped;

/// The bell's key, which the popover hangs from and hands focus back to.
const BELL: &str = "inbox-bell";
/// The list's scroll view, and the list in it.
const SCROLL: &str = "inbox-scroll";
const LIST: &str = "inbox-rows";
/// How tall the list takes an event to be before it's measured: its three lines.
const ROW_HEIGHT: f32 = 70.0;

/// A line of the list: "New" or "Earlier" over its events, or an event.
enum Line {
    Caption(&'static str),
    Event(Event),
}

/// The events in the order the list shows them: what's new, then what's dealt with.
fn listed(inbox: &[Event]) -> impl Iterator<Item = &Event> {
    inbox.iter().filter(|e| !e.done).chain(inbox.iter().filter(|e| e.done))
}

/// The colour of an event's title, as Mine colours a next step.
pub fn kind_color(p: &Pal, kind: Kind) -> rune::Color {
    match kind {
        Kind::Ready | Kind::Approved => p.green,
        Kind::ChangesRequested | Kind::PipelineFailed | Kind::Threads => p.red,
        Kind::ReviewAsked | Kind::AskedAgain | Kind::Pushed => p.accent,
        Kind::Closed => p.secondary,
    }
}

pub fn toggle(s: &mut App, tx: &mut Tx) {
    // Opened and closed often, from the keyboard too: it lands at once.
    tx.instant();
    if !s.sidebar_visible {
        s.set_sidebar_visible(true);
    }
    crate::ui::settings::close(s, tx);
    s.inbox_open = !s.inbox_open;
}

/// The bell, with a count of what's new beside it.
pub fn bell(s: &App, p: &Pal) -> El {
    let count = s.store.news_count();
    let open = s.inbox_open;
    ChromeButton::new(BELL, "Inbox")
        .icon(&I::BELL, 15.0)
        .badge(count)
        .keys(crate::ui::actions::keys_for("inbox"))
        .on(open)
        .build(p)
        .label(if count > 0 { format!("Inbox, {count} new") } else { "Inbox".to_string() })
        .expanded(open)
        .on_press(toggle)
}

/// "New" or "Earlier": the name of the group of events under it, and no event itself.
fn caption(p: &Pal, title: &str) -> El {
    el().role("group")
        .label(title.to_string())
        .w_full()
        .px(10.0)
        .pt(10.0)
        .pb(4.0)
        .child(text(title.to_string()).font(ui(12.0, MEDIUM)).color(p.tertiary).single_line().a11y_hidden())
}

/// The popover under the bell, as layers over the window.
pub fn panel(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    let store = &s.store;
    let width = (s.sidebar_shown() - 16.0).max(360.0);
    let new: Vec<&Event> = store.inbox.iter().filter(|e| !e.done).collect();
    let earlier: Vec<&Event> = store.inbox.iter().filter(|e| e.done).collect();
    let mut head = row()
        .key("inbox-head")
        .w_full()
        .h(44.0)
        .pl(16.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .child(text("Inbox").font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
        .child(el().grow(1.0));
    if !new.is_empty() {
        head = head.child(ChromeButton::new("mark-all-done", "Mark All Done").style(Chrome::Text).build(p).on_press(|s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.store.mark_all_done();
        }));
    }
    let body = if store.inbox.is_empty() {
        col().key("inbox-empty").w_full().py(12.0).child(message(p, Some(&I::BELL), &["Nothing in your inbox."]))
    } else {
        let mut lines = Vec::new();
        for (title, events) in [("New", &new), ("Earlier", &earlier)] {
            if !events.is_empty() {
                lines.push(Line::Caption(title));
                lines.extend(events.iter().map(|e| Line::Event((*e).clone())));
            }
        }
        let places = crate::ui::sidebar::places(lines.iter().map(|l| matches!(l, Line::Event(_))));
        let lines = Rc::new(lines);
        let version: Vec<&str> = lines
            .iter()
            .map(|l| match l {
                Line::Caption(title) => *title,
                Line::Event(e) => e.id.as_str(),
            })
            .collect();
        let (keys, built) = (lines.clone(), lines.clone());
        let pal = *p;
        // Only the events in view are built: an inbox left alone for a week is a long list. One of
        // them is the Tab stop, and the keys move the keyboard from event to event.
        let list = col()
            .key(LIST)
            .role("listbox")
            .label("Events")
            .focus_group()
            .w_full()
            .px(6.0)
            .pb(6.0)
            .growth(GrowthSpec::default())
            .virtual_rows_version(&version)
            .virtual_rows(
                lines.len(),
                ROW_HEIGHT,
                move |_: &App, i| match &keys[i] {
                    Line::Caption(title) => std::borrow::Cow::Owned(format!("caption-{title}")),
                    Line::Event(e) => std::borrow::Cow::Owned(e.id.clone()),
                },
                move |_: &App, i| match &built[i] {
                    Line::Caption(title) => caption(&pal, title),
                    Line::Event(e) => event_row(&pal, e),
                },
            )
            .virtual_row_set_pos(places)
            .on_key(on_key);
        col().key(SCROLL).w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).scroll_edge_fade(16.0).scroll_margin(16.0).child(list)
    };
    let content = col().w(width).max_h(560.0).min_h(0.0).child(head).child(rule(p)).child(body);
    // Opened and closed often: it lands at once both ways.
    Panel { key: "inbox", label: "Inbox", anchor: BELL, placement: Placement::BottomEnd, gap: 4.0, arrival: Arrival::Plain }.layers(
        k,
        content,
        |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.inbox_open = false;
        },
    )
}

/// Opens the request an event happened to, as a press on its row does, and closes the inbox.
fn open(s: &mut App, tx: &mut Tx, event: &str) {
    tx.instant();
    s.inbox_open = false;
    if let Some(url) = s.store.open_event(event) {
        let _ = tx.open_url(&url);
    }
    if let Some(id) = &s.store.selected_id {
        tx.scroll_into_view(format!("rows/{id}"));
    }
    tx.focus("queue", false);
}

/// Puts the keyboard on an event's row, scrolling the list only as far as shows it.
fn stand_on(tx: &mut Tx, event: &str) {
    tx.instant();
    tx.scroll_into_view_in(SCROLL, event);
    tx.focus_when_shown_in(LIST, event, true);
}

/// The keys in the list, with the keyboard on an event. The arrows, Home, End and the paging keys
/// mean what they do in the queue (rune-kit's `list_nav`), and j and k step as the arrows do;
/// Return opens the event's request; Delete marks a new one done and moves on to the next.
fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd || !list_nav::allows_list_mods(ev.mods) {
        return false;
    }
    let ids: Vec<String> = listed(&s.store.inbox).map(|e| e.id.clone()).collect();
    let at = tx.focused().and_then(|key| ids.iter().position(|id| id == key));
    let go = |tx: &mut Tx, step: NavStep| {
        // With the keyboard on none of them, every step but End starts from the top.
        let to = match (at, step) {
            (None, NavStep::Up | NavStep::Down | NavStep::PageUp(_) | NavStep::PageDown(_)) => Some(0),
            _ => step.target(at, ids.len(), false),
        };
        if let Some(to) = to.filter(|to| Some(*to) != at) {
            stand_on(tx, &ids[to]);
        }
        true
    };
    match &ev.key {
        Key::Text(t) if t == "j" => return go(tx, NavStep::Down),
        Key::Text(t) if t == "k" => return go(tx, NavStep::Up),
        Key::Backspace | Key::Delete => {
            let Some(at) = at else { return false };
            let new = s.store.inbox.iter().filter(|e| !e.done).count();
            if at < new {
                tx.instant();
                s.store.mark_done(&ids[at]);
                // Done, it leaves for Earlier, which may be out of view: the keyboard stays with
                // what's new, on the event that took its place, so Delete after Delete clears them.
                let next = if at + 1 < new { Some(at + 1) } else { at.checked_sub(1) };
                stand_on(tx, &ids[next.unwrap_or(at)]);
            }
            return true;
        }
        _ => {}
    }
    match NavPolicy::list(false).decode(ev, 1) {
        Some(NavAction::Move { step: step @ (NavStep::PageUp(_) | NavStep::PageDown(_)), .. }) => {
            let down = matches!(step, NavStep::PageDown(_));
            // A page is what the list shows, which only its layout knows.
            tx.read_layout(SCROLL, move |_: &mut App, rect: Option<[f32; 4]>, tx: &mut Tx| {
                let page = list_nav::page_size(rect.map_or(0.0, |rect| rect[3]), ROW_HEIGHT);
                let step = if down { NavStep::PageDown(page) } else { NavStep::PageUp(page) };
                if let Some(to) = step.target(at, ids.len(), false).filter(|to| Some(*to) != at) {
                    stand_on(tx, &ids[to]);
                }
            });
            true
        }
        Some(NavAction::Move { step, .. }) => go(tx, step),
        Some(NavAction::Activate) => match at {
            Some(at) => {
                open(s, tx, &ids[at]);
                true
            }
            None => false,
        },
        _ => false,
    }
}

/// One event: what happened, coloured by kind, then the request it happened to. A press opens
/// the request; a new one can be marked done from the check on hover, or with Delete.
fn event_row(p: &Pal, e: &Event) -> El {
    let new = !e.done;
    let time = text(short_time(e.at)).font(ui(12.0, MEDIUM).features("'tnum' 1")).color(p.tertiary).single_line().help(long_date(e.at));
    let mut corner = el().h(16.0).min_w(22.0).child(row().w_full().justify_end().child(if new { time.group_opacity(1.0, 0.0) } else { time }));
    if new {
        let id = e.id.clone();
        // The time gives way to the check while the pointer is on the row.
        corner = corner.child(
            el().key("done")
                .role("button")
                .label("Mark Done")
                .focusable(false)
                .size(22.0, 22.0)
                .pin(None, Some(-3.0), Some(-5.0), None)
                .radius(6.0)
                .center()
                .group_opacity(0.0, 1.0)
                .hover(p.hover)
                .press(p.hover)
                .tip("Mark Done", crate::ui::tips::keys("backspace"))
                .child(icon(&I::CHECK, 12.0).color(p.secondary))
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    s.store.mark_done(&id);
                }),
        );
    }
    let title_row = row()
        .gap(8.0)
        .items_start()
        .child(text(e.title.clone()).font(ui(13.0, MEDIUM)).color(kind_color(p, e.kind)).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(corner);
    // The row says all three lines in one name; the check that shows under the pointer is an
    // action of the row's for a screen reader, which has no pointer to show it.
    let body = col()
        .gap(3.0)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(title_row)
        .child(text(e.subject.clone()).font(ui(13.0, 400.0)).color(if new { p.text } else { p.secondary }).single_line().truncate())
        .child(text(e.reference.clone()).font(mono(12.0, 400.0)).color(p.tertiary).single_line().truncate())
        .a11y_hidden();
    let dot = el().size(6.0, 6.0).mt(5.5).radius(3.0).fill(if new { p.accent } else { p.accent.alpha(0.0) });
    let (open_id, done_id) = (e.id.clone(), e.id.clone());
    let name = format!("{}. {}, {}{}", e.title, e.subject, e.reference, if new { ", new" } else { "" });
    let mut event = aria_option(row().key(e.id.clone()), Some(&name), false, false, false, None)
        .focusable(true)
        .no_focus_ring()
        .w_full()
        .items_start()
        .gap(8.0)
        .pl(10.0)
        .pr(12.0)
        .py(8.0)
        .radius(7.0)
        .hover_group()
        .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
        .hover(p.hover)
        .press(p.hover)
        .focus_fill(p.hover)
        .child(dot)
        .child(body)
        .on_press(move |s: &mut App, tx: &mut Tx| open(s, tx, &open_id));
    if new {
        event = event.a11y_action("done", "Mark Done", move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.store.mark_done(&done_id);
        });
    }
    event
}

#[cfg(test)]
mod tests {
    use rune::{Key, KeyEvent, Runtime};

    use super::*;
    use crate::data::prefs;

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn press(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent::from(key));
        frames(rt);
    }

    /// The window with the inbox open on the fixture's events and `more` older ones, dealt with.
    fn window(more: usize) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| {
            crate::scene_inbox(s);
            let last = s.store.inbox.last().cloned().expect("an event");
            s.store.inbox.extend((0..more).map(|n| Event {
                id: format!("{}-{n}", last.id),
                title: format!("Pipeline passed, run {n}"),
                at: last.at - chrono::Duration::hours(n as i64 + 1),
                done: true,
                ..last.clone()
            }));
        });
        frames(&mut rt);
        rt
    }

    fn ids(rt: &Runtime<App>) -> Vec<String> {
        listed(&rt.state.store.inbox).map(|e| e.id.clone()).collect()
    }

    /// Puts the keyboard on the event at `at`, as the keys would.
    fn on(rt: &mut Runtime<App>, at: usize) {
        let id = ids(rt)[at].clone();
        rt.update(move |_, tx| stand_on(tx, &id));
        frames(rt);
    }

    /// Which event the keyboard is on.
    fn at(rt: &Runtime<App>) -> Option<usize> {
        let key = rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key)?;
        ids(rt).iter().position(|id| *id == key)
    }

    /// Whether the focused row is drawn whole inside the list's scroll view.
    fn in_view(rt: &Runtime<App>) -> bool {
        let view = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(SCROLL)).expect("the scroll view").rect;
        let row = rt.elements().into_iter().find(|e| e.focused).expect("a focused row").rect;
        row[1] >= view[1] - 0.5 && row[1] + row[3] <= view[1] + view[3] + 0.5
    }

    fn told(rt: &Runtime<App>, key: &str) -> rune::rune_json::Value {
        fn find<'a>(v: &'a rune::rune_json::Value, key: &str) -> Option<&'a rune::rune_json::Value> {
            if v["key"] == key {
                return Some(v);
            }
            v["children"].as_array()?.iter().find_map(|c| find(c, key))
        }
        find(&rt.accessibility_json(), key).cloned().unwrap_or_else(|| panic!("{key} is in the accessibility tree"))
    }

    #[test]
    fn a_long_inbox_builds_the_events_in_view_and_the_keys_reach_them_all() {
        let _serial = crate::test_support::serial();
        let mut rt = window(200);
        let all = ids(&rt);
        assert!(all.len() > 200);
        let built = rt.elements().iter().filter(|e| e.role == "option").count();
        assert!(built > 0 && built < 60, "{built} of {} events are built", all.len());

        on(&mut rt, 0);
        assert_eq!(at(&rt), Some(0));
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Text("j".into()));
        assert_eq!(at(&rt), Some(2));
        press(&mut rt, Key::Text("k".into()));
        press(&mut rt, Key::Up);
        press(&mut rt, Key::Up);
        assert_eq!(at(&rt), Some(0), "it stops at the top");

        let view = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(SCROLL)).expect("the scroll view").rect;
        let page = list_nav::page_size(view[3], ROW_HEIGHT);
        assert!(page > 1, "a page of {page}");
        press(&mut rt, Key::PageDown);
        assert_eq!(at(&rt), Some(page));
        assert!(in_view(&rt));
        press(&mut rt, Key::End);
        assert_eq!(at(&rt), Some(all.len() - 1), "End reaches an event that wasn't built");
        assert!(in_view(&rt));
        press(&mut rt, Key::PageUp);
        assert_eq!(at(&rt), Some(all.len() - 1 - page));
        press(&mut rt, Key::Home);
        assert_eq!(at(&rt), Some(0));
        assert!(in_view(&rt));
    }

    #[test]
    fn delete_marks_an_event_done_and_moves_on_and_return_opens_its_request() {
        let _serial = crate::test_support::serial();
        let mut rt = window(0);
        let all = ids(&rt);
        let new = rt.state.store.news_count();
        assert!(new >= 3, "{new} new events");
        on(&mut rt, 0);
        press(&mut rt, Key::Delete);
        assert_eq!(rt.state.store.news_count(), new - 1);
        assert_eq!(ids(&rt)[0], all[1], "the next one took its place");
        assert_eq!(at(&rt), Some(0), "and has the keyboard");
        press(&mut rt, Key::Backspace);
        assert_eq!(rt.state.store.news_count(), new - 2);
        assert_eq!(at(&rt), Some(0));
        // One that's dealt with has nothing to mark.
        on(&mut rt, new - 2);
        let before = rt.state.store.inbox.clone();
        press(&mut rt, Key::Delete);
        assert_eq!(rt.state.store.inbox, before);

        // Return opens the event's request and hands the keyboard to the queue.
        on(&mut rt, 0);
        let event = rt.state.store.inbox.iter().find(|e| e.id == ids(&rt)[0]).cloned().unwrap();
        press(&mut rt, Key::Enter);
        assert!(!rt.state.inbox_open);
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(event.request.as_str()));
        assert!(rt.state.store.inbox.iter().find(|e| e.id == event.id).is_some_and(|e| e.done));
        assert_eq!(rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key).as_deref(), Some("queue"));
    }

    #[test]
    fn an_event_reads_as_an_option_with_its_place_in_the_list() {
        let _serial = crate::test_support::serial();
        let rt = window(0);
        let all = ids(&rt);
        let first = rt.state.store.inbox.iter().find(|e| e.id == all[0]).cloned().unwrap();
        let list = told(&rt, LIST);
        assert_eq!((list["role"].as_str(), list["name"].as_str(), list["setSize"].as_u64()), (Some("list-box"), Some("Events"), Some(all.len() as u64)));
        let row = told(&rt, &all[0]);
        assert_eq!(row["role"].as_str(), Some("list-box-option"));
        assert_eq!(row["name"].as_str(), Some(format!("{}. {}, {}, new", first.title, first.subject, first.reference).as_str()));
        assert_eq!(row["position"].as_u64(), Some(1));
        assert_eq!(row["customActions"][0]["description"].as_str(), Some("Mark Done"), "its hover button is an action of the row's");
        assert!(row["children"].as_array().is_none_or(|inside| inside.is_empty()), "{row}");
        let earlier = rt.state.store.news_count();
        let done = told(&rt, &all[earlier]);
        assert_eq!(done["position"].as_u64(), Some(earlier as u64 + 1), "counted on from what's new");
        assert!(done["customActions"].is_null(), "{done}");
        let caption = told(&rt, "caption-New");
        assert_eq!((caption["role"].as_str(), caption["name"].as_str()), (Some("group"), Some("New")));
        assert!(caption["position"].is_null(), "a caption is no event");
    }
}
