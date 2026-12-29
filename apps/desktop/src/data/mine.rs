use std::collections::HashMap;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use super::forge::Forge;
use super::models::{Date, MergeRequest, PipelineStatus, ReviewState, Reviewer, ReviewerKind};

const QUIET_DAYS: i64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Standing {
    Ready,
    NeedsYou,
    Waiting,
    Quiet,
    Held,
    Draft,
}

impl Standing {
    pub const FILTERS: [Standing; 4] = [Standing::Ready, Standing::NeedsYou, Standing::Waiting, Standing::Draft];

    pub fn label(self) -> &'static str {
        match self {
            Standing::Ready => "Ready to merge",
            Standing::NeedsYou => "Needs you",
            Standing::Waiting => "Waiting",
            Standing::Quiet => "Gone quiet",
            Standing::Held => "Held",
            Standing::Draft => "Draft",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Standing::Ready => "ready",
            Standing::NeedsYou => "needs you",
            Standing::Waiting => "waiting",
            Standing::Quiet => "quiet",
            Standing::Held => "held",
            Standing::Draft => "draft",
        }
    }

    pub fn on_me(self) -> bool {
        matches!(self, Standing::Ready | Standing::NeedsYou)
    }

    pub fn group(self) -> Standing {
        match self {
            Standing::Quiet | Standing::Held => Standing::Waiting,
            other => other,
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            Standing::Ready => 0,
            Standing::NeedsYou => 1,
            Standing::Quiet => 2,
            Standing::Held | Standing::Waiting => 3,
            Standing::Draft => 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub standing: Standing,
    pub step: String,
}

fn first_name(name: &str) -> &str {
    name.split(' ').next().unwrap_or(name)
}

fn span(since: Date) -> String {
    let minutes = (Utc::now() - since).num_minutes().max(0);
    let unit = |n: i64, name: &str| format!("{n} {name}{}", if n == 1 { "" } else { "s" });
    match minutes {
        0..60 => unit(minutes.max(1), "minute"),
        60..1440 => unit(minutes / 60, "hour"),
        _ => unit(minutes / 1440, "day"),
    }
}

fn capitalized(text: String) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn threads(n: i64) -> String {
    format!("{n} thread{} open", if n == 1 { "" } else { "s" })
}

fn names(people: &[&str]) -> String {
    match people {
        [] => String::new(),
        [one] => one.to_string(),
        [a, b] => format!("{a} and {b}"),
        [a, rest @ ..] => format!("{a} and {} others", rest.len()),
    }
}

pub fn status(item: &MergeRequest, below: Option<&MergeRequest>) -> Status {
    let is = |standing, step: String| Status { standing, step };
    let open_threads = item.unresolved_threads.unwrap_or(0);
    let pending: Vec<&str> = item.reviewers.iter().filter(|r| r.state.needs_review() && !r.approved).map(|r| first_name(&r.person.name)).collect();
    let running = matches!(item.pipeline, Some(PipelineStatus::Running | PipelineStatus::Pending));

    if item.draft {
        let step = if item.reviewers.is_empty() { "Draft · nobody asked yet" } else { "Draft · not ready for review" };
        return is(Standing::Draft, step.into());
    }
    match item.merge_status.as_deref() {
        Some("conflict") => return is(Standing::NeedsYou, "Has conflicts".into()),
        Some("need_rebase") => return is(Standing::NeedsYou, "Needs a rebase".into()),
        _ => {}
    }
    if item.pipeline == Some(PipelineStatus::Failed) {
        let step = match &item.failed_job {
            Some(job) => format!("Pipeline failed · {job}"),
            None => "Pipeline failed".into(),
        };
        return is(Standing::NeedsYou, step);
    }
    if let Some(asker) = item.reviewers.iter().find(|r| r.state == ReviewState::RequestedChanges) {
        let mut step = format!("{} asked for changes", first_name(&asker.person.name));
        if open_threads > 0 {
            step.push_str(&format!(" · {}", threads(open_threads)));
        }
        return is(Standing::NeedsYou, step);
    }
    let approvals = item.approved_by.len();
    let mergeable = match item.merge_status.as_deref() {
        Some("mergeable") => true,
        None | Some("discussions_not_resolved" | "checking" | "unchecked" | "approvals_syncing") => approvals > 0 && !running,
        _ => false,
    };
    if mergeable && pending.is_empty() {
        let approved = match (open_threads, approvals) {
            (0, 0) => String::new(),
            (0, n) => format!("Approved by {n} · "),
            _ => format!("{} · ", threads(open_threads)),
        };
        return match below {
            Some(b) => is(Standing::Held, capitalized(format!("{approved}held until {} merges", b.reference()))),
            None => is(Standing::Ready, capitalized(format!("{approved}ready to merge"))),
        };
    }
    let mut step = if !pending.is_empty() {
        format!("Waiting on {} · {}", names(&pending), span(item.updated_at))
    } else if item.reviewers.is_empty() {
        "No reviewers yet".into()
    } else if approvals > 0 {
        match item.merge_status_label() {
            Some(label) if !running => format!("Approved by {approvals} · {}", label.to_lowercase()),
            _ => format!("Approved by {approvals}"),
        }
    } else {
        item.merge_status_label().unwrap_or("Waiting").to_string()
    };
    if running {
        step.push_str(" · pipeline running");
    }
    let quiet = !pending.is_empty() && (Utc::now() - item.updated_at).num_days() >= QUIET_DAYS;
    if item.auto_merge {
        let mut chars = step.chars();
        step = format!("Auto-merge on · {}", chars.next().map(|c| c.to_lowercase().chain(chars).collect::<String>()).unwrap_or_default());
    }
    is(if quiet { Standing::Quiet } else { Standing::Waiting }, step)
}

#[derive(Clone, Debug, PartialEq)]
pub enum WalkStep {
    Done,
    Wait,
    Retarget(String),
    Merge,
    Stop(String),
}

pub fn walk_step(next: Option<&MergeRequest>, target: &str, all: &[&MergeRequest]) -> WalkStep {
    let Some(next) = next else { return WalkStep::Done };
    if next.target_branch != target {
        return if below(next, all).is_some() { WalkStep::Wait } else { WalkStep::Retarget(target.to_string()) };
    }
    let status = status(next, below(next, all));
    let waiting_on_someone = next.reviewers.iter().any(|r| r.state.needs_review() && !r.approved);
    match status.standing {
        Standing::Ready => WalkStep::Merge,
        Standing::Held => WalkStep::Wait,
        Standing::Waiting | Standing::Quiet if !waiting_on_someone => WalkStep::Wait,
        _ => WalkStep::Stop(status.step),
    }
}

pub fn review_reason(item: &MergeRequest) -> Option<String> {
    if !item.is_open() {
        return None;
    }
    if item.my_state.needs_review() {
        if item.requested_at_is_guess {
            return Some(format!("{} opened this", first_name(&item.author.name)));
        }
        let asker = item.requested_by.as_ref().unwrap_or(&item.author);
        let verb = if item.was_re_requested() { "asked again" } else { "asked for your review" };
        return Some(format!("{} {verb}", first_name(&asker.name)));
    }
    Some(
        match item.my_state {
            ReviewState::Approved => "You approved",
            ReviewState::RequestedChanges => "You asked for changes",
            _ => "You commented",
        }
        .into(),
    )
}

pub fn news_reason(item: &MergeRequest) -> Option<String> {
    if !item.is_open() || !item.my_state.needs_review() || item.requested_at_is_guess {
        return None;
    }
    let by_another = item.requested_by.as_ref().is_some_and(|asker| asker.name != item.author.name);
    (item.was_re_requested() || by_another).then(|| review_reason(item)).flatten()
}

pub fn came_back_reason(item: &MergeRequest, moved: bool) -> String {
    if moved { "You moved this back".into() } else { format!("{} pushed new commits", first_name(&item.author.name)) }
}

pub fn waiting_line(_item: &MergeRequest) -> String {
    "No new commits".into()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub key: String,
    pub name: String,
    pub ids: Vec<String>,
}

pub fn below<'a>(item: &MergeRequest, all: &[&'a MergeRequest]) -> Option<&'a MergeRequest> {
    all.iter().copied().find(|other| {
        other.id != item.id
            && other.is_open()
            && other.forge == item.forge
            && other.project_path == item.project_path
            && other.source_branch == item.target_branch
    })
}

