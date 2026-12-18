//! The window: a header across the top, the sidebar, and the merge request on a card of paper.

pub mod actions;
pub mod ask;
pub mod components;
pub mod detail;
pub mod diff;
pub mod hover;
pub mod icons;
pub mod images;
pub mod inbox;
pub mod insights;
pub mod lightbox;
pub mod listnav;
pub mod manage;
pub mod markdown;
pub mod menus;
pub mod mine;
mod motion;
mod overlay;
pub mod palette;
pub mod pipeline;
pub mod popup;
pub mod rest;
mod rex_themes;
pub mod settings;
pub mod shape;
pub mod sidebar;
pub mod snooze_date;
pub mod spelling;
mod tabs;
pub mod theme;
pub mod toasts;
pub mod whats_new;
pub mod windows;

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cursor, Cx, Drag, El, Phase, Transition, Tx, col, el, row, text};
use rune_kit::Kit;

use crate::app::App;
use crate::data::prefs::{self, Appearance};
use crate::ui::components::{Chrome, ChromeButton};
use crate::ui::icons as I;
use crate::ui::motion::DISCLOSURE;
use crate::ui::theme::{CARD_RADIUS, GUTTER, HEADER_HEIGHT, Pal, SEMIBOLD, TRAFFIC_LIGHTS_WIDTH, serif, ui};

/// The palette and rune-kit theme for one appearance, built once.
pub struct Look {
    pub p: Pal,
    pub k: Rc<Kit>,
    /// The kit as the header's reorderable tab strip reads it (`tabs::kit`).
    tabs: Rc<Kit>,
}

thread_local! {
    /// Per appearance, the theme id it was built for and the look.
    static LOOKS: RefCell<[Option<(String, Rc<Look>)>; 2]> = const { RefCell::new([None, None]) };
}

/// The look for an appearance in the theme picked for it, rebuilt only when that pick changes.
pub fn look(dark: bool) -> Rc<Look> {
    prefs::read(|p| {
        let id = if dark { &p.dark_theme } else { &p.light_theme };
        LOOKS.with(|l| {
            let mut l = l.borrow_mut();
            let slot = &mut l[dark as usize];
            if let Some((built, look)) = slot {
                if built == id {
                    return look.clone();
                }
            }
            let p = theme::pal_for(dark, id);
            let k = p.kit();
            let look = Rc::new(Look { p, tabs: Rc::new(tabs::kit(&p, &k)), k });
            *slot = Some((id.clone(), look.clone()));
            look
        })
    })
}

