pub mod actions;
pub mod ask;
pub mod components;
pub mod detail;
pub mod first_run;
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
pub mod overlay;
pub mod palette;
pub mod panes;
pub mod pipeline;
pub mod popup;
pub mod rest;
mod rex_themes;
pub mod settings;
pub mod sidebar;
pub mod snooze_date;
pub mod spelling;
pub mod stack;
mod tabs;
pub mod theme;
pub mod tips;
pub mod toasts;
pub mod whats_new;
pub mod windows;

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cx, El, Transition, Tx, col, row, text};
use rune_kit::Kit;

use crate::app::App;
use crate::data::prefs::{self, Appearance};
use crate::ui::components::{Chrome, ChromeButton};
use crate::ui::icons as I;
use crate::ui::motion::DISCLOSURE;
use crate::ui::theme::{CARD_RADIUS, GUTTER, HEADER_HEIGHT, Pal, SEMIBOLD, TRAFFIC_LIGHTS_WIDTH, serif, ui};

pub const COMPACT_BELOW: f32 = 900.0;
pub const COMPACT_SIDEBAR: f32 = 250.0;

pub struct Look {
    pub p: Pal,
    pub k: Rc<Kit>,
    tabs: Rc<Kit>,
    pub tips: rune::HelpLook,
    pub picked: Rc<Kit>,
    pub sheet: Rc<Kit>,
}

thread_local! {
    static LOOKS: RefCell<[Option<(String, Rc<Look>)>; 2]> = const { RefCell::new([None, None]) };
}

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
            let look = Rc::new(Look {
                p,
                tabs: Rc::new(tabs::kit(&p, &k)),
                tips: tips::look(&k),
                picked: Rc::new(palette::picked_kit(&k)),
                sheet: Rc::new(settings::sheet_kit(&p, &k)),
                k,
            });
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
    let compact = cx.window_size().0 < COMPACT_BELOW;
    s.compact.set(compact);
    s.window_width.set(cx.window_size().0);
    let fitted = (s.sidebar_capped(), s.ask_squeezed());
    let was = s.fitted.replace(fitted);
    if was.0 != fitted.0 {
        s.compact_sidebar_width.set(None);
    }
    if was.1 != fitted.1 {
        s.squeezed_ask_width.set(None);
    }
    cx.help_look(if s.tip_held.is_some() { look.tips.fade(0.0, 0.0, 1.0) } else { look.tips });
    let sidebar = motion::dock("sidebar-slot", s.sidebar_shown(), false, s.sidebar_visible.then(|| sidebar::sidebar(s, p, k, dark)));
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
        .children(s.sidebar_visible.then(|| panes::grip(s, p, panes::Pane::Sidebar)))
        .child(card);
    let ask = s.store.selected().filter(|_| s.ask_visible);
    if let Some(at) = crate::ui::ask::next_second(s) {
        cx.wake_at_wall_time(at);
    }
    if ask.is_some() {
        card_wrap = card_wrap.child(panes::grip(s, p, panes::Pane::Ask));
    }
    let ask_width = s.ask_shown();
    let ask_column =
        motion::dock("ask-column", ask_width + GUTTER, true, ask.map(|item| row().h_full().pr(GUTTER).pb(GUTTER).child(ask::panel(s, p, k, item, reduced))));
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
    for layer in hover::layers(s, p, k) {
        root = root.child(layer);
    }
    root = root.children(detail::review_panel(s, p, k).into_iter().flatten());
    root = root.children(manage::picker(s, p, k).into_iter().flatten());
    if s.inbox_open && s.sidebar_visible && crate::data::first_run::rows(&s.store).is_none() {
        root = root.children(inbox::panel(s, p, k));
    }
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
    if let Some(toasts) = toasts::layer(s, k, cx.window_size()) {
        root = root.child(toasts);
    }
    let (w, h) = cx.window_size();
    for layer in lightbox::layers(s, p, k, [w, h], reduced) {
        root = root.child(layer);
    }
    for layer in snooze_date::layers(s, p, k, cx) {
        root = root.child(layer);
    }
    if let Some(palette) = palette::panel(s, p, k) {
        root = root.child(palette);
    }
    for layer in popup::layers(s, p, k) {
        root = root.child(layer);
    }
    panes::watch(s, hover::watch(s, root))
}

