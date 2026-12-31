//! Line comments shown from the forge's answer: real-shaped data, real parsers, and the
//! store's list races. Every id here is shaped like the forge's own; nothing touches a real
//! account or forge.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use chrono::Utc;
use serde_json::{Value, json};

use super::super::cache::Disk;
use super::super::forge::Forge;
use super::super::prefs;
use super::super::store::{Account, Loadable, Msg, Store};

use super::super::cli::{REPLIES, TAPE};
use super::super::diff::{DiffLine, LineKind};
use super::super::models::*;
use super::super::{github, gitlab};

const GL_ID: &str = "gid://gitlab/MergeRequest/4711";
const GH_ID: &str = "PR_kwDOAbCdEf";
const SHA: &str = "5e1f0a9c2b7db84372a1520bd84e2ba9a29f0491";

fn refs() -> DiffRefs {
    DiffRefs { base_sha: "1".repeat(40), start_sha: "2".repeat(40), head_sha: SHA.into() }
}

fn me() -> Person {
    Person::new("robin", "Robin Okafor")
}

fn gitlab_item() -> MergeRequest {
    let raw = json!({
        "id": GL_ID, "iid": "7", "title": "Round totals once",
        "webUrl": "https://gitlab.example/fieldnotes/ledger/-/merge_requests/7",
        "createdAt": "2026-03-01T09:00:00Z", "updatedAt": "2026-03-02T09:00:00Z",
        "state": "opened", "draft": false, "sourceBranch": "round-once", "targetBranch": "main",
        "diffHeadSha": SHA,
        "project": {"fullPath": "fieldnotes/ledger", "name": "ledger", "repository": {"rootRef": "main"}},
        "reviewers": {"nodes": []}, "approvedBy": {"nodes": []}, "notes": {"nodes": []}
    });
    let item = gitlab::request_from_json(&raw.to_string()).expect("real GitLab request parses");
    assert_eq!(item.id, GL_ID);
    item
}

fn github_item(id: &str) -> MergeRequest {
    let raw = json!({
        "id": id, "number": 7, "title": "Round totals once",
        "url": "https://github.example/acme/web/pull/7",
        "createdAt": "2026-03-01T09:00:00Z", "updatedAt": "2026-03-02T09:00:00Z",
        "state": "OPEN", "isDraft": false, "headRefName": "f", "baseRefName": "main",
        "totalCommentsCount": 0, "body": "b", "additions": 1, "deletions": 2, "changedFiles": 1,
        "repository": {"nameWithOwner": "acme/web", "name": "web"},
        "author": {"login": "ann", "name": "Ann"},
        "reviewRequests": {"nodes": []}, "latestReviews": {"nodes": []},
        "labels": {"nodes": []}, "commits": {"nodes": []}, "timelineItems": {"nodes": []}
    });
    let item = github::build_from_json(&raw.to_string(), "robin", false).expect("real GitHub pull parses");
    assert_eq!(item.id, id);
    item
}

fn patch() -> &'static str {
    "@@ -10,3 +10,5 @@ fn next() {\n let a = 1;\n-let b = 2;\n+let b = 3;\n+let c = 4;\n let d = 5;\n"
}

fn gitlab_files() -> Vec<FileDiff> {
    let raw = json!([{
        "old_path": "src/export/job.rs", "new_path": "src/export/job.rs",
        "diff": patch(), "new_file": false, "renamed_file": false, "deleted_file": false
    }]);
    gitlab::file_diffs_from_json(&serde_json::to_vec(&raw).unwrap()).expect("real GitLab files parse")
}

fn github_files() -> Vec<FileDiff> {
    let raw = json!({"files": [{
        "filename": "src/export/job.rs", "status": "modified", "changes": 4, "patch": patch()
    }]});
    github::commit_files(&serde_json::to_vec(&raw).unwrap()).expect("real GitHub files parse")
}

fn added(files: &[FileDiff], new_line: i64) -> DiffLine {
    files[0].lines.iter().find(|l| l.kind == LineKind::Added && l.new_number == Some(new_line)).expect("an added line").clone()
}

fn context(files: &[FileDiff], new_line: i64) -> DiffLine {
    files[0].lines.iter().find(|l| l.kind == LineKind::Context && l.new_number == Some(new_line)).expect("a context line").clone()
}

