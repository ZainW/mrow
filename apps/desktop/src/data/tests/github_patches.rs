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

fn five_marker(page: usize) -> &'static str {
    match page {
        1 => "per_page=5&page=1",
        2 => "per_page=5&page=2",
        3 => "per_page=5&page=3",
        4 => "per_page=5&page=4",
        5 => "per_page=5&page=5",
        6 => "per_page=5&page=6",
        7 => "per_page=5&page=7",
        8 => "per_page=5&page=8",
        9 => "per_page=5&page=9",
        10 => "per_page=5&page=10",
        11 => "per_page=5&page=11",
        12 => "per_page=5&page=12",
        13 => "per_page=5&page=13",
        14 => "per_page=5&page=14",
        15 => "per_page=5&page=15",
        16 => "per_page=5&page=16",
        17 => "per_page=5&page=17",
        18 => "per_page=5&page=18",
        19 => "per_page=5&page=19",
        20 => "per_page=5&page=20",
        25 => "per_page=5&page=25",
        26 => "per_page=5&page=26",
        _ => panic!("no static marker for 5-file page {page}"),
    }
}

fn ok_chunks(chunks: &[(usize, String)]) -> Vec<(usize, Result<String, String>)> {
    chunks.iter().map(|(page, body)| (*page, Ok(body.clone()))).collect()
}

fn sorted_replies(mut replies: Vec<Reply>) -> Vec<Reply> {
    replies.sort_by_key(|(marker, _)| std::cmp::Reverse(marker.len()));
    replies
}

fn files_replies(hundred: &[String], chunks: &[(usize, Result<String, String>)]) -> Vec<Reply> {
    let mut replies: Vec<Reply> = hundred.iter().map(|body| ("per_page=100&", Ok(body.clone()))).collect();
    replies.extend(chunks.iter().map(|(page, result)| (chunk_marker(*page), result.clone())));
    sorted_replies(replies)
}

