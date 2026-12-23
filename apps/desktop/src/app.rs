//! The window's state: the review store plus everything the interface keeps for itself (which
//! panels are open, drafts, collapsed files).

use std::collections::{HashMap, HashSet};

use rune::TextEdit;

use crate::data::ask::proposals::Proposal;
use crate::data::diff::DiffLine;
use crate::data::models::{Discussion, FileDiff, MergeRequest, Note, Verdict};
use crate::data::prefs;
use crate::data::store::{Loadable, Store, Written};

/// How long, in seconds, a pane takes to open or close (`ui::motion::DISCLOSURE`, with room
/// for the spring to settle).
const PANE_MOTION: f64 = 0.4;

/// A merge (or a close) the next step asks about before doing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// This merge request alone.
    Merge,
    /// This one now, then each part stacked on it once it's ready.
    Stack,
    /// Closing it without merging.
    Close,
    /// Marking a draft ready, which asks the default reviewer too.
    Ready,
}

/// Said when a box's send landed and the box had been typed in since: what went is what it held
/// when it was sent, and the rest is still there.
pub const TYPED_SINCE: &str = "What you typed after sending is still in the box.";

/// Where a comment being written goes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DraftKey {
    /// A new comment on the merge request.
    Comment(String),
    /// A reply in a thread: (merge request, thread).
    Reply(String, String),
    /// A comment on a diff line: (merge request, file id, line index).
    Line(String, String, usize),
    /// A pending comment of mine being edited: (merge request, note id).
    Edit(String, i64),
    /// The summary of the review I'm submitting.
    Summary(String),
    /// A posted comment of mine being edited: (merge request, thread, note id).
    Revise(String, String, i64),
    /// A comment on a line the diff leaves out, shown from the file: (merge request, file id,
    /// its line number on the new side).
    Context(String, String, i64),
}

impl DraftKey {
    /// The merge request it's written on.
    pub fn item(&self) -> &str {
        match self {
            DraftKey::Comment(id)
            | DraftKey::Reply(id, _)
            | DraftKey::Line(id, ..)
            | DraftKey::Edit(id, _)
            | DraftKey::Summary(id)
            | DraftKey::Revise(id, ..)
            | DraftKey::Context(id, ..) => id,
        }
    }
}

