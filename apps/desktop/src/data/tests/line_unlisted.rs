//! A line comment shown from the forge's answer is unlisted until a list lands.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use rune::{Env, Runtime};
use serde_json::{Value, json};

use super::super::cache::Disk;
use super::super::cli::{REPLIES, TAPE};
use super::super::diff::{DiffLine, LineKind};
use super::super::forge::Forge;
use super::super::models::*;
use super::super::prefs;
use super::super::store::{Account, Loadable, Msg, Store};
use super::super::{github, gitlab};
use crate::app::{App, DraftKey};

const GL_ID: &str = "gid://gitlab/MergeRequest/4711";
const GH_ID: &str = "PR_kwDOAbCdEf";

fn me() -> Person {
    Person::new("robin", "Robin Okafor")
}

fn refs(head: char) -> DiffRefs {
    DiffRefs { base_sha: "1".repeat(40), start_sha: "2".repeat(40), head_sha: head.to_string().repeat(40) }
}

fn gitlab_item() -> MergeRequest {
    let raw = json!({
        "id": GL_ID, "iid": "7", "title": "Round totals once",
        "webUrl": "https://gitlab.example/fieldnotes/ledger/-/merge_requests/7",
        "createdAt": "2026-03-01T09:00:00Z", "updatedAt": "2026-03-02T09:00:00Z",
        "state": "opened", "draft": false, "sourceBranch": "round-once", "targetBranch": "main",
        "diffHeadSha": "a".repeat(40),
        "project": {"fullPath": "fieldnotes/ledger", "name": "ledger", "repository": {"rootRef": "main"}},
        "reviewers": {"nodes": []}, "approvedBy": {"nodes": []}, "notes": {"nodes": []}
    });
    gitlab::request_from_json(&raw.to_string()).expect("real GitLab request parses")
}

fn github_item() -> MergeRequest {
    let raw = json!({
        "id": GH_ID, "number": 7, "title": "Round totals once",
        "url": "https://github.example/acme/web/pull/7",
        "createdAt": "2026-03-01T09:00:00Z", "updatedAt": "2026-03-02T09:00:00Z",
        "state": "OPEN", "isDraft": false, "headRefName": "f", "baseRefName": "main",
        "totalCommentsCount": 0, "body": "b", "additions": 1, "deletions": 2, "changedFiles": 1,
        "repository": {"nameWithOwner": "acme/web", "name": "web"},
        "author": {"login": "ann", "name": "Ann"},
        "reviewRequests": {"nodes": []}, "latestReviews": {"nodes": []},
        "labels": {"nodes": []}, "commits": {"nodes": []}, "timelineItems": {"nodes": []}
    });
    github::build_from_json(&raw.to_string(), "robin", false).expect("real GitHub pull parses")
}

fn patch(line12: &str) -> String {
    format!("@@ -10,3 +10,5 @@ fn next() {{\n let a = 1;\n-let b = 2;\n+let b = 3;\n+{line12}\n let d = 5;\n")
}

fn files(forge: Forge, line12: &str) -> Vec<FileDiff> {
    let raw = if forge == Forge::Gitlab {
        json!([{"old_path": "src/export/job.rs", "new_path": "src/export/job.rs", "diff": patch(line12), "new_file": false, "renamed_file": false, "deleted_file": false}])
    } else {
        json!({"files": [{"filename": "src/export/job.rs", "status": "modified", "changes": 4, "patch": patch(line12)}]})
    };
    let bytes = serde_json::to_vec(&raw).unwrap();
    if forge == Forge::Gitlab { gitlab::file_diffs_from_json(&bytes).unwrap() } else { github::commit_files(&bytes).unwrap() }
}

fn added(files: &[FileDiff], new_line: i64) -> DiffLine {
    files[0].lines.iter().find(|l| l.kind == LineKind::Added && l.new_number == Some(new_line)).expect("added line").clone()
}

fn ok(s: impl Into<String>) -> Result<String, String> {
    Ok(s.into())
}

fn gl_answer(id: &str, note_id: i64, body: &str, position: Value) -> String {
    json!({
        "id": id, "individual_note": false,
        "notes": [{"id": note_id, "body": body, "author": {"username": "robin", "name": "Robin Okafor"},
            "created_at": "2026-03-02T10:00:00Z", "system": false, "resolvable": true, "resolved": false, "position": position}]
    })
    .to_string()
}

fn gl_draft(id: i64, body: &str, position: Value) -> String {
    json!({"id": id, "note": body, "discussion_id": null, "position": position}).to_string()
}

fn gh_answer(sent: &Value, id: i64, body: &str) -> Value {
    let mut a = sent.clone();
    a["id"] = json!(id);
    a["node_id"] = json!(format!("PRRC_kwDOAbCdEf{id}"));
    a["user"] = json!({"login": "robin"});
    a["created_at"] = json!("2026-03-02T10:00:00Z");
    a["body"] = json!(body);
    a
}