fn pull_replies_with(hundred: &[String], chunks: &[(usize, Result<String, String>)], fives: &[(usize, Result<String, String>)]) -> Vec<Reply> {
    let mut replies = files_replies(hundred, chunks);
    replies.extend(fives.iter().map(|(page, result)| (five_marker(*page), result.clone())));
    let mut replies = sorted_replies(replies);
    let refs = format!(r#"{{"base":{{"sha":"{}"}},"head":{{"sha":"{}"}}}}"#, "a".repeat(40), "c".repeat(40));
    replies.push(("repos/acme/web/pulls/7", Ok(refs.clone())));
    replies.push(("repos/acme/web/pulls/7", Ok(refs)));
    replies
}

fn pull_replies(hundred: &[String], chunks: &[(usize, Result<String, String>)]) -> Vec<Reply> {
    pull_replies_with(hundred, chunks, &[])
}

fn pull(item: &MergeRequest, replies: Vec<Reply>) -> (Vec<FileDiff>, Option<DiffRefs>, Vec<String>) {
    let ((files, refs), calls) = script(replies, || item.kind().diffs(item, None).expect("GitHub diffs"));
    (files, refs, calls)
}

fn diff(item: &MergeRequest, hundred: &[String], chunks: &[(usize, Result<String, String>)]) -> (Vec<FileDiff>, Vec<String>) {
    let (files, _, calls) = pull(item, pull_replies(hundred, chunks));
    (files, calls)
}

fn diff5(
    item: &MergeRequest,
    hundred: &[String],
    chunks: &[(usize, Result<String, String>)],
    fives: &[(usize, Result<String, String>)],
) -> (Vec<FileDiff>, Vec<String>) {
    let (files, _, calls) = pull(item, pull_replies_with(hundred, chunks, fives));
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

fn missing_version(item: &MergeRequest, base: &str, head: &str, edit: impl FnOnce(&mut Value)) -> (FileDiff, DiffRefs) {
    let mut files = big_page("p/", &[5]);
    edit(&mut files[5]);
    let chunks: [(usize, Result<String, String>); 1] = [(1, Err("HTTP 502".into()))];
    let mut replies = files_replies(&hundred(&files), &chunks);
    let refs = format!(r#"{{"base":{{"sha":"{base}"}},"head":{{"sha":"{head}"}}}}"#);
    replies.extend([("repos/acme/web/pulls/7", Ok(refs.clone())), ("repos/acme/web/pulls/7", Ok(refs))]);
    let ((got, refs), _) = script(replies, || item.kind().diffs(item, None).expect("GitHub diffs"));
    assert!(got[5].missing && got[5].diff.is_empty(), "a failed retry marks only the candidate missing");
    (got[5].clone(), refs.expect("refs"))
}

fn rename_edit(f: &mut Value) {
    f["filename"] = json!("p/new.rs");
    f["previous_filename"] = json!("p/old.rs");
    f["status"] = json!("renamed");
}

fn page_of(path: &str) -> usize {
    path.rsplit("page=").next().and_then(|page| page.parse().ok()).unwrap_or(0)
}

fn retry_key(path: &str) -> (usize, usize, usize) {
    let page = page_of(path);
    if path.contains("per_page=25&") { (page, 0, page) } else { ((page - 1) / 5 + 1, 1, page) }
}

fn paths(calls: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut chunks = Vec::new();
    for call in calls {
        let path = call.strip_prefix("api repos/acme/web/").unwrap_or(call).to_string();
        if path.contains("per_page=25&") || path.contains("per_page=5&") {
            chunks.push(path);
        } else {
            if !chunks.is_empty() {
                chunks.sort_by_key(|path| retry_key(path));
                out.append(&mut chunks);
            }
            out.push(path);
        }
    }
    if !chunks.is_empty() {
        chunks.sort_by_key(|path| retry_key(path));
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

fn call_paths_5(base: &str, pages: &[(usize, &[usize], &[usize])], probe: bool) -> Vec<String> {
    let mut out = Vec::new();
    for &(page, chunks, fives) in pages {
        out.push(format!("{base}?per_page=100&page={page}"));
        let mut retries: Vec<String> = chunks
            .iter()
            .map(|page| format!("{base}?per_page=25&page={page}"))
            .chain(fives.iter().map(|page| format!("{base}?per_page=5&page={page}")))
            .collect();
        retries.sort_by_key(|path| retry_key(path));
        out.extend(retries);
    }
    out.extend(probe.then(|| format!("{base}?per_page=1&page=501")));
    out
}

fn pull_calls_5(pages: &[(usize, &[usize], &[usize])]) -> Vec<String> {
    let mut out = vec!["pulls/7".to_string()];
    out.extend(call_paths_5("pulls/7/files", pages, false));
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
    let fives: [(usize, Result<String, String>); 1] = [(2, Ok(page(&p[5..10])))];
    let (got, calls) = diff5(&item(100), &hundred(&p), &chunks, &fives);
    assert_eq!(paths(&calls), pull_calls_5(&[(1, &[1, 2], &[2]), (2, &[], &[])]));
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
fn dense_quarter_confirms_rename_binary_and_mode_with_five_file_retries() {
    let _dir = Dir::new("github-patches-dense");
    let patch = patch_bytes(19_000);
    let files: Vec<Value> = (0..25)
        .map(|i| match i {
            2 => renamed("d/old.rs", "d/new.rs"),
            12 => file("d/logo.png", "modified", 0, None, &sha_of("d/logo.png")),
            22 => file("d/run.sh", "modified", 0, None, &sha_of("d/run.sh")),
            _ => file(&format!("d/{i}.rs"), "modified", 300, Some(&patch), &sha_of(&format!("d/{i}"))),
        })
        .collect();
    let mut first_group = files[..5].to_vec();
    first_group[0]["patch"] = json!("@@ -1 +1 @@\n+different\n");
    let chunks: [(usize, Result<String, String>); 1] = [(1, Ok(page(&files)))];
    let fives: [(usize, Result<String, String>); 3] = [(1, Ok(page(&first_group))), (3, Ok(page(&files[10..15]))), (5, Ok(page(&files[20..25])))];
    let (got, _, calls) = pull(&item(25), pull_replies_with(&[page(&files)], &chunks, &fives));
    assert_eq!(paths(&calls), pull_calls_5(&[(1, &[1], &[1, 3, 5])]));
    for i in [2, 12, 22] {
        assert!(!got[i].missing && !got[i].too_large && got[i].diff.is_empty() && got[i].digest == fnv1a(""));
    }
    assert_eq!((got[2].old_path.as_str(), got[2].new_path.as_str(), got[2].renamed_file), ("d/old.rs", "d/new.rs", true));
    for i in (0..25).filter(|i| ![2, 12, 22].contains(i)) {
        assert_eq!(got[i].diff, patch, "{i}");
    }
}

#[test]
fn emptied_files_with_empty_sha_recover_but_added_empty_is_exempt() {
    let _dir = Dir::new("github-patches-emptied");
    let deletion = |f: &mut Value| {
        f["changes"] = json!(80);
        f["patch"] = json!("@@ -1,80 +0,0 @@\n-x\n");
    };
    let mut files = big_page("e/", &[]);
    files[7] = file("e/emptied.rs", "modified", 0, None, EMPTY_SHA);
    files[32] = file("e/emptied2.rs", "changed", 0, None, EMPTY_SHA);
    let mut ren = renamed("e/old.rs", "e/renamed.rs");
    ren["sha"] = json!(EMPTY_SHA);
    files[57] = ren;
    files[82] = empty_blob("e/added.rs");
    let mut c0 = files[..25].to_vec();
    deletion(&mut c0[7]);
    let mut c1 = files[25..50].to_vec();
    deletion(&mut c1[7]);
    let mut c2 = files[50..75].to_vec();
    deletion(&mut c2[7]);
    let chunks: [(usize, Result<String, String>); 3] = [(1, Ok(page(&c0))), (2, Ok(page(&c1))), (3, Ok(page(&c2)))];
    let (got, calls) = diff5(&item(100), &hundred(&files), &chunks, &[]);
    assert_eq!(paths(&calls), pull_calls(&[(1, &[1, 2, 3]), (2, &[])]));
    for i in [7, 32, 57] {
        assert_eq!((got[i].diff.as_str(), got[i].missing, got[i].too_large), ("@@ -1,80 +0,0 @@\n-x\n", false, false));
    }
    assert_eq!((got[57].old_path.as_str(), got[57].new_path.as_str(), got[57].renamed_file), ("e/old.rs", "e/renamed.rs", true));
    assert!(got[82].new_file && !got[82].missing && !got[82].too_large && got[82].diff.is_empty() && got[82].digest == fnv1a(""));
    assert_eq!(got[20].diff, patch_bytes(110_000));
}

#[test]
fn dense_page_stops_after_all_five_groups_still_suspicious() {
    let _dir = Dir::new("github-patches-worst");
    let big = patch_bytes(400_001);
    let files: Vec<Value> = (0..100)
        .map(|i| {
            let path = format!("w/{i:03}.rs");
            match i % 5 {
                0 => suspicious(&path),
                1 => file(&path, "modified", 1, Some(&big), &sha_of(&path)),
                _ => small(&path),
            }
        })
        .collect();
    let chunks: Vec<(usize, Result<String, String>)> = (1..=4).map(|p| (p, Ok(page(&files[(p - 1) * 25..p * 25])))).collect();
    let fives: Vec<(usize, Result<String, String>)> = (1..=20).map(|p| (p, Ok(page(&files[(p - 1) * 5..p * 5])))).collect();
    let (got, calls) = diff5(&item(100), &hundred(&files), &chunks, &fives);
    let groups: Vec<usize> = (1..=20).collect();
    assert_eq!(paths(&calls), pull_calls_5(&[(1, &[1, 2, 3, 4], &groups), (2, &[], &[])]));
    assert_eq!(calls.iter().filter(|call| call.contains("per_page=25&")).count(), 4);
    assert_eq!(calls.iter().filter(|call| call.contains("per_page=5&")).count(), 20);
    assert_eq!(got.len(), 100);
    for (i, file) in got.iter().enumerate() {
        match i % 5 {
            0 => assert!(file.missing && file.diff.is_empty() && file.digest != fnv1a("") && file.digest != 0, "{i}"),
            1 => assert!(!file.missing && !file.too_large && file.diff == big, "{i}"),
            _ => assert!(!file.missing && !file.too_large && file.diff == SMALL, "{i}"),
        }
    }
}

#[test]
fn five_file_retry_failures_and_mismatches_isolate_their_group() {
    let _dir = Dir::new("github-patches-five-failures");
    let big = patch_bytes(400_001);
    let other_big = patch_bytes(400_002);
    let files: Vec<Value> = (0..25)
        .map(|i| {
            let path = format!("m/{i:03}.rs");
            match i {
                0 => file(&path, "modified", 1, Some(&big), &sha_of(&path)),
                1 | 7 | 12 => suspicious(&path),
                _ => small(&path),
            }
        })
        .collect();
    let mut chunk = files.clone();
    chunk[0]["patch"] = json!(other_big);
    let cases: [(&str, Option<(&str, Value)>); 4] = [
        ("failed", None),
        ("name", Some(("filename", json!("m/moved.rs")))),
        ("sha", Some(("sha", json!("f".repeat(40))))),
        ("dropped", Some(("", Value::Null))),
    ];
    for (name, change) in cases {
        let mut group0 = files[..5].to_vec();
        let bad = match change {
            None => Err("HTTP 502".into()),
            Some(("", _)) => {
                group0.remove(1);
                Ok(page(&group0))
            }
            Some((field, value)) => {
                group0[1][field] = value;
                recover(&mut group0[1]);
                Ok(page(&group0))
            }
        };
        let mut group1 = files[5..10].to_vec();
        recover(&mut group1[2]);
        group1[0]["patch"] = json!("@@ -1 +1 @@\n+retry\n");
        let mut group2 = files[10..15].to_vec();
        recover(&mut group2[2]);
        let chunks: [(usize, Result<String, String>); 1] = [(1, Ok(page(&chunk)))];
        let fives: [(usize, Result<String, String>); 3] = [(1, bad), (2, Ok(page(&group1))), (3, Ok(page(&group2)))];
        let (got, _, calls) = pull(&item(25), pull_replies_with(&[page(&files)], &chunks, &fives));
        assert_eq!(paths(&calls), pull_calls_5(&[(1, &[1], &[1, 2, 3])]), "{name}");
        let missing = &got[1];
        assert!(missing.missing && missing.diff.is_empty() && missing.old_path == "m/001.rs", "{name}");
        assert_ne!(missing.digest, fnv1a(""), "{name}");
        assert_ne!(missing.digest, 0, "{name}");
        assert_eq!(got[0].diff, big, "{name}");
        assert_eq!(got[5].diff, SMALL, "{name}");
        assert_eq!((got[7].diff.as_str(), got[7].missing), (RECOVERED, false), "{name}");
        assert_eq!((got[12].diff.as_str(), got[12].missing), (RECOVERED, false), "{name}");
        assert!(!got[2].missing && !got[13].missing, "{name}");
    }
}

#[test]
fn short_last_page_uses_short_five_file_groups_and_page_offsets() {
    let _dir = Dir::new("github-patches-short-five");
    let big = patch_bytes(400_001);
    let p1 = small_files("a/", 0);
    let mut p2: Vec<Value> = (0..27).map(|i| small(&format!("s/{i:03}.rs"))).collect();
    p2[0] = large("s/000.rs", 400_001);
    p2[24] = suspicious("s/024.rs");
    p2[25] = large("s/025.rs", 400_001);
    p2[26] = suspicious("s/026.rs");
    let mut recovered = p2[25..27].to_vec();
    recover(&mut recovered[1]);
    let chunks: [(usize, Result<String, String>); 2] = [(5, Ok(page(&p2[..25]))), (6, Ok(page(&p2[25..])))];
    let fives: [(usize, Result<String, String>); 2] = [(25, Ok(page(&p2[20..25]))), (26, Ok(page(&recovered)))];
    let (got, calls) = diff5(&item(127), &[page(&p1), page(&p2)], &chunks, &fives);
    assert_eq!(paths(&calls), pull_calls_5(&[(1, &[], &[]), (2, &[5, 6], &[25, 26])]));
    assert_eq!(got.len(), 127);
    assert_eq!(got[100].diff, big);
    assert_eq!(got[125].diff, big);
    assert!((101..124).all(|i| got[i].diff == SMALL && !got[i].missing));
    assert_eq!((got[124].new_path.as_str(), got[124].missing, got[124].too_large, got[124].diff.as_str()), ("s/024.rs", false, false, ""));
    assert_eq!(got[124].digest, fnv1a(""));
    assert_eq!((got[126].new_path.as_str(), got[126].diff.as_str(), got[126].missing), ("s/026.rs", RECOVERED, false));
    assert_eq!(got[126].digest, fnv1a(RECOVERED));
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

#[test]
fn landing_missing_files_keeps_real_file_and_guards() {
    let _dir = Dir::new("github-patches-land");
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let item = item(100);
    let base = "a".repeat(40);
    let head = "c".repeat(40);
    let refs = DiffRefs { base_sha: base.clone(), start_sha: base.clone(), head_sha: head.clone() };
    let (good, _, _) = pull(&item, pull_replies(&hundred(&[small("p/005.rs")]), &[]));
    let good = good.into_iter().next().expect("one good file");
    let (same, _) = missing_version(&item, &base, &head, |_| {});
    let (status, _) = missing_version(&item, &base, &head, |f| f["status"] = json!("added"));
    let (rename, _) = missing_version(&item, &base, &head, rename_edit);
    let empty = DiffRefs { base_sha: String::new(), start_sha: String::new(), head_sha: String::new() };
    let cases: [(&str, FileDiff, Option<DiffRefs>, bool); 7] = [
        ("keep", same.clone(), Some(refs.clone()), true),
        ("status", status, Some(refs.clone()), false),
        ("rename", rename, Some(refs.clone()), false),
        ("head", same.clone(), Some(DiffRefs { base_sha: base.clone(), start_sha: base.clone(), head_sha: "d".repeat(40) }), false),
        ("base", same.clone(), Some(DiffRefs { base_sha: "b".repeat(40), start_sha: "b".repeat(40), head_sha: head.clone() }), false),
        ("unknown", same.clone(), None, false),
        ("empty", same, Some(empty), false),
    ];
    for (name, missing, next, keep) in cases {
        let mut store = Store::default();
        store.bg.inert = true;
        store.land_diffs(&item.id, Ok((vec![good.clone()], Some(refs.clone()))));
        store.poll(0.0);
        store.set_viewed(true, &good, &item);
        store.land_diffs(&item.id, Ok((vec![missing], next)));
        store.poll(0.0);
        let shown = store.diffs.get(&item.id).and_then(|d| d.value()).expect("shown files");
        if keep {
            assert_eq!(shown[0], good, "{name}: real file, id and status stay");
            assert_eq!(store.viewed(&shown[0], &item), Viewed::Yes, "{name}: Viewed stays");
            assert_eq!(store.viewed_count(shown, &item), 1, "{name}: count stays");
        } else {
            assert!(shown[0].missing, "{name}: missing lands");
            assert_ne!(store.viewed(&shown[0], &item), Viewed::Yes, "{name}: Viewed does not stay");
            assert_eq!(store.viewed_count(shown, &item), 0, "{name}: count does not stay");
        }
    }
}

#[test]
fn missing_versions_keep_viewed_identity() {
    let _dir = Dir::new("github-patches-missing");
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let item = item(100);
    let (base, base2, head) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    let (first, refs) = missing_version(&item, &base, &head, |_| {});
    let mut store = Store::default();
    store.bg.inert = true;
    store.diff_refs.insert(item.id.clone(), refs);
    store.set_viewed(true, &first, &item);
    assert_eq!(store.viewed(&first, &item), Viewed::Yes);
    assert_eq!(store.viewed_count(&[first.clone()], &item), 1);
    let cases: [(&str, fn(&mut Value), &str, &str, bool, bool); 7] = [
        ("same", |_| {}, base.as_str(), head.as_str(), true, false),
        ("base", |_| {}, base2.as_str(), head.as_str(), false, false),
        ("blob", |f| f["sha"] = json!("1".repeat(40)), base.as_str(), head.as_str(), false, false),
        ("no sha", |f| f["sha"] = Value::Null, base.as_str(), head.as_str(), false, true),
        ("empty sha", |f| f["sha"] = json!(""), base.as_str(), head.as_str(), false, true),
        ("status", |f| f["status"] = json!("added"), base.as_str(), head.as_str(), false, false),
        ("rename", rename_edit, base.as_str(), head.as_str(), false, false),
    ];
    for (name, edit, b, h, same, remark) in cases {
        let (file, refs) = missing_version(&item, b, h, edit);
        store.diff_refs.insert(item.id.clone(), refs);
        assert_eq!(store.viewed(&file, &item) == Viewed::Yes, same, "{name}");
        assert_eq!(store.viewed_count(&[file.clone()], &item), usize::from(same), "{name}");
        if remark {
            store.set_viewed(true, &file, &item);
            assert_ne!(store.viewed(&file, &item), Viewed::Yes, "{name}: marked");
            assert_eq!(store.viewed_count(&[file.clone()], &item), 0, "{name}: marked count");
        }
    }
}

#[test]
fn refresh_keeps_only_unambiguous_changes() {
    let _dir = Dir::new("github-patches-unambiguous");
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let item = item(100);
    let (base, head) = ("a".repeat(40), "c".repeat(40));
    let refs = DiffRefs { base_sha: base.clone(), start_sha: base.clone(), head_sha: head.clone() };
    let (miss, _) = missing_version(&item, &base, &head, |_| {});
    let (good, _, _) = pull(&item, pull_replies(&hundred(&[small("p/005.rs")]), &[]));
    let good = good[0].clone();
    let blank = FileDiff { diff: String::new(), ..good.clone() }.prepared();
    let other = FileDiff { diff: RECOVERED.into(), ..good.clone() }.prepared();
    let too_large = FileDiff { diff: String::new(), too_large: true, ..good.clone() }.prepared();
    let renamed = FileDiff { renamed_file: true, ..good.clone() }.prepared();
    let miss_renamed = FileDiff { renamed_file: true, ..miss.clone() }.prepared();
    let land = |held: Vec<FileDiff>, got: Vec<FileDiff>| {
        let mut store = Store::default();
        store.bg.inert = true;
        store.land_diffs(&item.id, Ok((held, Some(refs.clone()))));
        store.poll(0.0);
        store.land_diffs(&item.id, Ok((got, Some(refs.clone()))));
        store.poll(0.0);
        store.diffs.get(&item.id).and_then(|d| d.value()).expect("shown files").to_vec()
    };
    assert_eq!(land(vec![blank], vec![miss.clone()]), vec![miss.clone()], "blank held does not replace missing");
    assert_eq!(land(vec![too_large.clone()], vec![miss.clone()]), vec![too_large], "too_large held replaces missing");
    assert_eq!(land(vec![good.clone(), other], vec![miss.clone()]), vec![miss.clone()], "duplicate held is ambiguous");
    assert_eq!(land(vec![good.clone(), miss.clone()], vec![miss.clone()]), vec![miss.clone()], "held nonmissing and missing duplicate is ambiguous");
    assert_eq!(
        land(vec![good.clone()], vec![miss.clone(), good.clone()]),
        vec![miss.clone(), good.clone()],
        "incoming nonmissing and missing duplicate is ambiguous"
    );
    assert_eq!(land(vec![good.clone()], vec![miss.clone(), miss.clone()]), vec![miss.clone(), miss.clone()], "incoming duplicate is ambiguous");
    assert_eq!(land(vec![renamed.clone()], vec![miss.clone()]), vec![miss.clone()], "different status does not match");
    assert_eq!(land(vec![good.clone(), renamed], vec![miss.clone()]), vec![good.clone()], "different status does not make a duplicate");
    assert_eq!(land(vec![good.clone()], vec![miss.clone(), miss_renamed.clone()]), vec![good, miss_renamed], "different status does not interfere");
}
