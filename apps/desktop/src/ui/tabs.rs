//! The header's tabs: the requests kept open, then the one being previewed.

use rune::text::Span;
use rune::{Cx, El, PointerPress, ScrollFade, Transition, Tx, el, icon, rich, row};
use rune_kit::headless::tab_strip::{aria_tab, aria_tab_list};

use crate::app::App;
use crate::data::models::MergeRequest;
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, ui};
use crate::ui::{actions, menus};

/// Squeezed by a narrow window, a tab gives up its title down to this: the glyph and the reference.
const TAB_MIN: f32 = 88.0;
const TAB_GAP: f32 = 3.0;
/// How far the strip fades at an edge it has scrolled past.
const TAB_FADE: f32 = 24.0;
/// What the strip keeps clear before the filter field.
const STRIP_END: f32 = 12.0;

/// One tab of the strip: a kept request, or the previewed one.
struct Tab<'a> {
    item: &'a MergeRequest,
    active: bool,
    preview: bool,
    unread: bool,
}

/// The kept tabs, then the previewed merge request (selected, not kept) in a dashed outline.
///
/// The row is a tab list: each tab says which it is of how many and whether it's the open one,
/// and the arrows, Home and End move among them. Showing a request marks it read and loads it,
/// so a tab the keys pass isn't opened: Return or Space opens the one in focus.
pub fn strip(s: &App, p: &Pal, cx: &Cx<App>) -> El {
    let store = &s.store;
    let selected = store.selected_id.as_deref();
    let kept = store.tab_items();
    let mut tabs: Vec<Tab> =
        kept.iter().map(|item| Tab { item, active: selected == Some(item.id.as_str()), preview: false, unread: store.unread(item) }).collect();
    if let Some(item) = store.selected().filter(|item| !store.tabs.contains(&item.id)) {
        tabs.push(Tab { item, active: true, preview: true, unread: false });
    }
    let count = tabs.len();
    // Squeezed, tabs give up their titles instead of running under the filter field. Once every
    // one of them is down to its glyph and reference and they still don't fit, the strip scrolls.
    let room = cx.layout_size("header/tabs").map(|size| size[0] - STRIP_END);
    let least = count as f32 * TAB_MIN + count.saturating_sub(1) as f32 * TAB_GAP;
    let scrolls = room.is_some_and(|room| least > room);
    let mut list = row().key("tab-list").instant_changes().gap(TAB_GAP).center_y();
    if !scrolls {
        list = list.shrink().min_w(0.0);
    }
    list = aria_tab_list(list, "Open tabs", None).no_focus_follows();
    for (index, tab) in tabs.iter().enumerate() {
        list = list.child(aria_tab(chip(p, tab, scrolls), index, count, tab.active, true));
    }
    let strip = row().key("tabs").pr(STRIP_END);
    if !scrolls {
        return strip.clip_rounded(0.0).child(list);
    }
    let view = row()
        .key("tab-scroll")
        .h(28.0)
        .shrink()
        .min_w(0.0)
        .scroll_x()
        .scroll_x_wheel(true)
        .scroll_fade(ScrollFade::strength(TAB_FADE).linear().full_at(0.1))
        .scroll_margin(TAB_FADE)
        .child(list);
    strip.child(view).children(selected.map(|id| reveal("tab-scroll", format!("tab-{id}"))))
}

/// Brings the open request's tab into view in a strip that scrolls, however the request came to be
/// shown (the queue, the keys that step through tabs, a notification): it mounts anew for each.
fn reveal(scroll: &'static str, tab: String) -> El {
    el().key(format!("reveal-{tab}")).a11y_hidden().transition(Transition::none()).on_mount(move |_: &mut App, tx: &mut Tx| {
        tx.scroll_into_view_in(scroll, tab.clone());
        // Nothing the view draws changed: the strip scrolls without the window being rebuilt.
        tx.live_only();
    })
}

/// A tab's label: its reference, then its title a step quieter.
fn label(p: &Pal, item: &MergeRequest, active: bool) -> El {
    let reference = format!("{}{}", item.kind().reference_mark(), item.iid);
    let label = format!("{reference}  {}", item.title);
    let spans = vec![
        Span::new(0, reference.len()).mono().size(12.0).weight(MEDIUM).color(if active { p.text } else { p.secondary }),
        Span::new(reference.len(), label.len()).color(if active { p.secondary } else { p.tertiary }),
    ];
    rich(label, spans).font(ui(13.0, 400.0)).single_line().truncate()
}

