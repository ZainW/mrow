use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::cache::Disk;
use super::cli::{Cli, paged_rest, pages, parallel, parallel_map};
use super::diff::{DiffLine, LineKind};
use super::forge::{Forge, LineCommentAnswer, QueueResult, same_field};
use super::models::*;
use super::stack::{Direction, Part};

const ACTOR: &str = "login avatarUrl ... on User { name }";

fn pull_fields(mine: bool) -> String {
    let checks = if mine { " contexts(first: 40) { nodes { ... on CheckRun { name conclusion } ... on StatusContext { context state } } }" } else { "" };
    let threads = if mine { "reviewThreads(first: 100) { nodes { isResolved } } autoMergeRequest { enabledAt }" } else { "" };
    let method = if mine { " viewerDefaultMergeMethod" } else { "" };
    format!(
        "id number title url createdAt updatedAt mergedAt closedAt state isDraft
    headRefName headRefOid baseRefName mergeStateStatus totalCommentsCount body
    additions deletions changedFiles
    repository {{ nameWithOwner name defaultBranchRef {{ name }}{method} }}
    headRepository {{ nameWithOwner name }}
    author {{ {ACTOR} }}
    reviewRequests(first: 20) {{
      nodes {{ requestedReviewer {{ ... on User {{ login name avatarUrl }} ... on Team {{ slug name }} }} }}
    }}
    latestReviews(first: 30) {{ nodes {{ state submittedAt commit {{ oid }} author {{ {ACTOR} }} }} }}
    labels(first: 20) {{ nodes {{ name color }} }}
    commits(last: 1) {{ nodes {{ commit {{ committedDate statusCheckRollup {{ state{checks} }} }} }} }}
    {threads}
    timelineItems(itemTypes: [REVIEW_REQUESTED_EVENT], last: 50) {{
      nodes {{
        ... on ReviewRequestedEvent {{
          createdAt
          actor {{ {ACTOR} }}
          requestedReviewer {{ ... on User {{ login }} ... on Team {{ slug }} }}
        }}
      }}
    }}"
    )
}

const SEARCH_PAGE: usize = 30;
const MINE_PAGES: usize = 2;
pub const MINE_LIMIT: usize = SEARCH_PAGE * MINE_PAGES;

fn search_query(mine: bool) -> String {
    format!(
        "query($q: String!, $after: String) {{
      viewer {{ login name avatarUrl }}
      search(query: $q, type: ISSUE, first: {SEARCH_PAGE}, after: $after) {{
        pageInfo {{ hasNextPage endCursor }}
        nodes {{ ... on PullRequest {{ {} }} }}
      }}
    }}",
        pull_fields(mine)
    )
}

/// A review comment's number under the name that holds 64 bits. GitHub Enterprise Server 3.12
/// and older know it only as `databaseId` (github.com gained `fullDatabaseId` on 2024-02-09,
/// Enterprise Server with 3.13), so there the queries that ask for it go again by the old name.
const COMMENT_NUMBER: &str = "fullDatabaseId";

fn with_comment_number(query: &str, lacking: &[&str]) -> String {
    if lacking.contains(&COMMENT_NUMBER) { query.replace(COMMENT_NUMBER, "databaseId") } else { query.to_string() }
}

const REVIEW_THREADS: &str = "query($owner: String!, $name: String!, $number: Int!) {
      repository(owner: $owner, name: $name) {
        pullRequest(number: $number) {
          reviewThreads(first: 100) { nodes { id isResolved comments(first: 1) { nodes { fullDatabaseId } } } }
        }
      }
    }";

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Actor {
    login: String,
    name: Option<String>,
    avatar_url: Option<String>,
}