pub struct App {
    pub store: Store,
    pub sidebar_visible: bool,
    pub settings_open: bool,
    /// Settings → Shortcuts (experimental): the recorders, and Reset All's second press.
    pub shortcuts: crate::ui::settings::shortcuts::State,
    /// The settings tab showing.
    pub settings_tab: crate::ui::settings::Tab,
    /// The inbox's popover, under the bell.
    pub inbox_open: bool,
    pub filter: TextEdit,
    /// The tab each merge request was last left on, for this session.
    pub detail_tabs: HashMap<String, crate::ui::detail::Tab>,
    /// Where the reader is in each merge request's changes, for J and K.
    pub spies: HashMap<String, crate::ui::detail::Spy>,
    pub review_history: crate::ui::detail::history::State,
    /// A tab, or a place on one, to go to on the next frame, for callers without a `Tx` (scenes).
    pub pending_jump: Option<crate::ui::detail::Jump>,
    pub detail_destination: Option<crate::ui::detail::destination::Pending>,
    pub sidebar_width: f32,
    /// Whether the window is narrower than `ui::COMPACT_BELOW`, set each time its view is built:
    /// the sidebar then shows at no more than `ui::COMPACT_SIDEBAR` (`App::sidebar_shown`), and
    /// `sidebar_width` stays the width chosen for wide windows.
    pub compact: std::cell::Cell<bool>,
    /// How wide the card is, set each time it's built; no limit before it's first laid out. A
    /// sliver of one (`detail::sliver`) leaves its bar's More to the window's own More menu, and
    /// the Changes tab's toolbar takes the quick filter's chips while they fit on it.
    pub card_width: std::cell::Cell<f32>,
    /// The width a compact window's sidebar was dragged to, if any; `sidebar_width` stays the
    /// width chosen for wide windows. Cleared when the window changes layouts.
    pub compact_sidebar_width: std::cell::Cell<Option<f32>>,
    /// How wide the window is, set each time its view is built; nothing before the first. With
    /// Ask open, it's what says whether the review's card has its floor (`App::fit`).
    pub window_width: std::cell::Cell<f32>,
    /// The width Ask was dragged to while the window has no room for the width chosen, if any;
    /// `ask_width` stays the one chosen. Cleared when the window has room for it again.
    pub squeezed_ask_width: std::cell::Cell<Option<f32>>,
    /// Whether the sidebar was held to its compact width, and Ask drawn narrower than chosen,
    /// the last time the view was built: a change of either lets go of the width dragged to.
    pub fitted: std::cell::Cell<(bool, bool)>,
    /// The drags on the sidebar's divider and Ask's.
    pub grips: crate::ui::panes::Grips,
    /// Files folded away, as "merge request id|file id".
    pub collapsed: HashSet<String>,
    /// Folders of the Changes tab's file list opened or closed by hand, as "merge request id|path",
    /// open or not. The others are as the list's length decides (`FileTree::opens`).
    pub folders: HashMap<String, bool>,
    /// Threads under the Changes tab's lines folded or opened by hand, as "merge request id|thread
    /// id", true when open. The others are as `threads::starts_open` says. Kept while the app runs.
    pub thread_folds: HashMap<String, bool>,
    /// Counts the changes to `thread_folds`, for the list's height estimates.
    pub thread_folds_version: u64,
    /// Where the keyboard is in that list, and what the experimental filter narrows it to.
    pub file_list: crate::ui::detail::files::State,
    pub drafts: HashMap<DraftKey, TextEdit>,
    /// Keeps the drafts on disk so unsent comments survive quitting.
    pub drafts_save: crate::data::drafts::Saver,
    /// The diff line with its comment box open.
    pub line_comment: Option<DraftKey>,
    /// Experimental: the lines picked for one comment on several, and the gesture picking them.
    pub line_range: crate::ui::detail::ranges::State,
    /// Experimental: the Changes tab's diffs as rune-kit's diff view keeps them, by request.
    pub kit_diff: crate::ui::detail::kit_diff::State,
    /// In a split diff, whether the old column was last selected in: the one Select All copies.
    pub selecting_old_side: bool,
    /// The column of the split diff's code under the press now being handled, until its pane
    /// says whether the press was in view.
    pub pressed_column: Option<bool>,
    /// Threads with their reply box open: "merge request id|thread id".
    pub replying: HashSet<String>,
    /// The pending comment open for editing, as a `DraftKey::Edit`.
    pub editing: Option<DraftKey>,
    /// A posted comment of mine waiting on a second press to delete: (merge request, thread,
    /// note id). Deleting can't be taken back.
    pub confirm_delete: Option<(String, String, i64)>,
    /// The merge request whose review panel is open, under the bar's review button.
    pub review_panel: Option<String>,
    /// What was posted and is waiting on its ticket, so the draft clears only when it lands.
    pub posting: HashMap<u64, DraftKey>,
    /// What each of those boxes held when it was sent. A box stays editable while its send is
    /// on its way, so by the time the send lands it may hold more: `take_sent`.
    sent: HashMap<u64, String>,
    /// A copy button's "copied" check, and when it goes back.
    pub copied: Option<(String, f64)>,
    /// `--bench`'s driver, which changes something every frame.
    pub bench: Option<crate::bench::Driver>,
    /// When the queue next refreshes on its own, on the frame clock.
    pub next_refresh: f64,
    pub now: f64,
    /// Until when, on the frame clock, the card's contents follow a pane opening or closing
    /// beside them instead of landing at their new width at once.
    pub panes_moving_until: f64,
    /// The header's tab strip's drag, while tabs reorder by dragging (experimental).
    pub tab_drag: rune_kit::shell::TabDragState,
    /// Until when, on the frame clock, a dropped tab is settling into its place.
    pub tabs_settle_until: f64,
    /// The last badge put on the Dock icon.
    pub badge: Option<usize>,
    pub settings: SettingsDraft,
    /// Whether an account setting changed while the sheet was open.
    pub settings_dirty: bool,
    pub images: crate::ui::images::Images,
    /// `<details>` sections opened or closed, by document and position.
    pub details: HashMap<String, bool>,
    /// Long or generated files whose lines were asked for: "merge request id|file id".
    pub expanded_large: HashSet<String>,
    pub expanded_exports: HashSet<String>,
    /// Files the Changes tab's quick filter hides that a jump went to, shown until a chip changes.
    pub revealed: crate::data::file_category::Revealed,
    /// Viewed or skipped commits whose files were asked for: "merge request id|sha".
    pub commits_open: HashSet<String>,
    /// Merge requests whose viewed files were folded when their changes first arrived.
    pub folded_viewed: HashSet<String>,
    /// Whether the first poll ran (and started the first refresh).
    pub started: bool,
    /// The request of a banner clicked before the first poll, which opens it.
    pub launch_click: Option<String>,
    /// "Ask": its chats, and the panel beside the card.
    pub ask: crate::data::ask::AskStore,
    pub ask_visible: bool,
    pub ask_width: f32,
    /// Activity lines opened to their steps, and long thoughts shown whole: "chat|entry id".
    pub ask_open: HashSet<String>,
    /// Comments the agent drafted, by `Proposal::key`: the text as edited in the chat, whether
    /// its editor is open, and where its posting stands (posted ones are kept in settings).
    pub proposal_edits: HashMap<String, TextEdit>,
    pub proposal_editing: HashSet<String>,
    pub proposal_states: HashMap<String, ProposalState>,
    /// Drafted comments being posted, by the store's ticket.
    /// A drafted comment on its way to the forge: its key, and whether it joins my review.
    proposal_tickets: HashMap<u64, (String, bool)>,
    pub updater: crate::data::update::Updater,
    /// A merge waiting on a second press, by merge request: merging can't be taken back.
    pub confirm: Option<(String, Confirm)>,
    /// When the queue is next refreshed for a stack that's being merged, on the app clock.
    pub walk_refresh: f64,
    /// The merge request whose reviewer picker is open, under its Reviewers button.
    pub reviewer_picker: Option<String>,
    /// The reviewer the picker was asked to take off, waiting for a second press.
    pub reviewer_removing: Option<String>,
    /// The picker's search, and the person in its list the keyboard is on.
    pub people_filter: TextEdit,
    pub people_pick: usize,
    /// The title and description of one of my requests, open for editing.
    pub request_edit: Option<RequestEdit>,
    discarded_request_edit: RequestEdit,
    /// The command palette (⇧⌘P).
    pub palette: crate::ui::palette::Palette,
    /// The pop-up menu the window is drawing, where the platform has none of its own.
    pub popup: Option<crate::ui::popup::Open>,
    /// The "What's new" sheet, while it's open.
    pub whats_new: Option<crate::ui::whats_new::Tour>,
    /// Pictures and diagrams opened large.
    pub lightbox: crate::ui::lightbox::Lightbox,
    /// The short messages over the window's foot, which the store says and the window stacks.
    pub toasts: crate::ui::toasts::Toasts,
    /// The experimental calendar of the snooze menus' Pick a Date…, while it's open.
    pub snooze_date: crate::ui::snooze_date::State,
    /// The experimental searches open in job logs.
    pub log_finds: crate::ui::pipeline::Finds,
    /// The experimental Insights sheet, while it's open.
    pub insights: Option<crate::ui::insights::Sheet>,
    /// The window's frame while it moves, saved once it settles.
    pub window_frame: crate::data::window_frame::Moving,
    /// The request last on screen, to give back what was kept for a large one as it's left.
    pub rest: crate::ui::rest::Watch,
    /// Find in the open review (experimental), while its bar is open.
    pub find: Option<crate::ui::detail::find::Find>,
    /// The experimental hover card: what it hangs from, and its timer.
    pub hover: crate::ui::hover::Hover,
    /// Requests open in windows of their own (experimental).
    pub windows: crate::ui::windows::Windows,
    /// The header button whose tip is held open, by key: how a scene shows one.
    pub tip_held: Option<&'static str>,
    /// Where each changed picture's divider and opacity were left (experimental).
    pub picture_views: crate::ui::detail::image_diff::Views,
}

