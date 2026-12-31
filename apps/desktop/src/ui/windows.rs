use std::collections::HashMap;

use rune::text::Span;
use rune::{Cx, El, SharedWindowSpec, Transition, Tx, WindowHandle, col, el, icon, rich, row, text};

use crate::app::App;
use crate::data::models::MergeRequest;
use crate::data::prefs;
use crate::ui::components::{ChromeButton, action_button, keys};
use crate::ui::detail::Tab;
use crate::ui::icons as I;
use crate::ui::theme::{CARD_RADIUS, GUTTER, HEADER_HEIGHT, MEDIUM, Pal, SEMIBOLD, TRAFFIC_LIGHTS_WIDTH, serif, ui};
use crate::ui::tips::Tipped;
use crate::ui::{actions, detail, hover, insights, lightbox, manage, palette, popup, snooze_date, toasts, whats_new};

pub const MAIN: &str = "main";

const PREFIX: &str = "review:";

const SIZE: (f32, f32) = (1040.0, 780.0);
const MIN_SIZE: (f32, f32) = (560.0, 420.0);

pub fn on() -> bool {
    prefs::read(|p| p.experimental_windows)
}

pub fn about() -> String {
    let mut about = keys(
        "Adds Open in New Window (⌥⌘O) to a request’s menu: one review in a window of its own, kept up to date with the main one. The queue, Ask and Settings stay in the main window.",
    );
    if cfg!(target_os = "linux") {
        about.push_str(" On Linux a review window’s pop-up menus don’t open yet.");
    }
    about
}

pub fn key_of(id: &str) -> String {
    format!("{PREFIX}{id}")
}

pub fn request_of(key: &str) -> Option<&str> {
    key.strip_prefix(PREFIX)
}

pub type Run = fn(&mut App, &mut Tx);

struct Stage {
    selected: Option<String>,
    popup: Option<popup::Open>,
    review_panel: Option<String>,
    reviewer_picker: Option<String>,
    reviewer_removing: Option<String>,
    people_filter: rune::TextEdit,
    people_pick: usize,
    lightbox: lightbox::Lightbox,
    palette: palette::Palette,
    find: Option<detail::find::Find>,
    detail_destination: Option<detail::destination::Pending>,
    hover: hover::Hover,
    snooze_date: snooze_date::State,
    toasts: toasts::Toasts,
    now: f64,
    copied: Option<(String, f64)>,
    panes_moving_until: f64,
    settings_open: bool,
    inbox_open: bool,
    whats_new: Option<whats_new::Tour>,
    insights: Option<insights::Sheet>,
    ask_visible: bool,
}

impl Stage {
    fn on(id: &str) -> Stage {
        Stage {
            selected: Some(id.to_string()),
            popup: None,
            review_panel: None,
            reviewer_picker: None,
            reviewer_removing: None,
            people_filter: rune::TextEdit::new(""),
            people_pick: 0,
            lightbox: Default::default(),
            palette: palette::Palette { query: rune::TextEdit::new(""), pick: 0, open: false },
            find: None,
            detail_destination: None,
            hover: Default::default(),
            snooze_date: Default::default(),
            toasts: Default::default(),
            now: 0.0,
            copied: None,
            panes_moving_until: 0.0,
            settings_open: false,
            inbox_open: false,
            whats_new: None,
            insights: None,
            ask_visible: false,
        }
    }

    fn swap(&mut self, s: &mut App) {
        std::mem::swap(&mut self.selected, &mut s.store.selected_id);
        std::mem::swap(&mut self.popup, &mut s.popup);
        std::mem::swap(&mut self.review_panel, &mut s.review_panel);
        std::mem::swap(&mut self.reviewer_picker, &mut s.reviewer_picker);
        std::mem::swap(&mut self.reviewer_removing, &mut s.reviewer_removing);
        std::mem::swap(&mut self.people_filter, &mut s.people_filter);
        std::mem::swap(&mut self.people_pick, &mut s.people_pick);
        std::mem::swap(&mut self.lightbox, &mut s.lightbox);
        std::mem::swap(&mut self.palette, &mut s.palette);
        std::mem::swap(&mut self.find, &mut s.find);
        std::mem::swap(&mut self.detail_destination, &mut s.detail_destination);
        std::mem::swap(&mut self.hover, &mut s.hover);
        std::mem::swap(&mut self.snooze_date, &mut s.snooze_date);
        std::mem::swap(&mut self.toasts, &mut s.toasts);
        std::mem::swap(&mut self.now, &mut s.now);
        std::mem::swap(&mut self.copied, &mut s.copied);
        std::mem::swap(&mut self.panes_moving_until, &mut s.panes_moving_until);
        std::mem::swap(&mut self.insights, &mut s.insights);
        std::mem::swap(&mut self.settings_open, &mut s.settings_open);
        std::mem::swap(&mut self.inbox_open, &mut s.inbox_open);
        std::mem::swap(&mut self.whats_new, &mut s.whats_new);
        std::mem::swap(&mut self.ask_visible, &mut s.ask_visible);
    }
}

struct Seat {
    request: String,
    stage: Stage,
    runs: Vec<(&'static str, Run)>,
    title: String,
    handle: Option<WindowHandle>,
}

struct Turn {
    key: String,
    seat: Seat,
    held: bool,
    closed: bool,
}

enum ForMain {
    Show(String),
    Run(Run),
}

#[derive(Default)]
pub struct Windows {
    seats: HashMap<String, Seat>,
    turn: Option<Turn>,
    front: Option<String>,
    for_main: Vec<ForMain>,
    raise_main: bool,
}

impl Windows {
    pub fn shows(&self, id: &str) -> bool {
        let key = key_of(id);
        self.seats.contains_key(&key) || self.turn.as_ref().is_some_and(|t| t.key == key && !t.closed)
    }

    pub fn both(&self, id: &str, main: Option<&str>) -> bool {
        let main = match &self.turn {
            Some(turn) => turn.seat.stage.selected.as_deref(),
            None => main,
        };
        main == Some(id) && self.shows(id)
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.seats.len() + self.turn.as_ref().is_some_and(|t| !t.closed) as usize
    }

    pub fn here(&self) -> Option<&str> {
        self.turn.as_ref().map(|t| t.seat.request.as_str())
    }

    fn title_here(&self) -> Option<&str> {
        self.turn.as_ref().map(|t| t.seat.title.as_str())
    }

    fn front(&self) -> Option<&str> {
        self.front.as_deref().filter(|key| self.seats.contains_key(*key) || self.turn.as_ref().is_some_and(|t| t.key == *key))
    }

    pub fn review_landed(&mut self, id: &str) {
        for seat in self.seats.values_mut().filter(|seat| seat.stage.review_panel.as_deref() == Some(id)) {
            seat.stage.review_panel = None;
        }
    }

    pub fn hears(&self) -> bool {
        match &self.turn {
            Some(turn) => self.front.as_deref() == Some(turn.key.as_str()),
            None => self.front().is_none(),
        }
    }
}

pub fn open(s: &mut App, tx: &mut Tx, id: &str) {
    if !on() {
        s.store.show("Turn on Review windows in Settings → Experimental.");
        return;
    }
    let Some(item) = s.store.item(id).cloned() else { return };
    let key = key_of(id);
    if s.windows.seats.get(&key).is_some_and(|seat| seat.handle.as_ref().is_some_and(WindowHandle::is_closed)) {
        forget(s, &key);
    }
    if s.windows.shows(id) {
        tx.focus_window(key);
        return;
    }
    let handle = tx.open_shared_window(spec(&item));
    seat(s, &item, Some(handle));
}

pub fn open_selected(s: &mut App, tx: &mut Tx) {
    if let Some(id) = s.store.selected_id.clone() {
        open(s, tx, &id);
    }
}

fn seat(s: &mut App, item: &MergeRequest, handle: Option<WindowHandle>) {
    s.store.show_in_window(&item.id);
    detail::diff_view::reopen_review(s, &item.id);
    if let Some(spy) = s.spies.get_mut(&item.id) {
        spy.tops[1] = None;
    }
    s.windows.seats.insert(key_of(&item.id), Seat { request: item.id.clone(), stage: Stage::on(&item.id), runs: Vec::new(), title: title(item), handle });
}

pub fn scene(s: &mut App, item: &MergeRequest) -> String {
    seat(s, item, None);
    rune::scene_window(spec(item));
    key_of(&item.id)
}

pub fn staged(s: &mut App, key: &str, f: impl FnOnce(&mut App)) {
    enter(s, Some(key));
    f(s);
    leave(s, Some(key));
}

fn let_go(s: &mut App, request: &str) {
    s.store.leave_window(request);
    if !on_screen(s).contains(&request) {
        s.store.stop_loading_commits(request);
    }
}

fn forget(s: &mut App, key: &str) {
    if let Some(seat) = s.windows.seats.remove(key) {
        let_go(s, &seat.request);
    }
    if s.windows.front.as_deref() == Some(key) {
        s.windows.front = None;
    }
}

fn title(item: &MergeRequest) -> String {
    format!("{} — {}", item.full_reference(), item.title)
}

fn spec(item: &MergeRequest) -> SharedWindowSpec<App> {
    SharedWindowSpec::new(key_of(&item.id), title(item), SIZE, view)
        .min_size(MIN_SIZE)
        .chrome(rune::Chrome { full_size_content: true, traffic_lights: Some((13.0, 13.0)), drag_regions: true })
        .poll(poll)
        .on_key(actions::on_key)
        .on_focus(on_focus)
        .on_visibility(on_visibility)
        .on_close(on_close)
}

fn on_focus(s: &mut App, focused: bool, tx: &mut Tx) {
    if focused {
        s.windows.front = tx.window_key().map(str::to_owned);
    } else {
        popup::dismiss(s, tx);
        hover::dismiss(s);
    }
}

fn on_visibility(s: &mut App, visible: bool, tx: &mut Tx) {
    if !visible {
        popup::dismiss(s, tx);
        if s.windows.front.as_deref() == tx.window_key() {
            s.windows.front = None;
        }
    }
}

pub fn main_focus(s: &mut App, focused: bool) {
    if focused {
        s.windows.front = None;
    }
}

fn on_close(s: &mut App, tx: &mut Tx) {
    let Some(key) = tx.window_key().map(str::to_owned) else { return };
    match &mut s.windows.turn {
        Some(turn) if turn.key == key => {
            turn.closed = true;
            let request = turn.seat.request.clone();
            let_go(s, &request);
            if s.windows.front.as_deref() == Some(key.as_str()) {
                s.windows.front = None;
            }
        }
        _ => forget(s, &key),
    }
}

pub fn enter(s: &mut App, key: Option<&str>) {
    if s.windows.seats.is_empty() || s.windows.turn.is_some() {
        return;
    }
    let Some((key, mut seat)) = key.and_then(|key| s.windows.seats.remove_entry(key)) else { return };
    let held = s.store.hold_of(&seat.request).is_some();
    seat.stage.swap(s);
    s.windows.turn = Some(Turn { key, seat, held, closed: false });
}

pub fn leave(s: &mut App, _: Option<&str>) {
    let Some(Turn { key, mut seat, held, closed }) = s.windows.turn.take() else { return };
    seat.stage.swap(s);
    if closed {
        return;
    }
    let stage = &mut seat.stage;
    let left = stage.selected.replace(seat.request.clone());
    let snoozed = !held && s.store.hold_of(&seat.request).is_some();
    if let Some(other) = left.filter(|other| *other != seat.request && !snoozed) {
        s.store.selected_id = Some(other);
        s.windows.raise_main = true;
    }
    if std::mem::take(&mut stage.settings_open) {
        s.settings_open = true;
        s.windows.raise_main = true;
    }
    if std::mem::take(&mut stage.inbox_open) {
        s.inbox_open = true;
        s.windows.raise_main = true;
    }
    if let Some(tour) = stage.whats_new.take() {
        s.whats_new = Some(tour);
        s.windows.raise_main = true;
    }
    if let Some(sheet) = stage.insights.take() {
        s.insights = Some(sheet);
        s.windows.raise_main = true;
    }
    if std::mem::take(&mut stage.ask_visible) {
        s.windows.for_main.push(ForMain::Show(seat.request.clone()));
        s.set_ask_visible(true);
        s.windows.raise_main = true;
    }
    s.windows.seats.insert(key, seat);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Here,
    Close,
    Main { show_request: bool },
}

fn place(s: &App, id: &str) -> Place {
    match id {
        "close-tab" => Place::Close,
        "find" if !detail::find::offered(s) => Place::Main { show_request: false },
        "settings" | "whats-new" | "filter" | "close-others" | "mode-0" | "mode-1" | "mode-2" | "mode-3" | "account-0" | "account-1" | "account-all"
        | "sidebar" | "inbox" | "insights" | "next" | "previous" | "next-tab" | "previous-tab" | "mine-all" | "mine-ready" | "mine-needs-you"
        | "mine-waiting" | "mine-draft" => Place::Main { show_request: false },
        "ask" | "new-chat" | "choose-model" => Place::Main { show_request: true },
        _ => Place::Here,
    }
}

pub fn on_screen(s: &App) -> Vec<&str> {
    let main = match &s.windows.turn {
        Some(turn) => turn.seat.stage.selected.as_deref(),
        None => s.store.selected_id.as_deref(),
    };
    let mut ids: Vec<&str> = main.into_iter().chain(s.store.windowed.iter().map(String::as_str)).collect();
    ids.dedup();
    ids
}

pub fn route(s: &mut App, tx: &mut Tx, id: &'static str, run: Run, menu_bar: bool) -> bool {
    if let Some(request) = s.windows.here().map(str::to_owned) {
        return match place(s, id) {
            Place::Here => false,
            Place::Close => {
                tx.close_window();
                true
            }
            Place::Main { show_request } => {
                if show_request {
                    s.windows.for_main.push(ForMain::Show(request));
                }
                s.windows.for_main.push(ForMain::Run(run));
                s.windows.raise_main = true;
                true
            }
        };
    }
    if menu_bar
        && let Some(key) = s.windows.front().map(str::to_owned)
        && let Some(seat) = s.windows.seats.get_mut(&key)
    {
        seat.runs.push((id, run));
        return true;
    }
    false
}

pub fn command_title(s: &App, id: &str) -> Option<&'static str> {
    (id == "close-tab" && s.windows.here().is_some()).then_some("Close Window")
}

pub fn not_now(s: &App) -> Option<String> {
    if !on() {
        Some("Turn on Review windows in Settings → Experimental.".into())
    } else if s.windows.here().is_some() {
        Some("It’s in its own window already.".into())
    } else {
        None
    }
}