fn replies(list: Vec<(&'static str, Result<String, String>)>) {
    *REPLIES.lock().unwrap() = list;
    *TAPE.lock().unwrap() = Some(Vec::new());
}

fn ok(s: impl Into<String>) -> Result<String, String> {
    Ok(s.into())
}

fn fail(s: impl Into<String>) -> Result<String, String> {
    Err(s.into())
}

fn calls() -> Vec<String> {
    REPLIES.lock().unwrap().clear();
    TAPE.lock().unwrap().take().unwrap_or_default().into_iter().map(|(_, said)| said).collect()
}

fn with_cli<T>(list: Vec<(&'static str, Result<String, String>)>, f: impl FnOnce() -> T) -> (T, Vec<String>) {
    replies(list);
    let out = f();
    (out, calls())
}

fn gl_position(file: &FileDiff, line: &DiffLine, from: Option<&CommentRange>, r: &DiffRefs) -> Value {
    gitlab::line_position(file, line, from, r)
}

fn gl_answer(id: &str, note_id: i64, body: &str, position: Value) -> String {
    json!({
        "id": id,
        "individual_note": false,
        "notes": [{
            "id": note_id, "body": body,
            "author": {"username": "robin", "name": "Robin Okafor"},
            "created_at": "2026-03-02T10:00:00Z", "system": false,
            "resolvable": true, "resolved": false, "position": position
        }]
    })
    .to_string()
}

fn gl_draft(id: i64, body: &str, position: Value) -> String {
    json!({"id": id, "note": body, "discussion_id": null, "position": position}).to_string()
}

fn gh_answer(sent: &Value, id: i64, body: &str) -> Value {
    let mut answer = sent.clone();
    answer["id"] = json!(id);
    answer["node_id"] = json!(format!("PRRC_kwDOAbCdEf{id}"));
    answer["user"] = json!({"login": "robin"});
    answer["created_at"] = json!("2026-03-02T10:00:00Z");
    answer["body"] = json!(body);
    answer
}

fn gh_posted_thread(answer: &Value) -> Discussion {
    let lines = serde_json::to_string(&vec![answer.clone()]).unwrap();
    github::discussions_from_json("[]", &lines, "[]", Default::default(), None).expect("real GitHub comment parses").remove(0)
}

#[test]
fn a_gitlab_posted_answer_goes_through_the_list_parser_and_only_placeable_answers_show() {
    let _serial = crate::test_support::serial();
    let item = gitlab_item();
    let files = gitlab_files_alias();
    let file = &files[0];
    let line = added(&files, 12);
    let body = "A line comment from the answer.";
    let pos = gl_position(file, &line, None, &refs());
    let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, pos.clone());
    let (got, tape) = with_cli(vec![("-X POST", ok(answer.clone()))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
    let thread = got.expect("the POST succeeds").expect("the answer is placeable");
    let listed = gitlab::discussions_from_json(format!("[{answer}]").as_bytes()).unwrap().remove(0);
    assert_eq!(thread.id, listed.id, "same id as the list parser");
    assert_eq!((thread.notes[0].id, thread.notes[0].body.as_str()), (9_001, body));
    assert_eq!(thread.notes[0].author, me());
    assert_eq!(thread.notes[0].position, listed.notes[0].position);
    assert!(tape.iter().any(|c| c.contains(body) && c.contains("POST") && c.contains("discussions")), "{tape:#?}");

    // Missing key == null: an added line has no old_line, so omitting it or writing null both match.
    for mut p in [pos.clone(), pos.clone()] {
        if let Some(o) = p.as_object_mut() {
            o.remove("old_line");
        }
        let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_002, body, p);
        let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
        assert!(matches!(got, Ok(Some(_))), "missing old_line matches null: {got:?}");
    }
    let mut null_pos = pos.clone();
    null_pos["old_line"] = Value::Null;
    let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_003, body, null_pos);
    let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
    assert!(matches!(got, Ok(Some(_))), "null old_line matches absent: {got:?}");

    // A range is compared only when sent; an answer's line_range is ignored otherwise.
    let first = context(&files, 10);
    let range = CommentRange { first: first.clone(), old_side: false };
    let ranged_pos = gl_position(file, &line, Some(&range), &refs());
    let ranged_answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_004, body, ranged_pos.clone());
    let (got, _) = with_cli(vec![("-X POST", ok(ranged_answer))], || item.kind().comment_on_line(&item, file, &line, Some(&range), &refs(), body));
    assert!(matches!(got, Ok(Some(_))), "matching range shows: {got:?}");
    let mut extra_range = pos.clone();
    extra_range["line_range"] = ranged_pos["line_range"].clone();
    let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_005, body, extra_range);
    let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
    assert!(matches!(got, Ok(Some(_))), "line_range ignored when not sent: {got:?}");

    // Odd answers: the forge took it, so never Err and never Some.
    let odd = vec![
        "not json".to_string(),
        json!({"id": "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", "individual_note": false}).to_string(),
        gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_006, "", pos.clone()),
    ];
    for reply in odd {
        let (got, _) = with_cli(vec![("-X POST", ok(reply))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
        assert_eq!(got, Ok(None), "odd answer is taken, not placed");
    }
    for key in ["old_path", "new_path", "old_line", "new_line", "head_sha"] {
        let mut p = pos.clone();
        p[key] = if key.ends_with("_line") { json!(99) } else { json!("wrong") };
        let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_010, body, p);
        let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
        assert_eq!(got, Ok(None), "differing {key} is not placeable");
    }
    let mut bad_range = ranged_pos.clone();
    bad_range["line_range"]["start"]["new_line"] = json!(99);
    let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_011, body, bad_range);
    let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().comment_on_line(&item, file, &line, Some(&range), &refs(), body));
    assert_eq!(got, Ok(None), "differing range start new_line is not placeable");
    for end in ["start", "end"] {
        for key in ["old_line", "new_line", "type"] {
            let mut p = ranged_pos.clone();
            p["line_range"][end][key] = json!("wrong");
            let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_012, body, p);
            let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().comment_on_line(&item, file, &line, Some(&range), &refs(), body));
            assert_eq!(got, Ok(None), "differing line_range {end}.{key} is not placeable");
        }
    }
    let (got, _) = with_cli(vec![("-X POST", fail("glab: HTTP 500"))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
    assert_eq!(got, Err("glab: HTTP 500".into()), "a failed POST stays an error");
}

fn gitlab_files_alias() -> Vec<FileDiff> {
    gitlab_files()
}

#[test]
fn a_gitlab_held_answer_goes_through_with_drafts_and_needs_me() {
    let _serial = crate::test_support::serial();
    let item = gitlab_item();
    let files = gitlab_files();
    let file = &files[0];
    let line = added(&files, 12);
    let body = "Held line comment.";
    let pos = gl_position(file, &line, None, &refs());
    let answer = gl_draft(7_777, body, pos.clone());
    let (got, tape) = with_cli(vec![("-X POST", ok(answer.clone()))], || item.kind().draft_on_line(&item, file, &line, None, &refs(), body, Some(&me())));
    let thread = got.expect("the POST succeeds").expect("the draft answer is placeable");
    let listed = gitlab::discussions_with_drafts_from_json("[]", &format!("[{answer}]"), &me(), Utc::now()).unwrap().remove(0);
    assert_eq!(thread.id, listed.id, "same id as the list parser");
    assert_eq!(thread.id, "draft-7777");
    assert_eq!((thread.notes[0].id, thread.notes[0].body.as_str(), thread.notes[0].pending), (7_777, body, true));
    assert_eq!(thread.notes[0].author, me());
    assert!(tape.iter().any(|c| c.contains(body) && c.contains("draft_notes") && c.contains("POST")), "{tape:#?}");

    let (got, _) = with_cli(vec![("-X POST", ok(answer.clone()))], || item.kind().draft_on_line(&item, file, &line, None, &refs(), body, None));
    assert_eq!(got, Ok(None), "without me the held answer cannot name its author");

    for mut p in [pos.clone(), pos.clone()] {
        if let Some(o) = p.as_object_mut() {
            o.remove("old_line");
        }
        let answer = gl_draft(7_778, body, p);
        let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().draft_on_line(&item, file, &line, None, &refs(), body, Some(&me())));
        assert!(matches!(got, Ok(Some(_))), "missing old_line matches null: {got:?}");
    }
    let first = context(&files, 10);
    let range = CommentRange { first, old_side: false };
    let ranged_pos = gl_position(file, &line, Some(&range), &refs());
    let ranged = gl_draft(7_779, body, ranged_pos.clone());
    let (got, _) = with_cli(vec![("-X POST", ok(ranged))], || item.kind().draft_on_line(&item, file, &line, Some(&range), &refs(), body, Some(&me())));
    assert!(matches!(got, Ok(Some(_))), "matching range shows: {got:?}");
    let mut extra_range = pos.clone();
    extra_range["line_range"] = ranged_pos["line_range"].clone();
    let answer = gl_draft(7_780, body, extra_range);
    let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().draft_on_line(&item, file, &line, None, &refs(), body, Some(&me())));
    assert!(matches!(got, Ok(Some(_))), "line_range ignored when not sent: {got:?}");

    let odd = vec![
        "not json".to_string(),
        json!({"id": 7_781, "note": body}).to_string(),
        gl_draft(7_782, "a different note", pos.clone()),
        gl_draft(7_783, "", pos.clone()),
    ];
    for reply in odd {
        let (got, _) = with_cli(vec![("-X POST", ok(reply))], || item.kind().draft_on_line(&item, file, &line, None, &refs(), body, Some(&me())));
        assert_eq!(got, Ok(None), "odd held answer is taken, not placed");
    }
    for key in ["old_path", "new_path", "old_line", "new_line", "head_sha"] {
        let mut p = pos.clone();
        p[key] = if key.ends_with("_line") { json!(99) } else { json!("wrong") };
        let answer = gl_draft(7_790, body, p);
        let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().draft_on_line(&item, file, &line, None, &refs(), body, Some(&me())));
        assert_eq!(got, Ok(None), "differing {key} is not placeable");
    }
    for end in ["start", "end"] {
        for key in ["old_line", "new_line", "type"] {
            let mut p = ranged_pos.clone();
            p["line_range"][end][key] = json!("wrong");
            let answer = gl_draft(7_791, body, p);
            let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().draft_on_line(&item, file, &line, Some(&range), &refs(), body, Some(&me())));
            assert_eq!(got, Ok(None), "differing line_range {end}.{key} is not placeable");
        }
    }
    let (got, _) = with_cli(vec![("-X POST", fail("glab: HTTP 500"))], || item.kind().draft_on_line(&item, file, &line, None, &refs(), body, Some(&me())));
    assert_eq!(got, Err("glab: HTTP 500".into()), "a failed POST stays an error");
}

