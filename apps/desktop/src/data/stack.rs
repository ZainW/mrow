//! Review stacks inferred from branches in one project. Context parts never enter the queue.

use std::collections::{BTreeMap, HashSet, VecDeque};

use super::models::MergeRequest;
use super::store::{Msg, Store};

const PARTS: usize = 8;
const LOOKUPS: usize = 3;

#[derive(Clone, Debug)]
pub struct Part {
    pub iid: String,
    pub title: String,
    pub url: String,
    pub state: String,
    pub draft: bool,
    pub source: String,
    pub target: String,
    pub source_in_project: Option<bool>,
}

impl From<&MergeRequest> for Part {
    fn from(item: &MergeRequest) -> Self {
        Self {
            iid: item.iid.clone(),
            title: item.title.clone(),
            url: item.web_url.clone(),
            state: item.state.clone(),
            draft: item.draft,
            source: item.source_branch.clone(),
            target: item.target_branch.clone(),
            source_in_project: item.source_project.as_ref().map(|p| p.eq_ignore_ascii_case(&item.project_path)),
        }
    }
}

impl Part {
    pub fn state_label(&self) -> &str {
        match self.state.as_str() {
            "opened" if self.draft => "Draft",
            "opened" => "Open",
            "merged" => "Merged",
            "closed" => "Closed",
            _ => "Unknown state",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    Below,
    Above,
}

impl Direction {
    fn reverse(self) -> Self {
        match self {
            Self::Below => Self::Above,
            Self::Above => Self::Below,
        }
    }

    fn branch(self, part: &Part, default: Option<&str>) -> Option<String> {
        let branch = match self {
            Self::Below => &part.target,
            Self::Above if part.source_in_project != Some(false) => &part.source,
            Self::Above => return None,
        };
        (!branch.is_empty() && default != Some(branch)).then(|| branch.clone())
    }
}

#[derive(Debug)]
pub struct Chain {
    pub parts: Vec<Part>,
    pub possible: Vec<Part>,
}

impl Chain {
    pub fn place(&self, iid: &str) -> Option<(usize, usize)> {
        if self.parts.len() < 2 || !self.possible.is_empty() {
            return None;
        }
        let index = self.parts.iter().position(|p| p.iid == iid)?;
        Some((index + 1, self.parts.len()))
    }

    pub fn adjacent(&self, iid: &str, direction: Direction) -> Option<&Part> {
        let (place, _) = self.place(iid)?;
        match direction {
            Direction::Above => self.parts.get(place),
            Direction::Below => self.parts.get(place.checked_sub(2)?),
        }
    }
}

type Parts = BTreeMap<String, Part>;

fn insert(parts: &mut Parts, part: Part) {
    parts
        .entry(part.iid.clone())
        .and_modify(|loaded| {
            if loaded.source == part.source {
                loaded.source_in_project = loaded.source_in_project.or(part.source_in_project);
            }
        })
        .or_insert(part);
}

fn candidates(parts: &Parts, at: &Part, direction: Direction, default: Option<&str>) -> Vec<Part> {
    let Some(branch) = direction.branch(at, default) else { return Vec::new() };
    parts
        .values()
        .filter(|p| {
            p.state == "opened"
                && match direction {
                    Direction::Below => p.source == branch && p.source_in_project != Some(false),
                    Direction::Above => p.target == branch,
                }
        })
        .cloned()
        .collect()
}

fn walk(root: &Part, mut parts: Parts, default: Option<&str>, mut probe: impl FnMut(Direction, &str) -> Vec<Part>) -> (Chain, Vec<(Direction, Part)>) {
    let mut ordered = VecDeque::from([root.clone()]);
    let mut possible = BTreeMap::new();
    let mut visited = HashSet::from([root.iid.clone()]);
    let mut reverse = Vec::new();
    for direction in [Direction::Below, Direction::Above] {
        let mut at = root.clone();
        while ordered.len() < PARTS {
            let Some(branch) = direction.branch(&at, default) else { break };
            for found in probe(direction, &branch) {
                insert(&mut parts, found);
            }
            let found = candidates(&parts, &at, direction, default);
            let next = match found.as_slice() {
                [] => break,
                [one] if !visited.contains(&one.iid) => one,
                _ => {
                    for part in found {
                        possible.insert(part.iid.clone(), part);
                    }
                    break;
                }
            };
            // Check the selected review's parent for siblings before the upward walk spends
            // its budget. On a branch point, stop instead of walking the wrong chain.
            if direction == Direction::Below
                && at.iid == root.iid
                && let Some(branch) = direction.reverse().branch(next, default)
            {
                for found in probe(direction.reverse(), &branch) {
                    insert(&mut parts, found);
                }
            }
            let backwards = candidates(&parts, next, direction.reverse(), default);
            let source = if direction == Direction::Below { next } else { &at };
            if backwards.len() > 1 || source.source_in_project != Some(true) {
                for part in std::iter::once(next.clone()).chain(backwards) {
                    possible.insert(part.iid.clone(), part);
                }
                break;
            }
            reverse.push((direction.reverse(), next.clone()));
            visited.insert(next.iid.clone());
            match direction {
                Direction::Below => ordered.push_front(next.clone()),
                Direction::Above => ordered.push_back(next.clone()),
            }
            at = next.clone();
        }
    }
    let uncertain = !possible.is_empty();
    for part in &ordered {
        possible.remove(&part.iid);
    }
    // A cycle may point only to parts we already visited. Keep those as possible too.
    if uncertain && possible.is_empty() {
        possible.extend(ordered.iter().filter(|p| p.iid != root.iid).map(|p| (p.iid.clone(), p.clone())));
        ordered.clear();
        ordered.push_back(root.clone());
    }
    let possible = possible.into_values().take(PARTS - ordered.len()).collect();
    (Chain { parts: ordered.into(), possible }, reverse)
}

pub fn chain(root: &Part, loaded: impl IntoIterator<Item = Part>, default: Option<&str>) -> Chain {
    let mut parts = Parts::new();
    insert(&mut parts, root.clone());
    for part in loaded {
        insert(&mut parts, part);
    }
    let root = parts[&root.iid].clone();
    walk(&root, parts, default, |_, _| Vec::new()).0
}

pub fn same_project(a: &MergeRequest, b: &MergeRequest) -> bool {
    a.forge == b.forge && a.host.as_deref().unwrap_or_default() == b.host.as_deref().unwrap_or_default() && a.project_path.eq_ignore_ascii_case(&b.project_path)
}

pub fn should_lookup(item: &MergeRequest, loaded: &[Part]) -> bool {
    let root = Part::from(item);
    let default = item.default_branch.as_deref();
    (default.is_some() && Direction::Below.branch(&root, default).is_some())
        || Direction::Above.branch(&root, default).is_some_and(|branch| loaded.iter().any(|p| p.iid != root.iid && p.state == "opened" && p.target == branch))
}

/// Follow each side, spending any remaining lookups on the reverse of the edges found.
/// Results are used only as branch evidence for this review's version.
pub fn discover(item: &MergeRequest, loaded: Vec<Part>, read: impl FnMut(Direction, &str) -> Vec<Part>) -> Vec<Part> {
    let root = Part::from(item);
    let default = item.default_branch.as_deref();
    discover_from(root, loaded, default, read)
}

fn discover_from(root: Part, loaded: Vec<Part>, default: Option<&str>, mut read: impl FnMut(Direction, &str) -> Vec<Part>) -> Vec<Part> {
    let mut parts = Parts::new();
    insert(&mut parts, root.clone());
    for part in loaded {
        insert(&mut parts, part);
    }
    let mut queried = HashSet::new();
    let mut found = Parts::new();
    let mut probe = |direction, branch: &str| {
        if queried.iter().filter(|(d, _)| *d == direction).count() >= LOOKUPS || !queried.insert((direction, branch.to_string())) {
            return Vec::new();
        }
        let matches = read(direction, branch);
        for part in &matches {
            insert(&mut found, part.clone());
        }
        matches
    };
    let (_, reverse) = walk(&root, parts.clone(), default, &mut probe);
    for (direction, at) in reverse {
        if let Some(branch) = direction.branch(&at, default) {
            probe(direction, &branch);
        }
    }
    let result = chain(&root, parts.into_values().chain(found.values().cloned()), default);
    result.parts.into_iter().chain(result.possible).filter_map(|part| found.remove(&part.iid)).collect()
}

impl Store {
    pub fn asked_to_review(&self, item: &MergeRequest) -> bool {
        let key = item.key();
        self.accounts.get(&item.forge).is_some_and(|a| a.open.iter().chain(&a.done).any(|m| m.is(&key)))
    }

    pub fn loaded_stack_part(&self, item: &MergeRequest, part: &Part) -> Option<&MergeRequest> {
        let a = self.accounts.get(&item.forge)?;
        a.open.iter().chain(&a.done).chain(&a.mine).find(|m| same_project(item, m) && m.iid == part.iid)
    }

    fn loaded_parts(&self, item: &MergeRequest) -> Vec<Part> {
        let Some(a) = self.accounts.get(&item.forge) else { return Vec::new() };
        a.open.iter().chain(&a.mine).chain(&a.done).filter(|m| same_project(item, m)).map(Part::from).collect()
    }

    pub fn review_stack(&self, item: &MergeRequest) -> Chain {
        let parts = self.review_stacks.iter().filter_map(|(key, (at, parts))| {
            let root = self.item(&key.id)?;
            (root.is(key) && root.updated_at == *at && same_project(item, root)).then_some(parts)
        });
        chain(&Part::from(item), self.loaded_parts(item).into_iter().chain(parts.flatten().cloned()), item.default_branch.as_deref())
    }

    pub(super) fn load_review_stack(&mut self, item: &MergeRequest) {
        if self.offline || !self.asked_to_review(item) || self.is_mine(item) {
            return;
        }
        let key = item.key();
        let at = item.updated_at;
        if self.review_stacks.get(&key).is_some_and(|(version, _)| *version == at) {
            return;
        }
        let loaded = self.loaded_parts(item);
        if !should_lookup(item, &loaded) {
            return;
        }
        self.review_stacks.insert(key.clone(), (at, Vec::new()));
        let item = item.clone();
        self.bg.spawn(move || {
            let parts = discover(&item, loaded, |direction, branch| item.kind().stack_parts(&item, direction, branch).unwrap_or_default());
            Msg::ReviewStack(key, at, parts)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(iid: usize, source: &str, target: &str) -> Part {
        Part {
            iid: iid.to_string(),
            title: format!("Part {iid}"),
            url: format!("https://example.test/pull/{iid}"),
            state: "opened".into(),
            draft: false,
            source: source.into(),
            target: target.into(),
            source_in_project: Some(true),
        }
    }

    fn ids(parts: &[Part]) -> Vec<&str> {
        parts.iter().map(|p| p.iid.as_str()).collect()
    }

    #[test]
    fn a_linear_review_stack_follows_both_directions_and_lists_bottom_first() {
        let bottom = part(1, "one", "main");
        let root = part(2, "two", "one");
        let third = part(3, "three", "two");
        let top = part(4, "four", "three");
        let available = [bottom, root.clone(), third.clone(), top];
        let found = discover_from(root.clone(), vec![third], Some("main"), |d, b| {
            available.iter().filter(|p| if d == Direction::Below { p.source == b } else { p.target == b }).cloned().collect()
        });
        let stack = chain(&root, found, Some("main"));
        assert_eq!(ids(&stack.parts), ["1", "2", "3", "4"]);
        assert_eq!(stack.place("2"), Some((2, 4)));
        assert_eq!(stack.adjacent("2", Direction::Above).unwrap().iid, "3");
        assert_eq!(stack.adjacent("2", Direction::Below).unwrap().iid, "1");
    }

    #[test]
    fn branching_on_either_side_is_only_a_possible_dependency() {
        let root = part(2, "two", "one");
        let below = part(1, "one", "main");
        let other_below = part(3, "one", "maintenance");
        let other_above = part(4, "four", "one");
        let stack = chain(&root, [below.clone(), other_below], Some("main"));
        assert_eq!(ids(&stack.possible), ["1", "3"]);
        assert_eq!(stack.place("2"), None);

        // The other child of the same parent is not a step on a linear stack, even when
        // starting from a child rather than the parent.
        let found = discover_from(root.clone(), Vec::new(), Some("main"), |d, b| match (d, b) {
            (Direction::Below, "one") => vec![below.clone()],
            (Direction::Above, "one") => vec![root.clone(), other_above.clone()],
            _ => Vec::new(),
        });
        let stack = chain(&root, found, Some("main"));
        assert_eq!(ids(&stack.possible), ["1", "4"]);
        assert!(stack.adjacent("2", Direction::Below).is_none());
    }

    #[test]
    fn a_branch_with_the_same_name_in_a_fork_is_not_the_parent() {
        let root = part(2, "two", "one");
        let mut fork = part(1, "one", "main");
        fork.source_in_project = Some(false);
        let stack = chain(&root, [fork], Some("main"));
        assert_eq!(ids(&stack.parts), ["2"]);
        assert!(stack.possible.is_empty());
    }

    #[test]
    fn a_cycle_has_no_stack_position() {
        let root = part(1, "one", "two");
        let stack = chain(&root, [part(2, "two", "one")], Some("main"));
        assert_eq!(ids(&stack.parts), ["1"]);
        assert_eq!(ids(&stack.possible), ["2"]);
        assert_eq!(stack.place("1"), None);
    }

    #[test]
    fn long_stacks_stop_at_eight_parts_and_three_reads_each_way() {
        let available: Vec<_> = (1..=15).map(|i| part(i, &format!("b{i}"), &format!("b{}", i - 1))).collect();
        let root = &available[7];
        assert_eq!(chain(root, available.clone(), Some("b0")).parts.len(), 8);
        let mut calls = Vec::new();
        let found = discover_from(root.clone(), Vec::new(), Some("b0"), |d, b| {
            calls.push(d);
            available.iter().filter(|p| if d == Direction::Below { p.source == b } else { p.target == b }).cloned().collect()
        });
        assert_eq!(calls.iter().filter(|&&d| d == Direction::Below).count(), 3);
        assert_eq!(calls.iter().filter(|&&d| d == Direction::Above).count(), 3);
        assert_eq!(ids(&chain(root, found, Some("b0")).parts), ["5", "6", "7", "8", "9", "10"]);
    }
}