#[derive(Deserialize)]
struct SearchPayload {
    viewer: Option<Actor>,
    search: Search,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    page_info: SearchPageInfo,
    /// Search results can include issues (empty objects), and unreadable nodes come back null.
    nodes: Vec<Option<Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchPageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize, Clone)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct RequestedReviewer {
    login: Option<String>,
    slug: Option<String>,
    name: Option<String>,
    avatar_url: Option<String>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ReviewRequest {
    requested_reviewer: Option<RequestedReviewer>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ReviewNode {
    state: String,
    author: Option<Actor>,
    submitted_at: Option<Date>,
    commit: Option<Oid>,
}

#[derive(Deserialize, Clone)]
struct Oid {
    oid: String,
}

#[derive(Deserialize, Clone)]
struct LabelNode {
    name: String,
    color: String,
}

#[derive(Deserialize, Clone)]
struct CommitNode {
    commit: CommitInner,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct CommitInner {
    committed_date: Option<Date>,
    status_check_rollup: Option<Rollup>,
}
#[derive(Deserialize, Clone)]
struct Rollup {
    state: String,
    contexts: Option<Nodes<Option<Check>>>,
}

#[derive(Deserialize, Clone)]
struct Check {
    name: Option<String>,
    conclusion: Option<String>,
    context: Option<String>,
    state: Option<String>,
}

impl Check {
    fn failed(&self) -> Option<&str> {
        let run = matches!(self.conclusion.as_deref(), Some("FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED"));
        let status = matches!(self.state.as_deref(), Some("FAILURE" | "ERROR"));
        if run {
            self.name.as_deref()
        } else if status {
            self.context.as_deref()
        } else {
            None
        }
    }
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ThreadNode {
    is_resolved: bool,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct RequestEvent {
    created_at: Option<Date>,
    actor: Option<Actor>,
    requested_reviewer: Option<RequestedReviewer>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct PullNode {
    id: String,
    number: i64,
    title: String,
    url: String,
    created_at: Date,
    updated_at: Date,
    merged_at: Option<Date>,
    closed_at: Option<Date>,
    state: String,
    is_draft: bool,
    head_ref_name: String,
    head_ref_oid: Option<String>,
    base_ref_name: String,
    merge_state_status: Option<String>,
    total_comments_count: Option<i64>,
    body: Option<String>,
    additions: i64,
    deletions: i64,
    changed_files: i64,
    repository: Repo,
    head_repository: Option<Repo>,
    author: Option<Actor>,
    review_requests: Option<Nodes<ReviewRequest>>,
    latest_reviews: Option<Nodes<ReviewNode>>,
    labels: Option<Nodes<LabelNode>>,
    commits: Option<Nodes<CommitNode>>,
    timeline_items: Option<Nodes<Option<RequestEvent>>>,
    review_threads: Option<Nodes<ThreadNode>>,
    /// Present (whatever is in it) when auto-merge is on.
    auto_merge_request: Option<Value>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Repo {
    name_with_owner: String,
    name: String,
    default_branch_ref: Option<BranchName>,
    viewer_default_merge_method: Option<String>,
}

#[derive(Deserialize, Clone)]
struct BranchName {
    name: String,
}

fn cli() -> Cli {
    Cli::gh()
}

pub fn queue(done_days: i64) -> Result<QueueResult, String> {
    let since = chrono::Utc::now() - chrono::Duration::days(done_days);
    let day = since.format("%Y-%m-%d").to_string();
    let host = cli().host();
    let on = cli().on(Some(host.clone()));
    let common = "is:pr archived:false";
    let queries = [
        (format!("{common} is:open review-requested:@me"), 5),
        (format!("{common} is:open reviewed-by:@me -author:@me"), 3),
        (format!("{common} is:closed reviewed-by:@me -author:@me updated:>={day}"), 2),
        (format!("{common} is:closed review-requested:@me updated:>={day}"), 1),
    ];
    type Found = Result<(Option<Actor>, Vec<PullNode>), String>;
    let mut jobs: Vec<Box<dyn FnOnce() -> Found + Send>> = queries
        .into_iter()
        .map(|(q, pages)| {
            let on = on.clone();
            Box::new(move || search(&on, &q, pages, false)) as Box<dyn FnOnce() -> Found + Send>
        })
        .collect();
    jobs.push(Box::new(move || search(&on, &format!("{common} is:open author:@me"), MINE_PAGES, true)));
    let mut results = parallel(jobs).into_iter();
    let (asked, mine, done_a, done_b) = (results.next().unwrap()?, results.next().unwrap()?, results.next().unwrap()?, results.next().unwrap()?);
    let viewer = asked.0.clone().or(mine.0.clone()).ok_or("gh isn’t signed in.")?;
    let me = Person { username: viewer.login.clone(), name: viewer.name.clone().unwrap_or(viewer.login.clone()), avatar_url: viewer.avatar_url.clone() };

    let asked_ids: HashSet<String> = asked.1.iter().map(|n| n.id.clone()).collect();
    let open = unique(asked.1.into_iter().chain(mine.1)).iter().map(|n| build(n, &me.username, asked_ids.contains(&n.id), &host)).collect();
    let done = unique(done_a.1.into_iter().chain(done_b.1)).iter().map(|n| build(n, &me.username, false, &host)).collect();
    let (mine, mine_error) = match results.next().unwrap() {
        Ok(found) => (found.1.iter().map(|n| build(n, &me.username, false, &host)).collect(), None),
        Err(e) => (vec![], Some(e)),
    };
    Ok(QueueResult { setting: host, me, open, done, mine, mine_error })
}

fn search(cli: &Cli, query: &str, pages: usize, mine: bool) -> Result<(Option<Actor>, Vec<PullNode>), String> {
    let mut viewer = None;
    let mut nodes = Vec::new();
    let mut cursor: Option<String> = None;
    let q = search_query(mine);
    for _ in 0..pages {
        let payload: SearchPayload = cli.graphql(&q, &[("q", Some(query.to_string())), ("after", cursor.clone())], &[])?;
        viewer = payload.viewer;
        for node in payload.search.nodes.into_iter().flatten() {
            if node.get("id").is_some() {
                let pull: PullNode = serde_json::from_value(node).map_err(|e| format!("GitHub sent something unexpected: {e}"))?;
                nodes.push(pull);
            }
        }
        match (payload.search.page_info.has_next_page, payload.search.page_info.end_cursor) {
            (true, Some(next)) => cursor = Some(next),
            _ => break,
        }
    }
    Ok((viewer, nodes))
}

fn unique(nodes: impl Iterator<Item = PullNode>) -> Vec<PullNode> {
    let mut seen = HashSet::new();
    nodes.filter(|n| seen.insert(n.id.clone())).collect()
}

pub fn review_state(raw: &str) -> ReviewState {
    match raw {
        "APPROVED" => ReviewState::Approved,
        "CHANGES_REQUESTED" => ReviewState::RequestedChanges,
        "COMMENTED" => ReviewState::Reviewed,
        "DISMISSED" => ReviewState::Unapproved,
        "PENDING" => ReviewState::ReviewStarted,
        _ => ReviewState::Unknown,
    }
}

fn person(actor: Option<&Actor>) -> Person {
    match actor {
        None => Person::new("ghost", "Unknown"),
        Some(a) => Person { username: a.login.clone(), name: a.name.clone().unwrap_or(a.login.clone()), avatar_url: a.avatar_url.clone() },
    }
}

#[cfg(test)]
pub fn build_from_json(json: &str, me: &str, pending: bool) -> Result<MergeRequest, String> {
    let node: PullNode = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(build(&node, me, pending, ""))
}

fn build(node: &PullNode, me: &str, pending: bool, host: &str) -> MergeRequest {
    let is_me = |login: Option<&str>| login.is_some_and(|l| l.eq_ignore_ascii_case(me));

    let mut reviewers = Vec::new();
    let mut listed = HashSet::new();
    let mut requested_from_me = false;
    for request in node.review_requests.as_ref().map_or(&[][..], |n| &n.nodes) {
        let Some(r) = &request.requested_reviewer else { continue };
        if let Some(login) = &r.login {
            if is_me(Some(login)) {
                requested_from_me = true;
            }
            if !listed.insert(login.to_lowercase()) {
                continue;
            }
            reviewers.push(Reviewer {
                person: Person { username: login.clone(), name: r.name.clone().unwrap_or(login.clone()), avatar_url: r.avatar_url.clone() },
                state: ReviewState::Unreviewed,
                approved: false,
                kind: ReviewerKind::Person,
            });
        } else if let Some(slug) = &r.slug {
            if !listed.insert(format!("team:{slug}")) {
                continue;
            }
            let person = Person::new(slug, r.name.as_deref().unwrap_or(slug));
            reviewers.push(Reviewer { person, state: ReviewState::Unreviewed, approved: false, kind: ReviewerKind::Team });
        }
    }
    let mut my_review = None;
    let mut my_review_at = None;
    let mut my_review_oid = None;
    for review in node.latest_reviews.as_ref().map_or(&[][..], |n| &n.nodes) {
        let author = person(review.author.as_ref());
        let state = review_state(&review.state);
        if is_me(Some(&author.username)) {
            my_review = Some(state);
            my_review_at = review.submitted_at;
            my_review_oid = review.commit.as_ref().map(|c| c.oid.as_str());
        }
        if !listed.insert(author.username.to_lowercase()) {
            continue;
        }
        reviewers.push(Reviewer { person: author, state, approved: state == ReviewState::Approved, kind: ReviewerKind::Person });
    }
    let my_state = if pending || requested_from_me {
        if my_review == Some(ReviewState::Unapproved) { ReviewState::Unapproved } else { ReviewState::Unreviewed }
    } else {
        my_review.unwrap_or(ReviewState::Unknown)
    };

    // Commits landed after my review when the head isn't the commit I reviewed. A rebased old
    // commit keeps its old date, so the pull request's own last update stands for the push.
    let head_committed = node.commits.as_ref().and_then(|c| c.nodes.last()).and_then(|c| c.commit.committed_date);
    let pushed_since_review = match (my_review_at, my_review_oid, node.head_ref_oid.as_deref()) {
        (Some(reviewed), Some(reviewed_oid), Some(head)) if reviewed_oid != head => Some(head_committed.filter(|d| *d >= reviewed).unwrap_or(node.updated_at)),
        _ => None,
    };

    let events: Vec<&RequestEvent> =
        node.timeline_items.as_ref().map(|t| t.nodes.iter().flatten().filter(|e| e.created_at.is_some()).collect()).unwrap_or_default();
    let mut requests: Vec<&RequestEvent> = events.iter().copied().filter(|e| is_me(e.requested_reviewer.as_ref().and_then(|r| r.login.as_deref()))).collect();
    if requests.is_empty() {
        requests = events.iter().copied().filter(|e| e.requested_reviewer.as_ref().is_some_and(|r| r.slug.is_some())).collect();
    }
    requests.sort_by_key(|e| e.created_at);

    let state = match node.state.as_str() {
        "MERGED" => "merged",
        "CLOSED" => "closed",
        _ => "opened",
    };
    let checks = node.commits.as_ref().and_then(|c| c.nodes.last()).and_then(|c| c.commit.status_check_rollup.as_ref());
    let rollup = checks.map(|r| r.state.as_str());
    let failed_job = checks.and_then(|r| r.contexts.as_ref()).and_then(|c| c.nodes.iter().flatten().find_map(Check::failed)).map(String::from);
    let pipeline = match rollup {
        Some("SUCCESS") => Some(PipelineStatus::Success),
        Some("FAILURE" | "ERROR") => Some(PipelineStatus::Failed),
        Some("PENDING" | "EXPECTED") => Some(PipelineStatus::Running),
        _ => None,
    };
    let merge_status = match node.merge_state_status.as_deref() {
        Some("CLEAN" | "HAS_HOOKS") => Some("mergeable"),
        Some("DIRTY") => Some("conflict"),
        Some("BEHIND") => Some("need_rebase"),
        Some("BLOCKED") => Some("blocked_status"),
        Some("DRAFT") => Some("draft_status"),
        _ => None,
    };
    let labels = node
        .labels
        .as_ref()
        .map(|l| l.nodes.iter().map(|l| Label { title: l.name.clone(), color: format!("#{}", l.color), text_color: text_color(&l.color) }).collect())
        .unwrap_or_default();
    let approved_by = reviewers.iter().filter(|r| r.approved).map(|r| r.person.username.clone()).collect();
    MergeRequest {
        id: node.id.clone(),
        iid: node.number.to_string(),
        title: node.title.clone(),
        web_url: node.url.clone(),
        project_path: node.repository.name_with_owner.clone(),
        project_name: node.repository.name.clone(),
        author: person(node.author.as_ref()),
        created_at: node.created_at,
        updated_at: node.updated_at,
        merged_at: node.merged_at,
        closed_at: node.closed_at,
        state: state.into(),
        draft: node.is_draft,
        source_branch: node.head_ref_name.clone(),
        target_branch: node.base_ref_name.clone(),
        merge_status: merge_status.map(String::from),
        comment_count: node.total_comments_count.unwrap_or(0),
        description: node.body.clone().unwrap_or_default(),
        reviewers,
        approved_by,
        additions: node.additions,
        deletions: node.deletions,
        file_count: node.changed_files,
        pipeline,
        labels,
        requested_at: requests.last().and_then(|e| e.created_at).unwrap_or(node.created_at),
        first_requested_at: requests.first().and_then(|e| e.created_at).unwrap_or(node.created_at),
        requested_by: requests.last().map(|e| person(e.actor.as_ref())),
        requested_at_is_guess: requests.is_empty(),
        my_state,
        forge: Forge::Github,
        unresolved_threads: node.review_threads.as_ref().map(|t| t.nodes.iter().filter(|n| !n.is_resolved).count() as i64),
        failed_job,
        auto_merge: node.auto_merge_request.is_some(),
        merge_method: node.repository.viewer_default_merge_method.as_ref().map(|m| m.to_lowercase()),
        my_review_at,
        pushed_since_review,
        head_sha: node.head_ref_oid.clone(),
        source_project: node.head_repository.as_ref().map(|r| r.name_with_owner.clone()),
        default_branch: node.repository.default_branch_ref.as_ref().map(|b| b.name.clone()),
        host: Some(host.into()),
    }
}

pub fn text_color(hex: &str) -> String {
    let Some(value) = (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok()).flatten() else {
        return "#1f2328".into();
    };
    let channel = |shift: u32| {
        let c = ((value >> shift) & 0xFF) as f64 / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let luminance = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
    if luminance > 0.4 { "#1f2328".into() } else { "#ffffff".into() }
}

pub(super) fn stack_parts(item: &MergeRequest, direction: Direction, branch: &str) -> Result<Vec<Part>, String> {
    stack_parts_from_json(&item.cli().api(&[stack_path(item, direction, branch)], None)?)
}

pub(super) fn stack_path(item: &MergeRequest, direction: Direction, branch: &str) -> String {
    let filter = match direction {
        Direction::Below => {
            let owner = item.project_path.split('/').next().unwrap_or_default();
            format!("head={}", project_id(&format!("{owner}:{branch}")))
        }
        Direction::Above => format!("base={}", project_id(branch)),
    };
    format!("repos/{}/pulls?state=open&per_page=100&{filter}", item.project_path)
}

pub(super) fn stack_parts_from_json(raw: &[u8]) -> Result<Vec<Part>, String> {
    #[derive(Deserialize)]
    struct Pull {
        number: u64,
        title: String,
        html_url: String,
        state: String,
        draft: bool,
        head: Branch,
        base: Branch,
    }
    #[derive(Deserialize)]
    struct Branch {
        r#ref: String,
        repo: Option<Repository>,
    }
    #[derive(Deserialize)]
    struct Repository {
        id: u64,
    }
    let pulls: Vec<Pull> = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    Ok(pulls
        .into_iter()
        .map(|p| Part {
            iid: p.number.to_string(),
            title: p.title,
            url: p.html_url,
            state: if p.state == "open" { "opened".into() } else { p.state },
            draft: p.draft,
            source: p.head.r#ref,
            target: p.base.r#ref,
            source_in_project: p.head.repo.zip(p.base.repo).map(|(head, base)| head.id == base.id),
        })
        .collect())
}

fn base(item: &MergeRequest) -> String {
    format!("repos/{}/pulls/{}", item.project_path, item.iid)
}

#[derive(Deserialize)]
struct GhFile {
    filename: String,
    previous_filename: Option<String>,
    status: String,
    changes: i64,
    patch: Option<String>,
    sha: Option<String>,
}

const DIFF_PAGES: usize = 30;
const PATCH_LIMIT: usize = 400_000;
const EMPTY_BLOB: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";

fn candidate(f: &GhFile) -> bool {
    f.patch.is_none() && f.changes == 0 && !(f.sha.as_deref() == Some(EMPTY_BLOB) && matches!(f.status.as_str(), "added" | "removed"))
}

fn patch_bytes(files: &[GhFile]) -> usize {
    files.iter().filter_map(|f| f.patch.as_deref()).map(str::len).sum()
}

fn identity(f: &GhFile) -> (&str, &Option<String>, &str, &Option<String>) {
    (&f.filename, &f.previous_filename, &f.status, &f.sha)
}

fn part_of(chunk: &[GhFile], per: usize, page: usize, fetch: &impl Fn(usize, usize) -> Result<Vec<GhFile>, String>) -> Option<Vec<GhFile>> {
    let part = fetch(per, page).ok()?;
    (part.len() == chunk.len() && part.iter().map(identity).eq(chunk.iter().map(identity))).then_some(part)
}

fn flag(raw: &[GhFile], missing: &mut [bool]) {
    for (i, f) in raw.iter().enumerate() {
        missing[i] |= candidate(f);
    }
}

fn retry_chunk(chunk: &[GhFile], page: usize, k: usize, fetch: &impl Fn(usize, usize) -> Result<Vec<GhFile>, String>) -> Option<Vec<(GhFile, bool)>> {
    let mut part = part_of(chunk, 25, (page - 1) * 4 + 1 + k, fetch)?;
    let big = patch_bytes(&part) > PATCH_LIMIT;
    let mut missing: Vec<bool> = chunk.iter().zip(&part).map(|(o, p)| big && candidate(o) && candidate(p)).collect();
    if big {
        for (g, (group, flags)) in part.chunks_mut(5).zip(missing.chunks_mut(5)).enumerate() {
            if !flags.iter().any(|&m| m) {
                continue;
            }
            let Some(part5) = part_of(group, 5, (page - 1) * 20 + k * 5 + g + 1, fetch) else {
                continue;
            };
            let big5 = patch_bytes(&part5) > PATCH_LIMIT;
            for ((slot, flag), new) in group.iter_mut().zip(flags.iter_mut()).zip(part5) {
                if *flag {
                    *slot = new;
                    *flag = big5 && candidate(slot);
                }
            }
        }
    }
    Some(part.into_iter().zip(missing).collect())
}

fn gh_page(mut raw: Vec<GhFile>, page: usize, fetch: impl Fn(usize, usize) -> Result<Vec<GhFile>, String> + Sync, parallel: bool) -> Vec<FileDiff> {
    if patch_bytes(&raw) <= PATCH_LIMIT || !raw.iter().any(candidate) {
        return raw.into_iter().map(|f| gh_file(f, false)).collect();
    }
    let suspects: Vec<usize> = raw.chunks(25).enumerate().filter(|(_, c)| c.iter().any(candidate)).map(|(k, _)| k).collect();
    let work = |k: &usize| retry_chunk(&raw[k * 25..(k * 25 + 25).min(raw.len())], page, *k, &fetch);
    let parts = if parallel && suspects.len() > 1 { parallel_map(&suspects, 4, work) } else { suspects.iter().map(work).collect() };
    let mut missing = vec![false; raw.len()];
    for (k, part) in suspects.into_iter().zip(parts) {
        let start = k * 25;
        let end = (start + 25).min(raw.len());
        match part {
            Some(part) => {
                for ((slot, flag), (new, m)) in raw[start..end].iter_mut().zip(&mut missing[start..end]).zip(part) {
                    if candidate(slot) {
                        *slot = new;
                        *flag = m;
                    }
                }
            }
            None => flag(&raw[start..end], &mut missing[start..end]),
        }
    }
    raw.into_iter().zip(missing).map(|(f, m)| gh_file(f, m)).collect()
}

pub fn diffs(item: &MergeRequest, disk: Option<&Disk>) -> Result<(Vec<FileDiff>, Option<DiffRefs>), String> {
    for attempt in 0..2 {
        let before = refs(item).ok();
        if attempt == 0
            && let (Some(disk), Some(fresh)) = (disk, before.as_ref())
            && let Some(files) = disk.read_files(item, fresh, DIFF_PAGES * 100)
        {
            return Ok((files, Some(fresh.clone())));
        }
        let files = files(item)?;
        let after = refs(item).ok();
        if before == after {
            return Ok((files, after));
        }
    }
    Ok((files(item)?, None))
}

fn files(item: &MergeRequest) -> Result<Vec<FileDiff>, String> {
    let cli = item.cli();
    let path = format!("{}/files", base(item));
    let fetch = |per: usize, page: usize| -> Result<Vec<GhFile>, String> { cli.api_json(&format!("{path}?per_page={per}&page={page}")) };
    let mut all = Vec::new();
    for page in 1..=DIFF_PAGES {
        let raw = fetch(100, page)?;
        let n = raw.len();
        all.extend(gh_page(raw, page, &fetch, true));
        if n < 100 {
            break;
        }
    }
    Ok(all)
}

fn gh_file(f: GhFile, missing: bool) -> FileDiff {
    let digest = f.sha.as_deref().filter(|s| missing && !s.is_empty()).map(|sha| fnv1a(&format!("\0missing\0{sha}\0{}", f.status)));
    let file = FileDiff {
        old_path: f.previous_filename.unwrap_or(f.filename.clone()),
        new_path: f.filename,
        too_large: f.patch.is_none() && f.changes > 0,
        diff: f.patch.unwrap_or_default(),
        new_file: f.status == "added",
        renamed_file: f.status == "renamed",
        deleted_file: f.status == "removed",
        missing,
        collapsed: false,
        generated_file: false,
        lines: Vec::new(),
        added: 0,
        removed: 0,
        digest: 0,
    }
    .prepared();
    FileDiff { digest: digest.unwrap_or(file.digest), ..file }
}

#[derive(Deserialize)]
struct GhCommit {
    sha: String,
    commit: GhCommitBody,
    author: Option<GhCommitAuthor>,
}

#[derive(Deserialize)]
struct GhCommitBody {
    message: String,
    author: GhCommitWriter,
}

#[derive(Deserialize)]
struct GhCommitWriter {
    name: String,
    date: Date,
}

#[derive(Deserialize)]
struct GhCommitAuthor {
    login: String,
    avatar_url: Option<String>,
}

/// A request's commits, oldest first, with no files yet. GitHub lists a pull request's first
/// 250 commits and no more; the pull request's own count says whether it has more.
pub fn list_commits(item: &MergeRequest) -> Result<(Vec<Commit>, Option<Cut>), String> {
    let cli = item.cli();
    let (commits, _) = pages(3, |per, page| commit_list(&cli.api(&[format!("{}/commits?per_page={per}&page={page}", base(item))], None)?))?;
    let cut = if commits.len() >= 250 {
        #[derive(Deserialize)]
        struct Pull {
            commits: usize,
        }
        let pull: Pull = cli.api_json(&base(item))?;
        (pull.commits > commits.len()).then_some(Cut::Newest)
    } else {
        None
    };
    Ok((commits, cut))
}

pub fn files_of_commit(item: &MergeRequest, sha: &str) -> Result<(Vec<FileDiff>, bool), String> {
    let cli = item.cli();
    let path = format!("repos/{}/commits/{sha}", item.project_path);
    let fetch = |per: usize, page: usize| {
        let raw = cli.api(&[format!("{path}?per_page={per}&page={page}")], None)?;
        commit_payload(&raw)
    };
    pages(5, |per, page| {
        let raw = fetch(per, page)?;
        Ok(if per == 100 { gh_page(raw, page, &fetch, false) } else { raw.into_iter().map(|f| gh_file(f, false)).collect() })
    })
}

fn commit(c: GhCommit) -> Commit {
    let writer = c.commit.author;
    let author = match c.author {
        Some(a) => Person { username: a.login, name: writer.name, avatar_url: a.avatar_url },
        None => Person::new(&writer.name, &writer.name),
    };
    Commit::new(c.sha, &c.commit.message, author, writer.date, Vec::new())
}

pub fn commit_list(raw: &[u8]) -> Result<Vec<Commit>, String> {
    let list: Vec<GhCommit> = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    Ok(list.into_iter().map(commit).collect())
}

fn commit_payload(raw: &[u8]) -> Result<Vec<GhFile>, String> {
    #[derive(Deserialize)]
    struct Payload {
        #[serde(default)]
        files: Vec<GhFile>,
    }
    let payload: Payload = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    Ok(payload.files)
}

#[cfg(test)]
pub fn commit_files(raw: &[u8]) -> Result<Vec<FileDiff>, String> {
    Ok(commit_payload(raw)?.into_iter().map(|f| gh_file(f, false)).collect())
}

fn refs(item: &MergeRequest) -> Result<DiffRefs, String> {
    #[derive(Deserialize)]
    struct Ref {
        sha: String,
    }
    #[derive(Deserialize)]
    struct Payload {
        base: Ref,
        head: Ref,
    }
    let p: Payload = item.cli().api_json(&base(item))?;
    Ok(DiffRefs { base_sha: p.base.sha.clone(), start_sha: p.base.sha, head_sha: p.head.sha })
}

#[derive(Deserialize)]
struct GhUser {
    login: String,
}

#[derive(Deserialize)]
struct GhComment {
    id: i64,
    body: Option<String>,
    user: Option<GhUser>,
    created_at: Date,
    path: Option<String>,
    line: Option<i64>,
    original_line: Option<i64>,
    side: Option<String>,
    start_line: Option<i64>,
    original_start_line: Option<i64>,
    start_side: Option<String>,
    original_commit_id: Option<String>,
    in_reply_to_id: Option<i64>,
    pull_request_review_id: Option<i64>,
    node_id: Option<String>,
}

#[derive(Deserialize)]
struct GhReview {
    id: i64,
    body: Option<String>,
    user: Option<GhUser>,
    state: String,
    submitted_at: Option<Date>,
}

fn user(u: Option<&GhUser>) -> Person {
    let login = u.map_or("ghost", |u| &u.login);
    Person::new(login, if u.is_some() { login } else { "Unknown" })
}

pub fn discussions(item: &MergeRequest) -> Result<(Vec<Discussion>, bool), String> {
    let repo = format!("repos/{}", item.project_path);
    let (issue_path, line_path, review_path) =
        (format!("{repo}/issues/{}/comments", item.iid), format!("{}/comments", base(item)), format!("{}/reviews", base(item)));
    let item2 = item.clone();
    let (a, b, c) = (item.cli(), item.cli(), item.cli());
    let issue = std::thread::spawn(move || paged_rest::<GhComment>(&a, &issue_path, 10));
    let lines = std::thread::spawn(move || paged_rest::<GhComment>(&b, &line_path, 10));
    let reviews = std::thread::spawn(move || paged_rest::<GhReview>(&c, &review_path, 5));
    let resolution = std::thread::spawn(move || resolved_threads(&item2));
    let comments = issue.join().unwrap()?;
    let lines = lines.join().unwrap()?;
    let summaries = reviews.join().unwrap()?;
    let resolved = resolution.join().unwrap();
    // My pending review, which only I can see: its comments come from the review itself.
    let pending = match summaries.iter().find(|r| r.state == "PENDING") {
        Some(review) => {
            let comments: Vec<GhComment> = paged_rest(&item.cli(), &format!("{}/reviews/{}/comments", base(item), review.id), 5)?;
            Some((review.id, comments))
        }
        None => None,
    };
    let has_pending_review = pending.is_some();
    Ok((threads_of(comments, lines, summaries, resolved, pending), has_pending_review))
}

#[cfg(test)]
pub fn discussions_from_json(
    issue: &str,
    lines: &str,
    reviews: &str,
    resolved: HashMap<i64, (String, bool)>,
    pending: Option<&str>,
) -> Result<Vec<Discussion>, String> {
    let parse = |raw: &str| serde_json::from_str::<Vec<GhComment>>(raw).map_err(|e| e.to_string());
    let summaries: Vec<GhReview> = serde_json::from_str(reviews).map_err(|e| e.to_string())?;
    let pending = match (pending, summaries.iter().find(|r| r.state == "PENDING")) {
        (Some(raw), Some(review)) => Some((review.id, parse(raw)?)),
        _ => None,
    };
    Ok(threads_of(parse(issue)?, parse(lines)?, summaries, Some(resolved), pending))
}

fn threads_of(
    comments: Vec<GhComment>,
    mut lines: Vec<GhComment>,
    summaries: Vec<GhReview>,
    resolved: Option<HashMap<i64, (String, bool)>>,
    pending: Option<(i64, Vec<GhComment>)>,
) -> Vec<Discussion> {
    if let Some((review, _)) = &pending {
        lines.retain(|c| c.pull_request_review_id != Some(*review));
    }

    let mut threads: Vec<Discussion> =
        comments.iter().map(|c| Discussion { id: format!("ic-{}", c.id), individual_note: true, notes: vec![note(c, None)], node_id: None }).collect();
    for review in &summaries {
        let body = review.body.as_deref().unwrap_or("").trim();
        let Some(at) = review.submitted_at else { continue };
        if body.is_empty() {
            continue;
        }
        let verdict = match review.state.as_str() {
            "APPROVED" => APPROVED,
            "CHANGES_REQUESTED" => CHANGES_REQUESTED,
            _ => "",
        };
        threads.push(Discussion {
            id: format!("rv-{}", review.id),
            individual_note: true,
            notes: vec![Note {
                id: review.id,
                body: format!("{verdict}{body}"),
                author: user(review.user.as_ref()),
                created_at: at,
                system: false,
                resolvable: None,
                resolved: None,
                position: None,
                pending: false,
                node_id: None,
            }],
            node_id: None,
        });
    }
    lines.sort_by_key(|c| c.created_at);
    let mut order = Vec::new();
    let mut grouped: HashMap<i64, Vec<&GhComment>> = HashMap::new();
    for c in &lines {
        let root = c.in_reply_to_id.unwrap_or(c.id);
        if !grouped.contains_key(&root) {
            order.push(root);
        }
        grouped.entry(root).or_default().push(c);
    }
    for root in order {
        let notes = &grouped[&root];
        let position = line_position(notes[0]);
        let thread = resolved.as_ref().and_then(|r| r.get(&root));
        let is_resolved = thread.map(|t| t.1);
        threads.push(Discussion {
            id: format!("rc-{root}"),
            individual_note: false,
            notes: notes.iter().map(|c| Note { resolvable: Some(is_resolved.is_some()), resolved: is_resolved, ..note(c, Some(position.clone())) }).collect(),
            node_id: thread.map(|t| t.0.clone()),
        });
    }
    threads.sort_by_key(|t| t.notes.first().map(|n| n.created_at));
    let Some((_, drafts)) = pending else { return threads };
    for c in &drafts {
        let draft = Note { pending: true, node_id: c.node_id.clone(), ..note(c, Some(line_position(c))) };
        let home = c.in_reply_to_id.and_then(|to| threads.iter_mut().find(|t| t.id.starts_with("rc-") && t.notes.iter().any(|n| n.id == to)));
        match home {
            Some(thread) => thread.notes.push(draft),
            None => threads.push(Discussion { id: format!("pc-{}", c.id), individual_note: false, notes: vec![draft], node_id: None }),
        }
    }
    threads
}

fn line_position(c: &GhComment) -> Position {
    let left = c.side.as_deref() == Some("LEFT");
    let outdated = c.line.is_none();
    Position {
        new_path: c.path.clone(),
        old_path: c.path.clone(),
        new_line: if outdated { c.original_line } else { c.line.filter(|_| !left) },
        old_line: c.line.filter(|_| left),
        head_sha: if outdated { Some(c.original_commit_id.clone().unwrap_or("outdated".into())) } else { None },
        line_range: line_range(c),
    }
}

fn line_range(c: &GhComment) -> Option<LineRange> {
    let (first, last) = if c.line.is_some() { (c.start_line?, c.line?) } else { (c.original_start_line?, c.original_line?) };
    let end = |number: i64, side: Option<&str>| {
        let left = side == Some("LEFT");
        RangeEnd { line_code: None, kind: Some(if left { "old" } else { "new" }.into()), old_line: left.then_some(number), new_line: (!left).then_some(number) }
    };
    Some(LineRange { start: end(first, c.start_side.as_deref().or(c.side.as_deref())), end: end(last, c.side.as_deref()) })
}

fn note(c: &GhComment, position: Option<Position>) -> Note {
    Note {
        id: c.id,
        body: c.body.clone().unwrap_or_default(),
        author: user(c.user.as_ref()),
        created_at: c.created_at,
        system: false,
        resolvable: None,
        resolved: None,
        position,
        pending: false,
        node_id: None,
    }
}

/// Each line thread's node id and whether it's resolved, by its first comment's ID. REST doesn't
/// say, so it's one GraphQL query; without it threads show no resolved state and can't be resolved.
fn resolved_threads(item: &MergeRequest) -> Option<HashMap<i64, (String, bool)>> {
    #[derive(Deserialize)]
    struct Payload {
        repository: Option<RepoT>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RepoT {
        pull_request: Option<PullT>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PullT {
        review_threads: Nodes<ThreadT>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ThreadT {
        id: String,
        is_resolved: bool,
        comments: Nodes<CommentT>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct CommentT {
        #[serde(alias = "databaseId")]
        full_database_id: Value,
    }
    let (owner, name) = item.project_path.split_once('/')?;
    let number: i64 = item.iid.parse().ok()?;
    let vars = [("owner", Some(owner.into())), ("name", Some(name.into()))];
    let payload: Payload =
        item.cli().graphql_sparing(&[COMMENT_NUMBER], |lacking| with_comment_number(REVIEW_THREADS, lacking), &vars, &[("number", number)]).ok()?;
    let threads = payload.repository?.pull_request?.review_threads.nodes;
    Some(threads.into_iter().filter_map(|t| Some((database_id(&t.comments.nodes.first()?.full_database_id)?, (t.id, t.is_resolved)))).collect())
}

pub(super) fn database_id(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

pub fn approve(item: &MergeRequest, sha: &str) -> Result<(), String> {
    post_review(item, &review_of(Verdict::Approve, "", Some(sha)))
}

pub(super) fn review_of(verdict: Verdict, body: &str, sha: Option<&str>) -> Value {
    let mut review = json!({ "event": verdict.event() });
    if !body.is_empty() {
        review["body"] = json!(body);
    }
    if let (Verdict::Approve, Some(sha)) = (verdict, sha) {
        review["commit_id"] = json!(sha);
    }
    review
}

/// Whether GitHub refused a review because its commit isn't one of the pull request's any more
/// (a force-push drops it), a 422 about `commit_id`, or a merge because the head isn't the
/// commit's: "Head branch was modified. Review and try the merge again."
pub(super) fn head_moved(error: &str) -> bool {
    let error = error.to_lowercase();
    error.contains("commit_id")
        || error.contains("commit sha") && error.contains("not part of")
        || error.contains("head branch was modified")
        || error.contains("expected head")
}

fn post_review(item: &MergeRequest, review: &Value) -> Result<(), String> {
    item.cli().send(&format!("{}/reviews", base(item)), "POST", review).map(drop)
}

/// GitHub has no "revoke approval"; the closest is dismissing my approving review, which the
/// repository has to allow me (maintainers and admins can).
pub fn unapprove(item: &MergeRequest) -> Result<(), String> {
    let me: GhUser = item.cli().api_json("user")?;
    let reviews: Vec<GhReview> = paged_rest(&item.cli(), &format!("{}/reviews", base(item)), 5)?;
    let mine = reviews
        .iter()
        .rev()
        .find(|r| r.state == "APPROVED" && r.user.as_ref().is_some_and(|u| u.login.eq_ignore_ascii_case(&me.login)))
        .ok_or("There’s no approval of yours to revoke.")?;
    item.cli().send(&format!("{}/reviews/{}/dismissals", base(item), mine.id), "PUT", &json!({ "message": "Approval revoked.", "event": "DISMISS" })).map(drop)
}

/// Merges the commit `sha` the way the repository merges for me (a merge commit when that's
/// unknown). GitHub refuses with a 409 when it isn't the head any more.
pub fn merge(item: &MergeRequest, sha: &str) -> Result<(), String> {
    let method = item.merge_method.as_deref().unwrap_or("merge");
    item.cli().send(&format!("{}/merge", base(item)), "PUT", &json!({ "merge_method": method, "sha": sha })).map(drop)
}

/// Has GitHub merge it once its requirements are met, or with none turns that off. GitHub refuses
/// when the head isn't `at` as it's turned on, but later pushes don't turn it off, unless they're
/// by someone who can't write to the repository.
pub fn set_auto_merge(item: &MergeRequest, at: Option<&str>) -> Result<(), String> {
    let query = if at.is_some() {
        let method = item.merge_method.as_deref().unwrap_or("merge").to_uppercase();
        format!(
            "mutation($id: ID!, $head: GitObjectID!) {{ enablePullRequestAutoMerge(input: {{ pullRequestId: $id, mergeMethod: {method}, expectedHeadOid: $head }}) {{ clientMutationId }} }}"
        )
    } else {
        "mutation($id: ID!) { disablePullRequestAutoMerge(input: { pullRequestId: $id }) { clientMutationId } }".to_string()
    };
    item.cli().graphql::<Value>(&query, &[("id", Some(item.id.clone())), ("head", at.map(String::from))], &[]).map(drop)
}

pub fn mark_ready(item: &MergeRequest) -> Result<(), String> {
    let query = "mutation($id: ID!) { markPullRequestReadyForReview(input: { pullRequestId: $id }) { clientMutationId } }";
    item.cli().graphql::<Value>(query, &[("id", Some(item.id.clone()))], &[]).map(drop)
}

pub fn retarget(item: &MergeRequest, branch: &str) -> Result<(), String> {
    item.cli().send(&base(item), "PATCH", &json!({ "base": branch })).map(drop)
}

pub fn comment(item: &MergeRequest, body: &str) -> Result<(), String> {
    item.cli().send(&format!("repos/{}/issues/{}/comments", item.project_path, item.iid), "POST", &json!({ "body": body })).map(drop)
}

pub fn comment_on_line(item: &MergeRequest, file: &FileDiff, line: &DiffLine, from: Option<&CommentRange>, refs: &DiffRefs, body: &str) -> LineCommentAnswer {
    let sent = review_comment(file, line, from, refs, body)?;
    let raw = item.cli().send(&format!("{}/comments", base(item)), "POST", &sent)?;
    let Ok(answer) = serde_json::from_slice::<Value>(&raw) else { return Ok(None) };
    if answer.get("commit_id").is_some_and(|c| c != &sent["commit_id"]) {
        return Ok(None);
    }
    let same = ["path", "line", "side", "start_line", "start_side"].iter().all(|k| same_field(&answer, &sent, &[k]));
    if !same || answer["body"].as_str().is_none_or(str::is_empty) {
        return Ok(None);
    }
    let Ok(comment) = serde_json::from_value::<GhComment>(answer) else { return Ok(None) };
    let mut threads = threads_of(vec![], vec![comment], vec![], None, None);
    Ok((threads.len() == 1).then(|| threads.remove(0)))
}

pub(super) fn review_comment(file: &FileDiff, line: &DiffLine, from: Option<&CommentRange>, refs: &DiffRefs, body: &str) -> Result<Value, String> {
    let (number, side) = side_in(line, from)?;
    let mut comment = json!({ "body": body, "commit_id": refs.head_sha, "path": file.new_path, "line": number, "side": side });
    if let Some(range) = from {
        let (start, start_side) = side_in(&range.first, from)?;
        comment["start_line"] = json!(start);
        comment["start_side"] = json!(start_side);
    }
    Ok(comment)
}

fn side_in(line: &DiffLine, range: Option<&CommentRange>) -> Result<(i64, &'static str), String> {
    match (range, line.old_number) {
        (Some(range), Some(old)) if range.old_side && line.kind != LineKind::Added => Ok((old, "LEFT")),
        _ => side_of(line),
    }
}

fn side_of(line: &DiffLine) -> Result<(i64, &'static str), String> {
    let left = line.kind == LineKind::Removed;
    let number = if left { line.old_number } else { line.new_number }.ok_or("GitHub can’t place a comment on that line.")?;
    Ok((number, if left { "LEFT" } else { "RIGHT" }))
}

pub fn reply(item: &MergeRequest, thread: &Discussion, body: &str) -> Result<(), String> {
    match (thread.id.strip_prefix("rc-"), thread.notes.first()) {
        (Some(_), Some(root)) => item.cli().send(&format!("{}/comments/{}/replies", base(item), root.id), "POST", &json!({ "body": body })).map(drop),
        // Conversation comments aren't threaded on GitHub; a reply is a new comment.
        _ => comment(item, body),
    }
}

pub fn set_resolved(item: &MergeRequest, thread: &Discussion, resolved: bool) -> Result<(), String> {
    let id = thread.node_id.clone().ok_or("GitHub didn’t say which thread this is. Refresh, then try again.")?;
    let query = if resolved {
        "mutation($id: ID!) { resolveReviewThread(input: { threadId: $id }) { clientMutationId } }"
    } else {
        "mutation($id: ID!) { unresolveReviewThread(input: { threadId: $id }) { clientMutationId } }"
    };
    item.cli().graphql::<Value>(query, &[("id", Some(id))], &[]).map(drop)
}

// A review in progress is GitHub's one PENDING review per person per pull request: comments go
// into it, and submitting it posts them all with the verdict.

/// My pending review on a pull request: its node id, and the commit it was started on, which
/// is the one GitHub records it against when it's submitted.
struct Pending {
    id: String,
    commit: Option<String>,
}

fn pending_review(item: &MergeRequest) -> Result<Option<Pending>, String> {
    #[derive(Deserialize)]
    struct Payload {
        node: Option<PullT>,
    }
    #[derive(Deserialize)]
    struct PullT {
        reviews: Option<Nodes<ReviewT>>,
    }
    #[derive(Deserialize)]
    struct ReviewT {
        id: String,
        commit: Option<CommitT>,
    }
    #[derive(Deserialize)]
    struct CommitT {
        oid: String,
    }
    let query = "query($id: ID!) { node(id: $id) { ... on PullRequest { reviews(states: PENDING, first: 1) { nodes { id commit { oid } } } } } }";
    let payload: Payload = item.cli().graphql(query, &[("id", Some(item.id.clone()))], &[])?;
    let review = payload.node.and_then(|p| p.reviews).and_then(|r| r.nodes.into_iter().next());
    Ok(review.map(|r| Pending { id: r.id, commit: r.commit.map(|c| c.oid) }))
}

pub(super) const PENDING_ELSEWHERE: &str = "The pending review is on another commit.";

pub fn draft_on_line(item: &MergeRequest, file: &FileDiff, line: &DiffLine, from: Option<&CommentRange>, refs: &DiffRefs, body: &str) -> Result<(), String> {
    let (number, side) = side_in(line, from)?;
    let mut vars = vec![("path", Some(file.new_path.clone())), ("side", Some(side.to_string())), ("body", Some(body.to_string()))];
    let mut numbers = vec![("line", number)];
    if let Some(range) = from {
        let (start, start_side) = side_in(&range.first, from)?;
        vars.push(("startSide", Some(start_side.to_string())));
        numbers.push(("startLine", start));
    }
    let review = pending_review(item)?;
    match &review {
        Some(review) => vars.push(("review", Some(review.id.clone()))),
        None => {
            vars.push(("pull", Some(item.id.clone())));
            vars.push(("commit", Some(refs.head_sha.clone())));
        }
    }
    item.cli().graphql::<Value>(&draft_thread(review.is_some(), from.is_some()), &vars, &numbers).map(drop)
}

pub(super) const START_PENDING_REVIEW: &str = "mutation($pull: ID!) {
    addPullRequestReview(input: { pullRequestId: $pull }) { pullRequestReview { id } }
}";

pub(super) const DRAFT_REPLY: &str = "mutation($review: ID!, $thread: ID!, $body: String!) {
    addPullRequestReviewThreadReply(input: { pullRequestReviewId: $review, pullRequestReviewThreadId: $thread, body: $body }) {
        comment { id fullDatabaseId }
    }
}";

pub fn draft_reply(item: &MergeRequest, thread: &Discussion, body: &str) -> Result<(i64, String), String> {
    let thread = thread.node_id.clone().ok_or("GitHub didn’t say which thread this is. Refresh, then try again.")?;
    let cli = item.cli();
    let review = match pending_review(item)? {
        Some(review) => review.id,
        None => {
            let data: Value = cli.graphql(START_PENDING_REVIEW, &[("pull", Some(item.id.clone()))], &[])?;
            data["addPullRequestReview"]["pullRequestReview"]["id"].as_str().ok_or("GitHub didn’t return the new review’s ID.")?.to_string()
        }
    };
    let vars = [("review", Some(review)), ("thread", Some(thread)), ("body", Some(body.into()))];
    // A schema without the field refuses the mutation before running it, so going again by the
    // older name never holds the reply twice.
    let data: Value = cli.graphql_sparing(&[COMMENT_NUMBER], |lacking| with_comment_number(DRAFT_REPLY, lacking), &vars, &[])?;
    let comment = &data["addPullRequestReviewThreadReply"]["comment"];
    let number = database_id(&comment[COMMENT_NUMBER]).or_else(|| database_id(&comment["databaseId"]));
    match (number, comment["id"].as_str()) {
        (Some(id), Some(node)) => Ok((id, node.to_string())),
        _ => Err("GitHub didn’t return the pending reply’s ID. Refresh before trying again.".into()),
    }
}

pub(super) fn draft_thread(pending: bool, ranged: bool) -> String {
    let (start_vars, start) = if ranged { (", $startLine: Int!, $startSide: DiffSide!", ", startLine: $startLine, startSide: $startSide") } else { ("", "") };
    if pending {
        format!(
            "mutation($review: ID!, $path: String!, $line: Int!, $side: DiffSide!, $body: String!{start_vars}) {{
                addPullRequestReviewThread(input: {{ pullRequestReviewId: $review, path: $path, line: $line, side: $side, body: $body{start} }}) {{ clientMutationId }}
            }}"
        )
    } else {
        format!(
            "mutation($pull: ID!, $commit: GitObjectID!, $path: String!, $line: Int!, $side: DiffSide!, $body: String!{start_vars}) {{
                addPullRequestReview(input: {{ pullRequestId: $pull, commitOID: $commit, threads: [{{ path: $path, line: $line, side: $side, body: $body{start} }}] }}) {{ clientMutationId }}
            }}"
        )
    }
}

pub fn edit_draft(item: &MergeRequest, note: &Note, body: &str) -> Result<(), String> {
    let id = note.node_id.clone().ok_or("GitHub didn’t say which comment this is. Refresh, then try again.")?;
    let query =
        "mutation($id: ID!, $body: String!) { updatePullRequestReviewComment(input: { pullRequestReviewCommentId: $id, body: $body }) { clientMutationId } }";
    item.cli().graphql::<Value>(query, &[("id", Some(id)), ("body", Some(body.to_string()))], &[]).map(drop)
}

pub fn delete_draft(item: &MergeRequest, note: &Note) -> Result<(), String> {
    let id = note.node_id.clone().ok_or("GitHub didn’t say which comment this is. Refresh, then try again.")?;
    let query = "mutation($id: ID!) { deletePullRequestReviewComment(input: { id: $id }) { clientMutationId } }";
    item.cli().graphql::<Value>(query, &[("id", Some(id))], &[]).map(drop)
}

/// Submits my pending review with the verdict, or with none pending, posts a review that's
/// only the verdict and the summary. A pending review was started on a commit, and submitting
/// one takes none (neither the REST call nor the mutation): GitHub records it against the commit
/// it was started on. So one started on any commit but `sha`, the one the reviewer read, is
/// never submitted as an approval (`PENDING_ELSEWHERE`); a review made here is given `sha`.
pub fn submit_review(item: &MergeRequest, verdict: Verdict, body: &str, sha: Option<&str>) -> Result<(), String> {
    if verdict == Verdict::Approve && sha.is_none() {
        return Err(super::store::NOT_LOADED.into());
    }
    let body = body.trim();
    match pending_review(item)? {
        Some(review) if verdict == Verdict::Approve && review.commit.as_deref() != sha => Err(PENDING_ELSEWHERE.into()),
        Some(review) => {
            let query = "mutation($review: ID!, $event: PullRequestReviewEvent!, $body: String) {
                submitPullRequestReview(input: { pullRequestReviewId: $review, event: $event, body: $body }) { clientMutationId }
            }";
            let body = (!body.is_empty()).then(|| body.to_string());
            item.cli().graphql::<Value>(query, &[("review", Some(review.id)), ("event", Some(verdict.event().into())), ("body", body)], &[]).map(drop)
        }
        None => post_review(item, &review_of(verdict, body, sha)),
    }
}

/// A file's bytes at a commit, as they are: the raw media type skips the JSON and its base64.
/// The commit can be on a fork's branch: the base repository keeps each pull request's head.
pub fn file_at(item: &MergeRequest, path: &str, sha: &str) -> Result<Vec<u8>, String> {
    item.cli().api(&file_args(&item.project_path, path, sha), None)
}

/// What `gh api` is given for the bytes of `path` as it stands at `rev` (a commit, a branch or a
/// tag) in `project` ("owner/repo"). The media type is the one without `+json`: asked for the
/// documented `application/vnd.github.raw+json`, `gh` reads a picture's bytes as text and prints
/// nothing ("transform: short source buffer").
pub(super) fn file_args(project: &str, path: &str, rev: &str) -> Vec<String> {
    let path = super::forge::encode_path(path, true);
    let rev = super::forge::encode_path(rev, false);
    ["-H", "Accept: application/vnd.github.raw", &format!("repos/{project}/contents/{path}?ref={rev}")].into_iter().map(String::from).collect()
}

/// What's typed goes in `$search`: `gh` takes the query itself as `query`, and refuses a second.
const PEOPLE: &str = "query($owner: String!, $name: String!, $search: String) {
      repository(owner: $owner, name: $name) {
        assignableUsers(query: $search, first: 100) { nodes { login name avatarUrl } }
      }
    }";

#[derive(Deserialize)]
struct PeoplePayload {
    repository: Option<PeopleRepo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PeopleRepo {
    assignable_users: Nodes<Option<Actor>>,
}

pub fn find_people(item: &MergeRequest, query: &str) -> Result<Vec<Person>, String> {
    let (owner, name) = item.project_path.split_once('/').ok_or("GitHub didn’t say whose repository this is.")?;
    let query = query.trim();
    let vars = [("owner", Some(owner.to_string())), ("name", Some(name.to_string())), ("search", (!query.is_empty()).then(|| query.to_string()))];
    let payload: PeoplePayload = item.cli().graphql(PEOPLE, &vars, &[])?;
    Ok(people_of(payload))
}

fn people_of(payload: PeoplePayload) -> Vec<Person> {
    let users = payload.repository.map(|r| r.assignable_users.nodes).unwrap_or_default();
    users.into_iter().flatten().map(|a| person(Some(&a))).collect()
}

#[cfg(test)]
pub fn people_from_json(json: &str) -> Result<Vec<Person>, String> {
    let payload: PeoplePayload = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(people_of(payload))
}

pub fn review_requests(item: &MergeRequest) -> Result<ReviewRequests, String> {
    review_requests_from_json(&item.cli().api(&[base(item)], None)?)
}

pub fn review_requests_from_json(raw: &[u8]) -> Result<ReviewRequests, String> {
    #[derive(Deserialize)]
    struct Now {
        state: String,
        requested_reviewers: Vec<Login>,
    }
    #[derive(Deserialize)]
    struct Login {
        login: String,
    }
    let now: Now = serde_json::from_slice(raw).map_err(|e| format!("GitHub sent something unexpected: {e}"))?;
    Ok(ReviewRequests { open: now.state == "open", people: now.requested_reviewers.into_iter().map(|r| r.login).collect() })
}

/// The body naming who a review request is for. A team goes by its slug in a list of its own;
/// withdrawing wants `reviewers` there even when it's empty.
pub fn reviewer_request(name: &str, team: bool) -> Value {
    if team { json!({ "reviewers": [], "team_reviewers": [name] }) } else { json!({ "reviewers": [name] }) }
}

fn requested_reviewers(item: &MergeRequest, method: &str, name: &str, team: bool) -> Result<(), String> {
    item.cli().send(&format!("{}/requested_reviewers", base(item)), method, &reviewer_request(name, team)).map(drop)
}

pub fn add_reviewer(item: &MergeRequest, login: &str) -> Result<(), String> {
    requested_reviewers(item, "POST", login, false)
}

/// Withdraws a pending request. Someone who already reviewed stays listed whatever is sent, so
/// that's said rather than seeming to work.
pub fn remove_reviewer(item: &MergeRequest, reviewer: &Reviewer) -> Result<(), String> {
    if reviewer.state != ReviewState::Unreviewed {
        return Err(format!("{} already reviewed it, and GitHub keeps everyone who reviewed on the list.", reviewer.person.name));
    }
    requested_reviewers(item, "DELETE", &reviewer.person.username, reviewer.kind == ReviewerKind::Team)
}

/// Requests another review. Asking someone whose request is still pending changes nothing on
/// GitHub, so that request is withdrawn and made again, which notifies them.
pub fn ask_again(item: &MergeRequest, reviewer: &Reviewer) -> Result<(), String> {
    if reviewer.state == ReviewState::Unreviewed {
        requested_reviewers(item, "DELETE", &reviewer.person.username, reviewer.kind == ReviewerKind::Team)?;
    }
    requested_reviewers(item, "POST", &reviewer.person.username, reviewer.kind == ReviewerKind::Team)
}

/// Merges the base branch into the head. GitHub does it in the background; a short wait lets
/// the refresh after it see the new commit more often than not.
pub fn update_branch(item: &MergeRequest) -> Result<(), String> {
    item.cli().send(&format!("{}/update-branch", base(item)), "PUT", &json!({}))?;
    std::thread::sleep(std::time::Duration::from_secs(3));
    Ok(())
}

pub fn set_open(item: &MergeRequest, open: bool) -> Result<(), String> {
    item.cli().send(&base(item), "PATCH", &json!({ "state": if open { "open" } else { "closed" } })).map(drop)
}

pub fn description(item: &MergeRequest) -> Result<Described, String> {
    #[derive(Deserialize)]
    struct Now {
        body: Option<String>,
    }
    let now: Now = serde_json::from_slice(&item.cli().api(&[base(item)], None)?).map_err(|e| format!("GitHub sent something unexpected: {e}"))?;
    Ok(Described { text: now.body.unwrap_or_default(), version: None })
}

pub fn edit(item: &MergeRequest, title: Option<&str>, description: Option<&str>) -> Result<(), String> {
    let mut body = json!({});
    if let Some(title) = title {
        body["title"] = json!(title);
    }
    if let Some(description) = description {
        body["body"] = json!(description);
    }
    item.cli().send(&base(item), "PATCH", &body).map(drop)
}

const APPROVED: &str = "**Approved**\n\n";
const CHANGES_REQUESTED: &str = "**Requested changes**\n\n";

pub fn note_endpoint(item: &MergeRequest, thread: &Discussion, note: &Note) -> Result<(String, &'static str), String> {
    let repo = format!("repos/{}", item.project_path);
    match thread.id.split('-').next().unwrap_or_default() {
        "ic" => Ok((format!("{repo}/issues/comments/{}", note.id), "PATCH")),
        "rc" => Ok((format!("{repo}/pulls/comments/{}", note.id), "PATCH")),
        "rv" => Ok((format!("{}/reviews/{}", base(item), note.id), "PUT")),
        _ => Err("GitHub didn’t say what kind of comment this is. Refresh, then try again.".into()),
    }
}

pub fn edit_note(item: &MergeRequest, thread: &Discussion, note: &Note, body: &str) -> Result<(), String> {
    let (path, method) = note_endpoint(item, thread, note)?;
    item.cli().send(&path, method, &json!({ "body": body })).map(drop)
}

pub fn delete_note(item: &MergeRequest, thread: &Discussion, note: &Note) -> Result<(), String> {
    if !deletes_note(thread) {
        return Err("GitHub can’t delete a review’s summary. Edit it instead.".into());
    }
    let (path, _) = note_endpoint(item, thread, note)?;
    item.cli().api(&["-X".into(), "DELETE".into(), path], None).map(drop)
}

/// A review's summary stays: GitHub only lets it be edited.
pub fn deletes_note(thread: &Discussion) -> bool {
    !thread.id.starts_with("rv-")
}

pub fn written(thread: &Discussion, note: &Note) -> (String, String) {
    if thread.id.starts_with("rv-") {
        for verdict in [APPROVED, CHANGES_REQUESTED] {
            if let Some(rest) = note.body.strip_prefix(verdict) {
                return (verdict.to_string(), rest.to_string());
            }
        }
    }
    (String::new(), note.body.clone())
}

#[derive(Deserialize)]
struct CheckRuns {
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct CheckRun {
    id: i64,
    name: String,
    status: String,
    conclusion: Option<String>,
    html_url: Option<String>,
    details_url: Option<String>,
    started_at: Option<Date>,
    completed_at: Option<Date>,
    app: Option<CheckApp>,
}

#[derive(Deserialize)]
struct CheckApp {
    slug: Option<String>,
    name: Option<String>,
}

pub fn jobs(item: &MergeRequest) -> Result<Vec<Job>, String> {
    let head = refs(item)?.head_sha;
    let mut runs = Vec::new();
    for page in 1..=5 {
        let path = format!("repos/{}/commits/{head}/check-runs?per_page=100&page={page}", item.project_path);
        let batch: CheckRuns = item.cli().api_json(&path)?;
        let n = batch.check_runs.len();
        runs.extend(batch.check_runs);
        if n < 100 {
            break;
        }
    }
    Ok(check_jobs(runs))
}

#[cfg(test)]
pub fn jobs_from_json(raw: &str) -> Result<Vec<Job>, String> {
    let batch: CheckRuns = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    Ok(check_jobs(batch.check_runs))
}

/// Only GitHub Actions' runs can be re-run or read from here; another app's link out. An Actions
/// check run's id is its job's id.
fn check_jobs(mut runs: Vec<CheckRun>) -> Vec<Job> {
    runs.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
    let jobs = runs
        .into_iter()
        .map(|r| {
            let actions = r.app.as_ref().and_then(|a| a.slug.as_deref()) == Some("github-actions");
            let status = PipelineStatus::from_check_run(&r.status, r.conclusion.as_deref());
            Job {
                id: r.id,
                name: r.name,
                stage: r.app.and_then(|a| a.name).unwrap_or_else(|| "Checks".into()),
                retryable: actions && r.status == "completed",
                has_log: actions && r.status == "completed",
                status,
                web_url: r.html_url.or(r.details_url).unwrap_or_default(),
                started_at: r.started_at,
                finished_at: r.completed_at,
                allow_failure: false,
                project: None,
            }
        })
        .collect();
    by_stage(jobs)
}

pub fn retry_job(item: &MergeRequest, job: &Job) -> Result<(), String> {
    if !job.retryable {
        return Err("Only GitHub Actions jobs can be re-run from here.".into());
    }
    item.cli().send(&format!("repos/{}/actions/jobs/{}/rerun", item.project_path, job.id), "POST", &json!({})).map(drop)
}

/// The job's log: GitHub answers with a redirect to the text, which `gh api` follows.
pub fn job_log(item: &MergeRequest, job: &Job) -> Result<Vec<u8>, String> {
    item.cli().api(&[format!("repos/{}/actions/jobs/{}/logs", item.project_path, job.id)], None)
}
