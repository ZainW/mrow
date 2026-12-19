//! Review windows (experimental, Settings → Experimental → Review windows): one merge request in
//! a window of its own, beside the main one and live off the same store.
//!
//! The rest of the app reads "the selected request" from the store and keeps one palette, one
//! lightbox and one drawn menu. A review window has a `Seat` holding its own, and Rune's turn
//! scope swaps it into `App` for each of that window's turns (its events, its poll, its view) and
//! back out afterwards, so everything written for the main window acts on the window's request
//! unchanged. What a review window can't show (the queue, Ask, Settings) it hands to the main
//! window, which comes forward.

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

/// The main window's key, as Rune names an app's first window.
pub const MAIN: &str = "main";

/// What a review window's key starts with; the request's id follows.
const PREFIX: &str = "review:";

/// A review window as it opens, and the least it shrinks to: the card's bar keeps Approve in
/// reach down to here.
const SIZE: (f32, f32) = (1040.0, 780.0);
const MIN_SIZE: (f32, f32) = (560.0, 420.0);

/// Whether the experiment is on.
pub fn on() -> bool {
    prefs::read(|p| p.experimental_windows)
}

/// What the experiment's switch in Settings says it does, and doesn't yet.
pub fn about() -> String {
    let mut about = keys(
        "Adds Open in New Window (⌥⌘O) to a request’s menu: one review in a window of its own, kept up to date with the main one. The queue, Ask and Settings stay in the main window.",
    );
    if cfg!(target_os = "linux") {
        about.push_str(" On Linux a review window’s pop-up menus don’t open yet.");
    }
    about
}

/// The key of the window showing the request `id`.
pub fn key_of(id: &str) -> String {
    format!("{PREFIX}{id}")
}

/// The request a window keyed `key` shows, when it's a review window.
pub fn request_of(key: &str) -> Option<&str> {
    key.strip_prefix(PREFIX)
}

/// A command as the menu bar, the keyboard and the palette run it.
pub type Run = fn(&mut App, &mut Tx);

/// What a window keeps for itself, where the rest of the app keeps one of each: the request it
/// shows (the selection), what's open over it, and what's timed on its own clock.
///
/// Left out on purpose, shared by every window: what's keyed by request (tabs, drafts, folds,
/// `file_list`'s cursor and filter, `log_finds` beside the store's open logs), which the main
/// window's poll settles; and what's
/// the main window's alone and never touched from a review window's turn (`window_frame`, `rest`).
struct Stage {
    selected: Option<String>,
    popup: Option<popup::Open>,
    /// The panels that hang from the card's buttons. Each is a modal of the window it's in, with
    /// that window's keyboard: one open here closes nothing over there.
    review_panel: Option<String>,
    reviewer_picker: Option<String>,
    reviewer_removing: Option<String>,
    people_filter: rune::TextEdit,
    people_pick: usize,
    lightbox: lightbox::Lightbox,
    palette: palette::Palette,
    /// Find in the review this window shows: its bar is over this window's card.
    find: Option<detail::find::Find>,
    detail_destination: Option<detail::destination::Pending>,
    /// The card under this window's pointer, timed on this window's clock.
    hover: hover::Hover,
    /// The calendar a snooze picks its day from: it's about the window's request, and hangs from
    /// the window's own More button.
    snooze_date: snooze_date::State,
    /// The window's own stack: a toast shows where it was asked for, timed on that window's clock.
    toasts: toasts::Toasts,
    /// Each window has a clock of its own, and what's measured against it.
    now: f64,
    copied: Option<(String, f64)>,
    panes_moving_until: f64,
    // The main window's alone. A review window's are always shut, so its keys are never taken
    // for a sheet's; one opened from it is handed over as its turn ends (`leave`).
    settings_open: bool,
    inbox_open: bool,
    whats_new: Option<whats_new::Tour>,
    insights: Option<insights::Sheet>,
    ask_visible: bool,
}

impl Stage {
    /// A review window's, on the request `id`, with nothing open.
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