#[test]
fn a_github_posted_answer_goes_through_threads_of_and_only_placeable_answers_show() {
    let _serial = crate::test_support::serial();
    let item = github_item(GH_ID);
    let files = github_files();
    let file = &files[0];
    let line = added(&files, 12);
    let body = "A GitHub line comment from the answer.";
    let sent = github::review_comment(file, &line, None, &refs(), body).unwrap();
    let answer = gh_answer(&sent, 123_456_789, body);
    let (got, tape) = with_cli(vec![("/pulls/7/comments", ok(answer.to_string()))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
    let thread = got.expect("the POST succeeds").expect("the answer is placeable");
    let listed = gh_posted_thread(&answer);
    assert_eq!(thread.id, listed.id, "same id as the list parser");
    assert_eq!(thread.id, "rc-123456789");
    assert_eq!((thread.notes[0].id, thread.notes[0].body.as_str()), (123_456_789, body));
    assert_eq!(thread.notes[0].author, Person::new("robin", "robin"));
    assert!(tape.iter().any(|c| c.contains(body) && c.contains("POST") && c.contains("/pulls/7/comments")), "{tape:#?}");

    let first = context(&files, 10);
    let range = CommentRange { first, old_side: false };
    let ranged_sent = github::review_comment(file, &line, Some(&range), &refs(), body).unwrap();
    let ranged_answer = gh_answer(&ranged_sent, 123_456_790, body);
    let (got, _) =
        with_cli(vec![("/pulls/7/comments", ok(ranged_answer.to_string()))], || item.kind().comment_on_line(&item, file, &line, Some(&range), &refs(), body));
    assert!(matches!(got, Ok(Some(_))), "matching range shows: {got:?}");

    let mut odd = vec!["not json".to_string(), json!({"id": 1, "body": body}).to_string(), gh_answer(&sent, 123_456_791, "").to_string()];
    let mut missing = answer.clone();
    missing.as_object_mut().unwrap().remove("id");
    odd.push(missing.to_string());
    for reply in odd {
        let (got, _) = with_cli(vec![("/pulls/7/comments", ok(reply))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
        assert_eq!(got, Ok(None), "odd answer is taken, not placed");
    }
    for (key, wrong) in [("path", json!("other.rs")), ("line", json!(99)), ("side", json!("LEFT"))] {
        let mut a = answer.clone();
        a[key] = wrong;
        let (got, _) = with_cli(vec![("/pulls/7/comments", ok(a.to_string()))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
        assert_eq!(got, Ok(None), "differing {key} is not placeable");
    }
    for (key, wrong) in [("start_line", json!(99)), ("start_side", json!("LEFT"))] {
        let mut a = ranged_answer.clone();
        a[key] = wrong;
        let (got, _) =
            with_cli(vec![("/pulls/7/comments", ok(a.to_string()))], || item.kind().comment_on_line(&item, file, &line, Some(&range), &refs(), body));
        assert_eq!(got, Ok(None), "differing {key} is not placeable");
    }
    // Missing key == null for start_line/start_side when no range was sent.
    let mut absent = answer.clone();
    absent.as_object_mut().unwrap().remove("start_line");
    absent.as_object_mut().unwrap().remove("start_side");
    let (got, _) = with_cli(vec![("/pulls/7/comments", ok(absent.to_string()))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
    assert!(matches!(got, Ok(Some(_))), "missing start fields match null when not sent: {got:?}");
    let mut null_start = answer.clone();
    null_start["start_line"] = Value::Null;
    null_start["start_side"] = Value::Null;
    let (got, _) = with_cli(vec![("/pulls/7/comments", ok(null_start.to_string()))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
    assert!(matches!(got, Ok(Some(_))), "null start fields match absent: {got:?}");
    let (got, _) = with_cli(vec![("/pulls/7/comments", fail("gh: HTTP 500"))], || item.kind().comment_on_line(&item, file, &line, None, &refs(), body));
    assert_eq!(got, Err("gh: HTTP 500".into()), "a failed POST stays an error");
}

#[test]
fn github_held_line_comments_keep_main_tape_and_return_none() {
    let _serial = crate::test_support::serial();
    let item = github_item(GH_ID);
    let files = github_files();
    let file = &files[0];
    let line = added(&files, 12);
    let body = "Held on GitHub.";
    let (got, tape) = with_cli(
        vec![
            ("reviews(states: PENDING", ok(json!({"data":{"node":{"reviews":{"nodes":[]}}}}).to_string())),
            ("addPullRequestReview", ok(json!({"data":{"addPullRequestReview":{"clientMutationId":null}}}).to_string())),
        ],
        || item.kind().draft_on_line(&item, file, &line, None, &refs(), body, Some(&me())),
    );
    assert_eq!(got, Ok(None), "GitHub's held answer is left as main");
    assert_eq!(tape.len(), 2, "{tape:#?}");
    assert!(tape[0].contains("reviews(states: PENDING"), "{tape:#?}");
    assert!(tape[1].contains("addPullRequestReview(input:"), "{tape:#?}");
    assert!(tape[1].contains("body=Held on GitHub."), "{tape:#?}");
    assert!(tape[1].contains("path=src/export/job.rs") && tape[1].contains("line=12") && tape[1].contains("side=RIGHT"), "{tape:#?}");
    assert!(tape[1].contains(&format!("pull={GH_ID}")) && tape[1].contains(&format!("commit={SHA}")), "{tape:#?}");
}

fn store_for(item: MergeRequest, files: Vec<FileDiff>, threads: Vec<Discussion>) -> Store {
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let mut store = Store::default();
    let account = Account { me: Some(me()), open: vec![item.clone()], ..Account::default() };
    store.accounts.insert(item.forge, account);
    store.forge = item.forge;
    store.selected_id = Some(item.id.clone());
    store.offline = true;
    store.diffs.insert(item.id.clone(), Loadable::Loaded(Rc::new(files)));
    store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(threads)));
    store.diff_refs.insert(item.id.clone(), refs());
    store
}

fn pump(store: &mut Store, done: impl Fn(&Store) -> bool) {
    for _ in 0..2000 {
        store.poll(0.0);
        if done(store) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!(
        "timed out: busy={:?} finished={:?} toast={:?} discussions={:?}",
        store.busy,
        store.finished,
        store.toast,
        store.discussions.iter().map(|(k, v)| (k.clone(), v.value().map(|t| t.iter().map(|t| t.id.clone()).collect::<Vec<_>>()))).collect::<Vec<_>>()
    );
}

fn threads_of(store: &Store, id: &str) -> Vec<Discussion> {
    store.discussions.get(id).and_then(Loadable::value).map(|t| t.as_ref().clone()).unwrap_or_default()
}

fn has_thread(store: &Store, id: &str, tid: &str) -> bool {
    threads_of(store, id).iter().any(|t| t.id == tid)
}

fn count_thread(store: &Store, id: &str, tid: &str) -> usize {
    threads_of(store, id).iter().filter(|t| t.id == tid).count()
}

fn parse_gl_list(item: &MergeRequest, threads: &str, drafts: Result<&str, &str>) -> Result<(Vec<Discussion>, bool), String> {
    let drafts = drafts.map(str::to_owned).map_err(str::to_owned);
    let (got, _) = with_cli(
        vec![
            ("draft_notes", drafts),
            (" user", Ok(json!({"username": "robin", "name": "Robin Okafor"}).to_string())),
            ("merge_requests/7/discussions", Ok(threads.to_string())),
        ],
        || item.kind().discussions(item),
    );
    got
}

fn parse_gh_list(item: &MergeRequest, comments: &str, resolved: Option<&str>) -> Result<(Vec<Discussion>, bool), String> {
    let empty = r#"{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}}"#;
    let (got, _) = with_cli(
        vec![
            ("issues/7/comments?", Ok("[]".into())),
            ("pulls/7/comments?", Ok(comments.to_string())),
            ("pulls/7/reviews?", Ok("[]".into())),
            ("reviewThreads", Ok(resolved.unwrap_or(empty).to_string())),
        ],
        || item.kind().discussions(item),
    );
    got
}

fn empty_list(item: &MergeRequest) -> (Vec<Discussion>, bool) {
    if item.kind() == Forge::Gitlab { parse_gl_list(item, "[]", Ok("[]")).unwrap() } else { parse_gh_list(item, "[]", None).unwrap() }
}

fn set_replies(list: Vec<(&'static str, Result<String, String>)>) {
    *REPLIES.lock().unwrap() = list;
    *TAPE.lock().unwrap() = Some(Vec::new());
}

fn post_answer(item: &MergeRequest, files: &[FileDiff], line: &DiffLine, body: &str) -> (String, String) {
    if item.kind() == Forge::Gitlab {
        let pos = gl_position(&files[0], line, None, &refs());
        let id = "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1";
        (gl_answer(id, 9_001, body, pos), id.into())
    } else {
        let sent = github::review_comment(&files[0], line, None, &refs(), body).unwrap();
        let id = 123_456_789;
        (gh_answer(&sent, id, body).to_string(), format!("rc-{id}"))
    }
}

fn action_started(store: &mut Store, item: &MergeRequest, files: &[FileDiff], line: &DiffLine, answer: &str, body: &str) -> u64 {
    set_replies(vec![("-X POST", ok(answer))]);
    store.offline = false;
    store.comment_on_line(item, &files[0], line, None, Some(refs()), body.into())
}

#[test]
fn a_list_without_the_new_comment_removes_it_and_leaves_no_wrong_state() {
    let _serial = crate::test_support::serial();
    let item = gitlab_item();
    let files = gitlab_files();
    let line = added(&files, 12);
    let body = "Posted from the answer.";
    let (answer, target) = post_answer(&item, &files, &line, body);
    let mut app = crate::app::App::default();
    app.store = store_for(item.clone(), files.clone(), vec![]);
    let ticket = action_started(&mut app.store, &item, &files, &line, &answer, body);
    pump(&mut app.store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &item.id, &target));
    for _ in 0..20 {
        app.store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(has_thread(&app.store, &item.id, &target));

    let thread = target.clone();
    let note = 9_001;
    let reply_key = crate::app::DraftKey::Reply(item.id.clone(), thread.clone());
    app.replying.insert(format!("{}|{thread}", item.id));
    app.draft_mut(&reply_key).text = "Typed reply".into();
    app.edit_posted(&item.id, &thread, note);
    let edit_key = crate::app::DraftKey::Revise(item.id.clone(), thread.clone(), note);
    app.draft_mut(&edit_key).text = "Edited words".into();
    app.confirm_delete = Some((item.id.clone(), thread.clone(), note));

    let current = app.store.request_of("threads", &item.id);
    let list = parse_gl_list(&item, "[]", Ok("[]")).unwrap();
    app.store.bg.send(Msg::Threads { id: item.id.clone(), request: current, result: Ok(list) });
    app.store.poll(0.0);
    assert!(!has_thread(&app.store, &item.id, &target), "the reloaded list wins");
    assert_eq!(app.store.pending_count(&item), 0);
    assert!(threads_of(&app.store, &item.id).is_empty());
    assert!(app.replying.contains(&format!("{}|{thread}", item.id)));
    assert_eq!(app.draft_text(&reply_key), "Typed reply");
    assert_eq!(app.editing.as_ref(), Some(&edit_key));
    assert_eq!(app.draft_text(&edit_key), "Edited words");
    assert_eq!(app.confirm_delete.as_ref(), Some(&(item.id.clone(), thread.clone(), note)));

    app.store.bg.settle();
    set_replies(vec![]);
    app.post(reply_key.clone());
    assert!(app.store.busy.is_none());
    assert_eq!(app.draft_text(&reply_key), "Typed reply");
    app.post(edit_key.clone());
    assert!(app.store.busy.is_none());
    assert_eq!(app.draft_text(&edit_key), "Edited words");
    app.delete_posted(&item.id, &thread, note);
    assert!(app.store.busy.is_none());
    assert!(calls().is_empty(), "nothing is sent for a vanished thread");
}

#[test]
fn gitlab_draft_notes_failure_after_a_held_comment_leaves_no_held_thread() {
    let _serial = crate::test_support::serial();
    let item = gitlab_item();
    let files = gitlab_files();
    let file = &files[0];
    let line = added(&files, 12);
    let body = "Held from the answer.";
    let pos = gl_position(file, &line, None, &refs());
    let answer = gl_draft(777, body, pos);
    let mut store = store_for(item.clone(), files.clone(), vec![]);
    store.offline = false;
    set_replies(vec![("-X POST", ok(answer))]);
    let ticket = store.hold_on_line(&item, file, &line, None, Some(refs()), body.into());
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &item.id, "draft-777"));
    for _ in 0..20 {
        store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(store.pending_count(&item), 1);
    let partial = parse_gl_list(&item, "[]", Err("glab: HTTP 500")).unwrap();
    let current = store.request_of("threads", &item.id);
    store.bg.send(Msg::Threads { id: item.id.clone(), request: current, result: Ok(partial) });
    store.poll(0.0);
    assert!(!has_thread(&store, &item.id, "draft-777"), "a partial list still wins");
    assert_eq!(store.pending_count(&item), 0);
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path = std::env::temp_dir().join(format!("mrow-line-comments-{}-{name}", std::process::id()));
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
fn disk_saves_only_the_forge_list_even_when_diffs_land_between_answer_and_list() {
    let _serial = crate::test_support::serial();
    let dir = Dir::new("disk-list");
    let item = gitlab_item();
    let files = gitlab_files();
    let file = files[0].clone();
    let line = added(&files, 12);
    let r = refs();
    let initial_thread = {
        let pos = gl_position(&file, &line, None, &r);
        gitlab::discussions_from_json(format!("[{}]", gl_answer("1111111111111111111111111111111111111111", 100, "Initial", pos)).as_bytes()).unwrap().remove(0)
    };
    let mut store = Store::default();
    store.bg.inert = true;
    store.restore(dir.disk());
    store.accounts.insert(Forge::Gitlab, Account { me: Some(me()), open: vec![item.clone()], ..Account::default() });
    store.forge = Forge::Gitlab;
    store.selected_id = Some(item.id.clone());
    store.offline = false;
    store.land_diffs(&item.id, Ok((files.clone(), Some(r.clone()))));
    store.poll(0.0);
    store.load_details_if_needed(&item);
    let req = store.request_of("threads", &item.id);
    store.bg.send(Msg::Threads { id: item.id.clone(), request: req, result: Ok((vec![initial_thread.clone()], false)) });
    store.poll(0.0);
    let at = item.updated_at;
    let saved = dir.disk().read_detail(&item.id, at).expect("initial detail");
    assert_eq!(saved.threads, vec![initial_thread.clone()]);
    assert_eq!(saved.files, files);

    store.bg.inert = false;
    let body = "Posted from the answer.";
    let pos = gl_position(&file, &line, None, &r);
    let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, pos.clone());
    let ticket = action_started(&mut store, &item, &files, &line, &answer, body);
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &item.id, "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1"));
    for _ in 0..20 {
        store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    let raw = json!([{
        "old_path": "src/export/job.rs", "new_path": "src/export/job.rs",
        "diff": "@@ -10,3 +10,6 @@ fn next() {\n let a = 1;\n-let b = 2;\n+let b = 3;\n+let c = 4;\n+let e = 6;\n let d = 5;\n",
        "new_file": false, "renamed_file": false, "deleted_file": false
    }]);
    let newer_files = gitlab::file_diffs_from_json(&serde_json::to_vec(&raw).unwrap()).unwrap();
    store.land_diffs(&item.id, Ok((newer_files.clone(), Some(r.clone()))));
    store.poll(0.0);
    let still = dir.disk().read_detail(&item.id, at).expect("detail still there");
    assert_eq!(still.files, files, "diffs landed but the answer thread is unconfirmed, so nothing is saved");
    assert_eq!(still.threads, vec![initial_thread.clone()]);

    let sentinel_json = gl_answer("2222222222222222222222222222222222222222", 200, "List only", pos);
    let list = parse_gl_list(&item, &format!("[{sentinel_json}]"), Ok("[]")).unwrap();
    let current = store.request_of("threads", &item.id);
    store.bg.send(Msg::Threads { id: item.id.clone(), request: current, result: Ok(list) });
    store.poll(0.0);
    let now = dir.disk().read_detail(&item.id, at).expect("detail after list");
    assert_eq!(now.files, newer_files, "files and list threads are saved together");
    assert_eq!(now.threads.len(), 1);
    assert_eq!(now.threads[0].id, "2222222222222222222222222222222222222222");
}

#[test]
fn an_old_list_landing_during_the_post_queued_after_done_or_after_reload_keeps_the_answer() {
    let _serial = crate::test_support::serial();
    for forge in [Forge::Gitlab, Forge::Github] {
        let item = if forge == Forge::Gitlab { gitlab_item() } else { github_item(GH_ID) };
        let files = if forge == Forge::Gitlab { gitlab_files() } else { github_files() };
        let line = added(&files, 12);
        let body = "Old list race.";
        let (answer, target) = post_answer(&item, &files, &line, body);
        let old_list = empty_list(&item);

        for scenario in 0..3 {
            let mut store = store_for(item.clone(), files.clone(), vec![]);
            store.discussions.insert(item.id.clone(), Loadable::Failed("old".into()));
            store.bg.inert = true;
            store.reload_details(&item);
            let old_req = store.request_of("threads", &item.id);
            store.bg.inert = false;
            store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(vec![])));
            store.offline = false;
            if scenario == 0 {
                *TAPE.lock().unwrap() = Some(Vec::new());
                let mut guard = REPLIES.lock().unwrap();
                *guard = vec![("-X POST", Ok(answer.clone()))];
                let ticket = store.comment_on_line(&item, &files[0], &line, None, Some(refs()), body.into());
                store.bg.send(Msg::Threads { id: item.id.clone(), request: old_req, result: Ok(old_list.clone()) });
                drop(guard);
                pump(&mut store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &item.id, &target));
            } else if scenario == 1 {
                set_replies(vec![("-X POST", Ok(answer.clone()))]);
                let ticket = store.comment_on_line(&item, &files[0], &line, None, Some(refs()), body.into());
                let until = std::time::Instant::now() + Duration::from_secs(10);
                while !store.finished.contains_key(&ticket) && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(1));
                    // Behind Done in the queue, in the poll that handles Done.
                    store.bg.send(Msg::Threads { id: item.id.clone(), request: old_req, result: Ok(old_list.clone()) });
                    store.poll(0.0);
                }
                assert_eq!(store.finished.get(&ticket), Some(&true));
                assert!(has_thread(&store, &item.id, &target), "{forge:?} scenario {scenario}: the comment stays when the old list is queued right after Done");
            } else {
                set_replies(vec![("-X POST", Ok(answer.clone()))]);
                let ticket = store.comment_on_line(&item, &files[0], &line, None, Some(refs()), body.into());
                pump(&mut store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &item.id, &target));
                assert!(store.request_of("threads", &item.id) > old_req);
                store.bg.send(Msg::Threads { id: item.id.clone(), request: old_req, result: Ok(old_list.clone()) });
                store.poll(0.0);
            }
            for _ in 0..20 {
                store.poll(0.0);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(has_thread(&store, &item.id, &target), "{forge:?} scenario {scenario}: the comment is still there");
            assert_eq!(count_thread(&store, &item.id, &target), 1);
        }
    }
}

#[test]
fn same_field_rules_for_github_missing_side_and_gitlab_removed_lines() {
    let _serial = crate::test_support::serial();
    let gh = github_item(GH_ID);
    let gh_files = github_files();
    for (line, sent_side) in [(added(&gh_files, 12), "RIGHT"), (gh_files[0].lines.iter().find(|l| l.kind == LineKind::Removed).unwrap().clone(), "LEFT")] {
        let sent = github::review_comment(&gh_files[0], &line, None, &refs(), "Side check").unwrap();
        assert_eq!(sent["side"], sent_side);
        let answer = gh_answer(&sent, 123_456_789, "Side check");
        for kind in ["missing", "null"] {
            let mut a = answer.clone();
            if kind == "missing" {
                a.as_object_mut().unwrap().remove("side");
            } else {
                a["side"] = Value::Null;
            }
            let (got, _) =
                with_cli(vec![("/pulls/7/comments", ok(a.to_string()))], || gh.kind().comment_on_line(&gh, &gh_files[0], &line, None, &refs(), "Side check"));
            assert_eq!(got, Ok(None), "GitHub {sent_side} answer with {kind} side is not placeable");
        }
        let mut extra_start = answer;
        extra_start["start_line"] = json!(10);
        extra_start["start_side"] = json!("RIGHT");
        let (got, _) = with_cli(vec![("/pulls/7/comments", ok(extra_start.to_string()))], || {
            gh.kind().comment_on_line(&gh, &gh_files[0], &line, None, &refs(), "Side check")
        });
        assert_eq!(got, Ok(None), "an unsent start_line is not placeable");
    }

    let gl = gitlab_item();
    let gl_files = gitlab_files();
    let removed = gl_files[0].lines.iter().find(|l| l.kind == LineKind::Removed).unwrap().clone();
    let pos = gl_position(&gl_files[0], &removed, None, &refs());
    let body = "On the old side.";
    for held in [false, true] {
        let answer_for = |p: Value| if held { gl_draft(777, body, p) } else { gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, p) };
        for p in [pos.clone(), pos.clone()] {
            let mut p = p;
            if p.get("new_line").is_none() {
                // missing is already the sent shape; also try explicit null below
            } else {
                p.as_object_mut().unwrap().remove("new_line");
            }
            let answer = answer_for(p);
            let (got, _) = with_cli(vec![("-X POST", ok(answer))], || {
                if held {
                    gl.kind().draft_on_line(&gl, &gl_files[0], &removed, None, &refs(), body, Some(&me()))
                } else {
                    gl.kind().comment_on_line(&gl, &gl_files[0], &removed, None, &refs(), body)
                }
            });
            let thread = got.expect("POST succeeds").expect("missing new_line matches null");
            assert_eq!(thread.notes[0].position.as_ref().unwrap().old_line, Some(11));
            assert_eq!(thread.notes[0].position.as_ref().unwrap().new_line, None);
        }
        let mut null_new = pos.clone();
        null_new["new_line"] = Value::Null;
        let (got, _) = with_cli(vec![("-X POST", ok(answer_for(null_new)))], || {
            if held {
                gl.kind().draft_on_line(&gl, &gl_files[0], &removed, None, &refs(), body, Some(&me()))
            } else {
                gl.kind().comment_on_line(&gl, &gl_files[0], &removed, None, &refs(), body)
            }
        });
        assert!(matches!(got, Ok(Some(_))), "null new_line matches absent");
        for kind in ["missing", "null"] {
            let mut p = pos.clone();
            if kind == "missing" {
                p.as_object_mut().unwrap().remove("old_line");
            } else {
                p["old_line"] = Value::Null;
            }
            let (got, _) = with_cli(vec![("-X POST", ok(answer_for(p)))], || {
                if held {
                    gl.kind().draft_on_line(&gl, &gl_files[0], &removed, None, &refs(), body, Some(&me()))
                } else {
                    gl.kind().comment_on_line(&gl, &gl_files[0], &removed, None, &refs(), body)
                }
            });
            assert_eq!(got, Ok(None), "removed line answer with {kind} old_line is not placeable");
        }
    }
}

fn drain_store(store: &mut Store) {
    store.poll(0.0);
    store.bg.settle();
    store.poll(0.0);
}

fn calls_named() -> Vec<(&'static str, String)> {
    REPLIES.lock().unwrap().clear();
    TAPE.lock().unwrap().take().unwrap_or_default()
}

fn wait_app(app: &mut crate::app::App) {
    for _ in 0..400 {
        app.store.poll(0.0);
        app.settle_posts();
        if app.store.busy.is_none() && app.posting.is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("app action timed out");
}

fn show_answer_in_app(app: &mut crate::app::App, item: &MergeRequest, files: &[FileDiff], line: &DiffLine, answer: &str, body: &str, target: &str) {
    let ticket = action_started(&mut app.store, item, files, line, answer, body);
    pump(&mut app.store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &item.id, target));
    for _ in 0..20 {
        app.store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    app.store.finished.clear();
}

#[test]
fn two_quick_comments_are_both_shown_once_with_lists_in_both_orders() {
    let _serial = crate::test_support::serial();
    let item = gitlab_item();
    let files = gitlab_files();
    let file = &files[0];
    let line = added(&files, 12);
    let r = refs();
    let pos = gl_position(file, &line, None, &r);
    let (b1, b2) = ("First quick.", "Second quick.");
    let (a1, t1) = (gl_answer("1111111111111111111111111111111111111111", 9_001, b1, pos.clone()), "1111111111111111111111111111111111111111");
    let (a2, t2) = (gl_answer("2222222222222222222222222222222222222222", 9_002, b2, pos.clone()), "2222222222222222222222222222222222222222");
    let list1 = parse_gl_list(&item, &format!("[{a1}]"), Ok("[]")).unwrap();
    let list_both = parse_gl_list(&item, &format!("[{a1},{a2}]"), Ok("[]")).unwrap();

    let mut store = store_for(item.clone(), files.clone(), vec![]);
    set_replies(vec![("-X POST", ok(a1.clone())), ("-X POST", ok(a2.clone()))]);
    store.offline = false;
    let ticket1 = store.comment_on_line(&item, file, &line, None, Some(r.clone()), b1.into());
    pump(&mut store, |s| s.finished.get(&ticket1) == Some(&true) && has_thread(s, &item.id, t1));
    let r1 = store.request_of("threads", &item.id);
    assert!(r1 >= 1);
    for _ in 0..20 {
        store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }

    // First reload lands during the second POST.
    *TAPE.lock().unwrap() = Some(Vec::new());
    let guard = REPLIES.lock().unwrap();
    let ticket2 = store.comment_on_line(&item, file, &line, None, Some(r.clone()), b2.into());
    store.bg.send(Msg::Threads { id: item.id.clone(), request: r1, result: Ok(list1.clone()) });
    drop(guard);
    pump(&mut store, |s| s.finished.get(&ticket2) == Some(&true) && has_thread(s, &item.id, t2));
    let r2 = store.request_of("threads", &item.id);
    assert!(r2 > r1);
    store.bg.send(Msg::Threads { id: item.id.clone(), request: r2, result: Ok(list_both.clone()) });
    store.poll(0.0);
    assert_eq!((count_thread(&store, &item.id, t1), count_thread(&store, &item.id, t2)), (1, 1));
    drain_store(&mut store);

    for r1_first in [true, false] {
        let mut store = store_for(item.clone(), files.clone(), vec![]);
        set_replies(vec![("-X POST", ok(a1.clone())), ("-X POST", ok(a2.clone()))]);
        store.offline = false;
        let ticket1 = store.comment_on_line(&item, file, &line, None, Some(r.clone()), b1.into());
        pump(&mut store, |s| s.finished.get(&ticket1) == Some(&true) && has_thread(s, &item.id, t1));
        let r1 = store.request_of("threads", &item.id);
        let ticket2 = store.comment_on_line(&item, file, &line, None, Some(r.clone()), b2.into());
        pump(&mut store, |s| s.finished.get(&ticket2) == Some(&true) && has_thread(s, &item.id, t2));
        let r2 = store.request_of("threads", &item.id);
        assert!(r2 > r1);
        if r1_first {
            store.bg.send(Msg::Threads { id: item.id.clone(), request: r1, result: Ok(list1.clone()) });
            store.poll(0.0);
            store.bg.send(Msg::Threads { id: item.id.clone(), request: r2, result: Ok(list_both.clone()) });
            store.poll(0.0);
        } else {
            store.bg.send(Msg::Threads { id: item.id.clone(), request: r2, result: Ok(list_both.clone()) });
            store.poll(0.0);
            store.bg.send(Msg::Threads { id: item.id.clone(), request: r1, result: Ok(list1.clone()) });
            store.poll(0.0);
        }
        assert_eq!((count_thread(&store, &item.id, t1), count_thread(&store, &item.id, t2)), (1, 1), "r1_first={r1_first}");
        drain_store(&mut store);
    }
}

#[test]
fn head_moved_between_box_and_answer_and_between_answer_and_list_both_forges() {
    let _serial = crate::test_support::serial();
    let refs_b = DiffRefs { base_sha: refs().base_sha, start_sha: refs().start_sha, head_sha: "b".repeat(40) };

    let gl = gitlab_item();
    let gl_files = gitlab_files();
    let gl_line = added(&gl_files, 12);
    let body = "Head moved.";
    let pos_b = gl_position(&gl_files[0], &gl_line, None, &refs_b);
    let gl_answer_b = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, pos_b.clone());
    let (got, _) = with_cli(vec![("-X POST", ok(gl_answer_b.clone()))], || gl.kind().comment_on_line(&gl, &gl_files[0], &gl_line, None, &refs(), body));
    assert_eq!(got, Ok(None), "GitLab answer on another head is not placed");
    let mut store = store_for(gl.clone(), gl_files.clone(), vec![]);
    store.offline = false;
    let ticket = action_started(&mut store, &gl, &gl_files, &gl_line, &gl_answer_b, body);
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true));
    for _ in 0..20 {
        store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(threads_of(&store, &gl.id).is_empty(), "GitLab moved head answer is not shown");

    let pos_a = gl_position(&gl_files[0], &gl_line, None, &refs());
    let gl_answer_a = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, pos_a);
    let mut store = store_for(gl.clone(), gl_files.clone(), vec![]);
    let ticket = action_started(&mut store, &gl, &gl_files, &gl_line, &gl_answer_a, body);
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &gl.id, "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1"));
    for _ in 0..20 {
        store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    store.diff_refs.insert(gl.id.clone(), refs_b.clone());
    let list_b = parse_gl_list(&gl, &format!("[{gl_answer_b}]"), Ok("[]")).unwrap();
    let current = store.request_of("threads", &gl.id);
    store.bg.send(Msg::Threads { id: gl.id.clone(), request: current, result: Ok(list_b) });
    store.poll(0.0);
    let gl_thread = threads_of(&store, &gl.id).into_iter().find(|t| t.id == "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1").unwrap();
    assert_eq!(gl_thread.notes[0].position.as_ref().unwrap().head_sha.as_deref(), Some(refs_b.head_sha.as_str()));
    assert_eq!(count_thread(&store, &gl.id, &gl_thread.id), 1);

    let gh = github_item(GH_ID);
    let gh_files = github_files();
    let gh_line = added(&gh_files, 12);
    let sent = github::review_comment(&gh_files[0], &gh_line, None, &refs(), body).unwrap();
    let mut moved_answer = gh_answer(&sent, 123_456_789, body);
    moved_answer.as_object_mut().unwrap().remove("line");
    moved_answer["original_line"] = json!(12);
    moved_answer["original_commit_id"] = json!(refs_b.head_sha);
    let (got, _) =
        with_cli(vec![("/pulls/7/comments", ok(moved_answer.to_string()))], || gh.kind().comment_on_line(&gh, &gh_files[0], &gh_line, None, &refs(), body));
    assert_eq!(got, Ok(None), "GitHub answer without line is not placed");
    let mut store = store_for(gh.clone(), gh_files.clone(), vec![]);
    store.offline = false;
    let ticket = action_started(&mut store, &gh, &gh_files, &gh_line, &moved_answer.to_string(), body);
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true));
    for _ in 0..20 {
        store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(threads_of(&store, &gh.id).is_empty(), "GitHub moved head answer is not shown");

    let gh_answer_a = gh_answer(&sent, 123_456_789, body);
    let mut store = store_for(gh.clone(), gh_files.clone(), vec![]);
    let ticket = action_started(&mut store, &gh, &gh_files, &gh_line, &gh_answer_a.to_string(), body);
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &gh.id, "rc-123456789"));
    for _ in 0..20 {
        store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    store.diff_refs.insert(gh.id.clone(), refs_b.clone());
    let mut list_comment = gh_answer_a.clone();
    list_comment.as_object_mut().unwrap().remove("line");
    list_comment["original_line"] = json!(12);
    list_comment["original_commit_id"] = json!(refs_b.head_sha);
    let list = parse_gh_list(&gh, &format!("[{list_comment}]"), None).unwrap();
    let current = store.request_of("threads", &gh.id);
    store.bg.send(Msg::Threads { id: gh.id.clone(), request: current, result: Ok(list) });
    store.poll(0.0);
    let gh_thread = threads_of(&store, &gh.id).into_iter().find(|t| t.id == "rc-123456789").unwrap();
    assert_eq!(gh_thread.notes[0].position.as_ref().unwrap().head_sha.as_deref(), Some(refs_b.head_sha.as_str()));
    assert_eq!(count_thread(&store, &gh.id, &gh_thread.id), 1);
}

