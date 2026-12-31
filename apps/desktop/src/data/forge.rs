use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::cli::{Cli, parallel_map};
use super::models::{
    CommentRange, Commit, Cut, Described, DiffRefs, Discussion, FileDiff, FilesRead, Job, JobLog, LOG_LINES, MergeRequest, Note, Person, ReviewRequests,
    Reviewer, Stopped, Verdict,
};
use super::{github, gitlab};
use crate::data::diff::DiffLine;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Forge {
    #[default]
    Gitlab,
    Github,
}

impl Forge {
    pub const ALL: [Forge; 2] = [Forge::Gitlab, Forge::Github];

    pub fn from_raw(raw: &str) -> Option<Forge> {
        match raw {
            "gitlab" => Some(Forge::Gitlab),
            "github" => Some(Forge::Github),
            _ => None,
        }
    }

    pub fn of_request(id: &str) -> Option<Forge> {
        if let Some(number) = id.strip_prefix("gid://gitlab/MergeRequest/")
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
        {
            return Some(Forge::Gitlab);
        }
        if let Some(rest) = id.strip_prefix("PR_")
            && !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Some(Forge::Github);
        }
        // 011:PullRequest is 15 bytes: 20 base64 chars, so this header ends on a block boundary and
        // the type length stays 011 for every database id.
        let rest = id.strip_prefix("MDExOlB1bGxSZXF1ZXN0")?;
        (!rest.is_empty()).then_some(Forge::Github)
    }

    pub fn raw(self) -> &'static str {
        match self {
            Forge::Gitlab => "gitlab",
            Forge::Github => "github",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Forge::Gitlab => "GitLab",
            Forge::Github => "GitHub",
        }
    }

    pub fn noun(self) -> &'static str {
        match self {
            Forge::Gitlab => "merge request",
            Forge::Github => "pull request",
        }
    }

    pub fn plural_noun(self) -> String {
        format!("{}s", self.noun())
    }

    pub fn reference_mark(self) -> &'static str {
        match self {
            Forge::Gitlab => "!",
            Forge::Github => "#",
        }
    }

    pub fn monogram(self) -> &'static str {
        match self {
            Forge::Gitlab => "GL",
            Forge::Github => "GH",
        }
    }

    /// Whether a review in progress can hold a comment on the whole request. GitHub's can't:
    /// there, that's what the summary is for.
    pub fn drafts_general_comments(self) -> bool {
        self == Forge::Gitlab
    }

    pub fn draft_reply_limit(self, thread: &Discussion) -> Option<&'static str> {
        match self {
            Forge::Github if !thread.id.starts_with("rc-") => Some("GitHub can’t hold replies to conversation comments in a review."),
            Forge::Github if thread.node_id.is_none() => Some("GitHub didn’t say which thread this is. Refresh to add a reply to your review."),
            _ => None,
        }
    }

    pub fn cli(self) -> Cli {
        match self {
            Forge::Gitlab => Cli::glab(),
            Forge::Github => Cli::gh(),
        }
    }

    pub fn default_host(self) -> &'static str {
        match self {
            Forge::Gitlab => "gitlab.com",
            Forge::Github => "github.com",
        }
    }

    pub fn queue(self, done_days: i64) -> Result<QueueResult, String> {
        match self {
            Forge::Gitlab => gitlab::queue(done_days),
            Forge::Github => github::queue(done_days),
        }
    }

    pub fn diffs(self, item: &MergeRequest, disk: Option<&super::cache::Disk>) -> Result<(Vec<FileDiff>, Option<DiffRefs>), String> {
        match self {
            Forge::Gitlab => gitlab::diffs(item, disk),
            Forge::Github => github::diffs(item, disk),
        }
    }

    pub fn stack_parts(self, item: &MergeRequest, direction: super::stack::Direction, branch: &str) -> Result<Vec<super::stack::Part>, String> {
        match self {
            Forge::Gitlab => gitlab::stack_parts(item, direction, branch),
            Forge::Github => github::stack_parts(item, direction, branch),
        }
    }

    pub fn commits(self, item: &MergeRequest, cache: &Mutex<CommitCache>, stop: &AtomicBool, early: bool, tell: &(dyn Fn(CommitsRead) + Sync)) {
        let listed = match self {
            Forge::Gitlab => gitlab::list_commits(item),
            Forge::Github => github::list_commits(item),
        };
        let (commits, cut) = match listed {
            Ok(listed) => listed,
            Err(e) => {
                tell(CommitsRead::Failed(e));
                return;
            }
        };
        let read = |sha: &str| match self {
            Forge::Gitlab => gitlab::files_of_commit(item, sha),
            Forge::Github => github::files_of_commit(item, sha),
        };
        if early {
            read_commits(commits, cut, cache, stop, read, tell);
        } else {
            tell(CommitsRead::List(with_files(commits, cache, stop, read), cut));
        }
    }

    pub fn discussions(self, item: &MergeRequest) -> Result<(Vec<Discussion>, bool), String> {
        match self {
            Forge::Gitlab => gitlab::discussions(item).map(|threads| (threads, false)),
            Forge::Github => github::discussions(item),
        }
    }

    /// Approves the commit `sha`, the head the reviewer read. There's no approving without one:
    /// the forge would take it for whatever the head is by then.
    pub fn approve(self, item: &MergeRequest, sha: &str) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::approve(item, sha),
            Forge::Github => github::approve(item, sha),
        }
    }

    pub fn head_moved(self, error: &str) -> bool {
        match self {
            Forge::Gitlab => gitlab::head_moved(error),
            Forge::Github => github::head_moved(error),
        }
    }

    /// Whether an error from `submit_review` says my pending review is on a commit other than
    /// the one I'm approving, so the approval wasn't sent (GitHub alone: see its `submit_review`).
    pub fn pending_elsewhere(self, error: &str) -> bool {
        self == Forge::Github && error == github::PENDING_ELSEWHERE
    }

    pub fn unapprove(self, item: &MergeRequest) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::unapprove(item),
            Forge::Github => github::unapprove(item),
        }
    }

    /// Merges the commit `sha`, and nothing pushed since: the forge refuses when it isn't the head.
    pub fn merge(self, item: &MergeRequest, sha: &str) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::merge(item, sha),
            Forge::Github => github::merge(item, sha),
        }
    }

    /// What auto-merge does once it's on, and what a later push does to it.
    pub fn merges_by_itself(self) -> &'static str {
        match self {
            Forge::Gitlab => "GitLab merges it by itself once everything passes. A new push turns that off.",
            Forge::Github => "GitHub merges it by itself once everything passes, with any commits pushed by then.",
        }
    }

    /// Has the forge merge it by itself once everything passes; with none, stops that. It's only
    /// turned on while the head is `at`. After that GitHub goes on with what's pushed by anyone who
    /// can write to the repository; GitLab turns it off at the next push.
    pub fn set_auto_merge(self, item: &MergeRequest, at: Option<&str>) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::set_auto_merge(item, at),
            Forge::Github => github::set_auto_merge(item, at),
        }
    }

    pub fn mark_ready(self, item: &MergeRequest) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::mark_ready(item),
            Forge::Github => github::mark_ready(item),
        }
    }

    pub fn retarget(self, item: &MergeRequest, branch: &str) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::retarget(item, branch),
            Forge::Github => github::retarget(item, branch),
        }
    }

    pub fn comment(self, item: &MergeRequest, body: &str) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::comment(item, body),
            Forge::Github => github::comment(item, body),
        }
    }

    pub fn comment_on_line(
        self,
        item: &MergeRequest,
        file: &FileDiff,
        line: &DiffLine,
        from: Option<&CommentRange>,
        refs: &DiffRefs,
        body: &str,
    ) -> LineCommentAnswer {
        match self {
            Forge::Gitlab => gitlab::comment_on_line(item, file, line, from, refs, body),
            Forge::Github => github::comment_on_line(item, file, line, from, refs, body),
        }
    }

    pub fn reply(self, item: &MergeRequest, thread: &Discussion, body: &str) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::reply(item, thread, body),
            Forge::Github => github::reply(item, thread, body),
        }
    }

    pub fn set_resolved(self, item: &MergeRequest, thread: &Discussion, resolved: bool) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::set_resolved(item, thread, resolved),
            Forge::Github => github::set_resolved(item, thread, resolved),
        }
    }

    // A review in progress: comments held on the forge (so they outlast a relaunch and show on
    // the web) until it's submitted with a verdict.

    pub fn draft_comment(self, item: &MergeRequest, body: &str) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::draft_comment(item, body),
            Forge::Github => Err("GitHub can’t hold a comment on the whole pull request in a review. Write it in the review’s summary.".into()),
        }
    }

    pub fn draft_reply(self, item: &MergeRequest, thread: &Discussion, body: &str) -> Result<(i64, Option<String>), String> {
        if let Some(why) = self.draft_reply_limit(thread) {
            return Err(why.into());
        }
        match self {
            Forge::Gitlab => gitlab::draft_reply(item, thread, body).map(|id| (id, None)),
            Forge::Github => github::draft_reply(item, thread, body).map(|(id, node)| (id, Some(node))),
        }
    }

    pub fn draft_on_line(
        self,
        item: &MergeRequest,
        file: &FileDiff,
        line: &DiffLine,
        from: Option<&CommentRange>,
        refs: &DiffRefs,
        body: &str,
    ) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::draft_on_line(item, file, line, from, refs, body),
            Forge::Github => github::draft_on_line(item, file, line, from, refs, body),
        }
    }

    pub fn edit_draft(self, item: &MergeRequest, note: &Note, body: &str) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::edit_draft(item, note, body),
            Forge::Github => github::edit_draft(item, note, body),
        }
    }

    pub fn delete_draft(self, item: &MergeRequest, note: &Note) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::delete_draft(item, note),
            Forge::Github => github::delete_draft(item, note),
        }
    }

    /// Posts the held comments and the summary (when there is one) with the verdict. An approval
    /// is for the commit `sha`, and isn't sent without one; the other verdicts name none. One
    /// that stops partway says what was already out (`Stopped`): GitHub takes a review whole.
    pub fn submit_review(self, item: &MergeRequest, verdict: Verdict, body: &str, sha: Option<&str>) -> Result<(), Stopped> {
        if verdict == Verdict::Approve && sha.is_none() {
            return Err(Stopped::whole(super::store::NOT_LOADED));
        }
        match self {
            Forge::Gitlab => gitlab::submit_review(item, verdict, body, sha),
            Forge::Github => github::submit_review(item, verdict, body, sha).map_err(Stopped::whole),
        }
    }

    pub fn jobs_noun(self) -> &'static str {
        match self {
            Forge::Gitlab => "pipeline",
            Forge::Github => "checks",
        }
    }

    pub fn jobs(self, item: &MergeRequest) -> Result<Vec<Job>, String> {
        match self {
            Forge::Gitlab => gitlab::jobs(item),
            Forge::Github => github::jobs(item),
        }
    }

    pub fn retry_job(self, item: &MergeRequest, job: &Job) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::retry_job(item, job),
            Forge::Github => github::retry_job(item, job),
        }
    }

    pub fn job_log(self, item: &MergeRequest, job: &Job) -> Result<JobLog, String> {
        let raw = match self {
            Forge::Gitlab => gitlab::job_log(item, job)?,
            Forge::Github => github::job_log(item, job)?,
        };
        Ok(JobLog::tail(&raw, LOG_LINES))
    }

    pub fn edit_note(self, item: &MergeRequest, thread: &Discussion, note: &Note, body: &str) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::edit_note(item, note, body),
            Forge::Github => github::edit_note(item, thread, note, body),
        }
    }

    pub fn delete_note(self, item: &MergeRequest, thread: &Discussion, note: &Note) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::delete_note(item, note),
            Forge::Github => github::delete_note(item, thread, note),
        }
    }

    /// Whether a comment of mine can be deleted. A GitHub review's summary can only be edited.
    pub fn deletes_note(self, thread: &Discussion) -> bool {
        match self {
            Forge::Gitlab => true,
            Forge::Github => github::deletes_note(thread),
        }
    }

    pub fn written(self, thread: &Discussion, note: &Note) -> (String, String) {
        match self {
            Forge::Gitlab => (String::new(), note.body.clone()),
            Forge::Github => github::written(thread, note),
        }
    }

    /// What bringing a branch up to date is called: GitLab rebases it, GitHub merges the base in.
    pub fn update_branch_title(self) -> &'static str {
        match self {
            Forge::Gitlab => "Rebase",
            Forge::Github => "Update Branch",
        }
    }

    pub fn updating_branch(self) -> &'static str {
        match self {
            Forge::Gitlab => "Rebasing…",
            Forge::Github => "Updating the branch…",
        }
    }

    pub fn updated_branch(self) -> &'static str {
        match self {
            Forge::Gitlab => "Rebased",
            Forge::Github => "Updated the branch of",
        }
    }

    /// Whether a reviewer who already reviewed can be taken off. GitHub keeps everyone who
    /// reviewed on the list; only a pending request can be withdrawn.
    pub fn removes_reviewed(self) -> bool {
        self == Forge::Gitlab
    }

    pub fn review_requests(self, item: &MergeRequest) -> Result<ReviewRequests, String> {
        match self {
            Forge::Gitlab => gitlab::review_requests(item),
            Forge::Github => github::review_requests(item),
        }
    }

    pub fn description(self, item: &MergeRequest) -> Result<Described, String> {
        match self {
            Forge::Gitlab => gitlab::description(item),
            Forge::Github => github::description(item),
        }
    }

    pub fn find_people(self, item: &MergeRequest, query: &str) -> Result<Vec<Person>, String> {
        match self {
            Forge::Gitlab => gitlab::find_people(item, query),
            Forge::Github => github::find_people(item, query),
        }
    }

    pub fn add_reviewer(self, item: &MergeRequest, username: &str) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::add_reviewer(item, username),
            Forge::Github => github::add_reviewer(item, username),
        }
    }

    pub fn remove_reviewer(self, item: &MergeRequest, reviewer: &Reviewer) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::remove_reviewer(item, reviewer),
            Forge::Github => github::remove_reviewer(item, reviewer),
        }
    }

    pub fn ask_again(self, item: &MergeRequest, reviewer: &Reviewer) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::ask_again(item, reviewer),
            Forge::Github => github::ask_again(item, reviewer),
        }
    }

    pub fn update_branch(self, item: &MergeRequest) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::rebase(item),
            Forge::Github => github::update_branch(item),
        }
    }

    pub fn set_open(self, item: &MergeRequest, open: bool) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::set_open(item, open),
            Forge::Github => github::set_open(item, open),
        }
    }

    pub fn edit(self, item: &MergeRequest, title: Option<&str>, description: Option<&str>, version: Option<i64>) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::edit(item, title, description, version),
            Forge::Github => github::edit(item, title, description),
        }
    }

    pub fn edit_overtaken(self, error: &str) -> bool {
        self == Forge::Gitlab && gitlab::head_moved(error)
    }

    pub fn file_at(self, item: &MergeRequest, path: &str, sha: &str) -> Result<String, String> {
        let raw = match self {
            Forge::Gitlab => gitlab::file_at(item, path, sha),
            Forge::Github => github::file_at(item, path, sha),
        }?;
        if raw.contains(&0) {
            return Err("It’s a binary file.".into());
        }
        String::from_utf8(raw).map_err(|_| "It isn’t text.".into())
    }

    pub fn file_args(self, project: &str, path: &str, rev: &str) -> Vec<String> {
        match self {
            Forge::Gitlab => gitlab::file_args(&super::models::project_id(project), path, rev, true),
            Forge::Github => github::file_args(project, path, rev),
        }
    }

    pub fn file_bytes(self, cli: &Cli, project: &str, path: &str, rev: &str, cap: usize) -> Result<Option<Vec<u8>>, String> {
        cli.api_up_to(&self.file_args(project, path, rev), cap)
    }

    /// Whether a comment can go on a line the diff leaves out, once it's shown. GitHub takes
    /// comments only on lines in the diff's hunks.
    pub fn comments_outside_diff(self) -> bool {
        self == Forge::Gitlab
    }
}