    /// Trades places with what `s` holds.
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

/// One open review window, while it isn't its turn.
struct Seat {
    request: String,
    stage: Stage,
    /// Menu-bar picks made while this window was in front, for its next poll.
    runs: Vec<(&'static str, Run)>,
    /// The title last given to the window.
    title: String,
    /// None for a window a scene registered, which Rune opens itself.
    handle: Option<WindowHandle>,
}

/// The review window whose turn it is, its stage swapped into `App`.
struct Turn {
    key: String,
    seat: Seat,
    /// Whether its request was snoozed or muted when the turn began.
    held: bool,
    closed: bool,
}

/// Something a review window asked of the main window.
enum ForMain {
    /// Show this request, in the list it's in.
    Show(String),
    Run(Run),
}

/// The open review windows.
#[derive(Default)]
pub struct Windows {
    /// By key. During a window's turn its seat is in `turn`, holding the main window's stage.
    seats: HashMap<String, Seat>,
    turn: Option<Turn>,
    /// The review window that last took focus, until the main window takes it back. Toasts show
    /// there, and the menu bar's commands are its.
    front: Option<String>,
    for_main: Vec<ForMain>,
    /// The main window comes forward at its next poll.
    raise_main: bool,
}

impl Windows {
    /// Whether the request `id` has a window of its own.
    pub fn shows(&self, id: &str) -> bool {
        let key = key_of(id);
        self.seats.contains_key(&key) || self.turn.as_ref().is_some_and(|t| t.key == key && !t.closed)
    }

    /// How many review windows are open.
    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.seats.len() + self.turn.as_ref().is_some_and(|t| !t.closed) as usize
    }

    /// The request of the review window whose turn it is: None in the main window's.
    pub fn here(&self) -> Option<&str> {
        self.turn.as_ref().map(|t| t.seat.request.as_str())
    }

    /// The title of the review window whose turn it is.
    fn title_here(&self) -> Option<&str> {
        self.turn.as_ref().map(|t| t.seat.title.as_str())
    }

    /// The review window in front, if it's still open.
    fn front(&self) -> Option<&str> {
        self.front.as_deref().filter(|key| self.seats.contains_key(*key) || self.turn.as_ref().is_some_and(|t| t.key == *key))
    }

    /// A review of `id` was submitted and the forge took it: the panel it was sent from closes,
    /// in whichever review window that was. The main window's own is `App::settle_posts`'s.
    pub fn review_landed(&mut self, id: &str) {
        for seat in self.seats.values_mut().filter(|seat| seat.stage.review_panel.as_deref() == Some(id)) {
            seat.stage.review_panel = None;
        }
    }