/// One of Mrow's menus was answered. Where Rune has no native menus (Linux) the main window
/// draws them, and Rune hands a review window's to nobody: it answers with nothing at once.
/// Say so, rather than leave the button looking dead.
pub fn menu_answered(s: &mut App, picked: bool) {
    let undrawn = cfg!(target_os = "linux") && !picked && s.popup.is_none() && s.windows.here().is_some();
    if undrawn {
        s.store.show(&keys("Menus don’t open in a review window yet. The palette (⇧⌘P) has their commands."));
    }
}

fn show_in_main(s: &mut App, _: &mut Tx) {
    let Some(request) = s.windows.here().map(str::to_owned) else { return };
    s.windows.for_main.push(ForMain::Show(request));
    s.windows.raise_main = true;
}

pub fn poll_main(s: &mut App, tx: &mut Tx) -> bool {
    let asked = std::mem::take(&mut s.windows.for_main);
    let raise = std::mem::take(&mut s.windows.raise_main);
    if asked.is_empty() && !raise {
        return false;
    }
    tx.instant();
    for ask in asked {
        match ask {
            ForMain::Show(id) => {
                s.store.open_request(&id);
                tx.scroll_into_view(format!("rows/{id}"));
            }
            ForMain::Run(run) => run(s, tx),
        }
    }
    if raise && !crate::platform::open_window() {
        tx.focus_window(MAIN);
    }
    true
}

fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let Some(turn) = &mut s.windows.turn else { return false };
    let runs = std::mem::take(&mut turn.seat.runs);
    let mut changed = !runs.is_empty();
    s.now = clock;
    if matches!(&s.copied, Some((_, until)) if *until <= clock) {
        s.copied = None;
        changed = true;
    }
    for (id, run) in runs {
        if !route(s, tx, id, run, false) {
            run(s, tx);
        }
    }
    changed |= lightbox::poll(s, clock, tx);
    changed |= crate::fold_viewed(s);
    changed |= crate::load_commits(s);
    changed |= detail::find::poll(s, tx);
    changed |= detail::destination::settle(s, tx);
    changed |= hover::poll(s, clock, tx, false);
    changed |= toasts::poll(s, clock, tx, false);
    changed |= lightbox::follow(s, false);
    changed |= snooze_date::follow(s, tx);
    changed |= super::overlay::follow(s);
    changed |= crate::data::drafts::poll(s, clock, tx);
    let Some(item) = s.store.selected().cloned() else { return changed };
    if prefs::read(|p| p.commits_mode) && s.tab(&item.id) == Tab::Changes && detail::diff_view::strict(s, &item.id) {
        changed |= detail::diff_view::sync(s, tx, &item.id);
    }
    if s.tab(&item.id) == Tab::Overview && item.pipeline.is_some() && !s.store.jobs.contains_key(&item.id) {
        changed |= s.store.tick_jobs(clock, Some(&item.id)).0;
    }
    let now = title(&item);
    if let Some(turn) = &mut s.windows.turn
        && turn.seat.title != now
    {
        tx.set_title(now.clone());
        turn.seat.title = now;
    }
    changed
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = super::is_dark(cx);
    let look = super::look(dark);
    let (p, k) = (&look.p, &*look.k);
    let reduced = cx.is_reduced_motion();
    cx.help_look(look.tips);
    let request = cx.window_key().and_then(request_of);
    let item = s.store.selected().filter(|m| Some(m.id.as_str()) == request);
    let card = match item {
        Some(_) => super::card(s, p, k, cx),
        None => col()
            .key("card")
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .radius(CARD_RADIUS)
            .fill(p.paper)
            .border(1.0, p.line)
            .clip_rounded(CARD_RADIUS)
            .child(gone(s, p).transition(Transition::none())),
    };
    let body = row().key("card-wrap").w_full().grow(1.0).min_h(0.0).px(GUTTER).pb(GUTTER).child(card);
    let mut root = col().key("root").w_full().h_full().fill(p.chrome).child(header(s, p, item)).child(body);
    for layer in hover::layers(s, p, k) {
        root = root.child(layer);
    }
    if item.is_some() {
        root = root.children(detail::review_panel(s, p, k).into_iter().flatten());
        root = root.children(manage::picker(s, p, k).into_iter().flatten());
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
    hover::watch(s, root)
}

fn header(s: &App, p: &Pal, item: Option<&MergeRequest>) -> El {
    let mut r = row().key("header").w_full().h(HEADER_HEIGHT).pl(TRAFFIC_LIGHTS_WIDTH + 6.0).pr(GUTTER).gap(2.0).center_y().window_drag();
    if let Some(item) = item {
        let reference = item.full_reference();
        let label = format!("{reference}  {}", item.title);
        let spans =
            vec![Span::new(0, reference.len()).mono().size(12.0).weight(MEDIUM).color(p.text), Span::new(reference.len(), label.len()).color(p.secondary)];
        r = r
            .child(el().size(16.0, 16.0).center().mr(6.0).child(icon(&I::PULL, 12.0).color(p.secondary)))
            .child(rich(label, spans).key("window-title").label(title(item)).font(ui(13.0, 400.0)).single_line().truncate().shrink().min_w(0.0));
    } else if let Some(was) = s.windows.title_here() {
        r = r.child(text(was.to_string()).key("window-title").font(ui(13.0, 400.0)).color(p.tertiary).single_line().truncate().shrink().min_w(0.0));
    }
    r.child(el().grow(1.0).min_w(12.0))
        .child(
            ChromeButton::new("refresh", "Refresh")
                .icon(&I::REFRESH, 14.0)
                .keys(actions::keys_for("refresh"))
                .spinning(s.store.is_loading)
                .enabled(s.store.can_refresh())
                .build(p)
                .on_press(actions::refresh),
        )
        .child(ChromeButton::new("show-in-main", "Show in Main Window").icon(&I::SIDEBAR, 15.0).enabled(item.is_some()).build(p).on_press(show_in_main))
}

fn gone(s: &App, p: &Pal) -> El {
    let noun = s.store.noun();
    col()
        .key("gone")
        .w_full()
        .h_full()
        .center()
        .gap(10.0)
        .child(text(format!("This {noun} has left your lists")).font(serif(22.0, SEMIBOLD)).color(p.text))
        .child(text("It was merged or closed, or it’s no longer waiting on you.").font(ui(13.0, 400.0)).color(p.secondary).wrap().max_w(420.0))
        .child(
            row().pt(6.0).child(
                action_button(p, "close-window", None, "Close Window", false, true)
                    .tip_if_keys("Close Window", "close-tab")
                    .on_press(|_: &mut App, tx: &mut Tx| tx.close_window()),
            ),
        )
}

