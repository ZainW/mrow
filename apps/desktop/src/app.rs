use std::collections::{HashMap, HashSet};

use rune::TextEdit;

use crate::data::ask::proposals::Proposal;
use crate::data::diff::DiffLine;
use crate::data::models::{Discussion, FileDiff, MergeRequest, Note, Verdict};
use crate::data::prefs;
use crate::data::store::{Loadable, Store, Written};

const PANE_MOTION: f64 = 0.4;

/// One file's place among the folds. The same file has one in All Changes, in each comparison between
/// checkpoints and in each commit, and what's done to one leaves the others as they are.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FoldKey(String);

impl FoldKey {
    /// Where Files shows `file` now: the comparison that's on, or All Changes.
    pub fn shown(store: &Store, id: &str, file: &str) -> FoldKey {
        match store.scope.as_ref().filter(|_| store.scoped(id)) {
            Some(range) => FoldKey(format!("{id}|{}..{}|{file}", range.from, range.to)),
            None => FoldKey::all_changes(id, file),
        }
    }

    pub fn all_changes(id: &str, file: &str) -> FoldKey {
        FoldKey(format!("{id}|{file}"))
    }

    pub fn in_commit(id: &str, sha: &str, file: &str) -> FoldKey {
        FoldKey(format!("{id}|{sha}|{file}"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    Merge,
    Stack,
    Close,
    Ready,
}

pub const TYPED_SINCE: &str = "What you typed after sending is still in the box.";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DraftKey {
    Comment(String),
    Reply(String, String),
    Line(String, String, usize),
    Edit(String, i64),
    Summary(String),
    Revise(String, String, i64),
    Context(String, String, i64),
}

impl DraftKey {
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
    pub shortcuts: crate::ui::settings::shortcuts::State,
    pub settings_tab: crate::ui::settings::Tab,
    pub inbox_open: bool,
    pub filter: TextEdit,
    pub detail_tabs: HashMap<String, crate::ui::detail::Tab>,
    pub spies: HashMap<String, crate::ui::detail::Spy>,
    pub review_history: crate::ui::detail::history::State,
    pub pending_jump: Option<crate::ui::detail::Jump>,
    pub detail_destination: Option<crate::ui::detail::destination::Pending>,
    pub sidebar_width: f32,
    pub compact: std::cell::Cell<bool>,
    pub card_width: std::cell::Cell<f32>,
    pub compact_sidebar_width: std::cell::Cell<Option<f32>>,
    pub window_width: std::cell::Cell<f32>,
    pub squeezed_ask_width: std::cell::Cell<Option<f32>>,
    pub fitted: std::cell::Cell<(bool, bool)>,
    pub grips: crate::ui::panes::Grips,
    pub collapsed: HashSet<FoldKey>,
    pub folders: HashMap<String, bool>,
    pub thread_folds: HashMap<String, bool>,
    pub file_list: crate::ui::detail::files::State,
    pub drafts: HashMap<DraftKey, TextEdit>,
    pub drafts_save: crate::data::drafts::Saver,
    pub line_comment: Option<DraftKey>,
    pub line_range: crate::ui::detail::ranges::State,
    pub diff_view: crate::ui::detail::diff_view::State,
    pub replying: HashSet<String>,
    pub editing: Option<DraftKey>,
    pub confirm_delete: Option<(String, String, i64)>,
    pub review_panel: Option<String>,
    pub posting: HashMap<u64, DraftKey>,
    sent: HashMap<u64, String>,
    pub copied: Option<(String, f64)>,
    pub bench: Option<crate::bench::Driver>,
    pub next_refresh: f64,
    pub wake_refresh: Option<(f64, f64)>,
    pub wake_loading: bool,
    pub now: f64,
    pub panes_moving_until: f64,
    pub tab_drag: rune_kit::shell::TabDragState,
    pub tabs_settle_until: f64,
    pub badge: Option<usize>,
    pub settings: SettingsDraft,
    pub settings_dirty: bool,
    pub images: crate::ui::images::Images,
    pub details: HashMap<String, bool>,
    pub expanded_large: HashSet<FoldKey>,
    pub expanded_exports: HashSet<FoldKey>,
    pub revealed: crate::data::file_category::Revealed,
    pub commits_open: HashSet<String>,
    pub folded_viewed: HashSet<String>,
    pub started: bool,
    pub launch_click: Option<String>,
    pub ask: crate::data::ask::AskStore,
    pub ask_visible: bool,
    pub ask_width: f32,
    pub ask_open: HashSet<String>,
    pub proposal_edits: HashMap<String, TextEdit>,
    pub proposal_editing: HashSet<String>,
    pub proposal_states: HashMap<String, ProposalState>,
    proposal_tickets: HashMap<u64, (String, bool)>,
    pub updater: crate::data::update::Updater,
    pub confirm: Option<(String, Confirm)>,
    pub walk_refresh: f64,
    pub reviewer_picker: Option<String>,
    pub reviewer_removing: Option<String>,
    pub people_filter: TextEdit,
    pub people_pick: usize,
    pub request_edit: Option<RequestEdit>,
    discarded_request_edit: RequestEdit,
    pub palette: crate::ui::palette::Palette,
    pub popup: Option<crate::ui::popup::Open>,
    pub whats_new: Option<crate::ui::whats_new::Tour>,
    pub demo_diffs: crate::ui::whats_new::demo::Diffs,
    pub lightbox: crate::ui::lightbox::Lightbox,
    pub toasts: crate::ui::toasts::Toasts,
    pub snooze_date: crate::ui::snooze_date::State,
    pub log_finds: crate::ui::pipeline::Finds,
    pub insights: Option<crate::ui::insights::Sheet>,
    pub window_frame: crate::data::window_frame::Moving,
    pub rest: crate::ui::rest::Watch,
    pub find: Option<crate::ui::detail::find::Find>,
    pub hover: crate::ui::hover::Hover,
    pub windows: crate::ui::windows::Windows,
    pub tip_held: Option<&'static str>,
    pub picture_views: crate::ui::detail::image_diff::Views,
}

pub struct RequestEdit {
    pub id: String,
    pub title: TextEdit,
    pub description: TextEdit,
    pub from: Written,
    pub saving: Option<u64>,
}

impl RequestEdit {
    fn blank() -> Self {
        Self { id: String::new(), title: TextEdit::new(""), description: TextEdit::new(""), from: Written::default(), saving: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProposalState {
    Posting,
    Posted,
    Holding,
    Held,
    Failed,
}

pub enum ProposalTarget {
    Line(FileDiff, DiffLine),
    Waiting,
    Whole { missed: Option<(String, Option<i64>)> },
}

pub struct SettingsDraft {
    pub glab_path: TextEdit,
    pub hostname: TextEdit,
    pub gh_path: TextEdit,
    pub github_host: TextEdit,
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
            file_list: Default::default(),
            drafts,
            drafts_save,
            line_comment: None,
            line_range: Default::default(),
            diff_view: Default::default(),
            replying: HashSet::new(),
            editing: None,
            confirm_delete: None,
            review_panel: None,
            posting: HashMap::new(),
            sent: HashMap::new(),
            copied: None,
            bench: None,
            next_refresh: 0.0,
            wake_refresh: None,
            wake_loading: false,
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
            demo_diffs: Default::default(),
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

pub const CARD_FLOOR: f32 = 360.0;
pub const ASK_NARROWEST: f32 = 320.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    pub ask: Option<f32>,
    pub sidebar_capped: bool,
}

impl Fit {
    pub fn of(window: f32, sidebar: Option<f32>, ask: Option<f32>) -> Fit {
        use crate::ui::theme::GUTTER;
        if window <= 0.0 || ask.is_none() {
            return Fit::default();
        }
        let room = |sidebar: Option<f32>| (window - sidebar.unwrap_or(GUTTER) - 2.0 * GUTTER - CARD_FLOOR).floor();
        let sidebar_capped = room(sidebar) < ASK_NARROWEST && sidebar.is_some_and(|width| width > crate::ui::COMPACT_SIDEBAR);
        let sidebar = if sidebar_capped { Some(crate::ui::COMPACT_SIDEBAR) } else { sidebar };
        Fit { ask: Some(room(sidebar).max(ASK_NARROWEST)), sidebar_capped }
    }
}

impl App {
    pub fn asking(&self) -> bool {
        self.ask_visible && self.store.selected().is_some()
    }

    pub fn fit(&self) -> Fit {
        let sidebar = self.sidebar_visible.then(|| if self.compact.get() { self.sidebar_width.min(crate::ui::COMPACT_SIDEBAR) } else { self.sidebar_width });
        Fit::of(self.window_width.get(), sidebar, self.asking().then_some(self.ask_width))
    }

    pub fn sidebar_capped(&self) -> bool {
        self.compact.get() || self.fit().sidebar_capped
    }

    pub fn sidebar_shown(&self) -> f32 {
        if self.sidebar_capped() {
            self.compact_sidebar_width.get().unwrap_or_else(|| self.sidebar_width.min(crate::ui::COMPACT_SIDEBAR))
        } else {
            self.sidebar_width
        }
    }

    pub fn ask_squeezed(&self) -> bool {
        self.fit().ask.is_some_and(|room| room < self.ask_width)
    }

    pub fn ask_shown(&self) -> f32 {
        match self.fit().ask {
            Some(room) if room < self.ask_width => self.squeezed_ask_width.get().unwrap_or(room).min(room),
            _ => self.ask_width,
        }
    }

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

    pub fn fold_key(&self, id: &str, file: &str) -> FoldKey {
        FoldKey::shown(&self.store, id, file)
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

    pub fn panes_move(&mut self) {
        self.panes_moving_until = self.now + PANE_MOTION;
    }

    pub fn set_ask_visible(&mut self, visible: bool) {
        if self.ask_visible != visible {
            self.panes_move();
            if visible {
                self.ask.retry_now();
            }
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

    pub fn post(&mut self, key: DraftKey) {
        self.send(key, false);
    }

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
                let Some(thread) = threads.and_then(|t| t.iter().find(|d| &d.id == thread && !d.unnamed())).cloned() else { return };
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

    fn take_sent(&mut self, key: &DraftKey, sent: Option<&str>) -> bool {
        let now = self.draft_text(key);
        let Some(sent) = sent.filter(|sent| *sent != now && !now.is_empty()) else {
            self.drafts.remove(key);
            return false;
        };
        let whole = matches!(key, DraftKey::Edit(..) | DraftKey::Revise(..));
        let more = now.strip_prefix(sent).filter(|rest| !whole && rest.starts_with(char::is_whitespace)).map(|rest| rest.trim_start().len());
        // A box an input method is composing in is left whole: rewriting the text under a
        // composition risks the characters being composed. The message says what it holds.
        if let (Some(more), Some(edit)) = (more, self.drafts.get_mut(key).filter(|edit| !edit.is_composing())) {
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

    pub fn pending_note(&self, id: &str, note: i64) -> Option<Note> {
        let threads = self.store.discussions.get(id).and_then(|l| l.value())?;
        threads.iter().flat_map(|t| &t.notes).find(|n| n.pending && n.id == note).cloned()
    }

    pub fn edit_pending(&mut self, id: &str, note: &Note) {
        let key = DraftKey::Edit(id.to_string(), note.id);
        self.drafts.insert(key.clone(), TextEdit::new(note.body.clone()));
        self.editing = Some(key);
    }

    pub fn posted_note(&self, id: &str, thread: &str, note: i64) -> Option<(Note, String)> {
        let item = self.store.item(id)?;
        let threads = self.store.discussions.get(id).and_then(|l| l.value())?;
        let thread = threads.iter().find(|t| t.id == thread)?;
        let note = thread.notes.iter().find(|n| !n.pending && n.id == note)?;
        Some((note.clone(), item.kind().written(thread, note).1))
    }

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

    pub fn saving_note(&self, id: &str, thread: &str, note: i64) -> bool {
        self.posting.values().any(|k| matches!(k, DraftKey::Revise(i, t, n) if i == id && t == thread && *n == note))
    }

    pub fn delete_posted(&mut self, id: &str, thread: &str, note: i64) {
        self.confirm_delete = None;
        let Some(item) = self.store.item(id).cloned() else { return };
        self.store.delete_note(&item, thread, note);
    }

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

    pub fn proposal_target(&self, id: &str, proposal: &Proposal) -> ProposalTarget {
        let Some(path) = &proposal.path else { return ProposalTarget::Whole { missed: None } };
        let missed = ProposalTarget::Whole { missed: Some((path.clone(), proposal.line)) };
        let Some(number) = proposal.line else { return missed };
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

    pub fn post_proposal(&mut self, key: &str, id: &str, proposal: &Proposal) {
        self.send_proposal(key, id, proposal, false);
    }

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

    pub fn settle_posts(&mut self) -> bool {
        let edited = self.settle_request_edit();
        let landed: Vec<u64> = self.proposal_tickets.keys().copied().filter(|t| self.store.finished.contains_key(t)).collect();
        for ticket in &landed {
            let ok = self.store.finished.remove(ticket).unwrap_or(false);
            if let Some((key, held)) = self.proposal_tickets.remove(ticket) {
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
            if !ok && matches!(key, DraftKey::Summary(_)) && self.store.summaries_sent.remove(ticket) {
                self.take_sent(&key, sent.as_deref());
            }
            if !ok {
                if matches!(key, DraftKey::Revise(..)) && self.editing.is_none() {
                    self.editing = Some(key);
                }
                continue;
            }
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

    pub fn editing_request(&self, id: &str) -> Option<&RequestEdit> {
        self.request_edit.as_ref().filter(|e| e.id == id && e.saving.is_none())
    }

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

    fn settle_request_edit(&mut self) -> bool {
        let Some(ticket) = self.request_edit.as_ref().and_then(|e| e.saving) else { return false };
        let Some(ok) = self.store.finished.remove(&ticket) else { return false };
        let theirs = self.store.overtaken.remove(&ticket).and_then(|t| t.get().cloned());
        if ok {
            self.request_edit = None;
        } else if let Some(edit) = &mut self.request_edit {
            edit.saving = None;
            if let Some(theirs) = theirs {
                edit.from.description = theirs;
            }
        }
        true
    }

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
        assert_eq!(placed(&s, &id, "src/export/job.rs:40"), Some((LineKind::Context, Some(39), Some(40))));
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
