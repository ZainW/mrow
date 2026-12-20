//! The header's tabs: the requests kept open, then the one being previewed.

use rune::{Color, Cx, El, PointerPress, ScrollFade, Transition, Tx, el, icon, row, text};
use rune_kit::Kit;
use rune_kit::headless::tab_strip::{aria_tab, aria_tab_list};
use rune_kit::shell::{TabBreak, TabDragPhase, TabItem, TabItemStatus, TabOrientation, TabOverflow, TabReorder, TabStrip};

use crate::app::App;
use crate::data::models::MergeRequest;
use crate::data::prefs;
use crate::ui::icons as I;
use crate::ui::theme::{LineHeight as _, MEDIUM, Pal, mono, ui};
use crate::ui::tips::{Tip, Tipped};
use crate::ui::{actions, menus};

/// Squeezed by a narrow window, a tab gives up its title down to this: the glyph and the reference.
const TAB_MIN: f32 = 88.0;
const TAB_GAP: f32 = 3.0;
/// How far the strip fades at an edge it has scrolled past.
const TAB_FADE: f32 = 24.0;
/// What the strip keeps clear before the Search field.
const STRIP_END: f32 = 12.0;
/// The widest tab: a title of 200 points between the glyph and the tab's end.
const TAB_MAX: f32 = 238.0;
/// How long a dropped tab takes to settle into its place: Rune's reflow spring.
const TAB_SETTLE: f64 = 0.35;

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
///
/// Experimental (Settings → Experimental → Reorder tabs by dragging): the same tabs on Rune's
/// tab strip, which moves them by a drag (`movable`).
pub fn strip(s: &App, p: &Pal, k: &Kit, cx: &Cx<App>) -> El {
    let store = &s.store;
    let selected = store.selected_id.as_deref();
    let kept = store.tab_items();
    let mut tabs: Vec<Tab> =
        kept.iter().map(|item| Tab { item, active: selected == Some(item.id.as_str()), preview: false, unread: store.unread(item) }).collect();
    if let Some(item) = store.selected().filter(|item| !store.tabs.contains(&item.id)) {
        tabs.push(Tab { item, active: true, preview: true, unread: false });
    }
    if prefs::read(|p| p.experimental_tab_reorder) { movable(s, p, k, &tabs, cx) } else { drawn(p, &tabs, selected, cx) }
}

