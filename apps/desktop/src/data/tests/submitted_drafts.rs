//! A comment held for a review has its draft's number until the review is submitted and a list
//! brings the real one. On GitLab that number can belong to somebody else's comment.

use std::rc::Rc;
use std::time::{Duration, Instant};

use rune::{Env, Key, KeyEvent, Runtime};
use serde_json::{Value, json};

use super::super::cli::{REPLIES, TAPE};
use super::super::forge::Forge;
use super::super::models::*;
use super::super::store::{Account, Loadable, Msg, Store};
use super::super::{github, gitlab, prefs};
use crate::app::{App, DraftKey};
use crate::ui::detail::Tab;

const THREAD: &str = "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1";
const PUBLISHED: &str = "8d1e7c3b5a9f2046b8c7d6e5f4a3b2c1d0e9f8a7";
const PATCH: &str = "@@ -10,3 +10,4 @@ fn next() {\n let a = 1;\n-let b = 2;\n+let b = 3;\n+let c = 4;\n let d = 5;\n";

/// What a held comment and a held reply look like in GitLab's list of drafts.
const HELD: &str =
    r#"[{"id":777,"note":"Held on a line","discussion_id":null,"position":null},{"id":778,"note":"Held as a reply","discussion_id":null,"position":null}]"#;

struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        *TAPE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        REPLIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn me() -> Person {
    Person::new("robin", "Robin Okafor")
}

fn frames(rt: &mut Runtime<App>) {
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
}

fn window(item: &MergeRequest, files: Vec<FileDiff>, threads: Vec<Discussion>) -> Runtime<App> {
    crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
    let item = item.clone();
    rt.update(move |s, _| {
        let mut store = Store::default();
        store.bg.inert = true;
        store.accounts.insert(item.forge, Account { me: Some(me()), open: vec![item.clone()], ..Account::default() });
        store.forge = item.forge;
        store.selected_id = Some(item.id.clone());
        store.offline = false;
        store.diffs.insert(item.id.clone(), Loadable::Loaded(Rc::new(files)));
        store.diff_refs.insert(item.id.clone(), DiffRefs { base_sha: "1".repeat(40), start_sha: "1".repeat(40), head_sha: "a".repeat(40) });
        store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(threads)));
        s.store = store;
        s.detail_tabs.insert(item.id.clone(), Tab::Changes);
        s.pending_jump = Some(crate::ui::detail::Jump::Tab(Tab::Changes));
    });
    frames(&mut rt);
    rt
}

fn answers(list: Vec<(&'static str, &str)>) {
    *REPLIES.lock().unwrap() = list.into_iter().map(|(marker, said)| (marker, Ok(said.to_string()))).collect();
    *TAPE.lock().unwrap() = Some(Vec::new());
}

/// Runs what `act` starts, but not the reloads that follow it.
fn act(rt: &mut Runtime<App>, act: impl FnOnce(&mut App) + 'static) {
    rt.update(move |s, _| {
        s.store.bg.inert = false;
        act(s);
        s.store.bg.inert = true;
    });
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        rt.state.store.poll(0.0);
        rt.state.settle_posts();
        if rt.state.store.busy.is_none() && rt.state.posting.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(rt.state.store.busy.is_none() && rt.state.posting.is_empty(), "what was started came back");
}

fn threads(rt: &Runtime<App>, id: &str) -> Vec<Discussion> {
    rt.state.store.discussions[id].value().unwrap().as_ref().clone()
}

fn land(rt: &mut Runtime<App>, id: &str, result: Result<(Vec<Discussion>, bool), String>) {
    let (id, request) = (id.to_string(), rt.state.store.request_of("threads", id));
    assert!(request > 0, "the review's reload was asked for");
    rt.state.store.bg.send(Msg::Threads { id, request, result });
    rt.state.store.poll(0.0);
    frames(rt);
}

fn drawn(rt: &Runtime<App>, thread: &str) -> Vec<String> {
    let at = format!("/thread-{thread}/");
    let keys = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("changes-rows-") && e.path.contains(&at) && e.role == "button")
        .filter_map(|e| e.key);
    keys.filter(|k| ["reply", "resolve", "edit-", "delete-"].iter().any(|b| k.starts_with(b))).collect()
}