pub(super) type LineCommentAnswer = Result<Option<Discussion>, String>;

pub(super) fn same_field(a: &Value, b: &Value, path: &[&str]) -> bool {
    path.split_first().map_or(a == b, |(k, rest)| same_field(a.get(*k).unwrap_or(&Value::Null), b.get(*k).unwrap_or(&Value::Null), rest))
}

pub fn encode_path(path: &str, slashes: bool) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            b'/' if slashes => "/".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct QueueResult {
    pub setting: String,
    pub me: Person,
    pub open: Vec<MergeRequest>,
    pub done: Vec<MergeRequest>,
    pub mine: Vec<MergeRequest>,
    pub mine_error: Option<String>,
}

const COMMITS_AT_ONCE: usize = 6;

const CACHED_FILES: usize = 5000;

pub enum CommitsRead {
    List(Vec<Commit>, Option<Cut>),
    Files(Vec<Commit>),
    Failed(String),
}

#[derive(Default)]
pub struct CommitCache {
    files: HashMap<String, (Vec<FileDiff>, bool)>,
    order: VecDeque<String>,
    held: usize,
}

impl CommitCache {
    pub fn get(&self, sha: &str) -> Option<(Vec<FileDiff>, bool)> {
        self.files.get(sha).cloned()
    }

