//! GitLab through `glab`: one GraphQL query for the queue, REST for diffs, threads and actions.

use serde::Deserialize;
use serde_json::{Value, json};

use super::cli::{Cli, paged_rest, pages, parallel};
use super::diff::{DiffLine, LineKind};
use super::forge::{Forge, QueueResult};
use super::models::*;
use super::stack::{Direction, Part};

const MR_FIELDS: &str = "
    id iid title webUrl createdAt updatedAt mergedAt closedAt state draft
    sourceBranch targetBranch diffHeadSha detailedMergeStatus userNotesCount description
    project { fullPath name repository { rootRef } }
    sourceProject { fullPath name }
    author { username name avatarUrl }
    reviewers { nodes { username name avatarUrl mergeRequestInteraction { reviewState approved } } }
    approvedBy { nodes { username } }
    diffStatsSummary { additions deletions fileCount }
    headPipeline { status }
    labels { nodes { title color textColor } }
    notes(filter: ONLY_ACTIVITY, last: 100) {
      pageInfo { hasPreviousPage startCursor }
      nodes { body createdAt author { username name avatarUrl } }
    }";

/// What only matters on my own merge requests: how many threads are open, and which job failed.
const MINE_FIELDS: &str = "
    resolvableDiscussionsCount resolvedDiscussionsCount autoMergeEnabled
    headPipeline { jobs(statuses: FAILED, first: 3) { nodes { name } } }";

/// The fields of `MR_FIELDS` the queue can do without, each with the words that ask for it: what
/// 0.7.0 added, which no release before it needed. GitLab's source has had `diffHeadSha` since
/// 11.0 and `rootRef` since 12.0, older than the rest of the query, but a schema without one
/// would reject the whole query and with it the queue. Without them `head_sha` and
/// `default_branch` are unknown, which the app already takes as "can't tell".
const OPTIONAL: &[(&str, &str)] = &[("diffHeadSha", " diffHeadSha"), ("rootRef", " repository { rootRef }")];

/// The queue's query: the merge requests I'm asked to review, or (`mine`) the ones I wrote,
/// without the optional fields the host is `lacking`.
fn queue_query(mine: bool, lacking: &[&str]) -> String {
    let (list, extra) = if mine { ("authoredMergeRequests", MINE_FIELDS) } else { ("reviewRequestedMergeRequests", "") };
    let fields = OPTIONAL.iter().filter(|(field, _)| lacking.contains(field)).fold(MR_FIELDS.to_string(), |fields, (_, asks)| fields.replace(asks, ""));
    format!(
        "query($state: MergeRequestState!, $after: String, $updatedAfter: Time) {{
      currentUser {{
        username name
        list: {list}(
          state: $state, first: 40, after: $after, updatedAfter: $updatedAfter, sort: UPDATED_DESC
        ) {{
          pageInfo {{ hasNextPage endCursor }}
          nodes {{ {fields} {extra} }}
        }}
      }}
    }}"
    )
}

/// Older activity for one merge request, when its newest 100 notes didn't include my request.
const MORE_NOTES: &str = "query($path: ID!, $iid: String!, $before: String) {
      project(fullPath: $path) {
        mergeRequest(iid: $iid) {
          notes(filter: ONLY_ACTIVITY, last: 100, before: $before) {
            pageInfo { hasPreviousPage startCursor }
            nodes { body createdAt author { username name avatarUrl } }
          }
        }
      }
    }";