/// Every way to edit, delete or answer the notes of `thread`, whether or not it's offered.
/// Returns what reached the forge.
fn try_everything(rt: &mut Runtime<App>, id: &str, thread: &str) -> Vec<String> {
    let mut numbers: Vec<i64> = threads(rt, id).iter().filter(|t| t.id == thread).flat_map(|t| &t.notes).map(|n| n.id).collect();
    numbers.extend([777, 778]);
    *TAPE.lock().unwrap() = Some(Vec::new());
    REPLIES.lock().unwrap().clear();
    for hold in [false, true] {
        let key = DraftKey::Reply(id.into(), thread.into());
        act(rt, move |s| {
            let DraftKey::Reply(id, thread) = &key else { unreachable!() };
            s.replying.insert(format!("{id}|{thread}"));
            s.draft_mut(&key).text = "An answer".into();
            if hold { s.hold(key.clone()) } else { s.post(key.clone()) }
        });
    }
    for note in numbers {
        let (at, th) = (id.to_string(), thread.to_string());
        act(rt, move |s| {
            s.edit_posted(&at, &th, note);
            for key in [DraftKey::Revise(at.clone(), th, note), DraftKey::Edit(at, note)] {
                s.editing = Some(key.clone());
                s.draft_mut(&key).text = "Other words".into();
                s.post(key);
            }
        });
        let (at, th) = (id.to_string(), thread.to_string());
        act(rt, move |s| {
            s.confirm_delete = Some((at.clone(), th.clone(), note));
            s.store.finished.clear();
            s.delete_posted(&at, &th, note);
        });
        let until = Instant::now() + Duration::from_secs(10);
        while rt.state.store.finished.is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
            rt.state.store.poll(0.0);
        }
        assert!(!rt.state.store.finished.is_empty(), "the delete was answered, or refused here");
    }
    TAPE.lock().unwrap().replace(Vec::new()).unwrap().into_iter().map(|(_, said)| said).collect()
}

fn gitlab_item() -> MergeRequest {
    let raw = json!({
        "id": "gid://gitlab/MergeRequest/4711", "iid": "7", "title": "Round totals once",
        "webUrl": "https://gitlab.example/fieldnotes/ledger/-/merge_requests/7",
        "createdAt": "2026-03-01T09:00:00Z", "updatedAt": "2026-03-02T09:00:00Z",
        "state": "opened", "draft": false, "sourceBranch": "round-once", "targetBranch": "main",
        "diffHeadSha": "a".repeat(40),
        "project": {"fullPath": "fieldnotes/ledger", "name": "ledger", "repository": {"rootRef": "main"}},
        "reviewers": {"nodes": []}, "approvedBy": {"nodes": []}, "notes": {"nodes": []}
    });
    gitlab::request_from_json(&raw.to_string()).expect("a GitLab request")
}

fn at_line(new: i64) -> Value {
    json!({"old_path": "src/job.rs", "new_path": "src/job.rs", "old_line": null, "new_line": new, "head_sha": "a".repeat(40)})
}

fn note(id: i64, who: &str, body: &str, line: i64) -> Value {
    json!({"id": id, "body": body, "author": {"username": who, "name": who}, "created_at": "2026-03-02T10:00:00Z",
        "system": false, "resolvable": true, "resolved": false, "position": at_line(line)})
}

/// One held comment on a line of its own (777), one held reply in a colleague's thread (778).
fn gitlab_review() -> (MergeRequest, Runtime<App>) {
    let raw = json!([{"old_path": "src/job.rs", "new_path": "src/job.rs", "diff": PATCH, "new_file": false, "renamed_file": false, "deleted_file": false}]);
    let files = gitlab::file_diffs_from_json(&serde_json::to_vec(&raw).unwrap()).unwrap();
    let listed = json!([{"id": THREAD, "individual_note": false, "notes": [note(100, "maya.lind", "Why three?", 11)]}]);
    let drafts = json!([
        {"id": 777, "note": "Held on a line", "discussion_id": null, "position": at_line(12)},
        {"id": 778, "note": "Held as a reply", "discussion_id": THREAD, "position": null}
    ]);
    let found = gitlab::discussions_with_drafts_from_json(&listed.to_string(), &drafts.to_string(), &me(), chrono::Utc::now()).unwrap();
    let item = gitlab_item();
    let rt = window(&item, files, found);
    (item, rt)
}