/// A request of mine being edited on its overview. While it saves the page shows the new text;
/// if the forge refuses, the editor opens again with what was typed.
pub struct RequestEdit {
    pub id: String,
    /// The title without a GitLab draft's prefix, which goes back on when it's saved.
    pub title: TextEdit,
    pub description: TextEdit,
    /// Both as they stood when the editor opened: what's sent is what I changed from these.
    pub from: Written,
    /// The store's ticket while it saves.
    pub saving: Option<u64>,
}

impl RequestEdit {
    fn blank() -> Self {
        Self { id: String::new(), title: TextEdit::new(""), description: TextEdit::new(""), from: Written::default(), saving: None }
    }
}

/// Where a comment the agent drafted stands. Nothing posts until the user clicks Post.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProposalState {
    Posting,
    Posted,
    /// Being added to my pending review, and once it is there.
    Holding,
    Held,
    Failed,
}

/// Where a drafted comment will go once it's approved.
pub enum ProposalTarget {
    Line(FileDiff, DiffLine),
    /// Its line, once the diff has loaded.
    Waiting,
    /// The merge request itself; `missed` is the file and line it named when the diff doesn't
    /// have them (or it named a file and no line).
    Whole {
        missed: Option<(String, Option<i64>)>,
    },
}

/// The settings sheet's text fields, applied as they change.
pub struct SettingsDraft {
    pub glab_path: TextEdit,
    pub hostname: TextEdit,
    pub gh_path: TextEdit,
    pub github_host: TextEdit,
    /// What's being typed into Done's days; the setting itself is the value it shows.
    pub done_days: rune_kit::NumberFieldState,
}

impl SettingsDraft {
    pub fn load() -> SettingsDraft {
        let p = prefs::get();
        SettingsDraft {
            glab_path: TextEdit::new(p.glab_path),
            hostname: TextEdit::new(p.hostname),
            gh_path: TextEdit::new(p.gh_path),
            github_host: TextEdit::new(p.github_host),
            done_days: rune_kit::NumberFieldState::new(Some(p.done_days as f64)),
        }
    }
}

impl Default for App {
    fn default() -> Self {
        let p = prefs::get();
        let mut drafts = HashMap::new();
        let drafts_save = crate::data::drafts::Saver::open(&mut drafts);
        App {
            store: Store::default(),
            sidebar_visible: p.sidebar_visible,
            settings_open: false,
            settings_tab: Default::default(),
            shortcuts: Default::default(),
            inbox_open: false,
            filter: TextEdit::new(""),
            detail_tabs: HashMap::new(),
            spies: HashMap::new(),
            review_history: Default::default(),
            pending_jump: None,
            detail_destination: None,
            sidebar_width: p.sidebar_width as f32,
            compact: std::cell::Cell::new(false),
            card_width: std::cell::Cell::new(f32::INFINITY),
            compact_sidebar_width: std::cell::Cell::new(None),
            window_width: std::cell::Cell::new(0.0),
            squeezed_ask_width: std::cell::Cell::new(None),
            fitted: std::cell::Cell::new((false, false)),
            grips: Default::default(),
            collapsed: HashSet::new(),
            folders: HashMap::new(),
            thread_folds: HashMap::new(),
            thread_folds_version: 0,
            file_list: Default::default(),
            drafts,
            drafts_save,
            line_comment: None,
            line_range: Default::default(),
            kit_diff: Default::default(),
            selecting_old_side: false,
            pressed_column: None,
            replying: HashSet::new(),
            editing: None,
            confirm_delete: None,
            review_panel: None,
            posting: HashMap::new(),
            sent: HashMap::new(),
            copied: None,
            bench: None,
            next_refresh: 0.0,
            now: 0.0,
            panes_moving_until: 0.0,
            tab_drag: rune_kit::shell::TabDragState::new(),
            tabs_settle_until: 0.0,
            badge: None,
            settings: SettingsDraft::load(),
            settings_dirty: false,
            images: Default::default(),
            details: HashMap::new(),
            expanded_large: HashSet::new(),
            expanded_exports: HashSet::new(),
            revealed: Default::default(),
            commits_open: HashSet::new(),
            folded_viewed: HashSet::new(),
            started: false,
            launch_click: None,
            ask: Default::default(),
            ask_visible: p.ask_visible,
            ask_width: p.ask_width as f32,
            ask_open: HashSet::new(),
            proposal_edits: HashMap::new(),
            proposal_editing: HashSet::new(),
            proposal_states: p.ask_posted.iter().map(|k| (k.clone(), ProposalState::Posted)).collect(),
            proposal_tickets: HashMap::new(),
            updater: Default::default(),
            confirm: None,
            walk_refresh: 0.0,
            reviewer_picker: None,
            reviewer_removing: None,
            people_filter: TextEdit::new(""),
            people_pick: 0,
            request_edit: None,
            discarded_request_edit: RequestEdit::blank(),
            palette: crate::ui::palette::Palette { query: TextEdit::new(""), pick: 0, open: false },
            whats_new: None,
            lightbox: Default::default(),
            toasts: Default::default(),
            insights: None,
            window_frame: Default::default(),
            rest: Default::default(),
            find: None,
            hover: Default::default(),
            tip_held: None,
            popup: None,
            snooze_date: Default::default(),
            log_finds: Default::default(),
            windows: Default::default(),
            picture_views: Default::default(),
        }
    }
}

