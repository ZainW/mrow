use super::*;
use crate::data::forge::Forge;
use crate::data::models::MergeRequest;

struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn request(base: &MergeRequest, id: &str, iid: &str, title: &str, source: &str, target: &str) -> MergeRequest {
    let mut m = base.clone();
    m.id = id.into();
    m.iid = iid.into();
    m.title = title.into();
    m.source_branch = source.into();
    m.target_branch = target.into();
    m.state = "opened".into();
    m
}

fn original_stacks(all: &[&MergeRequest]) -> Vec<Stack> {
    let open: Vec<&MergeRequest> = all.iter().copied().filter(|m| m.is_open()).collect();
    let mut found = Vec::new();
    for bottom in open.iter().copied().filter(|m| below(m, &open).is_none()) {
        let mut ids = vec![bottom.id.clone()];
        original_climb(bottom, &open, &mut ids);
        if ids.len() > 1 {
            let titles: Vec<&str> = ids.iter().filter_map(|id| open.iter().find(|m| &m.id == id)).map(|m| m.title.as_str()).collect();
            found.push(Stack { key: bottom.id.clone(), name: stack_name(&titles).unwrap_or_else(|| bottom.source_branch.clone()), ids });
        }
    }
    found
}

fn original_climb(under: &MergeRequest, open: &[&MergeRequest], ids: &mut Vec<String>) {
    let mut above: Vec<&MergeRequest> = open.iter().copied().filter(|m| below(m, open).is_some_and(|b| b.id == under.id)).collect();
    above.sort_by_key(|m| m.iid.parse::<i64>().unwrap_or(0));
    for m in above {
        if !ids.contains(&m.id) {
            ids.push(m.id.clone());
            original_climb(m, open, ids);
        }
    }
}

fn assert_matches_original(items: &[MergeRequest], context: &str) {
    let all: Vec<&MergeRequest> = items.iter().collect();
    assert_eq!(stacks(&all), original_stacks(&all), "{context}");
}

#[test]
fn stacks_match_original_on_random_lists() {
    let base = crate::fixtures::pushed_review();
    let mut rng = Rng(0x9e3779b97f4a7c15);
    let ids = ["id-0", "id-1", "id-2", "id-3", "id-4", "dup"];
    let iids = ["0", "1", "2", "3", "10", "abc", "", "-1", "007"];
    let branches = ["main", "a", "b", "c", "d"];
    let projects = ["p", "q"];
    for case in 0..1500 {
        let len = rng.next(15);
        let mut items = Vec::with_capacity(len);
        for i in 0..len {
            let id = ids[rng.next(ids.len())];
            let iid = iids[rng.next(iids.len())];
            let source = branches[rng.next(branches.len())];
            let target = branches[rng.next(branches.len())];
            let title = format!("Case {case} item {i} {id}");
            let mut m = request(&base, id, iid, &title, source, target);
            m.project_path = projects[rng.next(projects.len())].into();
            m.forge = if rng.next(2) == 0 { Forge::Gitlab } else { Forge::Github };
            if rng.next(5) == 0 {
                m.state = if rng.next(2) == 0 { "merged" } else { "closed" }.into();
            }
            items.push(m);
        }
        assert_matches_original(&items, &format!("random case {case}"));
    }
}

