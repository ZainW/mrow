//! The inbox: a bell at the top of the sidebar counting what's new, and the popover it opens
//! with what changed on your requests and reviews, new first.

use std::rc::Rc;

use rune::{El, GrowthSpec, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::headless::listbox::aria_option;
use rune_kit::list_nav::{self, NavAction, NavPolicy, NavStep};
use rune_kit::{Kit, Placement};

use crate::app::App;
use crate::data::inbox::{Event, Group, Kind, Target, groups};
use crate::data::models::Date;
use crate::ui::components::{Chrome, ChromeButton, filled_mark, forge_mark_quiet, long_date, message, rule, short_time};
use crate::ui::detail::{self, Jump};
use crate::ui::icons as I;
use crate::ui::overlay::{Arrival, Panel};
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, ui};
use crate::ui::tips::Tipped;

/// The bell's key, which the popover hangs from and hands focus back to.
const BELL: &str = "inbox-bell";
/// The list's scroll view, and the list in it.
const SCROLL: &str = "inbox-scroll";
const LIST: &str = "inbox-rows";
/// How far the list fades at an edge it runs on past: two lines of a row, so the row the panel's
/// end cuts through goes out over its last lines instead of stopping mid-letter.
const INBOX_FADE: f32 = 28.0;
/// How the fade runs from the edge in: its first third (some 10 points) is the panel's colour
/// alone, so no ghost of a half-cut line shows at the very edge, then it eases up to the row.
const INBOX_FADE_STOPS: [(f32, f32); 3] = [(0.35, 0.0), (0.65, 0.5), (0.85, 0.9)];
/// How tall the list takes a request's row to be before it's measured: its three lines.
const ROW_HEIGHT: f32 = 70.0;

/// A line of the list: "New" or "Earlier" over its requests, or one request.
enum Line {
    Caption(&'static str),
    Request { lead: Event, summary: Option<String>, newest: Date },
}

/// The colour of an event's glyph, as Mine colours a standing mark.
fn kind_color(p: &Pal, kind: Kind) -> rune::Color {
    match kind {
        Kind::Ready | Kind::Approved => p.green,
        Kind::ChangesRequested | Kind::PipelineFailed | Kind::Threads => p.red,
        Kind::ReviewAsked | Kind::AskedAgain | Kind::Pushed | Kind::Mention | Kind::Reply => p.accent,
        Kind::Closed => p.secondary,
    }
}

/// The glyph that opens an event's headline, so its kind is told by a shape as well as a colour:
/// in some themes the accent and the warning red are one ink. The shapes are the ones the lists
/// already use (Mine's standing marks, the queue's badges).
fn kind_mark(p: &Pal, e: &Event) -> El {
    const SIZE: f32 = 12.0;
    let color = kind_color(p, e.kind);
    let glyph = |i: &'static rune::Icon| icon(i, SIZE).color(color);
    let mark = match e.kind {
        Kind::Ready => filled_mark(&I::DISC, &I::SMALL_CHECK, color, p.elevated, SIZE),
        Kind::Approved => glyph(&I::CHECK),
        Kind::ChangesRequested => glyph(&I::EXCLAIM_CIRCLE),
        Kind::PipelineFailed => filled_mark(&I::DISC, &I::CLOSE, color, p.elevated, SIZE),
        Kind::Threads => glyph(&I::BUBBLE_LINE_12),
        Kind::ReviewAsked => glyph(&I::PULL),
        Kind::AskedAgain => glyph(&I::REFRESH),
        Kind::Pushed => glyph(&I::ARROW_UP),
        Kind::Mention => glyph(&I::BUBBLE_TEXT),
        Kind::Reply => glyph(&I::UNDO),
        Kind::Closed if e.title.starts_with("Merged") => glyph(&I::MERGE),
        Kind::Closed => glyph(&I::CLOSED_CIRCLE),
    };
    // The headline's first line is 16 points tall; the glyph sits on its middle.
    el().key("kind").size(SIZE, 16.0).center().child(mark).a11y_hidden()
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
    let requests = groups(&store.inbox);
    let (new, earlier) = requests.split_at(requests.partition_point(|g| !g.lead.done));
    let show_forge = store.forges().len() > 1;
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
        for (title, requests) in [("New", new), ("Earlier", earlier)] {
            if !requests.is_empty() {
                lines.push(Line::Caption(title));
                lines.extend(requests.iter().map(|g| Line::Request { lead: g.lead.clone(), summary: g.summary(), newest: g.newest }));
            }
        }
        let places = crate::ui::sidebar::places(lines.iter().map(|l| matches!(l, Line::Request { .. })));
        let lines = Rc::new(lines);
        let version: Vec<&str> = lines
            .iter()
            .map(|l| match l {
                Line::Caption(title) => *title,
                Line::Request { lead, .. } => lead.request.as_str(),
            })
            .collect();
        let (keys, built) = (lines.clone(), lines.clone());
        let pal = *p;
        // Only the rows in view are built. One is the Tab stop; the keys move the keyboard
        // from request to request.
        let list = col()
            .key(LIST)
            .role("listbox")
            .label("Requests")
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
                    Line::Request { lead, .. } => std::borrow::Cow::Owned(lead.request.clone()),
                },
                move |_: &App, i| match &built[i] {
                    Line::Caption(title) => caption(&pal, title),
                    Line::Request { lead, summary, newest } => request_row(&pal, lead, summary.as_deref(), *newest, show_forge),
                },
            )
            .virtual_row_set_pos(places)
            .on_key(on_key);
        col()
            .key(SCROLL)
            .w_full()
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .scroll_fade(rune::ScrollFade::strength(INBOX_FADE).stops(&INBOX_FADE_STOPS))
            .scroll_margin(INBOX_FADE)
            .child(list)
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