/// The least the review's card is drawn at beside Ask: its tabs and its bar's buttons whole.
pub const CARD_FLOOR: f32 = 360.0;
/// Ask's narrowest, by its divider and in a window with no room for more.
pub const ASK_NARROWEST: f32 = 320.0;

/// How the panes fit a window with Ask open. The review's card keeps `CARD_FLOOR` where it can:
/// Ask is drawn narrower than chosen, down to `ASK_NARROWEST`, and under that the sidebar is held
/// to its compact width. Neither chosen width changes: a wider window draws them again.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    /// The most Ask can be drawn at, while it's on screen and the window's width is known.
    pub ask: Option<f32>,
    pub sidebar_capped: bool,
}

impl Fit {
    /// `sidebar` and `ask` are the widths chosen, of the panes on screen.
    pub fn of(window: f32, sidebar: Option<f32>, ask: Option<f32>) -> Fit {
        use crate::ui::theme::GUTTER;
        if window <= 0.0 || ask.is_none() {
            return Fit::default();
        }
        // Beside the card: the sidebar or the window's margin, the card's own margin, and the
        // gutter before Ask.
        let room = |sidebar: Option<f32>| (window - sidebar.unwrap_or(GUTTER) - 2.0 * GUTTER - CARD_FLOOR).floor();
        let sidebar_capped = room(sidebar) < ASK_NARROWEST && sidebar.is_some_and(|width| width > crate::ui::COMPACT_SIDEBAR);
        let sidebar = if sidebar_capped { Some(crate::ui::COMPACT_SIDEBAR) } else { sidebar };
        Fit { ask: Some(room(sidebar).max(ASK_NARROWEST)), sidebar_capped }
    }
}

impl App {
    /// Whether Ask's pane is on screen: it's open, and there's a request to ask about.
    pub fn asking(&self) -> bool {
        self.ask_visible && self.store.selected().is_some()
    }

    /// How the panes fit the window with Ask open: see [`Fit::of`].
    pub fn fit(&self) -> Fit {
        let sidebar = self.sidebar_visible.then(|| if self.compact.get() { self.sidebar_width.min(crate::ui::COMPACT_SIDEBAR) } else { self.sidebar_width });
        Fit::of(self.window_width.get(), sidebar, self.asking().then_some(self.ask_width))
    }

    /// Whether the sidebar shows at no more than `COMPACT_SIDEBAR`: in a narrow window, and in
    /// one too small for the review's card beside Ask at its narrowest.
    pub fn sidebar_capped(&self) -> bool {
        self.compact.get() || self.fit().sidebar_capped
    }

    /// The sidebar's width on screen: the one chosen, held to `COMPACT_SIDEBAR` while it's capped.
    pub fn sidebar_shown(&self) -> f32 {
        if self.sidebar_capped() {
            self.compact_sidebar_width.get().unwrap_or_else(|| self.sidebar_width.min(crate::ui::COMPACT_SIDEBAR))
        } else {
            self.sidebar_width
        }
    }

    /// Whether the window has no room for Ask at the width chosen beside the review's card.
    pub fn ask_squeezed(&self) -> bool {
        self.fit().ask.is_some_and(|room| room < self.ask_width)
    }

    /// Ask's width on screen: the one chosen, or as much of it as leaves the review's card its
    /// floor, or the width it was dragged to since.
    pub fn ask_shown(&self) -> f32 {
        match self.fit().ask {
            Some(room) if room < self.ask_width => self.squeezed_ask_width.get().unwrap_or(room).min(room),
            _ => self.ask_width,
        }
    }

    /// The tab the merge request `id` shows.
    pub fn tab(&self, id: &str) -> crate::ui::detail::Tab {
        self.detail_tabs.get(id).copied().unwrap_or_default()
    }

    pub fn draft(&self, key: &DraftKey) -> Option<&TextEdit> {
        self.drafts.get(key)
    }

    pub fn draft_mut(&mut self, key: &DraftKey) -> &mut TextEdit {
        self.drafts.entry(key.clone()).or_insert_with(|| TextEdit::new(""))
    }

    pub fn draft_text(&self, key: &DraftKey) -> String {
        self.drafts.get(key).map(|e| e.text.trim().to_string()).unwrap_or_default()
    }

    pub fn fold_key(&self, id: &str, file: &str) -> String {
        if let Some(range) = self.store.scope.as_ref().filter(|_| self.store.scoped(id)) {
            return format!("{id}|{}..{}|{file}", range.from, range.to);
        }
        format!("{id}|{file}")
    }

    pub fn is_collapsed(&self, item: &MergeRequest, file: &str) -> bool {
        self.collapsed.contains(&self.fold_key(&item.id, file))
    }

    pub fn toggle_collapsed(&mut self, item_id: &str, file: &str) {
        let key = self.fold_key(item_id, file);
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
    }