fn parse_gl_list(item: &MergeRequest, threads: &str, drafts: Result<&str, &str>) -> Result<(Vec<Discussion>, bool), String> {
    let drafts = drafts.map(str::to_owned).map_err(str::to_owned);
    *TAPE.lock().unwrap() = Some(Vec::new());
    *REPLIES.lock().unwrap() = vec![
        ("draft_notes", drafts),
        (" user", Ok(json!({"username": "robin", "name": "Robin Okafor"}).to_string())),
        ("merge_requests/7/discussions", Ok(threads.to_string())),
    ];
    let got = item.kind().discussions(item);
    REPLIES.lock().unwrap().clear();
    *TAPE.lock().unwrap() = None;
    got
}

fn parse_gh_list(item: &MergeRequest, comments: &str, resolved: Option<&str>) -> Result<(Vec<Discussion>, bool), String> {
    let empty = r#"{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}}"#;
    *TAPE.lock().unwrap() = Some(Vec::new());
    *REPLIES.lock().unwrap() = vec![
        ("issues/7/comments?", Ok("[]".into())),
        ("pulls/7/comments?", Ok(comments.to_string())),
        ("pulls/7/reviews?", Ok("[]".into())),
        ("reviewThreads", Ok(resolved.unwrap_or(empty).to_string())),
    ];
    let got = item.kind().discussions(item);
    REPLIES.lock().unwrap().clear();
    *TAPE.lock().unwrap() = None;
    got
}

struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        *TAPE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        REPLIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn frames(rt: &mut Runtime<App>) {
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
}

fn drawn(item: MergeRequest, files: Vec<FileDiff>, refs: DiffRefs) -> Runtime<App> {
    crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
    rt.update(move |s, _| {
        let mut store = Store::default();
        store.accounts.insert(item.forge, Account { me: Some(me()), open: vec![item.clone()], ..Account::default() });
        store.forge = item.forge;
        store.selected_id = Some(item.id.clone());
        store.offline = false;
        store.diffs.insert(item.id.clone(), Loadable::Loaded(Rc::new(files)));
        store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(vec![])));
        store.diff_refs.insert(item.id.clone(), refs);
        s.store = store;
        s.detail_tabs.insert(item.id.clone(), crate::ui::detail::Tab::Changes);
        s.pending_jump = Some(crate::ui::detail::Jump::Tab(crate::ui::detail::Tab::Changes));
    });
    frames(&mut rt);
    rt
}

fn line_key(item: &MergeRequest, files: &[FileDiff], new_line: i64) -> DraftKey {
    let idx = files[0].lines.iter().position(|l| l.kind == LineKind::Added && l.new_number == Some(new_line)).unwrap();
    DraftKey::Line(item.id.clone(), files[0].id(), idx)
}

fn post_in_window(rt: &mut Runtime<App>, item: &MergeRequest, files: &[FileDiff], line: &DiffLine, body: &str) {
    let key = line_key(item, files, line.new_number.unwrap());
    rt.update(move |s, _| {
        s.draft_mut(&key).text = body.into();
        s.line_comment = Some(key.clone());
        s.store.bg.inert = false;
        s.post(key.clone());
        s.store.bg.inert = true;
    });
}

fn wait_action(rt: &mut Runtime<App>) {
    let mut done = false;
    for _ in 0..1000 {
        rt.state.store.poll(0.0);
        if !rt.state.store.finished.is_empty() {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(done, "action did not finish");
    rt.update(|s, _| {
        s.settle_posts();
    });
    frames(rt);
}

fn has_thread(rt: &Runtime<App>, id: &str, tid: &str) -> bool {
    rt.state.store.discussions.get(id).and_then(Loadable::value).is_some_and(|ts| ts.iter().any(|t| t.id == tid))
}

fn count_thread(rt: &Runtime<App>, id: &str, tid: &str) -> usize {
    rt.state.store.discussions.get(id).and_then(Loadable::value).map_or(0, |ts| ts.iter().filter(|t| t.id == tid).count())
}

fn drawn_text(rt: &Runtime<App>, text: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(text)))
}