    /// Whether the window whose turn it is takes what the store says onto its stack of toasts:
    /// the review window in front, which asked for it, or else the main window.
    pub fn hears(&self) -> bool {
        match &self.turn {
            Some(turn) => self.front.as_deref() == Some(turn.key.as_str()),
            None => self.front().is_none(),
        }
    }
}

// MARK: Opening and closing

/// Opens the request `id` in a window of its own, or brings the one it has forward.
pub fn open(s: &mut App, tx: &mut Tx, id: &str) {
    if !on() {
        s.store.show("Turn on Review windows in Settings → Experimental.");
        return;
    }
    let Some(item) = s.store.item(id).cloned() else { return };
    let key = key_of(id);
    // A window that went away without saying so isn't one to bring forward.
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

/// ⌥⌘O: the selected request in a window of its own.
pub fn open_selected(s: &mut App, tx: &mut Tx) {
    if let Some(id) = s.store.selected_id.clone() {
        open(s, tx, &id);
    }
}

/// Gives `item` a seat, and has the store treat it as on screen.
fn seat(s: &mut App, item: &MergeRequest, handle: Option<WindowHandle>) {
    s.store.show_in_window(&item.id);
    s.windows.seats.insert(key_of(&item.id), Seat { request: item.id.clone(), stage: Stage::on(&item.id), runs: Vec::new(), title: title(item), handle });
}

/// A review window of `item` for a scene: registered with Rune as the scene sets up, for
/// `--window <key>` to draw. Returns its key.
pub fn scene(s: &mut App, item: &MergeRequest) -> String {
    seat(s, item, None);
    rune::scene_window(spec(item));
    key_of(&item.id)
}

/// Runs `f` as the review window keyed `key` would in a turn of its own, with its seat in `App`:
/// for a scene to open something in that window (its find, its review panel).
pub fn staged(s: &mut App, key: &str, f: impl FnOnce(&mut App)) {
    enter(s, Some(key));
    f(s);
    leave(s, Some(key));
}

/// Lets go of a window's seat.
fn forget(s: &mut App, key: &str) {
    if let Some(seat) = s.windows.seats.remove(key) {
        s.store.leave_window(&seat.request);
    }
    if s.windows.front.as_deref() == Some(key) {
        s.windows.front = None;
    }
}

/// "harbor/ledger!214 — Page the export by cursor".
fn title(item: &MergeRequest) -> String {
    format!("{} — {}", item.full_reference(), item.title)
}

fn spec(item: &MergeRequest) -> SharedWindowSpec<App> {
    SharedWindowSpec::new(key_of(&item.id), title(item), SIZE, view)
        .min_size(MIN_SIZE)
        // The main window's chrome: the card's header under the traffic lights, and draggable.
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
        // As the main window does: a drawn menu and a hover card go when their window isn't in front.
        popup::dismiss(s, tx);
        hover::dismiss(s);
    }
}

/// Out of sight, a review window isn't where a toast would be read: the main window says them
/// until this one takes focus again.
fn on_visibility(s: &mut App, visible: bool, tx: &mut Tx) {
    if !visible {
        popup::dismiss(s, tx);
        if s.windows.front.as_deref() == tx.window_key() {
            s.windows.front = None;
        }
    }
}

/// The main window took focus or lost it.
pub fn main_focus(s: &mut App, focused: bool) {
    if focused {
        s.windows.front = None;
    }
}

fn on_close(s: &mut App, tx: &mut Tx) {
    let Some(key) = tx.window_key().map(str::to_owned) else { return };
    match &mut s.windows.turn {
        // Its seat is out for the turn: `leave` drops it.
        Some(turn) if turn.key == key => {
            turn.closed = true;
            let request = turn.seat.request.clone();
            s.store.leave_window(&request);
            if s.windows.front.as_deref() == Some(key.as_str()) {
                s.windows.front = None;
            }
        }
        _ => forget(s, &key),
    }
}

// MARK: Turns

/// Before each turn of a window: a review window's stage goes into `App`, so "the selected
/// request" is its own for as long as the turn lasts.
pub fn enter(s: &mut App, key: Option<&str>) {
    // Windows take turns, never two at once: a turn still open keeps the main window's stage.
    if s.windows.seats.is_empty() || s.windows.turn.is_some() {
        return;
    }
    let Some((key, mut seat)) = key.and_then(|key| s.windows.seats.remove_entry(key)) else { return };
    let held = s.store.hold_of(&seat.request).is_some();
    // The seat keeps the main window's until the turn ends.
    seat.stage.swap(s);
    s.windows.turn = Some(Turn { key, seat, held, closed: false });
}

/// After the turn: the main window's stage goes back, and what the turn asked of the main
/// window (another request, a sheet, the chat) is handed over.
pub fn leave(s: &mut App, _: Option<&str>) {
    let Some(Turn { key, mut seat, held, closed }) = s.windows.turn.take() else { return };
    // Now `seat.stage` is the review window's again, as the turn left it.
    seat.stage.swap(s);
    if closed {
        return;
    }
    let stage = &mut seat.stage;
    let left = stage.selected.replace(seat.request.clone());
    // A request snoozed from its own window moved the selection on down the list, as it does in
    // the main window. The main window didn't ask to go anywhere.
    let snoozed = !held && s.store.hold_of(&seat.request).is_some();
    if let Some(other) = left.filter(|other| *other != seat.request && !snoozed) {
        // "Go to !231", a request picked in the palette: the main window shows it.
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
        // The chat is about the request the main window shows.
        s.windows.for_main.push(ForMain::Show(seat.request.clone()));
        s.set_ask_visible(true);
        s.windows.raise_main = true;
    }
    s.windows.seats.insert(key, seat);
}

// MARK: Commands

/// Where a command runs when a review window has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// In the window, on its request.
    Here,
    /// ⌘W closes the window, as it closes a tab in the main one.
    Close,
    /// In the main window, which has the queue, the sidebar, Ask and the sheets; `about` when the
    /// command is about the request, which the main window shows first.
    Main { about: bool },
}

fn place(s: &App, id: &str) -> Place {
    match id {
        "close-tab" => Place::Close,
        // Find searches this window's review where that's on offer (`find::offered`). Where it
        // isn't, it's the list's filter, which only the main window has.
        "find" if !detail::find::offered(s) => Place::Main { about: false },
        // Settings holds the Shortcuts tab too; Insights reads the whole queue.
        "settings" | "whats-new" | "filter" | "close-others" | "mode-0" | "mode-1" | "mode-2" | "mode-3" | "account-0" | "account-1" | "account-all"
        | "sidebar" | "inbox" | "insights" | "next" | "previous" | "next-tab" | "previous-tab" | "mine-all" | "mine-ready" | "mine-needs-you"
        | "mine-waiting" | "mine-draft" => Place::Main { about: false },
        "ask" | "new-chat" | "choose-model" => Place::Main { about: true },
        _ => Place::Here,
    }
}

