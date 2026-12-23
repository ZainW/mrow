//! Everything the window shows: the review queues from each forge, which one the sidebar is on,
//! what's selected, tabs, read state, and details as they load. Plain data with methods; the
//! background work it starts comes back as `Msg`s through `land`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{Local, Utc};

use super::analysis;
use super::bg::Bg;
use super::cache::{self, Detail, Disk, SavedAccount, SavedQueue};
use super::diff::{self, DiffLine, Gap, Reveal, Shown};
use super::forge::{CommitCache, Forge, QueueResult};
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

/// The lists in the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum QueueMode {
    #[default]
    ToReview,
    Reviewed,
    /// The ones I opened, by whose move it is.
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

/// Where a row sits on a stack's rail: the line runs up from all but the first, down from all
/// but the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rail {
    pub first: bool,
    pub last: bool,
}

/// A line of the Mine list.
#[derive(Clone, Debug, PartialEq)]
pub enum MineLine {
    Header(&'static str),
    /// `place` is "2 of 3" in its stack, shown when the list is flat (filtered).
    Item {
        item: MergeRequest,
        status: Status,
        rail: Option<Rail>,
        place: Option<(usize, usize)>,
    },
    /// A stack's title, above its rows. `open` shows every part; `merging` says a walk is on.
    StackHead {
        key: String,
        name: String,
        count: usize,
        open: bool,
        merging: bool,
    },
    /// The parts of a stack that aren't on me, folded into a count: "3 more · 1 held, 2 waiting".
    Folded {
        key: String,
        text: String,
        rail: Rail,
    },
    /// A stack with nothing on me, folded to one row.
    Whole {
        key: String,
        name: String,
        text: String,
    },
}

/// A stack being merged from the bottom up: each part merges once it's ready, after moving
/// onto the branch the stack lands on. It lives only while Mrow runs.
#[derive(Clone, Debug)]
pub struct Walk {
    /// The parts still to merge, bottom first.
    pub ids: Vec<String>,
    /// The commit each part was at when the merge was asked for. One that has moved since, or
    /// that isn't here, may have commits nobody agreed to merge, and ends the walk.
    heads: HashMap<String, String>,
    /// The branch the whole stack lands on.
    pub target: String,
    pub forge: Forge,
    /// The parts this walk merged itself. A part that leaves the list any other way (closed,
    /// say) ends the walk: what was stacked on it still carries its commits.
    merged: Vec<String>,
    /// When it last did something; a walk that only waits gives up after `WALK_PATIENCE_MINUTES`.
    moved_at: Date,
}

/// A thread being resolved, or reopened: one change on its way, and what was pressed since.
struct Resolving {
    item: MergeRequest,
    thread: Discussion,
    /// What the forge last said it is, which a refusal puts back.
    has: bool,
    want: bool,
}

/// Marks a thread's notes resolved or not. False when it isn't among `threads`.
fn mark_resolved(threads: &mut [Discussion], thread: &str, resolved: bool) -> bool {
    let Some(found) = threads.iter_mut().find(|t| t.id == thread) else { return false };
    for note in found.notes.iter_mut().filter(|n| n.resolvable == Some(true)) {
        note.resolved = Some(resolved);
    }
    true
}

/// The fewest of my own requests a forge's query can return when it has run out of pages
/// (GitHub's two pages of 30). At or past this, the list may be cut short.
const MINE_PAGE_FLOOR: usize = 60;

/// Puts back, from the request as it was, only what an edit changed: another action may have
/// changed the rest since.
type Undo = Box<dyn Fn(&mut MergeRequest, &MergeRequest)>;

/// What an action changes here once the forge says it went through, before the lists or
/// threads say so. Nothing of it shows when the action fails.
#[derive(Default)]
struct Outcome {
    reviewed_revision: Option<(String, super::since::ReviewedRevision)>,
    /// The request it changes, and how.
    item: Option<(RequestKey, Rc<dyn Fn(&mut MergeRequest)>)>,
    /// How the request's loaded threads change; the reload that follows has the last word.
    threads: Option<(String, Box<dyn Fn(&mut Vec<Discussion>)>)>,
    /// A failed write may have created the review before it failed to add the reply.
    reload_on_failure: bool,
    review_submitted: bool,
    /// Set by a review that failed partway to what it had already made public, which then shows
    /// as it would have had the whole review gone through.
    sent: Option<Arc<OnceLock<Sent>>>,
    /// Set while a draft is being marked ready.
    readies: Option<Readying>,
}

/// A draft on its way to ready, and the ask that follows.
struct Readying {
    key: RequestKey,
    ask: Option<Person>,
    /// What the host said about its reviewers once it was ready, for the ask to go by.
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

/// An action's change to a request, laid over every queue that lands until one fetched after it
/// finished (numbered `from` or later) does: a fetch already on its way by then would otherwise
/// put the request back as it was. That later one is the forge's word, kept or not.
struct Overlay {
    key: RequestKey,
    from: u64,
    change: Rc<dyn Fn(&mut MergeRequest)>,
    /// Set for an edit still being saved. It shows before the forge answers, so no queue that
    /// lands meanwhile was fetched after it.
    saving: Option<Saving>,
}

/// An edit on its way: its ticket, the request without it, as the forge last listed it, and what
/// puts that back. Until the forge takes the edit, only the window has it: a refusal and what's
/// kept on disk both go by this.
struct Saving {
    ticket: u64,
    was: MergeRequest,
    undo: Undo,
}

/// How long a walk waits on a part (a pipeline, usually) before it gives up.
const WALK_PATIENCE_MINUTES: i64 = 45;

/// One forge's side of the queue: who I am there and what's waiting.
#[derive(Clone, Debug, Default)]
pub struct Account {
    /// The host Settings named when these lists were fetched, blank for the CLI's default.
    pub setting: String,
    pub me: Option<Person>,
    pub open: Vec<MergeRequest>,
    pub done: Vec<MergeRequest>,
    /// The open ones I wrote.
    pub mine: Vec<MergeRequest>,
    /// Why `mine` couldn't be fetched, while the reviews could.
    pub mine_error: Option<String>,
    pub error: Option<String>,
    pub last_refreshed: Option<Date>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Viewed {
    No,
    Yes,
    /// Marked viewed, but the file has changed since.
    Changed,
}

/// What comes back from the background.
pub enum Msg {
    Comparison(analysis::Range, Result<analysis::Comparison, String>),
    ReviewStack(RequestKey, Date, Vec<super::stack::Part>),
    /// Every account's queue, from the fetch numbered so (see `Store::refresh_gen`).
    Queue(u64, Vec<(Forge, Result<QueueResult, String>)>),
    Diffs {
        id: String,
        request: u64,
        result: Result<(Vec<FileDiff>, Option<DiffRefs>), String>,
    },
    Threads {
        id: String,
        request: u64,
        result: Result<(Vec<Discussion>, bool), String>,
    },
    /// A thread was resolved or reopened, already shown so (see `Resolving`).
    Resolved {
        id: String,
        thread: String,
        resolved: bool,
        result: Result<(), String>,
    },
    /// An approve, comment or reply finished. `reload` names a merge request whose threads to reload.
    Done {
        result: Result<(), String>,
        message: String,
        refresh: bool,
        reload: Option<MergeRequest>,
        ticket: Option<u64>,
    },
    /// The request's commits with their files, read when the Changes tab first lists them.
    Commits {
        id: String,
        request: u64,
        result: Result<(Vec<Commit>, Option<Cut>), String>,
    },
    /// The jobs of a merge request's pipeline (or its checks).
    Jobs {
        id: String,
        request: u64,
        result: Result<Vec<Job>, String>,
    },
    /// A job was retried (or run), already shown as pending; `was` is how it stood before.
    Retried {
        id: String,
        job: i64,
        name: String,
        was: PipelineStatus,
        result: Result<(), String>,
    },
    JobLog {
        key: String,
        request: u64,
        result: Result<JobLog, String>,
    },
    /// A comment of mine was edited or deleted, already shown so; `was` is its thread before,
    /// `at` its place in the list, to put back if the forge said no.
    NoteChanged {
        id: String,
        was: Discussion,
        at: usize,
        deleted: bool,
        ticket: u64,
        result: Result<(), String>,
    },
    /// People who can review in a project, for the reviewer picker. `key` is `people_key`'s.
    People {
        key: (String, String),
        result: Result<Vec<Person>, String>,
    },
    /// The forge's answer to a change to one of my requests, already shown (see `Saving`).
    Edited {
        result: Result<(), String>,
        message: String,
        ticket: u64,
    },
    /// A file's text at a commit, by `text_key`, for the lines its diff leaves out.
    FileText {
        key: String,
        request: u64,
        result: Result<String, String>,
    },
    /// A request's details as kept on disk, when they still match it. `requests` numbers the loads
    /// of its changes and threads they were read to stand in for.
    Cached {
        id: String,
        requests: (u64, u64),
        detail: Option<Box<Detail>>,
    },
}

pub struct Store {
    /// Every enabled forge's queue, refreshed together so the Dock badge, notifications and the
    /// account switcher's counts cover all of them.
    pub accounts: BTreeMap<Forge, Account>,
    /// The account the sidebar shows.
    pub forge: Forge,
    /// Every enabled account's requests in one list, instead of the account on show's.
    pub all_accounts: bool,
    pub is_loading: bool,
    pub mode: QueueMode,
    pub filter: String,
    /// Only merge requests by this author (a username), when set.
    pub author_filter: Option<String>,
    /// Mine: only requests standing like this (quiet and held ones count as waiting).
    pub mine_filter: Option<Standing>,
    /// Mine: the stacks showing every part, by `Stack::key`. The rest fold what isn't on me.
    pub open_stacks: HashSet<String>,
    /// Branch evidence from opening a review, by request and the version it was read for.
    pub(crate) review_stacks: HashMap<RequestKey, (Date, Vec<super::stack::Part>)>,
    /// Stacks being merged part by part.
    pub walks: Vec<Walk>,
    /// Threads whose resolving (or reopening) the forge hasn't answered, by request and thread.
    resolving: HashMap<(String, String), Resolving>,
    /// What the forge took of them since their request's threads were last asked for: a load on
    /// its way may have read them before that.
    settled: HashMap<(String, String), bool>,
    pub selected_id: Option<String>,
    /// Requests showing in windows of their own (the experimental review windows). A refresh
    /// keeps and loads their changes and threads again as it does the selected one's.
    pub windowed: Vec<String>,
    /// Merge requests kept open in tabs, in order. The selected one may be outside it, as a
    /// preview (a single click), the way VS Code previews a file.
    pub tabs: Vec<String>,
    pub last_seen: BTreeMap<String, f64>,
    /// What changed, newest first: the bell's list.
    pub inbox: Vec<Event>,
    /// Requests snoozed or muted out of To review and Mine, by ID.
    pub holds: BTreeMap<String, Snooze>,
    /// The snoozed fold at the end of the list shows what's in it.
    pub snoozed_open: bool,
    /// Requests I asked changes on and moved back to To review by hand, by ID.
    pub moved_back: BTreeMap<String, MovedBack>,
    /// The fold of requests waiting on their authors, above the snoozed fold.
    pub waiting_open: bool,
    /// The waiting count changed outside a refresh: the next `poll` puts it on the Dock.
    badge_stale: bool,
    /// My requests merged from here: their leaving the list is my doing, not news.
    merged_here: HashSet<String>,
    /// When each merge request was last seen before this visit to it, for the replies that came
    /// since. This session only; none for one never seen before.
    pub seen_before: HashMap<String, f64>,
    pub viewed_files: BTreeMap<String, BTreeMap<String, i64>>,
    /// Commits I've viewed or skipped: request, then commit sha.
    pub commit_marks: BTreeMap<String, BTreeMap<String, CommitMark>>,
    /// Each request's commits, loaded the first time the Changes tab lists them.
    pub commits: HashMap<String, Loadable<Rc<CommitSet>>>,
    /// Commits' files by sha, shared with the reads, so a push reads only the new commits.
    commit_cache: Arc<Mutex<CommitCache>>,
    /// The request whose commits are being read, and what stops that read.
    commit_crawl: Option<(String, Arc<AtomicBool>)>,
    /// Shared, so drawing a page takes a reference rather than copying every line.
    pub diffs: HashMap<String, Loadable<Rc<Vec<FileDiff>>>>,
    pub discussions: HashMap<String, Loadable<Rc<Vec<Discussion>>>>,
    /// A pending review can exist before its first comment is added.
    pending_reviews: HashSet<String>,
    /// Why the approval in a request's review wasn't sent, when the way on is in its panel: it
    /// stays there after the message has gone, while the comments it's about are pending.
    review_notes: HashMap<String, String>,
    /// Requests whose review posted its comments or summary and then failed at the verdict.
    verdicts_owed: HashSet<String>,
    /// Tickets of reviews that stopped partway with their summary already posted: it comes out
    /// of its box, or the next try would post it again.
    pub summaries_sent: HashSet<u64>,
    /// The commits the loaded diffs were taken between; a comment on a line needs them.
    pub diff_refs: HashMap<String, DiffRefs>,
    pub comparison: Option<(analysis::Range, Loadable<Rc<analysis::Comparison>>)>,
    pub scope: Option<analysis::Range>,
    pub scoped_marks: HashSet<String>,
    pub viewed_revision: u64,
    pub scoped_files: Option<Loadable<Rc<Vec<FileDiff>>>>,
    pub expanded_notes: HashSet<String>,
    /// The action running on the selected merge request, e.g. "Approving…".
    pub busy: Option<String>,
    /// The last short message said, e.g. "Approved", for the self-tests. The window shows them
    /// from `take_said`.
    #[cfg(test)]
    pub toast: Option<String>,
    /// Each thread `set_resolved` was asked to resolve or reopen, for the self-tests: offline,
    /// as they run, it changes nothing they could see.
    #[cfg(test)]
    pub asked_resolved: Vec<(String, bool)>,
    /// Snapshots and benchmarks: never ask a forge.
    pub offline: bool,
    refreshing: bool,
    refresh_again: bool,
    /// Which forges asked Mrow to slow down, and until when (see `refresh_auto`).
    slowdowns: super::limits::Slowdowns,
    /// Counts the queue fetches started, so one landing says whether it began after an action finished.
    refresh_gen: u64,
    /// Finished actions' changes, kept over queues fetched before them.
    overlays: Vec<Overlay>,
    /// What each running action changes once it goes through, by ticket.
    outcomes: HashMap<u64, Outcome>,
    /// The forge's answer to the next action, for the self-tests: it lands without asking.
    #[cfg(test)]
    pub answer: Option<Result<(), String>>,
    /// What the next Mark Ready hears from the host about its reviewers, in self-tests.
    #[cfg(test)]
    pub host_says: Option<Result<ReviewRequests, String>>,
    requests: HashMap<String, u64>,
    /// Finished actions whose result a view is waiting for (a comment box clears on success).
    pub finished: HashMap<u64, bool>,
    /// What a save of a description found the forge had instead, by its ticket, where it did.
    pub overtaken: HashMap<u64, Arc<OnceLock<String>>>,
    next_ticket: u64,
    pub bg: Bg<Msg>,
    /// Short messages the window hasn't taken yet (see `show`).
    said: Vec<Said>,
    /// The pipeline's jobs (or the checks) of the requests looked at, loaded when their overview shows.
    pub jobs: HashMap<String, Loadable<Rc<Vec<Job>>>>,
    /// Jobs' logs, by `log_key`.
    pub job_logs: HashMap<String, Loadable<Rc<JobLog>>>,
    /// The logs open under their jobs, by `log_key`.
    pub open_logs: HashSet<String>,
    /// The request whose running jobs are watched, and when they're next asked for.
    jobs_poll: Option<(String, f64)>,
    /// Job and log loads on their way, by request key and ticket: a poll waits for the last one
    /// to land rather than starting another that would make it stale.
    polling: HashMap<String, u64>,
    /// People who can review, by project and search, for the reviewer picker.
    pub people: HashMap<(String, String), Loadable<Rc<Vec<Person>>>>,
    /// Files' texts at a commit, by `text_key`, as lines: what a diff's gaps show.
    pub file_texts: HashMap<String, Loadable<Rc<Vec<String>>>>,
    /// How much of each gap shows, by "merge request id|file id|digest", then the gap's first line.
    pub shown: HashMap<String, BTreeMap<i64, Shown>>,
    /// Counts changes to `file_texts` and `shown`, so a view knows when to list its rows again.
    pub context_version: u64,
    /// The requests whose changes and threads were loaded before they were opened, and when:
    /// their threads load again on the visit if they've aged since.
    pub fetched_ahead: HashMap<String, Date>,
    /// What's kept on disk for the next launch (see `cache`), in the window's store only.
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
            commit_crawl: None,
            diffs: HashMap::new(),
            discussions: HashMap::new(),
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
            refreshing: false,
            refresh_again: false,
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
            shown: HashMap::new(),
            context_version: 0,
            fetched_ahead: HashMap::new(),
            saved: cache::Saved::default(),
        }
    }
}

impl Store {
    // MARK: Accounts