fn has_key(rt: &Runtime<App>, key: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn post_case(forge: Forge, body: &str) -> (MergeRequest, Vec<FileDiff>, DiffLine, String, String, String) {
    let item = if forge == Forge::Gitlab { gitlab_item() } else { github_item() };
    let files_a = files(forge, "let c = 4;");
    let line = added(&files_a, 12);
    let answer = if forge == Forge::Gitlab {
        let pos = gl_position(&files_a[0], &line, None, &refs('a'));
        let id = "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1";
        (gl_answer(id, 9_001, body, pos), id.to_string())
    } else {
        let sent = github::review_comment(&files_a[0], &line, None, &refs('a'), body).unwrap();
        let id = 123_456_789;
        (gh_answer(&sent, id, body).to_string(), format!("rc-{id}"))
    };
    (item, files_a, line, answer.0, answer.1, body.to_string())
}

fn gl_position(file: &FileDiff, line: &DiffLine, from: Option<&CommentRange>, r: &DiffRefs) -> Value {
    gitlab::line_position(file, line, from, r)
}

fn assert_not_shown(rt: &Runtime<App>, item: &MergeRequest, target: &str, body: &str, label: &str) {
    assert!(!has_thread(rt, &item.id, target), "{label}: unlisted answer thread must not be in the list");
    assert!(!drawn_text(rt, body), "{label}: comment must not be drawn on the new diff");
}

#[test]
fn posted_answer_is_not_shown_when_the_diff_moved_before_it() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        let (item, files_a, line, answer, target, body) = post_case(forge, "Answer before diff move");
        let mut rt = drawn(item.clone(), files_a.clone(), refs('a'));
        let mut guard = REPLIES.lock().unwrap();
        *guard = vec![("-X POST", ok(answer))];
        *TAPE.lock().unwrap() = Some(Vec::new());
        post_in_window(&mut rt, &item, &files_a, &line, &body);
        let files_b = files(forge, "let other = 9;");
        let item_id = item.id.clone();
        rt.update(move |s, _| {
            s.store.land_diffs(&item_id, Ok((files_b, Some(refs('b')))));
        });
        drop(guard);
        wait_action(&mut rt);
        assert_not_shown(&rt, &item, &target, &body, &format!("{forge:?} a"));
    }
}

#[test]
fn posted_answer_is_dropped_when_the_diff_moves_before_the_list() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        let (item, files_a, line, answer, target, body) = post_case(forge, "Answer before diff after");
        let mut rt = drawn(item.clone(), files_a.clone(), refs('a'));
        *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
        *TAPE.lock().unwrap() = Some(Vec::new());
        post_in_window(&mut rt, &item, &files_a, &line, &body);
        wait_action(&mut rt);
        let files_b = files(forge, "let other = 9;");
        let item_id = item.id.clone();
        rt.update(move |s, _| {
            s.store.land_diffs(&item_id, Ok((files_b, Some(refs('b')))));
            s.store.poll(0.0);
        });
        frames(&mut rt);
        assert_not_shown(&rt, &item, &target, &body, &format!("{forge:?} b"));
    }
}

#[test]
fn posted_answer_stays_dropped_when_the_list_then_fails() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        let (item, files_a, line, answer, target, body) = post_case(forge, "Answer before diff then list fails");
        let mut rt = drawn(item.clone(), files_a.clone(), refs('a'));
        *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
        *TAPE.lock().unwrap() = Some(Vec::new());
        post_in_window(&mut rt, &item, &files_a, &line, &body);
        wait_action(&mut rt);
        let files_b = files(forge, "let other = 9;");
        let item_id = item.id.clone();
        rt.update(move |s, _| {
            s.store.land_diffs(&item_id, Ok((files_b, Some(refs('b')))));
            s.store.poll(0.0);
        });
        let req = rt.state.store.request_of("threads", &item.id);
        let item_id = item.id.clone();
        rt.update(move |s, _| {
            s.store.bg.send(Msg::Threads { id: item_id, request: req, result: Err("list failed".into()) });
            s.store.poll(0.0);
        });
        frames(&mut rt);
        assert_not_shown(&rt, &item, &target, &body, &format!("{forge:?} c"));
    }
}

#[test]
fn posted_answer_is_not_shown_when_the_new_diff_has_no_refs() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        for before in [true, false] {
            let (item, files_a, line, answer, target, body) = post_case(forge, if before { "No refs before" } else { "No refs after" });
            let mut rt = drawn(item.clone(), files_a.clone(), refs('a'));
            if before {
                let mut guard = REPLIES.lock().unwrap();
                *guard = vec![("-X POST", ok(answer))];
                *TAPE.lock().unwrap() = Some(Vec::new());
                post_in_window(&mut rt, &item, &files_a, &line, &body);
                let files_b = files(forge, "let other = 9;");
                let item_id = item.id.clone();
                rt.update(move |s, _| {
                    s.store.land_diffs(&item_id, Ok((files_b, None)));
                });
                drop(guard);
                wait_action(&mut rt);
            } else {
                *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
                *TAPE.lock().unwrap() = Some(Vec::new());
                post_in_window(&mut rt, &item, &files_a, &line, &body);
                wait_action(&mut rt);
                let files_b = files(forge, "let other = 9;");
                let item_id = item.id.clone();
                rt.update(move |s, _| {
                    s.store.land_diffs(&item_id, Ok((files_b, None)));
                    s.store.poll(0.0);
                });
                frames(&mut rt);
            }
            assert_not_shown(&rt, &item, &target, &body, &format!("{forge:?} d before={before}"));
        }
    }
}