pub fn stacks(all: &[&MergeRequest]) -> Vec<Stack> {
    let open: Vec<&MergeRequest> = all.iter().copied().filter(|m| m.is_open()).collect();
    let mut sources: HashMap<(Forge, &str, &str), Vec<&MergeRequest>> = HashMap::new();
    for m in open.iter().copied() {
        sources.entry((m.forge, m.project_path.as_str(), m.source_branch.as_str())).or_default().push(m);
    }
    let mut above: HashMap<&str, Vec<&MergeRequest>> = HashMap::new();
    let mut bottoms: Vec<&MergeRequest> = Vec::new();
    for m in open.iter().copied() {
        let parent =
            sources.get(&(m.forge, m.project_path.as_str(), m.target_branch.as_str())).and_then(|source| source.iter().copied().find(|other| other.id != m.id));
        match parent {
            Some(parent) => above.entry(parent.id.as_str()).or_default().push(m),
            None => bottoms.push(m),
        }
    }
    for children in above.values_mut() {
        children.sort_by_key(|m| m.iid.parse::<i64>().unwrap_or(0));
    }
    let mut found = Vec::new();
    for bottom in bottoms {
        if !above.contains_key(bottom.id.as_str()) {
            continue;
        }
        let mut ids = vec![bottom.id.clone()];
        climb(bottom, &above, &mut ids);
        if ids.len() > 1 {
            let titles: Vec<&str> = ids.iter().filter_map(|id| open.iter().find(|m| &m.id == id)).map(|m| m.title.as_str()).collect();
            found.push(Stack { key: bottom.id.clone(), name: stack_name(&titles).unwrap_or_else(|| bottom.source_branch.clone()), ids });
        }
    }
    found
}