#[test]
fn several_line_comments_old_new_and_mixed_are_placeable_for_both_forges() {
    let _serial = crate::test_support::serial();
    let patch = "@@ -10,4 +10,5 @@ fn next() {\n let a = 1;\n-let b = 2;\n-let b2 = 2;\n+let b = 3;\n+let c = 4;\n let d = 5;\n";
    for (item, files, is_gl) in [(gitlab_item(), gitlab_files_for(patch), true), (github_item(GH_ID), github_files_for(patch), false)] {
        let file = &files[0];
        let old11 = file.lines.iter().find(|l| l.kind == LineKind::Removed && l.old_number == Some(11)).unwrap().clone();
        let old12 = file.lines.iter().find(|l| l.kind == LineKind::Removed && l.old_number == Some(12)).unwrap().clone();
        let new11 = file.lines.iter().find(|l| l.kind == LineKind::Added && l.new_number == Some(11)).unwrap().clone();
        let new12 = file.lines.iter().find(|l| l.kind == LineKind::Added && l.new_number == Some(12)).unwrap().clone();
        let cases = [
            ("old", old12.clone(), CommentRange { first: old11.clone(), old_side: true }),
            ("new", new12.clone(), CommentRange { first: new11.clone(), old_side: false }),
            ("mixed", new12.clone(), CommentRange { first: old11.clone(), old_side: true }),
        ];
        for (name, line, range) in cases {
            let body = format!("Range {name}");
            let answer = if is_gl {
                gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, &body, gl_position(file, &line, Some(&range), &refs()))
            } else {
                let sent = github::review_comment(file, &line, Some(&range), &refs(), &body).unwrap();
                gh_answer(&sent, 123_456_789, &body).to_string()
            };
            let (got, _) = with_cli(vec![("-X POST", ok(answer))], || item.kind().comment_on_line(&item, file, &line, Some(&range), &refs(), &body));
            let thread = got.expect("POST succeeds").expect("several-line answer is placeable");
            let pos = thread.notes[0].position.as_ref().expect("position");
            let lr = pos.line_range.as_ref().expect("line_range");
            match name {
                "old" => {
                    assert_eq!((pos.old_line, pos.new_line), (Some(12), None), "{name} line");
                    assert_eq!((lr.start.old_line, lr.start.new_line, lr.end.old_line, lr.end.new_line), (Some(11), None, Some(12), None), "{name} range");
                    assert_eq!((lr.start.kind.as_deref(), lr.end.kind.as_deref()), (Some("old"), Some("old")), "{name} types");
                }
                "new" => {
                    assert_eq!((pos.old_line, pos.new_line), (None, Some(12)), "{name} line");
                    assert_eq!((lr.start.old_line, lr.start.new_line, lr.end.old_line, lr.end.new_line), (None, Some(11), None, Some(12)), "{name} range");
                    assert_eq!((lr.start.kind.as_deref(), lr.end.kind.as_deref()), (Some("new"), Some("new")), "{name} types");
                }
                _ => {
                    assert_eq!((pos.old_line, pos.new_line), (None, Some(12)), "{name} line");
                    assert_eq!((lr.start.old_line, lr.start.new_line, lr.end.old_line, lr.end.new_line), (Some(11), None, None, Some(12)), "{name} range");
                    assert_eq!((lr.start.kind.as_deref(), lr.end.kind.as_deref()), (Some("old"), Some("new")), "{name} types");
                }
            }
        }
    }
}