#[test]
fn a_removed_line_isnt_shown_on_other_old_code_when_only_the_target_branch_moved() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        for before in [true, false] {
            let item = if forge == Forge::Gitlab { gitlab_item() } else { github_item() };
            let files_a = files(forge, "let c = 4;");
            let line = files_a[0].lines.iter().find(|l| l.kind == LineKind::Removed).unwrap().clone();
            let body = "On a removed line";
            let (answer, target) = if forge == Forge::Gitlab {
                let id = "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1";
                (gl_answer(id, 9_001, body, gl_position(&files_a[0], &line, None, &refs('a'))), id)
            } else {
                let sent = github::review_comment(&files_a[0], &line, None, &refs('a'), body).unwrap();
                (gh_answer(&sent, 123_456_789, body).to_string(), "rc-123456789")
            };
            let mut store = Store::default();
            store.accounts.insert(forge, Account { me: Some(me()), open: vec![item.clone()], ..Account::default() });
            store.offline = false;
            store.diffs.insert(item.id.clone(), Loadable::Loaded(Rc::new(files_a.clone())));
            store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(vec![])));
            store.diff_refs.insert(item.id.clone(), refs('a'));
            let rebased = DiffRefs { base_sha: "3".repeat(40), start_sha: "3".repeat(40), ..refs('a') };
            let moved = files(forge, "let other = 9;");
            let shown = |s: &Store| s.discussions[&item.id].value().unwrap().iter().any(|t| t.id == target);
            *TAPE.lock().unwrap() = Some(Vec::new());
            let mut held = REPLIES.lock().unwrap();
            *held = vec![("-X POST", ok(answer))];
            store.comment_on_line(&item, &files_a[0], &line, None, Some(refs('a')), body.into());
            store.bg.inert = true;
            if before {
                store.land_diffs(&item.id, Ok((moved.clone(), Some(rebased.clone()))));
                store.poll(0.0);
            }
            drop(held);
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while store.busy.is_some() && std::time::Instant::now() < until {
                store.poll(0.0);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(store.busy.is_none(), "{forge:?}: the post finished");
            if !before {
                assert!(shown(&store), "{forge:?}: shown on the changes it was posted against");
                store.land_diffs(&item.id, Ok((moved, Some(rebased))));
                store.poll(0.0);
            }
            assert!(!shown(&store), "{forge:?} before={before}");
        }
    }
}

#[test]
fn posted_answer_with_another_commit_id_is_not_shown() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        let item = if forge == Forge::Gitlab { gitlab_item() } else { github_item() };
        let files_a = files(forge, "let c = 4;");
        let line = added(&files_a, 12);
        let body = "Answer on another commit";
        let answer = if forge == Forge::Gitlab {
            let pos = gl_position(&files_a[0], &line, None, &refs('b'));
            gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, pos)
        } else {
            let sent = github::review_comment(&files_a[0], &line, None, &refs('a'), body).unwrap();
            let mut a = gh_answer(&sent, 123_456_789, body);
            a["commit_id"] = json!(refs('b').head_sha);
            a.to_string()
        };
        let target = if forge == Forge::Gitlab { "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1" } else { "rc-123456789" };
        let mut rt = drawn(item.clone(), files_a.clone(), refs('a'));
        *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
        *TAPE.lock().unwrap() = Some(Vec::new());
        post_in_window(&mut rt, &item, &files_a, &line, body);
        wait_action(&mut rt);
        assert_not_shown(&rt, &item, target, body, &format!("{forge:?} e"));
    }
}

#[test]
fn posting_against_another_head_shows_nothing_until_the_list() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        for (label, head) in [("scoped comparison", 'b'), ("commit", 'c')] {
            let item = if forge == Forge::Gitlab { gitlab_item() } else { github_item() };
            let files_a = files(forge, "let c = 4;");
            let line = added(&files_a, 12);
            let body = "Posted on a scoped head";
            let answer = if forge == Forge::Gitlab {
                let pos = gl_position(&files_a[0], &line, None, &refs(head));
                gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, pos)
            } else {
                let sent = github::review_comment(&files_a[0], &line, None, &refs(head), body).unwrap();
                gh_answer(&sent, 123_456_789, body).to_string()
            };
            let target = if forge == Forge::Gitlab { "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1" } else { "rc-123456789" };
            let mut rt = drawn(item.clone(), files_a.clone(), refs('a'));
            *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
            *TAPE.lock().unwrap() = Some(Vec::new());
            let it = item.clone();
            let files_a2 = files_a.clone();
            let line2 = line.clone();
            rt.update(move |s, _| {
                s.store.bg.inert = false;
                s.store.comment_on_line(&it, &files_a2[0], &line2, None, Some(refs(head)), body.into());
                s.store.bg.inert = true;
            });
            wait_action(&mut rt);
            assert_not_shown(&rt, &item, target, body, &format!("{forge:?} {label} head"));
        }
    }
}