fn submit(rt: &mut Runtime<App>, id: &str) {
    let id = id.to_string();
    act(rt, move |s| s.submit_review(&id, Verdict::Comment));
    frames(rt);
}

fn stay_off(rt: &mut Runtime<App>, item: &MergeRequest, when: &str) {
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("Held on a line"))), "{when}: it's on screen");
    let sent = try_everything(rt, &item.id, "draft-777");
    assert_eq!(sent, Vec::<String>::new(), "{when}: nothing goes to the draft's number");
    let sent = try_everything(rt, &item.id, THREAD);
    let to = format!("discussions/{THREAD}/notes");
    let strays: Vec<_> = sent.iter().filter(|c| !c.contains(&to) && !c.contains("in_reply_to_discussion_id") && !c.contains("/notes/100")).collect();
    assert!(strays.is_empty(), "{when}: {strays:#?}");
    assert!(sent.iter().any(|c| c.contains(&to)), "{when}: a reply in the colleague's own thread still goes");
    rt.update(|s, _| {
        s.replying.clear();
        s.editing = None;
    });
    frames(rt);
    assert_eq!(drawn(rt, "draft-777"), Vec::<String>::new(), "{when}: nothing to press on the comment");
    assert_eq!(drawn(rt, THREAD), ["reply", "resolve"], "{when}: the colleague's thread, without Edit or Delete on my reply");
    crate::ui::detail::diff_view::tests::pick(rt, "draft-777");
    for key in ["r", "e"] {
        rt.key(KeyEvent::from(Key::Text(key.into())));
        frames(rt);
    }
    assert!(rt.state.replying.is_empty(), "{when}: R opens no reply box");
    assert!(rt.state.store.asked_resolved.is_empty(), "{when}: E asks nothing");
}

#[test]
fn a_submitted_gitlab_comment_is_never_addressed_by_its_drafts_number() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    let (item, mut rt) = gitlab_review();
    // An editor left open on the held comment while the review goes out.
    let id = item.id.clone();
    rt.update(move |s, _| {
        let held = s.pending_note(&id, 777).expect("the held comment");
        s.edit_pending(&id, &held);
    });
    answers(vec![("draft_notes/bulk_publish", ""), ("draft_notes?", HELD)]);
    submit(&mut rt, &item.id);
    let sent = TAPE.lock().unwrap().clone().unwrap();
    assert!(sent.iter().any(|(_, c)| c.contains("draft_notes/bulk_publish")), "{sent:#?}");
    assert_eq!(rt.state.store.pending_count(&item), 0, "the review went out");
    stay_off(&mut rt, &item, "before the list");

    land(&mut rt, &item.id, Err("HTTP 502".into()));
    stay_off(&mut rt, &item, "the reload failed");

    let listed = json!([
        {"id": THREAD, "individual_note": false, "notes": [note(100, "maya.lind", "Why three?", 11), note(9_002, "robin", "Held as a reply", 11)]},
        {"id": PUBLISHED, "individual_note": false, "notes": [note(9_001, "robin", "Held on a line", 12)]}
    ]);
    land(&mut rt, &item.id, Ok((gitlab::discussions_from_json(listed.to_string().as_bytes()).unwrap(), false)));
    assert_eq!(drawn(&rt, PUBLISHED), ["edit-9001", "delete-9001", "reply", "resolve"], "the list brings them back");
    let sent = try_everything(&mut rt, &item.id, PUBLISHED);
    for expected in ["-X PUT", "-X DELETE"] {
        assert!(sent.iter().any(|c| c.contains(expected) && c.contains("merge_requests/7/notes/9001")), "{expected}: {sent:#?}");
    }
    assert!(sent.iter().any(|c| c.contains(&format!("discussions/{PUBLISHED}/notes"))), "{sent:#?}");
    assert!(!sent.iter().any(|c| c.contains("777") || c.contains("778")), "{sent:#?}");
}