    pub fn is_replying(&self, item: &MergeRequest, thread: &Discussion) -> bool {
        self.replying.contains(&format!("{}|{}", item.id, thread.id))
    }

    pub fn copied(&self, what: &str) -> bool {
        matches!(&self.copied, Some((w, until)) if w == what && *until > self.now)
    }

    /// A pane is about to move on its spring: the card's contents follow its edge until it lands.
    pub fn panes_move(&mut self) {
        self.panes_moving_until = self.now + PANE_MOTION;
    }

    pub fn set_ask_visible(&mut self, visible: bool) {
        if self.ask_visible != visible {
            self.panes_move();
        }
        self.ask_visible = visible;
        prefs::update(|p| p.ask_visible = visible);
    }

    pub fn set_sidebar_visible(&mut self, visible: bool) {
        if self.sidebar_visible != visible {
            self.panes_move();
        }
        self.sidebar_visible = visible;
        prefs::update(|p| p.sidebar_visible = visible);
    }

    /// Posts the draft under `key`. The box keeps its text until the forge takes it.
    pub fn post(&mut self, key: DraftKey) {
        self.send(key, false);
    }

    /// Adds the draft under `key` to my review instead, held until the review is submitted.
    pub fn hold(&mut self, key: DraftKey) {
        self.send(key, true);
    }

    fn send(&mut self, key: DraftKey, hold: bool) {
        let body = self.draft_text(&key);
        if body.is_empty() || self.store.busy.is_some() {
            return;
        }
        let sent = body.clone();
        let ticket = match &key {
            DraftKey::Comment(id) => {
                let Some(item) = self.store.item(id).cloned() else { return };
                if hold { self.store.hold(&item, body) } else { self.store.comment(&item, body) }
            }
            DraftKey::Reply(id, thread) => {
                let Some(item) = self.store.item(id).cloned() else { return };
                let threads = self.store.discussions.get(id).and_then(|l| l.value());
                let Some(thread) = threads.and_then(|t| t.iter().find(|d| &d.id == thread)).cloned() else { return };
                if hold { self.store.hold_reply(&item, &thread, body) } else { self.store.reply(&item, &thread, body) }
            }
            DraftKey::Line(id, file, line) => {
                let Some(item) = self.store.item(id).cloned() else { return };
                let files = self.store.diffs.get(id).and_then(|l| l.value());
                let Some(file) = files.and_then(|f| f.iter().find(|d| &d.id() == file)).cloned() else { return };
                let Some(line) = file.lines.get(*line).cloned() else { return };
                let Ok(from) = crate::ui::detail::ranges::posting(self, &key, &file) else {
                    self.store.show("The changes moved under those lines. Pick them again.");
                    return;
                };
                let refs = self.store.diff_refs.get(id).cloned();
                if hold {
                    self.store.hold_on_line(&item, &file, &line, from, refs, body)
                } else {
                    self.store.comment_on_line(&item, &file, &line, from, refs, body)
                }
            }
            DraftKey::Edit(id, note) => {
                let Some(item) = self.store.item(id).cloned() else { return };
                let Some(note) = self.pending_note(id, *note) else { return };
                self.store.edit_draft(&item, &note, body)
            }
            // Sent with its verdict, by `submit_review`.
            DraftKey::Summary(_) => return,
            DraftKey::Context(id, file, number) => {
                let Some(item) = self.store.item(id).cloned() else { return };
                let files = self.store.diffs.get(id).and_then(|l| l.value());
                let Some(file) = files.and_then(|f| f.iter().find(|d| &d.id() == file)).cloned() else { return };
                let Some(line) = self.store.context_line(&item, &file, *number) else { return };
                let refs = self.store.diff_refs.get(id).cloned();
                if hold {
                    self.store.hold_on_line(&item, &file, &line, None, refs, body)
                } else {
                    self.store.comment_on_line(&item, &file, &line, None, refs, body)
                }
            }
            DraftKey::Revise(id, thread, note) => {
                let Some(item) = self.store.item(id).cloned() else { return };
                // Shown at once: the box closes now, and opens again with the text if it fails.
                self.editing = None;
                if self.posted_note(id, thread, *note).is_some_and(|(_, written)| written == body) {
                    self.drafts.remove(&key);
                    return;
                }
                self.store.edit_note(&item, thread, *note, body)
            }
        };
        self.sent.insert(ticket, sent);
        self.posting.insert(ticket, key);
    }

    /// Takes what was sent out of the box under `key`, once the forge has it. The box could be
    /// typed in while the send was on its way, and what was typed then was never sent, so it's
    /// never thrown away. With nothing typed since, the box empties. With more typed after what
    /// was sent, the sent words go (they're posted: left in, the next send would post them
    /// again) and the rest stays as typed, with nothing before that moment left to undo: an undo
    /// that crossed it would put the posted words back. Where the sent words themselves were
    /// changed there's no telling new from old, so everything stays, as it does while an input
    /// method is composing in the box; and an edit's box is its comment's whole text, which
    /// saving again only replaces. True when words are left in the box, which then stays open,
    /// and the person is told (`TYPED_SINCE`).
    fn take_sent(&mut self, key: &DraftKey, sent: Option<&str>) -> bool {
        let now = self.draft_text(key);
        let Some(sent) = sent.filter(|sent| *sent != now && !now.is_empty()) else {
            self.drafts.remove(key);
            return false;
        };
        let whole = matches!(key, DraftKey::Edit(..) | DraftKey::Revise(..));
        // "Not yet" sent and "Not yeti" in the box is another word, not more words.
        let more = now.strip_prefix(sent).filter(|rest| !whole && rest.starts_with(char::is_whitespace)).map(|rest| rest.trim_start().len());
        // A box an input method is composing in is left whole: rewriting the text under a
        // composition risks the characters being composed. The message says what it holds.
        if let (Some(more), Some(edit)) = (more, self.drafts.get_mut(key).filter(|edit| !edit.is_composing())) {
            // Up to where the words typed since begin, in the box as it is. Taken out as an
            // amendment, so the caret keeps its place in what's left.
            let cut = edit.text.trim_end().len() - more;
            let kept = edit.text[cut..].to_string();
            edit.amend_text(kept);
            // Every step of the history from before now leads back to a box holding the posted
            // words, and Rune has no way to keep the newer steps without them (its history can
            // be cleared or saved whole, not cut at a point). So undo starts over from here.
            edit.clear_history();
        }
        self.store.show(TYPED_SINCE);
        true
    }