/// The button that takes the glyph's place while the pointer is on its tab.
fn close_button(p: &Pal, id: &str, preview: bool) -> El {
    let id = id.to_string();
    el().key("close")
        .role("button")
        .label(if preview { "Close Preview" } else { "Close Tab" })
        .size(16.0, 16.0)
        .radius(4.0)
        .center()
        .fill(p.well)
        .group_opacity(0.0, 1.0)
        .help(if preview { "Close Preview".to_string() } else { actions::tip("Close Tab", "close-tab") })
        .child(icon(&I::SMALL_X, 11.0).color(p.secondary))
        .on_press(move |s: &mut App, tx: &mut Tx| close(s, &id, tx))
}

fn tip(item: &MergeRequest, preview: bool) -> String {
    if preview { actions::tip(&format!("{}\nDouble-click to keep it open", item.full_reference()), "keep") } else { item.full_reference() }
}

/// What assistive technology calls a tab: where the request lives, then what it is.
fn name(item: &MergeRequest) -> String {
    format!("{}, {}", item.full_reference(), item.title)
}

fn select(s: &mut App, id: &str, tx: &mut Tx) {
    tx.instant();
    s.store.select(Some(id.to_string()));
}

fn close(s: &mut App, id: &str, tx: &mut Tx) {
    tx.instant();
    s.store.close_tab(id);
}

/// A double press keeps the preview in a tab; on a kept tab it's two presses.
fn keep(s: &mut App, id: &str, tx: &mut Tx) {
    if !s.store.tabs.iter().any(|t| t == id) {
        tx.instant();
        s.store.open_tab(id, true);
    }
}