#[test]
fn a_review_that_stops_after_its_comments_went_out_leaves_no_drafts_number_either() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    let (item, mut rt) = gitlab_review();
    answers(vec![("draft_notes/bulk_publish", ""), ("draft_notes?", HELD)]);
    REPLIES.lock().unwrap().push(("mergeRequestRequestChanges", Err("no such mutation".into())));
    let id = item.id.clone();
    act(&mut rt, move |s| s.submit_review(&id, Verdict::RequestChanges));
    frames(&mut rt);
    assert_eq!(rt.state.store.pending_count(&item), 0, "the comments went out before the verdict was refused");
    stay_off(&mut rt, &item, "stopped");
}

#[test]
fn a_reply_to_a_just_submitted_github_comment_waits_for_its_thread() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    let raw = json!({
        "id": "PR_kwDOAbCdEf", "number": 7, "title": "Round totals once", "url": "https://github.example/acme/web/pull/7",
        "createdAt": "2026-03-01T09:00:00Z", "updatedAt": "2026-03-02T09:00:00Z",
        "state": "OPEN", "isDraft": false, "headRefName": "f", "baseRefName": "main",
        "totalCommentsCount": 0, "body": "b", "additions": 1, "deletions": 2, "changedFiles": 1,
        "repository": {"nameWithOwner": "acme/web", "name": "web"}, "author": {"login": "ann", "name": "Ann"},
        "reviewRequests": {"nodes": []}, "latestReviews": {"nodes": []},
        "labels": {"nodes": []}, "commits": {"nodes": []}, "timelineItems": {"nodes": []}
    });
    let item = github::build_from_json(&raw.to_string(), "robin", false).expect("a pull request");
    assert_eq!(item.kind(), Forge::Github);
    let files = github::commit_files(json!({"files": [{"filename": "src/job.rs", "status": "modified", "changes": 3, "patch": PATCH}]}).to_string().as_bytes())
        .unwrap();
    let review = json!([{"id": 999, "body": null, "user": {"login": "robin"}, "state": "PENDING", "submitted_at": null}]);
    let held = json!([{"id": 777, "node_id": "PRRC_kwDOAbCdEf777", "body": "Held on a line", "user": {"login": "robin"},
        "created_at": "2026-03-02T10:00:00Z", "path": "src/job.rs", "line": 12, "side": "RIGHT", "pull_request_review_id": 999}]);
    let found = github::discussions_from_json("[]", "[]", &review.to_string(), Default::default(), Some(&held.to_string())).unwrap();
    assert_eq!(found[0].id, "pc-777");
    let mut rt = window(&item, files, found);
    answers(vec![
        ("reviews(states: PENDING", r#"{"data":{"node":{"reviews":{"nodes":[{"id":"PRR_1","commit":{"oid":"aaaa"}}]}}}}"#),
        ("submitPullRequestReview", r#"{"data":{"submitPullRequestReview":{"clientMutationId":null}}}"#),
    ]);
    submit(&mut rt, &item.id);
    assert_eq!(rt.state.store.pending_count(&item), 0, "the review went out");
    let offered = drawn(&rt, "pc-777");
    let sent = try_everything(&mut rt, &item.id, "pc-777");
    assert_eq!(sent, Vec::<String>::new(), "no reply as a loose comment, and no edit or delete");
    assert!(!offered.contains(&"reply".to_string()), "no Reply until its thread is known: {offered:?}");
}

/// Older versions could save a submitted comment under its draft's number.
#[test]
fn a_draft_saved_as_submitted_by_an_older_version_is_not_read_back() {
    let dir = super::saved::Dir::new("submitted-drafts");
    let _clean = Cleanup;
    let (item, rt) = gitlab_review();
    let mut submitted = threads(&rt, &item.id);
    submitted.iter_mut().flat_map(|t| &mut t.notes).for_each(|n| n.pending = false);
    let numbers: Vec<(String, i64)> = submitted.iter().flat_map(|t| t.notes.iter().map(|n| (t.id.clone(), n.id))).collect();
    assert!(numbers.contains(&("draft-777".into(), 777)) && numbers.contains(&(THREAD.into(), 778)), "{numbers:?}");
    let files = rt.state.store.diffs[&item.id].value().unwrap().clone();
    let refs = rt.state.store.diff_refs[&item.id].clone();
    drop(rt);
    dir.disk().write_detail(&item.id, item.updated_at, &files, Some(&refs), &submitted);
    let details = std::fs::read_dir(dir.path().join("details")).unwrap();
    let saved: Vec<_> = details.map(|f| f.unwrap().path()).collect();
    assert_eq!(saved.len(), 1);
    let mut old: Value = serde_json::from_slice(&std::fs::read(&saved[0]).unwrap()).unwrap();
    old["version"] = json!(2);
    std::fs::write(&saved[0], old.to_string()).unwrap();

    // The list of requests loads; the request's own threads can't be read.
    let mut rt = window(&item, files.to_vec(), Vec::new());
    let (disk, opened) = (dir.disk(), item.clone());
    rt.update(move |s, _| {
        s.store.diffs.clear();
        s.store.discussions.clear();
        s.store.restore(disk.clone());
        s.store.load_details_if_needed(&opened);
        let number = |kind: &str| s.store.request_of(kind, &opened.id);
        let requests = (number("diffs"), number("threads"));
        let detail = disk.read_detail(&opened.id, opened.updated_at).map(Box::new);
        s.store.bg.send(Msg::Cached { id: opened.id.clone(), requests, detail });
        s.store.poll(0.0);
    });
    land(&mut rt, &item.id, Err("HTTP 502".into()));
    *TAPE.lock().unwrap() = Some(Vec::new());
    for (thread, note) in numbers.into_iter().filter(|(_, note)| [777, 778].contains(note)) {
        let id = item.id.clone();
        rt.update(move |s, _| {
            s.store.bg.inert = false;
            s.store.edit_note(&item_of(s, &id), &thread, note, "Other words".into());
            s.store.delete_note(&item_of(s, &id), &thread, note);
            s.store.bg.inert = true;
        });
    }
    let until = Instant::now() + Duration::from_secs(10);
    while rt.state.store.finished.len() < 4 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
        rt.state.store.poll(0.0);
    }
    assert_eq!(rt.state.store.finished.len(), 4, "each was answered, or refused here");
    let sent: Vec<String> = TAPE.lock().unwrap().clone().unwrap().into_iter().map(|(_, said)| said).collect();
    let strays: Vec<_> = sent.iter().filter(|c| c.contains("/notes/777") || c.contains("/notes/778")).collect();
    assert!(strays.is_empty(), "{strays:#?}");
}