    /// One of my pending comments on `id`, as last loaded.
    pub fn pending_note(&self, id: &str, note: i64) -> Option<Note> {
        let threads = self.store.discussions.get(id).and_then(|l| l.value())?;
        threads.iter().flat_map(|t| &t.notes).find(|n| n.pending && n.id == note).cloned()
    }

    /// Opens a pending comment for editing, its text in the box.
    pub fn edit_pending(&mut self, id: &str, note: &Note) {
        let key = DraftKey::Edit(id.to_string(), note.id);
        self.drafts.insert(key.clone(), TextEdit::new(note.body.clone()));
        self.editing = Some(key);
    }

    /// A posted comment on `id`, as last loaded: the note, and the text I wrote in it.
    pub fn posted_note(&self, id: &str, thread: &str, note: i64) -> Option<(Note, String)> {
        let item = self.store.item(id)?;
        let threads = self.store.discussions.get(id).and_then(|l| l.value())?;
        let thread = threads.iter().find(|t| t.id == thread)?;
        let note = thread.notes.iter().find(|n| !n.pending && n.id == note)?;
        Some((note.clone(), item.kind().written(thread, note).1))
    }

    /// Opens a posted comment of mine for editing, what I wrote in the box.
    pub fn edit_posted(&mut self, id: &str, thread: &str, note: i64) {
        if self.saving_note(id, thread, note) {
            return;
        }
        let Some((_, written)) = self.posted_note(id, thread, note) else { return };
        let key = DraftKey::Revise(id.to_string(), thread.to_string(), note);
        self.drafts.insert(key.clone(), TextEdit::new(written));
        self.confirm_delete = None;
        self.editing = Some(key);
    }

    /// A posted comment of mine whose edit is still on its way to the forge: it can't be opened
    /// again until it lands, or the answer would clear what's typed since.
    pub fn saving_note(&self, id: &str, thread: &str, note: i64) -> bool {
        self.posting.values().any(|k| matches!(k, DraftKey::Revise(i, t, n) if i == id && t == thread && *n == note))
    }

    /// Deletes a posted comment of mine, after its confirmation.
    pub fn delete_posted(&mut self, id: &str, thread: &str, note: i64) {
        self.confirm_delete = None;
        let Some(item) = self.store.item(id).cloned() else { return };
        self.store.delete_note(&item, thread, note);
    }

    /// Submits my review of `id` with `verdict` and the summary written in the panel. The panel
    /// closes once the forge takes it.
    pub fn submit_review(&mut self, id: &str, verdict: Verdict) {
        let Some(item) = self.store.item(id).cloned() else { return };
        if self.store.busy.is_some() {
            return;
        }
        let key = DraftKey::Summary(id.to_string());
        let summary = self.draft_text(&key);
        let ticket = self.store.submit_review(&item, verdict, summary.clone());
        self.sent.insert(ticket, summary);
        self.posting.insert(ticket, key);
    }

    /// Where a drafted comment goes: its line when the diff has it, else the merge request.
    pub fn proposal_target(&self, id: &str, proposal: &Proposal) -> ProposalTarget {
        let Some(path) = &proposal.path else { return ProposalTarget::Whole { missed: None } };
        let missed = ProposalTarget::Whole { missed: Some((path.clone(), proposal.line)) };
        let Some(number) = proposal.line else { return missed };
        // A diff that hasn't loaded yet isn't one without the line: wait rather than post wide.
        let files = match self.store.diffs.get(id) {
            Some(Loadable::Failed(_)) => return missed,
            Some(l) => match l.value() {
                Some(files) => files,
                None => return ProposalTarget::Waiting,
            },
            None => return ProposalTarget::Waiting,
        };
        // Agents sometimes keep the diff's `a/` or `b/` in front of the path.
        let exact = |p: &str| files.iter().any(|f| f.new_path == p || f.old_path == p);
        let path = match path.strip_prefix("b/").or_else(|| path.strip_prefix("a/")) {
            Some(stripped) if !exact(path) && exact(stripped) => stripped,
            _ => path,
        };
        let same = |p: &str| p == path || p.ends_with(&format!("/{path}")) || path.ends_with(&format!("/{p}"));
        let Some(file) = files.iter().find(|f| same(&f.new_path)).or_else(|| files.iter().find(|f| same(&f.old_path))) else { return missed };
        let found = file
            .lines
            .iter()
            .position(|l| l.new_number == Some(number))
            .or_else(|| file.lines.iter().position(|l| l.old_number == Some(number) && l.new_number.is_none()));
        if let Some(index) = found {
            return ProposalTarget::Line(file.clone(), file.lines[index].clone());
        }
        // An unchanged line between or around the hunks takes a comment too, where the forge
        // allows it, as when the diff is expanded: agents with the clone read whole files, so
        // they often pick one.
        let unshown = self.store.item(id).filter(|item| item.kind().comments_outside_diff()).and_then(|item| self.store.context_line(item, file, number));
        match unshown {
            Some(line) => ProposalTarget::Line(file.clone(), line),
            None => missed,
        }
    }