    /// The account on show's lists. What a list shows, with every account in it while All
    /// accounts is on, is `open_view`, `done_view` and `mine_view`.
    pub fn open(&self) -> &[MergeRequest] {
        self.accounts.get(&self.forge).map_or(&[], |a| &a.open)
    }

    pub fn done(&self) -> &[MergeRequest] {
        self.accounts.get(&self.forge).map_or(&[], |a| &a.done)
    }

    /// What a request is called: its forge's word, or the plain one while both are in the list.
    pub fn noun(&self) -> &'static str {
        if self.combined() { "request" } else { self.forge.noun() }
    }

    /// Whether the lists hold every enabled account's requests in one: All accounts is chosen,
    /// and there's more than one account to put in them.
    pub fn combined(&self) -> bool {
        self.all_accounts && self.forges().len() > 1
    }

    /// The accounts the lists draw from: all of them while combined, otherwise the one on show.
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

    /// Who I am on the account on show.
    pub fn me(&self) -> Option<&Person> {
        self.me_of(self.forge)
    }

    /// Who I am on one account: what a request's own account says I am, whichever is on show.
    pub fn me_of(&self, forge: Forge) -> Option<&Person> {
        self.accounts.get(&forge).and_then(|a| a.me.as_ref())
    }

    /// When the lists on show were last fetched; combined, the oldest of the accounts that have
    /// been, since the footer must not say fresher than the stalest rows.
    pub fn last_refreshed(&self) -> Option<Date> {
        self.viewed_forges().iter().filter_map(|f| self.accounts.get(f).and_then(|a| a.last_refreshed)).min()
    }

    /// Why the lists on show can't be had: combined, only when no account answers.
    pub fn error(&self) -> Option<String> {
        if prefs::read(|p| p.enabled_forges().is_empty()) {
            return Some("Turn on GitLab or GitHub in Settings.".into());
        }
        let errors: Vec<String> = self.viewed_forges().iter().filter_map(|f| self.accounts.get(f).and_then(|a| a.error.clone())).collect();
        (errors.len() == self.viewed_forges().len()).then(|| errors.into_iter().next()).flatten()
    }

    /// Whether an account on show couldn't be reached: its rows are from the last good fetch.
    pub fn is_offline(&self, forge: Forge) -> bool {
        self.accounts.get(&forge).is_some_and(|a| a.error.is_some())
    }

    /// The accounts the switcher offers.
    pub fn forges(&self) -> Vec<Forge> {
        prefs::read(|p| p.enabled_forges())
    }

    /// What's waiting on me in one account, for the switcher.
    pub fn waiting_count(&self, forge: Forge) -> usize {
        let drafts = prefs::read(|p| p.show_drafts);
        self.accounts.get(&forge).map_or(0, |a| a.open.iter().filter(|m| self.turn_of(m).to_review() && (drafts || !m.draft) && !self.is_held(m)).count())
    }

    /// Shows another account's queue, keeping the selection if it's from there, otherwise moving
    /// to that account's first tab or first item.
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

    /// Puts every account's requests in the one list, or goes back to the account on show. The
    /// selection stays where it is, since every request it could be is still in the lists.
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

    /// Every account's merge requests, for finding tabs and the selection whichever account they're in.
    fn every_item(&self) -> impl Iterator<Item = &MergeRequest> {
        self.accounts.values().flat_map(|a| a.open.iter().chain(&a.done).chain(&a.mine))
    }

    /// Every loaded request's id, once each, for a scene that opens them all in tabs.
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

    /// The request an account lists under this number, for the self-tests.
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

    // MARK: Lists

    pub fn items(&self, mode: QueueMode) -> Vec<MergeRequest> {
        let (drafts, oldest) = prefs::read(|p| (p.show_drafts, p.oldest_first));
        let mut items: Vec<MergeRequest> = match mode {
            QueueMode::ToReview => {
                self.open_view().into_iter().filter(|m| self.turn_of(m).to_review() && (drafts || !m.draft) && !self.is_held(m)).cloned().collect()
            }
            QueueMode::Reviewed => self.open_view().into_iter().filter(|m| self.turn_of(m) == Turn::Done).cloned().collect(),
            QueueMode::Mine => self.mine_listed().cloned().collect(),
            QueueMode::Done => self.done_view().into_iter().cloned().collect(),
        };
        // What came back is ordered by when it did.
        let key = |m: &MergeRequest| match mode {
            QueueMode::Done => m.finished_at(),
            QueueMode::ToReview => self.came_back_at(m).map_or(m.requested_at, |(at, _)| at),
            _ => m.requested_at,
        };
        items.sort_by(|a, b| if oldest { key(a).cmp(&key(b)) } else { key(b).cmp(&key(a)) });
        items
    }