/// Every request on screen, in whichever window: the selected one, as the main window has it
/// even during a review window's turn, and each with a window of its own. What's kept for these
/// isn't given back while the app rests.
pub fn on_screen(s: &App) -> Vec<&str> {
    let main = match &s.windows.turn {
        Some(turn) => turn.seat.stage.selected.as_deref(),
        None => s.store.selected_id.as_deref(),
    };
    let mut ids: Vec<&str> = main.into_iter().chain(s.store.windowed.iter().map(String::as_str)).collect();
    ids.dedup();
    ids
}

/// Sends the command `id` where it belongs when that isn't here and now; false when the caller
/// should run it. `menu_bar` for a pick from the menu bar, which belongs to the window in front
/// whichever window's turn the pick arrives in.
pub fn route(s: &mut App, tx: &mut Tx, id: &'static str, run: Run, menu_bar: bool) -> bool {
    if let Some(request) = s.windows.here().map(str::to_owned) {
        return match place(s, id) {
            Place::Here => false,
            Place::Close => {
                tx.close_window();
                true
            }
            Place::Main { about } => {
                if about {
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

/// What a command is called in a review window, when that differs.
pub fn command_title(s: &App, id: &str) -> Option<&'static str> {
    (id == "close-tab" && s.windows.here().is_some()).then_some("Close Window")
}

/// Why "Open in New Window" would do nothing now.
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

/// The header's button: this request in the main window, which comes forward.
fn show_in_main(s: &mut App, _: &mut Tx) {
    let Some(request) = s.windows.here().map(str::to_owned) else { return };
    s.windows.for_main.push(ForMain::Show(request));
    s.windows.raise_main = true;
}

// MARK: Polls

/// The main window's share, from its poll: runs what review windows handed it, and comes
/// forward when one asked. True when something changed.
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
    // Closed (it only hides, like Mail's) or behind the review window: either way it shows.
    if raise && !crate::platform::open_window() {
        tx.focus_window(MAIN);
    }
    true
}

/// A review window's poll: the part of the main window's that's about the request on screen and
/// what's timed on this window's clock. The queue and its timers stay with the main window's.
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
    // After everything here that can say something, so it shows in this frame.
    changed |= toasts::poll(s, clock, tx, false);
    changed |= lightbox::follow(s, false);
    changed |= snooze_date::follow(s, tx);
    changed |= super::overlay::follow(s);
    changed |= crate::data::drafts::poll(s, clock, tx);
    let Some(item) = s.store.selected().cloned() else { return changed };
    // The pipeline's jobs load when its overview first shows, and again after each refresh of
    // the queue. Following a running job is the main window's (the store follows one request).
    if s.tab(&item.id) == Tab::Overview && item.pipeline.is_some() && !s.store.jobs.contains_key(&item.id) {
        changed |= s.store.tick_jobs(clock, Some(&item.id)).0;
    }
    // A title edited on the forge, or here.
    let now = title(&item);
    if let Some(turn) = &mut s.windows.turn
        && turn.seat.title != now
    {
        tx.set_title(now.clone());
        turn.seat.title = now;
    }
    changed
}

// MARK: The view

fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = super::is_dark(cx);
    let look = super::look(dark);
    let (p, k) = (&look.p, &*look.k);
    let reduced = cx.is_reduced_motion();
    // This window's tips, as the main window's.
    cx.help_look(look.tips);
    // The window's request, which the turn made the selection. Without both there's nothing
    // of its own to show.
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
    // Under everything else that floats, as in the main window.
    for layer in hover::layers(s, p, k) {
        root = root.child(layer);
    }
    if item.is_some() {
        root = root.children(detail::review_panel(s, p, k).into_iter().flatten());
        root = root.children(manage::picker(s, p, k).into_iter().flatten());
    }
    // Over the panels, as in the main window.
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

/// The strip the window is dragged by: which request this is, Refresh, and the way back to the
/// main window.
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
        // Which request this was, now that the card can't say.
        r = r.child(text(was.to_string()).key("window-title").font(ui(13.0, 400.0)).color(p.tertiary).single_line().truncate().shrink().min_w(0.0));
    }
    r.child(el().grow(1.0).min_w(12.0))
        .child(
            ChromeButton::new("refresh", "Refresh")
                .icon(&I::REFRESH, 14.0)
                .keys(actions::keys_for("refresh"))
                .spinning(s.store.is_loading)
                .enabled(!s.store.is_loading)
                .build(p)
                .on_press(actions::refresh),
        )
        .child(ChromeButton::new("show-in-main", "Show in Main Window").icon(&I::SIDEBAR, 15.0).enabled(item.is_some()).build(p).on_press(show_in_main))
}