fn gitlab_files_for(patch: &str) -> Vec<FileDiff> {
    let raw = json!([{
        "old_path": "src/export/job.rs", "new_path": "src/export/job.rs",
        "diff": patch, "new_file": false, "renamed_file": false, "deleted_file": false
    }]);
    gitlab::file_diffs_from_json(&serde_json::to_vec(&raw).unwrap()).unwrap()
}

fn github_files_for(patch: &str) -> Vec<FileDiff> {
    let raw = json!({"files": [{
        "filename": "src/export/job.rs", "status": "modified", "changes": 4, "patch": patch
    }]});
    github::commit_files(&serde_json::to_vec(&raw).unwrap()).unwrap()
}

#[test]
fn notifications_ignore_my_comments_and_report_another_persons_mention() {
    let _serial = crate::test_support::serial();
    let item = gitlab_item();
    let files = gitlab_files();
    let file = &files[0];
    let line = added(&files, 12);
    let body = "Mine from the answer @robin";
    let (answer, target) = post_answer(&item, &files, &line, body);
    let mut answer_value: Value = serde_json::from_str(&answer).unwrap();
    answer_value["notes"][0]["created_at"] = json!(Utc::now().to_rfc3339());
    let answer = answer_value.to_string();
    let pos = gl_position(file, &line, None, &refs());
    let other = json!({
        "id": "7b8c9d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c", "individual_note": false,
        "notes": [{
            "id": 9_500, "body": "@robin can you check this?",
            "author": {"username": "maya.lind", "name": "Maya Lindqvist"},
            "created_at": Utc::now().to_rfc3339(), "system": false,
            "resolvable": true, "resolved": false, "position": pos
        }]
    });
    let mine_list = parse_gl_list(&item, &format!("[{answer}]"), Ok("[]")).unwrap();
    let both_list = parse_gl_list(&item, &format!("[{answer},{other}]"), Ok("[]")).unwrap();
    let mut store = store_for(item.clone(), files.clone(), vec![]);
    store.hold_refreshes();
    store.seen_before.insert(item.id.clone(), 0.0);
    let ticket = action_started(&mut store, &item, &files, &line, &answer, body);
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &item.id, &target));
    for _ in 0..20 {
        store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(store.new_events().count(), 0, "my answer is not news");
    let current = store.request_of("threads", &item.id);
    store.bg.send(Msg::Threads { id: item.id.clone(), request: current, result: Ok(mine_list) });
    store.poll(0.0);
    assert_eq!(store.new_events().count(), 0, "my comment from the list is not news");
    store.bg.send(Msg::Threads { id: item.id.clone(), request: current, result: Ok(both_list) });
    store.poll(0.0);
    let events: Vec<_> = store.new_events().cloned().collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].request, item.id);
    assert_eq!(events[0].kind, crate::data::inbox::Kind::Mention);
    assert!(events[0].title.contains("Maya Lindqvist"), "{}", events[0].title);
    assert!(!events[0].id.contains("9001"), "my note did not notify: {:?}", events[0].id);
}