fn climb(under: &MergeRequest, above: &HashMap<&str, Vec<&MergeRequest>>, ids: &mut Vec<String>) {
    let Some(children) = above.get(under.id.as_str()) else { return };
    for m in children.iter().copied() {
        if !ids.contains(&m.id) {
            ids.push(m.id.clone());
            climb(m, above, ids);
        }
    }
}

#[cfg(test)]
mod stack_tests;

fn stack_name(titles: &[&str]) -> Option<String> {
    let first: Vec<&str> = titles.first()?.split_whitespace().collect();
    let mut shared = first.len();
    for title in &titles[1..] {
        let words: Vec<&str> = title.split_whitespace().collect();
        shared = shared.min(first.iter().zip(&words).take_while(|(a, b)| a == b).count());
    }
    let name = first[..shared].join(" ");
    let name = name.trim_end_matches(|c: char| !c.is_alphanumeric()).trim_start_matches("Draft:").trim();
    (name.chars().count() >= 3).then(|| name.to_string())
}

pub fn explain(item: &MergeRequest, status: &Status, below: Option<&MergeRequest>, above: Option<&MergeRequest>, offers_reviewer: bool) -> String {
    let pending: Vec<&str> = item.reviewers.iter().filter(|r| r.state.needs_review() && !r.approved).map(|r| r.person.name.as_str()).collect();
    let (has, was) = if pending.len() == 1 { ("hasn’t", "was") } else { ("haven’t", "were") };
    match status.standing {
        Standing::Ready => {
            let open = item.unresolved_threads.unwrap_or(0);
            let first = match open {
                0 => "Nothing blocks the merge.",
                1 => "The open thread doesn’t block the merge.",
                _ => "The open threads don’t block the merge.",
            };
            match above {
                Some(a) => format!("{first} {} moves onto {} when this merges.", a.reference(), item.target_branch),
                None => first.into(),
            }
        }
        Standing::Held => match below {
            Some(b) => format!("It sits on {}, which hasn’t merged. It becomes ready the moment that does.", b.reference()),
            None => "It sits on a request that hasn’t merged.".into(),
        },
        Standing::NeedsYou => match item.merge_status.as_deref() {
            Some("conflict") => format!("It conflicts with {}. Rebase it, or merge {} in.", item.target_branch, item.target_branch),
            Some("need_rebase") if item.kind() == Forge::Github => format!("{} has moved on. Update the branch before it can merge.", item.target_branch),
            Some("need_rebase") => format!("{} has moved on. Rebase it before it can merge.", item.target_branch),
            _ if item.pipeline == Some(PipelineStatus::Failed) => "The pipeline failed on the latest push.".into(),
            _ => match item.reviewers.iter().find(|r| r.state == ReviewState::RequestedChanges) {
                Some(asker) => format!("{} asked for changes. Push a fix or reply, then ask again.", asker.person.name),
                None => "Something on the request needs you before it can merge.".into(),
            },
        },
        Standing::Waiting | Standing::Quiet if item.auto_merge => item.kind().merges_by_itself().into(),
        Standing::Quiet => format!("{} {was} asked {} ago and {has} reviewed yet. Ask again, or add someone else.", names(&pending), span(item.updated_at)),
        Standing::Waiting if pending.is_empty() && offers_reviewer => "Nobody asked yet.".into(),
        Standing::Waiting if pending.is_empty() => "Nothing for you to do right now.".into(),
        Standing::Waiting => format!("Nothing for you to do. {} {has} reviewed yet.", names(&pending)),
        Standing::Draft => "Nobody is asked to review a draft. Mark it ready when you want reviews.".into(),
    }
}