    /// The text a drafted comment posts: as edited, else as drafted, with the place it was
    /// meant for when that line isn't in the diff.
    pub fn proposal_text(&self, key: &str, id: &str, proposal: &Proposal) -> String {
        if let Some(edit) = self.proposal_edits.get(key) {
            return edit.text.clone();
        }
        match self.proposal_target(id, proposal) {
            ProposalTarget::Whole { missed: Some((path, Some(line))) } => format!("`{path}` line {line}:\n\n{}", proposal.body),
            ProposalTarget::Whole { missed: Some((path, None)) } => format!("`{path}`:\n\n{}", proposal.body),
            _ => proposal.body.clone(),
        }
    }

    /// Posts a drafted comment, on the user's click: the one way an agent's comment reaches the forge.
    pub fn post_proposal(&mut self, key: &str, id: &str, proposal: &Proposal) {
        self.send_proposal(key, id, proposal, false);
    }

    /// Adds a drafted comment to my pending review, on the user's click. It goes out with the
    /// review, like any held comment.
    pub fn hold_proposal(&mut self, key: &str, id: &str, proposal: &Proposal) {
        self.send_proposal(key, id, proposal, true);
    }

    fn send_proposal(&mut self, key: &str, id: &str, proposal: &Proposal, hold: bool) {
        let body = self.proposal_text(key, id, proposal).trim().to_string();
        let busy = !matches!(self.proposal_states.get(key), None | Some(ProposalState::Failed));
        if body.is_empty() || busy || proposal.open || self.store.busy.is_some() {
            return;
        }
        let Some(item) = self.store.item(id).cloned() else { return };
        let ticket = match self.proposal_target(id, proposal) {
            ProposalTarget::Line(file, line) => {
                let refs = self.store.diff_refs.get(id).cloned();
                if hold {
                    self.store.hold_on_line(&item, &file, &line, None, refs, body)
                } else {
                    self.store.comment_on_line(&item, &file, &line, None, refs, body)
                }
            }
            ProposalTarget::Whole { .. } if hold && !item.kind().drafts_general_comments() => return,
            ProposalTarget::Whole { .. } if hold => self.store.hold(&item, body),
            ProposalTarget::Whole { .. } => self.store.comment(&item, body),
            ProposalTarget::Waiting => return,
        };
        self.proposal_editing.remove(key);
        self.proposal_tickets.insert(ticket, (key.to_string(), hold));
        self.proposal_states.insert(key.to_string(), if hold { ProposalState::Holding } else { ProposalState::Posting });
    }

    /// Clears the drafts whose comments landed, and closes their boxes.
    pub fn settle_posts(&mut self) -> bool {
        let edited = self.settle_request_edit();
        let landed: Vec<u64> = self.proposal_tickets.keys().copied().filter(|t| self.store.finished.contains_key(t)).collect();
        for ticket in &landed {
            let ok = self.store.finished.remove(ticket).unwrap_or(false);
            if let Some((key, held)) = self.proposal_tickets.remove(ticket) {
                // A held comment isn't posted until the review is: only this launch remembers it.
                if ok && !held {
                    let saved = key.clone();
                    prefs::update(|p| {
                        p.ask_posted.insert(saved);
                    });
                }
                let done = if held { ProposalState::Held } else { ProposalState::Posted };
                self.proposal_states.insert(key, if ok { done } else { ProposalState::Failed });
            }
        }
        let done: Vec<u64> = self.posting.keys().copied().filter(|t| self.store.finished.contains_key(t)).collect();
        for ticket in &done {
            let ok = self.store.finished.remove(ticket).unwrap_or(false);
            let sent = self.sent.remove(ticket);
            let Some(key) = self.posting.remove(ticket) else { continue };
            // A review that stopped partway may have posted its summary all the same: it comes
            // out of its box, or sending the review again would post it a second time.
            if !ok && matches!(key, DraftKey::Summary(_)) && self.store.summaries_sent.remove(ticket) {
                self.take_sent(&key, sent.as_deref());
            }
            if !ok {
                // An edit closed its box at once; it opens again with the text, to try again.
                if matches!(key, DraftKey::Revise(..)) && self.editing.is_none() {
                    self.editing = Some(key);
                }
                continue;
            }
            // What was typed in the box since it was sent is still there, in a box still open.
            if self.take_sent(&key, sent.as_deref()) {
                continue;
            }
            match &key {
                DraftKey::Line(..) | DraftKey::Context(..) => {
                    if self.line_comment.as_ref() == Some(&key) {
                        self.line_comment = None;
                    }
                    self.line_range.forget(&key);
                }
                DraftKey::Reply(id, thread) => {
                    self.replying.remove(&format!("{id}|{thread}"));
                }
                DraftKey::Edit(..) => {
                    if self.editing.as_ref() == Some(&key) {
                        self.editing = None;
                    }
                }
                DraftKey::Summary(id) => {
                    if self.review_panel.as_ref() == Some(id) {
                        self.review_panel = None;
                    }
                    self.windows.review_landed(id);
                }
                DraftKey::Comment(_) | DraftKey::Revise(..) => {}
            }
        }
        !done.is_empty() || !landed.is_empty() || edited
    }

    // MARK: Managing my own