fn chip(p: &Pal, tab: &Tab, squeezed: bool) -> El {
    let &Tab { item, active, preview, unread } = tab;
    let glyph = el()
        .size(16.0, 16.0)
        .center()
        .child(icon(&I::PULL, 12.0).color(if active { p.secondary } else { p.tertiary }).group_opacity(1.0, 0.0))
        .child(close_button(p, &item.id, preview).absolute(0.0, 0.0));
    let mut chip = row().key(format!("tab-{}", item.id)).label(name(item));
    // In a strip that scrolls every tab is down to its glyph and reference; otherwise the row
    // squeezes them toward that as it runs out of room.
    chip = if squeezed { chip.w(TAB_MIN) } else { chip.shrink().min_w(TAB_MIN) };
    chip = chip
        .h(28.0)
        .pl(6.0)
        .pr(10.0)
        .gap(6.0)
        .center_y()
        .radius(8.0)
        .hover_group()
        .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
        // A press on a tab leaves the keyboard where it was, so J and K still walk the queue.
        .keyboard_focus_only()
        // Inside the tab: the strip clips what is drawn past its edges.
        .focus_ring(2.0, -2.0, p.accent)
        .child(glyph)
        .child(label(p, item, active).max_w(200.0));
    if unread && !active {
        chip = chip.description("Unread").child(el().size(5.0, 5.0).radius(2.5).fill(p.accent));
    }
    if active {
        chip = chip.fill(p.elevated).border(1.0, if preview { p.strong_line } else { p.line });
        if preview {
            chip = chip.border_dash(3.0, 2.5);
        }
    } else {
        chip = chip.hover(p.well);
    }
    let (id, id2, id3, id4) = (item.id.clone(), item.id.clone(), item.id.clone(), item.id.clone());
    chip.help(tip(item, preview))
        .on_press(move |s: &mut App, tx: &mut Tx| select(s, &id, tx))
        .on_double_press(move |s: &mut App, tx: &mut Tx| keep(s, &id2, tx))
        .on_middle_press(move |s: &mut App, tx: &mut Tx| close(s, &id3, tx))
        .on_secondary_press(move |s: &mut App, at: PointerPress, tx: &mut Tx| menus::tab(s, &id4, preview, at, tx))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{ElementInfo, Env, Key, KeyEvent, PointerButton, Runtime, TitlebarAction};

    use super::*;
    use crate::data::prefs::{self, Prefs};

    const WINDOW: (f32, f32) = (1240.0, 820.0);

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    /// The window as `main` builds it, on a made-up scene and settings that are never saved.
    fn window(size: (f32, f32), prefs: Prefs, scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs));
        let mut rt = crate::window_app().headless_runtime(size, Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt);
        rt
    }

    /// Three kept tabs, the first of them shown.
    fn three_tabs(s: &mut App) {
        crate::scene_tabs(s);
        let third = s.store.visible_items()[2].id.clone();
        s.store.open_tab(&third, false);
    }

    /// Two kept tabs and a third request previewed after them.
    fn two_tabs_and_a_preview(s: &mut App) {
        crate::scene_tabs(s);
        let third = s.store.visible_items()[2].id.clone();
        s.store.select(Some(third));
    }

    fn key(id: &str) -> String {
        format!("tab-{id}")
    }

    fn element(rt: &Runtime<App>, key: &str) -> ElementInfo {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).unwrap_or_else(|| panic!("no element {key}"))
    }

    /// The key of the element the keyboard is on.
    fn focused(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key)
    }

    fn focus(rt: &mut Runtime<App>, key: String) {
        rt.update(move |_, tx| tx.focus(key.clone(), true));
        frames(rt);
    }

    fn press(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent::from(key));
        frames(rt);
    }

    fn shown(rt: &Runtime<App>) -> Option<&str> {
        rt.state.store.selected_id.as_deref()
    }

    /// What assistive technology is told of each tab, in order: whether it's the open one, and
    /// its place among how many.
    fn said(rt: &Runtime<App>, tabs: &[String], key: fn(&str) -> String) {
        let said = rt.a11y_json().to_string();
        let open = shown(rt).map(str::to_string);
        for (index, id) in tabs.iter().enumerate() {
            let tab = element(rt, &key(id));
            assert_eq!(tab.role, "tab");
            assert!(tab.focusable, "the keyboard reaches every tab");
            let title = &rt.state.store.item(id).expect("the request").title;
            assert!(tab.label.as_deref().is_some_and(|l| l.contains(title.as_str())), "tab {index} is named by its request");
            let place = format!(r#""se":{},"n":[{},{}],"o":"tab""#, open.as_deref() == Some(id.as_str()), index + 1, tabs.len());
            assert!(said.contains(&place), "tab {index} says {place}");
        }
    }

    #[test]
    fn the_strip_is_a_tab_list_that_says_which_tab_is_open() {
        let _serial = crate::test_support::serial();
        let rt = window(WINDOW, Prefs::default(), three_tabs);
        assert_eq!(element(&rt, "tab-list").role, "tablist");
        said(&rt, &rt.state.store.tabs.clone(), key);
    }

    #[test]
    fn the_arrow_keys_move_among_the_tabs_and_return_opens_the_one_in_focus() {
        let _serial = crate::test_support::serial();
        let mut rt = window(WINDOW, Prefs::default(), three_tabs);
        let tabs = rt.state.store.tabs.clone();
        focus(&mut rt, key(&tabs[0]));
        press(&mut rt, Key::Right);
        assert_eq!(focused(&rt), Some(key(&tabs[1])));
        assert_eq!(shown(&rt), Some(tabs[0].as_str()), "passing a tab doesn't open it, which would mark it read");
        press(&mut rt, Key::End);
        assert_eq!(focused(&rt), Some(key(&tabs[2])));
        press(&mut rt, Key::Home);
        assert_eq!(focused(&rt), Some(key(&tabs[0])));
        press(&mut rt, Key::Left);
        assert_eq!(focused(&rt), Some(key(&tabs[2])), "the arrows go round");
        press(&mut rt, Key::Enter);
        assert_eq!(shown(&rt), Some(tabs[2].as_str()));
        assert_eq!(rt.state.store.tabs, tabs, "and no key moved a tab");
    }

    #[test]
    fn a_press_on_a_tab_keeps_the_keyboard_off_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(WINDOW, Prefs::default(), three_tabs);
        let tabs = rt.state.store.tabs.clone();
        let (x, y) = rt.find(&key(&tabs[1])).expect("the second tab");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(&mut rt);
        assert_eq!(shown(&rt), Some(tabs[1].as_str()));
        // As before the tabs took the keyboard at all: a press leaves it off them, so the window's
        // own keys (J and K through the queue) go on working.
        assert_eq!(focused(&rt), None, "the pointer opens a tab without putting the keyboard on it");
    }

    #[test]
    fn a_middle_click_closes_a_tab_without_showing_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(WINDOW, Prefs::default(), three_tabs);
        let tabs = rt.state.store.tabs.clone();
        let (x, y) = rt.find(&key(&tabs[1])).expect("the second tab");
        rt.button_down(x, y, PointerButton::Middle);
        rt.button_up(x, y, PointerButton::Middle);
        frames(&mut rt);
        assert_eq!(rt.state.store.tabs, [tabs[0].clone(), tabs[2].clone()]);
        assert_eq!(shown(&rt), Some(tabs[0].as_str()));
    }

    /// Clicks the close button of the tab keyed `tab`, with the pointer on it first as a hand has it.
    fn click_close(rt: &mut Runtime<App>, tab: &str) {
        let tab = element(rt, tab).rect;
        let close = rt
            .elements()
            .into_iter()
            .find(|e| e.role == "button" && e.label.as_deref() == Some("Close Tab") && e.rect[0] >= tab[0] && e.rect[0] + e.rect[2] <= tab[0] + tab[2] + 0.5)
            .expect("the tab's close button")
            .rect;
        let (x, y) = (close[0] + close[2] / 2.0, close[1] + close[3] / 2.0);
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    #[test]
    fn the_close_button_under_the_pointer_closes_its_tab() {
        let _serial = crate::test_support::serial();
        let mut rt = window(WINDOW, Prefs::default(), three_tabs);
        let tabs = rt.state.store.tabs.clone();
        click_close(&mut rt, &key(&tabs[1]));
        assert_eq!(rt.state.store.tabs, [tabs[0].clone(), tabs[2].clone()]);
    }

    #[test]
    fn a_double_click_keeps_the_preview_in_a_tab() {
        let _serial = crate::test_support::serial();
        let mut rt = window(WINDOW, Prefs::default(), two_tabs_and_a_preview);
        let preview = shown(&rt).expect("a preview").to_string();
        assert!(!rt.state.store.tabs.contains(&preview));
        let (x, y) = rt.find(&key(&preview)).expect("the preview's tab");
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        frames(&mut rt);
        assert_eq!(rt.state.store.tabs.last(), Some(&preview));
        assert_eq!(shown(&rt), Some(preview.as_str()));
    }

    #[test]
    fn a_drag_on_a_tab_moves_neither_the_tab_nor_the_window() {
        let _serial = crate::test_support::serial();
        let mut rt = window(WINDOW, Prefs::default(), crate::scene_tabs);
        let tabs = rt.state.store.tabs.clone();
        let (x, y) = rt.find(&key(&tabs[0])).expect("the first tab");
        let onto = element(&rt, &key(&tabs[1])).rect;
        rt.pointer_down(x, y);
        for step in 1..=10 {
            rt.pointer_move(x + (onto[0] + onto[2] - 4.0 - x) * step as f32 / 10.0, y);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(onto[0] + onto[2] - 4.0, y);
        frames(&mut rt);
        assert_eq!(rt.state.store.tabs, tabs);
        assert_eq!(rt.take_titlebar_action(), None, "a tab keeps its presses");
        // A press on the header beside the tabs still moves the window.
        let strip = element(&rt, "tab-list").rect;
        let (x, y) = (strip[0] + strip[2] + 40.0, strip[1] + strip[3] / 2.0);
        assert!(x < element(&rt, "find").rect[0], "there is bare header after the last tab");
        rt.pointer_down(x, y);
        rt.pointer_move(x + 30.0, y + 10.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.take_titlebar_action(), Some(TitlebarAction::Drag));
        rt.pointer_up(x + 30.0, y + 10.0);
    }

    /// In a window too narrow for every tab at its least: each is down to its glyph and reference,
    /// the strip stops short of the filter field, and the tab of a request shown from elsewhere
    /// (⌃Tab, the queue, a notification) scrolls into view.
    fn overflows(rt: &mut Runtime<App>, scroll: &str, key: fn(&str) -> String) {
        let tabs = rt.state.store.tabs.clone();
        assert!(tabs.len() > 6, "the scene opens every request: {}", tabs.len());
        let view = element(rt, scroll).rect;
        let filter = element(rt, "find").rect;
        assert!(view[0] + view[2] <= filter[0], "the tabs stop short of the filter field");
        for id in &tabs {
            let width = element(rt, &key(id)).rect[2];
            assert!(width >= TAB_MIN - 0.5, "a tab keeps its glyph and its reference: {width}");
        }
        let inside = |rt: &Runtime<App>, id: &str| {
            let tab = element(rt, &key(id)).rect;
            tab[0] >= view[0] - 0.5 && tab[0] + tab[2] <= view[0] + view[2] + 0.5
        };
        let last = tabs.last().unwrap().clone();
        assert!(!inside(rt, &last), "the last tab starts out of sight");
        rt.update({
            let last = last.clone();
            move |s, _| s.store.select(Some(last.clone()))
        });
        frames(rt);
        assert!(inside(rt, &last), "the open tab scrolled into view");
    }

    #[test]
    fn more_tabs_than_fit_scroll_and_the_open_one_comes_into_view() {
        let _serial = crate::test_support::serial();
        let mut rt = window((900.0, 700.0), Prefs::default(), crate::scene_tabs_overflow);
        overflows(&mut rt, "tab-scroll", key);
    }

    #[test]
    fn tabs_that_fit_are_squeezed_before_anything_scrolls() {
        let _serial = crate::test_support::serial();
        let rt = window(WINDOW, Prefs::default(), three_tabs);
        assert!(rt.find("tab-scroll").is_none(), "three tabs have room: the row is as it always was");
        let strip = element(&rt, "tabs").rect;
        let filter = element(&rt, "find").rect;
        assert!(strip[0] + strip[2] <= filter[0] + 0.5);
    }
}