#[test]
fn all_accounts_posts_one_comment_on_each_forge_in_the_same_run() {
    let _serial = crate::test_support::serial();
    let gl = gitlab_item();
    let gl_files = gitlab_files();
    let gh = github_item(GH_ID);
    let gh_files = github_files();
    let gl_line = added(&gl_files, 12);
    let gh_line = added(&gh_files, 12);
    let gl_body = "GitLab quick.";
    let gh_body = "GitHub quick.";
    let gl_pos = gl_position(&gl_files[0], &gl_line, None, &refs());
    let gl_answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, gl_body, gl_pos);
    let gh_sent = github::review_comment(&gh_files[0], &gh_line, None, &refs(), gh_body).unwrap();
    let gh_answer = gh_answer(&gh_sent, 123_456_789, gh_body).to_string();
    let mut store = store_for(gl.clone(), gl_files.clone(), vec![]);
    store.accounts.insert(Forge::Github, Account { me: Some(me()), open: vec![gh.clone()], ..Account::default() });
    store.all_accounts = true;
    store.forge = Forge::Gitlab;
    store.selected_id = Some(gl.id.clone());
    store.offline = false;
    store.diffs.insert(gh.id.clone(), Loadable::Loaded(Rc::new(gh_files.clone())));
    store.discussions.insert(gh.id.clone(), Loadable::Loaded(Rc::new(vec![])));
    store.diff_refs.insert(gh.id.clone(), refs());
    let mut app = crate::app::App::default();
    app.store = store;
    let gl_idx = gl_files[0].lines.iter().position(|l| l.kind == LineKind::Added && l.new_number == Some(12)).unwrap();
    let gh_idx = gh_files[0].lines.iter().position(|l| l.kind == LineKind::Added && l.new_number == Some(12)).unwrap();
    let gl_key = crate::app::DraftKey::Line(gl.id.clone(), gl_files[0].id(), gl_idx);
    let gh_key = crate::app::DraftKey::Line(gh.id.clone(), gh_files[0].id(), gh_idx);
    app.draft_mut(&gl_key).text = gl_body.into();
    app.draft_mut(&gh_key).text = gh_body.into();
    set_replies(vec![("-X POST", ok(gl_answer)), ("-X POST", ok(gh_answer))]);
    app.post(gl_key.clone());
    assert!(app.store.busy.is_some());
    app.post(gh_key.clone());
    assert_eq!(app.posting.len(), 1, "the second comment waits for busy");
    assert_eq!(app.draft_text(&gh_key), gh_body);
    pump(&mut app.store, |s| s.busy.is_none() && has_thread(s, &gl.id, "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1"));
    app.settle_posts();
    assert!(app.store.request_of("threads", &gl.id) >= 1, "the first reload has started");
    assert!(!has_thread(&app.store, &gh.id, "rc-123456789"), "the second comment is not posted yet");
    app.post(gh_key.clone());
    assert!(app.store.busy.is_some(), "the second comment posts right after the first");
    pump(&mut app.store, |s| s.busy.is_none() && has_thread(s, &gh.id, "rc-123456789"));
    app.settle_posts();
    assert!(has_thread(&app.store, &gl.id, "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1"));
    drain_store(&mut app.store);
    let tape = calls_named();
    assert!(
        tape.iter().any(|(cli, said)| *cli == "glab" && said.contains("-X POST") && said.contains(gl_body) && said.contains("merge_requests/7/discussions")),
        "{tape:#?}"
    );
    assert!(
        tape.iter().any(|(cli, said)| *cli == "gh" && said.contains("-X POST") && said.contains(gh_body) && said.contains("pulls/7/comments")),
        "{tape:#?}"
    );
}