#[test]
fn unlisted_comment_has_no_edit_or_delete_until_the_list() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        let (item, files_a, line, answer, target, body) = post_case(forge, "Edit me after the list");
        let note_id = if forge == Forge::Gitlab { 9_001 } else { 123_456_789 };
        let mut rt = drawn(item.clone(), files_a.clone(), refs('a'));
        *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer.clone()))];
        *TAPE.lock().unwrap() = Some(Vec::new());
        post_in_window(&mut rt, &item, &files_a, &line, &body);
        wait_action(&mut rt);
        assert!(has_thread(&rt, &item.id, &target), "{forge:?}: the posted answer is drawn before the list");
        let note = rt
            .state
            .store
            .discussions
            .get(&item.id)
            .and_then(Loadable::value)
            .and_then(|ts| ts.iter().find(|t| t.id == target))
            .and_then(|t| t.notes.first())
            .cloned()
            .unwrap();
        assert!(!rt.state.store.wrote(&item, &note), "{forge:?}: an unlisted note is not writable");
        assert!(!has_key(&rt, &format!("edit-{note_id}")), "{forge:?}: no Edit before the list");
        assert!(!has_key(&rt, &format!("delete-{note_id}")), "{forge:?}: no Delete before the list");
        assert!(has_key(&rt, "reply"), "{forge:?}: Reply stays before the list");
        if forge == Forge::Gitlab {
            assert!(has_key(&rt, "resolve"), "GitLab: Resolve stays before the list");
        }

        let list = if forge == Forge::Gitlab {
            parse_gl_list(&item, &format!("[{answer}]"), Ok("[]")).unwrap()
        } else {
            parse_gh_list(&item, &format!("[{answer}]"), None).unwrap()
        };
        let req = rt.state.store.request_of("threads", &item.id);
        let item_id = item.id.clone();
        rt.update(move |s, _| {
            s.store.bg.send(Msg::Threads { id: item_id, request: req, result: Ok(list) });
            s.store.poll(0.0);
        });
        frames(&mut rt);
        assert!(has_thread(&rt, &item.id, &target), "{forge:?}: the list shows the comment");
        let note = rt
            .state
            .store
            .discussions
            .get(&item.id)
            .and_then(Loadable::value)
            .and_then(|ts| ts.iter().find(|t| t.id == target))
            .and_then(|t| t.notes.first())
            .cloned()
            .unwrap();
        assert!(rt.state.store.wrote(&item, &note), "{forge:?}: a listed note is writable");
        assert!(has_key(&rt, &format!("edit-{note_id}")), "{forge:?}: Edit after the list");
        assert!(has_key(&rt, &format!("delete-{note_id}")), "{forge:?}: Delete after the list");
    }
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path = std::env::temp_dir().join(format!("mrow-line-unlisted-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        Dir(path)
    }
    fn disk(&self) -> Disk {
        Disk::at(&self.0)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn editing_a_just_shown_comment_cannot_resurrect_it_after_a_list_without_it() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        let dir = Dir::new(if forge == Forge::Gitlab { "gitlab-edit" } else { "github-edit" });
        let (item, files_a, line, answer, target, body) = post_case(forge, "Edit before the list");
        let note_id = if forge == Forge::Gitlab { 9_001 } else { 123_456_789 };
        let at = item.updated_at;
        let files_b = files(forge, "let other = 9;");
        let disk = dir.disk();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        let it = item.clone();
        let fa = files_a.clone();
        rt.update(move |s, _| {
            let mut store = Store::default();
            store.bg.inert = true;
            store.restore(disk);
            store.accounts.insert(forge, Account { me: Some(me()), open: vec![it.clone()], ..Account::default() });
            store.forge = forge;
            store.selected_id = Some(it.id.clone());
            store.offline = false;
            store.land_diffs(&it.id, Ok((fa, Some(refs('a')))));
            store.poll(0.0);
            store.load_details_if_needed(&it);
            let req = store.request_of("threads", &it.id);
            store.bg.send(Msg::Threads { id: it.id.clone(), request: req, result: Ok((vec![], false)) });
            store.poll(0.0);
            s.store = store;
            s.detail_tabs.insert(it.id.clone(), crate::ui::detail::Tab::Changes);
            s.pending_jump = Some(crate::ui::detail::Jump::Tab(crate::ui::detail::Tab::Changes));
        });
        frames(&mut rt);
        let initial = dir.disk().read_detail(&item.id, at).expect("initial detail saved");
        assert_eq!(initial.files, files_a, "{forge:?}: initial files");
        assert!(initial.threads.is_empty(), "{forge:?}: initial threads");

        *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
        *TAPE.lock().unwrap() = Some(Vec::new());
        post_in_window(&mut rt, &item, &files_a, &line, &body);
        wait_action(&mut rt);

        let list = if forge == Forge::Gitlab { parse_gl_list(&item, "[]", Ok("[]")).unwrap() } else { parse_gh_list(&item, "[]", None).unwrap() };
        let req = rt.state.store.request_of("threads", &item.id);
        if has_key(&rt, &format!("edit-{note_id}")) {
            let before = rt.state.store.finished.len();
            *TAPE.lock().unwrap() = Some(Vec::new());
            let mut guard = REPLIES.lock().unwrap();
            *guard = vec![(if forge == Forge::Gitlab { "-X PUT" } else { "-X PATCH" }, Err("edit failed".into()))];
            let id = item.id.clone();
            let th = target.clone();
            let key = DraftKey::Revise(id.clone(), th.clone(), note_id);
            rt.update(move |s, _| {
                s.edit_posted(&id, &th, note_id);
                s.draft_mut(&key).text = "Edited before the list".into();
                s.store.bg.inert = false;
                s.post(key.clone());
                s.store.bg.inert = true;
            });
            let id = item.id.clone();
            let result = list.clone();
            rt.update(move |s, _| {
                s.store.bg.send(Msg::Threads { id, request: req, result: Ok(result) });
                s.store.poll(0.0);
            });
            drop(guard);
            for _ in 0..1000 {
                rt.state.store.poll(0.0);
                if rt.state.store.finished.len() > before {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            rt.update(|s, _| {
                s.settle_posts();
            });
        } else {
            let id = item.id.clone();
            let result = list;
            rt.update(move |s, _| {
                s.store.bg.send(Msg::Threads { id, request: req, result: Ok(result) });
                s.store.poll(0.0);
            });
        }
        let id = item.id.clone();
        let fb = files_b.clone();
        rt.update(move |s, _| {
            s.store.land_diffs(&id, Ok((fb.clone(), Some(refs('b')))));
            s.store.poll(0.0);
        });
        frames(&mut rt);
        assert!(!has_thread(&rt, &item.id, &target), "{forge:?}: the failed edit must not bring the comment back");
        assert!(!drawn_text(&rt, &body), "{forge:?}: the comment must not be drawn after the diffs land");
        assert!(!has_key(&rt, &format!("edit-{note_id}")), "{forge:?}: no Edit after the list left it out");
        let saved = dir.disk().read_detail(&item.id, at).expect("detail after diffs");
        assert_eq!(saved.files, files_b, "{forge:?}: the new diffs are saved");
        assert!(saved.threads.is_empty(), "{forge:?}: the comment is not saved to disk");
    }
}

#[test]
fn head_move_drops_the_unlisted_comment_and_the_list_shows_it_once_where_it_says() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        let (item, files_a, line, answer, target, body) = post_case(forge, "Move head then list");
        let mut rt = drawn(item.clone(), files_a.clone(), refs('a'));
        *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
        *TAPE.lock().unwrap() = Some(Vec::new());
        post_in_window(&mut rt, &item, &files_a, &line, &body);
        wait_action(&mut rt);
        assert!(has_thread(&rt, &item.id, &target), "{forge:?}: shown before the move");
        let files_b = files(forge, "let other = 9;");
        let id = item.id.clone();
        rt.update(move |s, _| {
            s.store.land_diffs(&id, Ok((files_b, Some(refs('b')))));
            s.store.poll(0.0);
        });
        frames(&mut rt);
        assert!(!has_thread(&rt, &item.id, &target), "{forge:?}: a moved head drops the unlisted comment");
        assert!(!drawn_text(&rt, &body), "{forge:?}: not drawn after the move");
        let files_b = files(forge, "let other = 9;");
        let list_answer = if forge == Forge::Gitlab {
            let pos = gl_position(&files_b[0], &added(&files_b, 12), None, &refs('b'));
            gl_answer(&target, 9_001, &body, pos)
        } else {
            let sent = github::review_comment(&files_b[0], &added(&files_b, 12), None, &refs('b'), &body).unwrap();
            gh_answer(&sent, 123_456_789, &body).to_string()
        };
        let list = if forge == Forge::Gitlab {
            parse_gl_list(&item, &format!("[{list_answer}]"), Ok("[]")).unwrap()
        } else {
            parse_gh_list(&item, &format!("[{list_answer}]"), None).unwrap()
        };
        let listed = list.0.iter().find(|t| t.id == target).cloned().expect("the list has the thread");
        let req = rt.state.store.request_of("threads", &item.id);
        let id = item.id.clone();
        rt.update(move |s, _| {
            s.store.bg.send(Msg::Threads { id, request: req, result: Ok(list) });
            s.store.poll(0.0);
        });
        frames(&mut rt);
        assert_eq!(count_thread(&rt, &item.id, &target), 1, "{forge:?}: once");
        let got = rt.state.store.discussions.get(&item.id).and_then(Loadable::value).and_then(|ts| ts.iter().find(|t| t.id == target)).cloned().unwrap();
        assert_eq!(got.notes[0].position, listed.notes[0].position, "{forge:?}: where the list says");
        assert!(drawn_text(&rt, &body), "{forge:?}: drawn after the list");
    }
}