// MARK: GraphQL payloads

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: Option<bool>,
    end_cursor: Option<String>,
    has_previous_page: Option<bool>,
    start_cursor: Option<String>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Connection<T> {
    page_info: Option<PageInfo>,
    nodes: Vec<T>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Author {
    username: String,
    name: String,
    avatar_url: Option<String>,
}

impl Author {
    fn person(&self) -> Person {
        Person { username: self.username.clone(), name: self.name.clone(), avatar_url: self.avatar_url.clone() }
    }
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ActivityNote {
    pub body: String,
    pub created_at: Date,
    author: Option<Author>,
}

impl ActivityNote {
    #[cfg(test)]
    pub fn new(body: &str, created_at: Date) -> Self {
        ActivityNote { body: body.into(), created_at, author: None }
    }

    #[cfg(test)]
    pub fn by(body: &str, created_at: Date, username: &str) -> Self {
        ActivityNote { body: body.into(), created_at, author: Some(Author { username: username.into(), name: username.into(), avatar_url: None }) }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueuePayload {
    current_user: Option<QueueUser>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueueUser {
    username: String,
    name: String,
    list: Connection<MrNode>,
}

#[derive(Deserialize)]
struct NotesPayload {
    project: Option<NotesProject>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NotesProject {
    merge_request: Option<NotesMr>,
}
#[derive(Deserialize)]
struct NotesMr {
    notes: Connection<ActivityNote>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct MrNode {
    id: String,
    iid: String,
    title: String,
    web_url: String,
    created_at: Date,
    updated_at: Date,
    merged_at: Option<Date>,
    closed_at: Option<Date>,
    state: String,
    draft: bool,
    source_branch: String,
    target_branch: String,
    diff_head_sha: Option<String>,
    detailed_merge_status: Option<String>,
    user_notes_count: Option<i64>,
    description: Option<String>,
    project: ProjectNode,
    source_project: Option<ProjectNode>,
    author: Option<Author>,
    reviewers: Connection<ReviewerNode>,
    approved_by: Option<Connection<Username>>,
    diff_stats_summary: Option<DiffStats>,
    head_pipeline: Option<Pipeline>,
    labels: Option<Connection<LabelNode>>,
    notes: Connection<ActivityNote>,
    resolvable_discussions_count: Option<i64>,
    resolved_discussions_count: Option<i64>,
    auto_merge_enabled: Option<bool>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ProjectNode {
    full_path: String,
    name: String,
    repository: Option<Repository>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Repository {
    root_ref: Option<String>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ReviewerNode {
    username: String,
    name: String,
    avatar_url: Option<String>,
    merge_request_interaction: Option<Interaction>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Interaction {
    review_state: Option<String>,
    approved: Option<bool>,
}

#[derive(Deserialize, Clone)]
struct Username {
    username: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DiffStats {
    additions: i64,
    deletions: i64,
    file_count: i64,
}

#[derive(Deserialize, Clone)]
struct Pipeline {
    status: String,
    jobs: Option<Connection<JobNode>>,
}

#[derive(Deserialize, Clone)]
struct JobNode {
    name: Option<String>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct LabelNode {
    title: String,
    color: String,
    text_color: String,
}

fn cli() -> Cli {
    Cli::glab()
}

// MARK: Queue

pub fn queue(done_days: i64) -> Result<QueueResult, String> {
    let since = chrono::Utc::now() - chrono::Duration::days(done_days);
    // Read once: every fetch asks the same host, and each request records it.
    let host = cli().host();
    let on = cli().on(Some(host.clone()));
    let (a, b, c, d) = (on.clone(), on.clone(), on.clone(), on.clone());
    let mut pages = parallel(vec![
        Box::new(move || fetch(&a, "opened", None, 5, false)),
        Box::new(move || fetch(&b, "merged", Some(since), 2, false)),
        Box::new(move || fetch(&c, "closed", Some(since), 1, false)),
        Box::new(move || fetch(&d, "opened", None, 3, true)),
    ]);
    let authored = pages.pop().unwrap();
    let closed = pages.pop().unwrap()?;
    let merged = pages.pop().unwrap()?;
    let opened = pages.pop().unwrap()?;
    let me = opened.0.ok_or("glab isn’t signed in.")?;

    let all: Vec<MrNode> = opened.1.iter().chain(&merged.1).chain(&closed.1).cloned().collect();
    let extra = fetch_missing_request_notes(&on, &all, &me.username);
    let build_all = |nodes: &[MrNode]| -> Vec<MergeRequest> {
        nodes.iter().map(|n| build(n, &me.username, extra.get(&n.id).map(Vec::as_slice).unwrap_or(&[]), &host)).collect()
    };
    let open = build_all(&opened.1);
    let mut done = build_all(&merged.1);
    done.extend(build_all(&closed.1));
    // My own are a second ask: if it fails, the reviews above still show.
    let (mine, mine_error) = match authored {
        Ok(found) => (found.1.iter().map(|n| build(n, &me.username, &[], &host)).collect(), None),
        Err(e) => (vec![], Some(e)),
    };
    Ok(QueueResult { setting: host, me, open, done, mine, mine_error })
}

fn fetch(cli: &Cli, state: &str, since: Option<Date>, pages: usize, mine: bool) -> Result<(Option<Person>, Vec<MrNode>), String> {
    let mut user = None;
    let mut nodes = Vec::new();
    let mut cursor: Option<String> = None;
    let optional: Vec<&str> = OPTIONAL.iter().map(|(field, _)| *field).collect();
    for _ in 0..pages {
        let payload: QueuePayload = cli.graphql_sparing(
            &optional,
            |lacking| queue_query(mine, lacking),
            &[
                ("state", Some(state.to_string())),
                ("after", cursor.clone()),
                ("updatedAfter", since.map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))),
            ],
            &[],
        )?;
        let Some(u) = payload.current_user else { break };
        user = Some(Person::new(&u.username, &u.name));
        let conn = u.list;
        nodes.extend(conn.nodes);
        let info = conn.page_info.unwrap_or_default();
        match (info.has_next_page, info.end_cursor) {
            (Some(true), Some(next)) => cursor = Some(next),
            _ => break,
        }
    }
    Ok((user, nodes))
}

/// Busy merge requests can have more than 100 activity notes, and only the newest 100 come
/// with the queue; page back through older ones until the review request turns up.
fn fetch_missing_request_notes(cli: &Cli, nodes: &[MrNode], me: &str) -> std::collections::HashMap<String, Vec<ActivityNote>> {
    let missing: Vec<MrNode> = nodes
        .iter()
        .filter(|n| request_notes(&n.notes.nodes, me).is_empty() && n.notes.page_info.as_ref().and_then(|p| p.has_previous_page) == Some(true))
        .take(12)
        .cloned()
        .collect();
    let jobs: Vec<Box<dyn FnOnce() -> (String, Vec<ActivityNote>) + Send>> = missing
        .into_iter()
        .map(|node| {
            let cli = cli.clone();
            Box::new(move || {
                let mut notes = Vec::new();
                let mut cursor = node.notes.page_info.as_ref().and_then(|p| p.start_cursor.clone());
                for _ in 0..5 {
                    let Some(before) = cursor.take() else { break };
                    let Ok(payload) = cli.graphql::<NotesPayload>(
                        MORE_NOTES,
                        &[("path", Some(node.project.full_path.clone())), ("iid", Some(node.iid.clone())), ("before", Some(before))],
                        &[],
                    ) else {
                        break;
                    };
                    let Some(conn) = payload.project.and_then(|p| p.merge_request).map(|m| m.notes) else { break };
                    notes.extend(conn.nodes);
                    let info = conn.page_info.unwrap_or_default();
                    cursor = if info.has_previous_page == Some(true) { info.start_cursor } else { None };
                }
                (node.id.clone(), notes)
            }) as Box<dyn FnOnce() -> _ + Send>
        })
        .collect();
    parallel(jobs).into_iter().collect()
}

/// Notes like "requested review from @a and @me", but not "removed review request for @me".
pub fn request_notes<'a>(notes: &'a [ActivityNote], me: &str) -> Vec<&'a ActivityNote> {
    notes
        .iter()
        .filter(|note| {
            let Some(start) = note.body.find("requested review from") else { return false };
            let mut tail = &note.body[start + "requested review from".len()..];
            if let Some(removed) = tail.find("removed review request") {
                tail = &tail[..removed];
            }
            mentions(tail, me)
        })
        .collect()
}

/// Whether a system note records a review verdict: "requested changes" or "approved this merge
/// request" (not "unapproved this merge request").
fn is_verdict(body: &str) -> bool {
    let body = body.trim().to_lowercase();
    body == "requested changes" || body.starts_with("approved this merge request")
}

/// Whether a system note records commits landing: "added 3 commits" (or "added 1 commit"),
/// followed by the list and a compare link.
fn is_push(body: &str) -> bool {
    let body = body.trim().to_lowercase();
    let Some(rest) = body.strip_prefix("added ") else { return false };
    let mut words = rest.split_whitespace();
    words.next().is_some_and(|n| n.parse::<u32>().is_ok()) && words.next().is_some_and(|w| w.trim_end_matches(':').starts_with("commit"))
}

/// When I last gave a verdict, and when commits last landed after that (None if none did).
pub fn review_activity(notes: &[ActivityNote], me: &str) -> (Option<Date>, Option<Date>) {
    let mine = |n: &&ActivityNote| n.author.as_ref().is_some_and(|a| a.username.eq_ignore_ascii_case(me));
    let reviewed = notes.iter().filter(mine).filter(|n| is_verdict(&n.body)).map(|n| n.created_at).max();
    let pushed = reviewed.and_then(|at| notes.iter().filter(|n| is_push(&n.body) && n.created_at > at).map(|n| n.created_at).max());
    (reviewed, pushed)
}

fn mentions(text: &str, username: &str) -> bool {
    let handle = format!("@{}", username.to_lowercase());
    let lower = text.to_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(&handle) {
        let end = from + at + handle.len();
        // "@zain42" shouldn't match "@zain42bot".
        let mut next = lower[end..].chars();
        let first = next.clone().next();
        // A "." only continues the handle if more of it follows ("@alex.smith", not "@alex.").
        let continues = first.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-')
            || (first == Some('.') && {
                next.next();
                next.next().is_some_and(char::is_alphanumeric)
            });
        if !continues {
            return true;
        }
        from = end;
    }
    false
}

fn build(node: &MrNode, me: &str, extra: &[ActivityNote], host: &str) -> MergeRequest {
    let all: Vec<ActivityNote> = node.notes.nodes.iter().chain(extra).cloned().collect();
    let mut requests = request_notes(&all, me);
    requests.sort_by_key(|n| n.created_at);
    let reviewers: Vec<Reviewer> = node
        .reviewers
        .nodes
        .iter()
        .map(|r| Reviewer {
            kind: ReviewerKind::Person,
            person: Person { username: r.username.clone(), name: r.name.clone(), avatar_url: r.avatar_url.clone() },
            state: r.merge_request_interaction.as_ref().and_then(|i| i.review_state.as_deref()).map_or(ReviewState::Unknown, ReviewState::from_gitlab),
            approved: r.merge_request_interaction.as_ref().and_then(|i| i.approved).unwrap_or(false),
        })
        .collect();
    let mine = reviewers.iter().find(|r| r.person.username.eq_ignore_ascii_case(me));
    let (my_review_at, pushed_since_review) = review_activity(&all, me);
    MergeRequest {
        id: node.id.clone(),
        iid: node.iid.clone(),
        title: node.title.clone(),
        web_url: node.web_url.clone(),
        project_path: node.project.full_path.clone(),
        project_name: node.project.name.clone(),
        author: node.author.as_ref().map_or_else(|| Person::new("ghost", "Unknown"), Author::person),
        created_at: node.created_at,
        updated_at: node.updated_at,
        merged_at: node.merged_at,
        closed_at: node.closed_at,
        state: node.state.clone(),
        draft: node.draft,
        source_branch: node.source_branch.clone(),
        target_branch: node.target_branch.clone(),
        merge_status: node.detailed_merge_status.clone(),
        comment_count: node.user_notes_count.unwrap_or(0),
        description: node.description.clone().unwrap_or_default(),
        approved_by: node.approved_by.as_ref().map(|c| c.nodes.iter().map(|u| u.username.clone()).collect()).unwrap_or_default(),
        additions: node.diff_stats_summary.as_ref().map_or(0, |d| d.additions),
        deletions: node.diff_stats_summary.as_ref().map_or(0, |d| d.deletions),
        file_count: node.diff_stats_summary.as_ref().map_or(0, |d| d.file_count),
        pipeline: node.head_pipeline.as_ref().and_then(|p| PipelineStatus::from_gitlab(&p.status)),
        labels: node
            .labels
            .as_ref()
            .map(|c| c.nodes.iter().map(|l| Label { title: l.title.clone(), color: l.color.clone(), text_color: l.text_color.clone() }).collect())
            .unwrap_or_default(),
        requested_at: requests.last().map_or(node.created_at, |n| n.created_at),
        first_requested_at: requests.first().map_or(node.created_at, |n| n.created_at),
        requested_by: requests.last().and_then(|n| n.author.as_ref()).map(Author::person),
        requested_at_is_guess: requests.is_empty(),
        my_state: mine.map_or(ReviewState::Unknown, |r| r.state),
        reviewers,
        forge: Forge::Gitlab,
        auto_merge: node.auto_merge_enabled.unwrap_or(false),
        merge_method: None,
        my_review_at,
        pushed_since_review,
        head_sha: node.diff_head_sha.clone(),
        source_project: node.source_project.as_ref().map(|p| p.full_path.clone()),
        default_branch: node.project.repository.as_ref().and_then(|r| r.root_ref.clone()),
        host: Some(host.into()),
        unresolved_threads: node.resolvable_discussions_count.map(|all| (all - node.resolved_discussions_count.unwrap_or(0)).max(0)),
        failed_job: node.head_pipeline.as_ref().and_then(|p| p.jobs.as_ref()).and_then(|j| j.nodes.iter().find_map(|n| n.name.clone())),
    }
}

// MARK: Details

pub(super) fn stack_parts(item: &MergeRequest, direction: Direction, branch: &str) -> Result<Vec<Part>, String> {
    stack_parts_from_json(&item.cli().api(&[stack_path(item, direction, branch)], None)?)
}

pub(super) fn stack_path(item: &MergeRequest, direction: Direction, branch: &str) -> String {
    let field = match direction {
        Direction::Below => "source_branch",
        Direction::Above => "target_branch",
    };
    format!("projects/{}/merge_requests?scope=all&state=opened&per_page=100&{field}={}", item.project_id(), escape(branch))
}

pub(super) fn stack_parts_from_json(raw: &[u8]) -> Result<Vec<Part>, String> {
    #[derive(Deserialize)]
    struct Request {
        iid: u64,
        title: String,
        web_url: String,
        state: String,
        draft: Option<bool>,
        work_in_progress: Option<bool>,
        source_branch: String,
        target_branch: String,
        source_project_id: Option<u64>,
        target_project_id: u64,
    }
    let requests: Vec<Request> = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    Ok(requests
        .into_iter()
        .map(|m| Part {
            iid: m.iid.to_string(),
            title: m.title,
            url: m.web_url,
            state: m.state,
            draft: m.draft.or(m.work_in_progress).unwrap_or_default(),
            source: m.source_branch,
            target: m.target_branch,
            source_in_project: m.source_project_id.map(|id| id == m.target_project_id),
        })
        .collect())
}

fn base(item: &MergeRequest) -> String {
    format!("projects/{}/merge_requests/{}", item.project_id(), item.iid)
}

#[derive(Deserialize)]
struct RestDiff {
    old_path: String,
    new_path: String,
    diff: String,
    new_file: bool,
    renamed_file: bool,
    deleted_file: bool,
    too_large: Option<bool>,
    collapsed: Option<bool>,
    generated_file: Option<bool>,
}

/// The diffs come from two endpoints, so the commits are read on both sides of the diffs: if a
/// push landed in between, try again, and failing that, leave the commits out (which turns off
/// comments on lines until a reload).
pub fn diffs(item: &MergeRequest) -> Result<(Vec<FileDiff>, Option<DiffRefs>), String> {
    for _ in 0..2 {
        let before = diff_refs(item).ok().flatten();
        let files = file_diffs(item)?;
        let after = diff_refs(item).ok().flatten();
        if before == after {
            return Ok((files, after));
        }
    }
    Ok((file_diffs(item)?, None))
}

fn file_diffs(item: &MergeRequest) -> Result<Vec<FileDiff>, String> {
    let files: Vec<RestDiff> = paged_rest(&item.cli(), &format!("{}/diffs", base(item)), 10)?;
    Ok(files.into_iter().map(file_diff).collect())
}

/// A recorded `/diffs` response (all pages in one array), for the benchmark.
pub fn file_diffs_from_json(raw: &[u8]) -> Result<Vec<FileDiff>, String> {
    let files: Vec<RestDiff> = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    Ok(files.into_iter().map(file_diff).collect())
}

fn file_diff(f: RestDiff) -> FileDiff {
    FileDiff {
        old_path: f.old_path,
        new_path: f.new_path,
        diff: f.diff,
        new_file: f.new_file,
        renamed_file: f.renamed_file,
        deleted_file: f.deleted_file,
        too_large: f.too_large.unwrap_or(false),
        collapsed: f.collapsed.unwrap_or(false),
        generated_file: f.generated_file.unwrap_or(false),
        lines: Vec::new(),
        added: 0,
        removed: 0,
        digest: 0,
    }
    .prepared()
}

#[derive(Deserialize)]
struct RestCommit {
    id: String,
    message: String,
    author_name: String,
    authored_date: Date,
}

/// A request's commits, oldest first, with no files yet. GitLab lists them newest first, so past
/// five pages it's the oldest that are left out. GitLab has no username or picture for a commit's
/// author, only the name it was written under.
pub fn list_commits(item: &MergeRequest) -> Result<(Vec<Commit>, Option<Cut>), String> {
    let cli = item.cli();
    let (newest_first, more) = pages(5, |per, page| {
        let raw = cli.api(&[format!("{}/commits?per_page={per}&page={page}", base(item))], None)?;
        serde_json::from_slice::<Vec<RestCommit>>(&raw).map_err(|e| e.to_string())
    })?;
    Ok((newest_first.into_iter().rev().map(rest_commit).collect(), more.then_some(Cut::Oldest)))
}

/// One commit's files, the first 1000 at most, and whether it changed more.
pub fn files_of_commit(item: &MergeRequest, sha: &str) -> Result<(Vec<FileDiff>, bool), String> {
    let cli = item.cli();
    let path = format!("projects/{}/repository/commits/{sha}/diff", item.project_id());
    let (files, more) = pages(10, |per, page| {
        let raw = cli.api(&[format!("{path}?per_page={per}&page={page}")], None)?;
        serde_json::from_slice::<Vec<RestDiff>>(&raw).map_err(|e| format!("{} sent something unexpected: {e}", cli.service))
    })?;
    Ok((files.into_iter().map(file_diff).collect(), more))
}

fn rest_commit(c: RestCommit) -> Commit {
    Commit::new(c.id, &c.message, Person::new(&c.author_name, &c.author_name), c.authored_date, Vec::new())
}

/// A page of `/commits`, newest first, as commits oldest first with no files yet.
#[cfg(test)]
pub fn commit_list(raw: &[u8]) -> Result<Vec<Commit>, String> {
    let list: Vec<RestCommit> = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    Ok(list.into_iter().rev().map(rest_commit).collect())
}

fn diff_refs(item: &MergeRequest) -> Result<Option<DiffRefs>, String> {
    #[derive(Deserialize)]
    struct Payload {
        diff_refs: Option<DiffRefs>,
    }
    Ok(item.cli().api_json::<Payload>(&base(item))?.diff_refs)
}

#[derive(Deserialize)]
struct RestDiscussion {
    id: String,
    individual_note: bool,
    notes: Vec<RestNote>,
}

#[derive(Deserialize)]
struct RestNote {
    id: i64,
    body: String,
    author: RestAuthor,
    created_at: Date,
    system: bool,
    resolvable: Option<bool>,
    resolved: Option<bool>,
    position: Option<Position>,
}

#[derive(Deserialize)]
struct RestAuthor {
    username: String,
    name: String,
    avatar_url: Option<String>,
}

/// A comment held in my review until I submit it. Only its author sees it, so it names nobody.
#[derive(Deserialize)]
struct RestDraft {
    id: i64,
    note: String,
    /// The thread it replies to.
    discussion_id: Option<String>,
    position: Option<Position>,
}

/// The threads, with my pending drafts in place: a reply in its thread, the rest as threads of
/// their own at the end.
pub fn discussions(item: &MergeRequest) -> Result<Vec<Discussion>, String> {
    let drafts_path = format!("{}/draft_notes", base(item));
    let cli = item.cli();
    let drafts = std::thread::spawn(move || paged_rest::<RestDraft>(&cli, &drafts_path, 5));
    let threads: Vec<RestDiscussion> = paged_rest(&item.cli(), &format!("{}/discussions", base(item)), 10)?;
    // Without drafts (a GitLab too old for them) the threads still show, just none of mine pending.
    let drafts = drafts.join().unwrap().unwrap_or_default();
    let threads = threads.into_iter().map(discussion).collect();
    if drafts.is_empty() {
        return Ok(threads);
    }
    let me: RestAuthor = item.cli().api_json("user")?;
    Ok(with_drafts(threads, drafts, &Person { username: me.username, name: me.name, avatar_url: me.avatar_url }, chrono::Utc::now()))
}

/// Recorded `/discussions` and `/draft_notes` responses, for the self-tests.
#[cfg(test)]
pub fn discussions_with_drafts_from_json(threads: &str, drafts: &str, me: &Person, now: Date) -> Result<Vec<Discussion>, String> {
    let threads: Vec<RestDiscussion> = serde_json::from_str(threads).map_err(|e| e.to_string())?;
    let drafts: Vec<RestDraft> = serde_json::from_str(drafts).map_err(|e| e.to_string())?;
    Ok(with_drafts(threads.into_iter().map(discussion).collect(), drafts, me, now))
}

/// GitLab keeps no date on a draft; `now` stands in, so new ones sort last.
fn with_drafts(mut threads: Vec<Discussion>, drafts: Vec<RestDraft>, me: &Person, now: Date) -> Vec<Discussion> {
    for draft in drafts {
        // A draft on the whole merge request comes with a position of nulls.
        let position = draft.position.filter(|p| p.new_path.is_some() || p.old_path.is_some());
        let note = Note {
            id: draft.id,
            body: draft.note,
            author: me.clone(),
            created_at: now,
            system: false,
            resolvable: None,
            resolved: None,
            position: position.clone(),
            pending: true,
            node_id: None,
        };
        match draft.discussion_id.as_ref().and_then(|id| threads.iter_mut().find(|t| &t.id == id)) {
            Some(thread) => thread.notes.push(note),
            None => threads.push(Discussion { id: format!("draft-{}", draft.id), individual_note: position.is_none(), notes: vec![note], node_id: None }),
        }
    }
    threads
}

/// A recorded `/discussions` response, for the benchmark.
pub fn discussions_from_json(raw: &[u8]) -> Result<Vec<Discussion>, String> {
    let threads: Vec<RestDiscussion> = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    Ok(threads.into_iter().map(discussion).collect())
}

fn discussion(d: RestDiscussion) -> Discussion {
    Discussion {
        id: d.id,
        individual_note: d.individual_note,
        notes: d
            .notes
            .into_iter()
            .map(|n| Note {
                id: n.id,
                body: n.body,
                author: Person { username: n.author.username, name: n.author.name, avatar_url: n.author.avatar_url },
                created_at: n.created_at,
                system: n.system,
                resolvable: n.resolvable,
                resolved: n.resolved,
                position: n.position,
                pending: false,
                node_id: None,
            })
            .collect(),
        node_id: None,
    }
}

// MARK: Actions

/// Approves the commit `sha`: GitLab refuses with a 409 when it isn't the head any more.
pub fn approve(item: &MergeRequest, sha: &str) -> Result<(), String> {
    item.cli().send(&format!("{}/approve", base(item)), "POST", &approval(sha)).map(drop)
}

/// What an approval is sent with: always its commit, or GitLab approves whatever is the head.
pub(super) fn approval(sha: &str) -> Value {
    json!({ "sha": sha })
}

/// Whether GitLab refused an approval or a merge because the head isn't the commit's: "409 Conflict",
/// "SHA does not match HEAD of source branch". An edit of a version that's been changed is the first
/// of those: "409 Conflict: Resource lock".
pub(super) fn head_moved(error: &str) -> bool {
    let error = error.to_lowercase();
    error.contains("sha does not match") || error.contains("http 409") || error.contains("409 conflict")
}

pub fn unapprove(item: &MergeRequest) -> Result<(), String> {
    item.cli().send(&format!("{}/unapprove", base(item)), "POST", &json!({})).map(drop)
}

/// Merges the commit `sha` with the merge request's own settings (squash, removing the source
/// branch). GitLab refuses with a 409 when it isn't the head any more.
pub fn merge(item: &MergeRequest, sha: &str) -> Result<(), String> {
    item.cli().send(&format!("{}/merge", base(item)), "PUT", &json!({ "sha": sha })).map(drop)
}

/// Has GitLab merge the commit `at` once its checks pass, or with none turns that off. Both
/// spellings of the option are sent; GitLab 17.11 renamed it and ignores the one it doesn't know.
pub fn set_auto_merge(item: &MergeRequest, at: Option<&str>) -> Result<(), String> {
    match at {
        Some(sha) => {
            let ask = json!({ "sha": sha, "auto_merge": true, "merge_when_pipeline_succeeds": true });
            item.cli().send(&format!("{}/merge", base(item)), "PUT", &ask).map(drop)
        }
        None => item.cli().send(&format!("{}/cancel_merge_when_pipeline_succeeds", base(item)), "POST", &json!({})).map(drop),
    }
}

pub fn mark_ready(item: &MergeRequest) -> Result<(), String> {
    let query = "mutation($path: ID!, $iid: String!) { mergeRequestSetDraft(input: { projectPath: $path, iid: $iid, draft: false }) { errors } }";
    mutate(item, query, "mergeRequestSetDraft")
}

/// Runs a mutation on the merge request that answers with a list of `errors` under `field`.
fn mutate(item: &MergeRequest, query: &str, field: &str) -> Result<(), String> {
    let payload: Value = item.cli().graphql(query, &[("path", Some(item.project_path.clone())), ("iid", Some(item.iid.clone()))], &[])?;
    let errors: Vec<&str> = payload[field]["errors"].as_array().map(|e| e.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
}

/// Points it at another branch: what a stacked merge request needs once the one below it merged.
pub fn retarget(item: &MergeRequest, branch: &str) -> Result<(), String> {
    item.cli().send(&base(item), "PUT", &json!({ "target_branch": branch })).map(drop)
}

pub fn comment(item: &MergeRequest, body: &str) -> Result<(), String> {
    item.cli().send(&format!("{}/notes", base(item)), "POST", &json!({ "body": body })).map(drop)
}

pub fn comment_on_line(item: &MergeRequest, file: &FileDiff, line: &DiffLine, from: Option<&CommentRange>, refs: &DiffRefs, body: &str) -> Result<(), String> {
    item.cli().send(&format!("{}/discussions", base(item)), "POST", &json!({ "body": body, "position": line_position(file, line, from, refs) })).map(drop)
}

/// Where a comment on `line` goes; `from` is the first line of one on several, which GitLab
/// takes as a `line_range` beside the last line's own place.
pub(super) fn line_position(file: &FileDiff, line: &DiffLine, from: Option<&CommentRange>, refs: &DiffRefs) -> Value {
    let mut position = json!({
        "position_type": "text", "base_sha": refs.base_sha, "start_sha": refs.start_sha, "head_sha": refs.head_sha,
        "old_path": file.old_path, "new_path": file.new_path,
    });
    place_line(&mut position, line);
    if let Some(range) = from {
        position["line_range"] = json!({ "start": range_end(file, &range.first), "end": range_end(file, line) });
    }
    position
}

/// GitLab places a comment by the side it's on: new line for added, old for removed, both for context.
fn place_line(at: &mut Value, line: &DiffLine) {
    if let (Some(new), true) = (line.new_number, line.kind != LineKind::Removed) {
        at["new_line"] = json!(new);
    }
    if let (Some(old), true) = (line.old_number, line.kind != LineKind::Added) {
        at["old_line"] = json!(old);
    }
}

/// One end of a comment on several lines, as `position[line_range][start]` and `[end]` take
/// it: the line's code, `type` "new" for an added line and "old" for a removed one (left out
/// for an unchanged one), and its numbers. The API lists each as optional; the code is sent
/// whenever it can be worked out, since GitLab's own pages find the range's lines by it.
fn range_end(file: &FileDiff, line: &DiffLine) -> Value {
    let mut end = json!({});
    if let Some(code) = line_code(file, line) {
        end["line_code"] = json!(code);
    }
    match line.kind {
        LineKind::Added => end["type"] = json!("new"),
        LineKind::Removed => end["type"] = json!("old"),
        _ => {}
    }
    place_line(&mut end, line);
    end
}

/// GitLab's name for a line of a file's diff: `<SHA-1 of the path>_<old>_<new>`, the two
/// numbers being where the line is on each side. An added line has no old number of its own,
/// nor a removed one a new: GitLab counts on from the hunk's header, so those come from walking
/// the diff as it does. `None` when the diff doesn't show the line and it lacks a number.
fn line_code(file: &FileDiff, line: &DiffLine) -> Option<String> {
    let path = if file.new_path.is_empty() { &file.old_path } else { &file.new_path };
    let (old, new) = match (line.old_number, line.new_number) {
        (Some(old), Some(new)) => (old, new),
        _ => {
            let (mut old, mut new) = (0, 0);
            let mut found = None;
            for l in &file.lines {
                match l.kind {
                    LineKind::Hunk => {
                        // @@ -343,8 +343,8 @@ context
                        let mut starts = l
                            .text
                            .split(' ')
                            .filter(|p| !p.is_empty())
                            .skip(1)
                            .map(|p| p.get(1..).and_then(|p| p.split(',').next()).and_then(|n| n.parse().ok()));
                        (old, new) = (starts.next().flatten()?, starts.next().flatten()?);
                    }
                    LineKind::Note => {}
                    kind => {
                        let at = (l.old_number.unwrap_or(old), l.new_number.unwrap_or(new));
                        if kind == line.kind && l.old_number == line.old_number && l.new_number == line.new_number {
                            found = Some(at);
                            break;
                        }
                        (old, new) = (at.0 + i64::from(kind != LineKind::Added), at.1 + i64::from(kind != LineKind::Removed));
                    }
                }
            }
            found?
        }
    };
    Some(format!("{}_{old}_{new}", super::sha1::hex(path.as_bytes())))
}

pub fn reply(item: &MergeRequest, thread: &Discussion, body: &str) -> Result<(), String> {
    item.cli().send(&format!("{}/discussions/{}/notes", base(item), thread.id), "POST", &json!({ "body": body })).map(drop)
}

pub fn set_resolved(item: &MergeRequest, thread: &Discussion, resolved: bool) -> Result<(), String> {
    item.cli().send(&format!("{}/discussions/{}", base(item), thread.id), "PUT", &json!({ "resolved": resolved })).map(drop)
}

// MARK: Reviews

pub fn draft_comment(item: &MergeRequest, body: &str) -> Result<(), String> {
    item.cli().send(&format!("{}/draft_notes", base(item)), "POST", &json!({ "note": body })).map(drop)
}

pub fn draft_reply(item: &MergeRequest, thread: &Discussion, body: &str) -> Result<i64, String> {
    let (path, payload) = draft_reply_request(item, thread, body);
    let response = item.cli().send(&path, "POST", &payload)?;
    let draft: RestDraft = serde_json::from_slice(&response).map_err(|e| format!("GitLab sent something unexpected: {e}"))?;
    Ok(draft.id)
}

pub(super) fn draft_reply_request(item: &MergeRequest, thread: &Discussion, body: &str) -> (String, Value) {
    (format!("{}/draft_notes", base(item)), json!({ "note": body, "in_reply_to_discussion_id": thread.id }))
}

pub fn draft_on_line(item: &MergeRequest, file: &FileDiff, line: &DiffLine, from: Option<&CommentRange>, refs: &DiffRefs, body: &str) -> Result<(), String> {
    item.cli().send(&format!("{}/draft_notes", base(item)), "POST", &json!({ "note": body, "position": line_position(file, line, from, refs) })).map(drop)
}

pub fn edit_draft(item: &MergeRequest, note: &Note, body: &str) -> Result<(), String> {
    item.cli().send(&format!("{}/draft_notes/{}", base(item), note.id), "PUT", &json!({ "note": body })).map(drop)
}

pub fn delete_draft(item: &MergeRequest, note: &Note) -> Result<(), String> {
    item.cli().send(&format!("{}/draft_notes/{}", base(item), note.id), "DELETE", &json!({})).map(drop)
}

/// A review is three calls here: publish my drafts, post the summary as a comment, give the
/// verdict. An approval goes first: it names the commit, so it's the one step GitLab refuses
/// when the author has pushed, and refused first it leaves nothing posted. The other verdicts
/// go last. Request Changes sets my reviewer state with `mergeRequestRequestChanges` (GitLab
/// 17.x; an older GitLab answers that it has no such mutation, after the comments are already
/// out). Comment sets no state of its own: GitLab's API has no call to mark me Reviewed, so it
/// stands wherever posting the comments left it. A step that fails says what the ones before
/// it made public.
pub fn submit_review(item: &MergeRequest, verdict: Verdict, body: &str, sha: Option<&str>) -> Result<(), Stopped> {
    let mut sent = Sent::default();
    let stopped = |at: ReviewStep, sent: Sent| move |error: String| Stopped { at, sent, error };
    // Read before anything is sent: whether there are comments to publish.
    let drafts: Vec<RestDraft> = paged_rest(&item.cli(), &format!("{}/draft_notes", base(item)), 5).map_err(Stopped::whole)?;
    if verdict == Verdict::Approve {
        let sha = sha.ok_or_else(|| Stopped::whole(super::store::NOT_LOADED))?;
        approve(item, sha).map_err(stopped(ReviewStep::Verdict, sent))?;
        sent.verdict = true;
    }
    if !drafts.is_empty() {
        item.cli().send(&format!("{}/draft_notes/bulk_publish", base(item)), "POST", &json!({})).map_err(stopped(ReviewStep::Comments, sent))?;
        sent.comments = true;
    }
    if !body.trim().is_empty() {
        comment(item, body).map_err(stopped(ReviewStep::Summary, sent))?;
        sent.summary = true;
    }
    if verdict == Verdict::RequestChanges {
        let query = "mutation($path: ID!, $iid: String!) { mergeRequestRequestChanges(input: { projectPath: $path, iid: $iid }) { errors } }";
        mutate(item, query, "mergeRequestRequestChanges").map_err(stopped(ReviewStep::Verdict, sent))?;
    }
    Ok(())
}

// MARK: Files

/// A file's bytes at a commit. The commit can be on a fork's branch: the project keeps a ref to
/// each merge request's head, so its commits are found here too.
pub fn file_at(item: &MergeRequest, path: &str, sha: &str) -> Result<Vec<u8>, String> {
    item.cli().api(&file_args(&item.project_id(), path, sha, false), None)
}

/// What `glab api` is given for the bytes of `path` as it stands at `rev` (a commit, a branch or
/// a tag) in the project `id`, its number or its escaped path. With `lfs` a file kept in Git LFS
/// comes as itself instead of its pointer, which is what a picture needs and a diff's lines don't.
pub(super) fn file_args(id: &str, path: &str, rev: &str, lfs: bool) -> Vec<String> {
    let path = super::forge::encode_path(path, false);
    let rev = super::forge::encode_path(rev, false);
    vec![format!("projects/{id}/repository/files/{path}/raw?ref={rev}{}", if lfs { "&lfs=true" } else { "" })]
}

// MARK: Managing my own

/// A project member, as `/members/all` lists them.
#[derive(Deserialize)]
struct RestMember {
    username: String,
    name: String,
    avatar_url: Option<String>,
    /// "active", "blocked", "awaiting"…; only active people can review.
    state: Option<String>,
}

/// Escapes text for a query string.
fn escape(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn review_requests(item: &MergeRequest) -> Result<ReviewRequests, String> {
    review_requests_from_json(&item.cli().api(&[base(item)], None)?)
}

/// A `/merge_requests/:iid` response.
pub fn review_requests_from_json(raw: &[u8]) -> Result<ReviewRequests, String> {
    #[derive(Deserialize)]
    struct Now {
        state: String,
        reviewers: Vec<Username>,
    }
    #[derive(Deserialize)]
    struct Username {
        username: String,
    }
    let now: Now = serde_json::from_slice(raw).map_err(|e| format!("GitLab sent something unexpected: {e}"))?;
    Ok(ReviewRequests { open: now.state == "opened", people: now.reviewers.into_iter().map(|r| r.username).collect() })
}

/// Everyone who's a member of the project, directly or through its groups, matching `query`.
pub fn find_people(item: &MergeRequest, query: &str) -> Result<Vec<Person>, String> {
    let path = format!("projects/{}/members/all?per_page=100&query={}", item.project_id(), escape(query.trim()));
    people_from_json(&item.cli().api(&[path], None)?)
}

/// A `/members/all` response, active members only, each once.
pub fn people_from_json(raw: &[u8]) -> Result<Vec<Person>, String> {
    let members: Vec<RestMember> = serde_json::from_slice(raw).map_err(|e| format!("GitLab sent something unexpected: {e}"))?;
    let mut seen = std::collections::HashSet::new();
    Ok(members
        .into_iter()
        .filter(|m| m.state.as_deref().is_none_or(|s| s == "active") && seen.insert(m.username.to_lowercase()))
        .map(|m| Person { username: m.username, name: m.name, avatar_url: m.avatar_url })
        .collect())
}

/// A GraphQL string literal: JSON's escaping is GraphQL's.
fn literal(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// Adds or removes one reviewer by username. `mode` is APPEND or REMOVE rather than a whole
/// list, so a change made on the web meanwhile isn't overwritten from here.
fn set_reviewers(item: &MergeRequest, username: &str, mode: &str) -> Result<(), String> {
    let query = format!(
        "mutation($path: ID!, $iid: String!) {{ mergeRequestSetReviewers(input: {{ projectPath: $path, iid: $iid, reviewerUsernames: [{}], operationMode: {mode} }}) {{ errors }} }}",
        literal(username)
    );
    mutate(item, &query, "mergeRequestSetReviewers")
}

pub fn add_reviewer(item: &MergeRequest, username: &str) -> Result<(), String> {
    set_reviewers(item, username, "APPEND")
}

pub fn remove_reviewer(item: &MergeRequest, reviewer: &Reviewer) -> Result<(), String> {
    set_reviewers(item, &reviewer.person.username, "REMOVE")
}

/// Re-requests a review, which takes the reviewer's global ID.
pub fn ask_again(item: &MergeRequest, reviewer: &Reviewer) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Found {
        user: Option<UserId>,
    }
    #[derive(Deserialize)]
    struct UserId {
        id: String,
    }
    let found: Found =
        item.cli().graphql("query($username: String!) { user(username: $username) { id } }", &[("username", Some(reviewer.person.username.clone()))], &[])?;
    let id = found.user.ok_or_else(|| format!("GitLab doesn’t know @{}.", reviewer.person.username))?.id;
    let query = format!(
        "mutation($path: ID!, $iid: String!) {{ mergeRequestReviewerRereview(input: {{ projectPath: $path, iid: $iid, userId: {} }}) {{ errors }} }}",
        literal(&id)
    );
    mutate(item, &query, "mergeRequestReviewerRereview")
}

/// Rebases the source branch onto the target. GitLab does it in the background; this waits for
/// it (up to a minute), so the refresh after it sees the new commits.
pub fn rebase(item: &MergeRequest) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Progress {
        rebase_in_progress: Option<bool>,
        merge_error: Option<String>,
    }
    item.cli().send(&format!("{}/rebase", base(item)), "PUT", &json!({}))?;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let now: Progress = item.cli().api_json(&format!("{}?include_rebase_in_progress=true", base(item)))?;
        if now.rebase_in_progress != Some(true) {
            return match now.merge_error.filter(|e| !e.trim().is_empty()) {
                Some(e) => Err(format!("GitLab couldn’t rebase it: {e}")),
                None => Ok(()),
            };
        }
    }
    Ok(())
}

pub fn set_open(item: &MergeRequest, open: bool) -> Result<(), String> {
    item.cli().send(&base(item), "PUT", &json!({ "state_event": if open { "reopen" } else { "close" } })).map(drop)
}

pub fn description(item: &MergeRequest) -> Result<Described, String> {
    #[derive(Deserialize)]
    struct Now {
        description: Option<String>,
        lock_version: Option<i64>,
    }
    let now: Now = serde_json::from_slice(&item.cli().api(&[base(item)], None)?).map_err(|e| format!("GitLab sent something unexpected: {e}"))?;
    Ok(Described { text: now.description.unwrap_or_default(), version: now.lock_version })
}

/// `version` is the `lock_version` the title and description were read at: GitLab answers 409 when
/// either has changed since. It came with GitLab 19.7
/// (https://docs.gitlab.com/api/merge_requests/#update-a-merge-request); an older one doesn't say a
/// version, and so is sent none.
pub fn edit(item: &MergeRequest, title: Option<&str>, description: Option<&str>, version: Option<i64>) -> Result<(), String> {
    let mut body = json!({});
    if let Some(title) = title {
        body["title"] = json!(title);
    }
    if let Some(description) = description {
        body["description"] = json!(description);
    }
    if let Some(version) = version {
        body["lock_version"] = json!(version);
    }
    item.cli().send(&base(item), "PUT", &body).map(drop)
}

// MARK: My comments
//
// A note is addressed by its own id under the merge request, in a thread or not.

pub fn edit_note(item: &MergeRequest, note: &Note, body: &str) -> Result<(), String> {
    item.cli().send(&format!("{}/notes/{}", base(item), note.id), "PUT", &json!({ "body": body })).map(drop)
}

pub fn delete_note(item: &MergeRequest, note: &Note) -> Result<(), String> {
    item.cli().api(&["-X".into(), "DELETE".into(), format!("{}/notes/{}", base(item), note.id)], None).map(drop)
}

// MARK: Jobs

#[derive(Deserialize)]
struct RestPipeline {
    id: i64,
    project_id: Option<i64>,
}

#[derive(Deserialize)]
struct RestJob {
    id: i64,
    name: String,
    stage: Option<String>,
    status: String,
    web_url: Option<String>,
    started_at: Option<Date>,
    finished_at: Option<Date>,
    #[serde(default)]
    allow_failure: bool,
}

fn job_path(item: &MergeRequest, job: &Job) -> String {
    let project = job.project.map_or_else(|| item.project_id(), |p| p.to_string());
    format!("projects/{project}/jobs/{}", job.id)
}

/// The jobs of the merge request's latest pipeline, without the ones retried since.
pub fn jobs(item: &MergeRequest) -> Result<Vec<Job>, String> {
    let latest: Vec<RestPipeline> = item.cli().api_json(&format!("{}/pipelines?per_page=1", base(item)))?;
    let Some(pipeline) = latest.first() else { return Ok(vec![]) };
    // A fork's merge request runs its pipeline in the fork, so its jobs are asked of the project
    // the pipeline names.
    let project = pipeline.project_id.map_or_else(|| item.project_id(), |p| p.to_string());
    let path = format!("projects/{project}/pipelines/{}/jobs?include_retried=false", pipeline.id);
    let mut jobs = gitlab_jobs(paged_rest(&item.cli(), &path, 10)?);
    for job in &mut jobs {
        job.project = pipeline.project_id;
    }
    Ok(jobs)
}

/// A recorded `/pipelines/:id/jobs` response, for the self-tests.
#[cfg(test)]
pub fn jobs_from_json(raw: &str) -> Result<Vec<Job>, String> {
    Ok(gitlab_jobs(serde_json::from_str(raw).map_err(|e| e.to_string())?))
}

/// In the order they run: stages as they first come up, jobs by when they were made. (GitLab
/// lists the newest first.)
fn gitlab_jobs(mut rest: Vec<RestJob>) -> Vec<Job> {
    rest.sort_by_key(|j| j.id);
    let jobs: Vec<Job> = rest
        .into_iter()
        .map(|j| {
            let status = PipelineStatus::from_gitlab_job(&j.status);
            Job {
                id: j.id,
                name: j.name,
                stage: j.stage.unwrap_or_default(),
                retryable: matches!(status, PipelineStatus::Failed | PipelineStatus::Canceled | PipelineStatus::Success | PipelineStatus::Manual),
                has_log: !matches!(status, PipelineStatus::Manual | PipelineStatus::Skipped | PipelineStatus::Pending),
                status,
                web_url: j.web_url.unwrap_or_default(),
                started_at: j.started_at,
                finished_at: j.finished_at,
                allow_failure: j.allow_failure,
                project: None,
            }
        })
        .collect();
    by_stage(jobs)
}

/// Retries a finished job, or runs a manual one.
pub fn retry_job(item: &MergeRequest, job: &Job) -> Result<(), String> {
    let verb = if job.status == PipelineStatus::Manual { "play" } else { "retry" };
    item.cli().send(&format!("{}/{verb}", job_path(item, job)), "POST", &json!({})).map(drop)
}

/// The job's whole log, as plain text.
pub fn job_log(item: &MergeRequest, job: &Job) -> Result<Vec<u8>, String> {
    item.cli().api(&[format!("{}/trace", job_path(item, job))], None)
}