#[test]
fn edit_delete_and_reply_use_the_real_id_when_the_list_lands_before_pressing() {
    let _serial = crate::test_support::serial();
    for forge in [Forge::Gitlab, Forge::Github] {
        let item = if forge == Forge::Gitlab { gitlab_item() } else { github_item(GH_ID) };
        let files = if forge == Forge::Gitlab { gitlab_files() } else { github_files() };
        let line = added(&files, 12);
        let body = "Posted for actions.";
        let (answer, target) = post_answer(&item, &files, &line, body);
        let note_id = if forge == Forge::Gitlab { 9_001 } else { 123_456_789 };
        let list = if forge == Forge::Gitlab {
            parse_gl_list(&item, &format!("[{answer}]"), Ok("[]")).unwrap()
        } else {
            parse_gh_list(&item, &format!("[{answer}]"), None).unwrap()
        };
        for action in ["edit", "delete", "reply"] {
            let mut app = crate::app::App::default();
            app.store = store_for(item.clone(), files.clone(), vec![]);
            show_answer_in_app(&mut app, &item, &files, &line, &answer, body, &target);
            let mut draft_key = None;
            match action {
                "edit" => {
                    app.edit_posted(&item.id, &target, note_id);
                    let key = crate::app::DraftKey::Revise(item.id.clone(), target.clone(), note_id);
                    app.draft_mut(&key).text = "Edited after list".into();
                    draft_key = Some(key);
                }
                "delete" => app.confirm_delete = Some((item.id.clone(), target.clone(), note_id)),
                _ => {
                    app.replying.insert(format!("{}|{target}", item.id));
                    let key = crate::app::DraftKey::Reply(item.id.clone(), target.clone());
                    app.draft_mut(&key).text = "Reply after list".into();
                    draft_key = Some(key);
                }
            }
            let current = app.store.request_of("threads", &item.id);
            app.store.bg.send(Msg::Threads { id: item.id.clone(), request: current, result: Ok(list.clone()) });
            app.store.poll(0.0);
            assert!(has_thread(&app.store, &item.id, &target), "{forge:?} {action}: the list kept the thread");
            let calls = match action {
                "edit" => {
                    set_replies(vec![(if forge == Forge::Gitlab { "-X PUT" } else { "-X PATCH" }, ok("{}"))]);
                    app.post(draft_key.clone().unwrap());
                    wait_app(&mut app);
                    calls()
                }
                "delete" => {
                    set_replies(vec![("-X DELETE", ok("{}"))]);
                    app.delete_posted(&item.id, &target, note_id);
                    let before: Vec<u64> = app.store.finished.keys().copied().collect();
                    for _ in 0..200 {
                        app.store.poll(0.0);
                        if app.store.finished.keys().any(|k| !before.contains(k)) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    calls()
                }
                _ => {
                    set_replies(vec![("-X POST", ok("{}"))]);
                    app.post(draft_key.clone().unwrap());
                    wait_app(&mut app);
                    calls()
                }
            };
            match (forge, action) {
                (Forge::Gitlab, "edit") => {
                    assert!(calls.iter().any(|c| c.contains("-X PUT") && c.contains("/notes/9001") && c.contains("Edited after list")), "{calls:#?}")
                }
                (Forge::Github, "edit") => assert!(
                    calls.iter().any(|c| c.contains("-X PATCH") && c.contains("/pulls/comments/123456789") && c.contains("Edited after list")),
                    "{calls:#?}"
                ),
                (Forge::Gitlab, "delete") => assert!(calls.iter().any(|c| c.contains("DELETE") && c.contains("/notes/9001")), "{calls:#?}"),
                (Forge::Github, "delete") => assert!(calls.iter().any(|c| c.contains("DELETE") && c.contains("/pulls/comments/123456789")), "{calls:#?}"),
                (Forge::Gitlab, _) => assert!(
                    calls.iter().any(|c| c.contains("-X POST")
                        && c.contains("/discussions/5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1/notes")
                        && c.contains("Reply after list")),
                    "{calls:#?}"
                ),
                (Forge::Github, _) => assert!(
                    calls.iter().any(|c| c.contains("-X POST") && c.contains("/pulls/7/comments/123456789/replies") && c.contains("Reply after list")),
                    "{calls:#?}"
                ),
            }
        }
    }
}

#[test]
fn a_thread_already_on_show_is_not_pushed_twice() {
    let _serial = crate::test_support::serial();
    let item = gitlab_item();
    let files = gitlab_files();
    let file = &files[0];
    let line = added(&files, 12);
    let pos = gl_position(file, &line, None, &refs());
    let body = "Posted from the answer.";
    let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, pos);
    let existing = gitlab::discussions_from_json(format!("[{answer}]").as_bytes()).unwrap().remove(0);
    let mut store = store_for(item.clone(), files.clone(), vec![existing]);
    let ticket = action_started(&mut store, &item, &files, &line, &answer, body);
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true));
    for _ in 0..20 {
        store.poll(0.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(count_thread(&store, &item.id, "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1"), 1);
}

#[test]
fn answer_threads_keep_the_lists_order_posted_before_pending_and_held_at_the_end() {
    let _serial = crate::test_support::serial();
    let item = gitlab_item();
    let files = gitlab_files();
    let file = &files[0];
    let line = added(&files, 12);
    let pending_pos = json!({"new_path": "src/export/job.rs", "old_path": "src/export/job.rs", "new_line": 10, "old_line": null, "head_sha": null});
    let pending_json = format!("[{}]", gl_draft(555, "Already pending", pending_pos));
    let pending = gitlab::discussions_with_drafts_from_json("[]", &pending_json, &me(), Utc::now()).unwrap().remove(0);
    let pos = gl_position(file, &line, None, &refs());
    let body = "Posted from the answer.";
    let answer = gl_answer("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, pos);
    let mut store = store_for(item.clone(), files.clone(), vec![pending.clone()]);
    let ticket = action_started(&mut store, &item, &files, &line, &answer, body);
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &item.id, "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1"));
    let threads = threads_of(&store, &item.id);
    let posted = threads.iter().position(|t| t.id == "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1").unwrap();
    let pending_at = threads.iter().position(|t| t.id == "draft-555").unwrap();
    assert!(posted < pending_at, "posted before pending: {:?}", threads.iter().map(|t| &t.id).collect::<Vec<_>>());
    drain_store(&mut store);

    let held = gl_draft(777, "Held from the answer", gl_position(file, &line, None, &refs()));
    let mut store = store_for(item.clone(), files.clone(), vec![pending]);
    store.offline = false;
    set_replies(vec![("-X POST", ok(held))]);
    let ticket = store.hold_on_line(&item, file, &line, None, Some(refs()), "Held from the answer".into());
    pump(&mut store, |s| s.finished.get(&ticket) == Some(&true) && has_thread(s, &item.id, "draft-777"));
    let threads = threads_of(&store, &item.id);
    assert_eq!(
        threads.iter().position(|t| t.id == "draft-777"),
        Some(threads.len() - 1),
        "held at the end: {:?}",
        threads.iter().map(|t| &t.id).collect::<Vec<_>>()
    );
}