/// The strip as Mrow draws it: a row of tabs that squeezes, then scrolls.
fn drawn(p: &Pal, tabs: &[Tab], selected: Option<&str>, cx: &Cx<App>) -> El {
    let count = tabs.len();
    // Squeezed, tabs give up their titles instead of running under the Search field. Once every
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

/// The kit as the reorderable strip reads it. Rune's strip draws a tab its own way (one face of
/// text that fades at its end, a wash on the open tab, a larger dot, a line between tabs), so here
/// its own ink is clear and its washes are Mrow's: the open tab is the raised card, a tab under
/// the pointer the well. `movable_tab` lays Mrow's label, dot and close button over each tab.
pub fn kit(p: &Pal, k: &Kit) -> Kit {
    let mut k = k.clone();
    k.c.pressed = p.elevated;
    k.c.hover = p.well;
    k.c.text_base = Color::TRANSPARENT;
    k.c.text_faint = Color::TRANSPARENT;
    k.c.bg_accent = Color::TRANSPARENT;
    k.c.layer_02 = Color::TRANSPARENT;
    k.c.layer_03 = Color::TRANSPARENT;
    k
}

/// The strip on Rune's `TabStrip`, for what it adds: a tab moves by a drag, or by ⌥← and ⌥→ on
/// the one in focus, and the order is kept. Rune still sizes the tabs (from the title in its own
/// face), so a tab's width is near what `drawn` gives it, not the same.
fn movable(s: &App, p: &Pal, k: &Kit, tabs: &[Tab], cx: &Cx<App>) -> El {
    let selected = s.store.selected_id.as_deref();
    let kept = tabs.iter().filter(|tab| !tab.preview).count();
    let mut strip = TabStrip::new("tab-strip", TabOrientation::Horizontal)
        .label("Open tabs")
        .active(selected)
        .viewport_width(cx.layout_size("tab-strip").map(|size| size[0]))
        .overflow(TabOverflow::ShrinkThenScroll { min_width: TAB_MIN, max_width: TAB_MAX, pinned_width: TAB_MIN, fade_width: TAB_FADE })
        .intrinsic_widths(true)
        .overflow_chevrons(false)
        .gap(TAB_GAP)
        .tab_radius(8.0)
        .fill(p.chrome)
        .on_select(select)
        .on_double_click(keep)
        .drag_state(&s.tab_drag, |s: &mut App| &mut s.tab_drag)
        .on_reorder(|s: &mut App, moved: TabReorder, _: &mut Tx| {
            s.tabs_settle_until = s.now + TAB_SETTLE;
            s.store.move_tab(&moved.id, moved.to);
        })
        .tabs(tabs.iter().map(|tab| movable_tab(p, tab)));
    if kept > 0 && kept < tabs.len() {
        // The preview isn't a kept tab: it stays last, and no drag or key moves a tab past it.
        strip = strip.breaks([TabBreak::new("preview", kept, el(), 0.0)]);
    }
    let mut strip = row().key("tabs").pr(STRIP_END).child(strip.build(k));
    if let Some(id) = selected {
        strip = strip.child(reveal("tab-strip-scroll", format!("t-{id}")));
    }
    // Tabs open, close and switch all day, so they land at once; only a tab being dragged, and
    // the ones stepping aside for it, move.
    let moving = s.tab_drag.phase() != TabDragPhase::Idle || s.now < s.tabs_settle_until;
    if moving { strip } else { strip.instant_changes() }
}

/// One tab of Rune's strip, drawn as `chip` draws it: Rune's own title, dot and close button
/// stand down (`kit`, and a tab that says it can't be closed), and Mrow's are laid over the tab.
fn movable_tab<'a>(p: &Pal, tab: &Tab) -> TabItem<'a, App> {
    let &Tab { item, active, preview, unread } = tab;
    let p = *p;
    let dot = unread && !active;
    let glyph = icon(&I::PULL, 12.0).color(if active { p.secondary } else { p.tertiary }).group_opacity(1.0, 0.0);
    // Past the glyph, up to the tab's padding, or the dot before it.
    let text = row().key("words").pin(Some(28.0), Some(0.0), Some(if dot { 21.0 } else { 10.0 }), Some(0.0)).center_y().a11y_hidden().child(label(
        &p,
        item,
        active,
        Title::Faded,
    ));
    let close = close_button(&p, &item.id, preview).absolute(6.0, 6.0);
    let (name, id, id2) = (name(item), item.id.clone(), item.id.clone());
    let hint = tip(item, preview);
    // Rune measures the tab by this title, so it's the label as drawn; what a tab is called is set below.
    TabItem::new(item.id.clone(), format!("{}{}  {}", item.kind().reference_mark(), item.iid, item.title))
        .avatar(glyph)
        .closable(false)
        .status(dot.then_some(TabItemStatus::Unread))
        .decorate(move |tab: El, _| {
            // Rune gives a tab cut short its title as a tip; the tab's is Mrow's own, over it.
            let mut tab = hint
                .said_on(tab.help("").label(name))
                // The arrows move among the tabs without opening each one they pass, and a press
                // leaves the keyboard where it was, as in `drawn`.
                .no_focus_follows()
                .keyboard_focus_only()
                .on_middle_press(move |s: &mut App, tx: &mut Tx| close_tab(s, &id, tx))
                .on_secondary_press(move |s: &mut App, at: PointerPress, tx: &mut Tx| menus::tab(s, &id2, preview, at, tx))
                .child(hint.cover())
                .child(text)
                .child(close);
            if dot {
                tab = tab.child(el().key("dot").size(5.0, 5.0).radius(2.5).fill(p.accent).pin(None, Some(11.5), Some(10.0), None).a11y_hidden());
            }
            if active {
                // The open tab is a card on the header; the preview's edge is dashed until it's kept.
                let mut edge = el()
                    .key("edge")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .radius(8.0)
                    .border(1.0, if preview { p.strong_line } else { p.line })
                    .a11y_hidden();
                if preview {
                    edge = edge.border_dash(3.0, 2.5);
                }
                tab = tab.child(edge);
            }
            tab
        })
}

/// How a tab's label ends when the tab is short of room.
#[derive(Clone, Copy, PartialEq)]
enum Title {
    /// No title: a strip that scrolls has every tab down to its glyph and reference.
    Dropped,
    /// Cut with "…", as the squeezing row cuts it.
    Cut,
    /// Faded at its end, on Rune's strip, which sizes a tab itself and fades its own titles.
    Faded,
}

/// A tab's label: its reference, then its title a step quieter. The reference is never cut:
/// a tab short of room gives up its title's end, and then the title.
fn label(p: &Pal, item: &MergeRequest, active: bool, title: Title) -> El {
    let reference = format!("{}{}", item.kind().reference_mark(), item.iid);
    let font = mono(12.0, MEDIUM).lines(LABEL_LINE / 12.0);
    let reference_width = rune::text::measure(&reference, &[], font, None).0.ceil();
    let reference = text(reference).font(font).color(if active { p.text } else { p.secondary }).single_line();
    let label = row().h(LABEL_LINE).gap(7.0).child(reference);
    if title == Title::Dropped {
        return label;
    }
    let words = text(item.title.clone()).font(ui(13.0, 400.0).lines(LABEL_LINE / 13.0)).color(if active { p.secondary } else { p.tertiary }).single_line();
    let words = if title == Title::Faded { words.truncate_fade() } else { words.truncate() };
    // The label never shrinks past its reference, so nothing after it runs under it.
    label.shrink().min_w(reference_width).child(words.shrink().min_w(0.0))
}

/// A label's line, which its two faces share so they stand on one baseline.
const LABEL_LINE: f32 = 17.0;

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
        .tip(if preview { "Close Preview" } else { "Close Tab" }, actions::keys_for("close-tab").filter(|_| !preview))
        .child(icon(&I::SMALL_X, 11.0).color(p.secondary))
        .on_press(move |s: &mut App, tx: &mut Tx| close_tab(s, &id, tx))
}