/// Linux only, as the pop-up menu tests are: the keys below are the ones `on_key` answers to
/// where there's no menu bar, and a row's menu is drawn in the window.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use super::*;
    use crate::data::diff::DiffMode;
    use crate::data::forge::{CommitsRead, QueueResult};
    use crate::data::models::FilesRead;
    use crate::data::prefs::Prefs;
    use crate::data::snooze::Hold;
    use crate::data::store::{Loadable, Msg, QueueMode, Store};

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
            let keys: Vec<String> = rt.shared_window_keys().into_iter().map(str::to_owned).collect();
            for key in keys {
                rt.with_window(&key, |w| w.frame(1.0 / 60.0));
            }
        }
    }

    fn app(on: bool) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs { experimental_windows: on, ..Prefs::default() }));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_to_review(s));
        frames(&mut rt);
        rt
    }

    fn requests(rt: &Runtime<App>) -> (String, String, String) {
        let items = rt.state.store.visible_items();
        (items[0].id.clone(), items[1].id.clone(), items[2].id.clone())
    }

    fn read(s: &mut App, id: &str) {
        let refs = crate::data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "a".repeat(40) };
        s.store.diffs.entry(id.to_string()).or_insert_with(|| Loadable::Loaded(Default::default()));
        s.store.diff_refs.insert(id.to_string(), refs);
    }

    fn open_window(rt: &mut Runtime<App>, id: &str) -> String {
        let id = id.to_string();
        rt.update(|s, tx| open(s, tx, &id));
        frames(rt);
        key_of(&id)
    }

    fn keys_of(rt: &Runtime<App>) -> Vec<String> {
        rt.shared_window_keys().into_iter().map(str::to_owned).collect()
    }

    fn chord(rt: &mut Runtime<App>, window: &str, key: &str, alt: bool) {
        let ev = KeyEvent { key: Key::Text(key.into()), mods: Mods { ctrl: true, alt, ..Default::default() } };
        rt.with_window(window, |w| w.key(ev)).expect("the window is open");
        frames(rt);
    }

    fn drawn(rt: &mut Runtime<App>, window: &str, key: &str) -> bool {
        rt.with_window(window, |w| w.find(key).is_some()).expect("the window is open")
    }

    fn land(rt: &mut Runtime<App>) {
        for _ in 0..400 {
            frames(rt);
            if rt.state.store.busy.is_none() {
                return frames(rt);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the action never landed");
    }

    fn main_says(rt: &Runtime<App>, words: &str) -> bool {
        rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains(words)))
    }

    fn says(rt: &mut Runtime<App>, window: &str, words: &str) -> bool {
        rt.with_window(window, |w| w.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains(words)))).expect("the window is open")
    }

    #[test]
    fn a_tip_opens_in_the_window_whose_button_the_pointer_rests_on() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (_, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        let wait = |rt: &mut Runtime<App>, key: &str| {
            for _ in 0..42 {
                rt.frame(1.0 / 60.0);
                rt.with_window(key, |w| w.frame(1.0 / 60.0));
            }
        };
        let tip = |rt: &mut Runtime<App>, key: &str| rt.with_window(key, |w| w.help_tooltip().map(|(words, _)| words.to_string())).flatten();
        let refresh = crate::ui::actions::keys_for("refresh").expect("keys").menu_keycaps().join(" ");

        let at = rt.with_window(&key, |w| w.find("refresh")).flatten().expect("the window's Refresh");
        rt.with_window(&key, |w| w.pointer_move(at.0, at.1));
        wait(&mut rt, &key);
        assert_eq!(tip(&mut rt, &key), Some(format!("Refresh {refresh}")));
        assert_eq!(rt.help_tooltip(), None, "and none in the main window");
        let look = |dark: bool| crate::ui::look(dark).tips;
        assert!(rt.with_window(&key, |w| w.core().help_look() == look(true)).unwrap_or(false), "the window draws tips in Mrow's look");

        rt.with_window(&key, |w| w.pointer_leave());
        let at = rt.find("toggle-sidebar").expect("the main window's button");
        rt.pointer_move(at.0, at.1);
        wait(&mut rt, &key);
        assert!(rt.help_tooltip().is_some_and(|(words, _)| words.starts_with("Toggle Sidebar")));
        assert_eq!(tip(&mut rt, &key), None);
    }

    #[test]
    fn a_request_opens_in_one_window_of_its_own() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        assert_eq!(keys_of(&rt), vec![key.clone()]);
        assert_eq!(rt.state.windows.count(), 1);
        assert!(rt.state.windows.shows(&second) && !rt.state.windows.shows(&first));
        assert_eq!(rt.state.store.windowed, vec![second.clone()]);
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(first.as_str()), "the main window stays where it was");
        let title = rt.state.store.item(&second).unwrap().title.clone();
        assert!(says(&mut rt, &key, &title));
        assert!(drawn(&mut rt, &key, "review") && !drawn(&mut rt, &key, "sidebar-slot"), "the review, without the sidebar");
        assert_eq!(rt.with_window(&key, |w| w.window_title().map(str::to_owned)).flatten(), Some(super::title(rt.state.store.item(&second).unwrap())));

        rt.window_focus(true);
        open_window(&mut rt, &second);
        assert_eq!(keys_of(&rt), vec![key.clone()]);
        assert_eq!(rt.state.windows.count(), 1);
        assert_eq!(rt.focused_window_key(), Some(key.as_str()));
    }

    #[test]
    fn off_it_opens_nothing() {
        let _serial = crate::test_support::serial();
        let mut rt = app(false);
        let (_, second, _) = requests(&rt);
        open_window(&mut rt, &second);
        assert!(keys_of(&rt).is_empty());
        assert_eq!(rt.state.windows.count(), 0);
        assert!(rt.state.store.windowed.is_empty());
        assert!(not_now(&rt.state).is_some(), "and the palette leaves the command out");
    }

    #[test]
    fn the_rows_menu_offers_it_only_while_the_experiment_is_on() {
        let _serial = crate::test_support::serial();
        let item = |rt: &mut Runtime<App>, second: &str| {
            let (x, y) = rt.find(&format!("rows/{second}")).expect("the row");
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            frames(rt);
            rt.find("popup-menu-item-open-window")
        };
        let mut rt = app(false);
        let (_, second, _) = requests(&rt);
        assert!(item(&mut rt, &second).is_none());

        let mut rt = app(true);
        let at = item(&mut rt, &second).expect("Open in New Window");
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        frames(&mut rt);
        assert_eq!(keys_of(&rt), vec![key_of(&second)]);
    }

    #[test]
    fn a_windows_keys_act_on_its_own_request() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        chord(&mut rt, &key, "2", true);
        assert_eq!(rt.state.tab(&second), Tab::Changes);
        assert_eq!(rt.state.tab(&first), Tab::Overview, "the main window's review stays on its tab");
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(first.as_str()));
        rt.key(KeyEvent { key: Key::Text("3".into()), mods: Mods { ctrl: true, alt: true, ..Default::default() } });
        frames(&mut rt);
        assert_eq!(rt.state.tab(&first), Tab::Conversation);
        assert_eq!(rt.state.tab(&second), Tab::Changes);
    }

    #[test]
    fn closing_a_window_lets_its_request_go() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        chord(&mut rt, &key, "w", false);
        assert!(keys_of(&rt).is_empty());
        assert_eq!(rt.state.windows.count(), 0);
        assert!(rt.state.store.windowed.is_empty());
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(first.as_str()), "the main window's review is still open");

        let key = open_window(&mut rt, &second);
        assert!(rt.request_close_window(&key));
        frames(&mut rt);
        assert_eq!(rt.state.windows.count(), 0);
        assert!(rt.state.store.windowed.is_empty());
        open_window(&mut rt, &second);
        assert_eq!(keys_of(&rt), vec![key]);
    }

    #[test]
    fn the_queues_commands_go_to_the_main_window() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        rt.with_window(&key, |w| w.window_focus(true));
        frames(&mut rt);
        assert_eq!(rt.focused_window_key(), Some(key.as_str()));
        chord(&mut rt, &key, "2", false);
        assert_eq!(rt.state.store.mode, QueueMode::Reviewed);
        assert_eq!(rt.focused_window_key(), Some(MAIN), "which comes forward");
        chord(&mut rt, &key, ",", false);
        assert!(rt.state.settings_open);
        assert!(rt.find("settings-tab-experimental").is_some(), "drawn in the main window");
        assert!(rt.state.windows.shows(&second), "and the review window stays");
        let _ = first;
    }

    #[test]
    fn going_to_another_request_from_a_window_shows_it_in_the_main_one() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, third) = requests(&rt);
        let key = open_window(&mut rt, &second);
        let other = third.clone();
        rt.with_window(&key, |w| w.update(|s, _| s.store.select(Some(other.clone()))));
        frames(&mut rt);
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(third.as_str()));
        assert_eq!(rt.focused_window_key(), Some(MAIN));
        let title = rt.state.store.item(&second).unwrap().title.clone();
        assert!(says(&mut rt, &key, &title), "the window keeps its own");

        rt.update(|s, _| s.store.select(Some(first.clone())));
        let held = second.clone();
        rt.with_window(&key, |w| w.update(|s, _| s.store.snooze(&held, Hold::Change)));
        frames(&mut rt);
        assert!(rt.state.store.hold_of(&second).is_some());
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(first.as_str()));
    }

    #[test]
    fn a_closed_tab_or_a_request_gone_from_the_lists_leaves_the_window_standing() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (_, second, _) = requests(&rt);
        let tab = second.clone();
        rt.update(|s, _| s.store.open_tab(&tab, true));
        let key = open_window(&mut rt, &second);
        rt.update(|s, _| s.store.close_tab(&tab));
        frames(&mut rt);
        assert_eq!(keys_of(&rt), vec![key.clone()]);
        assert!(drawn(&mut rt, &key, "review"));

        let gone = second.clone();
        rt.update(|s, _| s.store.accounts.values_mut().for_each(|a| a.open.retain(|m| m.id != gone)));
        frames(&mut rt);
        assert!(!drawn(&mut rt, &key, "review") && drawn(&mut rt, &key, "gone"));
        assert!(says(&mut rt, &key, "has left your lists"));
        let at = rt.with_window(&key, |w| w.find("close-window")).flatten().expect("Close Window");
        rt.with_window(&key, |w| {
            w.pointer_down(at.0, at.1);
            w.pointer_up(at.0, at.1);
        });
        frames(&mut rt);
        assert!(keys_of(&rt).is_empty());
        assert_eq!(rt.state.windows.count(), 0);
    }

    #[test]
    fn a_toast_shows_in_the_window_in_front() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (_, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        rt.with_window(&key, |w| w.window_focus(true));
        frames(&mut rt);
        let ev = KeyEvent { key: Key::Text("C".into()), mods: Mods { ctrl: true, shift: true, ..Default::default() } };
        rt.with_window(&key, |w| w.key(ev));
        frames(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some("Copied link"));
        assert!(says(&mut rt, &key, "Copied link"), "on the window's own stack");
        assert!(rt.state.toasts.is_empty() && !main_says(&rt, "Copied link"), "and not the main window's");
        rt.window_focus(true);
        rt.update(|s, _| s.store.show("Marked as read"));
        frames(&mut rt);
        assert!(main_says(&rt, "Marked as read") && !says(&mut rt, &key, "Marked as read"));
        assert!(says(&mut rt, &key, "Copied link") && !main_says(&rt, "Copied link"));
        rt.with_window(&key, |w| w.window_focus(true));
        frames(&mut rt);
        assert!(!rt.state.windows.hears(), "the review window is in front");
        rt.with_window(&key, |w| w.update(|s, tx| on_visibility(s, false, tx)));
        assert!(rt.state.windows.hears());
    }

    #[test]
    fn a_menu_bar_pick_is_the_front_windows() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        rt.with_window(&key, |w| w.window_focus(true));
        frames(&mut rt);
        let run = |s: &App, id: &str| actions::listed(s).into_iter().find(|c| c.id == id).map(|c| c.run).expect("the command");
        let changes = run(&rt.state, "go-changes");
        rt.update(|s, tx| assert!(route(s, tx, "go-changes", changes, true)));
        frames(&mut rt);
        assert_eq!(rt.state.tab(&second), Tab::Changes);
        assert_eq!(rt.state.tab(&first), Tab::Overview);
        rt.window_focus(true);
        frames(&mut rt);
        rt.update(|s, tx| assert!(!route(s, tx, "go-changes", changes, true)));
        rt.with_window(&key, |w| w.window_focus(true));
        frames(&mut rt);
        rt.update(|s, tx| assert!(!route(s, tx, "go-changes", changes, false)));
    }

    #[test]
    fn what_one_window_does_shows_in_the_other() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (_, second, _) = requests(&rt);
        let id = second.clone();
        rt.update(|s, _| {
            s.store.select(Some(id.clone()));
            s.store.discussions.insert(id.clone(), Loadable::Loaded(Default::default()));
            read(s, &id);
        });
        let key = open_window(&mut rt, &second);
        assert!(rt.find("approve").is_some() && drawn(&mut rt, &key, "approve"));
        rt.update(|s, _| s.store.answer = Some(Ok(())));
        let ev = KeyEvent { key: Key::Text("A".into()), mods: Mods { ctrl: true, shift: true, ..Default::default() } };
        rt.with_window(&key, |w| w.key(ev));
        land(&mut rt);
        assert!(rt.find("revoke").is_some(), "the main window's bar offers to revoke it");
        assert!(drawn(&mut rt, &key, "revoke"));

        let said = "Checked against the replica, looks right.";
        let comment = crate::app::DraftKey::Comment(second.clone());
        rt.update(|s, _| {
            s.store.answer = Some(Ok(()));
            s.draft_mut(&comment).text = said.into();
            s.post(comment.clone());
        });
        land(&mut rt);
        chord(&mut rt, &key, "3", true);
        assert_eq!(rt.state.tab(&second), Tab::Conversation, "one tab for the request, in both");
        assert!(says(&mut rt, &key, said));
        assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains(said))));
    }

    #[test]
    fn a_menu_a_review_window_cant_draw_says_where_to_go() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (_, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        rt.with_window(&key, |w| w.window_focus(true));
        let at = rt.with_window(&key, |w| w.find(manage::MORE_BUTTON)).flatten().expect("the bar's More button");
        rt.with_window(&key, |w| {
            w.pointer_down(at.0, at.1);
            w.pointer_up(at.0, at.1);
        });
        frames(&mut rt);
        rt.with_window(&key, |w| w.cancel_popups());
        frames(&mut rt);
        assert!(rt.state.popup.is_none() && !drawn(&mut rt, &key, "popup-menu-menu"));
        assert!(rt.state.store.toast.as_deref().is_some_and(|t| t.contains("palette")), "{:?}", rt.state.store.toast);
        rt.window_focus(true);
        rt.update(|s, _| s.store.toast = None);
        let at = rt.find("more").expect("the header's More button");
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        frames(&mut rt);
        assert!(rt.state.popup.is_some());
        rt.key(KeyEvent::from(Key::Escape));
        frames(&mut rt);
        assert!(rt.state.popup.is_none() && rt.state.store.toast.is_none());
    }

    #[test]
    fn my_own_keys_work_in_a_review_window_and_open_one() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        rt.update(|_, _| prefs::update(|p| p.experimental_shortcuts = true));
        let (first, second, _) = requests(&rt);
        let listed = actions::bindings(&rt.state).into_iter().find(|b| b.id == "open-window").expect("in the Shortcuts list");
        assert_eq!(listed.title, "Open in New Window");
        assert_eq!(listed.keys, rune::Shortcut::parse_on("ctrl+alt+o", rune::KeyPlatform::current()).ok());
        let keys = rune::Shortcut::parse_on("ctrl+alt+u", rune::KeyPlatform::current()).unwrap();
        actions::rebind(&rt.state, "open-window", Some(&keys)).unwrap();
        let press = |key: &str| KeyEvent { key: Key::Text(key.into()), mods: Mods { ctrl: true, alt: true, ..Default::default() } };
        rt.update(|s, _| s.store.select(Some(second.clone())));
        rt.key(press("o"));
        frames(&mut rt);
        assert!(keys_of(&rt).is_empty());
        rt.key(press("u"));
        frames(&mut rt);
        let key = key_of(&second);
        assert_eq!(keys_of(&rt), vec![key.clone()]);
        rt.update(|s, _| s.store.select(Some(first.clone())));

        let keys = rune::Shortcut::parse_on("ctrl+alt+9", rune::KeyPlatform::current()).unwrap();
        actions::rebind(&rt.state, "go-changes", Some(&keys)).unwrap();
        chord(&mut rt, &key, "2", true);
        assert_eq!(rt.state.tab(&second), Tab::Overview, "the keys it came with are no longer its");
        chord(&mut rt, &key, "9", true);
        assert_eq!(rt.state.tab(&second), Tab::Changes);
        assert_eq!(rt.state.tab(&first), Tab::Overview);
        let keys = rune::Shortcut::parse_on("ctrl+alt+8", rune::KeyPlatform::current()).unwrap();
        actions::rebind(&rt.state, "mode-1", Some(&keys)).unwrap();
        chord(&mut rt, &key, "8", true);
        assert_eq!(rt.state.store.mode, QueueMode::Reviewed);
        assert_eq!(rt.focused_window_key(), Some(MAIN));
    }

    #[test]
    fn the_new_sheets_open_where_they_belong() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        rt.update(|_, _| {
            prefs::update(|p| {
                p.experimental_insights = true;
                p.experimental_snooze_date = true;
            })
        });
        let (first, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        let run = |s: &App, id: &str| actions::listed(s).into_iter().find(|c| c.id == id).map(|c| (c.id, c.run)).expect("the command");
        let (id, insights) = run(&rt.state, "insights");
        rt.with_window(&key, |w| w.update(|s, tx| actions::dispatch(s, tx, id, insights)));
        frames(&mut rt);
        assert!(rt.state.insights.is_some() && crate::ui::insights::is_open(&rt.state));
        assert_eq!(rt.focused_window_key(), Some(MAIN));
        chord(&mut rt, &key, "2", true);
        assert_eq!(rt.state.tab(&second), Tab::Changes);
        rt.update(|s, _| s.insights = None);

        rt.with_window(&key, |w| {
            w.update(|s, tx| {
                let (id, pick) = run(s, crate::ui::snooze_date::PICK);
                actions::dispatch(s, tx, id, pick);
            })
        });
        frames(&mut rt);
        assert!(drawn(&mut rt, &key, "snooze-date-content") && rt.find("snooze-date-content").is_none());
        rt.with_window(&key, |w| w.key(KeyEvent::from(Key::Enter)));
        frames(&mut rt);
        assert!(rt.state.store.hold_of(&second).is_some(), "Return on the day the keyboard starts on snoozes until then");
        assert!(rt.state.store.hold_of(&first).is_none());
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(first.as_str()));
        assert!(!drawn(&mut rt, &key, "snooze-date-content"));
    }

    #[test]
    fn a_panel_is_the_window_it_opened_ins() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        rt.update(|s, tx| actions::review(s, tx));
        frames(&mut rt);
        assert_eq!(rt.state.review_panel.as_deref(), Some(first.as_str()));
        assert!(rt.find("review-panel").is_some());

        let key = open_window(&mut rt, &second);
        let review = KeyEvent { key: Key::Text("R".into()), mods: Mods { ctrl: true, shift: true, ..Default::default() } };
        rt.with_window(&key, |w| w.key(review.clone()));
        frames(&mut rt);
        assert!(drawn(&mut rt, &key, "review-panel"));
        let focus = |rt: &mut Runtime<App>| rt.with_window(&key, |w| w.presented_focus_key().map(str::to_owned)).flatten();
        assert!(focus(&mut rt).is_some(), "the keyboard is in the panel");
        assert_eq!(rt.state.review_panel.as_deref(), Some(first.as_str()), "the main window's is still its own");
        assert!(rt.find("review-panel").is_some());

        rt.with_window(&key, |w| w.key(KeyEvent::from(Key::Escape)));
        frames(&mut rt);
        assert!(!drawn(&mut rt, &key, "review-panel"));
        let left = focus(&mut rt);
        assert!(left.as_deref().is_none_or(|at| at.ends_with("review-button")), "{left:?}");
        assert_eq!(rt.state.review_panel.as_deref(), Some(first.as_str()));
        assert!(rt.find("review-panel").is_some());

        rt.with_window(&key, |w| w.key(review.clone()));
        frames(&mut rt);
        assert!(drawn(&mut rt, &key, "review-panel"));
        let at = rt.with_window(&key, |w| w.find("window-title")).flatten().expect("the header");
        rt.with_window(&key, |w| {
            w.pointer_down(at.0, at.1);
            w.pointer_up(at.0, at.1);
        });
        frames(&mut rt);
        assert!(!drawn(&mut rt, &key, "review-panel"));
        assert_eq!(rt.state.review_panel.as_deref(), Some(first.as_str()));

        rt.with_window(&key, |w| w.key(review));
        frames(&mut rt);
        rt.key(KeyEvent::from(Key::Escape));
        frames(&mut rt);
        assert!(rt.state.review_panel.is_none() && rt.find("review-panel").is_none());
        assert!(drawn(&mut rt, &key, "review-panel"));

        let id = second.clone();
        rt.update(|s, _| {
            s.store.answer = Some(Ok(()));
            read(s, &id);
        });
        rt.with_window(&key, |w| w.update(|s, _| s.submit_review(&id, crate::data::models::Verdict::Approve)));
        land(&mut rt);
        assert!(!drawn(&mut rt, &key, "review-panel"));
    }

    #[test]
    fn a_windows_panel_goes_when_its_request_can_no_longer_be_reviewed() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        rt.update(|s, tx| actions::review(s, tx));
        let key = open_window(&mut rt, &second);
        let review = KeyEvent { key: Key::Text("R".into()), mods: Mods { ctrl: true, shift: true, ..Default::default() } };
        rt.with_window(&key, |w| w.key(review));
        frames(&mut rt);
        assert!(drawn(&mut rt, &key, "review-panel") && rt.find("review-panel").is_some());

        let merged = second.clone();
        rt.update(|s, _| s.store.accounts.values_mut().flat_map(|a| a.open.iter_mut()).filter(|m| m.id == merged).for_each(|m| m.state = "merged".into()));
        frames(&mut rt);
        assert!(!drawn(&mut rt, &key, "review-panel"));
        let asked = second.clone();
        rt.update(|s, _| s.confirm_delete = Some((asked, "t1".into(), 7)));
        rt.with_window(&key, |w| w.key(KeyEvent::from(Key::Escape)));
        frames(&mut rt);
        assert_eq!(rt.state.confirm_delete, None, "Escape reaches the window's card");
        assert_eq!(rt.state.windows.seats[&key].stage.review_panel, None, "its panel closed, not waiting out of sight");
        assert_eq!(rt.state.review_panel.as_deref(), Some(first.as_str()), "the main window's is on another request, and stays");
    }

    #[test]
    fn a_request_in_a_window_keeps_its_diff_until_the_window_closes() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        rt.update(|s, _| {
            s.detail_tabs.insert(first.clone(), Tab::Changes);
            s.store.diffs.insert(second.clone(), Loadable::Loaded(std::rc::Rc::new(crate::fixtures::big_diff(3, 40))));
            s.store.select(Some(second.clone()));
            s.pending_jump = Some(crate::ui::detail::Jump::Tab(Tab::Changes));
        });
        let key = open_window(&mut rt, &first);
        frames(&mut rt);
        let drawn = |rt: &Runtime<App>| [&first, &second].map(|id| rt.state.diff_view.of(id).is_some());
        rt.update(|s, tx| assert!(!crate::ui::rest::rest(s, tx)));
        assert_eq!(drawn(&rt), [true, true], "both are on screen");
        assert!(rt.request_close_window(&key));
        frames(&mut rt);
        assert_eq!(drawn(&rt), [false, true]);
    }

    #[test]
    fn windows_on_different_requests_each_load_their_own_commits() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        prefs::update(|p| p.commits_mode = true);
        let (first, second, third) = requests(&rt);
        let window = open_window(&mut rt, &second);
        rt.update(|s, _| {
            s.store.bg.inert = true;
            s.store.offline = false;
            for id in [&first, &second, &third] {
                s.detail_tabs.insert(id.clone(), Tab::Changes);
            }
        });
        let loading = |rt: &Runtime<App>, id: &String| matches!(rt.state.store.commits.get(id), Some(Loadable::Loading));
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
            for key in keys_of(&rt) {
                rt.with_window(&key, |w| w.frame(1.0 / 60.0));
            }
        }
        assert_eq!([&first, &second].map(|id| loading(&rt, id)), [true, true], "neither window stops the other's");

        rt.update(|s, _| s.store.selected_id = Some(third.clone()));
        frames(&mut rt);
        assert_eq!([&first, &second, &third].map(|id| loading(&rt, id)), [false, true, true], "only the one no window shows is let go");

        assert!(rt.request_close_window(&window));
        assert_eq!([&second, &third].map(|id| loading(&rt, id)), [false, true], "closing a window stops its own");
        let window = open_window(&mut rt, &third);
        assert!(rt.request_close_window(&window));
        assert!(loading(&rt, &third), "but not when the main window shows the same request");
    }

    /// The commits' window tests: the main window shows the first request, and nothing is asked of a forge.
    fn commits_app() -> (Runtime<App>, String, String) {
        let mut rt = app(true);
        prefs::update(|p| p.commits_mode = true);
        let (first, second, _) = requests(&rt);
        rt.update(|s, _| {
            s.store.bg.inert = true;
            s.store.offline = false;
            for id in [&first, &second] {
                s.detail_tabs.insert(id.clone(), Tab::Changes);
            }
        });
        frames(&mut rt);
        (rt, first, second)
    }

    fn asked(rt: &Runtime<App>, id: &str) -> u64 {
        rt.state.store.commits_request(id).expect("its commits were asked for")
    }

    fn told(rt: &mut Runtime<App>, id: &str, request: u64, read: CommitsRead) {
        rt.update(|s, _| s.store.bg.send(Msg::Commits { id: id.into(), request, read }));
        frames(rt);
    }

    fn list() -> CommitsRead {
        let mut commits = crate::fixtures::commits();
        for commit in &mut commits {
            commit.set_files(Vec::new());
            commit.files_read = FilesRead::Waiting;
        }
        CommitsRead::List(commits, None)
    }

    fn files_of(range: std::ops::Range<usize>) -> CommitsRead {
        CommitsRead::Files(crate::fixtures::commits()[range].to_vec())
    }

    fn read_of(rt: &Runtime<App>, id: &str) -> Option<(usize, usize)> {
        let set = rt.state.store.commits.get(id)?.value()?;
        Some((set.read(), set.commits.len()))
    }

    /// What in a window says something is still loading, but for the Overview behind it, whose pipeline is never answered here.
    fn loading_in(rt: &mut Runtime<App>, window: Option<&str>) -> Vec<(String, String)> {
        let said = |all: Vec<rune::ElementInfo>| {
            let changes = all.into_iter().filter(|e| !e.path.contains("/overview-rows/"));
            let texts = changes.filter_map(|e| Some((e.path, e.text.filter(|t| t.contains("Loading"))?)));
            texts.collect::<Vec<_>>()
        };
        match window {
            Some(window) => rt.with_window(window, |w| said(w.elements())).expect("the window is open"),
            None => said(rt.elements()),
        }
    }

    #[test]
    fn realistic_ids_in_two_windows_close_partway_and_reopen_with_the_same_set() {
        let _serial = crate::test_support::serial();
        let all = crate::test_support::commits::ui();
        for i in 0..all.len() {
            let window_r = &all[i];
            let main_r = &all[(i + 1) % all.len()];
            let mut rt = app(true);
            prefs::update(|p| p.commits_mode = true);
            let main_item = main_r.item.clone();
            let window_item = window_r.item.clone();
            let (add_main, add_window) = (main_item.clone(), window_item.clone());
            rt.update(move |s, _| {
                s.store.bg.inert = true;
                s.store.offline = false;
                for item in [&add_main, &add_window] {
                    s.store.accounts.entry(item.forge).or_default().open.push(item.clone());
                    s.detail_tabs.insert(item.id.clone(), Tab::Changes);
                }
                s.store.selected_id = Some(add_main.id.clone());
            });
            frames(&mut rt);
            let key = open_window(&mut rt, &window_item.id);
            assert_eq!(key, key_of(&window_item.id));
            assert_eq!(request_of(&key), Some(window_item.id.as_str()));
            frames(&mut rt);
            let old = asked(&rt, &window_item.id);
            let full = window_r.full_commits();
            let waiting = {
                let mut c = window_r.commits.clone();
                for x in &mut c {
                    x.set_files(Vec::new());
                    x.files_read = FilesRead::Waiting;
                }
                c
            };
            told(&mut rt, &window_item.id, old, CommitsRead::List(waiting.clone(), window_r.cut));
            told(&mut rt, &window_item.id, old, files_of_range(&full, 0..100));
            assert_eq!(read_of(&rt, &window_item.id), Some((100, 200)), "{}: partway in its window", window_r.label);
            assert!(rt.request_close_window(&key));
            frames(&mut rt);
            assert!(!rt.state.store.commits.contains_key(&window_item.id), "{}: closing lets the half-read request go", window_r.label);
            let key = open_window(&mut rt, &window_item.id);
            frames(&mut rt);
            let new = asked(&rt, &window_item.id);
            assert_ne!(new, old);
            told(&mut rt, &window_item.id, new, CommitsRead::List(waiting, window_r.cut));
            told(&mut rt, &window_item.id, old, files_of_range(&full, 100..200));
            assert_eq!(read_of(&rt, &window_item.id), Some((0, 200)), "{}: late files of the first time don't land", window_r.label);
            told(&mut rt, &window_item.id, new, files_of_range(&full, 0..200));
            assert_eq!(read_of(&rt, &window_item.id), Some((200, 200)));
            let set = rt.state.store.commits[&window_item.id].value().expect("loaded").clone();
            let expected = crate::data::models::CommitSet { early: true, ..window_r.with_files_set() };
            assert_eq!(set.as_ref(), &expected, "{}: reopened window ends in the same set", window_r.label);
            assert!(drawn(&mut rt, &key, "review"));
            assert_eq!(loading_in(&mut rt, Some(&key)), [], "{}: nothing says it is still loading", window_r.label);
        }
    }

    fn files_of_range(full: &[crate::data::models::Commit], range: std::ops::Range<usize>) -> CommitsRead {
        CommitsRead::Files(full[range].to_vec())
    }

    #[test]
    fn a_window_closed_partway_reads_the_rest_when_it_opens_again() {
        let _serial = crate::test_support::serial();
        let (mut rt, _, second) = commits_app();
        let all = crate::fixtures::commits().len();
        let window = open_window(&mut rt, &second);
        let old = asked(&rt, &second);
        told(&mut rt, &second, old, list());
        told(&mut rt, &second, old, files_of(0..2));
        assert_eq!(read_of(&rt, &second), Some((2, all)));
        assert!(!loading_in(&mut rt, Some(&window)).is_empty());

        assert!(rt.request_close_window(&window));
        frames(&mut rt);
        assert!(!rt.state.store.commits.contains_key(&second), "what was half read is let go");

        let window = open_window(&mut rt, &second);
        let new = asked(&rt, &second);
        assert_ne!(new, old, "it's asked for again");
        told(&mut rt, &second, new, list());
        told(&mut rt, &second, old, files_of(0..3));
        assert_eq!(read_of(&rt, &second), Some((0, all)), "late files of the first time don't land");
        told(&mut rt, &second, new, files_of(0..1));
        told(&mut rt, &second, new, files_of(1..all));
        assert_eq!(read_of(&rt, &second), Some((all, all)));
        assert_eq!(loading_in(&mut rt, Some(&window)), [], "nothing says it's still loading");
    }

    #[test]
    fn closing_a_window_keeps_commits_the_main_window_is_still_reading() {
        let _serial = crate::test_support::serial();
        let (mut rt, first, _) = commits_app();
        let all = crate::fixtures::commits().len();
        let request = asked(&rt, &first);
        told(&mut rt, &first, request, list());
        told(&mut rt, &first, request, files_of(0..2));
        let window = open_window(&mut rt, &first);
        assert!(rt.request_close_window(&window));
        frames(&mut rt);
        assert_eq!(read_of(&rt, &first), Some((2, all)), "nothing is lost");
        told(&mut rt, &first, request, files_of(2..all));
        assert_eq!(read_of(&rt, &first), Some((all, all)), "and the rest lands");
    }

    #[test]
    fn closing_a_window_keeps_commits_that_are_read_or_failed() {
        let _serial = crate::test_support::serial();
        let (mut rt, _, second) = commits_app();
        let all = crate::fixtures::commits().len();
        let window = open_window(&mut rt, &second);
        let request = asked(&rt, &second);
        told(&mut rt, &second, request, list());
        told(&mut rt, &second, request, files_of(0..all));
        assert!(rt.request_close_window(&window));
        frames(&mut rt);
        assert_eq!(read_of(&rt, &second), Some((all, all)));

        rt.update(|s, _| {
            s.store.commits.remove(&second);
        });
        let window = open_window(&mut rt, &second);
        let request = asked(&rt, &second);
        told(&mut rt, &second, request, CommitsRead::Failed("HTTP 502".into()));
        assert!(rt.request_close_window(&window));
        frames(&mut rt);
        assert!(matches!(rt.state.store.commits.get(&second), Some(Loadable::Failed(_))));
    }

    #[test]
    fn two_windows_commits_land_in_turns() {
        let _serial = crate::test_support::serial();
        let (mut rt, first, second) = commits_app();
        let all = crate::fixtures::commits().len();
        let request = asked(&rt, &first);
        told(&mut rt, &first, request, list());
        let window = open_window(&mut rt, &second);
        let requests = [request, asked(&rt, &second)];
        told(&mut rt, &second, requests[1], list());
        assert_eq!([&first, &second].map(|id| read_of(&rt, id)), [Some((0, all)); 2], "opening a window lets nothing of the other go");
        for c in 0..all {
            told(&mut rt, &first, requests[0], files_of(c..c + 1));
            assert_eq!([&first, &second].map(|id| read_of(&rt, id)), [Some((c + 1, all)), Some((c, all))]);
            told(&mut rt, &second, requests[1], files_of(c..c + 1));
            assert_eq!([&first, &second].map(|id| read_of(&rt, id)), [Some((c + 1, all)); 2]);
        }
        assert_eq!([&first, &second].map(|id| asked(&rt, id)), requests, "neither was asked for again");
        assert_eq!([loading_in(&mut rt, None), loading_in(&mut rt, Some(&window))], [[], []]);
    }

    fn window_marks(rt: &Runtime<App>, id: &str) -> Vec<usize> {
        let item = rt.state.store.item(id).expect("the request");
        let Some(set) = rt.state.store.commits.get(id).and_then(Loadable::value) else { return Vec::new() };
        set.commits.iter().enumerate().filter(|(_, c)| rt.state.store.commit_mark(item, &c.sha).is_some()).map(|(i, _)| i).collect()
    }

    #[derive(Clone, Debug, PartialEq)]
    struct RowPlace {
        top: String,
        top_y: f32,
        visible: Vec<String>,
    }

    #[derive(Clone, Debug, PartialEq)]
    struct WindowPlace {
        main: RowPlace,
        review: RowPlace,
    }

    fn row_place_rt(rt: &mut Runtime<App>, id: &str) -> RowPlace {
        let sk = crate::ui::detail::diff_view::scroll_key(id);
        let els = rt.elements();
        let vp = els.iter().find(|e| !e.exiting && e.key.as_deref() == Some("scroll") && e.path.contains(&sk)).expect("the list's scroll viewport").rect;
        let (top, bottom) = (vp[1], vp[1] + vp[3]);
        let mut rows: Vec<(String, [f32; 4])> = els
            .into_iter()
            .filter(|e| {
                if e.exiting || !e.path.contains("/rows/") {
                    return false;
                }
                let Some((_, row)) = e.path.split_once("/rows/") else { return false };
                !row.contains('/') && e.key.as_deref().is_some_and(|k| k.starts_with("df")) && e.rect[1] + e.rect[3] > top + 0.5 && e.rect[1] < bottom - 0.5
            })
            .map(|e| (e.key.unwrap_or_default(), [e.rect[0], e.rect[1], e.rect[2], e.rect[3]]))
            .collect();
        rows.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]).then(a.1[0].total_cmp(&b.1[0])).then(a.0.cmp(&b.0)));
        let (first, _) = rows.first().expect("a row at the top");
        RowPlace { top: first.clone(), top_y: rows[0].1[1] - top, visible: rows.into_iter().map(|(k, _)| k).collect() }
    }

    fn place_control_rt(rt: &mut Runtime<App>, id: &str, place: &RowPlace) {
        for _ in 0..8 {
            let current = row_place_rt(rt, id);
            if current == *place {
                return;
            }
            if current.top == place.top {
                let sk = crate::ui::detail::diff_view::scroll_key(id);
                let offset = rt.scroll_offset_f64(&sk).unwrap_or_default().1;
                let delta = f64::from(current.top_y - place.top_y);
                rt.update(|_, tx| tx.scroll_to_instant_f64(sk, 0.0, offset + delta));
            } else {
                let sk = crate::ui::detail::diff_view::scroll_key(id);
                rt.update(|_, tx| tx.scroll_key_to(format!("{}/rows/{}", sk, place.top), place.top_y));
            }
            frames(rt);
        }
        panic!("control cannot reach place {place:?}; it sits at {:?}", row_place_rt(rt, id));
    }

    fn window_place(rt: &mut Runtime<App>, key: &str, main_id: &str, review_id: &str) -> WindowPlace {
        let main = row_place_rt(rt, main_id);
        let review = rt.with_window(key, |w| row_place_rt(w, review_id)).expect("the window is open");
        WindowPlace { main, review }
    }

    fn place_window_control(rt: &mut Runtime<App>, key: &str, main_id: &str, review_id: &str, place: &WindowPlace) {
        place_control_rt(rt, main_id, &place.main);
        rt.with_window(key, |w| place_control_rt(w, review_id, &place.review)).expect("the window is open");
    }

    fn v_key() -> KeyEvent {
        KeyEvent { key: Key::Text("v".into()), mods: Mods::default() }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Press {
        Review,
        Main,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Extra {
        None,
        MainCommit1,
        BottomBoth,
        FourPxAfterJump,
        ScrollAfterLanding,
    }

    #[derive(Clone, Debug)]
    struct Case {
        same_request: bool,
        mode: DiffMode,
        timing: &'static str,
        key: Option<Key>,
        press: Press,
        review_first: bool,
        extra: Extra,
    }

    fn frames_order(rt: &mut Runtime<App>, review_first: bool) {
        for _ in 0..12 {
            let keys: Vec<String> = rt.shared_window_keys().into_iter().map(str::to_owned).collect();
            if review_first {
                for key in &keys {
                    rt.with_window(key, |w| w.frame(1.0 / 60.0));
                }
                rt.frame(1.0 / 60.0);
            } else {
                rt.frame(1.0 / 60.0);
                for key in &keys {
                    rt.with_window(key, |w| w.frame(1.0 / 60.0));
                }
            }
        }
    }

    fn press_in(rt: &mut Runtime<App>, window: &str, press: Press, key: &Option<Key>, v: bool) {
        let press_one = |rt: &mut Runtime<App>, ev: KeyEvent| match press {
            Press::Review => {
                rt.with_window(window, |w| w.key(ev));
            }
            Press::Main => {
                rt.key(ev);
            }
        };
        if let Some(k) = key.clone() {
            press_one(rt, KeyEvent::from(k));
        }
        if v {
            press_one(rt, v_key());
        }
    }

    fn two_window_run(case: Case, press_v: bool) -> (Vec<usize>, WindowPlace) {
        use crate::ui::detail::diff_view::tests::commit_at_hand_in;
        use crate::ui::detail::{Jump, go};
        let (mut rt, first, second) = commits_app();
        prefs::update(|p| p.diff_mode = case.mode);
        if !case.same_request {
            rt.update(|s, _| s.store.select(Some(second.clone())));
            frames(&mut rt);
        }
        let main_id = if case.same_request { first.clone() } else { second.clone() };
        let window = open_window(&mut rt, &first);
        frames(&mut rt);
        let first_req = asked(&rt, &first);
        let second_req = if case.same_request { None } else { Some(asked(&rt, &second)) };
        told(&mut rt, &first, first_req, list());
        told(&mut rt, &first, first_req, files_of(0..2));
        if let Some(req) = second_req {
            told(&mut rt, &second, req, CommitsRead::List(crate::fixtures::commits(), None));
        }
        frames(&mut rt);
        rt.with_window(&window, |w| w.update(|s, tx| go(s, tx, Jump::Commit(Some(2)))));
        frames(&mut rt);
        match case.extra {
            Extra::MainCommit1 => {
                rt.update(|s, tx| go(s, tx, Jump::Commit(Some(1))));
                frames(&mut rt);
            }
            Extra::BottomBoth => {
                rt.wheel_event(rune::WheelEvent::new(0.0, -100000.0).at(800.0, 500.0).precise(true));
                frames(&mut rt);
                rt.with_window(&window, |w| w.wheel_event(rune::WheelEvent::new(0.0, -100000.0).at(800.0, 500.0).precise(true)));
                frames(&mut rt);
                rt.wheel_event(rune::WheelEvent::new(0.0, 10.0).at(800.0, 500.0).precise(true));
                rt.with_window(&window, |w| w.wheel_event(rune::WheelEvent::new(0.0, 10.0).at(800.0, 500.0).precise(true)));
                frames(&mut rt);
            }
            Extra::FourPxAfterJump => {
                rt.with_window(&window, |w| w.wheel_event(rune::WheelEvent::new(0.0, 4.0).at(600.0, 500.0).precise(true)));
                frames(&mut rt);
            }
            _ => {}
        }
        rt.with_window(&window, |w| w.window_focus(true));
        frames(&mut rt);
        let main_place = row_place_rt(&mut rt, &main_id);
        match case.extra {
            Extra::None | Extra::FourPxAfterJump | Extra::ScrollAfterLanding => {
                assert!(main_place.top.starts_with("df0"), "{case:?}: main starts at top");
                let mut at = None;
                rt.update(|s, _| staged(s, &window, |s| at = commit_at_hand_in(s, &first)));
                assert_eq!(at, Some(2), "{case:?}: review is at waiting commit 2");
            }
            Extra::MainCommit1 => {
                assert_eq!(
                    crate::ui::detail::diff_view::tests::commit_for_row_key(&rt.state, &main_id, &main_place.top),
                    Some(1),
                    "{case:?}: main moved to commit 1"
                );
            }
            Extra::BottomBoth => {}
        }
        assert!(
            rt.with_window(&window, |w| w.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some("commit-2"))).unwrap(),
            "{case:?}: review shows the waiting commit"
        );
        let send = |rt: &mut Runtime<App>| {
            let msg = Msg::Commits { id: first.clone(), request: first_req, read: files_of(2..5) };
            rt.update(|s, tx| {
                s.store.bg.send(msg);
                let _ = s.store.poll(0.0);
                let _ = crate::ui::detail::diff_view::follow(s, tx);
            });
        };
        match case.timing {
            "landing" => {
                send(&mut rt);
                press_in(&mut rt, &window, case.press, &case.key, press_v);
                frames_order(&mut rt, case.review_first);
            }
            "next" => {
                send(&mut rt);
                if case.review_first {
                    rt.with_window(&window, |w| w.frame(1.0 / 60.0));
                    rt.frame(1.0 / 60.0);
                } else {
                    rt.frame(1.0 / 60.0);
                    rt.with_window(&window, |w| w.frame(1.0 / 60.0));
                }
                press_in(&mut rt, &window, case.press, &case.key, press_v);
                frames_order(&mut rt, case.review_first);
            }
            _ => {
                send(&mut rt);
                frames_order(&mut rt, case.review_first);
                if case.extra == Extra::ScrollAfterLanding {
                    rt.with_window(&window, |w| w.wheel_event(rune::WheelEvent::new(0.0, -300.0).at(600.0, 500.0).precise(true)));
                    frames_order(&mut rt, case.review_first);
                    rt.with_window(&window, |w| w.wheel_event(rune::WheelEvent::new(0.0, -300.0).at(600.0, 500.0).precise(true)));
                    frames_order(&mut rt, case.review_first);
                }
                press_in(&mut rt, &window, case.press, &case.key, press_v);
                frames_order(&mut rt, case.review_first);
            }
        }
        let marks = if press_v { window_marks(&rt, &first) } else { Vec::new() };
        (marks, window_place(&mut rt, &window, &main_id, &first))
    }

    fn two_window_control(case: Case, place: &WindowPlace) -> (Vec<usize>, Option<usize>, Option<usize>) {
        use crate::ui::detail::diff_view::tests::{commit_at_hand_in, commit_for_row_key};
        let (mut ctrl, first, second) = commits_app();
        prefs::update(|p| p.diff_mode = case.mode);
        if !case.same_request {
            ctrl.update(|s, _| s.store.select(Some(second.clone())));
            frames(&mut ctrl);
        }
        let main_id = if case.same_request { first.clone() } else { second.clone() };
        let window = open_window(&mut ctrl, &first);
        frames(&mut ctrl);
        let first_req = asked(&ctrl, &first);
        let second_req = if case.same_request { None } else { Some(asked(&ctrl, &second)) };
        told(&mut ctrl, &first, first_req, CommitsRead::List(crate::fixtures::commits(), None));
        if let Some(req) = second_req {
            told(&mut ctrl, &second, req, CommitsRead::List(crate::fixtures::commits(), None));
        }
        frames(&mut ctrl);
        place_window_control(&mut ctrl, &window, &main_id, &first, place);
        ctrl.with_window(&window, |w| w.window_focus(true));
        frames_order(&mut ctrl, case.review_first);
        assert_eq!(window_place(&mut ctrl, &window, &main_id, &first), *place, "{case:?}: control sits at both measured row places");
        let main_screen = commit_for_row_key(&ctrl.state, &main_id, &place.main.top);
        let review_screen = commit_for_row_key(&ctrl.state, &first, &place.review.top);
        press_in(&mut ctrl, &window, case.press, &None, true);
        frames_order(&mut ctrl, case.review_first);
        let screen = match case.press {
            Press::Review => review_screen,
            Press::Main => main_screen,
        };
        let _ = commit_at_hand_in(&ctrl.state, &first);
        (window_marks(&ctrl, &first), screen, if case.press == Press::Review { main_screen } else { review_screen })
    }

    fn check_two_window_case(case: Case) {
        let (_, place) = two_window_run(case.clone(), false);
        let (marks, _) = two_window_run(case.clone(), true);
        let (control, screen, other_screen) = two_window_control(case.clone(), &place);
        let expected = screen.map(|c| vec![c]).unwrap_or_default();
        if control != expected {
            eprintln!(
                "MAIN MARKS ANOTHER COMMIT: {case:?} pressed={:?} screen={screen:?} other_screen={other_screen:?} control={control:?} trial={marks:?}",
                case.press
            );
        }
        eprintln!("two-window {case:?} screen={screen:?} other={other_screen:?} control={control:?} trial={marks:?}");
        if case.extra == Extra::ScrollAfterLanding {
            assert_eq!(marks, control, "{case:?}: after a hand scroll, v in the other window equals main");
        } else if case.timing == "landing" {
            assert!(
                marks.is_empty() || marks == expected,
                "{case:?}: landing frame refused or marked the screen commit, not {marks:?} (screen {expected:?}, control {control:?})"
            );
        } else {
            assert_eq!(marks, expected, "{case:?}: v marks the commit on the pressed window's screen");
            if control == expected {
                assert_eq!(marks, control, "{case:?}: and equals the control");
            }
        }
    }

    #[test]
    fn the_last_landing_in_a_review_window_on_its_own_request_matches_the_control() {
        let _serial = crate::test_support::serial();
        for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
            let base = |timing, key| Case { same_request: false, mode, timing, key, press: Press::Review, review_first: false, extra: Extra::None };
            for timing in ["landing", "next", "later"] {
                check_two_window_case(base(timing, None));
            }
            for key in [Key::Down, Key::PageDown] {
                check_two_window_case(base("landing", Some(key)));
            }
        }
    }

    #[test]
    fn the_last_landing_in_two_windows_matches_the_full_set_control() {
        let _serial = crate::test_support::serial();
        for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
            let base = |timing, key, press, review_first, extra| Case { same_request: true, mode, timing, key, press, review_first, extra };
            for timing in ["landing", "next", "later"] {
                check_two_window_case(base(timing, None, Press::Review, false, Extra::None));
            }
            for key in [Key::Down, Key::PageDown] {
                check_two_window_case(base("landing", Some(key), Press::Review, false, Extra::None));
            }
        }
        let mode = DiffMode::Unified;
        let base = |timing, key, press, review_first, extra| Case { same_request: true, mode, timing, key, press, review_first, extra };
        for timing in ["next", "later"] {
            check_two_window_case(base(timing, None, Press::Review, true, Extra::None));
        }
        check_two_window_case(base("later", None, Press::Main, false, Extra::None));
        check_two_window_case(base("later", None, Press::Main, true, Extra::None));
        check_two_window_case(base("later", None, Press::Review, false, Extra::MainCommit1));
        check_two_window_case(base("later", None, Press::Main, false, Extra::MainCommit1));
        check_two_window_case(base("later", None, Press::Review, false, Extra::BottomBoth));
        check_two_window_case(base("later", None, Press::Review, false, Extra::FourPxAfterJump));
        check_two_window_case(base("later", None, Press::Main, false, Extra::ScrollAfterLanding));
    }

    #[test]
    fn a_review_window_never_moves_the_frame_the_main_window_reopens_at() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (_, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        let at = |x: i32| rune::WindowPlacement { position: (x, 80), content_position: (x, 80), content_size: (2080, 1560), scale: 2.0, ..Default::default() };
        rt.with_window(&key, |w| w.update(|s, tx| assert!(!crate::window_moved(s, at(900), tx))));
        rt.update(|s, _| s.window_frame.save());
        assert_eq!(prefs::read(|p| p.window_frame), None);
        rt.update(|s, tx| {
            crate::window_moved(s, at(120), tx);
        });
        rt.with_window(&key, |w| {
            w.update(|s, tx| {
                crate::window_moved(s, at(900), tx);
            })
        });
        rt.update(|s, _| s.window_frame.save());
        assert_eq!(prefs::read(|p| p.window_frame).map(|f| f.position), Some((120, 80)));
    }

    #[test]
    fn the_viewer_and_its_copy_are_the_windows_own() {
        use crate::ui::lightbox::Shot;
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        rt.with_window(&key, |w| w.window_focus(true));
        rt.with_window(&key, |w| w.update(|s, _| lightbox::show(s, |e| matches!(e.shot, Shot::Diagram { .. }))));
        frames(&mut rt);
        assert!(drawn(&mut rt, &key, "lightbox") && drawn(&mut rt, &key, "lightbox-copy"));
        assert!(rt.state.lightbox.shown.is_none() && rt.find("lightbox").is_none(), "the main window shows none");
        rt.with_window(&key, |w| w.update(|s, tx| lightbox::copy(s, tx)));
        frames(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some("Copied diagram source"));
        assert!(says(&mut rt, &key, "Copied diagram source") && !main_says(&rt, "Copied diagram source"));
        assert!(drawn(&mut rt, &key, "lightbox"), "and stays open as the main window's poll goes by");
        let _ = first;
    }

    fn refresh(store: &mut Store) {
        let results = store
            .accounts
            .iter()
            .map(|(f, a)| {
                let result = QueueResult {
                    setting: a.setting.clone(),
                    me: a.me.clone().unwrap(),
                    open: a.open.clone(),
                    done: a.done.clone(),
                    mine: a.mine.clone(),
                    mine_error: None,
                };
                (*f, Ok(result))
            })
            .collect();
        let fetch = store.start_refresh();
        store.land_queue(fetch, results);
    }

    #[test]
    fn a_request_open_in_two_windows_shows_the_list_a_refresh_lands() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (first, _, _) = requests(&rt);
        let id = first.clone();
        rt.update(|s, _| {
            s.store.select(Some(id.clone()));
            s.detail_tabs.insert(id.clone(), Tab::Changes);
        });
        let key = open_window(&mut rt, &id);
        frames(&mut rt);
        let all = rt.state.store.diffs.get(&id).and_then(Loadable::value).cloned().expect("the fixture's changes");
        let refs = rt.state.store.diff_refs.get(&id).cloned();
        let old = all[0].path().to_string();
        assert!(main_says(&rt, &old) && says(&mut rt, &key, &old), "both show the store's list");
        let same = (*all).clone();
        let (id2, refs2) = (id.clone(), refs.clone());
        rt.update(move |s, _| s.store.land_diffs(&id2, Ok((same.clone(), refs2.clone()))));
        frames(&mut rt);
        assert!(main_says(&rt, &old) && says(&mut rt, &key, &old), "both still show the same list");
        let mut changed = (*all).clone();
        changed.insert(0, crate::fixtures::filter_files(&["packages/aaa_new.rs"]).pop().expect("a new file"));
        let (id3, refs3) = (id.clone(), refs);
        rt.update(move |s, _| s.store.land_diffs(&id3, Ok((changed.clone(), refs3.clone()))));
        frames(&mut rt);
        assert!(main_says(&rt, "aaa_new.rs") && says(&mut rt, &key, "aaa_new.rs"), "both show the changed list");
    }

    #[test]
    fn a_refresh_keeps_the_changes_of_a_request_in_a_window() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut store = Store::default();
        store.bg.inert = true;
        let (accounts, diffs, threads) = crate::fixtures::load();
        store.load_fixture(accounts, diffs, threads);
        let items = store.visible_items();
        let (first, second, third) = (items[0].id.clone(), items[1].id.clone(), items[2].id.clone());
        let files = store.diffs.get(&first).cloned().expect("the fixture's changes");
        for id in [&second, &third] {
            store.diffs.insert(id.clone(), files.clone());
            store.discussions.insert(id.clone(), Loadable::Loaded(Default::default()));
        }
        store.select(Some(first.clone()));
        store.show_in_window(&second);
        refresh(&mut store);
        assert!(store.diffs.contains_key(&first), "the selected one's, as ever");
        assert!(store.diffs.contains_key(&second) && store.discussions.contains_key(&second), "and the window's");
        assert!(!store.diffs.contains_key(&third), "the rest load again when they're next shown");

        store.leave_window(&second);
        refresh(&mut store);
        assert!(!store.diffs.contains_key(&second));
    }

    #[test]
    fn find_in_a_review_window_finds_in_that_windows_review() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        rt.update(|_, _| prefs::update(|p| p.experimental_find = true));
        let (first, second, _) = requests(&rt);
        rt.update(|s, _| {
            s.detail_tabs.insert(first.clone(), Tab::Changes);
            s.store.select(Some(second.clone()));
        });
        let key = open_window(&mut rt, &first);
        let find = KeyEvent { key: Key::Text("f".into()), mods: Mods { ctrl: true, ..Default::default() } };
        rt.with_window(&key, |w| w.key(find.clone()));
        frames(&mut rt);
        assert!(drawn(&mut rt, &key, "find-bar"), "its bar is over the window's card");
        assert!(rt.state.find.is_none() && rt.find("find-bar").is_none(), "and not the main window's");
        assert_eq!(rt.focused_window_key(), None, "nothing brought the main window forward");
        for c in "cursor".chars() {
            rt.with_window(&key, |w| w.key(KeyEvent { key: Key::Text(c.to_string().into()), mods: Mods::default() }));
        }
        frames(&mut rt);
        let mut query = String::new();
        rt.with_window(&key, |w| w.update(|s, _| query = s.find.as_ref().map(|find| find.query.text.clone()).unwrap_or_default()));
        assert_eq!(query, "cursor");

        rt.key(find.clone());
        frames(&mut rt);
        assert!(rt.state.find.is_some() && rt.find("find-bar").is_some());
        assert!(rt.state.find.as_ref().is_some_and(|find| find.query.text.is_empty()));
        rt.with_window(&key, |w| w.key(KeyEvent::from(Key::Escape)));
        frames(&mut rt);
        assert!(!drawn(&mut rt, &key, "find-bar"));
        assert!(rt.state.find.is_some() && rt.find("find-bar").is_some());

        rt.update(|_, _| prefs::update(|p| p.experimental_find = false));
        frames(&mut rt);
        assert!(rt.state.find.is_none());
        rt.with_window(&key, |w| w.key(find));
        frames(&mut rt);
        assert!(!drawn(&mut rt, &key, "find-bar"));
        assert_eq!(rt.focused_window_key(), Some(MAIN));
    }

    #[test]
    fn a_hover_card_opens_in_the_window_under_the_pointer_only() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        rt.update(|_, _| prefs::update(|p| p.experimental_hover_cards = true));
        let (first, _, _) = requests(&rt);
        let key = open_window(&mut rt, &first);
        let author = hover::person_key("asker");
        assert!(rt.find(&author).is_some(), "the main window draws it too");
        let at = rt.with_window(&key, |w| w.find(&author)).flatten().expect("the picture of who asked");
        rt.with_window(&key, |w| w.pointer_move(at.0, at.1));
        for _ in 0..4 {
            frames(&mut rt);
        }
        assert!(drawn(&mut rt, &key, hover::SURFACE), "resting on it opens its card there");
        assert!(rt.find(hover::SURFACE).is_none() && rt.state.hover.idle(), "and nothing in the main window");
        rt.with_window(&key, |w| w.pointer_move(4.0, 4.0));
        for _ in 0..4 {
            frames(&mut rt);
        }
        assert!(!drawn(&mut rt, &key, hover::SURFACE));
        let at = rt.find(&author).expect("the picture of who asked");
        rt.pointer_move(at.0, at.1);
        for _ in 0..4 {
            frames(&mut rt);
        }
        assert!(rt.find(hover::SURFACE).is_some() && !drawn(&mut rt, &key, hover::SURFACE));
    }

    #[test]
    fn only_the_queues_commands_leave_a_review_window() {
        let _serial = crate::test_support::serial();
        let rt = app(true);
        let s = &rt.state;
        for id in [
            "approve",
            "review",
            "go-changes",
            "copy-link",
            "open",
            "refresh",
            "palette",
            "next-file",
            "keep",
            "snooze-morning",
            "snooze-date",
            "toasts",
            "find-next",
        ] {
            assert_eq!(place(s, id), Place::Here, "{id}");
        }
        for id in ["settings", "filter", "find", "mode-0", "account-1", "sidebar", "inbox", "insights", "next", "previous-tab", "mine-all", "mine-draft"] {
            assert_eq!(place(s, id), Place::Main { show_request: false }, "{id}");
        }
        for id in ["ask", "new-chat", "choose-model"] {
            assert_eq!(place(s, id), Place::Main { show_request: true }, "{id}");
        }
        assert_eq!(place(s, "close-tab"), Place::Close);
        prefs::update(|p| p.experimental_find = true);
        assert_eq!(place(s, "find"), Place::Here);
        assert_eq!(place(s, "filter"), Place::Main { show_request: false });
        let selected = s.store.selected_id.clone().expect("a selected request");
        assert_eq!(request_of(&key_of(&selected)), Some(selected.as_str()));
        assert_eq!(request_of(MAIN), None);
    }

    #[test]
    fn commits_while_loading_reopening_marks_the_screen_commit_or_none_in_every_two_window_route() {
        use crate::ui::detail::{Jump, go};

        let _serial = crate::test_support::serial();

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Closed {
            Main,
            Review,
        }
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Moved {
            None,
            JumpLast,
            WheelBoth,
        }
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum SurvivorMove {
            None,
            Wheel,
            JumpLast,
        }

        fn wheel(rt: &mut Runtime<App>, window: Option<&str>) {
            let at = if window.is_some() { 600.0 } else { 800.0 };
            let ev = || rune::WheelEvent::new(0.0, -300.0).at(at, 500.0).precise(true);
            match window {
                Some(key) => {
                    rt.with_window(key, |w| w.wheel_event(ev())).expect("the review window");
                }
                None => rt.wheel_event(ev()),
            }
            frames(rt);
        }

        fn jump_last(rt: &mut Runtime<App>, window: Option<&str>) {
            match window {
                Some(key) => {
                    rt.with_window(key, |w| w.update(|s, tx| go(s, tx, Jump::Commit(Some(4))))).expect("the review window");
                }
                None => rt.update(|s, tx| go(s, tx, Jump::Commit(Some(4)))),
            }
            frames(rt);
        }

        let run = |closed: Closed, before: Moved, after: SurvivorMove, timing: &str, press_v: bool| -> (Option<usize>, Vec<usize>) {
            let (mut rt, first, _) = commits_app();
            prefs::update(|p| p.experimental_commits_while_loading = true);
            let key = open_window(&mut rt, &first);
            let request = asked(&rt, &first);
            told(&mut rt, &first, request, list());
            told(&mut rt, &first, request, files_of(0..2));
            rt.with_window(&key, |w| w.update(|s, tx| go(s, tx, Jump::Commit(Some(2))))).expect("the review window");
            frames(&mut rt);
            let msg = Msg::Commits { id: first.clone(), request, read: files_of(2..5) };
            rt.update(|s, _| s.store.bg.send(msg));
            frames(&mut rt);
            assert!(
                rt.state.store.commits.get(&first).and_then(Loadable::value).is_some_and(|set| set.early && !set.loading()),
                "{closed:?} {before:?} {after:?} {timing}: the load finished before the close"
            );
            match before {
                Moved::None => {}
                Moved::JumpLast => jump_last(&mut rt, None),
                Moved::WheelBoth => {
                    for _ in 0..2 {
                        wheel(&mut rt, None);
                        wheel(&mut rt, Some(&key));
                    }
                }
            }
            match closed {
                Closed::Main => {
                    let close = first.clone();
                    rt.update(move |s, _| s.store.close_tab(close.as_str()));
                    frames(&mut rt);
                    assert_ne!(rt.state.store.selected_id.as_deref(), Some(first.as_str()), "the main tab closed");
                    assert!(rt.state.store.windowed.contains(&first), "the review window still shows the request");
                }
                Closed::Review => {
                    assert!(rt.request_close_window(&key), "the review window closed");
                    frames(&mut rt);
                    assert!(!rt.state.store.windowed.contains(&first), "the main window still shows the request");
                    assert_eq!(rt.state.store.selected_id.as_deref(), Some(first.as_str()));
                }
            }
            let survivor: Option<&str> = if closed == Closed::Main { Some(key.as_str()) } else { None };
            match after {
                SurvivorMove::None => {}
                SurvivorMove::Wheel => {
                    wheel(&mut rt, survivor);
                    wheel(&mut rt, survivor);
                }
                SurvivorMove::JumpLast => jump_last(&mut rt, survivor),
            }
            match closed {
                Closed::Main => {
                    let (x, y) = rt.find(&format!("rows/{first}")).expect("the request's queue row");
                    rt.pointer_move(x, y);
                    rt.pointer_down(x, y);
                    rt.pointer_up(x, y);
                }
                Closed::Review => {
                    let reopen = first.clone();
                    rt.update(move |s, tx| open(s, tx, &reopen));
                }
            }
            match timing {
                "frame" => {}
                "next" => {
                    rt.frame(1.0 / 60.0);
                }
                "later" => frames(&mut rt),
                _ => unreachable!(),
            }
            if press_v {
                match closed {
                    Closed::Main => rt.key(v_key()),
                    Closed::Review => {
                        rt.with_window(&key, |w| w.key(v_key())).expect("the reopened review window");
                    }
                }
            }
            frames(&mut rt);
            let reopened = match closed {
                Closed::Main => row_place_rt(&mut rt, &first),
                Closed::Review => rt.with_window(&key, |w| row_place_rt(w, &first)).expect("the reopened review window"),
            };
            let screen = crate::ui::detail::diff_view::tests::commit_for_row_key(&rt.state, &first, &reopened.top);
            let marks = if press_v { window_marks(&rt, &first) } else { Vec::new() };
            (screen, marks)
        };

        for closed in [Closed::Main, Closed::Review] {
            for before in [Moved::None, Moved::JumpLast, Moved::WheelBoth] {
                for after in [SurvivorMove::None, SurvivorMove::Wheel, SurvivorMove::JumpLast] {
                    for timing in ["frame", "next", "later"] {
                        let (screen, none) = run(closed, before, after, timing, false);
                        assert!(none.is_empty(), "{closed:?} {before:?} {after:?} {timing}: paired no-v run marks nothing");
                        let (_, marks) = run(closed, before, after, timing, true);
                        assert!(
                            marks.is_empty() || screen.is_some_and(|c| marks == vec![c]),
                            "{closed:?} {before:?} {after:?} {timing}: v marked {marks:?}, not empty or the screen commit {screen:?}"
                        );
                        if timing == "later" {
                            assert_eq!(
                                marks,
                                screen.into_iter().collect::<Vec<_>>(),
                                "{closed:?} {before:?} {after:?} {timing}: settled v marks the screen commit"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn commits_while_loading_off_then_on_while_closed_reopening_marks_the_screen_commit_or_none() {
        use crate::ui::detail::{Jump, go};

        let _serial = crate::test_support::serial();
        let run = |timing: &str, press_v: bool| -> (Option<usize>, Vec<usize>) {
            let (mut rt, first, _) = commits_app();
            prefs::update(|p| p.experimental_commits_while_loading = false);
            let open = first.clone();
            rt.update(move |s, _| s.store.open_tab(open.as_str(), false));
            let request = asked(&rt, &first);
            told(&mut rt, &first, request, CommitsRead::List(crate::fixtures::commits(), None));
            assert!(
                rt.state.store.commits.get(&first).and_then(Loadable::value).is_some_and(|set| !set.early),
                "{timing}: a whole list loaded with the switch off is not early"
            );
            frames(&mut rt);
            rt.update(|s, tx| go(s, tx, Jump::Commit(Some(2))));
            frames(&mut rt);
            let close = first.clone();
            rt.update(move |s, _| s.store.close_tab(close.as_str()));
            frames(&mut rt);
            prefs::update(|p| p.experimental_commits_while_loading = true);
            let reopen = first.clone();
            rt.update(move |s, _| s.store.open_tab(reopen.as_str(), true));
            match timing {
                "frame" => {}
                "later" => frames(&mut rt),
                _ => unreachable!(),
            }
            if press_v {
                rt.key(v_key());
            }
            frames(&mut rt);
            let place = row_place_rt(&mut rt, &first);
            let top = crate::ui::detail::diff_view::tests::commit_for_row_key(&rt.state, &first, &place.top);
            let marks = if press_v { window_marks(&rt, &first) } else { Vec::new() };
            (top, marks)
        };
        for timing in ["frame", "later"] {
            let (top, none) = run(timing, false);
            assert!(none.is_empty(), "{timing}: paired no-v run marks nothing");
            let (_, marks) = run(timing, true);
            assert!(marks.is_empty() || top.is_some_and(|c| marks == vec![c]), "{timing}: v marked {marks:?}, not empty or the screen commit {top:?}");
            if timing == "later" {
                assert_eq!(marks, top.into_iter().collect::<Vec<_>>(), "{timing}: settled v marks the screen commit");
            }
        }
    }

    #[test]
    fn commits_while_loading_v_is_not_left_dead_when_a_window_leaves_and_comes_back_between_polls() {
        use crate::ui::detail::{Jump, Tab, go};

        let _serial = crate::test_support::serial();
        let run = |early: bool, route: &str, scrolled: bool, timing: &str, press_v: bool| -> (Option<usize>, Vec<usize>) {
            let (mut rt, first, second) = commits_app();
            prefs::update(|p| p.experimental_commits_while_loading = early);
            let main_id = first.clone();
            let key = match route {
                "review_sends_main_here" => Some(open_window(&mut rt, &second)),
                "review_close_open" => Some(open_window(&mut rt, &first)),
                _ => None,
            };
            let request = asked(&rt, &first);
            told(&mut rt, &first, request, CommitsRead::List(crate::fixtures::commits(), None));
            prefs::update(|p| p.experimental_commits_while_loading = true);
            if scrolled {
                if route == "review_close_open" {
                    rt.with_window(key.as_ref().expect("the review window"), |w| w.update(|s, tx| go(s, tx, Jump::Commit(Some(2)))))
                        .expect("the review window");
                } else {
                    rt.update(|s, tx| go(s, tx, Jump::Commit(Some(2))));
                }
                frames(&mut rt);
            }
            let (a, b) = (first.clone(), second.clone());
            match route {
                "select_back" => rt.update(move |s, _| {
                    s.store.select(Some(b));
                    s.store.select(Some(a));
                }),
                "close_open" => rt.update(move |s, _| {
                    s.store.close_tab(&a);
                    s.store.open_tab(&a, true);
                }),
                "review_sends_main_here" => {
                    let k = key.clone().expect("the review window");
                    rt.update(move |s, _| staged(s, &k, |s| s.store.select(Some(a))));
                }
                "review_close_open" => {
                    let k = key.clone().expect("the review window");
                    assert!(rt.request_close_window(&k));
                    rt.update(move |s, tx| open(s, tx, &a));
                }
                "tab_away_back" => rt.update(move |s, _| {
                    s.detail_tabs.insert(a.clone(), Tab::Overview);
                    s.detail_tabs.insert(a.clone(), Tab::Changes);
                }),
                _ => unreachable!(),
            }
            assert_eq!(rt.state.store.selected_id.as_deref(), Some(main_id.as_str()), "the main window shows the request again");
            match timing {
                "frame" => {}
                "next" => {
                    rt.frame(1.0 / 60.0);
                }
                "later" => frames(&mut rt),
                _ => unreachable!(),
            }
            let review = route == "review_close_open";
            if press_v {
                if review {
                    rt.with_window(key.as_ref().expect("the review window"), |w| w.key(v_key())).expect("the reopened review window");
                } else {
                    rt.key(v_key());
                }
            }
            frames(&mut rt);
            let place = if review {
                rt.with_window(key.as_ref().expect("the review window"), |w| row_place_rt(w, &first)).expect("the reopened review window")
            } else {
                row_place_rt(&mut rt, &first)
            };
            let top = crate::ui::detail::diff_view::tests::commit_for_row_key(&rt.state, &first, &place.top);
            let marks = if press_v { window_marks(&rt, &first) } else { Vec::new() };
            (top, marks)
        };
        for early in [true, false] {
            for route in ["select_back", "close_open", "review_sends_main_here", "review_close_open", "tab_away_back"] {
                for scrolled in [false, true] {
                    for timing in ["frame", "next", "later"] {
                        let (top, none) = run(early, route, scrolled, timing, false);
                        assert!(none.is_empty(), "early={early} {route} scrolled={scrolled} {timing}: paired no-v run marks nothing");
                        let (_, marks) = run(early, route, scrolled, timing, true);
                        assert!(
                            marks.is_empty() || top.is_some_and(|c| marks == vec![c]),
                            "early={early} {route} scrolled={scrolled} {timing}: v marked {marks:?}, not empty or the screen commit {top:?}"
                        );
                        if timing == "later" {
                            assert_eq!(
                                marks,
                                top.into_iter().collect::<Vec<_>>(),
                                "early={early} {route} scrolled={scrolled} {timing}: settled v marks the screen commit"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn incomplete_commits_stay_in_two_windows() {
        use crate::ui::detail::{Jump, go};
        let _serial = crate::test_support::serial();
        for early in [false, true] {
            for how in ["refresh", "edit", "auto"] {
                let (mut rt, first, second) = commits_app();
                let window = open_window(&mut rt, &second);
                prefs::update(|p| p.experimental_commits_while_loading = early);
                let incomplete = || {
                    let mut commits = crate::fixtures::commits();
                    commits[0].files[0].missing = true;
                    CommitsRead::List(commits, None)
                };
                for id in [&first, &second] {
                    let request = asked(&rt, id);
                    told(&mut rt, id, request, incomplete());
                }
                let requests = [&first, &second].map(|id| asked(&rt, id));
                let held = [&first, &second].map(|id| rt.state.store.commits.get(id).and_then(Loadable::value).expect("the incomplete set").clone());
                for (id, set) in [&first, &second].into_iter().zip(&held) {
                    assert!(set.incomplete() && set.early == early, "early={early} {how}: the fixture is incomplete");
                    let item = rt.state.store.item(id).expect("the request").clone();
                    let sha = set.commits[0].sha.clone();
                    rt.update(|s, _| assert!(s.store.set_commit_mark(&item, &sha, Some(crate::data::models::CommitMark::Viewed))));
                }
                rt.update(|s, tx| go(s, tx, Jump::Commit(Some(2))));
                rt.with_window(&window, |w| w.update(|s, tx| go(s, tx, Jump::Commit(Some(2)))));
                frames(&mut rt);
                rt.wheel_event(rune::WheelEvent::new(0.0, 120.0).at(800.0, 500.0).precise(true));
                rt.with_window(&window, |w| w.wheel_event(rune::WheelEvent::new(0.0, 120.0).at(800.0, 500.0).precise(true)));
                frames(&mut rt);
                let at = |rt: &Runtime<App>, id: &str| rt.scroll_offset_f64(&crate::ui::detail::diff_view::scroll_key(id)).map(|o| o.1.round());
                let main_at = at(&rt, &first);
                let window_at = rt.with_window(&window, |w| at(w, &second)).expect("the window is open");
                assert!(main_at.is_some_and(|y| y > 0.0), "early={early} {how}: a nonzero main scroll before {main_at:?}");
                assert!(window_at.is_some_and(|y| y > 0.0), "early={early} {how}: a nonzero window scroll before {window_at:?}");
                assert_eq!([window_marks(&rt, &first), window_marks(&rt, &second)], [vec![0], vec![0]], "early={early} {how}: marks before");
                match how {
                    "refresh" => rt.update(|s, _| s.store.refresh()),
                    "auto" => rt.update(|s, _| s.store.refresh_auto()),
                    _ => rt.update(|s, _| {
                        s.store.bg.send(Msg::Edited { result: Ok(()), message: "Saved".into(), ticket: 1 });
                    }),
                }
                frames(&mut rt);
                assert_eq!([&first, &second].map(|id| asked(&rt, id)), requests, "early={early} {how}: no new commit requests");
                for (id, was) in [&first, &second].into_iter().zip(&held) {
                    let after = rt.state.store.commits.get(id).and_then(Loadable::value).expect("the set stays loaded");
                    assert!(std::rc::Rc::ptr_eq(was, after), "early={early} {how}: the same incomplete set stays");
                    assert!(after.incomplete() && after.early == early, "early={early} {how}: still incomplete and early={early}");
                }
                assert_eq!([loading_in(&mut rt, None), loading_in(&mut rt, Some(&window))], [[], []], "early={early} {how}: nothing loads");
                assert_eq!(at(&rt, &first), main_at, "early={early} {how}: main reading position stays");
                assert_eq!(
                    rt.with_window(&window, |w| at(w, &second)).expect("the window is open"),
                    window_at,
                    "early={early} {how}: window reading position stays"
                );
                assert_eq!([window_marks(&rt, &first), window_marks(&rt, &second)], [vec![0], vec![0]], "early={early} {how}: marks stay");
            }
        }
    }

    fn place_in(rt: &mut Runtime<App>, window: Option<&str>, id: &str) -> RowPlace {
        match window {
            None => row_place_rt(rt, id),
            Some(key) => rt.with_window(key, |w| row_place_rt(w, id)).expect("the review window is open"),
        }
    }

    fn clipped(rt: &mut Runtime<App>, window: Option<&str>, id: &str) -> Option<usize> {
        let place = place_in(rt, window, id);
        crate::ui::detail::diff_view::tests::commit_for_row_key(&rt.state, id, &place.top)
    }

    fn one_frame(rt: &mut Runtime<App>, window: Option<&str>) {
        match window {
            None => {
                rt.frame(1.0 / 60.0);
            }
            Some(key) => {
                rt.with_window(key, |w| w.frame(1.0 / 60.0)).expect("the review window is open");
            }
        }
    }

    fn send_key(rt: &mut Runtime<App>, window: Option<&str>, ev: KeyEvent) {
        match window {
            None => rt.key(ev),
            Some(key) => {
                rt.with_window(key, |w| w.key(ev)).expect("the review window is open");
            }
        }
    }

    fn key_in(rt: &mut Runtime<App>, window: Option<&str>, key: &str) {
        send_key(rt, window, KeyEvent::from(Key::Text(key.into())));
    }

    fn jump_in(rt: &mut Runtime<App>, window: Option<&str>, jump: crate::ui::detail::Jump) {
        match window {
            None => rt.update(|s, tx| crate::ui::detail::go(s, tx, jump)),
            Some(key) => {
                rt.with_window(key, move |w| w.update(move |s, tx| crate::ui::detail::go(s, tx, jump))).expect("the review window is open");
            }
        }
    }

    fn scroll_in(rt: &mut Runtime<App>, window: Option<&str>, id: &str) -> f64 {
        let sk = crate::ui::detail::diff_view::scroll_key(id);
        let read = |w: &Runtime<App>| w.scroll_offset_f64(&sk).unwrap_or_default().1;
        match window {
            None => read(rt),
            Some(key) => rt.with_window(key, |w| read(w)).expect("the review window is open"),
        }
    }

    fn clear_toast(rt: &mut Runtime<App>) {
        rt.update(|s, _| {
            s.store.toast = None;
            let _ = s.store.take_said();
        });
    }

    fn two_commit_windows(streaming: bool) -> (Runtime<App>, String, String) {
        let (mut rt, id, _) = commits_app();
        prefs::update(|p| p.experimental_commits_while_loading = streaming);
        let key = open_window(&mut rt, &id);
        let request = asked(&rt, &id);
        if streaming {
            told(&mut rt, &id, request, list());
            told(&mut rt, &id, request, files_of(0..2));
            told(&mut rt, &id, request, files_of(2..5));
        } else {
            told(&mut rt, &id, request, CommitsRead::List(crate::fixtures::commits(), None));
        }
        frames(&mut rt);
        (rt, id, key)
    }

    fn toggled(mut marks: Vec<usize>, owner: usize) -> Vec<usize> {
        if let Some(at) = marks.iter().position(|&m| m == owner) {
            marks.remove(at);
        } else {
            let at = marks.partition_point(|&m| m < owner);
            marks.insert(at, owner);
        }
        marks
    }

    fn retry_v_marks_clipped(rt: &mut Runtime<App>, window: Option<&str>, id: &str, before: Vec<usize>, label: &str) -> usize {
        let owner = clipped(rt, window, id).expect("a visible clipped commit after one local draw");
        send_key(rt, window, v_key());
        one_frame(rt, window);
        assert!(rt.state.store.toast.is_none(), "{label}: no message");
        assert_eq!(window_marks(rt, id), toggled(before, owner), "{label}: first retry after one local draw toggles the clipped visible commit {owner}");
        owner
    }

    fn queued_v_refuses_then_retry(rt: &mut Runtime<App>, window: Option<&str>, id: &str, label: &str) -> usize {
        let before = window_marks(rt, id);
        clear_toast(rt);
        send_key(rt, window, v_key());
        one_frame(rt, window);
        assert_eq!(window_marks(rt, id), before, "{label}: v refuses while the target has not drawn");
        assert!(rt.state.store.toast.is_none(), "{label}: refusal shows no message");
        retry_v_marks_clipped(rt, window, id, before, label)
    }

    fn press_v_marks_clipped(rt: &mut Runtime<App>, window: Option<&str>, id: &str, label: &str) -> usize {
        let before = window_marks(rt, id);
        let owner = clipped(rt, window, id).expect("a visible clipped commit at input");
        clear_toast(rt);
        send_key(rt, window, v_key());
        one_frame(rt, window);
        assert!(rt.state.store.toast.is_none(), "{label}: no message");
        assert_eq!(window_marks(rt, id), toggled(before, owner), "{label}: v toggles the clipped visible commit {owner} at input");
        owner
    }

    fn landing_commits() -> Vec<crate::data::models::Commit> {
        let mut all = crate::fixtures::commits();
        let mut first = all.remove(0);
        first.set_files(crate::fixtures::filter_files(&["src/landing.rs"]));
        let mut second = all.remove(0);
        second.set_files(Vec::new());
        second.files_read = FilesRead::Whole;
        vec![first, second]
    }

    fn focus_in(rt: &mut Runtime<App>, window: Option<&str>) -> Option<String> {
        let read = |w: &Runtime<App>| w.elements().into_iter().find(|e| e.focused && !e.exiting).map(|e| e.path);
        match window {
            None => read(rt),
            Some(key) => rt.with_window(key, |w| read(w)).expect("the review window is open"),
        }
    }

    fn has_clipped_rows(rt: &mut Runtime<App>, window: Option<&str>, id: &str) -> bool {
        let sk = crate::ui::detail::diff_view::scroll_key(id);
        let read = |w: &Runtime<App>| {
            let els = w.elements();
            let Some(vp) = els.iter().find(|e| !e.exiting && e.key.as_deref() == Some("scroll") && e.path.contains(&sk)).map(|e| e.rect) else {
                return false;
            };
            let (top, bottom) = (vp[1], vp[1] + vp[3]);
            els.iter().any(|e| {
                if e.exiting || !e.path.contains("/rows/") {
                    return false;
                }
                let Some((_, row)) = e.path.split_once("/rows/") else { return false };
                !row.contains('/') && e.key.as_deref().is_some_and(|k| k.starts_with("df")) && e.rect[1] + e.rect[3] > top + 0.5 && e.rect[1] < bottom - 0.5
            })
        };
        match window {
            None => read(rt),
            Some(key) => rt.with_window(key, |w| read(w)).expect("the review window is open"),
        }
    }

    #[test]
    fn two_windows_commits_v_after_open_or_reopen_with_peer_open_refuses_same_frame_then_marks_screen() {
        use crate::ui::detail::Jump;
        let _serial = crate::test_support::serial();
        for streaming in [false, true] {
            for how in ["open-review", "reopen-main", "reopen-review"] {
                let (mut rt, id, key) = if how == "open-review" {
                    let (mut rt, id, _) = commits_app();
                    prefs::update(|p| p.experimental_commits_while_loading = streaming);
                    let request = asked(&rt, &id);
                    if streaming {
                        told(&mut rt, &id, request, list());
                        told(&mut rt, &id, request, files_of(0..2));
                        told(&mut rt, &id, request, files_of(2..5));
                    } else {
                        told(&mut rt, &id, request, CommitsRead::List(crate::fixtures::commits(), None));
                    }
                    frames(&mut rt);
                    let key = key_of(&id);
                    (rt, id, key)
                } else {
                    two_commit_windows(streaming)
                };
                if how == "open-review" {
                    jump_in(&mut rt, None, Jump::Commit(Some(2)));
                    frames(&mut rt);
                    let open_id = id.clone();
                    rt.update(move |s, tx| open(s, tx, &open_id));
                } else {
                    jump_in(&mut rt, None, Jump::Commit(Some(2)));
                    jump_in(&mut rt, Some(&key), Jump::Commit(Some(2)));
                    frames(&mut rt);
                    if how == "reopen-main" {
                        let close_id = id.clone();
                        rt.update(move |s, _| s.store.close_tab(&close_id));
                        frames(&mut rt);
                        let open_id = id.clone();
                        rt.update(move |s, _| s.store.open_tab(&open_id, true));
                    } else {
                        assert!(rt.request_close_window(&key));
                        frames(&mut rt);
                        let open_id = id.clone();
                        rt.update(move |s, tx| open(s, tx, &open_id));
                    }
                }
                let target = if how == "reopen-main" { None } else { Some(key.as_str()) };
                let at = format!("{how} streaming={streaming}");
                let owner = queued_v_refuses_then_retry(&mut rt, target, &id, &at);
                assert_eq!(owner, 0, "{at}: the reopened screen is at the top commit");
            }
        }
    }

    #[test]
    fn two_windows_commits_v_after_peer_fold_or_unfold_marks_only_the_clipped_owner() {
        use crate::ui::detail::Jump;
        let _serial = crate::test_support::serial();
        for streaming in [false, true] {
            for actor_review in [false, true] {
                for unfold in [false, true] {
                    let (mut rt, id, key) = two_commit_windows(streaming);
                    let (actor, reader) = if actor_review { (Some(key.as_str()), None) } else { (None, Some(key.as_str())) };
                    let at = format!("streaming={streaming} actor_review={actor_review} unfold={unfold}");
                    jump_in(&mut rt, reader, Jump::Commit(Some(3)));
                    frames(&mut rt);
                    jump_in(&mut rt, actor, Jump::Commit(Some(0)));
                    frames(&mut rt);
                    send_key(&mut rt, actor, v_key());
                    one_frame(&mut rt, actor);
                    assert_eq!(window_marks(&rt, &id), vec![0], "{at}: the peer marks commit 0");
                    if unfold {
                        jump_in(&mut rt, actor, Jump::Commit(Some(0)));
                        key_in(&mut rt, actor, "l");
                        one_frame(&mut rt, actor);
                    }
                    queued_v_refuses_then_retry(&mut rt, reader, &id, &at);
                }
            }
        }
    }

    #[test]
    fn two_windows_commits_v_after_rows_change_on_consecutive_frames_retries_after_one_draw() {
        use crate::ui::detail::Jump;
        let _serial = crate::test_support::serial();
        for streaming in [false, true] {
            for actor_review in [false, true] {
                let (mut rt, id, key) = two_commit_windows(streaming);
                let (actor, reader) = if actor_review { (Some(key.as_str()), None) } else { (None, Some(key.as_str())) };
                let at = format!("streaming={streaming} actor_review={actor_review}");
                jump_in(&mut rt, reader, Jump::Commit(Some(3)));
                frames(&mut rt);
                jump_in(&mut rt, actor, Jump::Commit(Some(0)));
                frames(&mut rt);
                send_key(&mut rt, actor, v_key());
                one_frame(&mut rt, actor);
                one_frame(&mut rt, reader);
                jump_in(&mut rt, actor, Jump::Commit(Some(0)));
                key_in(&mut rt, actor, "l");
                one_frame(&mut rt, actor);
                queued_v_refuses_then_retry(&mut rt, reader, &id, &at);
            }
        }
    }

    #[test]
    fn two_windows_commits_v_after_peer_mode_change_marks_the_clipped_commit() {
        use crate::ui::detail::Jump;
        let _serial = crate::test_support::serial();
        for streaming in [false, true] {
            for actor_review in [false, true] {
                let (mut rt, id, key) = two_commit_windows(streaming);
                let (actor, reader) = if actor_review { (Some(key.as_str()), None) } else { (None, Some(key.as_str())) };
                let at = format!("streaming={streaming} actor_review={actor_review}");
                jump_in(&mut rt, actor, Jump::Commit(Some(1)));
                frames(&mut rt);
                jump_in(&mut rt, actor, Jump::File(Some(1)));
                frames(&mut rt);
                assert!(!prefs::read(|p| p.commits_mode), "{at}: the peer switched to Files");
                key_in(&mut rt, reader, "l");
                frames(&mut rt);
                clear_toast(&mut rt);
                match actor {
                    None => rt.update(|_, _| prefs::update(|p| p.commits_mode = true)),
                    Some(key) => {
                        rt.with_window(key, |w| w.update(|_, _| prefs::update(|p| p.commits_mode = true))).expect("the review window is open");
                    }
                }
                assert!(prefs::read(|p| p.commits_mode), "{at}: the peer switched to Commits");
                queued_v_refuses_then_retry(&mut rt, reader, &id, &at);
            }
        }
    }

    #[test]
    fn two_windows_commits_v_after_landing_with_the_same_rows_marks_the_clipped_owner() {
        let _serial = crate::test_support::serial();
        let commits = landing_commits();
        let mut waiting = commits.clone();
        for commit in &mut waiting {
            commit.set_files(Vec::new());
            commit.files_read = FilesRead::Waiting;
        }
        for streaming in [false, true] {
            for review in [false, true] {
                let (mut rt, id, _) = commits_app();
                prefs::update(|p| p.experimental_commits_while_loading = streaming);
                let key = open_window(&mut rt, &id);
                let request = asked(&rt, &id);
                if streaming {
                    told(&mut rt, &id, request, CommitsRead::List(waiting.clone(), None));
                    told(&mut rt, &id, request, CommitsRead::Files(commits[..1].to_vec()));
                }
                frames(&mut rt);
                let target = if review { Some(key.as_str()) } else { None };
                let before = streaming.then(|| place_in(&mut rt, target, &id));
                let read = if streaming { CommitsRead::Files(commits[1..].to_vec()) } else { CommitsRead::List(commits.clone(), None) };
                let msg = Msg::Commits { id: id.clone(), request, read };
                rt.update(|s, _| s.store.bg.send(msg));
                one_frame(&mut rt, None);
                if review {
                    one_frame(&mut rt, Some(&key));
                }
                if let Some(before) = before {
                    assert_eq!(place_in(&mut rt, target, &id), before, "streaming={streaming} review={review}: landing below the reader keeps the same rows");
                }
                let at = format!("streaming={streaming} review={review}");
                press_v_marks_clipped(&mut rt, target, &id, &at);
            }
        }
    }

    #[test]
    fn two_windows_commits_v_after_closing_the_peer_marks_the_remaining_screen() {
        use crate::ui::detail::Jump;
        let _serial = crate::test_support::serial();
        for streaming in [false, true] {
            let (mut rt, id, key) = two_commit_windows(streaming);
            jump_in(&mut rt, None, Jump::Commit(Some(2)));
            frames(&mut rt);
            jump_in(&mut rt, Some(&key), Jump::Commit(Some(4)));
            frames(&mut rt);
            let owner = clipped(&mut rt, None, &id).expect("main shows a clipped commit before closing the peer");
            let offset = scroll_in(&mut rt, None, &id);
            assert!(rt.request_close_window(&key));
            assert_eq!(clipped(&mut rt, None, &id), Some(owner), "streaming={streaming}: closing the peer keeps main's screen");
            assert_eq!(scroll_in(&mut rt, None, &id), offset, "streaming={streaming}: closing the peer keeps main's scroll");
            let at = format!("streaming={streaming}");
            let marked = press_v_marks_clipped(&mut rt, None, &id, &at);
            assert_eq!(marked, owner, "{at}: v marks main's screen commit, not the closed peer's");
        }
    }

    #[test]
    fn two_windows_commits_queued_step_and_v_mark_the_clipped_owner() {
        use crate::ui::detail::Jump;
        let _serial = crate::test_support::serial();
        for streaming in [false, true] {
            for scenario in ["reopen", "active"] {
                for review in [false, true] {
                    for step in ["]", "l"] {
                        let (mut rt, id, key) = two_commit_windows(streaming);
                        let target = if review { Some(key.as_str()) } else { None };
                        let at = format!("{scenario} streaming={streaming} review={review} step={step}");
                        if scenario == "reopen" {
                            jump_in(&mut rt, target, Jump::Commit(Some(2)));
                            frames(&mut rt);
                            if review {
                                assert!(rt.request_close_window(&key));
                                frames(&mut rt);
                                let open_id = id.clone();
                                rt.update(move |s, tx| open(s, tx, &open_id));
                            } else {
                                let close_id = id.clone();
                                rt.update(move |s, _| s.store.close_tab(&close_id));
                                frames(&mut rt);
                                let open_id = id.clone();
                                rt.update(move |s, _| s.store.open_tab(&open_id, true));
                            }
                        }
                        key_in(&mut rt, target, step);
                        queued_v_refuses_then_retry(&mut rt, target, &id, &at);
                    }
                }
            }
        }
    }

    #[test]
    fn two_windows_commits_same_row_back_refuses_queued_v_then_marks_clipped_commit() {
        use crate::ui::detail::Jump;
        let _serial = crate::test_support::serial();
        for streaming in [false, true] {
            for review in [false, true] {
                let (mut rt, id, key) = two_commit_windows(streaming);
                let target = if review { Some(key.as_str()) } else { None };
                let at = format!("streaming={streaming} review={review}");
                jump_in(&mut rt, target, Jump::Commit(Some(0)));
                frames(&mut rt);
                let rows = place_in(&mut rt, target, &id).visible;
                assert!(!rows.is_empty(), "{at}: rows are visible before Back");
                jump_in(&mut rt, target, Jump::Commit(Some(0)));
                frames(&mut rt);
                assert_eq!(place_in(&mut rt, target, &id).visible, rows, "{at}: the repeated destination keeps the same rows");
                let before = window_marks(&rt, &id);
                clear_toast(&mut rt);
                send_key(&mut rt, target, KeyEvent { key: Key::Command('['), mods: Mods { cmd: true, ..Default::default() } });
                send_key(&mut rt, target, v_key());
                one_frame(&mut rt, target);
                assert_eq!(window_marks(&rt, &id), before, "{at}: queued v after Back refuses");
                assert!(rt.state.store.toast.is_none(), "{at}: refusal shows no message");
                assert_eq!(place_in(&mut rt, target, &id).visible, rows, "{at}: Back keeps the same visible row keys");
                retry_v_marks_clipped(&mut rt, target, &id, before, &at);
            }
        }
    }

    #[test]
    fn two_windows_commits_consecutive_review_v_marks_and_retries_without_main_frame() {
        let _serial = crate::test_support::serial();
        for streaming in [false, true] {
            let (mut rt, id, key) = two_commit_windows(streaming);
            let review = Some(key.as_str());
            let at = format!("streaming={streaming}");
            let first = clipped(&mut rt, review, &id).expect("review starts on a clipped commit");
            let before = window_marks(&rt, &id);
            clear_toast(&mut rt);
            send_key(&mut rt, review, v_key());
            one_frame(&mut rt, review);
            assert!(rt.state.store.toast.is_none(), "{at}: first review v shows no message");
            assert_eq!(window_marks(&rt, &id), toggled(before, first), "{at}: first review v marks clipped commit {first}");
            let before_second = window_marks(&rt, &id);
            let missing = !has_clipped_rows(&mut rt, review, &id) || clipped(&mut rt, review, &id).is_none();
            if missing {
                let offset = scroll_in(&mut rt, review, &id);
                let focus = focus_in(&mut rt, review);
                clear_toast(&mut rt);
                send_key(&mut rt, review, v_key());
                one_frame(&mut rt, review);
                assert_eq!(window_marks(&rt, &id), before_second, "{at}: second review v refuses while clipped diff is missing or undrawn");
                assert!(rt.state.store.toast.is_none(), "{at}: refusal shows no message");
                assert_eq!(scroll_in(&mut rt, review, &id), offset, "{at}: refusal keeps scroll");
                assert_eq!(focus_in(&mut rt, review), focus, "{at}: refusal keeps focus");
                retry_v_marks_clipped(&mut rt, review, &id, before_second, &at);
            } else {
                let second = clipped(&mut rt, review, &id).expect("a visible clipped commit before the second review v");
                clear_toast(&mut rt);
                send_key(&mut rt, review, v_key());
                one_frame(&mut rt, review);
                assert!(rt.state.store.toast.is_none(), "{at}: second review v shows no message");
                assert_eq!(window_marks(&rt, &id), toggled(before_second, second), "{at}: second review v toggles clipped commit {second}");
            }
        }
    }

    #[test]
    fn two_windows_commits_both_closed_pointer_reopen_review_v_refuses_then_retries() {
        use crate::ui::detail::Jump;
        let _serial = crate::test_support::serial();
        for streaming in [false, true] {
            let (mut rt, id, key) = two_commit_windows(streaming);
            let review = Some(key.as_str());
            jump_in(&mut rt, review, Jump::Commit(Some(2)));
            frames(&mut rt);
            let close_id = id.clone();
            rt.update(move |s, _| s.store.close_tab(&close_id));
            assert!(rt.request_close_window(&key));
            frames(&mut rt);
            let row = format!("rows/{id}");
            let (x, y) = rt.find(&row).expect("the main queue row is on screen");
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            let open_id = id.clone();
            rt.update(move |s, tx| open(s, tx, &open_id));
            let at = format!("both-closed streaming={streaming}");
            let before = window_marks(&rt, &id);
            clear_toast(&mut rt);
            send_key(&mut rt, review, v_key());
            one_frame(&mut rt, review);
            assert_eq!(window_marks(&rt, &id), before, "{at}: immediate review v refuses");
            assert!(rt.state.store.toast.is_none(), "{at}: refusal shows no message");
            retry_v_marks_clipped(&mut rt, review, &id, before, &at);
        }
    }
}