/// Opens the most pressing event on a request and deals with its whole row.
fn open(s: &mut App, tx: &mut Tx, request: &str) {
    let Some(event) = groups(&s.store.inbox).into_iter().map(|g| g.lead).find(|e| e.request == request).cloned() else { return };
    tx.instant();
    s.inbox_open = false;
    s.detail_destination = None;
    if let Some(url) = s.store.open_event(&event.id) {
        let _ = tx.open_url(&url);
    }
    if s.store.selected_id.as_deref() == Some(request) {
        match event.target {
            Target::Request => {}
            Target::NewCommits => jump_to_new_commits(s, tx),
            Target::OpenThread => detail::jump_to_open_thread(s, tx),
            Target::Thread(thread) => detail::destination::thread(s, tx, Some(thread)),
            Target::Pipeline(job) => detail::destination::pipeline(s, tx, job),
        }
    }
    if let Some(id) = &s.store.selected_id {
        tx.scroll_into_view(format!("rows/{id}"));
    }
    tx.focus("queue", false);
}

/// The landing for inbox pushes, ready for the Since your review section in Changes.
fn jump_to_new_commits(s: &mut App, tx: &mut Tx) {
    detail::go(s, tx, Jump::File(None));
}

/// Puts the keyboard on a request's row, scrolling the list only as far as shows it.
fn stand_on(tx: &mut Tx, request: &str) {
    tx.instant();
    tx.scroll_into_view_in(SCROLL, request);
    tx.focus_when_shown_in(LIST, request, true);
}