    /// The current list, filtered and grouped by when I was asked (or when it finished, for Done).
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
        // What came back goes first.
        if let Some(at) = sections.iter().position(|s| s.title == CAME_BACK) {
            sections[..=at].rotate_right(1);
        }
        sections
    }

    /// Where a request stands with me: needing my review, back after changes, waiting on its
    /// author, or reviewed.
    pub fn turn_of(&self, item: &MergeRequest) -> Turn {
        Turn::of(item, self.moved_back.get(&item.id))
    }

    /// When a request came back to To review and whether I moved it, for its row.
    pub fn came_back_at(&self, item: &MergeRequest) -> Option<(Date, bool)> {
        turn::came_back(item, self.moved_back.get(&item.id))
    }

    /// The rows the keys step through, the open folds' last: waiting on authors, then snoozed.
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

    /// The number beside a list's name. For Mine, the ones that are my move.
    pub fn count(&self, mode: QueueMode) -> usize {
        if mode == QueueMode::Mine {
            return self.mine_listed().filter(|m| self.status_of(m).standing.on_me()).count();
        }
        self.items(mode).len()
    }

    // MARK: Mine

    pub fn mine(&self) -> &[MergeRequest] {
        self.accounts.get(&self.forge).map_or(&[], |a| &a.mine)
    }

    /// Mine as the list shows it. One merged from here leaves the list at once, but stays on
    /// hand (and on screen, if selected) until the queue confirms it.
    fn mine_listed(&self) -> impl Iterator<Item = &MergeRequest> {
        self.mine_view().into_iter().filter(|m| m.is_open() && !self.is_held(m))
    }

    /// Why Mine couldn't be fetched, for the first account on show that says.
    pub fn mine_error(&self) -> Option<&str> {
        self.viewed_forges().iter().find_map(|f| self.accounts.get(f).and_then(|a| a.mine_error.as_deref()))
    }

    pub fn is_mine(&self, item: &MergeRequest) -> bool {
        self.accounts.get(&item.forge).is_some_and(|a| a.mine.iter().any(|m| m.id == item.id))
    }

    /// Everything open in an account, mine or asked of me: where stacks are looked for.
    fn open_in(&self, forge: Forge) -> Vec<&MergeRequest> {
        self.accounts.get(&forge).map(|a| a.mine.iter().chain(&a.open).collect()).unwrap_or_default()
    }

    /// Where one of my merge requests stands, knowing what it's stacked on.
    pub fn status_of(&self, item: &MergeRequest) -> Status {
        let all = self.open_in(item.forge);
        mine::status(item, mine::below(item, &all))
    }

    /// The stack a merge request is part of, with its parts, bottom first.
    pub fn stack_of(&self, item: &MergeRequest) -> Option<(Stack, Vec<MergeRequest>)> {
        let all = self.open_in(item.forge);
        let stack = mine::stacks(&all).into_iter().find(|s| s.ids.contains(&item.id))?;
        let parts = stack.ids.iter().filter_map(|id| all.iter().find(|m| &m.id == id).map(|m| (*m).clone())).collect();
        Some((stack, parts))
    }

    /// How many of mine stand like `filter` (quiet and held ones count as waiting).
    pub fn mine_count(&self, filter: Standing) -> usize {
        self.mine_listed().filter(|m| self.status_of(m).standing.group() == filter).count()
    }

    pub fn toggle_stack(&mut self, key: &str) {
        if !self.open_stacks.remove(key) {
            self.open_stacks.insert(key.to_string());
        }
    }

    /// Shows every part of the selected request's stack, or folds it again. With no stack
    /// selected it does the same to all of them, so a stack folded to one row can be opened
    /// from the keyboard.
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

    /// The Mine list: my move first, then what's waiting on reviewers, then drafts. A stack is
    /// one group, placed where its most actionable part belongs, showing the parts that are on
    /// me and folding the rest. With a filter or a search the list is flat.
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

        // A unit is one request or one stack, sorted by its most actionable part.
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
                if !run.is_empty() {
                    lines.push(MineLine::Folded { key: stack.key.clone(), text: format!("{} more · {}", run.len(), tally(run)), rail });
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

    /// Everyone with something in the current list, most merge requests first.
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

    /// Whether to put a dot on it: for mine, a new event in the inbox (so my own pushes don't
    /// light it); for a review, activity since I last opened it.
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

    // MARK: Selection

    /// Selects a merge request (or nothing), marking it seen and bringing its account along.
    pub fn select(&mut self, id: Option<String>) {
        if id != self.selected_id {
            if let Some(id) = &id {
                self.start_visit(id);
                self.forget_failed_people(id);
            }
        }
        self.selected_id = id;
        let Some(item) = self.selected().cloned() else { return };
        self.mark_seen(&item);
        self.mark_request_done(&item.id);
        // A tab from the other account brings its account along, so the sidebar matches. With
        // every account in the list there's nothing to match.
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

    /// Shows a merge request in a window of its own: seen, its news dealt with and its changes
    /// and threads loading, as selecting it would, with the selection left where it is.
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

    /// Its window closed: a refresh keeps its details only while it's selected.
    pub fn leave_window(&mut self, id: &str) {
        self.windowed.retain(|w| w != id);
    }

    /// A project's people that failed to load are asked for again when its request is reopened.
    fn forget_failed_people(&mut self, id: &str) {
        let Some((project, _)) = self.item(id).map(|item| Store::people_key(item, "")) else { return };
        self.people.retain(|(found_in, _), found| *found_in != project || !matches!(found, Loadable::Failed(_)));
    }

    /// Keeps when a merge request was last seen, before showing it marks it seen again: what
    /// `is_fresh` measures against. Call it wherever the selection moves to another one.
    fn start_visit(&mut self, id: &str) {
        match self.last_seen.get(id) {
            Some(&at) => self.seen_before.insert(id.to_string(), at),
            None => self.seen_before.remove(id),
        };
    }

    /// Every loaded request of every enabled account once, with the list it's in: Mine for my
    /// own open ones, Reviewed for those I've finished with, Done for what's ended, otherwise To
    /// review (its folds too). What the command palette searches, whichever account is on show.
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

    /// Shows a request in the list it belongs to, as the palette does: its account too, unless
    /// every account is in the list, and whatever filter or closed fold would hide its row gives
    /// way, so the row it's selected on is there.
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

    /// Opens or closes the folds at the end of the list. Closing them over a request inside
    /// moves the selection to the list's last row, so the keys go on from a row that's drawn.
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

    // MARK: Tabs

    pub fn tab_items(&self) -> Vec<MergeRequest> {
        self.tabs.iter().filter_map(|id| self.item(id).cloned()).collect()
    }

    fn save_tabs(&self) {
        if !self.offline {
            let tabs = self.tabs.clone();
            prefs::update(|p| p.tabs = tabs);
        }
    }

    /// Keeps a merge request in a tab, at the end of the queue; `activate` also shows it.
    pub fn open_tab(&mut self, id: &str, activate: bool) {
        if !self.tabs.iter().any(|t| t == id) {
            self.tabs.push(id.to_string());
            self.save_tabs();
        }
        if activate {
            self.select(Some(id.to_string()));
        }
    }

    /// Closes a tab, or the preview, moving on to the next merge request in the queue.
    pub fn close_tab(&mut self, id: &str) {
        let index = self.tabs.iter().position(|t| t == id);
        if let Some(i) = index {
            self.tabs.remove(i);
            self.save_tabs();
        }
        if self.selected_id.as_deref() != Some(id) {
            return;
        }
        if self.tabs.is_empty() {
            self.selected_id = None;
        } else {
            let i = index.unwrap_or(self.tabs.len()).min(self.tabs.len() - 1);
            self.select(Some(self.tabs[i].clone()));
        }
    }

    pub fn close_other_tabs(&mut self, id: &str) {
        self.tabs = if self.tabs.iter().any(|t| t == id) { vec![id.to_string()] } else { vec![] };
        self.save_tabs();
        self.select(Some(id.to_string()));
    }

    /// Moves a kept tab to place `to` among the tabs the strip shows (`tab_items`). A tab whose
    /// request isn't loaded takes no place there and keeps its own.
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

    /// The next or previous tab; from a preview, the queue's first or last.
    pub fn select_tab(&mut self, offset: i64) {
        if self.tabs.is_empty() {
            return;
        }
        let index = self.selected_id.as_ref().and_then(|id| self.tabs.iter().position(|t| t == id));
        let next = match index {
            None => {
                if offset > 0 {
                    0
                } else {
                    self.tabs.len() - 1
                }
            }
            Some(i) => (i as i64 + offset).rem_euclid(self.tabs.len() as i64) as usize,
        };
        self.select(Some(self.tabs[next].clone()));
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
        // Forget merge requests that have left every list, so the store doesn't grow forever.
        let live: HashSet<String> = self.every_item().map(|m| m.id.clone()).collect();
        if !live.is_empty() {
            self.last_seen.retain(|k, _| live.contains(k));
        }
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

    /// A note someone else wrote since I last looked at its merge request. Nothing is fresh on
    /// a first visit.
    pub fn is_fresh(&self, item: &MergeRequest, note: &Note) -> bool {
        let Some(&seen) = self.seen_before.get(&item.id) else { return false };
        !note.system
            && self.accounts.get(&item.forge).and_then(|account| account.me.as_ref()).is_none_or(|me| me.username != note.author.username)
            && note.created_at.timestamp() as f64 > seen
    }

    pub fn has_fresh(&self, item: &MergeRequest, thread: &Discussion) -> bool {
        thread.notes.iter().any(|n| self.is_fresh(item, n))
    }

    // MARK: Viewed files

    pub fn viewed(&self, file: &FileDiff, item: &MergeRequest) -> Viewed {
        match self.viewed_files.get(&item.id).and_then(|f| f.get(&file.id())) {
            None => Viewed::No,
            Some(d) if *d == file.digest => Viewed::Yes,
            Some(_) => Viewed::Changed,
        }
    }

    /// How many of `files` are marked viewed as they stand now.
    pub fn viewed_count(&self, files: &[FileDiff], item: &MergeRequest) -> usize {
        match self.viewed_files.get(&item.id) {
            Some(marked) if !marked.is_empty() => files.iter().filter(|f| marked.get(&f.id()) == Some(&f.digest)).count(),
            _ => 0,
        }
    }

    pub fn set_viewed(&mut self, on: bool, file: &FileDiff, item: &MergeRequest) {
        self.viewed_revision += 1;
        let files = self.viewed_files.entry(item.id.clone()).or_default();
        if on {
            files.insert(file.id(), file.digest);
        } else {
            files.remove(&file.id());
        }
        if files.is_empty() {
            self.viewed_files.remove(&item.id);
        }
        let live: HashSet<String> = self.every_item().map(|m| m.id.clone()).collect();
        if !live.is_empty() {
            self.viewed_files.retain(|k, _| live.contains(k));
        }
        if !self.offline {
            let viewed = self.viewed_files.clone();
            prefs::update(|p| p.viewed_files = viewed);
        }
    }

    // MARK: Commits

    /// Whether I've viewed or skipped a commit of `item`.
    pub fn commit_mark(&self, item: &MergeRequest, sha: &str) -> Option<CommitMark> {
        self.commit_marks.get(&item.id)?.get(sha).copied()
    }

    /// How many of `item`'s commits are viewed, and how many skipped.
    pub fn commit_counts(&self, item: &MergeRequest, set: &CommitSet) -> (usize, usize) {
        let marks = self.commit_marks.get(&item.id);
        let count = |mark| set.commits.iter().filter(|c| marks.and_then(|m| m.get(&c.sha)) == Some(&mark)).count();
        (count(CommitMark::Viewed), count(CommitMark::Skipped))
    }

    /// Marks a commit viewed or skipped, or clears it with none.
    pub fn set_commit_mark(&mut self, item: &MergeRequest, sha: &str, mark: Option<CommitMark>) {
        let marks = self.commit_marks.entry(item.id.clone()).or_default();
        match mark {
            Some(mark) => marks.insert(sha.to_string(), mark),
            None => marks.remove(sha),
        };
        if marks.is_empty() {
            self.commit_marks.remove(&item.id);
        }
        let live: HashSet<String> = self.every_item().map(|m| m.id.clone()).collect();
        if !live.is_empty() {
            self.commit_marks.retain(|k, _| live.contains(k));
        }
        if !self.offline {
            let marks = self.commit_marks.clone();
            prefs::update(|p| p.commit_marks = marks);
        }
    }

    /// Starts reading `item`'s commits, once: they're asked for when the Changes tab first lists
    /// them, not with the rest of the request. One request's commits are read at a time: another
    /// request's read, still going, stops, and starts over when that request is next listed.
    pub fn load_commits_if_needed(&mut self, item: &MergeRequest) {
        if self.offline || self.commits.contains_key(&item.id) {
            return;
        }
        if let Some(other) = self.commit_crawl.as_ref().map(|(id, _)| id.clone()) {
            self.drop_commits(&other);
        }
        self.commits.insert(item.id.clone(), Loadable::Loading);
        let request = self.start_request(format!("commits {}", item.id));
        let stop = Arc::new(AtomicBool::new(false));
        self.commit_crawl = Some((item.id.clone(), stop.clone()));
        let cache = self.commit_cache.clone();
        let item = item.clone();
        self.bg.spawn(move || Msg::Commits { id: item.id.clone(), request, result: item.kind().commits(&item, &cache, &stop) });
    }

    /// Reads the commits again after a failure.
    pub fn reload_commits(&mut self, item: &MergeRequest) {
        self.drop_commits(&item.id);
        self.load_commits_if_needed(item);
    }

    /// Forgets `id`'s commits, and stops a read of them: what it brings is out of date.
    fn drop_commits(&mut self, id: &str) {
        self.commits.remove(id);
        self.start_request(format!("commits {id}"));
        if let Some((_, stop)) = self.commit_crawl.take_if(|(crawl, _)| crawl == id) {
            stop.store(true, Ordering::Relaxed);
        }
    }

    // MARK: Loading

    /// Refreshes every enabled account. A call while one runs queues one more full pass, so a
    /// caller (say, after approving) always sees data fetched after it asked.
    pub fn refresh(&mut self) {
        if self.offline {
            return;
        }
        if self.refreshing {
            self.refresh_again = true;
            return;
        }
        self.refresh_forges(self.forges());
    }

    /// The refresh a timer asks for: `refresh` without the forges that asked Mrow to slow down
    /// and aren't done waiting, and no queued pass behind one that's running. A person's own
    /// refresh always tries them all.
    pub fn refresh_auto(&mut self) {
        if self.offline || self.refreshing {
            return;
        }
        let forges = self.auto_forges(Utc::now());
        if !forges.is_empty() {
            self.refresh_forges(forges);
        }
    }

    /// The enabled forges an automatic refresh asks at `now`.
    pub fn auto_forges(&self, now: chrono::DateTime<Utc>) -> Vec<Forge> {
        self.forges().into_iter().filter(|f| !self.slowdowns.is_waiting(*f, now)).collect()
    }

    /// The forge to say has asked Mrow to slow down, and when its automatic refreshes go on:
    /// the one on screen first.
    pub fn slowed_down(&self, now: chrono::DateTime<Utc>) -> Option<(Forge, chrono::DateTime<Utc>)> {
        let enabled = self.forges();
        self.slowdowns.waiting(self.forge, now).filter(|(f, _)| enabled.contains(f))
    }

    /// Seconds until the soonest pause ends, to wake and refresh then.
    pub fn slowdown_ends_in(&self, now: chrono::DateTime<Utc>) -> Option<f64> {
        self.slowdowns.next_end(now).map(|at| (at - now).num_milliseconds().max(0) as f64 / 1000.0)
    }

    fn refresh_forges(&mut self, forges: Vec<Forge>) {
        self.refreshing = true;
        self.is_loading = true;
        let enabled = self.forges();
        self.accounts.retain(|f, _| enabled.contains(f));
        if !enabled.contains(&self.forge)
            && let Some(first) = enabled.first()
        {
            self.set_forge(*first);
        }
        let days = prefs::read(|p| p.done_days);
        self.refresh_gen += 1;
        let fetch = self.refresh_gen;
        self.bg.spawn(move || {
            let handles: Vec<_> = forges.into_iter().map(|f| (f, std::thread::spawn(move || f.queue(days)))).collect();
            Msg::Queue(fetch, handles.into_iter().map(|(f, h)| (f, h.join().unwrap_or_else(|_| Err("The fetch crashed.".into())))).collect())
        });
    }

    fn landed_queue(&mut self, fetch: u64, results: Vec<(Forge, Result<QueueResult, String>)>) -> Effects {
        let mut effects = Effects::default();
        self.refreshing = false;
        self.is_loading = false;
        // An account that fails keeps what it had, marked offline.
        let any_ok = results.iter().any(|(_, r)| r.is_ok());
        // The accounts that loaded, with any of mine a search still listed after it finished.
        let mut fresh: Vec<(Forge, Vec<MergeRequest>)> = Vec::new();
        // An overlay goes once a fetch started after it lands for its account, or the account goes.
        let loaded: Vec<Forge> = results.iter().filter(|(_, r)| r.is_ok()).map(|(f, _)| *f).collect();
        let accounts: Vec<Forge> = self.accounts.keys().copied().chain(loaded.iter().copied()).collect();
        self.overlays.retain(|o| accounts.contains(&o.key.forge) && !(o.saving.is_none() && fetch >= o.from && loaded.contains(&o.key.forge)));
        for (forge, result) in results {
            let account = self.accounts.entry(forge).or_default();
            match result {
                Ok(q) => {
                    account.setting = q.setting;
                    account.me = Some(q.me);
                    account.open = q.open;
                    account.done = q.done;
                    // A search can lag a merge by a few seconds and still list it.
                    let (open, ended): (Vec<MergeRequest>, Vec<MergeRequest>) = q.mine.into_iter().partition(MergeRequest::is_open);
                    account.mine = open;
                    fresh.push((forge, ended));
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
        }
        if self.refresh_again {
            self.refresh_again = false;
            self.refresh();
        }
        if !any_ok {
            return effects;
        }
        // A merge request that's left every list closes its tab, unless an account that never
        // loaded might still have it.
        let forges = self.forges();
        let every_loaded = forges.iter().all(|f| self.accounts.get(f).is_some_and(|a| a.last_refreshed.is_some()));
        let known: HashSet<String> = self.every_item().map(|m| m.id.clone()).collect();
        if every_loaded && self.tabs.iter().any(|t| !known.contains(t)) {
            self.tabs.retain(|t| known.contains(t));
            self.save_tabs();
        }
        if self.selected().is_none() {
            let forge = self.forge;
            let next = self.tab_items().into_iter().find(|m| m.kind() == forge).map(|m| m.id).or_else(|| self.visible_items().first().map(|m| m.id.clone()));
            // The one a launch opens too: its replies since last time are new.
            if let Some(id) = &next {
                self.start_visit(id);
            }
            self.selected_id = next;
            if let Some(item) = self.selected().cloned() {
                self.load_review_stack(&item);
            }
        }
        // Changes and threads may have moved on; fetch them again when next shown.
        let selected = self.selected_id.clone();
        let windowed = self.windowed.clone();
        let on_screen = |id: &String| Some(id) == selected.as_ref() || windowed.contains(id);
        // Any still on their way were asked for before this refresh: they don't land.
        self.fetched_ahead.clear();
        let gone: HashSet<String> = self.diffs.keys().chain(self.discussions.keys()).filter(|id| !on_screen(id)).cloned().collect();
        for id in gone {
            self.start_request(format!("diffs {id}"));
            self.start_request(format!("threads {id}"));
        }
        self.diffs.retain(|k, _| on_screen(k));
        self.discussions.retain(|k, _| on_screen(k));
        self.pending_reviews.retain(|k| self.discussions.contains_key(k));
        self.settled.retain(|(id, _), _| self.discussions.contains_key(id));
        self.saved.forget(selected.as_deref());
        self.forget_jobs(selected.as_deref());
        self.forget_file_texts(selected.as_deref());
        if let Some(item) = self.selected().cloned() {
            // What's on screen has been seen, including the update my own approval made.
            self.mark_seen(&item);
            // New commits aren't swapped in under a reader: the page says so and offers them.
            if !self.changes_moved(&item) {
                self.load_diffs(&item);
            }
            self.load_discussions(&item);
        }
        // A window of its own is on screen too.
        for id in windowed.iter().filter(|id| Some(*id) != selected.as_ref()) {
            if let Some(item) = self.item(id).cloned() {
                self.mark_seen(&item);
                if !self.changes_moved(&item) {
                    self.load_diffs(&item);
                }
                self.load_discussions(&item);
            }
        }
        // Before the inbox looks, so a change that ends a snooze is told like any other.
        self.wake_holds();
        // Before the walks move on: a part they merged is still on record as theirs.
        effects.notify = self.note_changes(&fresh, every_loaded);
        self.prune_holds(&loaded, &fresh);
        self.prune_moved_back(&loaded);
        // After the inbox has compared what the forge said with what it said last time.
        let mut overlays = std::mem::take(&mut self.overlays);
        for o in overlays.iter_mut().filter(|o| loaded.contains(&o.key.forge)) {
            let was = self.reshape(&o.key, &*o.change);
            // An edit that's refused goes back to what this queue says.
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

    /// The Dock badge: reviews waiting on me, across every account, less the snoozed ones.
    fn badge(&self) -> usize {
        self.accounts.values().flat_map(|a| &a.open).filter(|m| self.turn_of(m).to_review() && !m.draft && !self.is_held(m)).count()
    }

    pub fn load_details_if_needed(&mut self, item: &MergeRequest) {
        if self.offline {
            return;
        }
        let (diffs, threads) = (!self.diffs.contains_key(&item.id), !self.discussions.contains_key(&item.id));
        if diffs {
            self.load_diffs(item);
        }
        if threads {
            self.load_discussions(item);
        }
        // To show while both load: whatever stops those from landing stops this too.
        if diffs && threads {
            self.read_saved_detail(item);
        }
    }

    /// Asks the forge again for whichever of `item`'s changes and threads failed to load.
    pub fn reload_details(&mut self, item: &MergeRequest) {
        if matches!(self.diffs.get(&item.id), Some(Loadable::Failed(_))) {
            self.load_diffs(item);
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

    /// Whether `request` is still the last load of `kind` ("diffs", say) asked for on `id`: one
    /// asked for since, or a refresh since, has the word instead.
    fn is_latest(&self, kind: &str, id: &str, request: u64) -> bool {
        self.requests.get(&format!("{kind} {id}")) == Some(&request)
    }

    fn load_diffs(&mut self, item: &MergeRequest) {
        if self.offline {
            return;
        }
        if self.diffs.get(&item.id).and_then(Loadable::value).is_none() {
            self.diffs.insert(item.id.clone(), Loadable::Loading);
        }
        let request = self.start_request(format!("diffs {}", item.id));
        self.saved.asked.insert(format!("diffs {}", item.id), item.updated_at);
        let item = item.clone();
        self.bg.spawn(move || Msg::Diffs { id: item.id.clone(), request, result: item.kind().diffs(&item) });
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

    // MARK: Actions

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

    /// What the reviewer has read of a request: the head its changes were loaded at.
    pub fn read_head(&self, item: &MergeRequest) -> Option<String> {
        self.diff_refs.get(&item.id).map(|r| r.head_sha.clone())
    }

    /// Whether the last refresh found the request past the head its changes on screen were
    /// loaded at. False while either is unknown.
    pub fn changes_moved(&self, item: &MergeRequest) -> bool {
        let now = self.item(&item.id).and_then(|m| m.head_sha.as_deref());
        matches!((self.diff_refs.get(&item.id), now), (Some(read), Some(now)) if read.head_sha != now)
    }

    /// Scenes: the head the last refresh found for a request.
    pub fn set_head(&mut self, id: &str, sha: String) {
        for account in self.accounts.values_mut() {
            for m in account.open.iter_mut().chain(&mut account.done).chain(&mut account.mine) {
                if m.id == id {
                    m.head_sha = Some(sha.clone());
                }
            }
        }
    }

    /// Loads the request's changes again, at the head it has now.
    pub fn reload_changes(&mut self, item: &MergeRequest) {
        let item = self.item(&item.id).cloned().unwrap_or_else(|| item.clone());
        self.load_diffs(&item);
        self.load_discussions(&item);
    }

    /// Stops an approval of changes the reviewer hasn't read: says so, and loads them.
    fn refuse_unread(&mut self, item: &MergeRequest) {
        self.show(HEAD_MOVED);
        self.reload_changes(item);
    }

    /// Why an approval of `item` has to wait: its changes aren't here to have been read. None
    /// once they're loaded. A control that approves is switched off meanwhile, and says this.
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
        // They loaded without their commits: a push landed while they were being read.
        if head.is_none() {
            self.show(NO_COMMIT);
            self.load_diffs(item);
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

    /// Merges one of my merge requests, if nothing blocks it.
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

    /// Merges a stack from its bottom part up: `bottom` now, then each of my parts above it
    /// once it's ready. It stops at the first part that needs someone.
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

    /// The walk a merge request is part of, if its stack is being merged.
    pub fn walk_of(&self, id: &str) -> Option<&Walk> {
        self.walks.iter().find(|w| w.ids.iter().any(|i| i == id))
    }

    pub fn stop_walk(&mut self, id: &str) {
        self.walks.retain(|w| !w.ids.iter().any(|i| i == id));
        self.show("Stopped merging the stack");
    }

    /// Whether a stack is being merged, which wants the queue refreshed often.
    pub fn walking(&self) -> bool {
        !self.walks.is_empty()
    }

    /// Takes each walk's next step, from what the forge last said. One action runs at a time;
    /// its result refreshes the queue, which comes back here.
    pub(super) fn advance_walks(&mut self) {
        // A newer fetch is on its way (an action just finished): what's here may predate it.
        if self.refreshing {
            return;
        }
        let mut at = 0;
        while at < self.walks.len() {
            if self.busy.is_some() {
                return;
            }
            let walk = self.walks[at].clone();
            // An account that failed to load says nothing about what has merged.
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
            // The commit I agreed to, while the part is still at it.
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
                // Nothing is asked of a part that may have commits I didn't agree to: it keeps its
                // target branch too. One whose commit wasn't known can't be told from one pushed to.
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

    /// Has the forge merge it by itself once everything passes, or stops that.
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

    /// Marks a draft ready, then asks `reviewer` if there is one. They're asked only once it's
    /// ready, and a refusal there leaves it ready.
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
            // Someone may have been asked on the web while that ran, so the host is asked again.
            if ask {
                let _ = read.set(it.kind().review_requests(&it));
            }
            Ok(())
        });
    }

    /// Whether `item` is on its way to being marked ready. Its reviewers hold still until then,
    /// so nobody is asked by hand before the ask that follows.
    pub fn is_readying(&self, item: &MergeRequest) -> bool {
        self.outcomes.values().any(|o| o.readies.as_ref().is_some_and(|r| item.is(&r.key)))
    }

    /// Says why a reviewer can't be changed yet, when it can't.
    fn reviewers_held(&mut self, item: &MergeRequest) -> bool {
        let held = self.is_readying(item);
        if held {
            self.show(&format!("Reviewers can change once {} is marked ready.", item.short_reference()));
        }
        held
    }

    /// Asks the reviewer now that a draft is ready, unless it has closed or they were asked
    /// meanwhile, by what its host just said and what's listed. Says whether the ask went out.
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

    /// Posts a comment on the merge request. The ticket's result lands in `finished`.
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

    /// Starts a thread on one line of a file's diff, against the commits that diff was taken
    /// between (`refs`, kept from when the box was opened). `from` is the first line when the
    /// thread is on several, `line` being the last.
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
        self.perform("Posting comment…", "Comment posted".into(), false, Some(item.clone()), Outcome::default(), move || {
            it.kind().comment_on_line(&it, &file, &line, from.as_ref(), &refs, &body)
        })
    }

    pub fn reply(&mut self, item: &MergeRequest, thread: &Discussion, body: String) -> u64 {
        let (it, thread) = (item.clone(), thread.clone());
        let shown = match self.me_on(item.forge) {
            Some(me) => {
                let (id, note) = (thread.id.clone(), posted(me, body.clone()));
                Outcome::threads(item, move |threads| {
                    if let Some(t) = threads.iter_mut().find(|t| t.id == id) {
                        // It takes the thread's resolved state, as the forge's would.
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

    /// Resolves a thread, or reopens it. It shows so at once, and goes back if the forge refuses.
    pub fn set_resolved(&mut self, item: &MergeRequest, thread: &Discussion, resolved: bool) {
        #[cfg(test)]
        self.asked_resolved.push((thread.id.clone(), resolved));
        if self.offline || !self.show_resolved(&item.id, &thread.id, resolved) {
            return;
        }
        // One at a time: the forge could take two in either order, and a refusal has to go back
        // to what the forge has, which a change still on its way isn't.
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

    /// The forge's answer to resolving a thread (or reopening it). Pressed again meanwhile, what
    /// was pressed last goes out now, unless that's what the forge has already.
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
                // My own list counts the open threads.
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

    /// Shows a loaded thread resolved or not. False when the thread isn't there.
    fn show_resolved(&mut self, id: &str, thread: &str, resolved: bool) -> bool {
        let Some(Loadable::Loaded(threads)) = self.discussions.get(id) else { return false };
        let mut threads = threads.as_ref().clone();
        let found = mark_resolved(&mut threads, thread, resolved);
        if found {
            self.discussions.insert(id.to_string(), Loadable::Loaded(Rc::new(threads)));
        }
        found
    }

    /// Shows a request's threads as just read, with what I've resolved and reopened since they
    /// were. `fresh` from the forge, they say what a refusal of one still on its way goes back to;
    /// from disk they don't.
    fn show_threads(&mut self, id: &str, mut threads: Vec<Discussion>, fresh: bool) {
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

    // MARK: Reviews

    /// My comments held in the review I haven't submitted, as last loaded.
    pub fn pending_count(&self, item: &MergeRequest) -> usize {
        let threads = self.discussions.get(&item.id).and_then(Loadable::value);
        threads.map_or(0, |t| t.iter().flat_map(|t| &t.notes).filter(|n| n.pending).count())
    }

    /// What the review panel of `item` goes on saying after an approval there wasn't sent
    /// (`pending_elsewhere`), until the pending comments it's about are sent or gone.
    pub fn review_note(&self, item: &MergeRequest) -> Option<&str> {
        self.review_notes.get(&item.id).filter(|_| self.has_pending_review(item)).map(String::as_str)
    }

    /// Scenes: the review panel of `item` saying its approval waits on the pending comments.
    pub fn set_review_note(&mut self, item: &MergeRequest) {
        self.review_notes.insert(item.id.clone(), pending_elsewhere(item.kind()));
    }

    /// Whether a review of `item` got its words out and not its verdict (see `Sent`), which is
    /// then there to send with nothing more said.
    pub fn verdict_owed(&self, item: &MergeRequest) -> bool {
        self.verdicts_owed.contains(&item.id)
    }

    pub fn has_pending_review(&self, item: &MergeRequest) -> bool {
        self.pending_reviews.contains(&item.id) || self.pending_count(item) > 0
    }

    /// Holds a comment on the whole request in my review. The ticket's result lands in `finished`.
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

    /// Holds a comment on a line in my review, like `comment_on_line`.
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

    /// Submits my review with a verdict and an optional summary, then reloads its threads and
    /// the queue, as approving does.
    pub fn submit_review(&mut self, item: &MergeRequest, verdict: Verdict, body: String) -> u64 {
        // Only an approval is about the code as it stands; the others go whatever has loaded.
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
        let mut shown = Outcome::item(item, reviewed(self.me_on(item.forge), state)).and_threads(item, |threads| {
            threads.iter_mut().flat_map(|t| &mut t.notes).for_each(|n| n.pending = false);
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

    // MARK: My comments

    /// Whether I wrote a posted, non-system note, so I can edit or delete it.
    pub fn wrote(&self, item: &MergeRequest, note: &Note) -> bool {
        let me = self.accounts.get(&item.forge).and_then(|a| a.me.as_ref());
        // One shown before the forge numbered it (see `posted`) waits for the reload.
        !note.system && !note.pending && note.id > 0 && me.is_some_and(|me| me.username == note.author.username)
    }

    /// Replaces the text of a comment of mine with `body` (what I wrote, without the verdict a
    /// review's summary shows). It shows so at once, and goes back if the forge refuses. The
    /// ticket's result lands in `finished`.
    pub fn edit_note(&mut self, item: &MergeRequest, thread: &str, note: i64, body: String) -> u64 {
        let it = item.clone();
        let edit = body.clone();
        self.change_note(item, thread, note, Some(body), move |th, n| it.kind().edit_note(&it, th, n, &edit))
    }

    /// Deletes a comment of mine, and its thread with it when it was the only one.
    pub fn delete_note(&mut self, item: &MergeRequest, thread: &str, note: i64) -> u64 {
        let it = item.clone();
        self.change_note(item, thread, note, None, move |th, n| it.kind().delete_note(&it, th, n))
    }

    /// Shows the edit (`Some`) or deletion (`None`) at once and runs `work` on the thread and
    /// note as they stood. Snapshots and benchmarks show it without asking the forge.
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

    /// Puts an edit or deletion into the loaded threads: the thread as it was, its place, and
    /// the note as it was. None when the note isn't there.
    fn show_note_change(&mut self, item: &MergeRequest, thread: &str, note: i64, body: Option<String>) -> Option<(Discussion, usize, Note)> {
        let Some(Loadable::Loaded(threads)) = self.discussions.get(&item.id) else { return None };
        let at = threads.iter().position(|t| t.id == thread)?;
        let was = threads[at].clone();
        let index = was.notes.iter().position(|n| n.id == note && !n.pending)?;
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

    /// Puts a thread back as it was before an edit or deletion the forge refused.
    fn restore_thread(&mut self, id: &str, was: Discussion, at: usize) {
        let Some(Loadable::Loaded(threads)) = self.discussions.get(id) else { return };
        let mut threads = threads.as_ref().clone();
        match threads.iter().position(|t| t.id == was.id) {
            Some(i) => threads[i] = was,
            None => threads.insert(at.min(threads.len()), was),
        }
        self.discussions.insert(id.to_string(), Loadable::Loaded(Rc::new(threads)));
    }

    /// `change_note` with the forge's answer given, for the self-tests.
    #[cfg(test)]
    pub fn change_note_answered(&mut self, item: &MergeRequest, thread: &str, note: i64, body: Option<String>, answer: Result<(), String>) -> u64 {
        self.offline = false;
        let ticket = self.change_note(item, thread, note, body, move |_, _| answer);
        self.offline = true;
        ticket
    }

    /// Starts a queue fetch that asks no one, for the self-tests and scenes: its number, for `land_queue`.
    pub fn start_refresh(&mut self) -> u64 {
        self.refreshing = true;
        self.refresh_gen += 1;
        self.refresh_gen
    }

    /// Lands what the fetch numbered `fetch` brought back, for the self-tests and scenes.
    pub fn land_queue(&mut self, fetch: u64, results: Vec<(Forge, Result<QueueResult, String>)>) {
        self.landed_queue(fetch, results);
    }

    fn ticket(&mut self) -> u64 {
        self.next_ticket += 1;
        self.next_ticket
    }

    /// Runs an action. Once it goes through, `outcome` shows at once; the refresh or reload
    /// that follows confirms it or puts it back.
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
            return ticket;
        }
        self.busy = Some(label.into());
        self.outcomes.insert(ticket, outcome);
        self.bg.spawn(move || Msg::Done { result: answer.unwrap_or_else(work), message, refresh, reload, ticket: Some(ticket) });
        ticket
    }

    /// Lets a self-test see a refresh being asked for: one already looks to be running, so
    /// asking only queues another.
    #[cfg(test)]
    pub fn hold_refreshes(&mut self) {
        self.offline = false;
        self.refreshing = true;
    }

    #[cfg(test)]
    pub fn refresh_queued(&self) -> bool {
        self.refresh_again
    }

    /// Shows what a finished action changed. The request's change stays over queues fetched
    /// before now (see `Overlay`).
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
    }

    /// Shows what a review made public before it failed (see `Sent`): an approval that went
    /// through shows as given, comments that were posted as posted. What didn't go out stays as
    /// it was, to send again: the comments pending, the summary in its box unless it was posted.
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

    /// Me on an account, for showing my own actions before the forge does.
    fn me_on(&self, forge: Forge) -> Option<Person> {
        self.accounts.get(&forge).and_then(|a| a.me.clone())
    }

    /// Says a short message. The window takes it from `take_said` and gives it its time on screen.
    pub fn show(&mut self, message: &str) {
        self.say(message, None);
    }

    /// A message that offers to take back what it reports.
    fn say(&mut self, message: &str, undo: Option<Reversal>) {
        #[cfg(test)]
        {
            self.toast = Some(message.into());
        }
        self.said.push(Said { text: message.into(), undo });
    }

    /// The messages said since the last call, oldest first.
    pub fn take_said(&mut self) -> Vec<Said> {
        std::mem::take(&mut self.said)
    }

    /// Lands background results. Returns what the shell should do.
    pub fn poll(&mut self, now: f64) -> (bool, Effects) {
        let mut changed = false;
        let mut effects = Effects::default();
        let mut personal = Vec::new();
        for msg in self.bg.drain() {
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
                Msg::Queue(fetch, results) => effects.merge(self.landed_queue(fetch, results)),
                Msg::Diffs { id, request, result } => {
                    if !self.is_latest("diffs", &id, request) {
                        continue;
                    }
                    match result {
                        Ok((files, refs)) => {
                            // A push since the commits were read (or one landing mid-load): they're
                            // read again when next listed, the new ones' files only.
                            if self.diff_refs.get(&id).is_some_and(|was| Some(was) != refs.as_ref()) {
                                self.drop_commits(&id);
                            }
                            match refs {
                                Some(r) => self.diff_refs.insert(id.clone(), r),
                                None => self.diff_refs.remove(&id),
                            };
                            self.diffs.insert(id.clone(), Loadable::Loaded(Rc::new(files)));
                            self.saved.landed(format!("diffs {id}"));
                            self.keep_detail(&id);
                        }
                        // A reload that fails keeps what's shown.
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
                        // A reload that fails keeps what's shown.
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
                            // Before `refresh`, so a fetch already on its way counts as stale.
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
                            // An ask refreshes when it lands, so one refresh does for both.
                            if refresh && !asking {
                                self.refresh();
                            }
                        }
                        Err(e) => {
                            // A review that stopped partway: what did go out shows as gone out.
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
                            // The forge refused an approval of a head that's moved on: read it.
                            if e == HEAD_MOVED
                                && let Some(item) = &reload
                            {
                                self.reload_changes(item);
                            }
                            // So with a merge, whose changes are on screen when it's the open one.
                            if (e == MERGE_MOVED || e == AUTO_MERGE_MOVED)
                                && let Some(id) = outcome.as_ref().and_then(|o| o.item.as_ref()).map(|(key, _)| key.id.clone())
                                && self.diffs.contains_key(&id)
                                && let Some(item) = self.item(&id).cloned()
                            {
                                self.reload_changes(&item);
                            }
                            // The way on from this one is in the review panel: it stays said there.
                            if let Some(item) = reload.as_ref().filter(|item| e == pending_elsewhere(item.kind())) {
                                self.review_notes.insert(item.id.clone(), e.clone());
                            }
                            // A failed step ends a stack's merge: nothing goes on without a look.
                            if self.walks.is_empty() {
                                self.show(&e);
                            } else {
                                self.walks.clear();
                                self.show(&format!("Stopped merging the stack: {e}"));
                            }
                            // A timeout may have gone through all the same.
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
                Msg::Commits { id, request, result } => {
                    if self.requests.get(&format!("commits {id}")) != Some(&request) {
                        continue;
                    }
                    self.commit_crawl.take_if(|(crawl, _)| *crawl == id);
                    match result {
                        Ok((commits, cut)) => {
                            let set = CommitSet { cut, ..CommitSet::new(commits) };
                            self.commits.insert(id, Loadable::Loaded(Rc::new(set)));
                        }
                        Err(e) => {
                            self.commits.insert(id, Loadable::Failed(e));
                        }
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
                    // Either way, the forge has the last word.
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
        // A snooze until tomorrow ends on the clock, between refreshes too. Scenes and
        // benchmarks keep their snoozes as set.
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

    /// Compares the accounts that loaded with what the last refresh saw, adds what changed to the
    /// inbox, and returns the banners to post. The first look at an account finds nothing.
    fn note_changes(&mut self, fresh: &[(Forge, Vec<MergeRequest>)], every_loaded: bool) -> Vec<Notice> {
        if self.offline {
            return vec![];
        }
        let (prev, known, initialized, levels, banners) =
            prefs::read(|p| (p.inbox_snapshot.clone(), p.known_requests.clone(), p.known_requests_initialized, p.inbox_levels.clone(), p.notify));
        let forges: Vec<Forge> = fresh.iter().map(|(f, _)| *f).collect();
        let prev = prev.unwrap_or_else(|| {
            // Mrow before the inbox kept only the review requests it had notified about.
            let waiting: Vec<&MergeRequest> = self.accounts.values().flat_map(|a| &a.open).filter(|m| m.my_state.needs_review()).collect();
            if initialized { inbox::Snapshot::from_known(&known, &waiting, &forges) } else { inbox::Snapshot::default() }
        });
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
                    mine_capped: a.mine.len() >= MINE_PAGE_FLOOR,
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
        // A review request is dealt with once it's no longer in To review.
        let waiting: HashSet<&str> = looks.iter().flat_map(|l| l.open.iter()).filter(|m| self.turn_of(m).to_review()).map(|m| m.id.as_str()).collect();
        for e in self.inbox.iter_mut().filter(|e| e.kind.review_turn() && forges.contains(&e.forge)) {
            if !waiting.contains(e.request.as_str()) {
                e.done = true;
            }
        }
        // Only a full set of lists says a request is gone.
        let whole = every_loaded && self.accounts.values().all(|a| a.error.is_none() && a.mine_error.is_none());
        let live: HashSet<String> = self.every_item().map(|m| m.id.clone()).collect();
        inbox::prune(&mut self.inbox, now, whole.then_some(&live));
        if whole {
            self.merged_here.retain(|id| live.contains(id));
        }
        let events = self.inbox.clone();
        prefs::update(|p| {
            p.inbox_snapshot = Some(next);
            p.inbox = events;
            p.known_requests.clear();
        });
        notices
    }

    // MARK: Inbox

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
        // A very old note can fall outside the cap on a busy inbox. Only tell what stays.
        found.retain(|e| !e.done && self.inbox.iter().any(|saved| saved.id == e.id));
        inbox::notices(&found, &levels, banners)
    }

    fn thread_events(&self, id: &str, threads: &[Discussion]) -> Vec<Event> {
        let Some(item) = self.item(id).filter(|_| !self.offline) else { return vec![] };
        let Some(me) = self.accounts.get(&item.forge).and_then(|a| a.me.as_ref()) else { return vec![] };
        // A visit marks the request seen before its threads come back. A load ahead instead
        // measures against the last visit, and uses the username of the thread's own account.
        let seen =
            if self.selected_id.as_deref() == Some(id) || self.windowed.iter().any(|w| w == id) { self.seen_before.get(id) } else { self.last_seen.get(id) };
        let Some(&seen) = seen else { return vec![] };
        inbox::from_threads(item, &me.username, threads, |n| n.created_at.timestamp() as f64 > seen)
    }

    /// The events not dealt with yet, newest first.
    pub fn new_events(&self) -> impl Iterator<Item = &Event> {
        self.inbox.iter().filter(|e| !e.done)
    }

    /// The bell's count, across every account.
    pub fn news_count(&self) -> usize {
        self.new_events().map(|e| e.request.as_str()).collect::<HashSet<_>>().len()
    }

    /// Whether a merge request has an event not dealt with.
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

    /// Opening a request deals with everything the inbox says about it.
    pub fn mark_request_done(&mut self, id: &str) {
        if self.has_news(id) {
            self.inbox.iter_mut().filter(|e| e.request == id).for_each(|e| e.done = true);
            self.save_inbox();
        }
    }

    /// Shows a merge request in the list it's in (Mine for my own, To review or Reviewed for a
    /// review), bringing its account along. Returns its address when it has left every list,
    /// to open on the forge instead.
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

    /// Opens what an event is about and marks it done.
    pub fn open_event(&mut self, event: &str) -> Option<String> {
        let request = self.inbox.iter().find(|e| e.id == event)?.request.clone();
        self.open_request(&request)
    }

    /// Merges one of mine from here (see `merge`), so its leaving the list isn't news.
    pub fn merge_here(&mut self, item: &MergeRequest) {
        self.merge(item);
        if self.busy.is_some() {
            self.merged_here.insert(item.id.clone());
        }
    }

    // MARK: Snoozing

    pub fn is_held(&self, item: &MergeRequest) -> bool {
        self.holds.contains_key(&item.id)
    }

    pub fn hold_of(&self, id: &str) -> Option<&Snooze> {
        self.holds.get(id)
    }

    /// Whether a request can be snoozed: one waiting on my review, or one of my open ones.
    pub fn can_snooze(&self, item: &MergeRequest) -> bool {
        item.is_open() && (self.is_mine(item) || self.turn_of(item).to_review())
    }

    /// Whether a request is in To review's fold of those waiting on their authors.
    pub fn waits(&self, item: &MergeRequest) -> bool {
        item.is_open() && self.turn_of(item) == Turn::Waiting
    }

    /// The requests I asked changes on that nothing has moved since, newest review first: what
    /// To review's "Waiting on authors" fold holds. The list's filters hold for it too.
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

    /// Moves a waiting request back to To review by hand (the author asked on chat). It stays
    /// there until I review it again.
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

    /// Ends the moves back that are over: I reviewed again, or the request left the open list.
    /// Only an account that loaded can say a request is gone.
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

    /// Whether a filter is narrowing the current list.
    pub fn filtering(&self) -> bool {
        !self.filter.trim().is_empty() || self.author_filter.is_some() || (self.mode == QueueMode::Mine && self.mine_filter.is_some())
    }

    /// The held requests the current list would show, soonest back first, muted last: what its
    /// snoozed fold holds. Only To review and Mine have one.
    pub fn held_items(&self) -> Vec<(MergeRequest, Snooze)> {
        let drafts = prefs::read(|p| p.show_drafts);
        let items: Vec<&MergeRequest> = match self.mode {
            QueueMode::ToReview => self.open_view().into_iter().filter(|m| self.turn_of(m).to_review() && (drafts || !m.draft)).collect(),
            QueueMode::Mine => self.mine_view().into_iter().filter(|m| m.is_open()).collect(),
            _ => return vec![],
        };
        // The list's filters hold for the fold too.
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

    /// Snoozes or mutes a request. Its inbox events are dealt with, and a selection on it moves
    /// to the next row (the one before, at the end of the list).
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
        // Snoozed from a tab while another list shows, it stays on screen.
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

    /// Puts a held request back in its list.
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

    /// Takes back a change a message offered to undo: the request is held, or not, as it was
    /// before, its inbox events are news again, and the selection returns to it unless it has
    /// gone somewhere else since, or the request has left the lists. False when the change has
    /// moved on and nothing is done.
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
        // Back to its row, if it still has one: a request merged since has left every list.
        if moved_to.as_ref().is_some_and(|to| *to == self.selected_id) && self.item(id).is_some() {
            self.select(Some(id.clone()));
        }
        // After the selection, which deals with them as a visit does.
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

    /// Ends the holds that are due: on the clock, or because the request changed.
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

    /// Lets go of holds on requests that finished, or that every list of their account left a
    /// while ago. Only an account that fully loaded (mine included) can say a request is gone.
    fn prune_holds(&mut self, loaded: &[Forge], fresh: &[(Forge, Vec<MergeRequest>)]) {
        let now = Utc::now();
        let mut holds = self.holds.clone();
        for forge in loaded {
            let Some(a) = self.accounts.get(forge).filter(|a| a.error.is_none() && a.mine_error.is_none() && a.mine.len() < MINE_PAGE_FLOOR) else { continue };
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

    /// Loads a recorded queue instead of asking a forge (snapshots, benchmarks, tests).
    pub fn load_fixture(&mut self, accounts: BTreeMap<Forge, Account>, diffs: HashMap<String, Vec<FileDiff>>, threads: HashMap<String, Vec<Discussion>>) {
        self.offline = true;
        self.accounts = accounts;
        self.review_stacks.clear();
        self.pending_reviews.clear();
        self.diffs = diffs.into_iter().map(|(k, v)| (k, Loadable::Loaded(Rc::new(v)))).collect();
        self.discussions = threads.into_iter().map(|(k, v)| (k, Loadable::Loaded(Rc::new(v)))).collect();
    }
}

/// A request's title, without a GitLab draft's prefix, and its description.
#[derive(Clone, Debug, Default)]
pub struct Written {
    pub title: String,
    pub description: String,
}

/// How many times a save goes out when each finds someone else's got in just before it.
const SAVE_TRIES: usize = 3;

/// Whether two descriptions read the same: a forge may keep the line endings of the browser
/// they were typed in.
fn same_text(a: &str, b: &str) -> bool {
    a.trim_end().lines().eq(b.trim_end().lines())
}

/// Said when a description isn't saved because someone else changed it since the editor opened.
pub fn description_moved(forge: Forge) -> String {
    format!("The description changed on {} while you were editing. Save again to replace it with yours.", forge.name())
}

/// Said when an approval is stopped because the request's changes aren't on screen to approve.
pub const NOT_LOADED: &str = "The changes haven’t loaded yet, so there’s nothing to approve.";

/// The same, once loading them has failed.
pub const NOT_LOADED_FAILED: &str = "The changes didn’t load, so there’s nothing to approve.";

/// Said when an approval is stopped because the changes loaded without the commit they're at.
pub const NO_COMMIT: &str = "The changes moved while loading, so your approval wasn’t sent. They’re loading again.";

/// Said when an approval is stopped because the request has commits the reviewer hasn't read.
pub const HEAD_MOVED: &str = "New changes arrived, so your approval wasn’t sent. Read them, then approve again.";

/// Said when a merge is stopped because the request has commits I haven't seen.
pub const MERGE_MOVED: &str = "New changes arrived, so it wasn’t merged. Read them, then merge again.";

/// The same for turning auto-merge on, which would merge them by itself.
pub const AUTO_MERGE_MOVED: &str = "New changes arrived, so auto-merge wasn’t turned on. Read them, then try again.";

/// Said when a merge is stopped because neither the queue nor the changes say what the head is.
pub const NO_HEAD: &str = "Mrow doesn’t know which commit it would merge. Refresh, then try again.";

/// Said when an approval is stopped because the comments pending in my review were started on
/// a commit other than the one being approved, and the forge would put the approval on theirs.
pub fn pending_elsewhere(forge: Forge) -> String {
    format!(
        "Your pending comments were written on a different commit from the one you’ve read, so your approval wasn’t sent. Send them with Comment, then approve the {}.",
        forge.noun()
    )
}

/// A forge's refusal of an approval in the reviewer's words when it's one Mrow knows: the head
/// moved (`HEAD_MOVED`), or the pending review is on another commit.
fn head_moved_or(forge: Forge, error: String) -> String {
    if forge.pending_elsewhere(&error) { pending_elsewhere(forge) } else { said_moved(forge, error, HEAD_MOVED) }
}

/// A forge's refusal, or `moved` when it's that the head isn't the commit it was sent for.
fn said_moved(forge: Forge, error: String, moved: &str) -> String {
    if forge.head_moved(&error) { moved.into() } else { error }
}

/// Keeps what a verdict was given on: the diff that was on screen when it was sent, whichever
/// commit the forge put the verdict on. One sent with no diff loaded leaves what an earlier one
/// recorded.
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

/// What a review that failed says. One that stopped before anything went out says the forge's
/// own words; one that stopped partway says what did go out, what didn't, and where that still
/// is. `summary` is whether one was written.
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

/// A review of mine as it stands now: my state, my place among the reviewers and approvers.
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

/// How often the jobs of the request on screen are asked for again while one runs, in seconds.
const JOBS_EVERY: f64 = 15.0;

impl Store {
    // MARK: Jobs

    /// The key of a job's log in `job_logs` and `open_logs`.
    pub fn log_key(id: &str, job: i64) -> String {
        format!("{id}|{job}")
    }

    /// Loads the jobs of the request whose overview is `shown` the first time it shows, then asks
    /// again every few seconds while one runs or waits. Returns whether anything changed, and
    /// when to look next.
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
        // A refresh of the queue asks for them again at once (`forget_jobs`), running or not.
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
        // A slow forge: wait for the last answer rather than make it stale with another ask.
        if !self.polling.contains_key(&format!("jobs {}", item.id)) {
            self.load_jobs(&item);
        }
        // A running job's open log grows as it runs.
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

    /// After a refresh: drops the jobs of requests not selected, and has the selected one's asked
    /// for again the next time they show.
    fn forget_jobs(&mut self, selected: Option<&str>) {
        // A load that failed goes too, so the next look tries again.
        self.jobs.retain(|k, v| Some(k.as_str()) == selected && v.value().is_some());
        self.job_logs.retain(|k, _| selected.is_some_and(|s| k.split_once('|').is_some_and(|(id, _)| id == s)));
        self.open_logs.retain(|k| selected.is_some_and(|s| k.split_once('|').is_some_and(|(id, _)| id == s)));
        if let Some(id) = selected.filter(|id| self.jobs.contains_key(*id)) {
            self.jobs_poll = Some((id.to_string(), 0.0));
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
            // A poll that fails keeps what showed; the next one tries again.
            Err(_) if self.jobs.get(&id).and_then(Loadable::value).is_some() => {}
            Err(e) => {
                self.jobs.insert(id, Loadable::Failed(e));
            }
        }
    }

    /// Retries a failed or canceled job, or runs a manual one. It shows as pending at once, and
    /// goes back if the forge refuses.
    pub fn retry_job(&mut self, item: &MergeRequest, job: &Job) {
        if self.offline || !self.show_job_status(&item.id, job.id, PipelineStatus::Pending) {
            return;
        }
        // A reload already on its way predates the retry.
        self.start_request(format!("jobs {}", item.id));
        let (it, j) = (item.clone(), job.clone());
        self.bg.spawn(move || Msg::Retried { id: it.id.clone(), job: j.id, name: j.name.clone(), was: j.status, result: it.kind().retry_job(&it, &j) });
    }

    fn landed_retry(&mut self, id: String, job: i64, name: &str, was: PipelineStatus, result: Result<(), String>) {
        let run = was == PipelineStatus::Manual;
        match result {
            Ok(()) => {
                self.show(&if run { format!("Started {name}") } else { format!("Retrying {name}") });
                // The new run is a new job, with a log of its own.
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

    /// Shows a loaded job with another status. False when it isn't there.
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

    /// The job that failed my own request's pipeline and can be retried from here, once its
    /// jobs are loaded: the one the queue named, else the first that failed outright.
    pub fn failed_job(&self, item: &MergeRequest) -> Option<&Job> {
        let jobs = self.jobs.get(&item.id).and_then(Loadable::value)?;
        let named = item.failed_job.as_ref().and_then(|name| jobs.iter().find(|j| &j.name == name && j.failed_hard()));
        named.or_else(|| jobs.iter().find(|j| j.failed_hard())).filter(|j| j.offers_retry())
    }

    /// Opens a job's log under it, loading it, or closes it.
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

    /// A job or log load came back: the next poll may ask again, unless a newer one is out.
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

/// The most people one search returns; a list this long may be missing someone.
pub const PEOPLE_PAGE: usize = 100;

/// Managing a request of my own: reviewers, its branch, closing it, its title and description.
/// What's cheap to show (a reviewer, a title) shows at once and goes back if the forge refuses.
impl Store {
    /// Where a search for people in `item`'s project is kept: the project on its host, and the
    /// search.
    pub fn people_key(item: &MergeRequest, query: &str) -> (String, String) {
        (format!("{}/{}", reviewers::scope(item), item.project_path), query.trim().to_lowercase())
    }

    pub fn people(&self, item: &MergeRequest, query: &str) -> Option<&Loadable<Rc<Vec<Person>>>> {
        self.people.get(&Store::people_key(item, query))
    }

    /// Looks for people who can review in `item`'s project, unless that search is already
    /// here or on its way. A failed one is tried again.
    pub fn find_people(&mut self, item: &MergeRequest, query: &str) {
        let key = Store::people_key(item, query);
        if self.offline || matches!(self.people.get(&key), Some(Loadable::Loading | Loadable::Loaded(_))) {
            return;
        }
        self.people.insert(key.clone(), Loadable::Loading);
        let (it, query) = (item.clone(), query.trim().to_string());
        self.bg.spawn(move || Msg::People { key, result: it.kind().find_people(&it, &query) });
    }

    /// The default reviewer to offer on `item`, once its project's people say they can review.
    pub fn default_reviewer(&self, item: &MergeRequest) -> Option<Person> {
        // Asked every frame, so settings are read only for a request that could use them.
        if !reviewers::could_ask(item) || !self.is_mine(item) {
            return None;
        }
        let favourites = reviewers::of(item);
        let username = &favourites.default_person()?.username;
        let found = |query: &str| self.people(item, query).and_then(Loadable::value).map(|p| p.as_slice());
        favourites.default_for(item, found(""), found(username))
    }

    /// Starts loading the people the selected request of mine needs before it can offer the
    /// default reviewer: the project's first page of them, then a search for the default if
    /// they aren't on it. Says whether it did. A failed load waits for the request to be
    /// opened again, or for the picker.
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

    /// Changes `key`'s request wherever it's listed, and returns how it was.
    fn reshape(&mut self, key: &RequestKey, change: impl Fn(&mut MergeRequest)) -> Option<MergeRequest> {
        let was = self.every_item().find(|m| m.is(key)).cloned()?;
        for account in self.accounts.values_mut() {
            for m in account.open.iter_mut().chain(account.done.iter_mut()).chain(account.mine.iter_mut()).filter(|m| m.is(key)) {
                change(m);
            }
        }
        Some(was)
    }

    /// Runs `work` with the change already shown, as `perform` runs an action. The ticket's
    /// result lands in `finished`.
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
        // Either way the forge has the last word on what changed.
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
            // A queue it's laid over may have them already.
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

    /// Asks these reviewers for another look. It counts as activity, so a quiet request goes
    /// back to waiting at once.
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
                // Only what still reads as this left it: anything newer is the forge's.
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
        // The forge works out again whether it can merge; until it says, nothing's known.
        let shown = Outcome::item(item, |m| {
            if m.merge_status.as_deref() == Some("need_rebase") {
                m.merge_status = None;
            }
        });
        self.perform(item.kind().updating_branch(), done, true, None, shown, move || it.kind().update_branch(&it));
    }

    /// Closes it without merging, or reopens it.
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
                        // Someone saved since that read, though maybe only the title: read it again.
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

// MARK: Saved

impl Store {
    /// Opens the window filled: each account's lists as the last refresh left them, the request
    /// that was on screen, and its details when they still match it. The live refresh replaces
    /// them; until then the footer says how old they are. The inbox isn't asked: it compares each
    /// refresh with the last one it saw, which these lists are, so the first refresh after this
    /// finds what changed since then, no more and no less. From now on this store keeps `disk`
    /// up to date.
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
            // Lists kept before requests recorded their host came from the account's.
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
        // As a launch's first refresh opens one: what's new on it since last time stays new.
        self.start_visit(&item.id);
        self.selected_id = Some(item.id.clone());
        self.load_review_stack(&item);
        // Read now, so the first frame has it. When it's there, the refresh's landing reloads it.
        let kept = self.saved.disk.as_ref().and_then(|d| d.read_detail(&item.id, item.updated_at));
        match kept {
            Some(detail) => self.land_cached(item.id.clone(), detail),
            None => {
                self.load_diffs(&item);
                self.load_discussions(&item);
            }
        }
    }

    /// Whether the account on show is still showing lists from disk.
    pub fn from_cache(&self) -> bool {
        self.viewed_forges().iter().any(|f| self.saved.restored.contains(f))
    }

    /// Every account as the forges have it, for the next launch: without the edits still on their
    /// way, which one may refuse once this Mrow has gone.
    fn saved_queue(&self) -> Option<SavedQueue> {
        if self.offline || self.saved.disk.is_none() {
            return None;
        }
        let mut accounts = self.accounts.clone();
        // Last first: each goes back to what the ones before it left.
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

    /// Writes the queue now, with the request on screen: when quitting.
    pub fn save_now(&self) {
        if let (Some(queue), Some(disk)) = (self.saved_queue(), &self.saved.disk) {
            disk.write_queue_now(&queue);
        }
    }

    /// Starts reading a request's kept details, to show while its own loads, just started, run.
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

    /// Shows kept details where nothing has loaded yet, while they still match the request.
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

    /// Keeps a request's changes and threads for the next launch, once both have loaded for it
    /// as it stands now (a load asked before it last changed doesn't count). A thread whose
    /// resolving is still on its way is kept as the forge has it.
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

// MARK: Loading ahead

/// How many requests load ahead at once.
const AHEAD: usize = 2;

/// How old threads loaded ahead can be when their request is opened before they load again.
const AHEAD_FRESH_SECONDS: i64 = 120;

/// Whether threads loaded ahead at `at` have aged past use by `now`.
pub fn stale_ahead(at: Date, now: Date) -> bool {
    (now - at).num_seconds() > AHEAD_FRESH_SECONDS
}

impl Store {
    /// The requests to load ahead, so moving on through the list lands at once: once the
    /// selection's own changes and threads are in, the one after it in the list, then the one
    /// before; with nothing selected, the list's first. Leaves out what's loaded or loading, and
    /// what's beyond `AHEAD` loads on their way.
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
        let room = AHEAD.saturating_sub(self.fetched_ahead.keys().filter(|id| loading(id)).count());
        near.into_iter()
            .filter_map(|i| items.get(i))
            .filter(|m| !self.diffs.contains_key(&m.id) && !self.discussions.contains_key(&m.id))
            .take(room)
            .cloned()
            .collect()
    }

    /// Starts loading `ahead`'s requests. Never offline.
    fn fetch_ahead(&mut self) {
        // Lists from disk are about to be replaced, and what loads ahead of them with them.
        if self.offline || self.refreshing && !self.saved.restored.is_empty() {
            return;
        }
        for item in self.ahead() {
            self.load_diffs(&item);
            self.load_discussions(&item);
            self.fetched_ahead.insert(item.id.clone(), Utc::now());
        }
    }
}

// MARK: Context

/// The key of a file's text at a commit.
/// How many files' texts are kept before the ones from other commits go.
const FILE_TEXTS: usize = 40;

fn text_key(sha: &str, path: &str) -> String {
    format!("{sha}|{path}")
}

impl Store {
    /// Whether a file's diff can show the unchanged lines around its hunks: it has a new side
    /// with hunks, and the commit it was taken at is known.
    pub fn expandable(&self, item: &MergeRequest, file: &FileDiff) -> bool {
        !file.deleted_file && !file.new_file && !file.too_large && !file.lines.is_empty() && self.diff_refs.contains_key(&item.id)
    }

    /// The text of a file's new side at the head of its diff, as far as it has loaded.
    pub fn file_text(&self, item: &MergeRequest, file: &FileDiff) -> Option<&Loadable<Rc<Vec<String>>>> {
        let refs = self.diff_refs.get(&item.id)?;
        self.file_texts.get(&text_key(&refs.head_sha, &file.new_path))
    }

    /// The unchanged stretches around a file's hunks; the one below the last has a length once
    /// the file's text is in.
    pub fn gaps(&self, item: &MergeRequest, file: &FileDiff) -> Vec<Gap> {
        if !self.expandable(item, file) {
            return Vec::new();
        }
        let len = self.file_text(item, file).and_then(Loadable::value).map(|t| t.len());
        diff::gaps(&file.lines, len)
    }

    /// After a refresh: keeps only the file texts of the selected request (and of those in
    /// windows of their own) at their current heads, and how much of their gaps show.
    fn forget_file_texts(&mut self, selected: Option<&str>) {
        let kept: Vec<&str> = selected.into_iter().chain(self.windowed.iter().map(String::as_str)).collect();
        let heads: Vec<String> = kept.iter().filter_map(|id| self.diff_refs.get(*id)).map(|r| format!("{}|", r.head_sha)).collect();
        self.file_texts.retain(|k, _| heads.iter().any(|h| k.starts_with(h.as_str())));
        self.shown.retain(|k, _| kept.iter().any(|id| k.starts_with(&format!("{id}|"))));
        self.context_version += 1;
    }

    fn shown_key(item: &MergeRequest, file: &FileDiff) -> String {
        format!("{}|{}|{}", item.id, file.id(), file.digest)
    }

    /// How much of `gap` shows.
    pub fn shown(&self, item: &MergeRequest, file: &FileDiff, gap: &Gap) -> Shown {
        self.shown.get(&Self::shown_key(item, file)).and_then(|g| g.get(&gap.new_start)).copied().unwrap_or_default()
    }

    /// Shows more of a gap, loading the file's text the first time.
    pub fn reveal(&mut self, item: &MergeRequest, file: &FileDiff, gap: &Gap, how: Reveal) {
        let now = self.shown(item, file, gap).reveal(how);
        self.shown.entry(Self::shown_key(item, file)).or_default().insert(gap.new_start, now);
        self.context_version += 1;
        self.load_file_text(item, file);
    }

    /// Asks for a file's text at its diff's head, unless it's in or on its way. A failed load
    /// is asked again.
    pub fn load_file_text(&mut self, item: &MergeRequest, file: &FileDiff) {
        let Some(sha) = self.diff_refs.get(&item.id).map(|r| r.head_sha.clone()) else { return };
        let key = text_key(&sha, &file.new_path);
        if self.offline || matches!(self.file_texts.get(&key), Some(Loadable::Loading | Loadable::Loaded(_))) {
            return;
        }
        // Whole files add up over a long session: past a few dozen, only this commit's stay.
        if self.file_texts.len() >= FILE_TEXTS {
            self.file_texts.retain(|k, v| matches!(v, Loadable::Loading) || k.starts_with(&format!("{sha}|")));
        }
        self.file_texts.insert(key.clone(), Loadable::Loading);
        self.context_version += 1;
        let request = self.start_request(format!("file {key}"));
        let (item, path) = (item.clone(), file.new_path.clone());
        self.bg.spawn(move || Msg::FileText { key, request, result: item.kind().file_at(&item, &path, &sha) });
    }

    fn landed_file_text(&mut self, key: String, request: u64, result: Result<String, String>) {
        // Dropped while on its way (a refresh moved on from its commit): nobody wants it now.
        if self.requests.get(&format!("file {key}")) != Some(&request) || !self.file_texts.contains_key(&key) {
            return;
        }
        let value = match result {
            Ok(text) => Loadable::Loaded(Rc::new(diff::text_lines(&text))),
            Err(e) => Loadable::Failed(e),
        };
        self.file_texts.insert(key, value);
        self.context_version += 1;
    }

    /// Line `new` of a file's new side where its diff leaves it out, as a context line with
    /// both its numbers: what a comment on it is placed by. The numbers come from the hunks
    /// around it, so it needs no file text, except below the last hunk, where only the text
    /// says where the file ends.
    pub fn context_line(&self, item: &MergeRequest, file: &FileDiff, new: i64) -> Option<DiffLine> {
        let gap = self.gaps(item, file).into_iter().find(|g| g.len.is_some_and(|n| (g.new_start..g.new_start + n).contains(&new)))?;
        let text = self.file_text(item, file).and_then(Loadable::value).and_then(|t| t.get(usize::try_from(new - 1).ok()?).cloned());
        Some(DiffLine { kind: diff::LineKind::Context, text: text.unwrap_or_default(), old_number: Some(gap.old_number(new)), new_number: Some(new) })
    }

    /// Puts a file's text in place, for scenes and tests, which never ask a forge.
    pub fn insert_file_text(&mut self, sha: &str, path: &str, text: &str) {
        self.file_texts.insert(text_key(sha, path), Loadable::Loaded(Rc::new(diff::text_lines(text))));
        self.context_version += 1;
    }
}

/// What the shell carries out after a poll: things outside the window.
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

/// A short message for the window to show, e.g. "Approved".
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub text: String,
    /// What takes it back, where that's a change to this device's own state.
    pub undo: Option<Reversal>,
}

/// A change `Store::undo` can take back. Only ever one kept on this device: nothing a forge
/// heard about is here.
#[derive(Clone, Debug, PartialEq)]
pub enum Reversal {
    /// A snooze, a mute, or the end of one, on the request `id`.
    Hold {
        id: String,
        /// The hold it had before, if it had one.
        was: Option<Snooze>,
        /// The hold the change left, by its kind and when it began. Once that has moved on
        /// (snoozed again, woken) there's nothing left to take back.
        set: Option<(Hold, Date)>,
        /// The inbox events the snooze dealt with.
        news: Vec<String>,
        /// Where the selection went as the row left its list, if it moved.
        moved_to: Option<Option<String>>,
    },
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

/// The section at the top of To review: requests I asked changes on that have moved since.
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

/// "now", "5 minutes ago", "2 weeks ago", "7 years ago", as Foundation's named relative style.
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