pub fn is_dark(cx: &Cx<App>) -> bool {
    match prefs::read(|p| p.appearance) {
        Appearance::System => cx.system_dark(),
        Appearance::Light => false,
        Appearance::Dark => true,
    }
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = is_dark(cx);
    let look = look(dark);
    let (p, k) = (&look.p, &*look.k);
    let reduced = cx.is_reduced_motion();
    let sidebar = motion::dock("sidebar-slot", s.sidebar_width, false, s.sidebar_visible.then(|| sidebar::sidebar(s, p, k, dark)));
    let card = card(s, p, k, cx);
    let mut card_wrap = row()
        .key("card-wrap")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .pl(if s.sidebar_visible { 0.0 } else { GUTTER })
        .pr(GUTTER)
        .pb(GUTTER)
        .motion(DISCLOSURE)
        .child(card);
    if s.sidebar_visible {
        card_wrap = card_wrap.child(resize_handle());
    }
    let ask = s.store.selected().filter(|_| s.ask_visible);
    if ask.is_some() {
        card_wrap = card_wrap.child(ask::resize_handle());
    }
    let ask_column =
        motion::dock("ask-column", s.ask_width + GUTTER, true, ask.map(|item| row().h_full().pr(GUTTER).pb(GUTTER).child(ask::panel(s, p, k, item, reduced))));
    let body = row().key("body").w_full().grow(1.0).min_h(0.0).child(sidebar).child(card_wrap).child(ask_column);
    let mut root = col().key("root").w_full().h_full().fill(p.chrome).child(header(s, p, &look.tabs, cx)).child(body).on_window_focus(
        |s: &mut App, focused, tx: &mut Tx| {
            // Rune has already answered an in-window menu with nothing; take it off the screen.
            if !focused {
                popup::dismiss(s, tx);
                hover::dismiss(s);
            }
            windows::main_focus(s, focused);
            whats_new::window_focus(s, focused, tx)
        },
    );
    // Over the page it describes, and under everything else that floats: the toasts, the panels,
    // the sheets. None of those is open with it (`hover::covered`).
    for layer in hover::layers(s, p, k) {
        root = root.child(layer);
    }
    if let Some(toasts) = toasts::layer(s, k, cx.window_size()) {
        root = root.child(toasts);
    }
    // After the card, whose bar holds the button it hangs from.
    root = root.children(detail::review_panel(s, p, k).into_iter().flatten());
    // After the card, whose overview holds the reviewers button it hangs from.
    root = root.children(manage::picker(s, p, k).into_iter().flatten());
    // After the sidebar, which holds the bell it hangs from.
    if s.inbox_open && s.sidebar_visible {
        root = root.children(inbox::panel(s, p, k));
    }
    // Under Settings, which can open over it and is where it's switched off.
    if let Some(sheet) = s.insights.as_ref().filter(|_| insights::is_open(s)) {
        for layer in insights::sheet(s, p, k, sheet) {
            root = root.child(layer);
        }
    }
    if s.settings_open {
        root = root.children(settings::sheet(s, p, k));
    }
    if let Some(tour) = &s.whats_new {
        root = root.children(whats_new::sheet(s, p, k, tour, cx.is_reduced_motion()));
    }
    // Over the sheets, under the palette and menus.
    let (w, h) = cx.window_size();
    for layer in lightbox::layers(s, p, k, [w, h], reduced) {
        root = root.child(layer);
    }
    // Over the sheets too: its command runs from the menu bar with one open.
    for layer in snooze_date::layers(s, p, k, cx) {
        root = root.child(layer);
    }
    // Over everything: it can open from anywhere, the settings sheet included.
    if let Some(palette) = palette::panel(s, p, k) {
        root = root.child(palette);
    }
    // Last: a menu can open from any of the layers above.
    for layer in popup::layers(s, p, k) {
        root = root.child(layer);
    }
    hover::watch(s, root)
}

fn header(s: &App, p: &Pal, tab_kit: &Kit, cx: &Cx<App>) -> El {
    let store = &s.store;
    let card_start = if s.sidebar_visible { s.sidebar_width } else { GUTTER };
    let buttons_end = TRAFFIC_LIGHTS_WIDTH + 2.0 * 28.0 + 2.0 * 2.0;
    let selected = store.selected();
    let open_title = format!("Open in {}", selected.map(|m| m.kind().name()).unwrap_or("Browser"));
    row()
        .key("header")
        .w_full()
        .h(HEADER_HEIGHT)
        .pl(TRAFFIC_LIGHTS_WIDTH)
        .pr(GUTTER)
        .gap(2.0)
        .center_y()
        .window_drag()
        .child(
            ChromeButton::new("toggle-sidebar", "Toggle Sidebar")
                .icon(&I::SIDEBAR, 15.0)
                .hint(actions::keys_label("sidebar"))
                .build(p)
                .on_press(actions::toggle_sidebar),
        )
        .child(
            ChromeButton::new("refresh", "Refresh")
                .icon(&I::REFRESH, 14.0)
                .hint(actions::keys_label("refresh"))
                .spinning(store.is_loading)
                .enabled(!store.is_loading)
                .build(p)
                .on_press(actions::refresh),
        )
        .child(tabs::strip(s, p, tab_kit, cx).ml((card_start - buttons_end).max(10.0)).motion(DISCLOSURE).grow(1.0).shrink().min_w(0.0))
        .child(
            ChromeButton::new("find", "Filter")
                .icon(&I::SEARCH, 12.0)
                .style(Chrome::Field)
                .hint(actions::keys_label("filter"))
                .width(200.0)
                .build(p)
                .mr(6.0)
                .on_press(actions::focus_filter),
        )
        .child(
            ChromeButton::new("open", open_title)
                .icon(&I::OPEN_EXTERNAL, 15.0)
                .hint(actions::keys_label("open"))
                .enabled(selected.is_some())
                .build(p)
                .on_press(actions::open_in_browser),
        )
        .child(
            ChromeButton::new("ask-toggle", format!("Ask {}", selected.map_or(s.ask.agent, |item| s.ask.agent_for(&item.id)).name()))
                .icon(&I::BUBBLE_TEXT, 14.0)
                .hint(actions::keys_label("ask"))
                .on(s.ask_visible)
                .enabled(selected.is_some())
                .build(p)
                .on_press(actions::toggle_ask),
        )
        .child(ChromeButton::new("more", "More").icon(&I::ELLIPSIS, 15.0).build(p).on_press(menus::more))
}