    pub fn put(&mut self, sha: &str, files: &[FileDiff], capped: bool) {
        if files.iter().any(|f| f.missing) || self.files.contains_key(sha) {
            return;
        }
        self.held += files.len();
        self.files.insert(sha.to_string(), (files.to_vec(), capped));
        self.order.push_back(sha.to_string());
        while self.held > CACHED_FILES && self.order.len() > 1 {
            let Some(old) = self.order.pop_front() else { break };
            if let Some((gone, _)) = self.files.remove(&old) {
                self.held -= gone.len();
            }
        }
    }
}

pub fn with_files(
    mut commits: Vec<Commit>,
    cache: &Mutex<CommitCache>,
    stop: &AtomicBool,
    read: impl Fn(&str) -> Result<(Vec<FileDiff>, bool), String> + Sync,
) -> Vec<Commit> {
    let mut missing = Vec::new();
    for (i, commit) in commits.iter_mut().enumerate() {
        match cache.lock().unwrap().get(&commit.sha) {
            Some((files, capped)) => give(commit, Ok((files, capped))),
            None => missing.push(i),
        }
    }
    let shas: Vec<String> = missing.iter().map(|&i| commits[i].sha.clone()).collect();
    let read = parallel_map(&shas, COMMITS_AT_ONCE, |sha| {
        if stop.load(Ordering::Relaxed) {
            return Err("Stopped.".to_string());
        }
        let got = read(sha);
        if let Ok((files, capped)) = &got {
            cache.lock().unwrap().put(sha, files, *capped);
        }
        got
    });
    for (i, got) in missing.into_iter().zip(read) {
        give(&mut commits[i], got);
    }
    commits
}