#[test]
fn stacks_match_original_on_spec_cases() {
    let base = crate::fixtures::pushed_review();

    let dup_a = request(&base, "dup", "1", "Paging 1: one", "p1", "main");
    let dup_b = request(&base, "dup", "2", "Other 2: two", "p2", "main");
    let dup_child1 = request(&base, "dup-child1", "3", "Paging 3: three", "p3", "p1");
    let dup_child2 = request(&base, "dup-child2", "4", "Paging 4: four", "p4", "p2");
    assert_matches_original(&[dup_a, dup_b, dup_child1, dup_child2], "duplicate ids with different titles and branches");

    let same_id_a = request(&base, "same", "1", "Same one", "loop", "loop");
    let same_id_b = request(&base, "same", "2", "Same two", "loop", "loop");
    let loop_alone = request(&base, "alone", "1", "Loop", "x", "x");
    assert_matches_original(&[same_id_a, same_id_b, loop_alone], "self exclusion");

    let skip_self = request(&base, "skip", "1", "Skip 1: same id", "branch", "main");
    let real_parent = request(&base, "real", "2", "Skip 2: parent", "branch", "main");
    let skip_child = request(&base, "skip", "3", "Skip 3: child", "child", "branch");
    assert_matches_original(&[skip_self, real_parent, skip_child], "self exclusion falls through to next source");

    let sorted_base = request(&base, "base", "1", "Sorted 1: base", "base", "main");
    let mut items = vec![sorted_base];
    for (i, iid) in ["abc", "", "0", "-1", "1", "1", "01"].into_iter().enumerate() {
        items.push(request(&base, &format!("c{i}"), iid, &format!("Sorted {}: child", i + 2), &format!("s{i}"), "base"));
    }
    assert_matches_original(&items, "nonnumeric and tied iids");

    let t1 = request(&base, "t1", "1", "Twice 1: a", "twice", "main");
    let t2 = request(&base, "t2", "2", "Twice 2: b", "twice", "main");
    let tc = request(&base, "tc", "3", "Twice 3: child", "child", "twice");
    assert_matches_original(&[t1, t2, tc], "source branch used twice");

    let mut g1 = request(&base, "g1", "1", "Cross 1: gitlab p", "shared", "main");
    g1.forge = Forge::Gitlab;
    g1.project_path = "p".into();
    let mut g2 = request(&base, "g2", "2", "Cross 2: gitlab q", "shared", "main");
    g2.forge = Forge::Gitlab;
    g2.project_path = "q".into();
    let mut gh = request(&base, "gh", "3", "Cross 3: github p", "shared", "main");
    gh.forge = Forge::Github;
    gh.project_path = "p".into();
    let mut cross_child = request(&base, "cross", "4", "Cross 4: child", "child", "shared");
    cross_child.forge = Forge::Gitlab;
    cross_child.project_path = "p".into();
    assert_matches_original(&[g1, g2, gh, cross_child], "equal branches across projects and forges");

    let mut closed = request(&base, "closed", "1", "Closed 1: base", "closed-base", "main");
    closed.state = "merged".into();
    let waiting = request(&base, "waiting", "2", "Closed 2: child", "child", "closed-base");
    let open_base = request(&base, "open", "3", "Closed 3: open", "open-base", "main");
    let open_child = request(&base, "open-child", "4", "Closed 4: on open", "oc", "open-base");
    assert_matches_original(&[closed, waiting, open_base, open_child], "closed requests");

    let x = request(&base, "x", "1", "Cycle 1", "x", "y");
    let y = request(&base, "y", "2", "Cycle 2", "y", "x");
    assert_matches_original(&[x, y], "cycle");

    let fb = request(&base, "fb", "1", "Fork 1: base", "fb", "main");
    let f1 = request(&base, "f1", "2", "Fork 2: one", "f1", "fb");
    let f2 = request(&base, "f2", "3", "Fork 3: two", "f2", "fb");
    assert_matches_original(&[fb, f1, f2], "fork");

    let c1 = request(&base, "ch1", "1", "Chain 1", "ch1", "main");
    let c2 = request(&base, "ch2", "2", "Chain 2", "ch2", "ch1");
    let c3 = request(&base, "ch3", "3", "Chain 3", "ch3", "ch2");
    assert_matches_original(&[c1, c2, c3], "chain");
}

#[test]
fn stacks_match_original_on_chain_of_200() {
    let base = crate::fixtures::pushed_review();
    let items: Vec<MergeRequest> = (0..200)
        .map(|i| {
            let target = if i == 0 { "main".to_string() } else { format!("b{}", i - 1) };
            request(&base, &format!("id-{i}"), &format!("{}", 200 - i), &format!("Chain {i}"), &format!("b{i}"), &target)
        })
        .collect();
    assert_matches_original(&items, "chain of 200");
    let all: Vec<&MergeRequest> = items.iter().collect();
    let found = stacks(&all);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].ids.len(), 200);
}

#[test]
fn stacks_match_original_on_fork_of_200_siblings() {
    let base = crate::fixtures::pushed_review();
    let mut items = vec![request(&base, "base", "1", "Fork base", "base", "main")];
    for i in 0..200 {
        let iid = if i % 7 == 0 {
            "abc".to_string()
        } else if i % 11 == 0 {
            String::new()
        } else {
            format!("{}", 1000 - i)
        };
        items.push(request(&base, &format!("id-{i}"), &iid, &format!("Fork {i}"), &format!("f{i}"), "base"));
    }
    assert_matches_original(&items, "fork of 200 siblings");
    let all: Vec<&MergeRequest> = items.iter().collect();
    let found = stacks(&all);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].ids.len(), 201);
}