fn header(s: &App, p: &Pal, tab_kit: &Kit, cx: &Cx<App>) -> El {
    let store = &s.store;
    let card_start = if s.sidebar_visible { s.sidebar_shown() } else { GUTTER };
    let buttons_end = TRAFFIC_LIGHTS_WIDTH + 2.0 * 28.0 + 2.0 * 2.0;
    let selected = store.selected();
    let open_title = format!("Open in {}", selected.map(|m| m.kind().name()).unwrap_or("Browser"));
    let held = |key: &str| s.tip_held == Some(key);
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
                .keys(actions::keys_for("sidebar"))
                .build(p)
                .help_open(held("toggle-sidebar"))
                .on_press(actions::toggle_sidebar),
        )
        .child(
            ChromeButton::new("refresh", "Refresh")
                .icon(&I::REFRESH, 14.0)
                .keys(actions::keys_for("refresh"))
                .spinning(store.is_loading)
                .enabled(store.can_refresh())
                .build(p)
                .help_open(held("refresh"))
                .on_press(actions::refresh),
        )
        .child(tabs::strip(s, p, tab_kit, cx).ml((card_start - buttons_end).max(10.0)).motion(DISCLOSURE).grow(1.0).shrink().min_w(0.0))
        .child(search_button(s, p))
        .child(
            ChromeButton::new("open", open_title)
                .icon(&I::OPEN_EXTERNAL, 15.0)
                .keys(actions::keys_for("open"))
                .enabled(selected.is_some())
                .build(p)
                .help_open(held("open"))
                .on_press(actions::open_in_browser),
        )
        .child(
            ChromeButton::new("ask-toggle", format!("Ask {}", selected.map_or(s.ask.agent, |item| s.ask.agent_for(&item.id)).name()))
                .icon(&I::SPARK, 14.0)
                .keys(actions::keys_for("ask"))
                .on(s.ask_visible)
                .selected(s.ask_visible)
                .enabled(selected.is_some())
                .build(p)
                .help_open(held("ask-toggle"))
                .on_press(actions::toggle_ask),
        )
        .child(ChromeButton::new("more", "More").icon(&I::ELLIPSIS, 15.0).build(p).help_open(held("more")).on_press(menus::more))
}

fn search_button(s: &App, p: &Pal) -> El {
    let button = ChromeButton::new("search", "Search")
        .says(format!("Find a {} or run a command", s.store.noun()))
        .icon(&I::SEARCH, 12.0)
        .keys(actions::keys_for("palette"));
    let button = if s.compact.get() { button } else { button.style(Chrome::Field).width(200.0) };
    button.build(p).mr(6.0).help_open(s.tip_held == Some("search")).on_press(crate::ui::palette::toggle)
}

fn card(s: &App, p: &Pal, k: &Kit, cx: &Cx<App>) -> El {
    s.card_width.set(cx.layout_with("card-wrap/card", |[_, _, w, _]| w).unwrap_or(f32::INFINITY));
    let inner = match s.store.selected() {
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
        .child(if s.now < s.panes_moving_until { inner } else { inner.instant_changes() }.transition(Transition::none()))
}

fn placeholder(s: &App, p: &Pal) -> El {
    let store = &s.store;
    if let Some(rows) = crate::data::first_run::rows(store) {
        return first_run::card(s, p, &rows);
    }
    let caught_up = store.mode == crate::data::store::QueueMode::ToReview
        && store.count(crate::data::store::QueueMode::ToReview) == 0
        && store.filter.is_empty()
        && store.author_filter.is_none()
        && store.error().is_none();
    let line = if store.viewed_loading() {
        "Gathering your reviews…".to_string()
    } else if caught_up {
        "You’re caught up. New review requests will show up here.".to_string()
    } else {
        format!("Pick a {} to review.", store.noun())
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