#[test]
fn two_unlisted_comments_drop_on_head_move_and_another_request_stays() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let item1 = gitlab_item();
    let mut item2 = gitlab_item();
    item2.id = "gid://gitlab/MergeRequest/4712".into();
    item2.iid = "8".into();
    item2.web_url = "https://gitlab.example/fieldnotes/ledger/-/merge_requests/8".into();
    let files_a = files(Forge::Gitlab, "let c = 4;");
    let line = added(&files_a, 12);
    let refs_a = refs('a');
    let mut store = Store::default();
    store.bg.inert = true;
    store.accounts.insert(Forge::Gitlab, Account { me: Some(me()), open: vec![item1.clone(), item2.clone()], ..Account::default() });
    store.forge = Forge::Gitlab;
    store.selected_id = Some(item1.id.clone());
    store.offline = false;
    for item in [&item1, &item2] {
        store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(vec![])));
        store.diff_refs.insert(item.id.clone(), refs_a.clone());
    }
    let bodies = ["One", "Two", "Other"];
    let ids = ["5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f2", "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f3"];
    let targets = [(item1.clone(), ids[0], 9_001, bodies[0]), (item1.clone(), ids[1], 9_002, bodies[1]), (item2.clone(), ids[2], 9_003, bodies[2])];
    for (item, id, note_id, body) in targets {
        let pos = gl_position(&files_a[0], &line, None, &refs_a);
        let answer = gl_answer(id, note_id, body, pos);
        *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
        *TAPE.lock().unwrap() = Some(Vec::new());
        store.bg.inert = false;
        let ticket = store.comment_on_line(&item, &files_a[0], &line, None, Some(refs_a.clone()), body.into());
        store.bg.inert = true;
        for _ in 0..1000 {
            store.poll(0.0);
            if store.finished.get(&ticket) == Some(&true)
                && store.discussions.get(&item.id).and_then(Loadable::value).is_some_and(|ts| ts.iter().any(|t| t.id == id))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(store.discussions.get(&item.id).and_then(Loadable::value).is_some_and(|ts| ts.iter().any(|t| t.id == id)));
    }
    let files_b = files(Forge::Gitlab, "let other = 9;");
    store.land_diffs(&item1.id, Ok((files_b, Some(refs('b')))));
    store.poll(0.0);
    assert!(store.discussions.get(&item1.id).and_then(Loadable::value).is_some_and(|ts| ts.is_empty()), "both unlisted comments of the moved request drop");
    let other = store.discussions.get(&item2.id).and_then(Loadable::value).cloned().unwrap();
    assert_eq!(other.len(), 1, "another request's unlisted comment stays");
    assert_eq!(other[0].id, ids[2]);
}

