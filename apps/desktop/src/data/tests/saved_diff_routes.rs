use std::time::{Duration, Instant};

use super::each_forge::{parsed, parsed_list};
use super::saved::Dir;
use crate::data::cli::{REPLIES, TAPE};
use crate::data::forge::Forge;
use crate::data::models::{MergeRequest, Person};
use crate::data::prefs;
use crate::data::store::{Account, Loadable, Msg, Store};

const S0: &str = "0000000000000000000000000000000000000000";
const S1: &str = "1111111111111111111111111111111111111111";
const S2: &str = "2222222222222222222222222222222222222222";
const S3: &str = "3333333333333333333333333333333333333333";
const OLD: &str = "old saved note";
const FRESH: &str = "fresh route note";
const CASES: [(Forge, &str); 3] =
    [(Forge::Gitlab, "gid://gitlab/MergeRequest/1"), (Forge::Github, "PR_kwDOAbCdEf"), (Forge::Github, "MDExOlB1bGxSZXF1ZXN0MTIz")];
type Reply = (&'static str, Result<String, String>);

struct Script;

struct RestorePrefs(prefs::Prefs);

impl RestorePrefs {
    fn new() -> RestorePrefs {
        RestorePrefs(prefs::get())
    }
}

impl Drop for RestorePrefs {
    fn drop(&mut self) {
        prefs::set_ephemeral(Some(self.0.clone()));
    }
}

impl Script {
    fn new(replies: Vec<Reply>) -> Script {
        *REPLIES.lock().unwrap() = replies;
        *TAPE.lock().unwrap() = Some(Vec::new());
        Script
    }

    fn calls(&self) -> Vec<String> {
        let mut tape = TAPE.lock().unwrap();
        std::mem::take(tape.as_mut().expect("scripted tape")).into_iter().map(|(_, said)| said).collect()
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        *TAPE.lock().unwrap() = None;
        REPLIES.lock().unwrap().clear();
    }
}

fn item(f: Forge, id: &str, iid: &str, at: &str) -> MergeRequest {
    MergeRequest { iid: iid.into(), default_branch: None, head_sha: Some(S3.into()), ..parsed(f, id, at) }
}

fn shifted(mut m: MergeRequest, minutes: i64) -> MergeRequest {
    m.updated_at += chrono::Duration::minutes(minutes);
    m
}

fn store(f: Forge, dir: &Dir, item: &MergeRequest) -> Store {
    let mut p = prefs::Prefs { active_forge: f, glab_path: "/none".into(), gh_path: "/none".into(), ..Default::default() };
    p.gitlab_enabled = f == Forge::Gitlab;
    p.github_enabled = f == Forge::Github;
    prefs::set_ephemeral(Some(p));
    let mut s = Store::default();
    s.restore(dir.disk());
    s.accounts.insert(f, Account { me: Some(Person::new("me", "Me")), open: vec![item.clone()], ..Default::default() });
    s.selected_id = Some(item.id.clone());
    s
}

fn reset(s: &mut Store, item: &MergeRequest) {
    s.diffs.clear();
    s.discussions.clear();
    s.diff_refs.clear();
    s.accounts.get_mut(&item.kind()).unwrap().open = vec![item.clone()];
    s.selected_id = Some(item.id.clone());
}

fn replies(f: Forge, heads: &[&str], thread: &str) -> Vec<Reply> {
    let files = if f == Forge::Gitlab {
        r#"[{"old_path":"a","new_path":"a","diff":"@@ -1 +1 @@\n-a\n+b","new_file":false,"renamed_file":false,"deleted_file":false}]"#
    } else {
        r#"[{"filename":"a","status":"modified","changes":1,"patch":"@@ -1 +1 @@\n-a\n+b"}]"#
    };
    let threads = match f {
        Forge::Gitlab => format!(
            r#"[{{"id":"d","individual_note":false,"notes":[{{"id":1,"body":"{thread}","author":{{"username":"a","name":"A"}},"created_at":"2026-01-03T00:00:00Z","system":false}}]}}]"#
        ),
        Forge::Github => format!(
            r#"[{{"id":1,"body":"{thread}","user":{{"login":"a"}},"created_at":"2026-01-03T00:00:00Z","path":"a","line":1,"side":"RIGHT","original_line":1}}]"#
        ),
    };
    let mut out = if f == Forge::Gitlab {
        vec![("/diffs?", Ok(files.into())), ("/draft_notes?", Ok("[]".into())), ("/discussions?", Ok(threads))]
    } else {
        vec![
            ("/files?", Ok(files.into())),
            ("/pulls/7/comments?", Ok("[]".into())),
            ("/comments?", Ok(threads)),
            ("/reviews?", Ok("[]".into())),
            ("reviewThreads", Ok(r#"{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}}"#.into())),
        ]
    };
    let base = if f == Forge::Gitlab { "/merge_requests/7" } else { "/pulls/7" };
    for &head in heads {
        let body = match f {
            Forge::Gitlab => format!(r#"{{"diff_refs":{{"base_sha":"{S1}","start_sha":"{S2}","head_sha":"{head}"}}}}"#),
            Forge::Github => format!(r#"{{"base":{{"sha":"{S1}"}},"head":{{"sha":"{head}"}}}}"#),
        };
        out.push((base, Ok(body)));
    }
    out
}

fn counts(calls: &[String], f: Forge) -> (usize, usize) {
    let (base, files) = if f == Forge::Gitlab { ("/merge_requests/7", "/diffs?") } else { ("/pulls/7", "/files?") };
    let refs = calls.iter().filter(|call| call.ends_with(base)).count();
    (refs, refs + calls.iter().filter(|call| call.contains(files)).count())
}

fn take(msgs: &mut Vec<Msg>, pred: fn(&Msg) -> bool) -> Option<Msg> {
    let at = msgs.iter().position(pred)?;
    Some(msgs.remove(at))
}

fn wait(s: &Store, want: (bool, bool, bool)) -> (Option<Msg>, Option<Msg>, Option<Msg>) {
    let until = Instant::now() + Duration::from_secs(10);
    let (mut d, mut t, mut c) = (None, None, None);
    loop {
        let mut msgs = s.bg.drain();
        d = d.or_else(|| take(&mut msgs, |m| matches!(m, Msg::Diffs { .. })));
        t = t.or_else(|| take(&mut msgs, |m| matches!(m, Msg::Threads { .. })));
        c = c.or_else(|| take(&mut msgs, |m| matches!(m, Msg::Cached { .. })));
        if (!want.0 || d.is_some()) && (!want.1 || t.is_some()) && (!want.2 || c.is_some()) {
            return (d.filter(|_| want.0), t.filter(|_| want.1), c.filter(|_| want.2));
        }
        assert!(Instant::now() < until, "timed out waiting for background messages");
        std::thread::yield_now();
    }
}

fn send(s: &mut Store, msgs: impl IntoIterator<Item = Msg>) {
    msgs.into_iter().for_each(|m| s.bg.send(m));
    s.poll(0.0);
}

fn assert_fresh(s: &Store, id: &str) {
    let shown = s.discussions.get(id).and_then(Loadable::value).expect("threads landed");
    assert!(shown.iter().any(|t| t.notes.iter().any(|n| n.body == FRESH)) && !shown.iter().any(|t| t.notes.iter().any(|n| n.body == OLD)));
}

fn stage(s: &mut Store, replies: Vec<Reply>, want: (bool, bool, bool), act: impl FnOnce(&mut Store)) -> Vec<String> {
    let script = Script::new(replies);
    act(s);
    let (d, t, c) = wait(s, want);
    assert!(!want.2 || matches!(c, Some(Msg::Cached { detail: None, .. })), "old timestamp isn't current");
    send(s, d.into_iter().chain(t));
    let calls = script.calls();
    drop(script);
    calls
}

fn flow(f: Forge, id: &str, dir: &Dir) {
    let _prefs = RestorePrefs::new();
    let old = item(f, id, "7", "2026-01-03T01:00:00Z");
    let fresh = shifted(item(f, id, "7", "2026-01-03T02:00:00Z"), 5);
    let mut s = store(f, dir, &old);
    let calls = stage(&mut s, replies(f, &[S3], OLD), (true, true, true), |s| s.load_details_if_needed(&old));
    assert_eq!(counts(&calls, f), (2, 3), "{f:?}: normal seed");
    assert!(dir.disk().read_detail(&old.id, old.updated_at).is_some(), "{f:?}: seeded old detail saved");
    let seeded = dir.disk().read_detail(&old.id, old.updated_at).expect("seeded old detail");
    assert!(seeded.threads.iter().any(|t| t.notes.iter().any(|n| n.body == OLD)), "{f:?}: seeded old threads");
    let seed_files = seeded.files;

    reset(&mut s, &fresh);
    let script = Script::new(replies(f, &[S3], FRESH));
    s.load_details_if_needed(&fresh);
    let (d, t, c) = wait(&s, (true, true, true));
    assert!(matches!(c, Some(Msg::Cached { detail: None, .. })));
    assert_eq!(counts(&script.calls(), f), (1, 1), "{f:?}: cold hit");
    s.bg.send(d.unwrap());
    s.poll(0.0);
    assert!(matches!(s.discussions.get(&fresh.id), Some(Loadable::Loading)), "{f:?}: no old threads before fresh");
    assert!(dir.disk().read_detail(&fresh.id, fresh.updated_at).is_none(), "{f:?}: no save before fresh threads");
    s.bg.send(t.unwrap());
    s.poll(0.0);
    assert_fresh(&s, &fresh.id);
    let kept = dir.disk().read_detail(&fresh.id, fresh.updated_at).expect("saved after fresh threads");
    let has = |body| kept.threads.iter().any(|t| t.notes.iter().any(|n| n.body == body));
    assert_eq!(kept.files, seed_files, "{f:?}: fresh save keeps seed files");
    assert!(kept.refs.is_some() && has(FRESH) && !has(OLD), "{f:?}: fresh save");
    drop(script);

    let calls = stage(&mut s, replies(f, &[S3], FRESH), (true, true, false), |s| s.reload_changes(&fresh));
    assert_eq!(counts(&calls, f), (2, 3), "{f:?}: Reload bypass");
    let calls = stage(&mut s, replies(f, &[S3], FRESH), (true, true, false), |s| {
        let fetch = s.start_refresh();
        s.land_queue(fetch, vec![(f, parsed_list(vec![fresh.clone()], None))]);
    });
    assert_eq!(counts(&calls, f), (2, 3), "{f:?}: refresh bypass");
    s.diffs.insert(fresh.id.clone(), Loadable::Failed("x".into()));
    s.discussions.insert(fresh.id.clone(), Loadable::Failed("x".into()));
    assert!(s.discussions.get(&fresh.id).and_then(Loadable::value).is_none(), "{f:?}: failure shows no saved threads");
    let calls = stage(&mut s, replies(f, &[S3], FRESH), (true, true, false), |s| s.reload_details(&fresh));
    assert_eq!(counts(&calls, f), (2, 3), "{f:?}: retry bypass");

    let unstable = shifted(fresh.clone(), 1);
    reset(&mut s, &unstable);
    let calls = stage(&mut s, replies(f, &[S0, S1, S2, S3], FRESH), (true, true, true), |s| s.load_details_if_needed(&unstable));
    assert_eq!(counts(&calls, f), (4, 7), "{f:?}: unstable rounds and fallback");
    assert!(!s.diff_refs.contains_key(&unstable.id), "{f:?}: unstable refs land None");
    assert!(dir.disk().read_detail(&unstable.id, unstable.updated_at).unwrap().refs.is_none(), "{f:?}: no refs saved");
    let after = shifted(unstable.clone(), 1);
    reset(&mut s, &after);
    let calls = stage(&mut s, replies(f, &[S3], FRESH), (true, true, true), |s| s.load_details_if_needed(&after));
    assert_eq!(counts(&calls, f), (2, 3), "{f:?}: save without refs not reusable");
    assert!(s.diff_refs.get(&after.id).is_some(), "{f:?}: stable refs land");
}

fn neighbor(f: Forge, id: &str, dir: &Dir) {
    let _prefs = RestorePrefs::new();
    let neighbor = item(f, id, "7", "2026-01-03T01:00:00Z");
    let sid = match f {
        Forge::Gitlab => "gid://gitlab/MergeRequest/2",
        Forge::Github if id.starts_with("PR_") => "PR_kwDOAbCdEg",
        Forge::Github => "MDExOlB1bGxSZXF1ZXN0MTI0",
    };
    let selected = shifted(item(f, sid, "8", "2026-01-03T02:00:00Z"), 5);
    let mut s = store(f, dir, &neighbor);
    let _ = stage(&mut s, replies(f, &[S3], OLD), (true, true, true), |s| s.load_details_if_needed(&neighbor));
    s.diffs = [(selected.id.clone(), s.diffs.remove(&neighbor.id).unwrap())].into();
    s.discussions = [(selected.id.clone(), s.discussions.remove(&neighbor.id).unwrap())].into();
    s.diff_refs = [(selected.id.clone(), s.diff_refs.remove(&neighbor.id).unwrap())].into();
    s.accounts.get_mut(&f).unwrap().open = vec![selected.clone(), neighbor.clone()];
    s.selected_id = Some(selected.id.clone());
    let script = Script::new(replies(f, &[S3], FRESH));
    s.select(Some(selected.id.clone()));
    let (d, t, _) = wait(&s, (true, true, false));
    assert_eq!(counts(&script.calls(), f), (1, 1), "{f:?}: neighbor prefetch hit");
    send(&mut s, d.into_iter().chain(t));
    assert_fresh(&s, &neighbor.id);
    assert!(s.fetched_ahead.contains_key(&neighbor.id));
    s.select(Some(neighbor.id.clone()));
    let calls = script.calls();
    drop(script);
    assert_eq!(s.selected_id.as_deref(), Some(neighbor.id.as_str()), "{f:?}: neighbor selected");
    assert_eq!(counts(&calls, f), (0, 0), "{f:?}: selecting resident neighbor asks nothing");
    assert!(matches!(s.diffs.get(&neighbor.id), Some(Loadable::Loaded(_))) && matches!(s.discussions.get(&neighbor.id), Some(Loadable::Loaded(_))));
    assert!(matches!(s.diffs.get(&selected.id), Some(Loadable::Loaded(_))) && matches!(s.discussions.get(&selected.id), Some(Loadable::Loaded(_))));
}

#[test]
fn flow_routes() {
    for (i, &(f, id)) in CASES.iter().enumerate() {
        let dir = Dir::new(&format!("flow-{i}"));
        flow(f, id, &dir);
    }
}

#[test]
fn neighbor_routes() {
    for (i, &(f, id)) in CASES.iter().enumerate() {
        let dir = Dir::new(&format!("neighbor-{i}"));
        neighbor(f, id, &dir);
    }
}