/// The card of a window whose request has left every list: what happened, and the way out.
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
    use crate::data::forge::QueueResult;
    use crate::data::prefs::Prefs;
    use crate::data::snooze::Hold;
    use crate::data::store::{Loadable, QueueMode, Store};

    /// A frame of every window, a few times over: a change in one wakes the others.
    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
            let keys: Vec<String> = rt.shared_window_keys().into_iter().map(str::to_owned).collect();
            for key in keys {
                rt.with_window(&key, |w| w.frame(1.0 / 60.0));
            }
        }
    }

    /// The app as `main` builds it on the fictional queue, with the experiment on or off.
    fn app(on: bool) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs { experimental_windows: on, ..Prefs::default() }));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_to_review(s));
        frames(&mut rt);
        rt
    }

    /// The request the main window opens on, and two others in its list.
    fn requests(rt: &Runtime<App>) -> (String, String, String) {
        let items = rt.state.store.visible_items();
        (items[0].id.clone(), items[1].id.clone(), items[2].id.clone())
    }

    /// Puts the changes of the request `id` on screen at a commit, as an approval needs them.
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

    /// A key with Ctrl (and Alt), as the commands' chords are off macOS, typed in `window`.
    fn chord(rt: &mut Runtime<App>, window: &str, key: &str, alt: bool) {
        let ev = KeyEvent { key: Key::Text(key.into()), mods: Mods { ctrl: true, alt, ..Default::default() } };
        rt.with_window(window, |w| w.key(ev)).expect("the window is open");
        frames(rt);
    }

    fn drawn(rt: &mut Runtime<App>, window: &str, key: &str) -> bool {
        rt.with_window(window, |w| w.find(key).is_some()).expect("the window is open")
    }

    /// Frames until the action under way has its answer, which comes from another thread.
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

        // In the review window: its own Refresh, in the same look, with the command's keys.
        let at = rt.with_window(&key, |w| w.find("refresh")).flatten().expect("the window's Refresh");
        rt.with_window(&key, |w| w.pointer_move(at.0, at.1));
        wait(&mut rt, &key);
        assert_eq!(tip(&mut rt, &key), Some(format!("Refresh {refresh}")));
        assert_eq!(rt.help_tooltip(), None, "and none in the main window");
        let look = |dark: bool| crate::ui::look(dark).tips;
        assert!(rt.with_window(&key, |w| w.core().help_look() == look(true)).unwrap_or(false), "the window draws tips in Mrow's look");

        // Then the main window's, once the pointer has left the other.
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
        // It draws its own request, not the main window's.
        let title = rt.state.store.item(&second).unwrap().title.clone();
        assert!(says(&mut rt, &key, &title));
        assert!(drawn(&mut rt, &key, "review") && !drawn(&mut rt, &key, "sidebar-slot"), "the review, without the sidebar");
        assert_eq!(rt.with_window(&key, |w| w.window_title().map(str::to_owned)).flatten(), Some(super::title(rt.state.store.item(&second).unwrap())));

        // Asked for again, the same window comes forward.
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
        // Ctrl+Alt+2: the Changes tab.
        chord(&mut rt, &key, "2", true);
        assert_eq!(rt.state.tab(&second), Tab::Changes);
        assert_eq!(rt.state.tab(&first), Tab::Overview, "the main window's review stays on its tab");
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(first.as_str()));
        // And the main window's keys still act on the main window's.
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
        // Ctrl+W closes the window, where in the main one it closes a tab.
        chord(&mut rt, &key, "w", false);
        assert!(keys_of(&rt).is_empty());
        assert_eq!(rt.state.windows.count(), 0);
        assert!(rt.state.store.windowed.is_empty());
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(first.as_str()), "the main window's review is still open");

        // The window's own close button, and then it opens again.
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
        // Ctrl+2: the Reviewed list.
        chord(&mut rt, &key, "2", false);
        assert_eq!(rt.state.store.mode, QueueMode::Reviewed);
        assert_eq!(rt.focused_window_key(), Some(MAIN), "which comes forward");
        // Ctrl+, : Settings, a sheet of the main window's.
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

        // Snoozed from its window, a request moves the selection down the list there. That isn't
        // the main window asking to go anywhere.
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

        // Merged and dropped from the queue.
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
        // Ctrl+Shift+C in the window: Copy Link, which says so.
        let ev = KeyEvent { key: Key::Text("C".into()), mods: Mods { ctrl: true, shift: true, ..Default::default() } };
        rt.with_window(&key, |w| w.key(ev));
        frames(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some("Copied link"));
        assert!(says(&mut rt, &key, "Copied link"), "on the window's own stack");
        assert!(rt.state.toasts.is_empty() && !main_says(&rt, "Copied link"), "and not the main window's");
        // Back in the main window, what's said next is there, and the window's toast stays its own.
        rt.window_focus(true);
        rt.update(|s, _| s.store.show("Marked as read"));
        frames(&mut rt);
        assert!(main_says(&rt, "Marked as read") && !says(&mut rt, &key, "Marked as read"));
        assert!(says(&mut rt, &key, "Copied link") && !main_says(&rt, "Copied link"));
        // A window out of sight hands the saying back to the main one.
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
        // The pick lands in the main window's turn; the review window in front runs it.
        let changes = run(&rt.state, "go-changes");
        rt.update(|s, tx| assert!(route(s, tx, "go-changes", changes, true)));
        frames(&mut rt);
        assert_eq!(rt.state.tab(&second), Tab::Changes);
        assert_eq!(rt.state.tab(&first), Tab::Overview);
        // With the main window in front it's the main window's, and from the keyboard always.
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
        // The same request in both: the main window's selection, and a window of its own.
        let id = second.clone();
        rt.update(|s, _| {
            s.store.select(Some(id.clone()));
            s.store.discussions.insert(id.clone(), Loadable::Loaded(Default::default()));
            read(s, &id);
        });
        let key = open_window(&mut rt, &second);
        assert!(rt.find("approve").is_some() && drawn(&mut rt, &key, "approve"));
        // Ctrl+Shift+A in the window: approved, once the forge (here, the test) says so.
        rt.update(|s, _| s.store.answer = Some(Ok(())));
        let ev = KeyEvent { key: Key::Text("A".into()), mods: Mods { ctrl: true, shift: true, ..Default::default() } };
        rt.with_window(&key, |w| w.key(ev));
        land(&mut rt);
        assert!(rt.find("revoke").is_some(), "the main window's bar offers to revoke it");
        assert!(drawn(&mut rt, &key, "revoke"));

        // A comment posted from the main window is in the window's conversation.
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
        // The desktop's host answers a menu it can't show with nothing, at once. A headless run
        // has no host, so the test answers as it does.
        rt.with_window(&key, |w| w.cancel_popups());
        frames(&mut rt);
        assert!(rt.state.popup.is_none() && !drawn(&mut rt, &key, "popup-menu-menu"));
        assert!(rt.state.store.toast.as_deref().is_some_and(|t| t.contains("palette")), "{:?}", rt.state.store.toast);
        // The main window's own menus open and close as ever, without a word.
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
        // Open in New Window is in Settings → Shortcuts like any command, with its own keys.
        let listed = actions::bindings(&rt.state).into_iter().find(|b| b.id == "open-window").expect("in the Shortcuts list");
        assert_eq!(listed.title, "Open in New Window");
        assert_eq!(listed.keys, rune::Shortcut::parse_on("ctrl+alt+o", rune::KeyPlatform::current()).ok());
        // Given other keys, those open the window and the old ones don't.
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

        // A command's own keys moved: the new ones act on the window's request from its window.
        let keys = rune::Shortcut::parse_on("ctrl+alt+9", rune::KeyPlatform::current()).unwrap();
        actions::rebind(&rt.state, "go-changes", Some(&keys)).unwrap();
        chord(&mut rt, &key, "2", true);
        assert_eq!(rt.state.tab(&second), Tab::Overview, "the keys it came with are no longer its");
        chord(&mut rt, &key, "9", true);
        assert_eq!(rt.state.tab(&second), Tab::Changes);
        assert_eq!(rt.state.tab(&first), Tab::Overview);
        // And a main-window command's new keys still take it to the main window.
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
        // Insights reads the queue: asked for from a review window, the main window shows it.
        let (id, insights) = run(&rt.state, "insights");
        rt.with_window(&key, |w| w.update(|s, tx| actions::dispatch(s, tx, id, insights)));
        frames(&mut rt);
        assert!(rt.state.insights.is_some() && crate::ui::insights::is_open(&rt.state));
        assert_eq!(rt.focused_window_key(), Some(MAIN));
        // With it open there, the review window's keys are still its own.
        chord(&mut rt, &key, "2", true);
        assert_eq!(rt.state.tab(&second), Tab::Changes);
        rt.update(|s, _| s.insights = None);

        // The calendar is about the window's request: it opens in that window, and a day picked
        // there snoozes that request and leaves the main window's where it was.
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
        // The main window has its own review panel open, on its own request.
        rt.update(|s, tx| actions::review(s, tx));
        frames(&mut rt);
        assert_eq!(rt.state.review_panel.as_deref(), Some(first.as_str()));
        assert!(rt.find("review-panel").is_some());

        // Ctrl+Shift+R in the review window opens that window's, and closes nothing here.
        let key = open_window(&mut rt, &second);
        let review = KeyEvent { key: Key::Text("R".into()), mods: Mods { ctrl: true, shift: true, ..Default::default() } };
        rt.with_window(&key, |w| w.key(review.clone()));
        frames(&mut rt);
        assert!(drawn(&mut rt, &key, "review-panel"));
        let focus = |rt: &mut Runtime<App>| rt.with_window(&key, |w| w.presented_focus_key().map(str::to_owned)).flatten();
        assert!(focus(&mut rt).is_some(), "the keyboard is in the panel");
        assert_eq!(rt.state.review_panel.as_deref(), Some(first.as_str()), "the main window's is still its own");
        assert!(rt.find("review-panel").is_some());

        // Escape there closes it there, hands the keyboard back to its button (which holds it only
        // with the system's keyboard navigation on), and leaves the main window's panel open.
        rt.with_window(&key, |w| w.key(KeyEvent::from(Key::Escape)));
        frames(&mut rt);
        assert!(!drawn(&mut rt, &key, "review-panel"));
        let left = focus(&mut rt);
        assert!(left.as_deref().is_none_or(|at| at.ends_with("review-button")), "{left:?}");
        assert_eq!(rt.state.review_panel.as_deref(), Some(first.as_str()));
        assert!(rt.find("review-panel").is_some());

        // A press outside it closes it too, again only there.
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

        // And Escape in the main window closes the main window's, not the review window's.
        rt.with_window(&key, |w| w.key(review));
        frames(&mut rt);
        rt.key(KeyEvent::from(Key::Escape));
        frames(&mut rt);
        assert!(rt.state.review_panel.is_none() && rt.find("review-panel").is_none());
        assert!(drawn(&mut rt, &key, "review-panel"));

        // A review sent from the window's panel closes that panel once the forge takes it.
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
        // Each window with its own review panel open, on its own request.
        rt.update(|s, tx| actions::review(s, tx));
        let key = open_window(&mut rt, &second);
        let review = KeyEvent { key: Key::Text("R".into()), mods: Mods { ctrl: true, shift: true, ..Default::default() } };
        rt.with_window(&key, |w| w.key(review));
        frames(&mut rt);
        assert!(drawn(&mut rt, &key, "review-panel") && rt.find("review-panel").is_some());

        // The window's request is merged on the forge: there's no review left to finish there.
        let merged = second.clone();
        rt.update(|s, _| s.store.accounts.values_mut().flat_map(|a| a.open.iter_mut()).filter(|m| m.id == merged).for_each(|m| m.state = "merged".into()));
        frames(&mut rt);
        assert!(!drawn(&mut rt, &key, "review-panel"));
        // Escape in that window is its card's again: it takes back a comment's Delete.
        let asked = second.clone();
        rt.update(|s, _| s.confirm_delete = Some((asked, "t1".into(), 7)));
        rt.with_window(&key, |w| w.key(KeyEvent::from(Key::Escape)));
        frames(&mut rt);
        assert_eq!(rt.state.confirm_delete, None, "Escape reaches the window's card");
        assert_eq!(rt.state.windows.seats[&key].stage.review_panel, None, "its panel closed, not waiting out of sight");
        assert_eq!(rt.state.review_panel.as_deref(), Some(first.as_str()), "the main window's is on another request, and stays");
    }

    #[test]
    fn at_rest_a_request_in_a_window_keeps_its_colours() {
        use crate::ui::{diff, rest};
        let _serial = crate::test_support::serial();
        diff::forget_all_but(&Default::default(), &[]);
        let mut rt = app(true);
        let (first, second, _) = requests(&rt);
        // The first request's changes in a window of its own; the main window on another's.
        rt.update(|s, _| {
            s.detail_tabs.insert(first.clone(), Tab::Changes);
            s.store.diffs.insert(second.clone(), Loadable::Loaded(std::rc::Rc::new(crate::fixtures::big_diff(3, 40))));
            s.store.select(Some(second.clone()));
            s.pending_jump = Some(crate::ui::detail::Jump::Tab(Tab::Changes));
        });
        let key = open_window(&mut rt, &first);
        frames(&mut rt);
        let own = |s: &App, id: &str| -> usize {
            let files = s.store.diffs.get(id).and_then(Loadable::value).expect("its changes");
            files.iter().filter(|f| diff::is_kept(f)).count()
        };
        assert!(own(&rt.state, &first) > 0 && own(&rt.state, &second) > 0, "both were coloured as they were drawn");
        let (in_window, in_main) = (own(&rt.state, &first), own(&rt.state, &second));

        rt.update(|s, tx| assert!(!rest::rest(s, tx)));
        assert_eq!((own(&rt.state, &first), own(&rt.state, &second)), (in_window, in_main), "both are on screen");
        // During the review window's own turn too, the main window's request is still on screen.
        rt.with_window(&key, |w| {
            w.update(|s, _| {
                rest::trim(s);
            })
        });
        assert_eq!((own(&rt.state, &first), own(&rt.state, &second)), (in_window, in_main));

        // Its window closed, it's off screen like any other.
        assert!(rt.request_close_window(&key));
        frames(&mut rt);
        rt.update(|s, tx| {
            rest::rest(s, tx);
        });
        assert_eq!((own(&rt.state, &first), own(&rt.state, &second)), (0, in_main));
    }

    #[test]
    fn a_review_window_never_moves_the_frame_the_main_window_reopens_at() {
        let _serial = crate::test_support::serial();
        let mut rt = app(true);
        let (_, second, _) = requests(&rt);
        let key = open_window(&mut rt, &second);
        let at = |x: i32| rune::WindowPlacement { position: (x, 80), content_position: (x, 80), content_size: (2080, 1560), scale: 2.0, ..Default::default() };
        // However the event reaches the app, a review window's placement isn't kept.
        rt.with_window(&key, |w| w.update(|s, tx| assert!(!crate::window_moved(s, at(900), tx))));
        rt.update(|s, _| s.window_frame.save());
        assert_eq!(prefs::read(|p| p.window_frame), None);
        // The main window's is.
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
        // The second request's description has a diagram.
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

    /// A refresh that brings the same queue back.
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

        // Its window closed, it's like any other.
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
        // The first request's changes in a window of its own; the main window on the second.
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

        // The main window's own find is another one, on its own review.
        rt.key(find.clone());
        frames(&mut rt);
        assert!(rt.state.find.is_some() && rt.find("find-bar").is_some());
        assert!(rt.state.find.as_ref().is_some_and(|find| find.query.text.is_empty()));
        // Escape in the window closes the window's.
        rt.with_window(&key, |w| w.key(KeyEvent::from(Key::Escape)));
        frames(&mut rt);
        assert!(!drawn(&mut rt, &key, "find-bar"));
        assert!(rt.state.find.is_some() && rt.find("find-bar").is_some());

        // With the experiment off, Find is the list's filter, which the main window has.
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
        // The same request in both windows, so the same picture is in both.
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
        // And the other way round.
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
            assert_eq!(place(s, id), Place::Main { about: false }, "{id}");
        }
        for id in ["ask", "new-chat", "choose-model"] {
            assert_eq!(place(s, id), Place::Main { about: true }, "{id}");
        }
        assert_eq!(place(s, "close-tab"), Place::Close);
        // Find stays where there's a review to search.
        prefs::update(|p| p.experimental_find = true);
        assert_eq!(place(s, "find"), Place::Here);
        assert_eq!(place(s, "filter"), Place::Main { about: false });
        assert_eq!(request_of(&key_of("gitlab:fieldnotes/ledger!214")), Some("gitlab:fieldnotes/ledger!214"));
        assert_eq!(request_of(MAIN), None);
    }
}