fn item_of(s: &App, id: &str) -> MergeRequest {
    s.store.item(id).cloned().expect("the request is listed")
}

/// Without an answer the comments still count as held, and a held one has the draft's own address.
#[test]
fn a_review_whose_answer_never_came_keeps_using_the_drafts_own_address() {
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    let (item, mut rt) = gitlab_review();
    answers(vec![("draft_notes?", HELD)]);
    REPLIES.lock().unwrap().insert(0, ("draft_notes/bulk_publish", Err("timed out".into())));
    submit(&mut rt, &item.id);
    assert_eq!(rt.state.store.pending_count(&item), 2, "they still show as pending");
    *TAPE.lock().unwrap() = Some(Vec::new());
    for note in [777, 778] {
        let id = item.id.clone();
        act(&mut rt, move |s| {
            let held = s.pending_note(&id, note).expect("still held");
            s.edit_pending(&id, &held);
            let key = DraftKey::Edit(id, note);
            s.draft_mut(&key).text = "Other words".into();
            s.post(key);
        });
        let id = item.id.clone();
        act(&mut rt, move |s| {
            let held = s.pending_note(&id, note).expect("still held");
            s.store.delete_draft(&item_of(s, &id), &held);
        });
    }
    let sent: Vec<String> = TAPE.lock().unwrap().clone().unwrap().into_iter().map(|(_, said)| said).collect();
    for note in [777, 778] {
        for verb in ["-X PUT", "-X DELETE"] {
            assert!(sent.iter().any(|c| c.contains(verb) && c.contains(&format!("/draft_notes/{note}"))), "{verb} {note}: {sent:#?}");
        }
        assert!(!sent.iter().any(|c| c.contains(&format!("/notes/{note}"))), "{sent:#?}");
    }
}