pub fn ask_again(item: &MergeRequest, status: &Status) -> Vec<Reviewer> {
    if status.standing != Standing::Quiet || item.auto_merge {
        return vec![];
    }
    item.reviewers.iter().filter(|r| r.kind != ReviewerKind::Unknown && r.state.needs_review() && !r.approved).cloned().collect()
}

pub fn needs_update(item: &MergeRequest) -> bool {
    item.is_open() && item.merge_status.as_deref() == Some("need_rebase")
}

pub fn can_remove(item: &MergeRequest, reviewer: &Reviewer) -> bool {
    reviewer.kind != ReviewerKind::Unknown && (item.kind().removes_reviewed() || reviewer.state == ReviewState::Unreviewed)
}

const DRAFT_PREFIXES: [&str; 6] = ["draft -", "draft:", "[draft]", "(draft)", "[wip]", "wip:"];

/// A title split into its draft prefix (with the space after it) and the rest. GitLab keeps a
/// draft's flag in its title, so the prefix is set aside while editing and put back on save:
/// an edit never turns a draft ready, or a ready one into a draft, without saying so.
pub fn title_parts(item: &MergeRequest) -> (&str, &str) {
    let title = item.title.as_str();
    if item.kind() != Forge::Gitlab || !item.draft {
        return ("", title);
    }
    let lower = title.to_ascii_lowercase();
    let Some(prefix) = DRAFT_PREFIXES.iter().find(|p| lower.starts_with(*p)) else { return ("", title) };
    let rest = title[prefix.len()..].trim_start();
    (&title[..title.len() - rest.len()], rest)
}

pub fn edited_title(item: &MergeRequest, typed: &str) -> String {
    format!("{}{}", title_parts(item).0, typed.trim())
}