    /// Opens the title and description of `id` for editing, as they stand.
    pub fn edit_request(&mut self, id: &str) {
        if self.request_edit.as_ref().is_some_and(|e| e.saving.is_some()) {
            return;
        }
        let Some(item) = self.store.item(id) else { return };
        let from = Written { title: crate::data::mine::title_parts(item).1.to_string(), description: item.description.clone() };
        let (title, description) = (TextEdit::new(from.title.clone()), TextEdit::new(from.description.clone()));
        self.request_edit = Some(RequestEdit { id: id.to_string(), title, description, from, saving: None });
    }

    pub(crate) fn request_edit_slot(&mut self) -> &mut RequestEdit {
        if let Some(edit) = &mut self.request_edit { edit } else { &mut self.discarded_request_edit }
    }

    /// The edit open on `id`, unless it's saving.
    pub fn editing_request(&self, id: &str) -> Option<&RequestEdit> {
        self.request_edit.as_ref().filter(|e| e.id == id && e.saving.is_none())
    }

    /// Saves the edit. An empty title can't be saved.
    pub fn save_request_edit(&mut self) {
        let Some(edit) = &self.request_edit else { return };
        let Some(item) = self.store.item(&edit.id).cloned() else { return };
        if edit.saving.is_some() || edit.title.text.trim().is_empty() || self.store.busy.is_some() {
            return;
        }
        let ticket = self.store.edit_request(&item, &edit.from, &edit.title.text, &edit.description.text);
        if let Some(edit) = &mut self.request_edit {
            edit.saving = Some(ticket);
        }
    }

    /// Closes the editor once its save lands, or opens it again if the save failed.
    fn settle_request_edit(&mut self) -> bool {
        let Some(ticket) = self.request_edit.as_ref().and_then(|e| e.saving) else { return false };
        let Some(ok) = self.store.finished.remove(&ticket) else { return false };
        let theirs = self.store.overtaken.remove(&ticket).and_then(|t| t.get().cloned());
        if ok {
            self.request_edit = None;
        } else if let Some(edit) = &mut self.request_edit {
            edit.saving = None;
            // I've been told, so saving again replaces it.
            if let Some(theirs) = theirs {
                edit.from.description = theirs;
            }
        }
        true
    }

    /// Opens the reviewer picker on `id`, with an empty search, and starts looking for people.
    pub fn pick_reviewers(&mut self, id: &str) {
        let Some(item) = self.store.item(id).cloned() else { return };
        self.people_filter = TextEdit::new("");
        self.people_pick = 0;
        self.reviewer_removing = None;
        self.reviewer_picker = Some(id.to_string());
        self.store.find_people(&item, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::ask::proposals;
    use crate::data::diff::LineKind;
    use crate::data::models::DiffRefs;
    use crate::data::store::Loadable;

    /// The fictional queue, its first request showing `job.rs` with a long gap between hunks.
    fn app() -> (App, String) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut s = App::default();
        let (accounts, diffs, threads) = crate::fixtures::load();
        s.store.load_fixture(accounts, diffs, threads);
        s.store.forge = crate::data::forge::Forge::Gitlab;
        let id = s.store.visible_items()[0].id.clone();
        s.store.diffs.insert(id.clone(), Loadable::Loaded(std::rc::Rc::new(vec![crate::fixtures::job_rs_wide()])));
        s.store.diff_refs.insert(id.clone(), DiffRefs { base_sha: "a".into(), start_sha: "a".into(), head_sha: crate::fixtures::HEAD.into() });
        (s, id)
    }

    fn placed(s: &App, id: &str, info: &str) -> Option<(LineKind, Option<i64>, Option<i64>)> {
        let text = format!("```comment {info}\nHm.\n```");
        let Some(proposals::Segment::Comment(proposal)) = proposals::split(&text).into_iter().next() else { panic!("{text}") };
        match s.proposal_target(id, &proposal) {
            ProposalTarget::Line(_, line) => Some((line.kind, line.old_number, line.new_number)),
            _ => None,
        }
    }

    #[test]
    fn drafted_comments_land_on_their_lines() {
        let _serial = crate::test_support::serial();
        let (s, id) = app();
        assert_eq!(placed(&s, &id, "src/export/job.rs:15"), Some((LineKind::Added, None, Some(15))));
        assert_eq!(placed(&s, &id, "b/src/export/job.rs#L15"), Some((LineKind::Added, None, Some(15))), "the diff's b/ and a link's L");
        assert_eq!(placed(&s, &id, "src/export/job.rs:15"), placed(&s, &id, "job.rs line 15"));
        // Between the hunks, which the diff doesn't show: an unchanged line, both sides numbered.
        assert_eq!(placed(&s, &id, "src/export/job.rs:40"), Some((LineKind::Context, Some(39), Some(40))));
        // Below the last hunk only once the file's length is known, so a line past its end
        // isn't posted at.
        assert_eq!(placed(&s, &id, "src/export/job.rs:200"), None);
        assert_eq!(placed(&s, &id, "src/other.rs:15"), None, "a file the diff doesn't change posts on the request");
        assert_eq!(placed(&s, &id, "src/export/job.rs"), None);
    }

    #[test]
    fn github_comments_stay_in_the_hunks() {
        let _serial = crate::test_support::serial();
        let (mut s, id) = app();
        for account in s.store.accounts.values_mut() {
            account.open.iter_mut().filter(|m| m.id == id).for_each(|m| m.forge = crate::data::forge::Forge::Github);
        }
        assert_eq!(s.store.item(&id).map(|m| m.kind()), Some(crate::data::forge::Forge::Github));
        assert_eq!(placed(&s, &id, "src/export/job.rs:15"), Some((LineKind::Added, None, Some(15))));
        assert_eq!(placed(&s, &id, "src/export/job.rs:40"), None, "GitHub refuses lines outside the hunks");
    }
}