/// A tab's tip: where its request lives, and under a preview how to keep it. The arrows move
/// among the tabs, so it's laid over the tab for the pointer (`Tip::cover`), under the close
/// button, whose own tip is the one over that.
fn tip(item: &MergeRequest, preview: bool) -> Tip {
    let tip = Tip::new(item.full_reference());
    if preview { tip.row("Double-click to keep it open").command("keep") } else { tip }
}

/// What assistive technology calls a tab: where the request lives, then what it is.
fn name(item: &MergeRequest) -> String {
    format!("{}, {}", item.full_reference(), item.title)
}

fn select(s: &mut App, id: &str, tx: &mut Tx) {
    tx.instant();
    s.store.select(Some(id.to_string()));
}

fn close_tab(s: &mut App, id: &str, tx: &mut Tx) {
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
    let mut chip = tip(item, preview).said_on(row().key(format!("tab-{}", item.id)).label(name(item)));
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
        .child(tip(item, preview).cover())
        .child(glyph)
        .child(label(p, item, active, if squeezed { Title::Dropped } else { Title::Cut }).max_w(200.0).grow(1.0));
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
    chip.on_press(move |s: &mut App, tx: &mut Tx| select(s, &id, tx))
        .on_double_press(move |s: &mut App, tx: &mut Tx| keep(s, &id2, tx))
        .on_middle_press(move |s: &mut App, tx: &mut Tx| close_tab(s, &id3, tx))
        .on_secondary_press(move |s: &mut App, at: PointerPress, tx: &mut Tx| menus::tab(s, &id4, preview, at, tx))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{ElementInfo, Env, Key, KeyEvent, Mods, PointerButton, Runtime, TitlebarAction};

    use super::*;
    use crate::data::prefs::Prefs;
    use crate::ui::detail::Tab as Part;

    const WINDOW: (f32, f32) = (1240.0, 820.0);

    /// Which strip a test looks at: the one Mrow draws, or Rune's with the experiment on. Most of
    /// what a tab does is the same on both, and is tested on both.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Strip {
        Drawn,
        Movable,
    }

    const BOTH: [Strip; 2] = [Strip::Drawn, Strip::Movable];

    impl Strip {
        fn prefs(self) -> Prefs {
            Prefs { experimental_tab_reorder: self == Strip::Movable, ..Prefs::default() }
        }

        /// The key of the tab for the request `id`.
        fn key(self, id: &str) -> String {
            match self {
                Strip::Drawn => format!("tab-{id}"),
                Strip::Movable => format!("t-{id}"),
            }
        }

        fn list(self) -> &'static str {
            match self {
                Strip::Drawn => "tab-list",
                Strip::Movable => "tab-strip-list",
            }
        }

        fn scroll(self) -> &'static str {
            match self {
                Strip::Drawn => "tab-scroll",
                Strip::Movable => "tab-strip-scroll",
            }
        }
    }

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    /// The window as `main` builds it, on a made-up scene and settings that are never saved.
    fn window(size: (f32, f32), strip: Strip, scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(strip.prefs()));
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

    fn press(rt: &mut Runtime<App>, key: Key, mods: Mods) {
        rt.key(KeyEvent { key, mods });
        frames(rt);
    }

    fn plain() -> Mods {
        Mods::default()
    }

    fn alt() -> Mods {
        Mods { alt: true, ..Mods::default() }
    }

    /// Presses on the tab keyed `from` and lets go just inside the far edge of the tab `onto`.
    fn drag(rt: &mut Runtime<App>, from: &str, onto: &str) {
        let (x, y) = rt.find(from).expect("the tab to drag");
        let target = element(rt, onto).rect;
        let end = if target[0] > x { target[0] + target[2] - 4.0 } else { target[0] + 4.0 };
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        for step in 1..=10 {
            rt.pointer_move(x + (end - x) * step as f32 / 10.0, y);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(end, y);
        frames(rt);
    }

    fn shown(rt: &Runtime<App>) -> Option<&str> {
        rt.state.store.selected_id.as_deref()
    }

    #[test]
    fn the_strip_is_a_tab_list_that_says_which_tab_is_open() {
        let _serial = crate::test_support::serial();
        for strip in BOTH {
            let rt = window(WINDOW, strip, three_tabs);
            let tabs = rt.state.store.tabs.clone();
            assert_eq!(element(&rt, strip.list()).role, "tablist", "{strip:?}");
            // What assistive technology is told of each tab: whether it's the open one, and its
            // place among how many.
            let said = rt.a11y_json().to_string();
            for (index, id) in tabs.iter().enumerate() {
                let tab = element(&rt, &strip.key(id));
                assert_eq!(tab.role, "tab", "{strip:?}");
                assert!(tab.focusable, "{strip:?}: the keyboard reaches every tab");
                let item = rt.state.store.item(id).expect("the request");
                assert_eq!(tab.label.as_deref(), Some(name(item).as_str()), "{strip:?}: tab {index} is named by its request");
                let place = format!(r#""se":{},"n":[{},{}],"o":"tab""#, index == 0, index + 1, tabs.len());
                assert!(said.contains(&place), "{strip:?}: tab {index} says {place}");
            }
        }
    }

    #[test]
    fn the_arrow_keys_move_among_the_tabs_and_return_opens_the_one_in_focus() {
        let _serial = crate::test_support::serial();
        for strip in BOTH {
            let mut rt = window(WINDOW, strip, three_tabs);
            let tabs = rt.state.store.tabs.clone();
            focus(&mut rt, strip.key(&tabs[0]));
            press(&mut rt, Key::Right, plain());
            assert_eq!(focused(&rt), Some(strip.key(&tabs[1])), "{strip:?}");
            assert_eq!(shown(&rt), Some(tabs[0].as_str()), "{strip:?}: passing a tab doesn't open it, which would mark it read");
            press(&mut rt, Key::End, plain());
            assert_eq!(focused(&rt), Some(strip.key(&tabs[2])), "{strip:?}");
            press(&mut rt, Key::Home, plain());
            assert_eq!(focused(&rt), Some(strip.key(&tabs[0])), "{strip:?}");
            press(&mut rt, Key::Left, plain());
            assert_eq!(focused(&rt), Some(strip.key(&tabs[2])), "{strip:?}: the arrows go round");
            press(&mut rt, Key::Enter, plain());
            assert_eq!(shown(&rt), Some(tabs[2].as_str()), "{strip:?}");
            assert_eq!(rt.state.store.tabs, tabs, "{strip:?}: and no key moved a tab");
        }
    }

    #[test]
    fn a_press_on_a_tab_keeps_the_keyboard_off_it() {
        let _serial = crate::test_support::serial();
        for strip in BOTH {
            let mut rt = window(WINDOW, strip, three_tabs);
            let tabs = rt.state.store.tabs.clone();
            let (x, y) = rt.find(&strip.key(&tabs[1])).expect("the second tab");
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            frames(&mut rt);
            assert_eq!(shown(&rt), Some(tabs[1].as_str()), "{strip:?}");
            // As before the tabs took the keyboard at all: a press leaves it off them, so the
            // window's own keys (J and K through the queue) go on working.
            assert_eq!(focused(&rt), None, "{strip:?}: the pointer opens a tab without putting the keyboard on it");
        }
    }

    #[test]
    fn a_middle_click_closes_a_tab_without_showing_it() {
        let _serial = crate::test_support::serial();
        for strip in BOTH {
            let mut rt = window(WINDOW, strip, three_tabs);
            let tabs = rt.state.store.tabs.clone();
            let (x, y) = rt.find(&strip.key(&tabs[1])).expect("the second tab");
            rt.button_down(x, y, PointerButton::Middle);
            rt.button_up(x, y, PointerButton::Middle);
            frames(&mut rt);
            assert_eq!(rt.state.store.tabs, [tabs[0].clone(), tabs[2].clone()], "{strip:?}");
            assert_eq!(shown(&rt), Some(tabs[0].as_str()), "{strip:?}");
        }
    }

    #[test]
    fn the_close_button_takes_the_glyphs_place_and_closes_its_tab() {
        let _serial = crate::test_support::serial();
        for strip in BOTH {
            let mut rt = window(WINDOW, strip, three_tabs);
            let tabs = rt.state.store.tabs.clone();
            let tab = element(&rt, &strip.key(&tabs[1])).rect;
            let close = rt
                .elements()
                .into_iter()
                .find(|e| {
                    e.role == "button" && e.label.as_deref() == Some("Close Tab") && e.rect[0] >= tab[0] && e.rect[0] + e.rect[2] <= tab[0] + tab[2] + 0.5
                })
                .unwrap_or_else(|| panic!("{strip:?}: the tab's close button"))
                .rect;
            // Where the glyph is: 16 points square, 6 in from the tab's start, centred.
            assert_eq!([close[0] - tab[0], close[1] - tab[1], close[2], close[3]], [6.0, 6.0, 16.0, 16.0], "{strip:?}");
            let (x, y) = (close[0] + close[2] / 2.0, close[1] + close[3] / 2.0);
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            frames(&mut rt);
            assert_eq!(rt.state.store.tabs, [tabs[0].clone(), tabs[2].clone()], "{strip:?}");
        }
    }

    #[test]
    fn a_double_click_keeps_the_preview_in_a_tab() {
        let _serial = crate::test_support::serial();
        for strip in BOTH {
            let mut rt = window(WINDOW, strip, two_tabs_and_a_preview);
            let preview = shown(&rt).expect("a preview").to_string();
            assert!(!rt.state.store.tabs.contains(&preview));
            let (x, y) = rt.find(&strip.key(&preview)).expect("the preview's tab");
            for _ in 0..2 {
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            }
            frames(&mut rt);
            assert_eq!(rt.state.store.tabs.last(), Some(&preview), "{strip:?}");
            assert_eq!(shown(&rt), Some(preview.as_str()), "{strip:?}");
        }
    }

    #[test]
    fn more_tabs_than_fit_scroll_and_the_open_one_comes_into_view() {
        let _serial = crate::test_support::serial();
        for strip in BOTH {
            let mut rt = window((900.0, 700.0), strip, crate::scene_tabs_overflow);
            let tabs = rt.state.store.tabs.clone();
            assert!(tabs.len() > 6, "the scene opens every request: {}", tabs.len());
            let view = element(&rt, strip.scroll()).rect;
            let filter = element(&rt, "search").rect;
            assert!(view[0] + view[2] <= filter[0], "{strip:?}: the tabs stop short of the Search field");
            for id in &tabs {
                let width = element(&rt, &strip.key(id)).rect[2];
                assert!((width - TAB_MIN).abs() < 0.5, "{strip:?}: every tab is down to its glyph and its reference: {width}");
            }
            let inside = |rt: &Runtime<App>, id: &str| {
                let tab = element(rt, &strip.key(id)).rect;
                tab[0] >= view[0] - 0.5 && tab[0] + tab[2] <= view[0] + view[2] + 0.5
            };
            let last = tabs.last().unwrap().clone();
            assert!(!inside(&rt, &last), "{strip:?}: the last tab starts out of sight");
            // Shown from elsewhere (⌃Tab, the queue, a notification), not by a press on the strip.
            rt.update({
                let last = last.clone();
                move |s, _| s.store.select(Some(last.clone()))
            });
            frames(&mut rt);
            assert!(inside(&rt, &last), "{strip:?}: the open tab scrolled into view");
        }
    }

    #[test]
    fn tabs_that_fit_are_squeezed_before_anything_scrolls() {
        let _serial = crate::test_support::serial();
        let rt = window(WINDOW, Strip::Drawn, three_tabs);
        assert!(rt.find("tab-scroll").is_none(), "three tabs have room: the row is as it always was");
        let strip = element(&rt, "tabs").rect;
        let filter = element(&rt, "search").rect;
        assert!(strip[0] + strip[2] <= filter[0] + 0.5);
    }

    #[test]
    fn with_the_experiment_off_no_drag_or_key_moves_a_tab() {
        let _serial = crate::test_support::serial();
        let strip = Strip::Drawn;
        let mut rt = window(WINDOW, strip, crate::scene_tabs);
        assert!(rt.find("tab-strip").is_none(), "Rune's strip isn't built");
        let tabs = rt.state.store.tabs.clone();
        drag(&mut rt, &strip.key(&tabs[0]), &strip.key(&tabs[1]));
        assert_eq!(rt.state.store.tabs, tabs);
        assert_eq!(rt.state.tab_drag.phase(), TabDragPhase::Idle, "nothing heard of the drag");
        assert_eq!(rt.take_titlebar_action(), None, "nor did the window: a tab keeps its presses");
        focus(&mut rt, strip.key(&tabs[0]));
        press(&mut rt, Key::Right, alt());
        assert_eq!(rt.state.store.tabs, tabs);
        // A press on the header beside the tabs still moves the window.
        let list = element(&rt, strip.list()).rect;
        let (x, y) = (list[0] + list[2] + 40.0, list[1] + list[3] / 2.0);
        assert!(x < element(&rt, "search").rect[0], "there is bare header after the last tab");
        rt.pointer_down(x, y);
        rt.pointer_move(x + 30.0, y + 10.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.take_titlebar_action(), Some(TitlebarAction::Drag));
        rt.pointer_up(x + 30.0, y + 10.0);
    }

    #[test]
    fn with_the_experiment_on_a_drag_moves_a_tab() {
        let _serial = crate::test_support::serial();
        let strip = Strip::Movable;
        let mut rt = window(WINDOW, strip, three_tabs);
        assert!(rt.find("tab-list").is_none(), "the drawn row isn't built");
        let tabs = rt.state.store.tabs.clone();
        drag(&mut rt, &strip.key(&tabs[0]), &strip.key(&tabs[1]));
        assert_eq!(rt.state.store.tabs, [tabs[1].clone(), tabs[0].clone(), tabs[2].clone()]);
        assert_eq!(shown(&rt), Some(tabs[0].as_str()), "the tab that was open still is");
        assert_eq!(rt.state.tab_drag.phase(), TabDragPhase::Idle);
        assert_eq!(rt.take_titlebar_action(), None, "the window stayed where it was");
        // In its new place, and the others closed up around it.
        let order: Vec<f32> = rt.state.store.tabs.iter().map(|id| element(&rt, &strip.key(id)).rect[0]).collect();
        assert!(order[0] < order[1] && order[1] < order[2], "{order:?}");
    }

    #[test]
    fn with_the_experiment_on_option_and_an_arrow_move_the_focused_tab() {
        let _serial = crate::test_support::serial();
        let strip = Strip::Movable;
        let mut rt = window(WINDOW, strip, three_tabs);
        let tabs = rt.state.store.tabs.clone();
        focus(&mut rt, strip.key(&tabs[0]));
        press(&mut rt, Key::Right, alt());
        assert_eq!(rt.state.store.tabs, [tabs[1].clone(), tabs[0].clone(), tabs[2].clone()]);
        assert_eq!(focused(&rt), Some(strip.key(&tabs[0])), "focus goes with the tab");
        press(&mut rt, Key::Left, alt());
        assert_eq!(rt.state.store.tabs, tabs);
        press(&mut rt, Key::Left, alt());
        assert_eq!(rt.state.store.tabs, tabs, "the first tab has nowhere to go");
    }

    #[test]
    fn no_tab_moves_past_the_preview() {
        let _serial = crate::test_support::serial();
        let strip = Strip::Movable;
        let mut rt = window(WINDOW, strip, two_tabs_and_a_preview);
        let tabs = rt.state.store.tabs.clone();
        let preview = shown(&rt).expect("a preview").to_string();
        focus(&mut rt, strip.key(&tabs[1]));
        press(&mut rt, Key::Right, alt());
        assert_eq!(rt.state.store.tabs, tabs);
        focus(&mut rt, strip.key(&preview));
        press(&mut rt, Key::Left, alt());
        assert_eq!(rt.state.store.tabs, tabs, "and the preview isn't kept by moving it");
        drag(&mut rt, &strip.key(&preview), &strip.key(&tabs[0]));
        assert_eq!(rt.state.store.tabs, tabs, "nor by dragging it");
        assert_eq!(shown(&rt), Some(preview.as_str()));
        let last = element(&rt, &strip.key(&preview)).rect[0];
        assert!(tabs.iter().all(|id| element(&rt, &strip.key(id)).rect[0] < last), "it's still the last tab");
    }

    /// The strips are drawn alike where they can be: the glyph, the words and the dot of a tab
    /// stand where they do in the row Mrow draws, and a tab is the same height and as wide within
    /// a few points (Rune measures the title in its own face).
    #[test]
    fn rune_s_strip_draws_a_tab_as_the_drawn_row_does() {
        let _serial = crate::test_support::serial();
        let drawn = window(WINDOW, Strip::Drawn, crate::scene_tabs);
        let movable = window(WINDOW, Strip::Movable, crate::scene_tabs);
        let tabs = drawn.state.store.tabs.clone();
        for id in &tabs {
            let (a, b) = (element(&drawn, &Strip::Drawn.key(id)).rect, element(&movable, &Strip::Movable.key(id)).rect);
            assert_eq!(a[3], b[3], "as tall");
            assert!((a[2] - b[2]).abs() <= 12.0, "about as wide: {} and {}", a[2], b[2]);
        }
        assert_eq!(element(&drawn, &Strip::Drawn.key(&tabs[0])).rect[0], element(&movable, &Strip::Movable.key(&tabs[0])).rect[0], "from the same place");
        // The unread tab's dot: 5 points, 10 in from the tab's end, on both.
        let dot = |rt: &Runtime<App>, tab: [f32; 4]| {
            let dot = rt
                .elements()
                .into_iter()
                .find(|e| e.rect[2] == 5.0 && e.rect[3] == 5.0 && e.rect[0] > tab[0] && e.rect[0] < tab[0] + tab[2])
                .expect("the dot")
                .rect;
            (tab[0] + tab[2] - (dot[0] + dot[2]), dot[1] - tab[1])
        };
        let unread = &tabs[1];
        assert_eq!(dot(&drawn, element(&drawn, &Strip::Drawn.key(unread)).rect), (10.0, 11.5));
        assert_eq!(dot(&movable, element(&movable, &Strip::Movable.key(unread)).rect), (10.0, 11.5));
    }

    #[test]
    fn a_moved_tab_is_saved_in_its_new_place() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut app = App::default();
        three_tabs(&mut app);
        let tabs = app.store.tabs.clone();
        // A fixture's store saves nothing; this one does, into settings that never reach the disk.
        app.store.offline = false;
        app.store.move_tab(&tabs[0], 2);
        assert_eq!(app.store.tabs, [tabs[1].clone(), tabs[2].clone(), tabs[0].clone()]);
        assert_eq!(prefs::read(|p| p.tabs.clone()), app.store.tabs);

        // A tab whose request hasn't loaded isn't in the strip: it keeps its place in the order.
        app.store.tabs.insert(1, "not-loaded".into());
        app.store.move_tab(&tabs[0], 0);
        assert_eq!(app.store.tabs, [tabs[0].clone(), "not-loaded".into(), tabs[1].clone(), tabs[2].clone()]);
        assert_eq!(prefs::read(|p| p.tabs.clone()), app.store.tabs);

        // Past the end is the end; a tab that isn't there moves nothing.
        app.store.move_tab(&tabs[0], 99);
        assert_eq!(app.store.tabs, [tabs[1].clone(), "not-loaded".into(), tabs[2].clone(), tabs[0].clone()]);
        let before = app.store.tabs.clone();
        app.store.move_tab("nobody", 0);
        app.store.move_tab("not-loaded", 0);
        assert_eq!(app.store.tabs, before);
        app.store.offline = true;
    }

    #[test]
    fn the_experiment_is_off_in_settings_that_never_heard_of_it() {
        let p: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com","tabs":["a","b"]}"#).unwrap();
        assert!(!p.experimental_tab_reorder);
        assert_eq!(p.tabs, ["a", "b"]);
    }

    /// The other row of tabs, the ones over a review: its parts.
    #[test]
    fn the_arrow_keys_switch_the_parts_of_a_request() {
        let _serial = crate::test_support::serial();
        let mut rt = window(WINDOW, Strip::Drawn, crate::scene_to_review);
        let id = shown(&rt).expect("a request").to_string();
        let list = rt.elements().into_iter().find(|e| e.path.ends_with("bar/tabs")).expect("the bar's tabs");
        assert_eq!(list.role, "tablist");
        // What assistive technology is told: each tab's place, and which one is open.
        let said = rt.a11y_json().to_string();
        for (index, tab) in ["tab-0", "tab-1", "tab-2"].into_iter().enumerate() {
            assert_eq!(element(&rt, tab).role, "tab");
            let place = format!(r#""se":{},"n":[{},3],"o":"tab""#, index == 0, index + 1);
            assert!(said.contains(&place), "{tab} says {place}");
        }
        focus(&mut rt, "tab-0".into());
        press(&mut rt, Key::Right, plain());
        assert_eq!(rt.state.tab(&id), Part::Changes, "the arrow opens the tab it lands on");
        assert_eq!(focused(&rt).as_deref(), Some("tab-1"));
        press(&mut rt, Key::End, plain());
        assert_eq!(rt.state.tab(&id), Part::Conversation);
        press(&mut rt, Key::Right, plain());
        assert_eq!(rt.state.tab(&id), Part::Overview, "and goes round");
        press(&mut rt, Key::Left, plain());
        assert_eq!(rt.state.tab(&id), Part::Conversation);
        press(&mut rt, Key::Home, plain());
        assert_eq!(rt.state.tab(&id), Part::Overview);
        // A press still does, and the keys that switch tabs from anywhere.
        let (x, y) = rt.find("tab-1").expect("Changes");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(&mut rt);
        assert_eq!(rt.state.tab(&id), Part::Changes);
        rt.update(|s, tx| crate::ui::detail::go(s, tx, crate::ui::detail::Jump::Tab(Part::Conversation)));
        frames(&mut rt);
        assert_eq!(rt.state.tab(&id), Part::Conversation);
    }
}
