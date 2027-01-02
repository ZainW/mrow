use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{Local, Utc};

use super::analysis;
use super::bg::Bg;
use super::cache::{self, Detail, Disk, SavedAccount, SavedQueue};
use super::diff::{self, DiffLine};
use super::forge::{CommitCache, CommitsRead, Forge, QueueResult};
use super::github;
use super::inbox::{self, Event, Notice};
use super::mine::{self, Stack, Standing, Status, WalkStep};
use super::models::*;
use super::prefs;
use super::reviewers;
use super::snooze::{self, Hold, Snooze};
use super::turn::{self, MovedBack, Turn};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Loadable<T> {
    #[default]
    Idle,
    Loading,
    Loaded(T),
    Failed(String),
}

impl<T> Loadable<T> {
    pub fn value(&self) -> Option<&T> {
        match self {
            Loadable::Loaded(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum QueueMode {
    #[default]
    ToReview,
    Reviewed,
    Mine,
    Done,
}

impl QueueMode {
    pub const ALL: [QueueMode; 4] = [QueueMode::ToReview, QueueMode::Reviewed, QueueMode::Mine, QueueMode::Done];

    pub fn title(self) -> &'static str {
        match self {
            QueueMode::ToReview => "To review",
            QueueMode::Reviewed => "Reviewed",
            QueueMode::Mine => "Mine",
            QueueMode::Done => "Done",
        }
    }
}

pub struct QueueSection {
    pub title: &'static str,
    pub items: Vec<MergeRequest>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rail {
    pub first: bool,
    pub last: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MineLine {
    Header(&'static str),
    Item { item: MergeRequest, status: Status, rail: Option<Rail>, place: Option<(usize, usize)> },
    StackHead { key: String, name: String, count: usize, open: bool, merging: bool },
    Folded { key: String, first: String, text: String, rail: Rail },
    Whole { key: String, name: String, text: String },
}

#[derive(Clone, Debug)]
pub struct Walk {
    pub ids: Vec<String>,
    heads: HashMap<String, String>,
    pub target: String,
    pub forge: Forge,
    merged: Vec<String>,
    moved_at: Date,
}

struct Resolving {
    item: MergeRequest,
    thread: Discussion,
    has: bool,
    want: bool,
}

fn mark_resolved(threads: &mut [Discussion], thread: &str, resolved: bool) -> bool {
    let Some(found) = threads.iter_mut().find(|t| t.id == thread) else { return false };
    for note in found.notes.iter_mut().filter(|n| n.resolvable == Some(true)) {
        note.resolved = Some(resolved);
    }
    true
}

const MINE_MAY_BE_CUT_AT: usize = github::MINE_LIMIT;

type Undo = Box<dyn Fn(&mut MergeRequest, &MergeRequest)>;

#[derive(Default)]
struct Outcome {
    reviewed_revision: Option<(String, super::since::ReviewedRevision)>,
    item: Option<(RequestKey, Rc<dyn Fn(&mut MergeRequest)>)>,
    threads: Option<(String, Box<dyn Fn(&mut Vec<Discussion>)>)>,
    line: Option<(String, DiffRefs, Arc<OnceLock<Option<Discussion>>>)>,
    reload_on_failure: bool,
    review_submitted: bool,
    sent: Option<Arc<OnceLock<Sent>>>,
    readies: Option<Readying>,
}

struct Readying {
    key: RequestKey,
    ask: Option<Person>,
    now: Arc<OnceLock<Result<ReviewRequests, String>>>,
}

impl Outcome {
    fn item(item: &MergeRequest, change: impl Fn(&mut MergeRequest) + 'static) -> Self {
        Outcome { item: Some((item.key(), Rc::new(change))), ..Outcome::default() }
    }

    fn threads(item: &MergeRequest, change: impl Fn(&mut Vec<Discussion>) + 'static) -> Self {
        Outcome::default().and_threads(item, change)
    }

    fn and_threads(mut self, item: &MergeRequest, change: impl Fn(&mut Vec<Discussion>) + 'static) -> Self {
        self.threads = Some((item.id.clone(), Box::new(change)));
        self
    }
}

struct Overlay {
    key: RequestKey,
    from: u64,
    change: Rc<dyn Fn(&mut MergeRequest)>,
    saving: Option<Saving>,
}

struct Saving {
    ticket: u64,
    was: MergeRequest,
    undo: Undo,
}

const WALK_PATIENCE_MINUTES: i64 = 45;

#[derive(Clone, Debug, Default)]
pub struct Account {
    pub setting: String,
    pub me: Option<Person>,
    pub open: Vec<MergeRequest>,
    pub done: Vec<MergeRequest>,
    pub mine: Vec<MergeRequest>,
    pub mine_error: Option<String>,
    pub error: Option<String>,
    pub last_refreshed: Option<Date>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Viewed {
    No,
    Yes,
    Changed,
}

pub enum Msg {
    Comparison(analysis::Range, Result<analysis::Comparison, String>),
    ReviewStack(RequestKey, Date, Vec<super::stack::Part>),
    Queue(u64, Forge, Result<QueueResult, String>),
    Diffs { id: String, request: u64, result: Result<(Vec<FileDiff>, Option<DiffRefs>), String> },
    Threads { id: String, request: u64, result: Result<(Vec<Discussion>, bool), String> },
    Resolved { id: String, thread: String, resolved: bool, result: Result<(), String> },
    Done { result: Result<(), String>, message: String, refresh: bool, reload: Option<MergeRequest>, ticket: Option<u64> },
    Commits { id: String, request: u64, read: CommitsRead },
    Jobs { id: String, request: u64, result: Result<Vec<Job>, String> },
    Retried { id: String, job: i64, name: String, was: PipelineStatus, result: Result<(), String> },
    JobLog { key: String, request: u64, result: Result<JobLog, String> },
    NoteChanged { id: String, was: Discussion, at: usize, deleted: bool, ticket: u64, result: Result<(), String> },
    People { key: (String, String), result: Result<Vec<Person>, String> },
    Edited { result: Result<(), String>, message: String, ticket: u64 },
    FileText { key: String, request: u64, result: Result<String, String> },
    Cached { id: String, requests: (u64, u64), detail: Option<Box<Detail>> },
}

pub struct Store {
    pub accounts: BTreeMap<Forge, Account>,
    pub forge: Forge,
    pub all_accounts: bool,
    pub is_loading: bool,
    pub mode: QueueMode,
    pub filter: String,
    pub author_filter: Option<String>,
    pub mine_filter: Option<Standing>,
    pub open_stacks: HashSet<String>,
    pub(crate) review_stacks: HashMap<RequestKey, (Date, Vec<super::stack::Part>)>,
    pub walks: Vec<Walk>,
    resolving: HashMap<(String, String), Resolving>,
    settled: HashMap<(String, String), bool>,
    pub selected_id: Option<String>,
    pub windowed: Vec<String>,
    pub tabs: Vec<String>,
    pub closed: Vec<String>,
    pub last_seen: BTreeMap<String, f64>,
    pub inbox: Vec<Event>,
    pub holds: BTreeMap<String, Snooze>,
    pub snoozed_open: bool,
    pub moved_back: BTreeMap<String, MovedBack>,
    pub waiting_open: bool,
    badge_stale: bool,
    merged_here: HashSet<String>,
    pub seen_before: HashMap<String, f64>,
    pub viewed_files: BTreeMap<String, BTreeMap<String, i64>>,
    pub commit_marks: BTreeMap<String, BTreeMap<String, CommitMark>>,
    pub commits: HashMap<String, Loadable<Rc<CommitSet>>>,
    commit_cache: Arc<Mutex<CommitCache>>,
    commit_crawls: HashMap<String, Arc<AtomicBool>>,
    pub diffs: HashMap<String, Loadable<Rc<Vec<FileDiff>>>>,
    pub discussions: HashMap<String, Loadable<Rc<Vec<Discussion>>>>,
    /// Threads shown from the answer to their post, by request and first note, until a list has them.
    unlisted: HashSet<(String, i64)>,
    pending_reviews: HashSet<String>,
    review_notes: HashMap<String, String>,
    verdicts_owed: HashSet<String>,
    pub summaries_sent: HashSet<u64>,
    pub diff_refs: HashMap<String, DiffRefs>,
    pub comparison: Option<(analysis::Range, Loadable<Rc<analysis::Comparison>>)>,
    pub scope: Option<analysis::Range>,
    pub scoped_marks: HashSet<String>,
    pub viewed_revision: u64,
    pub scoped_files: Option<Loadable<Rc<Vec<FileDiff>>>>,
    pub expanded_notes: HashSet<String>,
    pub busy: Option<String>,
    #[cfg(test)]
    pub toast: Option<String>,
    #[cfg(test)]
    pub asked_resolved: Vec<(String, bool)>,
    pub offline: bool,
    fetching: BTreeMap<Forge, u64>, // each forge being fetched, and the number of that fetch
    stale_fetches: BTreeSet<Forge>,
    first_result: Option<(u64, Forge, bool)>,
    refresh_again: BTreeMap<Forge, Rc<Cell<usize>>>,
    notice_budget: BTreeMap<Forge, Rc<Cell<usize>>>,
    slowdowns: super::limits::Slowdowns,
    refresh_gen: u64,
    overlays: Vec<Overlay>,
    outcomes: HashMap<u64, Outcome>,
    #[cfg(test)]
    pub answer: Option<Result<(), String>>,
    #[cfg(test)]
    pub host_says: Option<Result<ReviewRequests, String>>,
    requests: HashMap<String, u64>,
    pub finished: HashMap<u64, bool>,
    pub overtaken: HashMap<u64, Arc<OnceLock<String>>>,
    next_ticket: u64,
    pub bg: Bg<Msg>,
    said: Vec<Said>,
    pub jobs: HashMap<String, Loadable<Rc<Vec<Job>>>>,
    pub job_logs: HashMap<String, Loadable<Rc<JobLog>>>,
    pub open_logs: HashSet<String>,
    jobs_poll: Option<(String, f64)>,
    polling: HashMap<String, u64>,
    pub people: HashMap<(String, String), Loadable<Rc<Vec<Person>>>>,
    pub file_texts: HashMap<String, Loadable<Rc<Vec<String>>>>,
    pub fetched_ahead: HashMap<String, Date>,
    ahead_for_selection: HashSet<String>,
    saved: cache::Saved,
}

impl Default for Store {
    fn default() -> Self {
        let p = prefs::get();
        Store {
            accounts: BTreeMap::new(),
            forge: p.active_forge,
            all_accounts: p.all_accounts,
            is_loading: false,
            mode: QueueMode::ToReview,
            filter: String::new(),
            author_filter: None,
            mine_filter: None,
            open_stacks: HashSet::new(),
            review_stacks: HashMap::new(),
            walks: Vec::new(),
            resolving: HashMap::new(),
            settled: HashMap::new(),
            selected_id: None,
            windowed: Vec::new(),
            tabs: p.tabs,
            closed: Vec::new(),
            last_seen: p.last_seen,
            inbox: p.inbox,
            holds: p.snoozed,
            snoozed_open: false,
            moved_back: p.moved_back,
            waiting_open: false,
            badge_stale: false,
            merged_here: HashSet::new(),
            seen_before: HashMap::new(),
            viewed_files: p.viewed_files,
            commit_marks: p.commit_marks,
            commits: HashMap::new(),
            commit_cache: Arc::default(),
            commit_crawls: HashMap::new(),
            diffs: HashMap::new(),
            discussions: HashMap::new(),
            unlisted: HashSet::new(),
            pending_reviews: HashSet::new(),
            review_notes: HashMap::new(),
            verdicts_owed: HashSet::new(),
            summaries_sent: HashSet::new(),
            diff_refs: HashMap::new(),
            comparison: None,
            scope: None,
            scoped_marks: HashSet::new(),
            viewed_revision: 0,
            scoped_files: None,
            expanded_notes: HashSet::new(),
            busy: None,
            #[cfg(test)]
            toast: None,
            #[cfg(test)]
            asked_resolved: Vec::new(),
            offline: false,
            fetching: BTreeMap::new(),
            stale_fetches: BTreeSet::new(),
            first_result: None,
            refresh_again: BTreeMap::new(),
            notice_budget: BTreeMap::new(),
            slowdowns: Default::default(),
            refresh_gen: 0,
            overlays: Vec::new(),
            outcomes: HashMap::new(),
            #[cfg(test)]
            answer: None,
            #[cfg(test)]
            host_says: None,
            requests: HashMap::new(),
            finished: HashMap::new(),
            overtaken: HashMap::new(),
            next_ticket: 0,
            bg: Bg::default(),
            said: Vec::new(),
            jobs: HashMap::new(),
            job_logs: HashMap::new(),
            open_logs: HashSet::new(),
            jobs_poll: None,
            polling: HashMap::new(),
            people: HashMap::new(),
            file_texts: HashMap::new(),
            fetched_ahead: HashMap::new(),
            ahead_for_selection: HashSet::new(),
            saved: cache::Saved::default(),
        }
    }
}

impl Store {
    pub fn open(&self) -> &[MergeRequest] {
        self.accounts.get(&self.forge).map_or(&[], |a| &a.open)
    }

    pub fn done(&self) -> &[MergeRequest] {
        self.accounts.get(&self.forge).map_or(&[], |a| &a.done)
    }

    pub fn noun(&self) -> &'static str {
        if self.combined() { "request" } else { self.forge.noun() }
    }

    pub fn combined(&self) -> bool {
        self.all_accounts && self.forges().len() > 1
    }

    pub fn viewed_forges(&self) -> Vec<Forge> {
        if self.combined() { self.forges() } else { vec![self.forge] }
    }

    pub fn open_view(&self) -> Vec<&MergeRequest> {
        self.viewed_forges().iter().filter_map(|f| self.accounts.get(f)).flat_map(|a| &a.open).collect()
    }

    pub fn done_view(&self) -> Vec<&MergeRequest> {
        self.viewed_forges().iter().filter_map(|f| self.accounts.get(f)).flat_map(|a| &a.done).collect()
    }

    pub fn mine_view(&self) -> Vec<&MergeRequest> {
        self.viewed_forges().iter().filter_map(|f| self.accounts.get(f)).flat_map(|a| &a.mine).collect()
    }

    pub fn me(&self) -> Option<&Person> {
        self.me_of(self.forge)
    }

    pub fn me_of(&self, forge: Forge) -> Option<&Person> {
        self.accounts.get(&forge).and_then(|a| a.me.as_ref())
    }

    pub fn last_refreshed(&self) -> Option<Date> {
        self.viewed_forges().iter().filter_map(|f| self.accounts.get(f).and_then(|a| a.last_refreshed)).min()
    }

    pub fn error(&self) -> Option<String> {
        if prefs::read(|p| p.enabled_forges().is_empty()) {
            return Some("Turn on GitLab or GitHub in Settings.".into());
        }
        let errors: Vec<String> = self.viewed_forges().iter().filter_map(|f| self.accounts.get(f).and_then(|a| a.error.clone())).collect();
        (errors.len() == self.viewed_forges().len()).then(|| errors.into_iter().next()).flatten()
    }

    pub fn is_offline(&self, forge: Forge) -> bool {
        self.accounts.get(&forge).is_some_and(|a| a.error.is_some())
    }

    pub fn forges(&self) -> Vec<Forge> {
        prefs::read(|p| p.enabled_forges())
    }

    pub fn waiting_count(&self, forge: Forge) -> usize {
        let drafts = prefs::read(|p| p.show_drafts);
        self.accounts.get(&forge).map_or(0, |a| a.open.iter().filter(|m| self.turn_of(m).to_review() && (drafts || !m.draft) && !self.is_held(m)).count())
    }

    pub fn switch_forge(&mut self, forge: Forge) {
        let was_combined = std::mem::replace(&mut self.all_accounts, false);
        if was_combined {
            self.save_all_accounts();
        }
        if forge == self.forge && !was_combined {
            return;
        }
        if forge != self.forge {
            self.set_forge(forge);
        }
        if self.selected().is_some_and(|s| s.kind() == forge) {
            return;
        }
        let next = self.tab_items().into_iter().find(|m| m.kind() == forge).map(|m| m.id).or_else(|| self.visible_items().first().map(|m| m.id.clone()));
        self.select(next);
    }

    pub fn set_all_accounts(&mut self, on: bool) {
        if on == self.all_accounts || (on && self.forges().len() < 2) {
            return;
        }
        self.all_accounts = on;
        self.author_filter = None;
        self.save_all_accounts();
        if !on && self.selected().is_some_and(|s| s.kind() != self.forge) {
            let forge = self.forge;
            let next = self.tab_items().into_iter().find(|m| m.kind() == forge).map(|m| m.id).or_else(|| self.visible_items().first().map(|m| m.id.clone()));
            self.select(next);
        }
    }

    fn save_all_accounts(&self) {
        if !self.offline {
            let on = self.all_accounts;
            prefs::update(|p| p.all_accounts = on);
        }
    }

    fn set_forge(&mut self, forge: Forge) {
        self.forge = forge;
        if !self.offline {
            prefs::update(|p| p.active_forge = forge);
        }
        self.author_filter = None;
    }

    fn every_item(&self) -> impl Iterator<Item = &MergeRequest> {
        self.accounts.values().flat_map(|a| a.open.iter().chain(&a.done).chain(&a.mine))
    }

    pub fn every_id(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for item in self.every_item() {
            if !ids.contains(&item.id) {
                ids.push(item.id.clone());
            }
        }
        ids
    }

    pub fn item(&self, id: &str) -> Option<&MergeRequest> {
        self.every_item().find(|m| m.id == id)
    }

    #[cfg(test)]
    pub fn item_by_iid(&self, forge: Forge, iid: &str) -> Option<MergeRequest> {
        self.every_item().find(|m| m.kind() == forge && m.iid == iid).cloned()
    }

    pub fn selected(&self) -> Option<&MergeRequest> {
        self.item(self.selected_id.as_deref()?)
    }

    pub fn comparison_range(&self, id: &str) -> Option<analysis::Range> {
        let refs = self.diff_refs.get(id)?;
        let item = self.item(id)?;
        let from = prefs::read(|p| p.review_checkpoints.get(&item.web_url).cloned()).unwrap_or_else(|| refs.base_sha.clone());
        Some(analysis::Range { id: id.into(), from, to: refs.head_sha.clone() })
    }

    pub fn scoped(&self, id: &str) -> bool {
        let Some(range) = self.scope.as_ref().filter(|r| r.id == id) else { return false };
        self.scoped_files.is_some()
            && self.diff_refs.get(id).is_some_and(|r| r.head_sha == range.to)
            && self.item(id).is_some_and(|m| {
                m.is_open()
                    && !self.is_mine(m)
                    && prefs::read(|p| p.experimental_guided_review && !p.commits_mode && p.review_checkpoints.get(&m.web_url) == Some(&range.from))
            })
    }

    pub fn review_files(&self, id: &str) -> Option<&Loadable<Rc<Vec<FileDiff>>>> {
        if self.scoped(id)
            && let Some(files) = &self.scoped_files
        {
            return Some(files);
        }
        self.diffs.get(id)
    }

    pub fn compare(&mut self, scoped: bool) {
        let Some(item) = self.selected() else { return };
        let Some(range) = self.comparison_range(&item.id) else { return };
        if !prefs::read(|p| p.experimental_guided_review) {
            return;
        }
        let project = item.project_path.clone();
        self.scope = scoped.then(|| range.clone());
        if self.comparison.as_ref().is_some_and(|(r, v)| *r == range && matches!(v, Loadable::Loaded(_) | Loadable::Loading)) {
            return;
        }
        if self.offline {
            self.scope = None;
            return;
        }
        self.expanded_notes.clear();
        self.scoped_files = None;
        self.scoped_marks.clear();
        self.comparison = Some((range.clone(), Loadable::Loading));
        self.bg.spawn(move || {
            let result = super::ask::checkouts::find(&project)
                .ok_or_else(|| "No local clone found. Choose the project folder in Ask and retry.".to_string())
                .and_then(|dir| analysis::compare(&dir, &range));
            Msg::Comparison(range, result)
        });
    }

    fn listed(&self, mode: QueueMode) -> Vec<&MergeRequest> {
        let drafts = prefs::read(|p| p.show_drafts);
        match mode {
            QueueMode::ToReview => self.open_view().into_iter().filter(|m| self.turn_of(m).to_review() && (drafts || !m.draft) && !self.is_held(m)).collect(),
            QueueMode::Reviewed => self.open_view().into_iter().filter(|m| self.turn_of(m) == Turn::Done).collect(),
            QueueMode::Mine => self.mine_listed().collect(),
            QueueMode::Done => self.done_view(),
        }
    }

    pub fn items(&self, mode: QueueMode) -> Vec<MergeRequest> {
        let oldest = prefs::read(|p| p.oldest_first);
        let mut items: Vec<&MergeRequest> = self.listed(mode);
        let key = |m: &MergeRequest| match mode {
            QueueMode::Done => m.finished_at(),
            QueueMode::ToReview => self.came_back_at(m).map_or(m.requested_at, |(at, _)| at),
            _ => m.requested_at,
        };
        items.sort_by(|a, b| if oldest { key(a).cmp(&key(b)) } else { key(b).cmp(&key(a)) });
        items.into_iter().cloned().collect()
    }

    pub fn sections(&self) -> Vec<QueueSection> {
        let query = self.filter.trim().to_lowercase();
        let mut sections: Vec<QueueSection> = Vec::new();
        for item in self.items(self.mode) {
            if !(query.is_empty() || matches(&item, &query)) {
                continue;
            }
            if self.author_filter.as_ref().is_some_and(|a| *a != item.author.username) {
                continue;
            }
            let title = if self.mode == QueueMode::ToReview && self.turn_of(&item) == Turn::CameBack {
                CAME_BACK
            } else {
                bucket(if self.mode == QueueMode::Done { item.finished_at() } else { item.requested_at })
            };
            match sections.iter_mut().find(|s| s.title == title) {
                Some(s) => s.items.push(item),
                None => sections.push(QueueSection { title, items: vec![item] }),
            }
        }
        if let Some(at) = sections.iter().position(|s| s.title == CAME_BACK) {
            sections[..=at].rotate_right(1);
        }
        sections
    }

    pub fn turn_of(&self, item: &MergeRequest) -> Turn {
        Turn::of(item, self.moved_back.get(&item.id))
    }

    pub fn came_back_at(&self, item: &MergeRequest) -> Option<(Date, bool)> {
        turn::came_back(item, self.moved_back.get(&item.id))
    }

    pub fn visible_items(&self) -> Vec<MergeRequest> {
        let mut items: Vec<MergeRequest> = if self.mode == QueueMode::Mine {
            self.mine_lines()
                .into_iter()
                .filter_map(|l| match l {
                    MineLine::Item { item, .. } => Some(item),
                    _ => None,
                })
                .collect()
        } else {
            self.sections().into_iter().flat_map(|s| s.items).collect()
        };
        if self.waiting_open {
            items.extend(self.waiting_items());
        }
        if self.snoozed_open {
            items.extend(self.held_items().into_iter().map(|(m, _)| m));
        }
        items
    }

    pub fn count(&self, mode: QueueMode) -> usize {
        if mode == QueueMode::Mine {
            return self.mine_listed().filter(|m| self.status_of(m).standing.on_me()).count();
        }
        self.listed(mode).len()
    }

    pub fn mine(&self) -> &[MergeRequest] {
        self.accounts.get(&self.forge).map_or(&[], |a| &a.mine)
    }

    fn mine_listed(&self) -> impl Iterator<Item = &MergeRequest> {
        self.mine_view().into_iter().filter(|m| m.is_open() && !self.is_held(m))
    }

    pub fn mine_error(&self) -> Option<&str> {
        self.viewed_forges().iter().find_map(|f| self.accounts.get(f).and_then(|a| a.mine_error.as_deref()))
    }

    pub fn is_mine(&self, item: &MergeRequest) -> bool {
        self.accounts.get(&item.forge).is_some_and(|a| a.mine.iter().any(|m| m.id == item.id))
    }

    fn open_in(&self, forge: Forge) -> Vec<&MergeRequest> {
        self.accounts.get(&forge).map(|a| a.mine.iter().chain(&a.open).collect()).unwrap_or_default()
    }

    pub fn status_of(&self, item: &MergeRequest) -> Status {
        let status = mine::status(item, None);
        // Only a ready request can be held by what it sits on, so look that up only then.
        if status.standing != Standing::Ready {
            return status;
        }
        let all = self.open_in(item.forge);
        mine::status(item, mine::below(item, &all))
    }

    pub fn stack_of(&self, item: &MergeRequest) -> Option<(Stack, Vec<MergeRequest>)> {
        let all = self.open_in(item.forge);
        let stack = mine::stacks(&all).into_iter().find(|s| s.ids.contains(&item.id))?;
        let parts = stack.ids.iter().filter_map(|id| all.iter().find(|m| &m.id == id).map(|m| (*m).clone())).collect();
        Some((stack, parts))
    }

    pub fn mine_count(&self, filter: Standing) -> usize {
        self.mine_listed().filter(|m| self.status_of(m).standing.group() == filter).count()
    }

    pub fn toggle_stack(&mut self, key: &str) {
        if !self.open_stacks.remove(key) {
            self.open_stacks.insert(key.to_string());
        }
    }

    pub fn unfold_stacks(&mut self, open: bool) {
        let refs = self.mine_view();
        let stacks = mine::stacks(&refs);
        let selected = self.selected_id.as_deref();
        let keys: Vec<String> = match stacks.iter().find(|s| selected.is_some_and(|id| s.ids.iter().any(|i| i == id))) {
            Some(stack) => vec![stack.key.clone()],
            None => stacks.into_iter().map(|s| s.key).collect(),
        };
        for key in keys {
            if open {
                self.open_stacks.insert(key);
            } else {
                self.open_stacks.remove(&key);
            }
        }
    }

    pub fn mine_lines(&self) -> Vec<MineLine> {
        let query = self.filter.trim().to_lowercase();
        let all: Vec<(&MergeRequest, Status)> = self.mine_listed().map(|m| (m, self.status_of(m))).collect();
        let refs: Vec<&MergeRequest> = all.iter().map(|(m, _)| *m).collect();
        let stacks = mine::stacks(&refs);
        let place = |id: &str| stacks.iter().find_map(|s| s.ids.iter().position(|i| i == id).map(|at| (at + 1, s.ids.len())));
        let newest_first =
            |a: &(&MergeRequest, Status), b: &(&MergeRequest, Status)| a.1.standing.rank().cmp(&b.1.standing.rank()).then(b.0.updated_at.cmp(&a.0.updated_at));
        let mut lines = Vec::new();

        if self.mine_filter.is_some() || !query.is_empty() {
            let mut found: Vec<&(&MergeRequest, Status)> =
                all.iter().filter(|(m, st)| self.mine_filter.is_none_or(|f| st.standing.group() == f) && (query.is_empty() || matches(m, &query))).collect();
            found.sort_by(|a, b| newest_first(a, b));
            if !found.is_empty() {
                lines.push(MineLine::Header(self.mine_filter.map_or("Matches", Standing::label)));
            }
            lines.extend(found.into_iter().map(|(m, st)| MineLine::Item { item: (*m).clone(), status: st.clone(), rail: None, place: place(&m.id) }));
            return lines;
        }

        let mut units: Vec<(Vec<&(&MergeRequest, Status)>, Option<&Stack>)> = Vec::new();
        for stack in &stacks {
            units.push((stack.ids.iter().filter_map(|id| all.iter().find(|(m, _)| &m.id == id)).collect(), Some(stack)));
        }
        units.extend(all.iter().filter(|(m, _)| place(&m.id).is_none()).map(|one| (vec![one], None)));
        let best = |unit: &Vec<&(&MergeRequest, Status)>| unit.iter().copied().min_by(|a, b| newest_first(a, b)).map(|(m, st)| (st.standing, m.updated_at));
        units.sort_by(|a, b| {
            let (a, b) = (best(&a.0), best(&b.0));
            a.map(|x| x.0.rank()).cmp(&b.map(|x| x.0.rank())).then(b.map(|x| x.1).cmp(&a.map(|x| x.1)))
        });
        let section = |standing: Standing| match standing {
            s if s.on_me() => "Your move",
            Standing::Draft => "Drafts",
            _ => "Waiting on reviewers",
        };
        let mut title = "";
        for (parts, stack) in units {
            let Some((standing, _)) = best(&parts) else { continue };
            if section(standing) != title {
                title = section(standing);
                lines.push(MineLine::Header(title));
            }
            let Some(stack) = stack else {
                let (m, st) = parts[0];
                lines.push(MineLine::Item { item: (*m).clone(), status: st.clone(), rail: None, place: None });
                continue;
            };
            let open = self.open_stacks.contains(&stack.key);
            let shown = |(m, st): &(&MergeRequest, Status)| open || st.standing.on_me() || self.selected_id.as_deref() == Some(m.id.as_str());
            let tally = |parts: &[&(&MergeRequest, Status)]| {
                let mut counts: Vec<(&str, usize)> = Vec::new();
                for (_, st) in parts {
                    match counts.iter_mut().find(|(w, _)| *w == st.standing.word()) {
                        Some(c) => c.1 += 1,
                        None => counts.push((st.standing.word(), 1)),
                    }
                }
                counts.iter().map(|(w, n)| format!("{n} {w}")).collect::<Vec<_>>().join(", ")
            };
            if !parts.iter().any(|p| shown(p)) {
                lines
                    .push(MineLine::Whole { key: stack.key.clone(), name: stack.name.clone(), text: format!("Stack of {} · {}", parts.len(), tally(&parts)) });
                continue;
            }
            let merging = stack.ids.iter().any(|id| self.walk_of(id).is_some());
            lines.push(MineLine::StackHead { key: stack.key.clone(), name: stack.name.clone(), count: parts.len(), open, merging });
            let from = lines.len();
            let mut run: Vec<&(&MergeRequest, Status)> = Vec::new();
            let rail = Rail { first: false, last: false };
            let fold = |run: &mut Vec<&(&MergeRequest, Status)>, lines: &mut Vec<MineLine>| {
                if let Some((first, _)) = run.first() {
                    let text = format!("{} more · {}", run.len(), tally(run));
                    lines.push(MineLine::Folded { key: stack.key.clone(), first: first.id.clone(), text, rail });
                    run.clear();
                }
            };
            for part in parts {
                if shown(part) {
                    fold(&mut run, &mut lines);
                    lines.push(MineLine::Item { item: (*part.0).clone(), status: part.1.clone(), rail: Some(rail), place: None });
                } else {
                    run.push(part);
                }
            }
            fold(&mut run, &mut lines);
            let last = lines.len() - 1;
            for (i, line) in lines.iter_mut().enumerate().skip(from) {
                if let MineLine::Item { rail: Some(r), .. } | MineLine::Folded { rail: r, .. } = line {
                    *r = Rail { first: i == from, last: i == last };
                }
            }
        }
        lines
    }

    pub fn authors(&self) -> Vec<(Person, usize)> {
        let mut counts: Vec<(Person, usize)> = Vec::new();
        for item in self.items(self.mode) {
            match counts.iter_mut().find(|(p, _)| p.username == item.author.username) {
                Some(c) => c.1 += 1,
                None => counts.push((item.author.clone(), 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
        counts
    }

    pub fn unread(&self, item: &MergeRequest) -> bool {
        if self.is_mine(item) { self.has_news(&item.id) } else { self.is_unread(item) }
    }

    pub fn is_unread(&self, item: &MergeRequest) -> bool {
        if !item.is_open() {
            return false;
        }
        match self.last_seen.get(&item.id) {
            None => true,
            Some(seen) => item.updated_at.timestamp() as f64 > *seen,
        }
    }

    pub fn select(&mut self, id: Option<String>) {
        if id != self.selected_id {
            self.ahead_for_selection.clear();
            if let Some(id) = &id {
                self.start_visit(id);
                self.forget_failed_people(id);
            }
        }
        self.selected_id = id;
        let Some(item) = self.selected().cloned() else { return };
        self.mark_seen(&item);
        self.mark_request_done(&item.id);
        if !self.combined() && item.kind() != self.forge {
            self.set_forge(item.kind());
        }
        if self.fetched_ahead.remove(&item.id).is_some_and(|at| stale_ahead(at, Utc::now())) {
            self.load_discussions(&item);
        }
        self.load_details_if_needed(&item);
        self.load_review_stack(&item);
        self.keep_detail(&item.id);
        self.fetch_ahead();
    }

    pub fn show_in_window(&mut self, id: &str) {
        let Some(item) = self.item(id).cloned() else { return };
        if !self.windowed.iter().any(|w| w == id) {
            self.windowed.push(id.to_string());
        }
        if self.selected_id.as_deref() != Some(id) {
            self.start_visit(id);
        }
        self.mark_seen(&item);
        self.mark_request_done(&item.id);
        self.load_details_if_needed(&item);
        self.load_review_stack(&item);
    }

    pub fn leave_window(&mut self, id: &str) {
        self.windowed.retain(|w| w != id);
    }

    fn forget_failed_people(&mut self, id: &str) {
        let Some((project, _)) = self.item(id).map(|item| Store::people_key(item, "")) else { return };
        self.people.retain(|(found_in, _), found| *found_in != project || !matches!(found, Loadable::Failed(_)));
    }

    fn start_visit(&mut self, id: &str) {
        match self.last_seen.get(id) {
            Some(&at) => self.seen_before.insert(id.to_string(), at),
            None => self.seen_before.remove(id),
        };
    }

    pub fn listed_everywhere(&self) -> Vec<(&MergeRequest, QueueMode)> {
        let drafts = prefs::read(|p| p.show_drafts);
        let mut found: Vec<(&MergeRequest, QueueMode)> = Vec::new();
        for account in self.forges().iter().filter_map(|f| self.accounts.get(f)) {
            let known = |found: &Vec<(&MergeRequest, QueueMode)>, m: &MergeRequest| found.iter().any(|(f, _)| f.id == m.id);
            for m in account.mine.iter().filter(|m| m.is_open()) {
                found.push((m, QueueMode::Mine));
            }
            for m in &account.open {
                if known(&found, m) {
                    continue;
                }
                if self.turn_of(m) == Turn::Done {
                    found.push((m, QueueMode::Reviewed));
                } else if drafts || !m.draft {
                    found.push((m, QueueMode::ToReview));
                }
            }
            for m in &account.done {
                if !known(&found, m) {
                    found.push((m, QueueMode::Done));
                }
            }
        }
        found
    }

    pub fn go_to(&mut self, id: &str, mode: QueueMode) {
        let Some(item) = self.item(id).cloned() else { return };
        if !self.combined() && item.kind() != self.forge {
            self.set_forge(item.kind());
        }
        self.mode = mode;
        if !self.visible_items().iter().any(|m| m.id == id) {
            self.filter.clear();
            self.author_filter = None;
            self.mine_filter = None;
            if self.is_held(&item) {
                self.snoozed_open = true;
            }
            if self.waits(&item) {
                self.waiting_open = true;
            }
        }
        self.select(Some(id.to_string()));
    }

    pub fn set_folds_open(&mut self, open: bool) {
        if !open && self.selected().is_some_and(|m| self.is_held(m) || self.waits(m)) {
            self.snoozed_open = false;
            self.waiting_open = false;
            if let Some(last) = self.visible_items().pop() {
                self.select(Some(last.id));
            }
        }
        self.snoozed_open = open;
        self.waiting_open = open;
    }

    pub fn select_offset(&mut self, offset: i64) {
        let items = self.visible_items();
        if items.is_empty() {
            return;
        }
        let index = self.selected_id.as_ref().and_then(|id| items.iter().position(|m| &m.id == id));
        let next = match index {
            None => 0,
            Some(i) => (i as i64 + offset).clamp(0, items.len() as i64 - 1) as usize,
        };
        self.select(Some(items[next].id.clone()));
    }

    pub(crate) fn loaded_tabs(&self) -> impl Iterator<Item = &MergeRequest> {
        self.tabs.iter().filter_map(|id| self.item(id))
    }

    pub fn tab_items(&self) -> Vec<MergeRequest> {
        self.loaded_tabs().cloned().collect()
    }

    fn save_tabs(&self) {
        if !self.offline {
            let tabs = self.tabs.clone();
            prefs::update(|p| p.tabs = tabs);
        }
    }

    pub fn open_tab(&mut self, id: &str, activate: bool) {
        if !self.tabs.iter().any(|t| t == id) {
            self.tabs.push(id.to_string());
            self.save_tabs();
        }
        if activate {
            self.select(Some(id.to_string()));
        }
    }

    pub fn close_tab(&mut self, id: &str) {
        let index = self.tabs.iter().position(|t| t == id);
        if let Some(i) = index {
            self.tabs.remove(i);
            self.save_tabs();
        }
        self.closed.push(id.to_string());
        if self.selected_id.as_deref() != Some(id) {
            return;
        }
        let next = match index {
            Some(i) => self.tabs[i..]
                .iter()
                .find(|id| self.item(id.as_str()).is_some())
                .or_else(|| self.tabs[..i].iter().rev().find(|id| self.item(id.as_str()).is_some()))
                .cloned(),
            None => self.tabs.iter().rev().find(|id| self.item(id.as_str()).is_some()).cloned(),
        };
        self.select(next);
    }

    pub fn close_other_tabs(&mut self, id: &str) {
        let mut closing: Vec<String> = self.loaded_tabs().filter(|m| m.id != id).map(|m| m.id.clone()).collect();
        if let Some(selected) = &self.selected_id
            && selected.as_str() != id
            && !self.tabs.contains(selected)
            && self.item(selected).is_some()
        {
            closing.push(selected.clone());
        }
        self.closed.extend(closing);
        let tabs: Vec<String> = self.tabs.iter().filter(|t| t.as_str() == id || self.item(t.as_str()).is_none()).cloned().collect();
        self.tabs = tabs;
        self.save_tabs();
        self.select(Some(id.to_string()));
    }

    pub fn move_tab(&mut self, id: &str, to: usize) {
        let places: Vec<usize> = (0..self.tabs.len()).filter(|&i| self.item(&self.tabs[i]).is_some()).collect();
        let mut shown: Vec<String> = places.iter().map(|&i| self.tabs[i].clone()).collect();
        let Some(from) = shown.iter().position(|t| t == id) else { return };
        let to = to.min(shown.len() - 1);
        if from == to {
            return;
        }
        let tab = shown.remove(from);
        shown.insert(to, tab);
        for (place, tab) in places.into_iter().zip(shown) {
            self.tabs[place] = tab;
        }
        self.save_tabs();
    }

    pub fn select_tab(&mut self, offset: i64) {
        let next = {
            let loaded: Vec<&MergeRequest> = self.loaded_tabs().collect();
            if loaded.is_empty() {
                return;
            }
            let index = self.selected_id.as_deref().and_then(|id| loaded.iter().position(|m| m.id == id));
            let next = match index {
                None => {
                    if offset > 0 {
                        0
                    } else {
                        loaded.len() - 1
                    }
                }
                Some(i) => (i as i64 + offset).rem_euclid(loaded.len() as i64) as usize,
            };
            loaded[next].id.clone()
        };
        self.select(Some(next));
    }

    pub fn set_mode(&mut self, mode: QueueMode) {
        self.mode = mode;
        let visible = self.visible_items();
        if self.selected_id.as_ref().is_some_and(|id| visible.iter().any(|m| &m.id == id)) {
            return;
        }
        self.select(visible.first().map(|m| m.id.clone()));
    }

    fn mark_seen(&mut self, item: &MergeRequest) {
        let now = Utc::now().timestamp() as f64;
        self.last_seen.insert(item.id.clone(), now.max(item.updated_at.timestamp() as f64));
        let keep = self.keep_mark();
        self.last_seen.retain(|k, _| keep(k));
        if !self.offline {
            let seen = self.last_seen.clone();
            prefs::update(|p| p.last_seen = seen);
        }
    }

    pub fn mark_all_seen(&mut self) {
        let now = Utc::now().timestamp() as f64;
        for item in self.open_view().into_iter().cloned().collect::<Vec<_>>() {
            self.last_seen.insert(item.id.clone(), now.max(item.updated_at.timestamp() as f64));
        }
        if !self.offline {
            let seen = self.last_seen.clone();
            prefs::update(|p| p.last_seen = seen);
        }
    }

    pub fn is_fresh(&self, item: &MergeRequest, note: &Note) -> bool {
        let Some(&seen) = self.seen_before.get(&item.id) else { return false };
        !note.system
            && self.accounts.get(&item.forge).and_then(|account| account.me.as_ref()).is_none_or(|me| me.username != note.author.username)
            && note.created_at.timestamp() as f64 > seen
    }

    pub fn has_fresh(&self, item: &MergeRequest, thread: &Discussion) -> bool {
        thread.notes.iter().any(|n| self.is_fresh(item, n))
    }

    fn viewed_digest(&self, file: &FileDiff, item: &MergeRequest) -> Option<i64> {
        if !file.missing {
            return Some(file.digest);
        }
        let base = &self.diff_refs.get(&item.id)?.base_sha;
        (file.digest != fnv1a("\0missing") && !base.is_empty()).then(|| fnv1a(&format!("{}\0{base}", file.digest)))
    }

    pub fn viewed(&self, file: &FileDiff, item: &MergeRequest) -> Viewed {
        let digest = self.viewed_digest(file, item);
        match self.viewed_files.get(&item.id).and_then(|f| f.get(&file.id())) {
            None => Viewed::No,
            Some(d) if Some(*d) == digest => Viewed::Yes,
            Some(_) => Viewed::Changed,
        }
    }

    pub fn viewed_count(&self, files: &[FileDiff], item: &MergeRequest) -> usize {
        match self.viewed_files.get(&item.id) {
            Some(marked) if !marked.is_empty() => files.iter().filter(|f| self.viewed_digest(f, item).is_some_and(|d| marked.get(&f.id()) == Some(&d))).count(),
            _ => 0,
        }
    }

    pub fn set_viewed(&mut self, on: bool, file: &FileDiff, item: &MergeRequest) -> bool {
        let digest = self.viewed_digest(file, item);
        if on && digest.is_none() {
            self.show("GitHub didn’t send this file’s changes, so it can’t be marked as viewed.");
            return false;
        }
        self.viewed_revision += 1;
        let files = self.viewed_files.entry(item.id.clone()).or_default();
        if on {
            if let Some(digest) = digest {
                files.insert(file.id(), digest);
            }
        } else {
            files.remove(&file.id());
        }
        if files.is_empty() {
            self.viewed_files.remove(&item.id);
        }
        let keep = self.keep_mark();
        self.viewed_files.retain(|k, _| keep(k));
        if !self.offline {
            let viewed = self.viewed_files.clone();
            prefs::update(|p| p.viewed_files = viewed);
        }
        true
    }

    pub fn commit_mark(&self, item: &MergeRequest, sha: &str) -> Option<CommitMark> {
        self.commit_marks.get(&item.id)?.get(sha).copied()
    }

    pub fn commit_counts(&self, item: &MergeRequest, set: &CommitSet) -> (usize, usize) {
        let marks = self.commit_marks.get(&item.id);
        let count = |mark| set.commits.iter().filter(|c| marks.and_then(|m| m.get(&c.sha)) == Some(&mark)).count();
        (count(CommitMark::Viewed), count(CommitMark::Skipped))
    }

    pub fn set_commit_mark(&mut self, item: &MergeRequest, sha: &str, mark: Option<CommitMark>) -> bool {
        if self.commits.get(&item.id).and_then(Loadable::value).is_some_and(|set| set.loading()) {
            return false;
        }
        let marks = self.commit_marks.entry(item.id.clone()).or_default();
        match mark {
            Some(mark) => marks.insert(sha.to_string(), mark),
            None => marks.remove(sha),
        };
        if marks.is_empty() {
            self.commit_marks.remove(&item.id);
        }
        let keep = self.keep_mark();
        self.commit_marks.retain(|k, _| keep(k));
        if !self.offline {
            let marks = self.commit_marks.clone();
            prefs::update(|p| p.commit_marks = marks);
        }
        true
    }

    /// Reads a request's commits, and stops reading those of requests no window shows (`on_screen`).
    pub fn load_commits_if_needed(&mut self, item: &MergeRequest, on_screen: &[String]) {
        if self.offline || self.commits.contains_key(&item.id) {
            return;
        }
        let left: Vec<String> = self.commit_crawls.keys().filter(|id| !on_screen.contains(id)).cloned().collect();
        for id in left {
            self.drop_commits(&id);
        }
        self.commits.insert(item.id.clone(), Loadable::Loading);
        let request = self.start_request(format!("commits {}", item.id));
        let stop = Arc::new(AtomicBool::new(false));
        self.commit_crawls.insert(item.id.clone(), stop.clone());
        let cache = self.commit_cache.clone();
        let item = item.clone();
        let early = prefs::read(|p| p.experimental_commits_while_loading);
        self.bg.stream(move |tell| {
            let id = item.id.clone();
            item.kind().commits(&item, &cache, &stop, early, &|read| tell(Msg::Commits { id: id.clone(), request, read }));
        });
    }

    pub fn reload_commits(&mut self, item: &MergeRequest, on_screen: &[String]) {
        self.drop_commits(&item.id);
        self.load_commits_if_needed(item, on_screen);
    }

    pub fn stop_loading_commits(&mut self, id: &str) {
        if self.commit_crawls.contains_key(id) {
            self.drop_commits(id);
        }
    }

    fn drop_commits(&mut self, id: &str) {
        self.commits.remove(id);
        self.start_request(format!("commits {id}"));
        if let Some(stop) = self.commit_crawls.remove(id) {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn settle_loading(&mut self) {
        let enabled = self.forges();
        self.is_loading = self.fetching.keys().any(|f| enabled.contains(f));
    }

    fn complete_ids(&self) -> Option<HashSet<String>> {
        let complete = self.forges().into_iter().all(|f| self.complete_account(f).is_some());
        complete.then(|| self.every_item().map(|m| m.id.clone()).collect())
    }

    fn complete_account(&self, forge: Forge) -> Option<&Account> {
        if self.fetching.contains_key(&forge) {
            return None;
        }
        self.accounts.get(&forge).filter(|a| a.last_refreshed.is_some() && !self.saved.restored.contains(&forge) && a.error.is_none() && a.mine_error.is_none())
    }

    fn keep_mark(&self) -> impl Fn(&str) -> bool + use<> {
        let mut live = HashSet::new();
        let mut protected = Vec::new();
        let mut all_complete = true;
        let on = self.forges();
        for &forge in &on {
            match self.complete_account(forge) {
                Some(a) if !(a.open.is_empty() && a.done.is_empty() && a.mine.is_empty()) => {
                    live.extend(a.open.iter().chain(&a.done).chain(&a.mine).map(|m| m.id.clone()));
                }
                Some(_) => protected.push(forge),
                None => {
                    all_complete = false;
                    protected.push(forge);
                }
            }
        }
        move |id: &str| {
            if live.contains(id) {
                return true;
            }
            match Forge::of_request(id) {
                Some(forge) => !on.contains(&forge) || protected.contains(&forge),
                None => !all_complete || live.is_empty(),
            }
        }
    }

    fn first_lists_coming(&self, forge: Forge) -> bool {
        self.fetching.contains_key(&forge) && (self.saved.restored.contains(&forge) || self.accounts.get(&forge).is_none_or(|a| a.last_refreshed.is_none()))
    }

    pub fn can_refresh(&self) -> bool {
        !self.is_loading || (!self.fetching.is_empty() && self.forges().iter().any(|f| !self.fetching.contains_key(f)))
    }

    pub fn viewed_loading(&self) -> bool {
        if self.offline {
            return self.is_loading;
        }
        self.awaits_a_forge().is_some()
    }

    pub fn awaits_a_forge(&self) -> Option<Forge> {
        let enabled = self.forges();
        self.viewed_forges().into_iter().find(|f| enabled.contains(f) && self.first_lists_coming(*f))
    }

    pub fn refresh(&mut self) {
        if self.offline {
            return;
        }
        self.keep_enabled();
        let budget = Rc::new(Cell::new(inbox::MAX_NOTICES));
        let mut forges = Vec::new();
        for forge in self.forges() {
            if self.fetching.contains_key(&forge) {
                self.refresh_again.entry(forge).or_insert_with(|| budget.clone());
            } else {
                forges.push(forge);
            }
        }
        if !forges.is_empty() {
            self.refresh_forges(forges, budget);
        }
    }

    pub fn refresh_auto(&mut self) {
        if self.offline {
            return;
        }
        self.keep_enabled();
        let forges: Vec<Forge> = self.auto_forges(Utc::now()).into_iter().filter(|f| !self.fetching.contains_key(f)).collect();
        if !forges.is_empty() {
            self.refresh_forges(forges, Rc::new(Cell::new(inbox::MAX_NOTICES)));
        }
    }

    pub fn auto_forges(&self, now: chrono::DateTime<Utc>) -> Vec<Forge> {
        self.forges().into_iter().filter(|f| !self.slowdowns.is_waiting(*f, now)).collect()
    }

    pub fn slowed_down(&self, now: chrono::DateTime<Utc>) -> Option<(Forge, chrono::DateTime<Utc>)> {
        let enabled = self.forges();
        self.slowdowns.waiting(self.forge, now).filter(|(f, _)| enabled.contains(f))
    }

    pub fn slowdown_ends_in(&self, now: chrono::DateTime<Utc>) -> Option<f64> {
        self.slowdowns.next_end(now).map(|at| (at - now).num_milliseconds().max(0) as f64 / 1000.0)
    }

    fn keep_enabled(&mut self) {
        let enabled = self.forges();
        self.accounts.retain(|f, _| enabled.contains(f));
        if !enabled.contains(&self.forge)
            && let Some(first) = enabled.first()
        {
            self.set_forge(*first);
        }
        self.enabled_changed();
    }

    pub(crate) fn enabled_changed(&mut self) {
        let enabled = self.forges();
        self.refresh_again.retain(|f, _| enabled.contains(f));
        self.stale_fetches.extend(self.fetching.keys().filter(|f| !enabled.contains(f)).copied());
        if enabled.len() < 2 {
            self.first_result = None;
        }
        self.settle_loading();
    }

    fn refresh_forges(&mut self, forges: Vec<Forge>, budget: Rc<Cell<usize>>) {
        let days = prefs::read(|p| p.done_days);
        self.refresh_gen += 1;
        let fetch = self.refresh_gen;
        for forge in forges {
            self.stale_fetches.remove(&forge);
            self.notice_budget.insert(forge, budget.clone());
            self.fetching.insert(forge, fetch);
            self.bg
                .spawn(move || Msg::Queue(fetch, forge, std::panic::catch_unwind(|| forge.queue(days)).unwrap_or_else(|_| Err("The fetch crashed.".into()))));
        }
        self.settle_loading();
    }

    fn landed_queue(&mut self, fetch: u64, forge: Forge, result: Result<QueueResult, String>, defer_selection: bool) -> Effects {
        let mut effects = Effects::default();
        if self.fetching.get(&forge) != Some(&fetch) {
            return effects;
        }
        self.fetching.remove(&forge);
        let stale = self.stale_fetches.remove(&forge);
        let budget = self.notice_budget.remove(&forge);
        self.settle_loading();
        let enabled = self.forges().contains(&forge);
        if stale || !enabled {
            if !self.offline
                && enabled
                && let Some(budget) = self.refresh_again.remove(&forge)
            {
                self.refresh_forges(vec![forge], budget);
            } else if !enabled {
                self.refresh_again.remove(&forge);
            }
            return effects;
        }
        let ok = result.is_ok();
        if ok {
            self.first_result.take_if(|(_, f, success)| *f == forge && !*success);
        }
        // There are only two forges, so at most one split fetch has a result waiting for its peer.
        let peer = self.first_result.take_if(|(at, f, _)| *at == fetch && *f != forge).map(|(_, f, ok)| (f, ok));
        if peer.is_none() && self.fetching.iter().any(|(f, &at)| *f != forge && at == fetch && !self.stale_fetches.contains(f)) {
            self.first_result = Some((fetch, forge, ok));
        }
        self.overlays.retain(|o| {
            (self.accounts.contains_key(&o.key.forge) || (ok && o.key.forge == forge)) && !(o.saving.is_none() && fetch >= o.from && ok && o.key.forge == forge)
        });
        let mut ended: Vec<MergeRequest> = Vec::new();
        let account = self.accounts.entry(forge).or_default();
        match result {
            Ok(q) => {
                account.setting = q.setting;
                account.me = Some(q.me);
                account.open = q.open;
                account.done = q.done;
                // A search can lag a merge by a few seconds and still list it.
                let (open, lagged): (Vec<MergeRequest>, Vec<MergeRequest>) = q.mine.into_iter().partition(MergeRequest::is_open);
                account.mine = open;
                ended = lagged;
                account.mine_error = q.mine_error;
                account.error = None;
                account.last_refreshed = Some(Utc::now());
                self.saved.restored.remove(&forge);
                self.slowdowns.succeeded(forge);
            }
            Err(e) => {
                if super::limits::is_slow_down(&e) {
                    self.slowdowns.hit(forge, super::limits::resume_at(&e, Local::now()), Utc::now());
                }
                account.error = Some(e);
            }
        }
        if !self.offline
            && let Some(budget) = self.refresh_again.remove(&forge)
        {
            self.refresh_forges(vec![forge], budget);
        }
        if !ok {
            if let Some((_, true)) = peer {
                let selected = self.selected_id.clone();
                let windowed = self.windowed.clone();
                self.refresh_displayed(&[forge], selected.as_deref(), &windowed, false);
            }
            return effects;
        }
        let mut reload = vec![forge];
        if let Some((f, false)) = peer {
            reload.push(f);
        }
        let complete = self.complete_ids();
        if let Some(ids) = &complete
            && self.tabs.iter().any(|t| !ids.contains(t))
        {
            self.tabs.retain(|t| ids.contains(t));
            self.save_tabs();
        }
        let mut newly_selected = false;
        if !defer_selection && self.selected().is_none() {
            let forge = self.forge;
            let next = self.tab_items().into_iter().find(|m| m.kind() == forge).map(|m| m.id).or_else(|| self.visible_items().first().map(|m| m.id.clone()));
            if let Some(id) = &next {
                self.start_visit(id);
            }
            self.selected_id = next;
            if let Some(item) = self.selected().cloned() {
                self.ahead_for_selection.clear();
                self.load_review_stack(&item);
                newly_selected = true;
            }
        }
        let selected = self.selected_id.clone();
        let windowed = self.windowed.clone();
        let others: HashSet<String> =
            self.accounts.iter().filter(|(f, _)| **f != forge).flat_map(|(_, a)| a.open.iter().chain(&a.done).chain(&a.mine)).map(|m| m.id.clone()).collect();
        let stays = |id: &String| Some(id) == selected.as_ref() || windowed.contains(id) || others.contains(id);
        self.fetched_ahead.retain(|id, _| others.contains(id));
        self.ahead_for_selection.retain(|id| others.contains(id));
        let gone: HashSet<String> = self.diffs.keys().chain(self.discussions.keys()).filter(|id| !stays(id)).cloned().collect();
        for id in gone {
            self.start_request(format!("diffs {id}"));
            self.start_request(format!("threads {id}"));
        }
        self.diffs.retain(|k, _| stays(k));
        self.discussions.retain(|k, _| stays(k));
        self.pending_reviews.retain(|k| self.discussions.contains_key(k));
        self.settled.retain(|(id, _), _| self.discussions.contains_key(id));
        self.saved.forget(|id| selected.as_deref() == Some(id) || others.contains(id));
        self.forget_file_texts(selected.as_deref());
        self.refresh_displayed(&reload, selected.as_deref(), &windowed, newly_selected);
        let loaded = [forge];
        let fresh = [(forge, ended)];
        self.wake_holds();
        effects.notify = self.note_changes(&fresh, complete.as_ref());
        if let Some(budget) = budget {
            effects.notify.truncate(budget.get());
            budget.set(budget.get().saturating_sub(effects.notify.len()));
        }
        self.prune_holds(&loaded, &fresh);
        self.prune_moved_back(&loaded);
        let mut overlays = std::mem::take(&mut self.overlays);
        for o in overlays.iter_mut().filter(|o| loaded.contains(&o.key.forge)) {
            let was = self.reshape(&o.key, &*o.change);
            if let (Some(saving), Some(was)) = (&mut o.saving, was) {
                saving.was = was;
            }
        }
        self.overlays = overlays;
        self.advance_walks();
        if let Some(queue) = self.saved_queue() {
            self.saved.disk.as_ref().inspect(|d| d.write_queue(&queue));
        }
        effects.badge = Some(self.badge());
        effects
    }

    fn refresh_displayed(&mut self, forges: &[Forge], selected: Option<&str>, windowed: &[String], newly_selected: bool) {
        let selected_item = self.selected().cloned();
        self.forget_jobs(forges);
        if let Some(item) = selected_item {
            if forges.contains(&item.forge) {
                self.reload_displayed_item(&item);
            } else if newly_selected {
                self.mark_seen(&item);
                self.load_details_if_needed(&item);
            }
        }
        for id in windowed.iter().filter(|id| Some((*id).as_str()) != selected) {
            if let Some(item) = self.item(id).cloned()
                && forges.contains(&item.forge)
            {
                self.reload_displayed_item(&item);
            }
        }
    }

    fn reload_displayed_item(&mut self, item: &MergeRequest) {
        self.mark_seen(item);
        if !self.changes_moved(item) {
            self.load_diffs(item, None);
        }
        self.load_discussions(item);
    }

    fn badge(&self) -> usize {
        self.accounts.values().flat_map(|a| &a.open).filter(|m| self.turn_of(m).to_review() && !m.draft && !self.is_held(m)).count()
    }

    pub fn load_details_if_needed(&mut self, item: &MergeRequest) {
        if self.offline {
            return;
        }
        let (diffs, threads) = (!self.diffs.contains_key(&item.id), !self.discussions.contains_key(&item.id));
        if diffs {
            let disk = self.saved.disk.clone();
            self.load_diffs(item, disk);
        }
        if threads {
            self.load_discussions(item);
        }
        if diffs && threads {
            self.read_saved_detail(item);
        }
    }

    pub fn reload_details(&mut self, item: &MergeRequest) {
        if matches!(self.diffs.get(&item.id), Some(Loadable::Failed(_))) {
            self.load_diffs(item, None);
        }
        if matches!(self.discussions.get(&item.id), Some(Loadable::Failed(_))) {
            self.load_discussions(item);
        }
    }

    fn start_request(&mut self, key: String) -> u64 {
        let n = self.requests.entry(key).or_insert(0);
        *n += 1;
        *n
    }

    #[cfg(test)]
    pub(crate) fn commits_request(&self, id: &str) -> Option<u64> {
        self.requests.get(&format!("commits {id}")).copied()
    }

    fn is_latest(&self, kind: &str, id: &str, request: u64) -> bool {
        self.requests.get(&format!("{kind} {id}")) == Some(&request)
    }

    fn load_diffs(&mut self, item: &MergeRequest, disk: Option<Disk>) {
        if self.offline {
            return;
        }
        if self.diffs.get(&item.id).and_then(Loadable::value).is_none() {
            self.diffs.insert(item.id.clone(), Loadable::Loading);
        }
        let request = self.start_request(format!("diffs {}", item.id));
        self.saved.asked.insert(format!("diffs {}", item.id), item.updated_at);
        let item = item.clone();
        self.bg.spawn(move || Msg::Diffs { id: item.id.clone(), request, result: item.kind().diffs(&item, disk.as_ref()) });
    }

    /// What a fetch does, with `result` for the forge's answer.
    #[cfg(test)]
    pub fn land_diffs(&mut self, id: &str, result: Result<(Vec<FileDiff>, Option<DiffRefs>), String>) {
        let request = self.start_request(format!("diffs {id}"));
        if let Some(at) = self.item(id).map(|m| m.updated_at) {
            self.saved.asked.insert(format!("diffs {id}"), at);
        }
        self.bg.send(Msg::Diffs { id: id.to_string(), request, result });
    }

    fn load_discussions(&mut self, item: &MergeRequest) {
        if self.offline {
            return;
        }
        if self.discussions.get(&item.id).and_then(Loadable::value).is_none() {
            self.discussions.insert(item.id.clone(), Loadable::Loading);
        }
        let request = self.start_request(format!("threads {}", item.id));
        self.settled.retain(|(id, _), _| *id != item.id);
        self.saved.asked.insert(format!("threads {}", item.id), item.updated_at);
        let item = item.clone();
        self.bg.spawn(move || Msg::Threads { id: item.id.clone(), request, result: item.kind().discussions(&item) });
    }

    fn review_after(&self, item: &MergeRequest, mut shown: Outcome) -> Outcome {
        if !self.is_mine(item) {
            let head = self.diff_refs.get(&item.id).map(|refs| refs.head_sha.clone());
            let files = self.diffs.get(&item.id).and_then(Loadable::value);
            let paths = files
                .filter(|files| head.is_some() && files.len() as i64 == item.file_count)
                .map(|files| files.iter().map(|file| file.path().to_owned()).collect());
            shown.reviewed_revision = Some((item.web_url.clone(), super::since::ReviewedRevision { head, paths }));
        }
        shown
    }

    pub fn read_head(&self, item: &MergeRequest) -> Option<String> {
        self.diff_refs.get(&item.id).map(|r| r.head_sha.clone())
    }

    pub fn changes_moved(&self, item: &MergeRequest) -> bool {
        let now = self.item(&item.id).and_then(|m| m.head_sha.as_deref());
        matches!((self.diff_refs.get(&item.id), now), (Some(read), Some(now)) if read.head_sha != now)
    }

    pub fn set_head(&mut self, id: &str, sha: String) {
        for account in self.accounts.values_mut() {
            for m in account.open.iter_mut().chain(&mut account.done).chain(&mut account.mine) {
                if m.id == id {
                    m.head_sha = Some(sha.clone());
                }
            }
        }
    }

    pub fn reload_changes(&mut self, item: &MergeRequest) {
        let item = self.item(&item.id).cloned().unwrap_or_else(|| item.clone());
        self.load_diffs(&item, None);
        self.load_discussions(&item);
    }

    fn refuse_unread(&mut self, item: &MergeRequest) {
        self.show(HEAD_MOVED);
        self.reload_changes(item);
    }

    pub fn approval_waits(&self, item: &MergeRequest) -> Option<&'static str> {
        match self.diffs.get(&item.id) {
            Some(Loadable::Loaded(_)) => None,
            Some(Loadable::Failed(_)) => Some(NOT_LOADED_FAILED),
            _ => Some(NOT_LOADED),
        }
    }

    /// The commit an approval of `item` names: the head its changes on screen were loaded at.
    /// Every approval goes through here, since one that names no commit is for whatever the
    /// forge has by the time it arrives. None when there's no such head, or the request has
    /// moved past it: the reason is said, and the changes are on their way.
    fn head_to_approve(&mut self, item: &MergeRequest) -> Option<String> {
        if self.changes_moved(item) {
            self.refuse_unread(item);
            return None;
        }
        if let Some(why) = self.approval_waits(item) {
            self.show(why);
            self.load_details_if_needed(item);
            self.reload_details(item);
            return None;
        }
        let head = self.read_head(item);
        if head.is_none() {
            self.show(NO_COMMIT);
            self.load_diffs(item, None);
        }
        head
    }

    pub fn approve(&mut self, item: &MergeRequest) {
        let Some(sha) = self.head_to_approve(item) else { return };
        let it = item.clone();
        let shown = Outcome::item(item, reviewed(self.me_on(item.forge), ReviewState::Approved));
        self.perform("Approving…", format!("Approved {}", item.short_reference()), true, Some(item.clone()), self.review_after(item, shown), move || {
            it.kind().approve(&it, &sha).map_err(|e| head_moved_or(it.kind(), e))
        });
    }

    /// The commit a merge of `item` names: the head its changes on screen were loaded at, or with
    /// none loaded the one the last refresh found. Every merge names one, since one that doesn't
    /// takes whatever was pushed by the time it arrives. None when the request has moved past
    /// what's on screen, or a push landed while that was loading, so it came without its commit:
    /// that says `moved` and loads the changes. None too when no head is known.
    fn head_to_merge(&mut self, item: &MergeRequest, moved: &str) -> Option<String> {
        let on_screen = self.diffs.get(&item.id).is_some_and(|d| d.value().is_some());
        if self.changes_moved(item) || on_screen && self.read_head(item).is_none() {
            self.show(moved);
            self.reload_changes(item);
            return None;
        }
        let head = self.read_head(item).or_else(|| self.item(&item.id).unwrap_or(item).head_sha.clone());
        if head.is_none() {
            self.show(NO_HEAD);
        }
        head
    }

    pub fn merge(&mut self, item: &MergeRequest) {
        if !self.is_mine(item) || self.status_of(item).standing != Standing::Ready {
            self.show("It isn’t ready to merge.");
            return;
        }
        let Some(sha) = self.head_to_merge(item, MERGE_MOVED) else { return };
        self.send_merge(item, sha);
    }

    fn send_merge(&mut self, item: &MergeRequest, sha: String) {
        let it = item.clone();
        let label = format!("Merging {}…", item.reference());
        self.perform(&label, format!("Merged {}", item.short_reference()), true, None, Outcome::item(item, merged), move || {
            it.kind().merge(&it, &sha).map_err(|e| said_moved(it.kind(), e, MERGE_MOVED))
        });
    }

    pub fn merge_stack(&mut self, bottom: &MergeRequest) {
        let Some((_, parts)) = self.stack_of(bottom) else { return };
        if parts.first().map(|m| &m.id) != Some(&bottom.id) || self.status_of(bottom).standing != Standing::Ready {
            self.show("Start from the bottom of the stack, once it’s ready to merge.");
            return;
        }
        let mine: Vec<&MergeRequest> = parts.iter().take_while(|m| self.is_mine(m)).collect();
        let ids: Vec<String> = mine.iter().map(|m| m.id.clone()).collect();
        let mut heads: HashMap<String, String> = mine.iter().filter_map(|m| Some((m.id.clone(), m.head_sha.clone()?))).collect();
        let Some(sha) = self.head_to_merge(bottom, MERGE_MOVED) else { return };
        heads.insert(bottom.id.clone(), sha);
        self.walks.retain(|w| !w.ids.iter().any(|id| ids.contains(id)));
        self.walks.push(Walk { ids, heads, target: bottom.target_branch.clone(), forge: bottom.forge, merged: vec![], moved_at: Utc::now() });
        self.advance_walks();
    }

    pub fn walk_of(&self, id: &str) -> Option<&Walk> {
        self.walks.iter().find(|w| w.ids.iter().any(|i| i == id))
    }

    pub fn stop_walk(&mut self, id: &str) {
        self.walks.retain(|w| !w.ids.iter().any(|i| i == id));
        self.show("Stopped merging the stack");
    }

    pub fn walking(&self) -> bool {
        !self.walks.is_empty()
    }

    pub(super) fn advance_walks(&mut self) {
        let mut at = 0;
        while at < self.walks.len() {
            if self.busy.is_some() {
                return;
            }
            if self.fetching.contains_key(&self.walks[at].forge) {
                at += 1;
                continue;
            }
            let walk = self.walks[at].clone();
            let Some(account) = self.accounts.get(&walk.forge).filter(|a| a.error.is_none() && a.mine_error.is_none()) else {
                at += 1;
                continue;
            };
            let left: Vec<String> = walk.ids.iter().filter(|id| account.mine.iter().any(|m| &m.id == *id)).cloned().collect();
            if walk.ids.iter().any(|id| !left.contains(id) && !walk.merged.contains(id)) {
                self.walks.remove(at);
                self.show("Stopped merging the stack: a part was closed or merged somewhere else");
                continue;
            }
            let next = left.first().and_then(|id| account.mine.iter().find(|m| &m.id == id)).cloned();
            let step = mine::walk_step(next.as_ref(), &walk.target, &self.open_in(walk.forge));
            let agreed = next.as_ref().and_then(|next| {
                let sha = walk.heads.get(&next.id)?;
                next.head_sha.as_ref().is_none_or(|now| now == sha).then(|| sha.clone())
            });
            self.walks[at].ids = left;
            let waited = (Utc::now() - walk.moved_at).num_minutes();
            match (step, next, agreed) {
                (WalkStep::Done, ..) | (_, None, _) => {
                    self.walks.remove(at);
                    self.show("The stack is merged");
                }
                (WalkStep::Stop(why), Some(next), _) => {
                    self.walks.remove(at);
                    self.show(&format!("Stopped merging the stack at {}: {why}", next.reference()));
                }
                (WalkStep::Wait, Some(next), _) if waited >= WALK_PATIENCE_MINUTES => {
                    self.walks.remove(at);
                    self.show(&format!("Stopped merging the stack: {} still isn’t ready after {waited} minutes", next.reference()));
                }
                (WalkStep::Wait, ..) => at += 1,
                (WalkStep::Retarget(_) | WalkStep::Merge, Some(next), None) => {
                    let why = if walk.heads.contains_key(&next.id) { MERGE_MOVED } else { NO_HEAD };
                    self.walks.remove(at);
                    self.show(&format!("Stopped merging the stack at {}: {why}", next.reference()));
                }
                (WalkStep::Retarget(branch), Some(next), Some(_)) => {
                    self.walks[at].moved_at = Utc::now();
                    let label = format!("Moving {} onto {branch}…", next.reference());
                    let done = format!("Moved {} onto {branch}", next.reference());
                    let onto = branch.clone();
                    let shown = Outcome::item(&next, move |m| m.target_branch = onto.clone());
                    self.perform(&label, done, true, None, shown, move || next.kind().retarget(&next, &branch));
                    return;
                }
                (WalkStep::Merge, Some(next), Some(sha)) => {
                    self.walks[at].moved_at = Utc::now();
                    self.walks[at].merged.push(next.id.clone());
                    self.send_merge(&next, sha);
                    return;
                }
            }
        }
    }

    pub fn set_auto_merge(&mut self, item: &MergeRequest, on: bool) {
        let at = if on {
            let Some(sha) = self.head_to_merge(item, AUTO_MERGE_MOVED) else { return };
            Some(sha)
        } else {
            None
        };
        let it = item.clone();
        let (label, done) =
            if on { ("Turning auto-merge on…", "It merges once everything passes") } else { ("Turning auto-merge off…", "Auto-merge is off") };
        self.perform(label, done.into(), true, None, Outcome::item(item, move |m| m.auto_merge = on), move || {
            it.kind().set_auto_merge(&it, at.as_deref()).map_err(|e| said_moved(it.kind(), e, AUTO_MERGE_MOVED))
        });
    }

    pub fn mark_ready(&mut self, item: &MergeRequest, reviewer: Option<Person>) {
        let it = item.clone();
        // GitLab keeps a draft's flag in its title, and takes it off with the flag.
        let shown = Outcome::item(item, |m| {
            m.title = mine::title_parts(m).1.to_string();
            m.draft = false;
        });
        let now = Arc::new(OnceLock::new());
        let (read, ask) = (now.clone(), reviewer.is_some());
        #[cfg(test)]
        if let Some(said) = self.host_says.take() {
            let _ = now.set(said);
        }
        let outcome = Outcome { readies: Some(Readying { key: item.key(), ask: reviewer, now }), ..shown };
        self.perform("Marking it ready…", format!("{} is ready for review", item.short_reference()), true, None, outcome, move || {
            it.kind().mark_ready(&it)?;
            if ask {
                let _ = read.set(it.kind().review_requests(&it));
            }
            Ok(())
        });
    }

    pub fn is_readying(&self, item: &MergeRequest) -> bool {
        self.outcomes.values().any(|o| o.readies.as_ref().is_some_and(|r| item.is(&r.key)))
    }

    fn reviewers_held(&mut self, item: &MergeRequest) -> bool {
        let held = self.is_readying(item);
        if held {
            self.show(&format!("Reviewers can change once {} is marked ready.", item.short_reference()));
        }
        held
    }

    fn ask_once_ready(&mut self, ready: Readying) -> bool {
        let Some(person) = ready.ask else { return false };
        let item = self.every_item().find(|m| m.is(&ready.key)).cloned();
        let now = ready.now.get().cloned().unwrap_or_else(|| Err("its host didn’t say who’s asked".into()));
        let why = match (&item, now) {
            (None, _) => "it isn’t listed any more".to_string(),
            (_, Err(e)) => format!("couldn’t check who’s asked ({e})"),
            (Some(item), Ok(now)) if !now.open || !item.is_open() => "it isn’t open any more".into(),
            // Code owners GitHub adds on ready don't count: I said to ask them. Only they do.
            (Some(item), Ok(now))
                if now.has(&person.username)
                    || item.reviewers.iter().any(|r| r.kind != ReviewerKind::Team && r.person.username.eq_ignore_ascii_case(&person.username)) =>
            {
                format!("{} is asked already", person.name)
            }
            (Some(item), Ok(_)) => {
                self.add_reviewer(item, &person);
                return true;
            }
        };
        let reference = item.map_or_else(|| "It".into(), |m| m.short_reference());
        self.show(&format!("{reference} is ready. Didn’t ask {}: {why}.", person.name));
        false
    }

    pub fn unapprove(&mut self, item: &MergeRequest) {
        let it = item.clone();
        let shown = Outcome::item(item, reviewed(self.me_on(item.forge), ReviewState::Unapproved));
        self.perform("Revoking approval…", "Approval revoked".into(), true, None, shown, move || it.kind().unapprove(&it));
    }

    pub fn comment(&mut self, item: &MergeRequest, body: String) -> u64 {
        let it = item.clone();
        let shown = match self.me_on(item.forge) {
            Some(me) => {
                let note = posted(me, body.clone());
                Outcome::threads(item, move |threads| {
                    threads.push(Discussion { id: format!("posted{}", note.id), individual_note: true, notes: vec![note.clone()], node_id: None })
                })
            }
            None => Outcome::default(),
        };
        self.perform("Posting comment…", "Comment posted".into(), true, Some(item.clone()), shown, move || it.kind().comment(&it, &body))
    }

    pub fn comment_on_line(
        &mut self,
        item: &MergeRequest,
        file: &FileDiff,
        line: &DiffLine,
        from: Option<CommentRange>,
        refs: Option<DiffRefs>,
        body: String,
    ) -> u64 {
        let Some(refs) = refs else {
            self.show("The changes moved while loading. Refresh, then comment on the line again.");
            let t = self.ticket();
            self.finished.insert(t, false);
            return t;
        };
        let (it, file, line) = (item.clone(), file.clone(), line.clone());
        let answer = Arc::new(OnceLock::new());
        let shown = Outcome { line: Some((item.id.clone(), refs.clone(), answer.clone())), ..Outcome::default() };
        self.perform("Posting comment…", "Comment posted".into(), false, Some(item.clone()), shown, move || {
            let _ = answer.set(it.kind().comment_on_line(&it, &file, &line, from.as_ref(), &refs, &body)?);
            Ok(())
        })
    }

    pub fn reply(&mut self, item: &MergeRequest, thread: &Discussion, body: String) -> u64 {
        let (it, thread) = (item.clone(), thread.clone());
        let shown = match self.me_on(item.forge) {
            Some(me) => {
                let (id, note) = (thread.id.clone(), posted(me, body.clone()));
                Outcome::threads(item, move |threads| {
                    if let Some(t) = threads.iter_mut().find(|t| t.id == id) {
                        let last = t.notes.last();
                        let note = Note { resolvable: last.and_then(|n| n.resolvable), resolved: last.and_then(|n| n.resolved), ..note.clone() };
                        t.notes.push(note);
                    }
                })
            }
            None => Outcome::default(),
        };
        self.perform("Posting reply…", "Reply posted".into(), false, Some(item.clone()), shown, move || it.kind().reply(&it, &thread, &body))
    }

    pub fn set_resolved(&mut self, item: &MergeRequest, thread: &Discussion, resolved: bool) {
        #[cfg(test)]
        self.asked_resolved.push((thread.id.clone(), resolved));
        if self.offline || !self.show_resolved(&item.id, &thread.id, resolved) {
            return;
        }
        if let Some(on_its_way) = self.resolving.get_mut(&(item.id.clone(), thread.id.clone())) {
            on_its_way.want = resolved;
            return;
        }
        self.send_resolved(Resolving { item: item.clone(), thread: thread.clone(), has: !resolved, want: resolved });
    }

    fn send_resolved(&mut self, ask: Resolving) {
        let (it, th, resolved) = (ask.item.clone(), ask.thread.clone(), ask.want);
        let (id, thread) = (it.id.clone(), th.id.clone());
        self.resolving.insert((id.clone(), thread.clone()), ask);
        #[cfg(test)]
        if let Some(result) = self.answer.take() {
            self.bg.spawn(move || Msg::Resolved { id, thread, resolved, result });
            return;
        }
        self.bg.spawn(move || Msg::Resolved { id, thread, resolved, result: it.kind().set_resolved(&it, &th, resolved) });
    }

    fn landed_resolved(&mut self, id: String, thread: String, resolved: bool, result: Result<(), String>) {
        let Some(mut ask) = self.resolving.remove(&(id.clone(), thread.clone())) else { return };
        if result.is_ok() {
            self.settled.insert((id.clone(), thread.clone()), resolved);
        }
        match result {
            Ok(()) if ask.want != resolved => {
                ask.has = resolved;
                self.send_resolved(ask);
            }
            Ok(()) => {
                self.show(if resolved { "Resolved the thread" } else { "Reopened the thread" });
                if self.item(&id).is_some_and(|m| self.is_mine(m)) {
                    self.refresh();
                }
            }
            Err(e) => {
                self.show_resolved(&id, &thread, ask.has);
                let verb = if resolved { "resolve" } else { "reopen" };
                self.show(&format!("Couldn’t {verb} the thread: {e}"));
            }
        }
        self.keep_detail(&id);
    }

    fn show_resolved(&mut self, id: &str, thread: &str, resolved: bool) -> bool {
        let Some(Loadable::Loaded(threads)) = self.discussions.get(id) else { return false };
        let mut threads = threads.as_ref().clone();
        let found = mark_resolved(&mut threads, thread, resolved);
        if found {
            self.discussions.insert(id.to_string(), Loadable::Loaded(Rc::new(threads)));
        }
        found
    }

    fn show_threads(&mut self, id: &str, mut threads: Vec<Discussion>, fresh: bool) {
        if fresh {
            self.unlisted.retain(|(of, _)| of != id);
        }
        for ((_, thread), took) in self.settled.iter().filter(|((of, _), _)| of == id) {
            mark_resolved(&mut threads, thread, *took);
        }
        for ((_, thread), ask) in self.resolving.iter_mut().filter(|((of, _), _)| of == id) {
            let said = threads.iter().find(|t| t.id == *thread).and_then(|t| t.notes.iter().find(|n| n.resolvable == Some(true)));
            if let Some(note) = said.filter(|_| fresh) {
                ask.has = note.resolved == Some(true);
            }
            mark_resolved(&mut threads, thread, ask.want);
        }
        self.discussions.insert(id.to_string(), Loadable::Loaded(Rc::new(threads)));
    }

    pub fn pending_count(&self, item: &MergeRequest) -> usize {
        let threads = self.discussions.get(&item.id).and_then(Loadable::value);
        threads.map_or(0, |t| t.iter().flat_map(|t| &t.notes).filter(|n| n.pending).count())
    }

    pub fn review_note(&self, item: &MergeRequest) -> Option<&str> {
        self.review_notes.get(&item.id).filter(|_| self.has_pending_review(item)).map(String::as_str)
    }

    pub fn set_review_note(&mut self, item: &MergeRequest) {
        self.review_notes.insert(item.id.clone(), pending_elsewhere(item.kind()));
    }

    pub fn verdict_owed(&self, item: &MergeRequest) -> bool {
        self.verdicts_owed.contains(&item.id)
    }

    pub fn has_pending_review(&self, item: &MergeRequest) -> bool {
        self.pending_reviews.contains(&item.id) || self.pending_count(item) > 0
    }

    pub fn hold(&mut self, item: &MergeRequest, body: String) -> u64 {
        let it = item.clone();
        let label = "Adding to your review…";
        self.perform(label, "Added to your review".into(), false, Some(item.clone()), Outcome::default(), move || it.kind().draft_comment(&it, &body))
    }

    pub fn hold_reply(&mut self, item: &MergeRequest, thread: &Discussion, body: String) -> u64 {
        let (it, thread) = (item.clone(), thread.clone());
        let me = self.me_on(item.forge).unwrap_or_else(|| Person::new("", "You"));
        let created = Arc::new(OnceLock::new());
        let shown = {
            let (created, id) = (created.clone(), thread.id.clone());
            Outcome::threads(item, move |threads| {
                let Some(note): Option<&Note> = created.get() else { return };
                let Some(thread) = threads.iter_mut().find(|t| t.id == id) else { return };
                if !thread.notes.iter().any(|n| n.pending && n.id == note.id) {
                    thread.notes.push(note.clone());
                }
            })
        };
        let shown = Outcome { reload_on_failure: true, ..shown };
        self.perform("Adding to your review…", "Added to your review".into(), false, Some(item.clone()), shown, move || {
            let (id, node_id) = it.kind().draft_reply(&it, &thread, &body)?;
            let _ = created.set(Note { id, node_id, pending: true, ..posted(me, body) });
            Ok(())
        })
    }

    pub fn hold_on_line(
        &mut self,
        item: &MergeRequest,
        file: &FileDiff,
        line: &DiffLine,
        from: Option<CommentRange>,
        refs: Option<DiffRefs>,
        body: String,
    ) -> u64 {
        let Some(refs) = refs else {
            self.show("The changes moved while loading. Refresh, then comment on the line again.");
            let t = self.ticket();
            self.finished.insert(t, false);
            return t;
        };
        let (it, file, line) = (item.clone(), file.clone(), line.clone());
        self.perform("Adding to your review…", "Added to your review".into(), false, Some(item.clone()), Outcome::default(), move || {
            it.kind().draft_on_line(&it, &file, &line, from.as_ref(), &refs, &body)
        })
    }

    pub fn edit_draft(&mut self, item: &MergeRequest, note: &Note, body: String) -> u64 {
        let (it, note) = (item.clone(), note.clone());
        let (id, text) = (note.id, body.clone());
        let shown = Outcome::threads(item, move |threads| {
            for n in threads.iter_mut().flat_map(|t| &mut t.notes).filter(|n| n.pending && n.id == id) {
                n.body = text.clone();
            }
        });
        self.perform("Saving…", "Saved".into(), false, Some(item.clone()), shown, move || it.kind().edit_draft(&it, &note, &body))
    }

    pub fn delete_draft(&mut self, item: &MergeRequest, note: &Note) -> u64 {
        let (it, note) = (item.clone(), note.clone());
        let id = note.id;
        let shown = Outcome::threads(item, move |threads| {
            for t in threads.iter_mut() {
                t.notes.retain(|n| !(n.pending && n.id == id));
            }
            threads.retain(|t| !t.notes.iter().all(|n| n.system));
        });
        self.perform("Deleting…", "Deleted from your review".into(), false, Some(item.clone()), shown, move || it.kind().delete_draft(&it, &note))
    }

    pub fn submit_review(&mut self, item: &MergeRequest, verdict: Verdict, body: String) -> u64 {
        if self.refuses_offline() {
            let ticket = self.ticket();
            self.finished.insert(ticket, false);
            self.show(OFFLINE);
            return ticket;
        }
        let sha = if verdict == Verdict::Approve {
            let Some(sha) = self.head_to_approve(item) else {
                let ticket = self.ticket();
                self.finished.insert(ticket, false);
                return ticket;
            };
            Some(sha)
        } else {
            None
        };
        let done = match verdict {
            Verdict::Comment => format!("Reviewed {}", item.short_reference()),
            Verdict::Approve => format!("Approved {}", item.short_reference()),
            Verdict::RequestChanges => format!("Requested changes on {}", item.short_reference()),
        };
        let state = match verdict {
            Verdict::Approve => ReviewState::Approved,
            Verdict::RequestChanges => ReviewState::RequestedChanges,
            // A comment leaves an approval standing.
            Verdict::Comment if item.my_state == ReviewState::Approved => ReviewState::Approved,
            Verdict::Comment => ReviewState::Reviewed,
        };
        let renumbered = item.kind() == Forge::Gitlab;
        let mut shown = Outcome::item(item, reviewed(self.me_on(item.forge), state)).and_threads(item, move |threads| {
            for note in threads.iter_mut().flat_map(|t| &mut t.notes).filter(|n| n.pending) {
                note.pending = false;
                // GitLab gives the comment another number, and the draft's can be somebody else's
                // comment. As with `posted`, a negative one can't be edited or deleted.
                if renumbered {
                    note.id = -note.id;
                }
            }
        });
        shown.review_submitted = true;
        self.review_notes.remove(&item.id);
        let sent = Arc::new(OnceLock::new());
        shown.sent = Some(sent.clone());
        let it = item.clone();
        self.perform("Submitting your review…", done, true, Some(item.clone()), self.review_after(item, shown), move || {
            it.kind().submit_review(&it, verdict, &body, sha.as_deref()).map_err(|stop| {
                let _ = sent.set(stop.sent);
                stopped_message(it.kind(), verdict, &stop, !body.trim().is_empty())
            })
        })
    }

    pub fn wrote(&self, item: &MergeRequest, note: &Note) -> bool {
        let me = self.accounts.get(&item.forge).and_then(|a| a.me.as_ref());
        !note.system
            && !note.pending
            && note.id > 0
            && !self.unlisted.contains(&(item.id.clone(), note.id))
            && me.is_some_and(|me| me.username == note.author.username)
    }

    pub fn edit_note(&mut self, item: &MergeRequest, thread: &str, note: i64, body: String) -> u64 {
        let it = item.clone();
        let edit = body.clone();
        self.change_note(item, thread, note, Some(body), move |th, n| it.kind().edit_note(&it, th, n, &edit))
    }

    pub fn delete_note(&mut self, item: &MergeRequest, thread: &str, note: i64) -> u64 {
        let it = item.clone();
        self.change_note(item, thread, note, None, move |th, n| it.kind().delete_note(&it, th, n))
    }

    fn change_note(
        &mut self,
        item: &MergeRequest,
        thread: &str,
        note: i64,
        body: Option<String>,
        work: impl FnOnce(&Discussion, &Note) -> Result<(), String> + Send + 'static,
    ) -> u64 {
        let ticket = self.ticket();
        let deleted = body.is_none();
        let Some((was, at, before)) = self.show_note_change(item, thread, note, body) else {
            self.finished.insert(ticket, false);
            return ticket;
        };
        if self.offline {
            self.finished.insert(ticket, true);
            return ticket;
        }
        let id = item.id.clone();
        self.bg.spawn(move || {
            let result = work(&was, &before);
            Msg::NoteChanged { id, was, at, deleted, ticket, result }
        });
        ticket
    }

    fn show_note_change(&mut self, item: &MergeRequest, thread: &str, note: i64, body: Option<String>) -> Option<(Discussion, usize, Note)> {
        let Some(Loadable::Loaded(threads)) = self.discussions.get(&item.id) else { return None };
        let at = threads.iter().position(|t| t.id == thread)?;
        let was = threads[at].clone();
        let index = was.notes.iter().position(|n| n.id == note && n.id > 0 && !n.pending)?;
        let before = was.notes[index].clone();
        let mut threads = threads.as_ref().clone();
        match body {
            Some(body) => {
                let (verdict, _) = item.kind().written(&was, &before);
                threads[at].notes[index].body = format!("{verdict}{body}");
            }
            None => {
                threads[at].notes.remove(index);
                if threads[at].notes.iter().all(|n| n.system) {
                    threads.remove(at);
                }
            }
        }
        self.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(threads)));
        Some((was, at, before))
    }

    fn restore_thread(&mut self, id: &str, was: Discussion, at: usize) {
        let Some(Loadable::Loaded(threads)) = self.discussions.get(id) else { return };
        let mut threads = threads.as_ref().clone();
        match threads.iter().position(|t| t.id == was.id) {
            Some(i) => threads[i] = was,
            None => threads.insert(at.min(threads.len()), was),
        }
        self.discussions.insert(id.to_string(), Loadable::Loaded(Rc::new(threads)));
    }

    #[cfg(test)]
    pub fn change_note_answered(&mut self, item: &MergeRequest, thread: &str, note: i64, body: Option<String>, answer: Result<(), String>) -> u64 {
        self.offline = false;
        let ticket = self.change_note(item, thread, note, body, move |_, _| answer);
        self.offline = true;
        ticket
    }

    pub fn start_refresh(&mut self) -> u64 {
        self.refresh_gen += 1;
        let fetch = self.refresh_gen;
        self.first_result = None;
        let budget = Rc::new(Cell::new(inbox::MAX_NOTICES));
        for f in self.forges() {
            self.fetching.insert(f, fetch);
            self.notice_budget.insert(f, budget.clone());
        }
        fetch
    }

    pub fn land_queue(&mut self, fetch: u64, results: Vec<(Forge, Result<QueueResult, String>)>) {
        for (forge, result) in results {
            self.landed_queue(fetch, forge, result, false);
        }
        self.fetching.retain(|_, at| *at != fetch);
        self.settle_loading();
    }

    fn ticket(&mut self) -> u64 {
        self.next_ticket += 1;
        self.next_ticket
    }

    fn refuses_offline(&self) -> bool {
        if !self.offline {
            return false;
        }
        #[cfg(test)]
        {
            self.answer.is_none()
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    fn perform(
        &mut self,
        label: &str,
        message: String,
        refresh: bool,
        reload: Option<MergeRequest>,
        outcome: Outcome,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> u64 {
        let ticket = self.ticket();
        #[cfg(test)]
        let answer = self.answer.take();
        #[cfg(not(test))]
        let answer: Option<Result<(), String>> = None;
        if self.offline && answer.is_none() {
            self.finished.insert(ticket, false);
            self.show(OFFLINE);
            return ticket;
        }
        self.busy = Some(label.into());
        self.outcomes.insert(ticket, outcome);
        self.bg.spawn(move || Msg::Done { result: answer.unwrap_or_else(work), message, refresh, reload, ticket: Some(ticket) });
        ticket
    }

    #[cfg(test)]
    pub fn hold_refreshes(&mut self) {
        self.offline = false;
        let budget = Rc::new(Cell::new(inbox::MAX_NOTICES));
        for forge in Forge::ALL {
            self.fetching.insert(forge, 0);
            self.notice_budget.insert(forge, budget.clone());
        }
        self.settle_loading();
    }

    #[cfg(test)]
    pub fn refresh_queued(&self) -> bool {
        !self.refresh_again.is_empty()
    }

    #[cfg(test)]
    pub fn fetch_of(&self, forge: Forge) -> Option<u64> {
        self.fetching.get(&forge).copied()
    }

    #[cfg(test)]
    pub fn request_of(&self, kind: &str, id: &str) -> u64 {
        self.requests.get(&format!("{kind} {id}")).copied().unwrap_or_default()
    }

    fn show_outcome(&mut self, outcome: Outcome) {
        if let Some((key, change)) = outcome.item {
            if outcome.review_submitted {
                self.pending_reviews.remove(&key.id);
                self.verdicts_owed.remove(&key.id);
            }
            self.reshape(&key, &*change);
            self.overlays.push(Overlay { key, from: self.refresh_gen + 1, change, saving: None });
        }
        if let Some((id, change)) = outcome.threads
            && let Some(Loadable::Loaded(threads)) = self.discussions.get(&id)
        {
            let mut threads = threads.as_ref().clone();
            change(&mut threads);
            self.discussions.insert(id, Loadable::Loaded(Rc::new(threads)));
        }
        if let Some((id, refs, answer)) = outcome.line
            && let Some(Some(thread)) = answer.get()
            && let Some(Loadable::Loaded(threads)) = self.discussions.get(&id)
            && self.diff_refs.get(&id) == Some(&refs)
            && !threads.iter().any(|t| t.id == thread.id)
        {
            let mut next = threads.as_ref().clone();
            let at = next.iter().position(|t| t.notes.first().is_some_and(|n| n.pending)).unwrap_or(next.len());
            next.insert(at, thread.clone());
            if let Some(note) = thread.notes.first() {
                self.unlisted.insert((id.clone(), note.id));
            }
            self.saved.basis.remove(&format!("threads {id}"));
            self.discussions.insert(id, Loadable::Loaded(Rc::new(next)));
        }
    }

    fn show_sent(&mut self, mut outcome: Outcome, sent: Sent, ticket: Option<u64>) {
        let id = outcome.item.as_ref().map(|(key, _)| key.id.clone());
        let revision = outcome.reviewed_revision.take();
        outcome.review_submitted = false;
        if sent.verdict {
            revision.into_iter().for_each(|(url, revision)| record_reviewed(url, revision));
        } else {
            outcome.item = None;
            self.verdicts_owed.extend(id);
        }
        if !sent.comments {
            outcome.threads = None;
        }
        if sent.summary {
            self.summaries_sent.extend(ticket);
        }
        self.show_outcome(outcome);
    }

    fn me_on(&self, forge: Forge) -> Option<Person> {
        self.accounts.get(&forge).and_then(|a| a.me.clone())
    }

    pub fn show(&mut self, message: &str) {
        self.say(message, None);
    }

    fn say(&mut self, message: &str, undo: Option<Reversal>) {
        #[cfg(test)]
        {
            self.toast = Some(message.into());
        }
        self.said.push(Said { text: message.into(), undo });
    }

    pub fn take_said(&mut self) -> Vec<Said> {
        std::mem::take(&mut self.said)
    }

    pub fn poll(&mut self, now: f64) -> (bool, Effects) {
        let mut changed = false;
        let mut effects = Effects::default();
        let mut personal = Vec::new();
        let mut msgs = self.bg.drain().into_iter();
        while let Some(msg) = msgs.next() {
            changed = true;
            match msg {
                Msg::ReviewStack(key, at, parts) => {
                    if let Some((version, saved)) = self.review_stacks.get_mut(&key)
                        && *version == at
                    {
                        *saved = parts;
                    }
                }
                Msg::Comparison(range, result) => {
                    if let Some((wanted, state)) = &mut self.comparison
                        && *wanted == range
                    {
                        *state = match result {
                            Ok(mut data) => {
                                self.scoped_files = Some(Loadable::Loaded(Rc::new(std::mem::take(&mut data.files))));
                                Loadable::Loaded(Rc::new(data))
                            }
                            Err(message) => Loadable::Failed(message),
                        };
                    }
                }
                Msg::Queue(fetch, forge, result) => {
                    let defer_selection = self.combined()
                        && matches!(
                            msgs.as_slice().first(),
                            Some(Msg::Queue(at, other, Ok(_)))
                                if *at == fetch && *other != forge && self.fetching.get(other) == Some(at) && !self.stale_fetches.contains(other)
                        );
                    effects.merge(self.landed_queue(fetch, forge, result, defer_selection));
                }
                Msg::Diffs { id, request, result } => {
                    if !self.is_latest("diffs", &id, request) {
                        continue;
                    }
                    match result {
                        Ok((mut files, refs)) => {
                            // The list on show stays when the same one is read again: another copy would lose the reader's place and freeze a large request.
                            let held = self.diffs.get(&id).and_then(Loadable::value);
                            let same_refs = self.diff_refs.get(&id) == refs.as_ref();
                            let refs_ok = same_refs && refs.as_ref().is_some_and(|r| !r.base_sha.is_empty() && !r.head_sha.is_empty());
                            if let (true, Some(held)) = (refs_ok && files.iter().any(|f| f.missing), held) {
                                fn unique(files: &[FileDiff]) -> HashMap<(&str, &str, bool, bool, bool), Option<usize>> {
                                    let mut seen = HashMap::new();
                                    for (i, file) in files.iter().enumerate() {
                                        seen.entry((file.old_path.as_str(), file.new_path.as_str(), file.new_file, file.deleted_file, file.renamed_file))
                                            .and_modify(|at| *at = None)
                                            .or_insert(Some(i));
                                    }
                                    seen
                                }
                                let old = unique(held);
                                let mut replacements = Vec::new();
                                for (key, index) in unique(&files) {
                                    if let Some(i) = index
                                        && files[i].missing
                                        && let Some(&Some(j)) = old.get(&key)
                                        && !held[j].missing
                                        && (!held[j].diff.is_empty() || held[j].too_large)
                                    {
                                        replacements.push((i, j));
                                    }
                                }
                                for (i, j) in replacements {
                                    files[i] = held[j].clone();
                                }
                            }
                            let unchanged = same_refs && held.is_some_and(|held| **held == files);
                            if self.diff_refs.get(&id).is_some_and(|was| Some(was) != refs.as_ref()) {
                                self.drop_commits(&id);
                                let unlisted = |t: &Discussion| t.notes.first().is_some_and(|n| self.unlisted.contains(&(id.clone(), n.id)));
                                if let Some(Loadable::Loaded(threads)) = self.discussions.get(&id)
                                    && threads.iter().any(unlisted)
                                {
                                    let kept = threads.iter().filter(|t| !unlisted(t)).cloned().collect();
                                    self.discussions.insert(id.clone(), Loadable::Loaded(Rc::new(kept)));
                                }
                                self.unlisted.retain(|(of, _)| of != &id);
                            }
                            match refs {
                                Some(r) => self.diff_refs.insert(id.clone(), r),
                                None => self.diff_refs.remove(&id),
                            };
                            if !unchanged {
                                self.diffs.insert(id.clone(), Loadable::Loaded(Rc::new(files)));
                            }
                            self.saved.landed(format!("diffs {id}"));
                            self.keep_detail(&id);
                        }
                        Err(e) => {
                            if self.diffs.get(&id).and_then(Loadable::value).is_none() {
                                self.diffs.insert(id, Loadable::Failed(e));
                            }
                        }
                    }
                }
                Msg::Threads { id, request, result } => {
                    if !self.is_latest("threads", &id, request) {
                        continue;
                    }
                    match result {
                        Ok((threads, pending_review)) => {
                            if pending_review {
                                self.pending_reviews.insert(id.clone());
                            } else {
                                self.pending_reviews.remove(&id);
                            }
                            personal.extend(self.thread_events(&id, &threads));
                            let threads = threads.into_iter().filter(|t| !t.notes.iter().all(|n| n.system)).collect();
                            self.show_threads(&id, threads, true);
                            self.saved.landed(format!("threads {id}"));
                            self.keep_detail(&id);
                        }
                        Err(e) => {
                            if self.discussions.get(&id).and_then(Loadable::value).is_none() {
                                self.discussions.insert(id, Loadable::Failed(e));
                            }
                        }
                    }
                }
                Msg::Resolved { id, thread, resolved, result } => self.landed_resolved(id, thread, resolved, result),
                Msg::Done { result, message, refresh, reload, ticket } => {
                    self.busy = None;
                    let ok = result.is_ok();
                    let outcome = ticket.and_then(|t| self.outcomes.remove(&t));
                    match result {
                        Ok(()) => {
                            let mut readied = None;
                            if let Some(mut outcome) = outcome {
                                if let Some((url, revision)) = outcome.reviewed_revision.take() {
                                    record_reviewed(url, revision);
                                }
                                readied = outcome.readies.take();
                                self.show_outcome(outcome);
                                effects.badge = Some(self.badge());
                            }
                            self.show(&message);
                            if let Some(item) = reload {
                                self.load_discussions(&item);
                            }
                            let asking = readied.is_some_and(|ready| self.ask_once_ready(ready));
                            if refresh && !asking {
                                self.refresh();
                            }
                        }
                        Err(e) => {
                            let mut outcome = outcome;
                            let sent =
                                outcome.as_ref().and_then(|o| o.sent.as_ref()).and_then(|sent| sent.get().copied()).filter(|sent| *sent != Sent::default());
                            let partial = sent.is_some();
                            if let Some(sent) = sent
                                && let Some(outcome) = outcome.take()
                            {
                                self.show_sent(outcome, sent, ticket);
                                effects.badge = Some(self.badge());
                            }
                            if e == HEAD_MOVED
                                && let Some(item) = &reload
                            {
                                self.reload_changes(item);
                            }
                            if (e == MERGE_MOVED || e == AUTO_MERGE_MOVED)
                                && let Some(id) = outcome.as_ref().and_then(|o| o.item.as_ref()).map(|(key, _)| key.id.clone())
                                && self.diffs.contains_key(&id)
                                && let Some(item) = self.item(&id).cloned()
                            {
                                self.reload_changes(&item);
                            }
                            if let Some(item) = reload.as_ref().filter(|item| e == pending_elsewhere(item.kind())) {
                                self.review_notes.insert(item.id.clone(), e.clone());
                            }
                            if self.walks.is_empty() {
                                self.show(&e);
                            } else {
                                self.walks.clear();
                                self.show(&format!("Stopped merging the stack: {e}"));
                            }
                            if refresh {
                                self.refresh();
                            }
                            if (partial || outcome.is_some_and(|o| o.reload_on_failure))
                                && let Some(item) = reload
                            {
                                self.load_discussions(&item);
                            }
                        }
                    }
                    if let Some(t) = ticket {
                        self.finished.insert(t, ok);
                    }
                }
                Msg::Commits { id, request, read } => {
                    if self.requests.get(&format!("commits {id}")) != Some(&request) {
                        continue;
                    }
                    match read {
                        CommitsRead::List(commits, cut) => {
                            let mut set = CommitSet { cut, ..CommitSet::new(commits) };
                            set.early = set.loading() || prefs::read(|p| p.experimental_commits_while_loading);
                            self.commits.insert(id.clone(), Loadable::Loaded(Rc::new(set)));
                        }
                        CommitsRead::Files(read) => {
                            if let Some(Loadable::Loaded(set)) = self.commits.get_mut(&id) {
                                Rc::make_mut(set).land(read);
                            }
                        }
                        CommitsRead::Failed(e) => {
                            self.commits.insert(id.clone(), Loadable::Failed(e));
                        }
                    }
                    let done = match self.commits.get(&id) {
                        Some(Loadable::Failed(_)) => true,
                        Some(Loadable::Loaded(set)) => set.read() == set.commits.len(),
                        _ => false,
                    };
                    if done {
                        self.commit_crawls.remove(&id);
                    }
                }
                Msg::Jobs { id, request, result } => self.landed_jobs(id, request, result),
                Msg::Retried { id, job, name, was, result } => self.landed_retry(id, job, &name, was, result),
                Msg::JobLog { key, request, result } => {
                    self.landed_poll(&format!("log {key}"), request);
                    if self.requests.get(&format!("log {key}")) == Some(&request) {
                        self.job_logs.insert(key, result.map_or_else(Loadable::Failed, |log| Loadable::Loaded(Rc::new(log))));
                    }
                }
                Msg::NoteChanged { id, was, at, deleted, ticket, result } => {
                    self.finished.insert(ticket, result.is_ok());
                    match result {
                        Ok(()) => self.show(if deleted { "Deleted your comment" } else { "Saved your comment" }),
                        Err(e) => {
                            self.restore_thread(&id, was, at);
                            let verb = if deleted { "delete" } else { "save" };
                            self.show(&format!("Couldn’t {verb} your comment: {e}"));
                        }
                    }
                    if let Some(item) = self.item(&id).cloned() {
                        self.load_discussions(&item);
                    }
                }
                Msg::People { key, result } => {
                    self.people.insert(key, result.map_or_else(Loadable::Failed, |found| Loadable::Loaded(Rc::new(found))));
                }
                Msg::Edited { result, message, ticket } => self.landed_edit(result, message, ticket),
                Msg::FileText { key, request, result } => self.landed_file_text(key, request, result),
                Msg::Cached { id, requests, detail } => {
                    let latest = self.is_latest("diffs", &id, requests.0) && self.is_latest("threads", &id, requests.1);
                    if let Some(detail) = detail.filter(|_| latest) {
                        self.land_cached(id, *detail);
                    }
                }
            }
        }
        effects.notify.extend(self.land_thread_events(personal));
        if let Some(at) = snooze::next_wake(&self.holds).filter(|_| !self.offline) {
            let wait = (at - Utc::now()).num_milliseconds() as f64 / 1000.0;
            if wait <= 0.0 {
                self.wake_holds();
                self.badge_stale = true;
                changed = true;
            } else {
                let at = now + wait;
                effects.wake_at = Some(effects.wake_at.map_or(at, |w| w.min(at)));
            }
        }
        if std::mem::take(&mut self.badge_stale) {
            effects.badge = Some(self.badge());
            changed = true;
        }
        if changed {
            self.fetch_ahead();
        }
        (changed, effects)
    }

    fn note_changes(&mut self, fresh: &[(Forge, Vec<MergeRequest>)], live: Option<&HashSet<String>>) -> Vec<Notice> {
        if self.offline {
            return vec![];
        }
        let (prev, known, initialized, levels, banners) =
            prefs::read(|p| (p.inbox_snapshot.clone(), p.known_requests.clone(), p.known_requests_initialized, p.inbox_levels.clone(), p.notify));
        let forges: Vec<Forge> = fresh.iter().map(|(f, _)| *f).collect();
        let mut prev = match prev {
            Some(prev) => prev,
            None if initialized => inbox::Snapshot { pending_review_forges: self.forges().into_iter().collect(), ..inbox::Snapshot::default() },
            None => inbox::Snapshot::default(),
        };
        for forge in &forges {
            if !prev.pending_review_forges.remove(forge) {
                continue;
            }
            let waiting: Vec<&MergeRequest> =
                self.accounts.get(forge).map(|a| a.open.iter().filter(|m| m.my_state.needs_review()).collect()).unwrap_or_default();
            let seeded = inbox::Snapshot::from_known(&known, &waiting, &[*forge]);
            prev.reviews.extend(seeded.reviews);
            prev.review_forges.extend(seeded.review_forges);
        }
        let mut merged_here = self.merged_here.clone();
        merged_here.extend(self.walks.iter().flat_map(|w| w.merged.iter().cloned()));
        let ended: Vec<Vec<MergeRequest>> =
            fresh.iter().map(|(forge, lagged)| self.accounts.get(forge).map(|a| a.done.iter().chain(lagged).cloned().collect()).unwrap_or_default()).collect();
        let looks: Vec<inbox::Look> = fresh
            .iter()
            .zip(&ended)
            .filter_map(|((forge, _), ended)| {
                let a = self.accounts.get(forge)?;
                Some(inbox::Look {
                    forge: *forge,
                    me: a.me.as_ref().map_or("", |m| m.username.as_str()),
                    open: &a.open,
                    mine: a.mine_error.is_none().then_some(a.mine.as_slice()),
                    mine_capped: a.mine.len() >= MINE_MAY_BE_CUT_AT,
                    ended,
                })
            })
            .collect();
        let now = Utc::now();
        let (next, mut found) = inbox::detect(&prev, &looks, &merged_here, now);
        found.retain(|e| inbox::level(&levels, e.kind) != inbox::Level::Off);
        snooze::quiet(&mut found, &self.holds);
        let loud: Vec<Event> = found.iter().filter(|e| !e.done).cloned().collect();
        let notices = inbox::notices(&loud, &levels, banners);
        inbox::add(&mut self.inbox, found);
        let waiting: HashSet<&str> = looks.iter().flat_map(|l| l.open.iter()).filter(|m| self.turn_of(m).to_review()).map(|m| m.id.as_str()).collect();
        for e in self.inbox.iter_mut().filter(|e| e.kind.review_turn() && forges.contains(&e.forge)) {
            if !waiting.contains(e.request.as_str()) {
                e.done = true;
            }
        }
        inbox::prune(&mut self.inbox, now, live);
        if let Some(live) = live {
            self.merged_here.retain(|id| live.contains(id));
        }
        let events = self.inbox.clone();
        let clear_known = next.pending_review_forges.is_empty();
        prefs::update(|p| {
            p.inbox_snapshot = Some(next);
            p.inbox = events;
            if clear_known {
                p.known_requests.clear();
            }
        });
        notices
    }

    fn land_thread_events(&mut self, mut found: Vec<Event>) -> Vec<Notice> {
        if found.is_empty() {
            return vec![];
        }
        let (levels, banners) = prefs::read(|p| (p.inbox_levels.clone(), p.notify));
        let now = Utc::now();
        let mut known: HashSet<_> = self.inbox.iter().map(|e| e.id.clone()).collect();
        found.retain(|e| {
            inbox::level(&levels, e.kind) != inbox::Level::Off && now - e.at < chrono::Duration::days(inbox::KEEP_DAYS) && known.insert(e.id.clone())
        });
        snooze::quiet(&mut found, &self.holds);
        if found.is_empty() {
            return vec![];
        }
        inbox::add(&mut self.inbox, found.clone());
        inbox::prune(&mut self.inbox, now, None);
        self.save_inbox();
        found.retain(|e| !e.done && self.inbox.iter().any(|saved| saved.id == e.id));
        inbox::notices(&found, &levels, banners)
    }

    fn thread_events(&self, id: &str, threads: &[Discussion]) -> Vec<Event> {
        let Some(item) = self.item(id).filter(|_| !self.offline) else { return vec![] };
        let Some(me) = self.accounts.get(&item.forge).and_then(|a| a.me.as_ref()) else { return vec![] };
        let seen =
            if self.selected_id.as_deref() == Some(id) || self.windowed.iter().any(|w| w == id) { self.seen_before.get(id) } else { self.last_seen.get(id) };
        let Some(&seen) = seen else { return vec![] };
        inbox::from_threads(item, &me.username, threads, |n| n.created_at.timestamp() as f64 > seen)
    }

    pub fn new_events(&self) -> impl Iterator<Item = &Event> {
        self.inbox.iter().filter(|e| !e.done)
    }

    pub fn news_count(&self) -> usize {
        self.new_events().map(|e| e.request.as_str()).collect::<HashSet<_>>().len()
    }

    pub fn has_news(&self, id: &str) -> bool {
        self.new_events().any(|e| e.request == id)
    }

    fn save_inbox(&self) {
        if !self.offline {
            let events = self.inbox.clone();
            prefs::update(|p| p.inbox = events);
        }
    }

    pub fn mark_all_done(&mut self) {
        if self.inbox.iter().any(|e| !e.done) {
            self.inbox.iter_mut().for_each(|e| e.done = true);
            self.save_inbox();
        }
    }

    pub fn mark_request_done(&mut self, id: &str) {
        if self.has_news(id) {
            self.inbox.iter_mut().filter(|e| e.request == id).for_each(|e| e.done = true);
            self.save_inbox();
        }
    }

    pub fn open_request(&mut self, id: &str) -> Option<String> {
        let Some(item) = self.item(id).cloned() else {
            let url = self.inbox.iter().find(|e| e.request == id).map(|e| e.url.clone());
            self.mark_request_done(id);
            return url.filter(|u| !u.is_empty());
        };
        self.mode = if self.is_mine(&item) {
            QueueMode::Mine
        } else if !item.is_open() {
            QueueMode::Done
        } else {
            match self.turn_of(&item) {
                Turn::Mine | Turn::CameBack => QueueMode::ToReview,
                Turn::Waiting => {
                    self.waiting_open = true;
                    QueueMode::ToReview
                }
                Turn::Done => QueueMode::Reviewed,
            }
        };
        self.select(Some(item.id));
        None
    }

    pub fn open_event(&mut self, event: &str) -> Option<String> {
        let request = self.inbox.iter().find(|e| e.id == event)?.request.clone();
        self.open_request(&request)
    }

    pub fn merge_here(&mut self, item: &MergeRequest) {
        self.merge(item);
        if self.busy.is_some() {
            self.merged_here.insert(item.id.clone());
        }
    }

    pub fn is_held(&self, item: &MergeRequest) -> bool {
        self.holds.contains_key(&item.id)
    }

    pub fn hold_of(&self, id: &str) -> Option<&Snooze> {
        self.holds.get(id)
    }

    pub fn can_snooze(&self, item: &MergeRequest) -> bool {
        item.is_open() && (self.is_mine(item) || self.turn_of(item).to_review())
    }

    pub fn waits(&self, item: &MergeRequest) -> bool {
        item.is_open() && self.turn_of(item) == Turn::Waiting
    }

    pub fn waiting_items(&self) -> Vec<MergeRequest> {
        if self.mode != QueueMode::ToReview {
            return vec![];
        }
        let drafts = prefs::read(|p| p.show_drafts);
        let query = self.filter.trim().to_lowercase();
        let mut waiting: Vec<MergeRequest> = self
            .open_view()
            .into_iter()
            .filter(|m| self.waits(m) && (drafts || !m.draft) && (query.is_empty() || matches(m, &query)))
            .filter(|m| self.author_filter.as_ref().is_none_or(|a| *a == m.author.username))
            .cloned()
            .collect();
        waiting.sort_by_key(|m| std::cmp::Reverse(m.my_review_at.unwrap_or(m.updated_at)));
        waiting
    }

    pub fn review_again(&mut self, id: &str) {
        let Some(item) = self.item(id).cloned().filter(|m| self.waits(m)) else { return };
        self.moved_back.insert(item.id.clone(), MovedBack::new(&item, Utc::now()));
        self.save_moved_back();
        self.show("Moved back to To review");
        self.badge_stale = true;
    }

    fn save_moved_back(&self) {
        if !self.offline {
            let moved = self.moved_back.clone();
            prefs::update(|p| p.moved_back = moved);
        }
    }

    fn prune_moved_back(&mut self, loaded: &[Forge]) {
        let loaded: Vec<Forge> = loaded.iter().copied().filter(|f| self.accounts.get(f).is_some_and(|a| a.error.is_none())).collect();
        let open: Vec<&MergeRequest> = self.accounts.values().flat_map(|a| &a.open).filter(|m| m.is_open()).collect();
        let mut moved = self.moved_back.clone();
        turn::prune(&mut moved, &open, &loaded);
        if moved != self.moved_back {
            self.moved_back = moved;
            self.save_moved_back();
        }
    }

    pub fn filtering(&self) -> bool {
        !self.filter.trim().is_empty() || self.author_filter.is_some() || (self.mode == QueueMode::Mine && self.mine_filter.is_some())
    }

    pub fn held_items(&self) -> Vec<(MergeRequest, Snooze)> {
        let drafts = prefs::read(|p| p.show_drafts);
        let items: Vec<&MergeRequest> = match self.mode {
            QueueMode::ToReview => self.open_view().into_iter().filter(|m| self.turn_of(m).to_review() && (drafts || !m.draft)).collect(),
            QueueMode::Mine => self.mine_view().into_iter().filter(|m| m.is_open()).collect(),
            _ => return vec![],
        };
        let query = self.filter.trim().to_lowercase();
        let shown = |m: &&MergeRequest| {
            (query.is_empty() || matches(m, &query))
                && self.author_filter.as_ref().is_none_or(|a| *a == m.author.username)
                && (self.mode != QueueMode::Mine || self.mine_filter.is_none_or(|f| self.status_of(m).standing.group() == f))
        };
        let mut held: Vec<(MergeRequest, Snooze)> = items.into_iter().filter(shown).filter_map(|m| Some((m.clone(), self.holds.get(&m.id)?.clone()))).collect();
        let order = |s: &Snooze| match s.hold {
            Hold::Time(at) => (0, at.timestamp()),
            Hold::Change => (1, -s.since.timestamp()),
            Hold::Mute => (2, -s.since.timestamp()),
        };
        held.sort_by_key(|(_, s)| order(s));
        held
    }

    pub fn snooze(&mut self, id: &str, hold: Hold) {
        let Some(item) = self.item(id).cloned() else { return };
        if !self.can_snooze(&item) {
            return;
        }
        let before = self.visible_items();
        let mine = self.is_mine(&item);
        let held = Snooze::new(&item, hold, mine, Utc::now());
        let set = Some((held.hold, held.since));
        let was = self.holds.insert(item.id.clone(), held);
        self.save_holds();
        let news = self.inbox.iter().filter(|e| e.request == item.id && !e.done).map(|e| e.id.clone()).collect();
        self.mark_request_done(&item.id);
        let mut moved_to = None;
        if let Some(at) = before.iter().position(|m| m.id == id).filter(|_| self.selected_id.as_deref() == Some(id)) {
            let next = before[at + 1..].iter().chain(before[..at].iter().rev()).find(|m| !self.is_held(m)).map(|m| m.id.clone());
            moved_to = Some(next.clone());
            self.select(next);
        }
        let noun = item.kind().noun();
        let message = match hold {
            Hold::Time(at) => format!("Snoozed until {}", snooze::until(at, &Local::now())),
            Hold::Change => "Snoozed until it changes".into(),
            Hold::Mute => format!("Muted this {noun}"),
        };
        self.say(&message, Some(Reversal::Hold { id: item.id, was, set, news, moved_to }));
        self.badge_stale = true;
    }

    pub fn unsnooze(&mut self, id: &str) {
        let Some(was) = self.holds.remove(id) else { return };
        self.save_holds();
        let message = if was.hold.muted() { "Unmuted" } else { "Unsnoozed" };
        self.say(message, Some(Reversal::Hold { id: id.into(), was: Some(was), set: None, news: vec![], moved_to: None }));
        if self.holds.is_empty() {
            self.snoozed_open = false;
        }
        self.badge_stale = true;
    }

    pub fn undo(&mut self, undo: &Reversal) -> bool {
        let Reversal::Hold { id, was, set, news, moved_to } = undo;
        if self.holds.get(id).map(|h| (h.hold, h.since)) != *set {
            return false;
        }
        match was {
            Some(was) => self.holds.insert(id.clone(), was.clone()),
            None => self.holds.remove(id),
        };
        self.save_holds();
        if self.holds.is_empty() {
            self.snoozed_open = false;
        }
        if moved_to.as_ref().is_some_and(|to| *to == self.selected_id) && self.item(id).is_some() {
            self.select(Some(id.clone()));
        }
        let mut reopened = false;
        for event in self.inbox.iter_mut().filter(|e| news.contains(&e.id)) {
            reopened |= std::mem::take(&mut event.done);
        }
        if reopened {
            self.save_inbox();
        }
        self.badge_stale = true;
        true
    }

    fn wake_holds(&mut self) {
        let mut holds = std::mem::take(&mut self.holds);
        let woken = snooze::wake(&mut holds, |id| self.every_item().find(|m| m.id == id && m.is_open()), Utc::now());
        self.holds = holds;
        if !woken.is_empty() {
            self.save_holds();
        }
        if self.holds.is_empty() {
            self.snoozed_open = false;
        }
    }

    fn prune_holds(&mut self, loaded: &[Forge], fresh: &[(Forge, Vec<MergeRequest>)]) {
        let now = Utc::now();
        let mut holds = self.holds.clone();
        for forge in loaded {
            let Some(a) = self.accounts.get(forge).filter(|a| a.error.is_none() && a.mine_error.is_none() && a.mine.len() < MINE_MAY_BE_CUT_AT) else {
                continue;
            };
            let open: HashSet<&str> = a.open.iter().chain(&a.mine).filter(|m| m.is_open()).map(|m| m.id.as_str()).collect();
            let lagged = fresh.iter().filter(|(f, _)| f == forge).flat_map(|(_, l)| l);
            let ended: HashSet<&str> = a.done.iter().chain(lagged).map(|m| m.id.as_str()).collect();
            snooze::prune(&mut holds, *forge, &open, &ended, now);
        }
        if holds != self.holds {
            self.holds = holds;
            self.save_holds();
        }
        if self.holds.is_empty() {
            self.snoozed_open = false;
        }
    }

    fn save_holds(&self) {
        if !self.offline {
            let holds = self.holds.clone();
            prefs::update(|p| p.snoozed = holds);
        }
    }

    pub fn load_fixture(&mut self, accounts: BTreeMap<Forge, Account>, diffs: HashMap<String, Vec<FileDiff>>, threads: HashMap<String, Vec<Discussion>>) {
        self.offline = true;
        self.accounts = accounts;
        self.review_stacks.clear();
        self.pending_reviews.clear();
        self.diffs = diffs.into_iter().map(|(k, v)| (k, Loadable::Loaded(Rc::new(v)))).collect();
        self.discussions = threads.into_iter().map(|(k, v)| (k, Loadable::Loaded(Rc::new(v)))).collect();
    }
}

#[derive(Clone, Debug, Default)]
pub struct Written {
    pub title: String,
    pub description: String,
}

const SAVE_TRIES: usize = 3;

/// Whether two descriptions read the same: a forge may keep the line endings of the browser
/// they were typed in.
fn same_text(a: &str, b: &str) -> bool {
    a.trim_end().lines().eq(b.trim_end().lines())
}

pub fn description_moved(forge: Forge) -> String {
    format!("The description changed on {} while you were editing. Save again to replace it with yours.", forge.name())
}

pub const NOT_LOADED: &str = "The changes haven’t loaded yet, so there’s nothing to approve.";

pub const NOT_LOADED_FAILED: &str = "The changes didn’t load, so there’s nothing to approve.";

pub const OFFLINE: &str = "You’re offline, so nothing was sent.";

pub const NO_COMMIT: &str = "The changes moved while loading, so your approval wasn’t sent. They’re loading again.";

pub const HEAD_MOVED: &str = "New changes arrived, so your approval wasn’t sent. Read them, then approve again.";

pub const MERGE_MOVED: &str = "New changes arrived, so it wasn’t merged. Read them, then merge again.";

pub const AUTO_MERGE_MOVED: &str = "New changes arrived, so auto-merge wasn’t turned on. Read them, then try again.";

pub const NO_HEAD: &str = "Mrow doesn’t know which commit it would merge. Refresh, then try again.";

pub fn pending_elsewhere(forge: Forge) -> String {
    format!(
        "Your pending comments were written on a different commit from the one you’ve read, so your approval wasn’t sent. Send them with Comment, then approve the {}.",
        forge.noun()
    )
}

fn head_moved_or(forge: Forge, error: String) -> String {
    if forge.pending_elsewhere(&error) { pending_elsewhere(forge) } else { said_moved(forge, error, HEAD_MOVED) }
}

fn said_moved(forge: Forge, error: String, moved: &str) -> String {
    if forge.head_moved(&error) { moved.into() } else { error }
}

fn record_reviewed(url: String, revision: super::since::ReviewedRevision) {
    prefs::update(|p| {
        if let Some(sha) = &revision.head {
            p.review_checkpoints.insert(url.clone(), sha.clone());
        }
        if revision.head.is_some() || !p.reviewed_revisions.contains_key(&url) {
            p.reviewed_revisions.insert(url, revision);
        }
    });
}

fn stopped_message(forge: Forge, verdict: Verdict, stop: &Stopped, summary: bool) -> String {
    let why = if stop.error.ends_with(['.', '!', '?']) { stop.error.clone() } else { format!("{}.", stop.error) };
    let Sent { verdict: approved, comments, summary: posted } = stop.sent;
    match (verdict, stop.at) {
        (Verdict::Approve, ReviewStep::Comments) if approved => {
            let also = if summary { ", and your summary is still in the box" } else { "" };
            format!("Approved, but your comments couldn’t be posted: {why} They’re still pending{also}.")
        }
        (Verdict::Approve, ReviewStep::Summary) if approved => format!("Approved, but your summary couldn’t be posted: {why} It’s still in the box."),
        (Verdict::RequestChanges, ReviewStep::Summary) if comments => {
            format!("Your comments were posted, but your summary couldn’t be, so changes weren’t requested: {why} The summary is still in the box.")
        }
        (_, ReviewStep::Summary) if comments => format!("Your comments were posted, but your summary couldn’t be: {why} It’s still in the box."),
        (Verdict::RequestChanges, ReviewStep::Verdict) if comments || posted => {
            let out = match (comments, posted) {
                (true, true) => "Your comments and summary were posted",
                (true, false) => "Your comments were posted",
                _ => "Your summary was posted",
            };
            format!("{out}, but changes couldn’t be requested: {why}")
        }
        _ => head_moved_or(forge, stop.error.clone()),
    }
}

fn reviewed(me: Option<Person>, state: ReviewState) -> impl Fn(&mut MergeRequest) {
    move |m| {
        m.my_state = state;
        if state != ReviewState::Unapproved {
            m.my_review_at = Some(Utc::now());
            m.pushed_since_review = None;
        }
        let Some(me) = &me else { return };
        let is_me = |username: &str| username.eq_ignore_ascii_case(&me.username);
        let approved = match state {
            ReviewState::Approved => true,
            ReviewState::Unapproved => false,
            _ => m.approved_by.iter().any(|u| is_me(u)),
        };
        m.approved_by.retain(|u| !is_me(u));
        if approved {
            m.approved_by.push(me.username.clone());
        }
        for r in m.reviewers.iter_mut().filter(|r| is_me(&r.person.username)) {
            r.state = state;
            r.approved = approved;
        }
    }
}

fn merged(m: &mut MergeRequest) {
    m.state = "merged".into();
    m.merged_at = Some(Utc::now());
}

/// A comment of mine the forge took, shown until the reload brings its own. The forge's ids
/// are positive, so this one can't be mistaken for one to edit or reply to.
fn posted(me: Person, body: String) -> Note {
    let at = Utc::now();
    Note {
        id: -at.timestamp_micros(),
        body,
        author: me,
        created_at: at,
        system: false,
        resolvable: None,
        resolved: None,
        position: None,
        pending: false,
        node_id: None,
    }
}

const JOBS_EVERY: f64 = 15.0;

impl Store {
    pub fn log_key(id: &str, job: i64) -> String {
        format!("{id}|{job}")
    }

    pub fn tick_jobs(&mut self, now: f64, shown: Option<&str>) -> (bool, Option<f64>) {
        if self.offline {
            return (false, None);
        }
        let Some(item) = shown.and_then(|id| self.item(id)).cloned() else { return (false, None) };
        let jobs = match self.jobs.get(&item.id) {
            None if item.pipeline.is_some() => {
                self.load_jobs(&item);
                self.jobs_poll = Some((item.id.clone(), now + JOBS_EVERY));
                return (true, None);
            }
            Some(Loadable::Loaded(jobs)) => jobs.clone(),
            _ => return (false, None),
        };
        let due = self.jobs_poll.as_ref().filter(|(id, _)| *id == item.id).map(|(_, at)| *at);
        let forced = due == Some(0.0);
        if !forced && !jobs.iter().any(Job::active) {
            self.jobs_poll = None;
            return (false, None);
        }
        let due = due.unwrap_or(now + JOBS_EVERY);
        if now < due {
            self.jobs_poll = Some((item.id.clone(), due));
            return (false, Some(due));
        }
        if !self.polling.contains_key(&format!("jobs {}", item.id)) {
            self.load_jobs(&item);
        }
        let growing: Vec<&Job> = jobs
            .iter()
            .filter(|j| j.active())
            .filter(|j| {
                let key = Self::log_key(&item.id, j.id);
                self.open_logs.contains(&key) && !self.polling.contains_key(&format!("log {key}"))
            })
            .collect();
        for job in growing {
            self.load_log(&item, job);
        }
        let next = now + JOBS_EVERY;
        self.jobs_poll = Some((item.id.clone(), next));
        (true, Some(next))
    }

    fn forget_jobs(&mut self, forges: &[Forge]) {
        if self.jobs.is_empty() && self.job_logs.is_empty() && self.open_logs.is_empty() && self.polling.is_empty() && self.jobs_poll.is_none() {
            return;
        }
        let keep: HashSet<&str> = self
            .accounts
            .iter()
            .filter(|(f, _)| !forges.contains(f))
            .flat_map(|(_, a)| a.open.iter().chain(&a.done).chain(&a.mine))
            .map(|m| m.id.as_str())
            .collect();
        let selected = self.selected_id.as_deref().filter(|id| !keep.contains(id));
        self.jobs.retain(|id, v| keep.contains(id.as_str()) || (selected == Some(id.as_str()) && v.value().is_some()));
        let mut keep = keep;
        if let Some(id) = selected {
            keep.insert(id);
        }
        let kept_log = |key: &str| key.rsplit_once('|').is_some_and(|(id, _)| keep.contains(id));
        self.job_logs.retain(|key, _| kept_log(key));
        self.open_logs.retain(|key| kept_log(key));
        if let Some(id) = selected.filter(|id| self.jobs.contains_key(*id)) {
            self.jobs_poll = Some((id.to_string(), 0.0));
        } else if self.jobs_poll.as_ref().is_some_and(|(id, _)| !keep.contains(id.as_str())) {
            self.jobs_poll = None;
        }
        let stale_polls: Vec<String> = self
            .polling
            .keys()
            .filter(|key| {
                if let Some(id) = key.strip_prefix("jobs ") {
                    return !keep.contains(id) || (selected == Some(id) && !self.jobs.contains_key(id));
                }
                key.strip_prefix("log ").is_some_and(|rest| !kept_log(rest))
            })
            .cloned()
            .collect();
        for key in stale_polls {
            self.polling.remove(&key);
            self.start_request(key);
        }
    }

    pub(crate) fn load_jobs(&mut self, item: &MergeRequest) {
        if self.offline {
            return;
        }
        if self.jobs.get(&item.id).and_then(Loadable::value).is_none() {
            self.jobs.insert(item.id.clone(), Loadable::Loading);
        }
        let key = format!("jobs {}", item.id);
        let request = self.start_request(key.clone());
        self.polling.insert(key, request);
        let item = item.clone();
        self.bg.spawn(move || Msg::Jobs { id: item.id.clone(), request, result: item.kind().jobs(&item) });
    }

    fn landed_jobs(&mut self, id: String, request: u64, result: Result<Vec<Job>, String>) {
        self.landed_poll(&format!("jobs {id}"), request);
        if self.requests.get(&format!("jobs {id}")) != Some(&request) {
            return;
        }
        match result {
            Ok(jobs) => {
                self.jobs.insert(id, Loadable::Loaded(Rc::new(jobs)));
            }
            Err(_) if self.jobs.get(&id).and_then(Loadable::value).is_some() => {}
            Err(e) => {
                self.jobs.insert(id, Loadable::Failed(e));
            }
        }
    }

    pub fn retry_job(&mut self, item: &MergeRequest, job: &Job) {
        if self.offline || !self.show_job_status(&item.id, job.id, PipelineStatus::Pending) {
            return;
        }
        self.start_request(format!("jobs {}", item.id));
        let (it, j) = (item.clone(), job.clone());
        self.bg.spawn(move || Msg::Retried { id: it.id.clone(), job: j.id, name: j.name.clone(), was: j.status, result: it.kind().retry_job(&it, &j) });
    }

    fn landed_retry(&mut self, id: String, job: i64, name: &str, was: PipelineStatus, result: Result<(), String>) {
        let run = was == PipelineStatus::Manual;
        match result {
            Ok(()) => {
                self.show(&if run { format!("Started {name}") } else { format!("Retrying {name}") });
                let key = Self::log_key(&id, job);
                self.open_logs.remove(&key);
                self.job_logs.remove(&key);
                if let Some(item) = self.item(&id).cloned() {
                    self.load_jobs(&item);
                }
            }
            Err(e) => {
                self.show_job_status(&id, job, was);
                let verb = if run { "run" } else { "retry" };
                self.show(&format!("Couldn’t {verb} {name}: {e}"));
            }
        }
    }

    fn show_job_status(&mut self, id: &str, job: i64, status: PipelineStatus) -> bool {
        let Some(Loadable::Loaded(jobs)) = self.jobs.get(id) else { return false };
        let Some(at) = jobs.iter().position(|j| j.id == job) else { return false };
        let mut jobs = jobs.as_ref().clone();
        jobs[at].status = status;
        if status == PipelineStatus::Pending {
            jobs[at].started_at = None;
            jobs[at].finished_at = None;
        }
        self.jobs.insert(id.to_string(), Loadable::Loaded(Rc::new(jobs)));
        true
    }

    pub fn failed_job(&self, item: &MergeRequest) -> Option<&Job> {
        let jobs = self.jobs.get(&item.id).and_then(Loadable::value)?;
        let named = item.failed_job.as_ref().and_then(|name| jobs.iter().find(|j| &j.name == name && j.failed_hard()));
        named.or_else(|| jobs.iter().find(|j| j.failed_hard())).filter(|j| j.offers_retry())
    }

    pub fn toggle_log(&mut self, item: &MergeRequest, job: &Job) {
        let key = Self::log_key(&item.id, job.id);
        if self.open_logs.remove(&key) {
            return;
        }
        self.open_logs.insert(key.clone());
        let stale = !matches!(self.job_logs.get(&key), Some(Loadable::Loaded(_) | Loadable::Loading)) || job.active();
        if stale {
            self.load_log(item, job);
        }
    }

    fn landed_poll(&mut self, key: &str, request: u64) {
        if self.polling.get(key) == Some(&request) {
            self.polling.remove(key);
        }
    }

    fn load_log(&mut self, item: &MergeRequest, job: &Job) {
        if self.offline {
            return;
        }
        let key = Self::log_key(&item.id, job.id);
        if self.job_logs.get(&key).and_then(Loadable::value).is_none() {
            self.job_logs.insert(key.clone(), Loadable::Loading);
        }
        let request = self.start_request(format!("log {key}"));
        self.polling.insert(format!("log {key}"), request);
        let (it, j) = (item.clone(), job.clone());
        self.bg.spawn(move || Msg::JobLog { key, request, result: it.kind().job_log(&it, &j) });
    }
}

pub const PEOPLE_PAGE: usize = 100;

impl Store {
    pub fn people_key(item: &MergeRequest, query: &str) -> (String, String) {
        (format!("{}/{}", reviewers::scope(item), item.project_path), query.trim().to_lowercase())
    }

    pub fn people(&self, item: &MergeRequest, query: &str) -> Option<&Loadable<Rc<Vec<Person>>>> {
        self.people.get(&Store::people_key(item, query))
    }

    pub fn find_people(&mut self, item: &MergeRequest, query: &str) {
        let key = Store::people_key(item, query);
        if self.offline || matches!(self.people.get(&key), Some(Loadable::Loading | Loadable::Loaded(_))) {
            return;
        }
        self.people.insert(key.clone(), Loadable::Loading);
        let (it, query) = (item.clone(), query.trim().to_string());
        self.bg.spawn(move || Msg::People { key, result: it.kind().find_people(&it, &query) });
    }

    pub fn default_reviewer(&self, item: &MergeRequest) -> Option<Person> {
        if !reviewers::could_ask(item) || !self.is_mine(item) {
            return None;
        }
        let favourites = reviewers::of(item);
        let username = &favourites.default_person()?.username;
        let found = |query: &str| self.people(item, query).and_then(Loadable::value).map(|p| p.as_slice());
        favourites.default_for(item, found(""), found(username))
    }

    pub fn find_default_reviewer(&mut self) -> bool {
        let Some(item) = self.selected().filter(|m| reviewers::could_ask(m) && self.is_mine(m)) else { return false };
        if self.offline {
            return false;
        }
        let favourites = reviewers::of(item);
        let Some(default) = favourites.wanted_for(item) else { return false };
        let query = match self.people(item, "") {
            None => "",
            Some(Loadable::Loaded(listed)) if favourites.default_for(item, Some(listed), None).is_none() => &default.username,
            _ => return false,
        };
        if self.people(item, query).is_some() {
            return false;
        }
        let item = item.clone();
        self.find_people(&item, query);
        true
    }

    fn reshape(&mut self, key: &RequestKey, change: impl Fn(&mut MergeRequest)) -> Option<MergeRequest> {
        let was = self.every_item().find(|m| m.is(key)).cloned()?;
        for account in self.accounts.values_mut() {
            for m in account.open.iter_mut().chain(account.done.iter_mut()).chain(account.mine.iter_mut()).filter(|m| m.is(key)) {
                change(m);
            }
        }
        Some(was)
    }

    fn perform_edit(
        &mut self,
        item: &MergeRequest,
        label: &str,
        message: String,
        change: impl Fn(&mut MergeRequest) + 'static,
        undo: impl Fn(&mut MergeRequest, &MergeRequest) + 'static,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> u64 {
        let ticket = self.ticket();
        #[cfg(test)]
        let answer = self.answer.take();
        #[cfg(not(test))]
        let answer: Option<Result<(), String>> = None;
        if self.offline && answer.is_none() {
            self.finished.insert(ticket, false);
            return ticket;
        }
        let was = self.reshape(&item.key(), &change).unwrap_or_else(|| item.clone());
        let saving = Some(Saving { ticket, was, undo: Box::new(undo) });
        self.overlays.push(Overlay { key: item.key(), from: self.refresh_gen + 1, change: Rc::new(change), saving });
        self.busy = Some(label.into());
        self.bg.spawn(move || Msg::Edited { result: answer.unwrap_or_else(work), message, ticket });
        ticket
    }

    fn landed_edit(&mut self, result: Result<(), String>, message: String, ticket: u64) {
        self.busy = None;
        self.finished.insert(ticket, result.is_ok());
        let from = self.refresh_gen + 1;
        let at = self.overlays.iter().position(|o| o.saving.as_ref().is_some_and(|s| s.ticket == ticket));
        match result {
            Ok(()) => {
                if let Some(at) = at {
                    let saved = &mut self.overlays[at];
                    (saved.saving, saved.from) = (None, from);
                }
                self.show(&message);
            }
            Err(e) => {
                if let Some(Overlay { key, saving: Some(Saving { was, undo, .. }), .. }) = at.map(|at| self.overlays.remove(at)) {
                    self.reshape(&key, |m| undo(m, &was));
                }
                self.show(&e);
            }
        }
        self.refresh();
    }

    pub fn add_reviewer(&mut self, item: &MergeRequest, person: &Person) {
        let asked = item.reviewers.iter().any(|r| r.kind != ReviewerKind::Team && r.person.username.eq_ignore_ascii_case(&person.username));
        if asked || self.reviewers_held(item) {
            return;
        }
        let (it, who) = (item.clone(), person.clone());
        let first = person.name.split(' ').next().unwrap_or(&person.name).to_string();
        let added = Reviewer { person: person.clone(), state: ReviewState::Unreviewed, approved: false, kind: ReviewerKind::Person };
        let undone = added.clone();
        self.perform_edit(
            item,
            &format!("Asking {first}…"),
            format!("Asked {first} to review"),
            move |m| {
                if !m.reviewers.iter().any(|r| same_reviewer(r, &added)) {
                    m.reviewers.push(added.clone());
                }
            },
            move |m, was| {
                if !was.reviewers.iter().any(|r| same_reviewer(r, &undone)) {
                    m.reviewers.retain(|r| !same_reviewer(r, &undone));
                }
            },
            move || it.kind().add_reviewer(&it, &who.username),
        );
    }

    pub fn remove_reviewer(&mut self, item: &MergeRequest, reviewer: &Reviewer) {
        if reviewer.kind == ReviewerKind::Unknown || self.reviewers_held(item) {
            return;
        }
        if !mine::can_remove(item, reviewer) {
            self.show(&format!("{} already reviewed it, and {} keeps everyone who reviewed on the list.", reviewer.person.name, item.kind().name()));
            return;
        }
        let (it, who) = (item.clone(), reviewer.clone());
        let (gone, back) = (reviewer.clone(), reviewer.clone());
        self.perform_edit(
            item,
            &format!("Removing {}…", reviewer.person.name),
            format!("Removed {}", reviewer.person.name),
            move |m| m.reviewers.retain(|r| !same_reviewer(r, &gone)),
            move |m, was| {
                let at = was.reviewers.iter().position(|r| same_reviewer(r, &back));
                if let Some(at) = at.filter(|_| !m.reviewers.iter().any(|r| same_reviewer(r, &back))) {
                    m.reviewers.insert(at.min(m.reviewers.len()), was.reviewers[at].clone());
                }
            },
            move || it.kind().remove_reviewer(&it, &who),
        );
    }

    pub fn ask_again(&mut self, item: &MergeRequest, reviewers: Vec<Reviewer>) {
        if reviewers.is_empty() || reviewers.iter().any(|r| r.kind == ReviewerKind::Unknown) || self.reviewers_held(item) {
            return;
        }
        let first: Vec<&str> = reviewers.iter().map(|r| r.person.name.split(' ').next().unwrap_or(&r.person.name)).collect();
        let who = match first.as_slice() {
            [one] => one.to_string(),
            [a, b] => format!("{a} and {b}"),
            [a, rest @ ..] => format!("{a} and {} others", rest.len()),
            [] => String::new(),
        };
        let asked = reviewers.clone();
        let theirs = reviewers.clone();
        let it = item.clone();
        let at = Utc::now();
        self.perform_edit(
            item,
            &format!("Asking {who} again…"),
            format!("Asked {who} again"),
            move |m| {
                m.updated_at = m.updated_at.max(at);
                for r in m.reviewers.iter_mut().filter(|r| asked.iter().any(|a| same_reviewer(r, a))) {
                    r.state = ReviewState::Unreviewed;
                }
            },
            move |m, was| {
                for r in m.reviewers.iter_mut().filter(|r| r.state == ReviewState::Unreviewed && theirs.iter().any(|a| same_reviewer(r, a))) {
                    r.state = was.reviewers.iter().find(|w| same_reviewer(w, r)).map_or(r.state, |w| w.state);
                }
                if m.updated_at == at {
                    m.updated_at = was.updated_at;
                }
            },
            move || reviewers.iter().try_for_each(|r| it.kind().ask_again(&it, r)),
        );
    }

    /// Rebases it (GitLab) or merges the target in (GitHub).
    pub fn update_branch(&mut self, item: &MergeRequest) {
        let it = item.clone();
        let done = format!("{} {}", item.kind().updated_branch(), item.short_reference());
        let shown = Outcome::item(item, |m| {
            if m.merge_status.as_deref() == Some("need_rebase") {
                m.merge_status = None;
            }
        });
        self.perform(item.kind().updating_branch(), done, true, None, shown, move || it.kind().update_branch(&it));
    }

    pub fn set_open(&mut self, item: &MergeRequest, open: bool) {
        let it = item.clone();
        let (label, done) = if open { ("Reopening…", "Reopened") } else { ("Closing…", "Closed") };
        let closed_at = (!open).then(Utc::now);
        self.perform_edit(
            item,
            label,
            format!("{done} {}", item.short_reference()),
            move |m| {
                m.state = if open { "opened" } else { "closed" }.into();
                m.closed_at = closed_at;
            },
            |m, was| {
                m.state = was.state.clone();
                m.closed_at = was.closed_at;
            },
            move || it.kind().set_open(&it, open),
        );
    }

    /// Saves a new title and description, sending only what I changed `from` what the editor
    /// opened with. `title` is as typed: on a GitLab draft, its prefix goes back on (see
    /// `mine::edited_title`). A description that has changed there too isn't replaced: the save
    /// is refused, says so, and leaves the forge's in `overtaken`, under the ticket. It's read just
    /// before the save, and a GitLab that counts versions (`gitlab::edit`) refuses the save if
    /// someone else's got in between. On GitHub and an older GitLab one can still be overwritten in
    /// that moment.
    pub fn edit_request(&mut self, item: &MergeRequest, from: &Written, title: &str, description: &str) -> u64 {
        let new_title = (title.trim() != from.title.trim()).then(|| mine::edited_title(item, title));
        let new_description = (description.trim_end() != from.description.trim_end()).then(|| description.trim_end().to_string());
        if new_title.is_none() && new_description.is_none() {
            let t = self.ticket();
            self.finished.insert(t, true);
            return t;
        }
        let it = item.clone();
        let opened_with = from.description.clone();
        let theirs = Arc::new(OnceLock::new());
        let found = theirs.clone();
        let (t, d) = (new_title.clone(), new_description.clone());
        let (titled, described) = (t.is_some(), d.is_some());
        let ticket = self.perform_edit(
            item,
            "Saving…",
            "Saved".into(),
            move |m| {
                if let Some(t) = &t {
                    m.title = t.clone();
                }
                if let Some(d) = &d {
                    m.description = d.clone();
                }
            },
            move |m, was| {
                if titled {
                    m.title = was.title.clone();
                }
                if described {
                    m.description = was.description.clone();
                }
            },
            move || {
                let forge = it.kind();
                let title = new_title.as_deref();
                let Some(mine) = new_description.as_deref() else { return forge.edit(&it, title, None, None) };
                let mut tries = 0;
                loop {
                    let now = forge.description(&it)?;
                    if !same_text(&now.text, &opened_with) && !same_text(&now.text, mine) {
                        let _ = found.set(now.text);
                        return Err(description_moved(forge));
                    }
                    tries += 1;
                    match forge.edit(&it, title, Some(mine), now.version) {
                        Err(e) if tries < SAVE_TRIES && forge.edit_overtaken(&e) => {}
                        saved => return saved,
                    }
                }
            },
        );
        self.overtaken.insert(ticket, theirs);
        ticket
    }
}

/// Whether two entries are the same reviewer. A team's slug may be someone's username.
fn same_reviewer(a: &Reviewer, b: &Reviewer) -> bool {
    a.kind == b.kind && a.person.username.eq_ignore_ascii_case(&b.person.username)
}

impl Store {
    pub fn restore(&mut self, disk: Disk) {
        if self.offline {
            return;
        }
        let saved = disk.read_queue();
        self.saved.disk = Some(disk);
        let Some(saved) = saved else { return };
        let forges = self.forges();
        for (forge, mut a) in saved.accounts {
            if !forges.contains(&forge) || a.host.trim() != forge.cli().host() || self.accounts.contains_key(&forge) {
                continue;
            }
            for item in a.open.iter_mut().chain(a.done.iter_mut()).chain(a.mine.iter_mut()) {
                item.host.get_or_insert_with(|| a.host.trim().to_string());
            }
            let account = Account {
                setting: a.host,
                me: Some(a.me),
                open: a.open,
                done: a.done,
                mine: a.mine,
                mine_error: a.mine_error,
                error: None,
                last_refreshed: Some(a.refreshed_at),
            };
            self.accounts.insert(forge, account);
            self.saved.restored.insert(forge);
        }
        if self.saved.restored.is_empty() || self.selected_id.is_some() {
            return;
        }
        let forge = self.forge;
        let next = saved
            .selected
            .filter(|id| self.item(id).is_some())
            .or_else(|| self.tab_items().into_iter().find(|m| m.kind() == forge).map(|m| m.id))
            .or_else(|| self.visible_items().first().map(|m| m.id.clone()));
        let Some(item) = next.and_then(|id| self.item(&id).cloned()) else { return };
        if !self.combined() && item.kind() != self.forge {
            self.set_forge(item.kind());
        }
        self.start_visit(&item.id);
        self.selected_id = Some(item.id.clone());
        self.load_review_stack(&item);
        let kept = self.saved.disk.as_ref().and_then(|d| d.read_detail(&item.id, item.updated_at));
        match kept {
            Some(detail) => self.land_cached(item.id.clone(), detail),
            None => {
                self.load_diffs(&item, None);
                self.load_discussions(&item);
            }
        }
    }

    pub fn from_cache(&self) -> bool {
        self.viewed_forges().iter().any(|f| self.saved.restored.contains(f))
    }

    fn saved_queue(&self) -> Option<SavedQueue> {
        if self.offline || self.saved.disk.is_none() {
            return None;
        }
        let mut accounts = self.accounts.clone();
        for o in self.overlays.iter().rev() {
            let Some(saving) = &o.saving else { continue };
            for account in accounts.values_mut() {
                account.open.iter_mut().chain(&mut account.done).chain(&mut account.mine).filter(|m| m.is(&o.key)).for_each(|m| (saving.undo)(m, &saving.was));
            }
        }
        let accounts = accounts
            .into_iter()
            .filter_map(|(forge, a)| {
                let account = SavedAccount {
                    host: a.setting,
                    me: a.me?,
                    open: a.open,
                    done: a.done,
                    mine: a.mine,
                    mine_error: a.mine_error,
                    refreshed_at: a.last_refreshed?,
                };
                Some((forge, account))
            })
            .collect();
        Some(SavedQueue { version: cache::VERSION, saved_at: Utc::now(), selected: self.selected_id.clone(), accounts })
    }

    pub fn save_now(&self) {
        if let (Some(queue), Some(disk)) = (self.saved_queue(), &self.saved.disk) {
            disk.write_queue_now(&queue);
        }
    }

    fn read_saved_detail(&mut self, item: &MergeRequest) {
        let Some(disk) = self.saved.disk.clone() else { return };
        let (id, at) = (item.id.clone(), item.updated_at);
        let number = |kind: &str| self.requests.get(&format!("{kind} {id}")).copied().unwrap_or_default();
        let requests = (number("diffs"), number("threads"));
        self.bg.spawn(move || {
            let detail = disk.read_detail(&id, at).map(Box::new);
            Msg::Cached { id, requests, detail }
        });
    }

    fn land_cached(&mut self, id: String, detail: Detail) {
        if self.item(&id).is_none_or(|m| m.updated_at != detail.updated_at) {
            return;
        }
        let print = cache::fingerprint(detail.updated_at, &detail.files, detail.refs.as_ref(), &detail.threads);
        let diffs = self.diffs.get(&id).and_then(Loadable::value).is_none();
        let threads = self.discussions.get(&id).and_then(Loadable::value).is_none();
        if diffs {
            match detail.refs {
                Some(r) => self.diff_refs.insert(id.clone(), r),
                None => self.diff_refs.remove(&id),
            };
            self.diffs.insert(id.clone(), Loadable::Loaded(Rc::new(detail.files)));
            self.saved.basis.insert(format!("diffs {id}"), detail.updated_at);
        }
        if threads {
            self.show_threads(&id, detail.threads, false);
            self.saved.basis.insert(format!("threads {id}"), detail.updated_at);
        }
        if diffs && threads {
            self.saved.kept.insert(id, print);
        }
    }

    fn keep_detail(&mut self, id: &str) {
        if self.offline || self.saved.disk.is_none() || self.selected_id.as_deref() != Some(id) {
            return;
        }
        let Some(updated_at) = self.item(id).map(|m| m.updated_at) else { return };
        let current = |kind: &str| self.saved.basis.get(&format!("{kind} {id}")) == Some(&updated_at);
        if !current("diffs") || !current("threads") {
            return;
        }
        let (Some(Loadable::Loaded(files)), Some(Loadable::Loaded(threads))) = (self.diffs.get(id), self.discussions.get(id)) else { return };
        let mut threads = threads.as_ref().clone();
        for ((_, thread), ask) in self.resolving.iter().filter(|((of, _), _)| of == id) {
            mark_resolved(&mut threads, thread, ask.has);
        }
        let refs = self.diff_refs.get(id);
        let print = cache::fingerprint(updated_at, files, refs, &threads);
        if self.saved.kept.get(id) == Some(&print) {
            return;
        }
        if let Some(disk) = &self.saved.disk {
            disk.write_detail(id, updated_at, files, refs, &threads);
        }
        self.saved.kept.insert(id.to_string(), print);
    }
}

const AHEAD: usize = 2;

const AHEAD_FRESH_SECONDS: i64 = 120;

pub fn stale_ahead(at: Date, now: Date) -> bool {
    (now - at).num_seconds() > AHEAD_FRESH_SECONDS
}

impl Store {
    pub fn ahead(&self) -> Vec<MergeRequest> {
        fn settled<T>(l: Option<&Loadable<T>>) -> bool {
            matches!(l, Some(Loadable::Loaded(_) | Loadable::Failed(_)))
        }
        let items = self.visible_items();
        let near: Vec<usize> = match &self.selected_id {
            None => vec![0],
            Some(id) => {
                if !settled(self.diffs.get(id)) || !settled(self.discussions.get(id)) {
                    return Vec::new();
                }
                let Some(at) = items.iter().position(|m| &m.id == id) else { return Vec::new() };
                [Some(at + 1), at.checked_sub(1)].into_iter().flatten().collect()
            }
        };
        let loading = |id: &String| matches!(self.diffs.get(id), Some(Loadable::Loading)) || matches!(self.discussions.get(id), Some(Loadable::Loading));
        let room = AHEAD.saturating_sub(self.fetched_ahead.keys().filter(|id| loading(id) || self.ahead_for_selection.contains(*id)).count());
        near.into_iter()
            .filter_map(|i| items.get(i))
            .filter(|m| !self.diffs.contains_key(&m.id) && !self.discussions.contains_key(&m.id))
            .take(room)
            .cloned()
            .collect()
    }

    fn fetch_ahead(&mut self) {
        if self.offline {
            return;
        }
        let disk = self.saved.disk.clone();
        for item in self.ahead() {
            if self.first_lists_coming(item.kind()) {
                continue;
            }
            self.load_diffs(&item, disk.clone());
            self.load_discussions(&item);
            self.fetched_ahead.insert(item.id.clone(), Utc::now());
            self.ahead_for_selection.insert(item.id.clone());
        }
    }
}

const FILE_TEXTS: usize = 40;

fn text_key(sha: &str, path: &str) -> String {
    format!("{sha}|{path}")
}

impl Store {
    pub fn expandable(&self, item: &MergeRequest, file: &FileDiff) -> bool {
        !file.deleted_file && !file.new_file && !file.too_large && !file.missing && !file.lines.is_empty() && self.diff_refs.contains_key(&item.id)
    }

    pub fn file_text(&self, item: &MergeRequest, file: &FileDiff) -> Option<&Loadable<Rc<Vec<String>>>> {
        let refs = self.diff_refs.get(&item.id)?;
        self.file_texts.get(&text_key(&refs.head_sha, &file.new_path))
    }

    fn forget_file_texts(&mut self, selected: Option<&str>) {
        let kept: Vec<&str> = selected.into_iter().chain(self.windowed.iter().map(String::as_str)).collect();
        let heads: Vec<String> = kept.iter().filter_map(|id| self.diff_refs.get(*id)).map(|r| format!("{}|", r.head_sha)).collect();
        self.file_texts.retain(|k, _| heads.iter().any(|h| k.starts_with(h.as_str())));
    }

    pub fn load_file_text(&mut self, item: &MergeRequest, file: &FileDiff) {
        let Some(sha) = self.diff_refs.get(&item.id).map(|r| r.head_sha.clone()) else { return };
        let key = text_key(&sha, &file.new_path);
        if self.offline || matches!(self.file_texts.get(&key), Some(Loadable::Loading | Loadable::Loaded(_))) {
            return;
        }
        if self.file_texts.len() >= FILE_TEXTS {
            self.file_texts.retain(|k, v| matches!(v, Loadable::Loading) || k.starts_with(&format!("{sha}|")));
        }
        self.file_texts.insert(key.clone(), Loadable::Loading);
        let request = self.start_request(format!("file {key}"));
        let (item, path) = (item.clone(), file.new_path.clone());
        self.bg.spawn(move || Msg::FileText { key, request, result: item.kind().file_at(&item, &path, &sha) });
    }

    fn landed_file_text(&mut self, key: String, request: u64, result: Result<String, String>) {
        if self.requests.get(&format!("file {key}")) != Some(&request) || !self.file_texts.contains_key(&key) {
            return;
        }
        let value = match result {
            Ok(text) => Loadable::Loaded(Rc::new(diff::text_lines(&text))),
            Err(e) => Loadable::Failed(e),
        };
        self.file_texts.insert(key, value);
    }

    pub fn context_line(&self, item: &MergeRequest, file: &FileDiff, new: i64) -> Option<DiffLine> {
        let whole = self.file_text(item, file).and_then(Loadable::value);
        let gaps = if self.expandable(item, file) { diff::gaps(&file.lines, whole.map(|t| t.len())) } else { Vec::new() };
        let gap = gaps.into_iter().find(|g| g.len.is_some_and(|n| (g.new_start..g.new_start + n).contains(&new)))?;
        let text = whole.and_then(|t| t.get(usize::try_from(new - 1).ok()?).cloned());
        Some(DiffLine { kind: diff::LineKind::Context, text: text.unwrap_or_default(), old_number: Some(gap.old_number(new)), new_number: Some(new) })
    }

    pub fn insert_file_text(&mut self, sha: &str, path: &str, text: &str) {
        self.file_texts.insert(text_key(sha, path), Loadable::Loaded(Rc::new(diff::text_lines(text))));
    }
}

#[derive(Default)]
pub struct Effects {
    pub badge: Option<usize>,
    pub notify: Vec<Notice>,
    pub wake_at: Option<f64>,
}

impl Effects {
    fn merge(&mut self, other: Effects) {
        self.badge = other.badge.or(self.badge);
        self.notify.extend(other.notify);
        self.wake_at = other.wake_at.or(self.wake_at);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub text: String,
    pub undo: Option<Reversal>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reversal {
    Hold { id: String, was: Option<Snooze>, set: Option<(Hold, Date)>, news: Vec<String>, moved_to: Option<Option<String>> },
}

pub fn matches(item: &MergeRequest, query: &str) -> bool {
    let mut hay = vec![
        item.title.to_lowercase(),
        item.full_reference().to_lowercase(),
        item.author.name.to_lowercase(),
        item.author.username.to_lowercase(),
        item.source_branch.to_lowercase(),
        item.requested_by.as_ref().map(|p| p.name.to_lowercase()).unwrap_or_default(),
    ];
    hay.extend(item.labels.iter().map(|l| l.title.to_lowercase()));
    query.split(' ').filter(|w| !w.is_empty()).all(|w| hay.iter().any(|h| h.contains(w)))
}

pub const CAME_BACK: &str = "Changes came in";

pub fn bucket(date: Date) -> &'static str {
    let local = date.with_timezone(&Local).date_naive();
    let today = Local::now().date_naive();
    if local == today {
        return "Today";
    }
    if today.pred_opt() == Some(local) {
        return "Yesterday";
    }
    let days = (today - local).num_days();
    if days < 7 {
        "This week"
    } else if days < 30 {
        "This month"
    } else {
        "Older"
    }
}

#[cfg(test)]
#[test]
fn marking_a_request_seen_keeps_other_marks_when_both_lists_are_empty() {
    let _serial = crate::test_support::serial();
    let (mut lists, _, _) = crate::fixtures::load();
    let item = lists.remove(&Forge::Github).unwrap().open.remove(0);
    let missing = crate::fixtures::request_id(Forge::Gitlab, "fieldnotes/ledger", "999");
    prefs::set_ephemeral(Some(prefs::Prefs { last_seen: BTreeMap::from([(missing.clone(), 5.0)]), ..Default::default() }));
    let mut store = Store::default();
    store.bg.inert = true;
    for forge in Forge::ALL {
        store.accounts.insert(forge, Account { last_refreshed: Some(Utc::now()), ..Default::default() });
    }
    store.mark_seen(&item);
    assert_eq!(store.last_seen.get(&missing), Some(&5.0));
    assert_eq!(prefs::get().last_seen.get(&missing), Some(&5.0));
}

#[cfg(test)]
pub(crate) mod diff_refresh {
    use std::collections::BTreeSet;
    use std::rc::Rc;

    use crate::data::diff::{DiffLine, LineKind};
    use crate::data::models::{DiffRefs, FileDiff};
    use crate::data::prefs;

    use super::{Loadable, Msg, Store};

    fn file(path: &str, diff: &str) -> FileDiff {
        FileDiff {
            old_path: path.into(),
            new_path: path.into(),
            diff: diff.into(),
            new_file: false,
            renamed_file: false,
            deleted_file: false,
            too_large: false,
            missing: false,
            collapsed: false,
            generated_file: false,
            lines: vec![],
            added: 0,
            removed: 0,
            digest: 0,
        }
        .prepared()
    }

    fn refs(head: &str) -> DiffRefs {
        DiffRefs { base_sha: "base".into(), start_sha: "start".into(), head_sha: head.into() }
    }

    fn store(files: &[FileDiff], refs: Option<DiffRefs>) -> Store {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut store = Store::default();
        store.bg.inert = true;
        store.diffs.insert("mr".into(), Loadable::Loaded(Rc::new(files.to_vec())));
        if let Some(refs) = refs {
            store.diff_refs.insert("mr".into(), refs);
        }
        store
    }

    fn land(store: &mut Store, files: Vec<FileDiff>, refs: Option<DiffRefs>) {
        store.land_diffs("mr", Ok((files, refs)));
        store.poll(0.0);
    }

    fn rnd(seed: &mut u64, n: usize) -> usize {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((*seed >> 33) as usize) % n
    }

    fn other_kind(kind: LineKind) -> LineKind {
        match kind {
            LineKind::Context => LineKind::Added,
            LineKind::Added => LineKind::Removed,
            LineKind::Removed => LineKind::Hunk,
            LineKind::Hunk => LineKind::Note,
            LineKind::Note => LineKind::Context,
        }
    }

    fn changed(file: &FileDiff, label: &'static str, change: impl FnOnce(&mut FileDiff)) -> (&'static str, FileDiff) {
        let mut copy = file.clone();
        change(&mut copy);
        (label, copy)
    }

    /// One copy of `file` per field, with only that field changed.
    pub(crate) fn changes(file: &FileDiff) -> Vec<(&'static str, FileDiff)> {
        // Every field is named here without `..`, so a new field stops this compiling until its case is added.
        let FileDiff {
            old_path: _,
            new_path: _,
            diff: _,
            new_file: _,
            renamed_file: _,
            deleted_file: _,
            too_large: _,
            missing: _,
            collapsed: _,
            generated_file: _,
            lines: _,
            added: _,
            removed: _,
            digest: _,
        } = file;
        let mut out = vec![
            changed(file, "old_path", |f| f.old_path = format!("{}_old", f.old_path)),
            changed(file, "new_path", |f| f.new_path = format!("{}_new", f.new_path)),
            changed(file, "diff", |f| {
                let mut chars: Vec<char> = f.diff.chars().collect();
                if let Some(first) = chars.first_mut() {
                    *first = if *first == '!' { '?' } else { '!' };
                } else {
                    chars.push('!');
                }
                f.diff = chars.into_iter().collect();
            }),
            changed(file, "new_file", |f| f.new_file = !f.new_file),
            changed(file, "renamed_file", |f| f.renamed_file = !f.renamed_file),
            changed(file, "deleted_file", |f| f.deleted_file = !f.deleted_file),
            changed(file, "too_large", |f| f.too_large = !f.too_large),
            changed(file, "missing", |f| f.missing = !f.missing),
            changed(file, "collapsed", |f| f.collapsed = !f.collapsed),
            changed(file, "generated_file", |f| f.generated_file = !f.generated_file),
            changed(file, "added", |f| f.added += 1),
            changed(file, "removed", |f| f.removed += 1),
            changed(file, "digest", |f| f.digest += 1),
        ];
        if !file.lines.is_empty() {
            let mut seed = 0x9e37_79b9_7f4a_7c15u64
                ^ file.old_path.bytes().fold(0u64, |h, b| h.wrapping_mul(131).wrapping_add(b as u64))
                ^ (file.new_path.len() as u64).rotate_left(32)
                ^ (file.digest as u64).rotate_left(17);
            let at = rnd(&mut seed, file.lines.len());
            let DiffLine { kind: _, text: _, old_number: _, new_number: _ } = &file.lines[at];
            let edit = |label: &'static str, change: &dyn Fn(&mut DiffLine)| {
                let mut copy = file.clone();
                change(&mut copy.lines[at]);
                (label, copy)
            };
            out.push(edit("lines.kind", &|l| l.kind = other_kind(l.kind)));
            out.push(edit("lines.text", &|l| l.text.push('!')));
            out.push(edit("lines.old_number", &|l| l.old_number = Some(l.old_number.map_or(0, |n| n + 1))));
            out.push(edit("lines.new_number", &|l| l.new_number = Some(l.new_number.map_or(0, |n| n + 1))));
            let mut fewer = file.clone();
            fewer.lines.pop();
            out.push(("lines one fewer", fewer));
            let mut more = file.clone();
            more.lines.push(file.lines[at].clone());
            out.push(("lines one more", more));
        }
        out
    }

    #[test]
    fn a_missing_file_cannot_be_expanded() {
        let _serial = crate::test_support::serial();
        let (accounts, _, _) = crate::fixtures::load();
        let item = accounts[&crate::data::forge::Forge::Gitlab].open[0].clone();
        let mut store = store(&[], Some(refs("head")));
        store.diff_refs.insert(item.id.clone(), refs("head"));
        let mut f = file("a.rs", "@@ -1 +1 @@\n-a\n+b\n");
        assert!(store.expandable(&item, &f));
        f.missing = true;
        assert!(!store.expandable(&item, &f));
    }

    #[test]
    fn a_refresh_keeps_the_same_rc_when_full_files_and_refs_match() {
        let _serial = crate::test_support::serial();
        let files = vec![file("src/a.rs", "@@ -1,2 +1,2 @@\n a\n-b\n+c\n")];
        let mut store = store(&files, Some(refs("head")));
        let before = store.diffs["mr"].value().unwrap().clone();
        land(&mut store, files.clone(), Some(refs("head")));
        assert!(Rc::ptr_eq(&before, store.diffs["mr"].value().unwrap()), "the store keeps the same list");
    }

    #[test]
    fn a_stale_request_is_ignored() {
        let _serial = crate::test_support::serial();
        let files = vec![file("src/a.rs", "@@ -1,2 +1,2 @@\n a\n-b\n+c\n")];
        let newer = vec![file("src/b.rs", "@@ -1,2 +1,2 @@\n x\n-y\n+z\n")];
        let mut store = store(&files, Some(refs("head")));
        let stale = store.start_request("diffs mr".into());
        let latest = store.start_request("diffs mr".into());
        store.bg.send(Msg::Diffs { id: "mr".into(), request: latest, result: Ok((newer.clone(), Some(refs("head")))) });
        store.poll(0.0);
        assert_eq!(store.diffs["mr"].value().unwrap().as_slice(), newer.as_slice());
        store.bg.send(Msg::Diffs { id: "mr".into(), request: stale, result: Ok((files.clone(), Some(refs("head")))) });
        store.poll(0.0);
        assert_eq!(store.diffs["mr"].value().unwrap().as_slice(), newer.as_slice(), "the stale request changed nothing");
    }

    #[test]
    fn a_failed_refresh_keeps_the_loaded_files() {
        let _serial = crate::test_support::serial();
        let files = vec![file("src/a.rs", "@@ -1,2 +1,2 @@\n a\n-b\n+c\n")];
        let mut store = store(&files, Some(refs("head")));
        let before = store.diffs["mr"].value().unwrap().clone();
        store.land_diffs("mr", Err("boom".into()));
        store.poll(0.0);
        assert!(Rc::ptr_eq(&before, store.diffs["mr"].value().unwrap()), "the old files stay");
    }

    #[test]
    fn any_one_change_is_shown() {
        let _serial = crate::test_support::serial();
        let names = ["a.rs", "b.rs", "a.rs", "", "dir/x.rs", "z"];
        let diffs = ["@@ -1,2 +1,2 @@\n-a\n+b\n c\n", "@@ -1 +1 @@\n-x\n+y\n", "@@ -3,3 +3,3 @@\n a\n-b\n+c\n d\n"];
        let make = |seed: &mut u64| {
            let old = names[rnd(seed, names.len())];
            let new = names[rnd(seed, names.len())];
            FileDiff {
                old_path: old.into(),
                new_path: new.into(),
                diff: diffs[rnd(seed, diffs.len())].into(),
                new_file: false,
                renamed_file: false,
                deleted_file: false,
                too_large: false,
                missing: false,
                collapsed: false,
                generated_file: false,
                lines: vec![],
                added: 0,
                removed: 0,
                digest: 0,
            }
            .prepared()
        };
        fn key(f: &FileDiff) -> (&str, &str, bool, bool, bool) {
            (&f.old_path, &f.new_path, f.new_file, f.deleted_file, f.renamed_file)
        }
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut store = store(&[], None);
        let mut seen: BTreeSet<&'static str> = BTreeSet::new();
        let base_refs = DiffRefs { base_sha: "base".into(), start_sha: "start".into(), head_sha: "head".into() };
        for round in 0..300 {
            let count = 1 + rnd(&mut seed, 12);
            let base: Vec<FileDiff> = (0..count).map(|_| make(&mut seed)).collect();
            let refs = Some(base_refs.clone());
            land(&mut store, base.clone(), refs.clone());
            let held = store.diffs["mr"].value().unwrap().clone();
            assert_eq!(held.as_slice(), base.as_slice(), "round {round}: the base landed");
            assert_eq!(store.diff_refs.get("mr").cloned(), refs);
            land(&mut store, base.clone(), refs.clone());
            assert!(Rc::ptr_eq(&held, store.diffs["mr"].value().unwrap()), "round {round}: the same base keeps the Rc");

            let mut kind = rnd(&mut seed, 7);
            if kind == 4 && !(0..base.len()).any(|i| (0..base.len()).any(|j| i != j && base[i] != base[j])) {
                kind = 5;
            }
            let (landed, landed_refs, label): (Vec<FileDiff>, Option<DiffRefs>, &'static str) = match kind {
                0 => {
                    let at = rnd(&mut seed, base.len());
                    let cases = changes(&base[at]);
                    let unseen: Vec<usize> = cases.iter().enumerate().filter(|(_, (label, _))| !seen.contains(label)).map(|(i, _)| i).collect();
                    let pick = if unseen.is_empty() { rnd(&mut seed, cases.len()) } else { unseen[rnd(&mut seed, unseen.len())] };
                    let (label, file) = cases[pick].clone();
                    let mut landed = base.clone();
                    landed[at] = file;
                    (landed, refs.clone(), label)
                }
                1 => {
                    let at = rnd(&mut seed, base.len());
                    let mut landed = base.clone();
                    landed.remove(at);
                    (landed, refs.clone(), "removed")
                }
                2 => {
                    let at = rnd(&mut seed, base.len() + 1);
                    let mut landed = base.clone();
                    landed.insert(at, make(&mut seed));
                    (landed, refs.clone(), "added")
                }
                3 => {
                    let at = rnd(&mut seed, base.len());
                    let copy = base[at].clone();
                    let mut landed = base.clone();
                    landed.insert(rnd(&mut seed, landed.len() + 1), copy);
                    (landed, refs.clone(), "duplicated")
                }
                4 => {
                    let i = rnd(&mut seed, base.len());
                    let others: Vec<usize> = (0..base.len()).filter(|&j| j != i && base[j] != base[i]).collect();
                    let j = others[rnd(&mut seed, others.len())];
                    let mut landed = base.clone();
                    landed.swap(i, j);
                    (landed, refs.clone(), "swapped")
                }
                5 => {
                    let mut r = base_refs.clone();
                    let label = match rnd(&mut seed, 3) {
                        0 => {
                            r.base_sha.push('!');
                            "base_sha"
                        }
                        1 => {
                            r.start_sha.push('!');
                            "start_sha"
                        }
                        _ => {
                            r.head_sha.push('!');
                            "head_sha"
                        }
                    };
                    (base.clone(), Some(r), label)
                }
                _ => (base.clone(), None, "no refs"),
            };
            seen.insert(label);
            land(&mut store, landed.clone(), landed_refs.clone());
            let now = store.diffs["mr"].value().unwrap().clone();
            let unique = label == "missing" && {
                let miss = landed.iter().find(|f| f.missing).expect("one missing file");
                base.iter().filter(|f| key(f) == key(miss)).count() == 1 && landed.iter().filter(|f| key(f) == key(miss)).count() == 1
            };
            if unique && landed_refs == refs {
                assert!(Rc::ptr_eq(&held, &now), "round {round} ({label}): the held Rc stays");
                assert_eq!(now.as_slice(), base.as_slice(), "round {round} ({label}): the base stays");
            } else {
                assert!(!Rc::ptr_eq(&held, &now), "round {round} ({label}): a change replaces the copy");
                assert_eq!(now.as_slice(), landed.as_slice(), "round {round} ({label}): what landed is held");
            }
            assert_eq!(store.diff_refs.get("mr").cloned(), landed_refs, "round {round} ({label}): the refs landed");
        }
        for (label, _) in changes(&file("sample.rs", "@@ -1,2 +1,2 @@\n-a\n+b\n c\n")) {
            assert!(seen.contains(label), "no {label} change came up");
        }
        for label in ["removed", "added", "duplicated", "swapped", "base_sha", "start_sha", "head_sha", "no refs"] {
            assert!(seen.contains(label), "no {label} change came up");
        }
    }
}

pub fn relative(date: Date) -> String {
    let secs = (Utc::now() - date).num_seconds();
    if secs < 0 {
        return "now".into();
    }
    let unit = |n: i64, name: &str| format!("{n} {name}{} ago", if n == 1 { "" } else { "s" });
    match secs {
        0..60 => "now".into(),
        60..3600 => unit(secs / 60, "minute"),
        3600..86_400 => unit(secs / 3600, "hour"),
        86_400..172_800 => "yesterday".into(),
        172_800..604_800 => unit(secs / 86_400, "day"),
        604_800..2_592_000 => {
            let w = secs / 604_800;
            if w == 1 { "last week".into() } else { unit(w, "week") }
        }
        2_592_000..31_536_000 => {
            let m = secs / 2_592_000;
            if m == 1 { "last month".into() } else { unit(m, "month") }
        }
        _ => {
            let y = secs / 31_536_000;
            if y == 1 { "last year".into() } else { unit(y, "year") }
        }
    }
}
