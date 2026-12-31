use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::each_forge::parsed;
use super::saved::Dir;
use crate::data::cache;
use crate::data::cli::{REPLIES, TAPE};
use crate::data::forge::{CommitCache, Forge};
use crate::data::github;
use crate::data::models::{DiffRefs, FileDiff, MergeRequest, fnv1a};
use crate::data::prefs;
use crate::data::store::{Store, Viewed};

const AT: &str = "2026-01-03T01:00:00Z";
const ID: &str = "PR_kwDOAbCdEf";
const EMPTY_SHA: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
const SMALL: &str = "@@ -1 +1 @@\n-a\n+b\n";
const RECOVERED: &str = "@@ -1 +1 @@\n-old\n+new\n";

type Reply = (&'static str, Result<String, String>);

struct Script;

impl Drop for Script {
    fn drop(&mut self) {
        *TAPE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        REPLIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn script<T>(replies: Vec<Reply>, act: impl FnOnce() -> T) -> (T, Vec<String>) {
    *REPLIES.lock().unwrap_or_else(|e| e.into_inner()) = replies;
    *TAPE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
    let _guard = Script;
    let out = act();
    let tape = TAPE.lock().unwrap_or_else(|e| e.into_inner());
    let calls = tape.as_ref().map(|tape| tape.iter().map(|(_, said)| said.clone()).collect()).unwrap_or_default();
    (out, calls)
}

fn sha_of(path: &str) -> String {
    format!("{:040x}", fnv1a(path) as u64)
}

fn patch_bytes(bytes: usize) -> String {
    let mut patch = String::from("@@ -1 +1 @@\n+");
    let body = bytes - patch.len() - 1;
    patch.push_str(&"é".repeat(body / 2));
    patch.push_str(if body % 2 == 1 { "x" } else { "" });
    patch.push('\n');
    assert_eq!(patch.len(), bytes);
    patch
}

fn file(path: &str, status: &str, changes: i64, patch: Option<&str>, sha: &str) -> Value {
    json!({"filename": path, "status": status, "changes": changes, "sha": sha, "patch": patch})
}

fn small(path: &str) -> Value {
    file(path, "modified", 1, Some(SMALL), &sha_of(path))
}

fn suspicious(path: &str) -> Value {
    file(path, "modified", 0, None, &sha_of(path))
}

fn empty_blob(path: &str) -> Value {
    file(path, "added", 0, None, EMPTY_SHA)
}

fn large(path: &str, bytes: usize) -> Value {
    let patch = patch_bytes(bytes);
    file(path, "modified", 1, Some(&patch), &sha_of(path))
}

fn renamed(old: &str, path: &str) -> Value {
    let mut value = file(path, "renamed", 0, None, &sha_of(path));
    value["previous_filename"] = json!(old);
    value
}

fn page(files: &[Value]) -> String {
    Value::Array(files.to_vec()).to_string()
}

fn commit_page(files: &[Value]) -> String {
    json!({ "files": files }).to_string()
}

fn item(file_count: i64) -> MergeRequest {
    let mut item = parsed(Forge::Github, ID, AT);
    item.file_count = file_count;
    item
}

fn big_page(prefix: &str, suspicious_at: &[usize]) -> Vec<Value> {
    (0..100)
        .map(|i| {
            let path = format!("{prefix}{i:03}.rs");
            match (suspicious_at.contains(&i), [20, 45, 70, 95].contains(&i)) {
                (true, _) => suspicious(&path),
                (_, true) => large(&path, 110_000),
                _ => small(&path),
            }
        })
        .collect()
}

fn small_files(prefix: &str, page: usize) -> Vec<Value> {
    (0..100).map(|i| small(&format!("{prefix}{page}_{i:03}.rs"))).collect()
}

fn hundred(files: &[Value]) -> Vec<String> {
    vec![page(files), "[]".into()]
}

fn quarters(files: &[Value], edit: impl FnOnce(&mut Vec<Vec<Value>>)) -> Vec<String> {
    let mut chunks: Vec<Vec<Value>> = files.chunks(25).map(|chunk| chunk.to_vec()).collect();
    edit(&mut chunks);
    chunks.iter().map(|chunk| page(chunk)).collect()
}

fn recover(file: &mut Value) {
    file["patch"] = json!(RECOVERED);
    file["changes"] = json!(1);
}

fn recovered_quarters(files: &[Value], at: (usize, usize)) -> Vec<String> {
    quarters(files, |q| recover(&mut q[at.0][at.1]))
}

fn chunk_marker(page: usize) -> &'static str {
    match page {
        1 => "per_page=25&page=1",
        2 => "per_page=25&page=2",
        3 => "per_page=25&page=3",
        4 => "per_page=25&page=4",
        5 => "per_page=25&page=5",
        6 => "per_page=25&page=6",
        7 => "per_page=25&page=7",
        8 => "per_page=25&page=8",
        9 => "per_page=25&page=9",
        10 => "per_page=25&page=10",
        117 => "per_page=25&page=117",
        118 => "per_page=25&page=118",
        119 => "per_page=25&page=119",
        120 => "per_page=25&page=120",
        _ => panic!("no static marker for chunk page {page}"),
    }
}

fn ok_chunks(chunks: &[(usize, String)]) -> Vec<(usize, Result<String, String>)> {
    chunks.iter().map(|(page, body)| (*page, Ok(body.clone()))).collect()
}

fn files_replies(hundred: &[String], chunks: &[(usize, Result<String, String>)]) -> Vec<Reply> {
    let mut replies: Vec<Reply> = hundred.iter().map(|body| ("per_page=100&", Ok(body.clone()))).collect();
    replies.extend(chunks.iter().map(|(page, result)| (chunk_marker(*page), result.clone())));
    replies
}

fn pull_replies(hundred: &[String], chunks: &[(usize, Result<String, String>)]) -> Vec<Reply> {
    let mut replies = files_replies(hundred, chunks);
    let refs = format!(r#"{{"base":{{"sha":"{}"}},"head":{{"sha":"{}"}}}}"#, "a".repeat(40), "c".repeat(40));
    replies.push(("repos/acme/web/pulls/7", Ok(refs.clone())));
    replies.push(("repos/acme/web/pulls/7", Ok(refs)));
    replies
}

fn pull(item: &MergeRequest, replies: Vec<Reply>) -> (Vec<FileDiff>, Option<DiffRefs>, Vec<String>) {
    let ((files, refs), calls) = script(replies, || item.kind().diffs(item, None).expect("GitHub diffs"));
    (files, refs, calls)
}

fn diff(item: &MergeRequest, hundred: &[String], chunks: &[(usize, Result<String, String>)]) -> (Vec<FileDiff>, Vec<String>) {
    let (files, _, calls) = pull(item, pull_replies(hundred, chunks));
    (files, calls)
}

fn commit(
    item: &MergeRequest,
    sha: &str,
    hundred: &[String],
    chunks: &[(usize, Result<String, String>)],
    probe: Option<String>,
) -> (Vec<FileDiff>, bool, Vec<String>) {
    let mut replies = files_replies(hundred, chunks);
    replies.extend(probe.map(|probe| ("per_page=1&", Ok(probe))));
    let ((files, capped), calls) = script(replies, || github::files_of_commit(item, sha).expect("commit files"));
    (files, capped, calls)
}

fn failed_pull(item: &MergeRequest, prefix: &str) -> (Vec<FileDiff>, Option<DiffRefs>, Vec<String>) {
    let chunks: [(usize, Result<String, String>); 1] = [(1, Err("HTTP 502".into()))];
    pull(item, pull_replies(&hundred(&big_page(prefix, &[5])), &chunks))
}

fn page_of(path: &str) -> usize {
    path.rsplit("page=").next().and_then(|page| page.parse().ok()).unwrap_or(0)
}

fn paths(calls: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut chunks = Vec::new();
    for call in calls {
        let path = call.strip_prefix("api repos/acme/web/").unwrap_or(call).to_string();
        if path.contains("per_page=25&") {
            chunks.push(path);
        } else {
            if !chunks.is_empty() {
                chunks.sort_by_key(|path| page_of(path));
                out.append(&mut chunks);
            }
            out.push(path);
        }
    }
    if !chunks.is_empty() {
        chunks.sort_by_key(|path| page_of(path));
        out.append(&mut chunks);
    }
    out
}

fn call_paths(base: &str, pages: &[(usize, &[usize])], probe: bool) -> Vec<String> {
    let mut out = Vec::new();
    for &(page, quarters) in pages {
        out.push(format!("{base}?per_page=100&page={page}"));
        out.extend(quarters.iter().map(|quarter| format!("{base}?per_page=25&page={quarter}")));
    }
    out.extend(probe.then(|| format!("{base}?per_page=1&page=501")));
    out
}

fn pull_calls(pages: &[(usize, &[usize])]) -> Vec<String> {
    let mut out = vec!["pulls/7".to_string()];
    out.extend(call_paths("pulls/7/files", pages, false));
    out.push("pulls/7".into());
    out
}

#[test]
fn pages_under_or_at_limit_never_reread() {
    let _dir = Dir::new("github-patches-small");
    let big_patch = patch_bytes(400_000 - SMALL.len());
    let all = [
        small("src/plain.rs"),
        file("src/large.rs", "modified", 1, Some(&big_patch), &sha_of("src/large.rs")),
        file("assets/logo.png", "modified", 0, None, &sha_of("assets/logo.png")),
        renamed("src/old.rs", "src/new.rs"),
        file("scripts/run.sh", "modified", 0, None, &sha_of("scripts/run.sh")),
        empty_blob("empty.txt"),
        suspicious("src/unchanged.rs"),
    ];
    let (got, calls) = diff(&item(all.len() as i64), &[page(&all)], &[]);
    assert_eq!(paths(&calls), pull_calls(&[(1, &[])]));
    assert!(got.iter().all(|file| !file.missing && !file.too_large));
    assert_eq!((got[1].diff.as_str(), got[1].digest), (big_patch.as_str(), fnv1a(&big_patch)));
    assert_eq!((got[3].old_path.as_str(), got[3].new_path.as_str(), got[3].renamed_file, got[3].digest), ("src/old.rs", "src/new.rs", true, fnv1a("")));
    assert!([2, 4, 5, 6].iter().all(|&i| got[i].diff.is_empty() && got[i].digest == fnv1a("")));
    let alone = [large("src/big.rs", 400_001), empty_blob("empty.txt")];
    let (got, calls) = diff(&item(2), &[page(&alone)], &[]);
    assert_eq!(paths(&calls), pull_calls(&[(1, &[])]));
    assert!(!got[1].missing && !got[1].too_large && got[1].digest == fnv1a(""));
}

#[test]
fn large_page_recovers_selected_quarters_with_sha_paths_and_renames() {
    let _dir = Dir::new("github-patches-recover");
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let item = item(230);
    let (missing, _, _) = failed_pull(&item, "f/");
    let p1: Vec<Value> = (0..100).map(|i| small(&format!("p1/{i:03}.rs"))).collect();
    let mut p2 = big_page("p2/", &[60]);
    p2[5] = renamed("p2/old_005.rs", "p2/005.rs");
    let mut p3: Vec<Value> = (0..30).map(|i| small(&format!("p3/{i:03}.rs"))).collect();
    p3[29] = suspicious("p3/029.rs");
    p3[0] = large("p3/000.rs", 225_000);
    p3[25] = large("p3/025.rs", 225_000);
    let q2 = quarters(&p2, |q| {
        recover(&mut q[0][5]);
        q[0][20]["patch"] = json!("@@ -1 +1 @@\n-a\n+different\n");
        q[0][20]["changes"] = json!(1);
        recover(&mut q[2][10]);
    });
    let q3 = recovered_quarters(&p3, (1, 4));
    let chunks = ok_chunks(&[(5, q2[0].clone()), (7, q2[2].clone()), (10, q3[1].clone())]);
    let (got, calls) = diff(&item, &[page(&p1), page(&p2), page(&p3)], &chunks);
    assert_eq!(paths(&calls), pull_calls(&[(1, &[]), (2, &[5, 7]), (3, &[10])]));
    let want: Vec<&str> = p1.iter().chain(&p2).chain(&p3).map(|file| file["filename"].as_str().unwrap()).collect();
    assert_eq!(got.iter().map(|file| file.new_path.as_str()).collect::<Vec<_>>(), want);
    let rename = &got[105];
    assert_eq!((rename.old_path.as_str(), rename.new_path.as_str(), rename.renamed_file, rename.missing), ("p2/old_005.rs", "p2/005.rs", true, false));
    assert_eq!((rename.diff.as_str(), rename.digest), (RECOVERED, fnv1a(RECOVERED)));
    assert_eq!((got[160].diff.as_str(), got[160].missing), (RECOVERED, false));
    assert_eq!((got[229].new_path.as_str(), got[229].diff.as_str(), got[229].missing), ("p3/029.rs", RECOVERED, false));
    assert_eq!(got[225].diff, patch_bytes(225_000));
    assert_eq!(got[120].diff, patch_bytes(110_000));
    let mut store = Store::default();
    for (mark, viewed) in [(fnv1a(""), Viewed::Changed), (missing[5].digest, Viewed::Changed), (rename.digest, Viewed::Yes)] {
        store.viewed_files.insert(item.id.clone(), BTreeMap::from([(rename.id(), mark)]));
        assert_eq!(store.viewed(rename, &item), viewed);
    }
}

#[test]
fn quarter_pages_keep_unchanged_and_too_large_files_normal() {
    let _dir = Dir::new("github-patches-quarter");
    let mut special = big_page("p/", &[5]);
    special[6] = file("p/006.rs", "modified", 0, None, &sha_of("p/006.rs"));
    special[7] = renamed("p/old_007.rs", "p/007.rs");
    special[8] = file("p/008.rs", "modified", 0, None, &sha_of("p/008.rs"));
    special[9] = empty_blob("p/009.rs");
    let first = quarters(&special, |_| {})[0].clone();
    let (got, calls) = diff(&item(100), &hundred(&special), &ok_chunks(&[(1, first)]));
    assert_eq!(paths(&calls), pull_calls(&[(1, &[1]), (2, &[])]));
    assert!((5..10).all(|i| !got[i].missing && !got[i].too_large && got[i].diff.is_empty() && got[i].digest == fnv1a("")));
    assert_eq!((got[7].old_path.as_str(), got[7].renamed_file), ("p/old_007.rs", true));
    let p = big_page("p/", &[5]);
    let q = quarters(&p, |q| q[0][5]["changes"] = json!(5));
    let (got, calls) = diff(&item(100), &hundred(&p), &ok_chunks(&[(1, q[0].clone())]));
    assert_eq!(paths(&calls), pull_calls(&[(1, &[1]), (2, &[])]));
    assert!(got[5].too_large && !got[5].missing && got[5].diff.is_empty() && got[5].digest == fnv1a(""));
}

#[test]
fn retry_failures_and_identity_mismatches_mark_only_their_chunk() {
    let _dir = Dir::new("github-patches-failures");
    let cases: [(&str, Option<(&str, Value)>); 4] = [
        ("failed", None),
        ("name", Some(("filename", json!("p/moved.rs")))),
        ("sha", Some(("sha", json!("f".repeat(40))))),
        ("dropped", Some(("", Value::Null))),
    ];
    for (name, change) in cases {
        let mut p = big_page("p/", &[5, 30]);
        p[5] = renamed("p/old_005.rs", "p/005.rs");
        p[6] = empty_blob("p/006.rs");
        let mut chunks: Vec<Vec<Value>> = p.chunks(25).map(|chunk| chunk.to_vec()).collect();
        let bad = match change {
            None => Err("HTTP 502".into()),
            Some(("", _)) => {
                chunks[0].remove(5);
                Ok(page(&chunks[0]))
            }
            Some((field, value)) => {
                chunks[0][5][field] = value;
                recover(&mut chunks[0][5]);
                Ok(page(&chunks[0]))
            }
        };
        recover(&mut chunks[1][5]);
        let replies: [(usize, Result<String, String>); 2] = [(1, bad), (2, Ok(page(&chunks[1])))];
        let (got, _, calls) = pull(&item(100), pull_replies(&hundred(&p), &replies));
        assert_eq!(paths(&calls), pull_calls(&[(1, &[1, 2]), (2, &[])]), "{name}");
        let missing = &got[5];
        assert!(missing.missing && missing.diff.is_empty() && missing.old_path == "p/old_005.rs", "{name}");
        assert_ne!(missing.digest, fnv1a(""), "{name}");
        assert_ne!(missing.digest, 0, "{name}");
        assert!(!got[6].missing && !got[6].too_large && got[6].diff.is_empty() && got[6].digest == fnv1a(""), "{name}");
        assert_eq!((got[30].diff.as_str(), got[30].digest, got[30].missing), (RECOVERED, fnv1a(RECOVERED), false), "{name}");
        assert!(!got[20].missing && got[20].diff == patch_bytes(110_000), "{name}");
        let want: Vec<&str> = p.iter().map(|file| file["filename"].as_str().unwrap()).collect();
        assert_eq!(got.iter().map(|file| file.new_path.as_str()).collect::<Vec<_>>(), want, "{name}");
    }
}

#[test]
fn oversized_quarter_marks_only_its_candidates_missing_and_neighbor_recovers() {
    let _dir = Dir::new("github-patches-oversized");
    let mut p = big_page("p/", &[5, 30, 40]);
    p[6] = empty_blob("p/006.rs");
    p[7] = large("p/007.rs", 410_000);
    let q = quarters(&p, |q| q[1][15]["changes"] = json!(5));
    let chunks = ok_chunks(&[(1, q[0].clone()), (2, q[1].clone())]);
    let (got, calls) = diff(&item(100), &hundred(&p), &chunks);
    assert_eq!(paths(&calls), pull_calls(&[(1, &[1, 2]), (2, &[])]));
    let missing = &got[5];
    assert!(missing.missing && missing.diff.is_empty() && missing.digest != fnv1a("") && missing.digest != 0);
    assert!(!got[6].missing && got[6].digest == fnv1a(""));
    assert!(!got[30].missing && !got[30].too_large && got[30].diff.is_empty() && got[30].digest == fnv1a(""));
    assert!(got[40].too_large && !got[40].missing && got[40].diff.is_empty() && got[40].digest == fnv1a("") && got[40].digest != missing.digest);
    assert_eq!(got[7].diff, patch_bytes(410_000));
    assert!(!got[7].missing && got[26].diff == SMALL);
}

#[test]
fn late_short_page_requests_only_the_candidate_chunk() {
    let _dir = Dir::new("github-patches-late");
    let mut p: Vec<Value> = (0..30).map(|i| small(&format!("late/{i:03}.rs"))).collect();
    p[29] = suspicious("late/029.rs");
    p[0] = large("late/000.rs", 225_000);
    p[25] = large("late/025.rs", 225_000);
    let q = recovered_quarters(&p, (1, 4));
    let (got, calls) = diff(&item(30), &[page(&p)], &ok_chunks(&[(2, q[1].clone())]));
    assert_eq!(paths(&calls), pull_calls(&[(1, &[2])]));
    assert_eq!(got.len(), 30);
    assert_eq!((got[29].new_path.as_str(), got[29].diff.as_str(), got[29].missing), ("late/029.rs", RECOVERED, false));
    assert_eq!(got[0].diff, patch_bytes(225_000));
}

#[test]
fn cache_guards() {
    let dir = Dir::new("github-patches-cache");
    let item = item(100);
    let (files, refs, _) = failed_pull(&item, "p/");
    assert!(files[5].missing);
    let mut cache = CommitCache::default();
    cache.put("missing", &files, false);
    assert!(cache.get("missing").is_none());
    cache.put("normal", &files[..1], false);
    assert!(cache.get("normal").is_some());
    assert_eq!(cache::VERSION, 2);
    let refs = refs.expect("refs");
    let disk = dir.disk();
    disk.write_detail(&item.id, item.updated_at, &files, Some(&refs), &[]);
    assert!(disk.read_files(&item, &refs, 3000).is_none());
    let (normal_files, _) = diff(&item, &hundred(&big_page("n/", &[])), &[]);
    disk.write_detail(&item.id, item.updated_at, &normal_files, Some(&refs), &[]);
    assert_eq!(disk.read_files(&item, &refs, 3000), Some(normal_files));
}

#[test]
fn commit_files_recover_selected_quarters() {
    let _dir = Dir::new("github-patches-commit-recover");
    let sha = "f".repeat(40);
    let p = big_page("c/", &[5, 60]);
    let q = quarters(&p, |q| {
        recover(&mut q[0][5]);
        recover(&mut q[2][10]);
    });
    let chunks: [(usize, Result<String, String>); 2] = [(1, Ok(format!(r#"{{"files":{}}}"#, q[0]))), (3, Ok(format!(r#"{{"files":{}}}"#, q[2])))];
    let h = [commit_page(&p), commit_page(&[])];
    let (files, capped, calls) = commit(&item(100), &sha, &h, &chunks, None);
    assert!(!capped && files.len() == 100);
    assert_eq!((files[5].diff.as_str(), files[5].missing), (RECOVERED, false));
    assert_eq!((files[60].diff.as_str(), files[60].missing), (RECOVERED, false));
    assert_eq!(files[20].diff, patch_bytes(110_000));
    assert_eq!(files[70].diff, patch_bytes(110_000));
    assert_eq!(paths(&calls), call_paths(&format!("commits/{sha}"), &[(1, &[1, 3]), (2, &[])], false));
}

#[test]
fn commit_files_failed_chunk_marks_only_its_candidates() {
    let _dir = Dir::new("github-patches-commit-failure");
    let sha = "d".repeat(40);
    let cases: [(&str, Option<(&str, Value)>); 2] = [("failed", None), ("name", Some(("filename", json!("c/moved.rs"))))];
    for (name, change) in cases {
        let mut p = big_page("c/", &[5, 30]);
        p[5] = renamed("c/old_005.rs", "c/005.rs");
        let mut chunks: Vec<Vec<Value>> = p.chunks(25).map(|chunk| chunk.to_vec()).collect();
        let bad = match change {
            None => Err("HTTP 502".into()),
            Some((field, value)) => {
                chunks[0][5][field] = value;
                recover(&mut chunks[0][5]);
                Ok(format!(r#"{{"files":{}}}"#, page(&chunks[0])))
            }
        };
        recover(&mut chunks[1][5]);
        let replies: [(usize, Result<String, String>); 2] = [(1, bad), (2, Ok(format!(r#"{{"files":{}}}"#, page(&chunks[1]))))];
        let h = [commit_page(&p), commit_page(&[])];
        let (files, capped, calls) = commit(&item(100), &sha, &h, &replies, None);
        assert!(!capped && files.len() == 100, "{name}");
        assert!(files[5].missing && files[5].diff.is_empty(), "{name}");
        assert_eq!((files[30].diff.as_str(), files[30].missing), (RECOVERED, false), "{name}");
        assert_eq!(paths(&calls), call_paths(&format!("commits/{sha}"), &[(1, &[1, 2]), (2, &[])], false), "{name}");
    }
}

#[test]
fn commit_files_stop_at_500_and_probe() {
    let _dir = Dir::new("github-patches-commit-cap");
    let sha = "e".repeat(40);
    let item = item(500);
    let h: Vec<String> = (0..5).map(|page| commit_page(&small_files("c/", page))).collect();
    for (probe, capped) in [(Some(commit_page(&[small("c/extra.rs")])), true), (Some(commit_page(&[])), false)] {
        let (files, got_capped, calls) = commit(&item, &sha, &h, &[], probe);
        assert_eq!((files.len(), got_capped), (500, capped));
        assert_eq!(paths(&calls), call_paths(&format!("commits/{sha}"), &[(1, &[]), (2, &[]), (3, &[]), (4, &[]), (5, &[])], true));
    }
}

#[test]
fn pull_files_stop_at_3000_and_recover_within_cap() {
    let _dir = Dir::new("github-patches-3000");
    let item = item(3000);
    let mut hundred: Vec<String> = (0..29).map(|p| page(&small_files("a/", p))).collect();
    let p30 = big_page("z/", &[5]);
    hundred.push(page(&p30));
    let q = recovered_quarters(&p30, (0, 5));
    let (got, calls) = diff(&item, &hundred, &ok_chunks(&[(117, q[0].clone())]));
    assert_eq!(got.len(), 3000);
    assert_eq!((got[2905].new_path.as_str(), got[2905].diff.as_str(), got[2905].missing), ("z/005.rs", RECOVERED, false));
    assert_eq!(got[2999].new_path, "z/099.rs");
    let mut expected = vec!["pulls/7".to_string()];
    for page in 1..=30 {
        expected.push(format!("pulls/7/files?per_page=100&page={page}"));
        if page == 30 {
            expected.push("pulls/7/files?per_page=25&page=117".into());
        }
    }
    expected.push("pulls/7".into());
    assert_eq!(paths(&calls), expected);
}