#[test]
fn disk_is_not_written_while_unlisted_nor_after_a_head_move_until_the_list_both_forges() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        let dir = Dir::new(if forge == Forge::Gitlab { "disk-gl" } else { "disk-gh" });
        let (item, files_a, line, answer, target, body) = post_case(forge, "Disk until list");
        let at = item.updated_at;
        let disk = dir.disk();
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut store = Store::default();
        store.bg.inert = true;
        store.restore(disk);
        store.accounts.insert(forge, Account { me: Some(me()), open: vec![item.clone()], ..Account::default() });
        store.forge = forge;
        store.selected_id = Some(item.id.clone());
        store.offline = false;
        store.land_diffs(&item.id, Ok((files_a.clone(), Some(refs('a')))));
        store.poll(0.0);
        store.load_details_if_needed(&item);
        let req = store.request_of("threads", &item.id);
        store.bg.send(Msg::Threads { id: item.id.clone(), request: req, result: Ok((vec![], false)) });
        store.poll(0.0);
        let initial = dir.disk().read_detail(&item.id, at).expect("initial detail");
        assert_eq!(initial.files, files_a);
        assert!(initial.threads.is_empty());

        *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
        *TAPE.lock().unwrap() = Some(Vec::new());
        store.bg.inert = false;
        let ticket = store.comment_on_line(&item, &files_a[0], &line, None, Some(refs('a')), body.clone().into());
        store.bg.inert = true;
        for _ in 0..1000 {
            store.poll(0.0);
            if store.finished.get(&ticket) == Some(&true)
                && store.discussions.get(&item.id).and_then(Loadable::value).is_some_and(|ts| ts.iter().any(|t| t.id == target))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let still = dir.disk().read_detail(&item.id, at).expect("detail after answer");
        assert_eq!(still, initial, "{forge:?}: nothing written while unlisted");
        let files_b = files(forge, "let other = 9;");
        store.land_diffs(&item.id, Ok((files_b.clone(), Some(refs('b')))));
        store.poll(0.0);
        let moved = dir.disk().read_detail(&item.id, at).expect("detail after move");
        assert_eq!(moved, initial, "{forge:?}: nothing written after the move before the list");
        let list_answer = if forge == Forge::Gitlab {
            let pos = gl_position(&files_b[0], &added(&files_b, 12), None, &refs('b'));
            gl_answer(&target, 9_001, &body, pos)
        } else {
            let sent = github::review_comment(&files_b[0], &added(&files_b, 12), None, &refs('b'), &body).unwrap();
            gh_answer(&sent, 123_456_789, &body).to_string()
        };
        let list = if forge == Forge::Gitlab {
            parse_gl_list(&item, &format!("[{list_answer}]"), Ok("[]")).unwrap()
        } else {
            parse_gh_list(&item, &format!("[{list_answer}]"), None).unwrap()
        };
        let req = store.request_of("threads", &item.id);
        store.bg.send(Msg::Threads { id: item.id.clone(), request: req, result: Ok(list) });
        store.poll(0.0);
        let now = dir.disk().read_detail(&item.id, at).expect("detail after list");
        assert_eq!(now.files, files_b, "{forge:?}: the list writes the new diffs");
        assert_eq!(now.threads.len(), 1, "{forge:?}: the list writes its thread");
        assert_eq!(now.threads[0].id, target);
    }
}