pub fn read_commits(
    mut commits: Vec<Commit>,
    cut: Option<Cut>,
    cache: &Mutex<CommitCache>,
    stop: &AtomicBool,
    read: impl Fn(&str) -> Result<(Vec<FileDiff>, bool), String> + Sync,
    tell: &(dyn Fn(CommitsRead) + Sync),
) {
    let mut with_files = 0usize;
    let mut hole = false;
    let mut cached_later: Vec<Option<(Vec<FileDiff>, bool)>> = Vec::with_capacity(commits.len());
    for commit in &mut commits {
        let hit = cache.lock().unwrap().get(&commit.sha);
        if !hole && let Some((files, capped)) = hit {
            give(commit, Ok((files, capped)));
            with_files += 1;
            cached_later.push(None);
        } else {
            hole = true;
            commit.set_files(Vec::new());
            commit.files_read = FilesRead::Waiting;
            cached_later.push(hit);
        }
    }
    let unread = commits[with_files..].to_vec();
    let cached_later = cached_later.split_off(with_files);
    tell(CommitsRead::List(commits, cut));
    if unread.is_empty() {
        return;
    }
    let total = unread.len();
    let uncached: Vec<usize> = cached_later.iter().enumerate().filter_map(|(i, hit)| hit.is_none().then_some(i)).collect();
    let state = Mutex::new(Progress { slots: (0..total).map(|_| None).collect(), next: 0, told: with_files });
    {
        let mut progress = state.lock().unwrap();
        for (i, hit) in cached_later.into_iter().enumerate() {
            if let Some((files, capped)) = hit {
                let mut commit = unread[i].clone();
                give(&mut commit, Ok((files, capped)));
                progress.slots[i] = Some(commit);
            }
        }
        tell_ready(&mut progress, total, tell);
    }
    parallel_map(&uncached, COMMITS_AT_ONCE, |&i| {
        let sha = &unread[i].sha;
        let got = if stop.load(Ordering::Relaxed) {
            Err("Stopped.".to_string())
        } else {
            let got = read(sha);
            if let Ok((files, capped)) = &got {
                cache.lock().unwrap().put(sha, files, *capped);
            }
            got
        };
        let mut commit = unread[i].clone();
        give(&mut commit, got);
        let mut progress = state.lock().unwrap();
        progress.slots[i] = Some(commit);
        tell_ready(&mut progress, total, tell);
    });
}

struct Progress {
    slots: Vec<Option<Commit>>,
    next: usize,
    told: usize,
}

/// Each telling lays the whole diff out again, so a run in the middle waits until it is several times what is shown already.
fn tell_ready(progress: &mut Progress, total: usize, tell: &(dyn Fn(CommitsRead) + Sync)) {
    let mut run = 0;
    while progress.next + run < total && progress.slots[progress.next + run].is_some() {
        run += 1;
    }
    if run == 0 {
        return;
    }
    if progress.told != 0 && progress.next + run != total && run < COMMITS_AT_ONCE.max(3 * progress.told) {
        return;
    }
    let run: Vec<Commit> = progress.slots[progress.next..progress.next + run].iter_mut().map(|slot| slot.take().expect("filled")).collect();
    progress.next += run.len();
    progress.told += run.len();
    tell(CommitsRead::Files(run));
}

fn give(commit: &mut Commit, got: Result<(Vec<FileDiff>, bool), String>) {
    match got {
        Ok((files, capped)) => {
            commit.set_files(files);
            commit.files_read = if capped { FilesRead::Capped } else { FilesRead::Whole };
        }
        Err(e) => commit.files_read = FilesRead::Failed(e),
    }
}
