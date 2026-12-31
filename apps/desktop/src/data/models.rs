use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Utc};
use rune_kit::AnsiLog;
use serde::{Deserialize, Serialize};

use super::cli::Cli;
use super::diff::DiffLine;
use super::forge::Forge;

pub type Date = DateTime<Utc>;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Person {
    pub username: String,
    pub name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

impl Person {
    pub fn new(username: &str, name: &str) -> Self {
        Person { username: username.into(), name: name.into(), avatar_url: None }
    }

    pub fn initials(&self) -> String {
        let letters: String = self.name.split(' ').filter(|p| !p.is_empty()).take(2).filter_map(|p| p.chars().next()).collect();
        if letters.is_empty() { self.username.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default() } else { letters.to_uppercase() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReviewState {
    Unreviewed,
    ReviewStarted,
    Reviewed,
    RequestedChanges,
    Approved,
    Unapproved,
    Unknown,
}

impl ReviewState {
    pub fn from_gitlab(raw: &str) -> Self {
        match raw {
            "UNREVIEWED" => Self::Unreviewed,
            "REVIEW_STARTED" => Self::ReviewStarted,
            "REVIEWED" => Self::Reviewed,
            "REQUESTED_CHANGES" => Self::RequestedChanges,
            "APPROVED" => Self::Approved,
            "UNAPPROVED" => Self::Unapproved,
            _ => Self::Unknown,
        }
    }

    pub fn needs_review(self) -> bool {
        matches!(self, Self::Unreviewed | Self::ReviewStarted | Self::Unapproved | Self::Unknown)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Unreviewed => "Not reviewed",
            Self::ReviewStarted => "Reviewing",
            Self::Reviewed => "Commented",
            Self::RequestedChanges => "Requested changes",
            Self::Approved => "Approved",
            Self::Unapproved => "Approval reset",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reviewer {
    pub person: Person,
    pub state: ReviewState,
    pub approved: bool,
    #[serde(default)]
    pub kind: ReviewerKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReviewerKind {
    Person,
    Team,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Label {
    pub title: String,
    pub color: String,
    pub text_color: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PipelineStatus {
    Success,
    Failed,
    Running,
    Pending,
    Canceled,
    Skipped,
    Manual,
}

impl PipelineStatus {
    pub fn from_gitlab(raw: &str) -> Option<Self> {
        Some(match raw {
            "SUCCESS" => Self::Success,
            "FAILED" => Self::Failed,
            "RUNNING" | "CANCELING" => Self::Running,
            "CANCELED" => Self::Canceled,
            "SKIPPED" => Self::Skipped,
            "MANUAL" => Self::Manual,
            "PENDING" | "CREATED" | "PREPARING" | "SCHEDULED" | "WAITING_FOR_RESOURCE" | "WAITING_FOR_CALLBACK" => Self::Pending,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Success => "Passed",
            Self::Failed => "Failed",
            Self::Running => "Running",
            Self::Canceled => "Canceled",
            Self::Skipped => "Skipped",
            Self::Manual => "Manual",
            Self::Pending => "Pending",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MergeRequest {
    pub id: String,
    pub iid: String,
    pub title: String,
    pub web_url: String,
    pub project_path: String,
    pub project_name: String,
    pub author: Person,
    pub created_at: Date,
    pub updated_at: Date,
    pub merged_at: Option<Date>,
    pub closed_at: Option<Date>,
    pub state: String,
    pub draft: bool,
    pub source_branch: String,
    pub target_branch: String,
    pub merge_status: Option<String>,
    pub comment_count: i64,
    pub description: String,
    pub reviewers: Vec<Reviewer>,
    pub approved_by: Vec<String>,
    pub additions: i64,
    pub deletions: i64,
    pub file_count: i64,
    pub pipeline: Option<PipelineStatus>,
    pub labels: Vec<Label>,
    pub requested_at: Date,
    pub first_requested_at: Date,
    pub requested_by: Option<Person>,
    pub requested_at_is_guess: bool,
    pub my_state: ReviewState,
    pub forge: Forge,
    #[serde(default)]
    pub unresolved_threads: Option<i64>,
    #[serde(default)]
    pub failed_job: Option<String>,
    #[serde(default)]
    pub auto_merge: bool,
    #[serde(default)]
    pub merge_method: Option<String>,
    #[serde(default)]
    pub my_review_at: Option<Date>,
    #[serde(default)]
    pub pushed_since_review: Option<Date>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub source_project: Option<String>,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RequestKey {
    pub forge: Forge,
    pub host: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Described {
    pub text: String,
    pub version: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewRequests {
    pub open: bool,
    pub people: Vec<String>,
}

impl ReviewRequests {
    pub fn has(&self, username: &str) -> bool {
        self.people.iter().any(|p| p.eq_ignore_ascii_case(username))
    }
}

impl MergeRequest {
    pub fn kind(&self) -> Forge {
        self.forge
    }

    pub fn key(&self) -> RequestKey {
        RequestKey { forge: self.forge, host: self.host.clone().unwrap_or_default(), id: self.id.clone() }
    }

    pub fn is(&self, key: &RequestKey) -> bool {
        self.id == key.id && self.forge == key.forge && self.host.as_deref().unwrap_or_default() == key.host
    }

    pub fn is_open(&self) -> bool {
        self.state == "opened"
    }

    pub fn cli(&self) -> Cli {
        self.forge.cli().on(self.host.clone())
    }

    pub fn was_re_requested(&self) -> bool {
        (self.requested_at - self.first_requested_at).num_seconds() > 60
    }

    pub fn short_reference(&self) -> String {
        format!("{}{}{}", self.project_name, self.forge.reference_mark(), self.iid)
    }

    pub fn full_reference(&self) -> String {
        format!("{}{}{}", self.project_path, self.forge.reference_mark(), self.iid)
    }

    pub fn reference(&self) -> String {
        format!("{}{}", self.forge.reference_mark(), self.iid)
    }

    pub fn project_url(&self) -> Option<String> {
        let s = &self.web_url;
        let at = s.find("/-/merge_requests/").or_else(|| s.find("/pull/"))?;
        Some(format!("{}/", &s[..at]))
    }

    pub fn project_id(&self) -> String {
        project_id(&self.project_path)
    }

    pub fn merge_status_label(&self) -> Option<&'static str> {
        Some(match self.merge_status.as_deref()? {
            "mergeable" => "Ready to merge",
            "conflict" => "Has conflicts",
            "need_rebase" => "Needs rebase",
            "not_approved" => "Awaiting approval",
            "discussions_not_resolved" => "Unresolved threads",
            "ci_must_pass" | "ci_still_running" => "Waiting on pipeline",
            "draft_status" => "Draft",
            "blocked_status" => "Blocked",
            _ => return None,
        })
    }

    pub fn finished_at(&self) -> Date {
        self.merged_at.or(self.closed_at).unwrap_or(self.updated_at)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileDiff {
    pub old_path: String,
    pub new_path: String,
    pub diff: String,
    pub new_file: bool,
    pub renamed_file: bool,
    pub deleted_file: bool,
    pub too_large: bool,
    #[serde(default)]
    pub missing: bool,
    pub collapsed: bool,
    pub generated_file: bool,
    #[serde(skip)]
    pub lines: Vec<DiffLine>,
    #[serde(skip)]
    pub added: usize,
    #[serde(skip)]
    pub removed: usize,
    #[serde(skip)]
    pub digest: i64,
}

impl FileDiff {
    pub fn id(&self) -> String {
        format!("{}→{}", self.old_path, self.new_path)
    }

    pub fn path(&self) -> &str {
        if self.new_path.is_empty() { &self.old_path } else { &self.new_path }
    }

    pub fn prepared(mut self) -> Self {
        self.lines = DiffLine::parse(&self.diff);
        self.digest = if self.missing { fnv1a("\0missing") } else { fnv1a(&self.diff) };
        self.added = self.lines.iter().filter(|l| l.kind == super::diff::LineKind::Added).count();
        self.removed = self.lines.iter().filter(|l| l.kind == super::diff::LineKind::Removed).count();
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub sha: String,
    pub title: String,
    pub body: String,
    pub author: Person,
    pub authored_at: Date,
    pub added: usize,
    pub removed: usize,
    pub files: Vec<FileDiff>,
    pub files_read: FilesRead,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum FilesRead {
    #[default]
    Whole,
    Capped,
    Failed(String),
    /// Its files haven't been read yet, which isn't the same as having none.
    Waiting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// The first commits are read (GitHub lists oldest first).
    Newest,
    /// The latest commits are read (GitLab lists newest first).
    Oldest,
}

impl Commit {
    pub fn new(sha: String, message: &str, author: Person, authored_at: Date, files: Vec<FileDiff>) -> Self {
        let message = message.trim();
        let (title, body) = message.split_once('\n').unwrap_or((message, ""));
        let (added, removed) = files.iter().fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
        Commit { sha, title: title.trim().to_string(), body: body.trim().to_string(), author, authored_at, added, removed, files, files_read: FilesRead::Whole }
    }

    pub fn set_files(&mut self, files: Vec<FileDiff>) {
        self.added = files.iter().map(|f| f.added).sum();
        self.removed = files.iter().map(|f| f.removed).sum();
        self.files = files;
    }

    pub fn short(&self) -> &str {
        self.sha.get(..7).unwrap_or(&self.sha)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommitMark {
    Viewed,
    Skipped,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommitSet {
    pub commits: Vec<Commit>,
    pub files: std::rc::Rc<Vec<FileDiff>>,
    pub spans: Vec<std::ops::Range<usize>>,
    pub owner: Vec<usize>,
    pub cut: Option<Cut>,
    pub early: bool,
}

impl CommitSet {
    pub fn new(mut commits: Vec<Commit>) -> Self {
        let mut set = CommitSet::default();
        let mut all = Vec::new();
        for (c, commit) in commits.iter_mut().enumerate() {
            let files = std::mem::take(&mut commit.files);
            set.spans.push(all.len()..all.len() + files.len());
            set.owner.extend(std::iter::repeat_n(c, files.len()));
            all.extend(files);
        }
        set.files = std::rc::Rc::new(all);
        set.commits = commits;
        set
    }

    /// How many commits from the first on have been read.
    pub fn read(&self) -> usize {
        self.commits.iter().position(|c| matches!(c.files_read, FilesRead::Waiting)).unwrap_or(self.commits.len())
    }

    /// Whether some commits' files are still to come. Nothing may mark a commit until then.
    pub fn loading(&self) -> bool {
        self.read() < self.commits.len()
    }

    /// Whether a loaded set has a file with no patch to fetch again.
    pub fn incomplete(&self) -> bool {
        !self.loading() && self.files.iter().any(|f| f.missing)
    }

    /// How many commits have a section in the diff.
    pub fn stands(&self) -> usize {
        (self.read() + 1).min(self.commits.len())
    }

    /// Puts these at `read()..`, appending their files.
    pub fn land(&mut self, mut read: Vec<Commit>) {
        let at = self.read();
        read.truncate(self.commits.len().saturating_sub(at));
        if read.is_empty() {
            return;
        }
        let count = read.len();
        let files = std::rc::Rc::make_mut(&mut self.files);
        for (i, mut commit) in read.into_iter().enumerate() {
            let c = at + i;
            let own = std::mem::take(&mut commit.files);
            let start = files.len();
            files.extend(own);
            let len = files.len() - start;
            let span = start..start + len;
            if c < self.spans.len() {
                self.spans[c] = span;
            } else {
                self.spans.push(span);
            }
            self.owner.extend(std::iter::repeat_n(c, len));
            self.commits[c] = commit;
        }
        let end = files.len();
        for span in self.spans.iter_mut().skip(at + count) {
            *span = end..end;
        }
    }
}

pub fn project_id(path: &str) -> String {
    path.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn fnv1a(text: &str) -> i64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash as i64
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DiffRefs {
    pub base_sha: String,
    pub start_sha: String,
    pub head_sha: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Discussion {
    pub id: String,
    pub individual_note: bool,
    pub notes: Vec<Note>,
    #[serde(default)]
    pub node_id: Option<String>,
}

impl Discussion {
    pub fn position(&self) -> Option<&Position> {
        self.notes.first().and_then(|n| n.position.as_ref())
    }

    /// A thread that began as a comment held for a review keeps a name made up here until a list
    /// has it under the forge's own, so nothing can be sent to it.
    pub fn unnamed(&self) -> bool {
        self.id.starts_with("draft-") || self.id.starts_with("pc-")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Position {
    pub new_path: Option<String>,
    pub old_path: Option<String>,
    pub new_line: Option<i64>,
    pub old_line: Option<i64>,
    pub head_sha: Option<String>,
    #[serde(default, deserialize_with = "range_or_none")]
    pub line_range: Option<LineRange>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LineRange {
    pub start: RangeEnd,
    pub end: RangeEnd,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RangeEnd {
    #[serde(default)]
    pub line_code: Option<String>,
    /// "new" for a line on the new side, "old" for one on the old; GitLab leaves it out for an
    /// unchanged line.
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub old_line: Option<i64>,
    #[serde(default)]
    pub new_line: Option<i64>,
}

fn range_or_none<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<LineRange>, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).ok())
}

impl RangeEnd {
    fn old_side(&self) -> bool {
        self.kind.as_deref() == Some("old")
    }

    fn number(&self, old: bool) -> Option<i64> {
        if old { self.old_line.or(self.new_line) } else { self.new_line.or(self.old_line) }
    }
}

impl Position {
    pub fn lines(&self) -> Option<(bool, i64, i64)> {
        let range = self.line_range.as_ref()?;
        let old = range.end.old_side();
        let (first, last) = (range.start.number(old)?, range.end.number(old)?);
        (first != last).then_some((old, first.min(last), first.max(last)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommentRange {
    pub first: DiffLine,
    pub old_side: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: i64,
    pub body: String,
    pub author: Person,
    pub created_at: Date,
    pub system: bool,
    pub resolvable: Option<bool>,
    pub resolved: Option<bool>,
    pub position: Option<Position>,
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub node_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Verdict {
    Comment,
    Approve,
    RequestChanges,
}

impl Verdict {
    pub const ALL: [Verdict; 3] = [Verdict::Comment, Verdict::RequestChanges, Verdict::Approve];

    pub fn title(self) -> &'static str {
        match self {
            Verdict::Comment => "Comment",
            Verdict::Approve => "Approve",
            Verdict::RequestChanges => "Request Changes",
        }
    }

    pub fn event(self) -> &'static str {
        match self {
            Verdict::Comment => "COMMENT",
            Verdict::Approve => "APPROVE",
            Verdict::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewStep {
    Verdict,
    Comments,
    Summary,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    pub verdict: bool,
    pub comments: bool,
    pub summary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopped {
    pub at: ReviewStep,
    pub sent: Sent,
    pub error: String,
}

impl Stopped {
    pub fn whole(error: impl Into<String>) -> Stopped {
        Stopped { at: ReviewStep::Verdict, sent: Sent::default(), error: error.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: i64,
    pub name: String,
    pub stage: String,
    pub status: PipelineStatus,
    pub web_url: String,
    pub started_at: Option<Date>,
    pub finished_at: Option<Date>,
    pub allow_failure: bool,
    pub retryable: bool,
    pub has_log: bool,
    pub project: Option<i64>,
}

impl PipelineStatus {
    pub fn from_gitlab_job(raw: &str) -> Self {
        Self::from_gitlab(&raw.to_uppercase()).unwrap_or(Self::Pending)
    }

    pub fn from_check_run(status: &str, conclusion: Option<&str>) -> Self {
        match (status, conclusion) {
            ("completed", Some("success")) => Self::Success,
            ("completed", Some("cancelled")) => Self::Canceled,
            ("completed", Some("skipped" | "neutral" | "stale")) => Self::Skipped,
            ("completed", _) => Self::Failed,
            ("in_progress", _) => Self::Running,
            _ => Self::Pending,
        }
    }
}

impl Job {
    pub fn active(&self) -> bool {
        matches!(self.status, PipelineStatus::Running | PipelineStatus::Pending)
    }

    pub fn failed_hard(&self) -> bool {
        self.status == PipelineStatus::Failed && !self.allow_failure
    }

    pub fn offers_retry(&self) -> bool {
        self.retryable && matches!(self.status, PipelineStatus::Failed | PipelineStatus::Canceled)
    }

    pub fn offers_run(&self) -> bool {
        self.retryable && self.status == PipelineStatus::Manual
    }

    pub fn seconds(&self, now: Date) -> Option<i64> {
        let start = self.started_at?;
        Some((self.finished_at.unwrap_or(now) - start).num_seconds().max(0))
    }
}

pub fn duration_label(seconds: i64) -> String {
    match seconds {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m {}s", s / 60, s % 60),
        s => format!("{}h {}m", s / 3600, s % 3600 / 60),
    }
}

pub fn by_stage(mut jobs: Vec<Job>) -> Vec<Job> {
    let mut stages: Vec<String> = Vec::new();
    for job in &jobs {
        if !stages.contains(&job.stage) {
            stages.push(job.stage.clone());
        }
    }
    jobs.sort_by_key(|j| stages.iter().position(|s| *s == j.stage));
    jobs
}

#[derive(Clone, Debug, Default)]
pub struct JobLog {
    pub lines: AnsiLog,
    pub cut: bool,
    pub reading: u64,
}

pub const LOG_LINES: usize = 200;

impl JobLog {
    pub fn tail(raw: &[u8], lines: usize) -> JobLog {
        let raw = String::from_utf8_lossy(raw);
        let mut kept: Vec<&str> = Vec::new();
        let mut end = 0;
        for line in raw.split('\n') {
            let line = strip_timestamp(line.strip_suffix('\r').unwrap_or(line));
            let seen = if line.contains('\u{1b}') { Cow::Owned(strip_ansi(line)) } else { Cow::Borrowed(line) };
            let seen = seen.strip_suffix('\r').unwrap_or(&seen);
            // What a carriage return wrote over is gone on a terminal too (GitLab's section
            // markers sit in front of one).
            let seen = seen.rsplit('\r').next().unwrap_or(seen);
            // A section's end marker stands alone on its line.
            if seen.starts_with("section_end:") || seen.starts_with("section_start:") {
                continue;
            }
            kept.push(line);
            if !seen.trim().is_empty() {
                end = kept.len();
            }
        }
        let mut log = AnsiLog::with_max_lines(lines).overwrite_cr(true);
        for (at, line) in kept[..end].iter().enumerate() {
            if at > 0 {
                log.push("\n");
            }
            log.push(line);
        }
        log.finish();
        let cut = log.evicted_lines() > 0;
        static READINGS: AtomicU64 = AtomicU64::new(1);
        JobLog { lines: log, cut, reading: READINGS.fetch_add(1, Ordering::Relaxed) }
    }
}

pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// GitHub starts each line of an Actions log with when it was written.
fn strip_timestamp(line: &str) -> &str {
    match line.split_once(' ') {
        Some((stamp, rest)) if stamp.len() >= 20 && stamp.ends_with('Z') && chrono::DateTime::parse_from_rfc3339(stamp).is_ok() => rest,
        _ => line,
    }
}
