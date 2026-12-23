//! Where review requests come from. Each forge is one "account" in the sidebar's switcher.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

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

    /// "merge request", "pull request".
    pub fn noun(self) -> &'static str {
        match self {
            Forge::Gitlab => "merge request",
            Forge::Github => "pull request",
        }
    }

    pub fn plural_noun(self) -> String {
        format!("{}s", self.noun())
    }

    /// What goes between the project and the number: "web!42", "web#42".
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

    // Everything Mrow asks of a forge. Each maps its own API onto the shared models, so views
    // never know which forge a merge request came from beyond its wording. These block: call
    // them off the UI thread.

    /// Open review requests, and the ones finished since `done_days` ago.
    pub fn queue(self, done_days: i64) -> Result<QueueResult, String> {
        match self {
            Forge::Gitlab => gitlab::queue(done_days),
            Forge::Github => github::queue(done_days),
        }
    }

    /// Every file's diff, with the commits it was taken between (None when they moved mid-load).
    pub fn diffs(self, item: &MergeRequest) -> Result<(Vec<FileDiff>, Option<DiffRefs>), String> {
        match self {
            Forge::Gitlab => gitlab::diffs(item),
            Forge::Github => github::diffs(item),
        }
    }

    /// Open requests in this project with the matching branch on one side.
    pub fn stack_parts(self, item: &MergeRequest, direction: super::stack::Direction, branch: &str) -> Result<Vec<super::stack::Part>, String> {
        match self {
            Forge::Gitlab => gitlab::stack_parts(item, direction, branch),
            Forge::Github => github::stack_parts(item, direction, branch),
        }
    }

    /// The request's commits, oldest first, each with the files it changed, and the end left
    /// unread when there are more than the forge lists. Files already in `cache` aren't read
    /// again; a commit whose files can't be read says so instead of failing the rest. Once `stop`
    /// is set, the files not yet asked for aren't.
    pub fn commits(self, item: &MergeRequest, cache: &Mutex<CommitCache>, stop: &AtomicBool) -> Result<(Vec<Commit>, Option<Cut>), String> {
        let (commits, cut) = match self {
            Forge::Gitlab => gitlab::list_commits(item)?,
            Forge::Github => github::list_commits(item)?,
        };
        let read = |sha: &str| match self {
            Forge::Gitlab => gitlab::files_of_commit(item, sha),
            Forge::Github => github::files_of_commit(item, sha),
        };
        Ok((with_files(commits, cache, stop, read), cut))
    }

    /// Comment threads, oldest first, and whether there's a separate pending review.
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

    /// Whether an error from `approve`, `submit_review` or a merge says the head moved on from the
    /// commit it named.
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

    /// Takes a draft out of draft.
    pub fn mark_ready(self, item: &MergeRequest) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::mark_ready(item),
            Forge::Github => github::mark_ready(item),
        }
    }

    /// Points a merge request at another target branch.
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
    ) -> Result<(), String> {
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

    /// Holds a comment on the whole request; only where `drafts_general_comments`.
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

    // The pipeline: its jobs (GitLab) or the head commit's checks (GitHub).

    /// "pipeline", "checks": what the forge calls the jobs that run on a request.
    pub fn jobs_noun(self) -> &'static str {
        match self {
            Forge::Gitlab => "pipeline",
            Forge::Github => "checks",
        }
    }

    /// The latest pipeline's jobs, or the head commit's check runs, in the order they run.
    pub fn jobs(self, item: &MergeRequest) -> Result<Vec<Job>, String> {
        match self {
            Forge::Gitlab => gitlab::jobs(item),
            Forge::Github => github::jobs(item),
        }
    }

    /// Starts a job again: a retry once it's done, a run when it's manual.
    pub fn retry_job(self, item: &MergeRequest, job: &Job) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::retry_job(item, job),
            Forge::Github => github::retry_job(item, job),
        }
    }

    /// The end of a job's log.
    pub fn job_log(self, item: &MergeRequest, job: &Job) -> Result<JobLog, String> {
        let raw = match self {
            Forge::Gitlab => gitlab::job_log(item, job)?,
            Forge::Github => github::job_log(item, job)?,
        };
        Ok(JobLog::tail(&raw, LOG_LINES))
    }

    // My posted comments, edited or deleted in place.

    /// Replaces the text of a comment of mine. `body` is what I wrote: see `written`.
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

    /// A note's text split into what the app put in front of it (a GitHub review's verdict)
    /// and what I wrote, which is what its editor holds.
    pub fn written(self, thread: &Discussion, note: &Note) -> (String, String) {
        match self {
            Forge::Gitlab => (String::new(), note.body.clone()),
            Forge::Github => github::written(thread, note),
        }
    }

    // Managing a request of my own without opening the forge: who reviews it, bringing its
    // branch up to date, closing it, and its title and description.

    /// What bringing a branch up to date is called: GitLab rebases it, GitHub merges the base in.
    pub fn update_branch_title(self) -> &'static str {
        match self {
            Forge::Gitlab => "Rebase",
            Forge::Github => "Update Branch",
        }
    }

    /// The busy line while it runs.
    pub fn updating_branch(self) -> &'static str {
        match self {
            Forge::Gitlab => "Rebasing…",
            Forge::Github => "Updating the branch…",
        }
    }

    /// The toast once it's done: "Rebased web!42".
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

    /// How it stands on its host right now: whether it's open, and whether anyone is asked.
    pub fn review_requests(self, item: &MergeRequest) -> Result<ReviewRequests, String> {
        match self {
            Forge::Gitlab => gitlab::review_requests(item),
            Forge::Github => github::review_requests(item),
        }
    }

    /// The request's description on its host right now.
    pub fn description(self, item: &MergeRequest) -> Result<Described, String> {
        match self {
            Forge::Gitlab => gitlab::description(item),
            Forge::Github => github::description(item),
        }
    }

    /// People who can review in the request's project, matching `query` (blank for the first 100).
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

    /// Asks a reviewer for another look: a fresh request, notification and all.
    pub fn ask_again(self, item: &MergeRequest, reviewer: &Reviewer) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::ask_again(item, reviewer),
            Forge::Github => github::ask_again(item, reviewer),
        }
    }

    /// Brings the source branch up to date with the target, and waits (a while) until it has.
    pub fn update_branch(self, item: &MergeRequest) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::rebase(item),
            Forge::Github => github::update_branch(item),
        }
    }

    /// Closes it without merging, or reopens it.
    pub fn set_open(self, item: &MergeRequest, open: bool) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::set_open(item, open),
            Forge::Github => github::set_open(item, open),
        }
    }

    /// Changes the title, the description, or both; None leaves one as it is. Given the `version`
    /// they were read at, the host refuses when either has changed since (`edit_overtaken`).
    pub fn edit(self, item: &MergeRequest, title: Option<&str>, description: Option<&str>, version: Option<i64>) -> Result<(), String> {
        match self {
            Forge::Gitlab => gitlab::edit(item, title, description, version),
            Forge::Github => github::edit(item, title, description),
        }
    }

    /// Whether an error from `edit` says someone else saved after the version it named.
    pub fn edit_overtaken(self, error: &str) -> bool {
        self == Forge::Gitlab && gitlab::head_moved(error)
    }

    // A file as it stands at a commit, for the unchanged lines a diff leaves out.

    /// The text of `path` at commit `sha`, in the merge request's project. A binary file is an error.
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

    /// What the forge's CLI is given, after `api`, for the bytes of `path` as it stands at `rev`
    /// in `project` (its path: "group/project", "owner/repo").
    pub fn file_args(self, project: &str, path: &str, rev: &str) -> Vec<String> {
        match self {
            Forge::Gitlab => gitlab::file_args(&super::models::project_id(project), path, rev, true),
            Forge::Github => github::file_args(project, path, rev),
        }
    }

    /// The bytes of `path` at `rev` in `project`, whatever they are: one side of a changed
    /// picture. None when there are more than `cap` of them, which stops the CLI there.
    pub fn file_bytes(self, cli: &Cli, project: &str, path: &str, rev: &str, cap: usize) -> Result<Option<Vec<u8>>, String> {
        cli.api_up_to(&self.file_args(project, path, rev), cap)
    }

    /// Whether a comment can go on a line the diff leaves out, once it's shown. GitHub takes
    /// comments only on lines in the diff's hunks.
    pub fn comments_outside_diff(self) -> bool {
        self == Forge::Gitlab
    }
}