/// Neither has a number to use until the list lands, and here the posted comment's real number is
/// the one the draft had.
#[test]
fn a_comment_shown_from_its_answer_and_a_submitted_one_do_not_free_each_other() {
    const POSTED: &str = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d";
    let _serial = crate::test_support::serial();
    let _clean = Cleanup;
    for post_first in [true, false] {
        let (item, mut rt) = gitlab_review();
        let post = |rt: &mut Runtime<App>| {
            let file = rt.state.store.diffs[&item.id].value().unwrap()[0].clone();
            let at = file.lines.iter().position(|l| l.new_number == Some(12)).unwrap();
            let place = gitlab::line_position(&file, &file.lines[at], None, &rt.state.store.diff_refs[&item.id]);
            let mut said = note(777, "robin", "Posted at once", 12);
            said["position"] = place;
            let answer = json!({"id": POSTED, "individual_note": false, "notes": [said]}).to_string();
            answers(vec![("merge_requests/7/discussions", &answer)]);
            let key = DraftKey::Line(item.id.clone(), file.id(), at);
            act(rt, move |s| {
                s.draft_mut(&key).text = "Posted at once".into();
                s.post(key);
            });
            frames(rt);
        };
        let publish = |rt: &mut Runtime<App>| {
            answers(vec![("draft_notes/bulk_publish", ""), ("draft_notes?", HELD)]);
            submit(rt, &item.id);
        };
        if post_first {
            post(&mut rt);
            publish(&mut rt);
        } else {
            publish(&mut rt);
            post(&mut rt);
        }
        let check = |rt: &mut Runtime<App>, when: &str| {
            let when = format!("{when}, post first: {post_first}");
            let shown: Vec<_> = threads(rt, &item.id).into_iter().map(|t| t.id).collect();
            assert!([POSTED, "draft-777", THREAD].iter().all(|t| shown.iter().any(|s| s == t)), "{when}: {shown:?}");
            assert_eq!(drawn(rt, "draft-777"), Vec::<String>::new(), "{when}");
            assert_eq!(drawn(rt, POSTED), ["reply", "resolve"], "{when}");
            assert_eq!(drawn(rt, THREAD), ["reply", "resolve"], "{when}");
            for thread in ["draft-777", POSTED, THREAD] {
                let sent = try_everything(rt, &item.id, thread);
                let own = format!("discussions/{thread}/notes");
                // The window offers no Edit or Delete here. Forced, the posted comment's reach its own
                // number, and no other thread's do.
                let its = |c: &&String| match thread {
                    "draft-777" => false,
                    POSTED => c.contains("/notes/777"),
                    _ => c.contains("/notes/100"),
                };
                let reply = |c: &&String| thread != "draft-777" && (c.contains(&own) || c.contains("in_reply_to_discussion_id"));
                let strays: Vec<_> = sent.iter().filter(|c| !its(c) && !reply(c)).collect();
                assert!(strays.is_empty(), "{when}, {thread}: {strays:#?}");
                assert_eq!(sent.iter().any(|c| c.contains(&own)), thread != "draft-777", "{when}, {thread}: {sent:#?}");
            }
            rt.update(|s, _| {
                s.replying.clear();
                s.editing = None;
            });
            frames(rt);
        };
        check(&mut rt, "before the list");
        land(&mut rt, &item.id, Err("HTTP 502".into()));
        check(&mut rt, "the reload failed");

        let listed = json!([
            {"id": THREAD, "individual_note": false, "notes": [note(100, "maya.lind", "Why three?", 11), note(9_002, "robin", "Held as a reply", 11)]},
            {"id": POSTED, "individual_note": false, "notes": [note(777, "robin", "Posted at once", 12)]},
            {"id": PUBLISHED, "individual_note": false, "notes": [note(9_001, "robin", "Held on a line", 12)]}
        ]);
        land(&mut rt, &item.id, Ok((gitlab::discussions_from_json(listed.to_string().as_bytes()).unwrap(), false)));
        assert_eq!(drawn(&rt, POSTED), ["edit-777", "delete-777", "reply", "resolve"]);
        assert_eq!(drawn(&rt, PUBLISHED), ["edit-9001", "delete-9001", "reply", "resolve"]);
    }
}