/// The keys in the list, with the keyboard on a request. The arrows, Home, End and the paging keys
/// mean what they do in the queue (rune-kit's `list_nav`), and j and k step as the arrows do;
/// Return opens the lead event; Delete marks the request's updates done and moves on to the next.
fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd || !list_nav::allows_list_mods(ev.mods) {
        return false;
    }
    let groups = groups(&s.store.inbox);
    let new = groups.partition_point(|g| !g.lead.done);
    let ids: Vec<String> = groups.into_iter().map(|Group { lead, .. }| lead.request.clone()).collect();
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
            if at < new {
                tx.instant();
                s.store.mark_request_done(&ids[at]);
                // Done, it leaves for Earlier, which may be out of view: the keyboard stays with
                // what's new, on the request that took its place, so Delete after Delete clears them.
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

/// The lead update, the request it happened to, and any additional updates.
fn request_row(p: &Pal, e: &Event, summary: Option<&str>, newest: Date, show_forge: bool) -> El {
    let new = !e.done;
    let time = text(short_time(newest)).font(ui(12.0, MEDIUM).features("'tnum' 1")).color(p.tertiary).single_line().help(long_date(newest));
    let mut corner = el().h(16.0).min_w(22.0).child(row().w_full().justify_end().child(if new { time.group_opacity(1.0, 0.0) } else { time }));
    if new {
        let id = e.request.clone();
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
                    s.store.mark_request_done(&id);
                }),
        );
    }
    let title_row = row()
        .gap(8.0)
        .items_start()
        .gap(6.0)
        .child(kind_mark(p, e))
        // In the page's own ink: the glyph before it carries the kind, in colour and in shape.
        .child(text(e.title.clone()).font(ui(13.0, MEDIUM)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(corner);
    let mut reference = row().gap(5.0).center_y().w_full();
    if show_forge {
        reference = reference.child(forge_mark_quiet(p, e.forge, 12.0));
    }
    reference = reference.child(text(e.reference.clone()).font(mono(12.0, 400.0)).color(p.tertiary).single_line().truncate().shrink().min_w(0.0));
    if let Some(summary) = summary {
        reference = reference.child(text(format!("· {summary}")).font(ui(12.0, 400.0)).color(p.secondary).single_line().truncate().shrink().min_w(0.0));
    }
    // The row says all three lines in one name; the check that shows under the pointer is an
    // action of the row's for a screen reader, which has no pointer to show it.
    let body = col()
        .gap(3.0)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(title_row)
        .child(text(e.subject.clone()).font(ui(13.0, 400.0)).color(if new { p.text } else { p.secondary }).single_line().truncate())
        .child(reference)
        .a11y_hidden();
    let dot = el().size(6.0, 6.0).mt(5.5).radius(3.0).fill(if new { p.accent } else { p.accent.alpha(0.0) });
    let (open_id, done_id) = (e.request.clone(), e.request.clone());
    let label = request_label(e, summary, show_forge);
    let mut event = aria_option(row().key(e.request.clone()), Some(&label), false, false, false, None)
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
            s.store.mark_request_done(&done_id);
        });
    }
    event
}