/// Percent-encodes a file's path for a REST URL, keeping its slashes when `slashes`.
pub fn encode_path(path: &str, slashes: bool) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            b'/' if slashes => "/".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// One forge's review queue, as fetched.
#[derive(Clone, Debug)]
pub struct QueueResult {
    /// The host Settings named when it was fetched, blank for the CLI's default.
    pub setting: String,
    pub me: Person,
    pub open: Vec<MergeRequest>,
    pub done: Vec<MergeRequest>,
    /// The open ones I wrote.
    pub mine: Vec<MergeRequest>,
    /// Why `mine` is empty, when asking for it failed. The reviews still load.
    pub mine_error: Option<String>,
}

// MARK: Commits

/// How many commits' files are read at once.
const COMMITS_AT_ONCE: usize = 6;

/// How many files the cache holds before the commits put in first go.
const CACHED_FILES: usize = 5000;

/// Commits' files by sha. A commit's diff never changes, so after a push only the new commits'
/// files are read.
#[derive(Default)]
pub struct CommitCache {
    files: HashMap<String, (Vec<FileDiff>, bool)>,
    /// The shas in the order they came, the oldest first out.
    order: VecDeque<String>,
    held: usize,
}

impl CommitCache {
    /// A commit's files, and whether they were cut short.
    pub fn get(&self, sha: &str) -> Option<(Vec<FileDiff>, bool)> {
        self.files.get(sha).cloned()
    }

    pub fn put(&mut self, sha: &str, files: &[FileDiff], capped: bool) {
        if self.files.contains_key(sha) {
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

/// Gives each commit its files: from `cache` when they're there, from `read` otherwise, a few
/// at a time. What `read` brings goes into the cache; a commit it fails on keeps the message.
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

fn give(commit: &mut Commit, got: Result<(Vec<FileDiff>, bool), String>) {
    match got {
        Ok((files, capped)) => {
            commit.set_files(files);
            commit.files_read = if capped { FilesRead::Capped } else { FilesRead::Whole };
        }
        Err(e) => commit.files_read = FilesRead::Failed(e),
    }
}