#[test]
fn held_line_comments_show_nothing_until_the_list_both_forges() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for forge in [Forge::Gitlab, Forge::Github] {
        let item = if forge == Forge::Gitlab { gitlab_item() } else { github_item() };
        let files_a = files(forge, "let c = 4;");
        let line = added(&files_a, 12);
        let body = "Held until the list";
        let target = if forge == Forge::Gitlab { "draft-777" } else { "pc-333333333" };
        let mut rt = drawn(item.clone(), files_a.clone(), refs('a'));
        if forge == Forge::Gitlab {
            let pos = gl_position(&files_a[0], &line, None, &refs('a'));
            let answer = gl_draft(777, body, pos);
            *REPLIES.lock().unwrap() = vec![("-X POST", ok(answer))];
        } else {
            *REPLIES.lock().unwrap() = vec![
                ("reviews(states: PENDING", ok(json!({"data":{"node":{"reviews":{"nodes":[]}}}}).to_string())),
                ("addPullRequestReview", ok(json!({"data":{"addPullRequestReview":{"clientMutationId":null}}}).to_string())),
            ];
        }
        *TAPE.lock().unwrap() = Some(Vec::new());
        let key = line_key(&item, &files_a, 12);
        rt.update(move |s, _| {
            s.draft_mut(&key).text = body.into();
            s.line_comment = Some(key.clone());
            s.store.bg.inert = false;
            s.hold(key.clone());
            s.store.bg.inert = true;
        });
        wait_action(&mut rt);
        assert_not_shown(&rt, &item, target, body, &format!("{forge:?} held"));
        let list = if forge == Forge::Gitlab {
            let pos = gl_position(&files_a[0], &line, None, &refs('a'));
            let drafts = format!("[{}]", gl_draft(777, body, pos));
            parse_gl_list(&item, "[]", Ok(drafts.as_str())).unwrap()
        } else {
            let review = json!({"id": 999, "body": null, "user": {"login": "robin"}, "state": "PENDING", "submitted_at": null});
            let pending = json!([{
                "id": 333_333_333, "node_id": "PRRC_kwDOAbCdEf333", "body": body, "user": {"login": "robin"},
                "created_at": "2026-03-02T10:00:00Z", "path": "src/export/job.rs", "line": 12, "side": "RIGHT", "pull_request_review_id": 999
            }]);
            let list = github::discussions_from_json("[]", "[]", &format!("[{review}]"), Default::default(), Some(&pending.to_string())).unwrap();
            (list, true)
        };
        let req = rt.state.store.request_of("threads", &item.id);
        let id = item.id.clone();
        rt.update(move |s, _| {
            s.store.bg.send(Msg::Threads { id, request: req, result: Ok(list) });
            s.store.poll(0.0);
        });
        frames(&mut rt);
        assert!(has_thread(&rt, &item.id, target), "{forge:?}: the list shows the held comment");
        assert!(drawn_text(&rt, body), "{forge:?}: drawn after the list");
    }
}