fn request_label(lead: &Event, summary: Option<&str>, show_forge: bool) -> String {
    let mut name = format!("{}. {}, {}", lead.title, lead.subject, lead.reference);
    if show_forge {
        name.push_str(&format!(" on {}", lead.forge.name()));
    }
    if let Some(summary) = summary {
        name.push_str(&format!(". {summary}"));
    }
    if !lead.done {
        name.push_str(", new");
    }
    name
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
                request: format!("{}-{n}", last.request),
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
        groups(&rt.state.store.inbox).into_iter().map(|g| g.lead.request.clone()).collect()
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
        rt.update(|s, _| crate::scene_inbox_grouped(s));
        frames(&mut rt);
        let all = ids(&rt);
        let new = rt.state.store.news_count();
        let grouped = groups(&rt.state.store.inbox);
        let index = grouped.iter().position(|g| g.lead.kind == Kind::Reply).unwrap();
        assert!(index + 1 < new);
        assert_eq!(grouped[index].summary().as_deref(), Some("New commits"));
        assert_eq!(rt.state.store.new_events().filter(|e| e.request == all[index]).count(), 2);
        on(&mut rt, index);
        press(&mut rt, Key::Delete);
        assert!(rt.state.store.inbox.iter().filter(|e| e.request == all[index]).all(|e| e.done));
        assert_eq!(rt.state.store.news_count(), new - 1);
        assert_eq!(ids(&rt)[index], all[index + 1], "the next one took its place");
        assert_eq!(at(&rt), Some(index), "and has the keyboard");
        on(&mut rt, 0);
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
        let event = groups(&rt.state.store.inbox)[0].lead.clone();
        press(&mut rt, Key::Enter);
        assert!(!rt.state.inbox_open);
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(event.request.as_str()));
        assert!(rt.state.store.inbox.iter().filter(|e| e.request == event.request).all(|e| e.done));
        assert_eq!(rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key).as_deref(), Some("queue"));
    }

    #[test]
    fn an_event_reads_as_an_option_with_its_place_in_the_list() {
        let _serial = crate::test_support::serial();
        let mut rt = window(0);
        rt.update(|s, _| crate::scene_inbox_grouped(s));
        frames(&mut rt);
        let all = ids(&rt);
        let groups = groups(&rt.state.store.inbox);
        let index = groups.iter().position(|g| g.lead.kind == Kind::Reply).unwrap();
        let list = told(&rt, LIST);
        assert_eq!((list["role"].as_str(), list["name"].as_str(), list["setSize"].as_u64()), (Some("list-box"), Some("Requests"), Some(all.len() as u64)));
        let row = told(&rt, &all[index]);
        assert_eq!(row["role"].as_str(), Some("list-box-option"));
        assert_eq!(row["name"].as_str(), Some(format!("Ines replied to you. {}, cli#42 on GitHub. New commits, new", groups[index].lead.subject).as_str()));
        assert_eq!(row["position"].as_u64(), Some(index as u64 + 1));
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

    #[test]
    fn inbox_pipeline_target_opens_and_reveals_the_failed_job() {
        let _serial = crate::test_support::serial();
        let mut rt = window(0);
        rt.update(|s, _| {
            crate::with_jobs(s, "92", false);
            let mut event = crate::fixtures::events().into_iter().find(|e| e.kind == Kind::PipelineFailed).unwrap();
            let request = event.request.clone();
            let job = s.store.jobs[&request].value().unwrap().iter().find(|j| j.failed_hard()).unwrap();
            let log = crate::data::models::JobLog::tail(crate::fixtures::JOB_LOG.as_bytes(), crate::data::models::LOG_LINES);
            s.store.job_logs.insert(crate::data::store::Store::log_key(&request, job.id), crate::data::store::Loadable::Loaded(Rc::new(log)));
            event.target = Target::Pipeline(Some(job.name.clone()));
            s.store.inbox = vec![event];
            s.detail_tabs.insert(request, detail::Tab::Changes);
        });
        frames(&mut rt);
        on(&mut rt, 0);
        press(&mut rt, Key::Enter);
        let request = rt.state.store.selected_id.as_deref().unwrap();
        assert_eq!(rt.state.tab(request), detail::Tab::Overview);
        let job = rt.state.store.jobs[request].value().unwrap().iter().find(|j| j.failed_hard()).unwrap();
        assert!(rt.state.store.open_logs.contains(&crate::data::store::Store::log_key(request, job.id)));
        let job_key = format!("job-{}", job.id);
        let header = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(job_key.as_str())).expect("the failed job is built");
        assert!((70.0..420.0).contains(&header.rect[1]), "the job is near the top of the page: {:?}", header.rect);
    }

    #[test]
    fn inbox_personal_events_go_to_the_thread_even_if_another_one_is_open() {
        let _serial = crate::test_support::serial();
        let mut rt = window(0);
        rt.update(|s, _| {
            let mut event = crate::fixtures::events().into_iter().find(|e| e.reference == "ledger!214").unwrap();
            event.kind = Kind::Mention;
            event.target = Target::Thread("t4".into());
            s.store.inbox = vec![event];
        });
        frames(&mut rt);
        on(&mut rt, 0);
        press(&mut rt, Key::Enter);
        let request = rt.state.store.selected_id.as_deref().unwrap();
        assert_eq!(rt.state.tab(request), detail::Tab::Conversation);
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("thread:t4") && (70.0..420.0).contains(&e.rect[1])));
    }
}