fn card(s: &App, p: &Pal, k: &Kit, cx: &Cx<App>) -> El {
    let inner = match s.store.selected() {
        // The card's width decides whether the bar's buttons are written out; it changes on a
        // resize, not a scroll.
        Some(item) => detail::detail(s, p, k, item, cx.layout_with("card-wrap/card", detail::room).unwrap_or_default()),
        None => placeholder(s, p),
    };
    col()
        .key("card")
        .motion(DISCLOSURE)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .radius(CARD_RADIUS)
        .fill(p.paper)
        .border(1.0, p.line)
        .clip_rounded(CARD_RADIUS)
        // Switching reviews and tabs happens all day: the page changes at once, with no
        // cross-fade or rows growing in. Only while a pane beside it opens or closes do its
        // contents follow the card's edge, so its right-hand buttons aren't cut off mid-slide.
        .child(if s.now < s.panes_moving_until { inner } else { inner.instant_changes() }.transition(Transition::none()))
}

fn placeholder(s: &App, p: &Pal) -> El {
    let store = &s.store;
    let caught_up = store.mode == crate::data::store::QueueMode::ToReview
        && store.count(crate::data::store::QueueMode::ToReview) == 0
        && store.filter.is_empty()
        && store.author_filter.is_none()
        && store.error().is_none();
    let line = if store.is_loading {
        "Gathering your reviews…".to_string()
    } else if caught_up {
        "You’re caught up. New review requests will show up here.".to_string()
    } else {
        format!("Pick a {} to review.", store.forge.noun())
    };
    let mut c = col()
        .key("placeholder")
        .w_full()
        .h_full()
        .center()
        .gap(10.0)
        .child(text("Mrow").font(serif(30.0, SEMIBOLD)).color(p.text))
        .child(text(line).font(ui(13.0, 400.0)).color(p.secondary));
    if let Some(error) = store.error() {
        c = c.child(text(error).font(ui(12.0, 400.0)).color(p.red).wrap().max_w(420.0).pt(6.0));
    }
    c
}

/// The sidebar's right edge, in the gutter beside the card.
fn resize_handle() -> El {
    el().key("sidebar-resize").w(8.0).h_full().absolute(-4.0, 0.0).transition(Transition::none()).cursor(Cursor::ResizeColumn).on_drag(
        |s: &mut App, d: &mut Drag, _: &mut Tx| match d.phase {
            Phase::Down => s.drag_from = s.sidebar_width,
            Phase::Move => s.sidebar_width = (s.drag_from + d.dx).clamp(240.0, 520.0),
            Phase::Up => {
                let w = s.sidebar_width as f64;
                prefs::update(|p| p.sidebar_width = w);
            }
        },
    )
}
