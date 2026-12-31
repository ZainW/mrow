use std::path::PathBuf;
use std::sync::Barrier;
use std::time::UNIX_EPOCH;

use serde_json::Value;

use super::saved::Dir;
use crate::data::cache::{self, MAX_DETAIL_FILE};
use crate::data::cli::{REPLIES, TAPE};
use crate::data::forge::Forge;
use crate::data::models::{DiffRefs, FileDiff, MergeRequest, fnv1a};

const AT: &str = "2026-01-03T01:00:00Z";
const GID: &str = "gid://gitlab/MergeRequest/7";
const PR: &str = "PR_kwDOAbCdEf";
const IDS: [(&str, Forge); 3] = [(GID, Forge::Gitlab), (PR, Forge::Github), ("MDExOlB1bGxSZXF1ZXN0NDI=", Forge::Github)];

type Reply = Result<String, String>;

struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        *TAPE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        REPLIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn ok(reply: impl Into<String>) -> Reply {
    Ok(reply.into())
}

fn item(forge: Forge, id: &str, file_count: i64) -> MergeRequest {
    let mut item = super::each_forge::parsed(forge, id, AT);
    assert_eq!(item.iid, "7", "parsed helper keeps the scripted iid");
    item.file_count = file_count;
    item
}

fn changed(mut item: MergeRequest) -> MergeRequest {
    item.updated_at += chrono::Duration::minutes(5);
    item
}

fn sha(c: char) -> String {
    c.to_string().repeat(40)
}

fn live(forge: Forge) -> DiffRefs {
    let base = sha('a');
    DiffRefs { base_sha: base.clone(), start_sha: if forge == Forge::Github { base } else { sha('b') }, head_sha: sha('c') }
}

fn moved(forge: Forge, refs: &DiffRefs, base: Option<char>, start: Option<char>, head: Option<char>) -> DiffRefs {
    let base_sha = base.map(sha).unwrap_or_else(|| refs.base_sha.clone());
    DiffRefs {
        start_sha: start.map(sha).unwrap_or_else(|| if forge == Forge::Github { base_sha.clone() } else { refs.start_sha.clone() }),
        base_sha,
        head_sha: head.map(sha).unwrap_or_else(|| refs.head_sha.clone()),
    }
}

fn refs_json(forge: Forge, refs: &DiffRefs) -> String {
    if forge == Forge::Gitlab {
        format!(r#"{{"diff_refs":{{"base_sha":"{}","start_sha":"{}","head_sha":"{}"}}}}"#, refs.base_sha, refs.start_sha, refs.head_sha)
    } else {
        format!(r#"{{"base":{{"sha":"{}"}},"head":{{"sha":"{}"}}}}"#, refs.base_sha, refs.head_sha)
    }
}

fn mixed(forge: Forge) -> String {
    if forge == Forge::Gitlab {
        r#"[{"old_path":"old.rs","new_path":"new.rs","diff":"@@ -1 +1 @@\n-old\n+new\n","new_file":false,"renamed_file":true,"deleted_file":false,"too_large":false,"collapsed":true,"generated_file":true},{"old_path":"blob.bin","new_path":"blob.bin","diff":"","new_file":false,"renamed_file":false,"deleted_file":true,"too_large":true,"collapsed":false,"generated_file":false}]"#
            .into()
    } else {
        r#"[{"filename":"new.rs","previous_filename":"old.rs","status":"renamed","changes":1,"patch":"@@ -1 +1 @@\n-old\n+new\n"},{"filename":"blob.bin","status":"modified","changes":3,"patch":null}]"#
            .into()
    }
}

fn json_files(forge: Forge, count: usize, prefix: &str) -> String {
    let one = |path: String| {
        if forge == Forge::Gitlab {
            format!(r#"{{"old_path":"{path}","new_path":"{path}","diff":"@@ -1 +1 @@\n-a\n+b\n","new_file":false,"renamed_file":false,"deleted_file":false}}"#)
        } else {
            format!(r#"{{"filename":"{path}","status":"modified","changes":1,"patch":"@@ -1 +1 @@\n-a\n+b\n"}}"#)
        }
    };
    let files: Vec<String> = (0..count).map(|i| one(format!("{prefix}{i}.rs"))).collect();
    format!("[{}]", files.join(","))
}

fn script<T>(forge: Forge, files: Vec<Reply>, refs: Vec<Reply>, act: impl FnOnce() -> T) -> (T, Vec<String>) {
    let (files_marker, refs_marker) = if forge == Forge::Gitlab { ("merge_requests/7/diffs", "merge_requests/7") } else { ("pulls/7/files", "pulls/7") };
    let mut replies: Vec<(&'static str, Reply)> = Vec::new();
    if files.is_empty() {
        replies.push((files_marker, Err("unexpected files call".into())));
    }
    replies.extend(files.into_iter().map(|reply| (files_marker, reply)));
    if refs.is_empty() {
        replies.push((refs_marker, Err("unexpected refs call".into())));
    }
    replies.extend(refs.into_iter().map(|reply| (refs_marker, reply)));
    *REPLIES.lock().unwrap_or_else(|e| e.into_inner()) = replies;
    *TAPE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
    let out = act();
    let calls = TAPE.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default().into_iter().map(|(_, said)| said).collect();
    REPLIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    (out, calls)
}

fn seed(dir: &Dir, item: &MergeRequest, files: String, refs: String) -> (Vec<FileDiff>, Option<DiffRefs>) {
    let (result, calls) = script(item.forge, vec![ok(files)], vec![ok(refs)], || item.kind().diffs(item, None));
    assert_eq!(calls.len(), 3, "uncached fetch is refs, files, refs");
    let (files, refs) = result.expect("uncached fetch");
    dir.disk().write_detail(&item.id, item.updated_at, &files, refs.as_ref(), &[]);
    (files, refs)
}

fn hit(dir: &Dir, item: &MergeRequest, refs: &DiffRefs) -> Vec<FileDiff> {
    let disk = dir.disk();
    let (result, calls) = script(item.forge, Vec::new(), vec![ok(refs_json(item.forge, refs))], || item.kind().diffs(item, Some(&disk)));
    assert_eq!(calls.len(), 1, "hit must be one refs call: {calls:?}");
    let (files, got) = result.expect("hit");
    assert_eq!(got.as_ref(), Some(refs));
    files
}

fn run(dir: &Dir, item: &MergeRequest, files: Vec<Reply>, refs: Vec<Reply>, calls: usize) -> (Vec<FileDiff>, Option<DiffRefs>) {
    let disk = dir.disk();
    let (with_disk, disk_calls) = script(item.forge, files.clone(), refs.clone(), || item.kind().diffs(item, Some(&disk)));
    let (main, main_calls) = script(item.forge, files, refs, || item.kind().diffs(item, None));
    assert_eq!(disk_calls.len(), calls, "miss call count");
    assert_eq!(disk_calls, main_calls, "miss call sequence must match main");
    assert_eq!(with_disk, main, "miss result must match main");
    with_disk.expect("fresh")
}

fn miss(dir: &Dir, item: &MergeRequest, files: String, refs: Reply, calls: usize) -> (Vec<FileDiff>, Option<DiffRefs>) {
    run(dir, item, vec![ok(files)], vec![refs], calls)
}

fn details_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("mrow-saved-{}-{name}", std::process::id())).join("details")
}

#[test]
fn hits_in_one_call_for_every_id_shape_and_keeps_flags() {
    let dir = Dir::new("saved-diff-hit");
    let _clean = Cleanup;
    for (i, (id, forge)) in IDS.into_iter().enumerate() {
        let base = item(forge, id, 2);
        let refs = live(forge);
        let (files, saved) = seed(&dir, &base, mixed(forge), refs_json(forge, &refs));
        assert_eq!(saved.as_ref(), Some(&refs), "{i} {id}: seeded refs");
        assert!(files[0].renamed_file && files[0].old_path == "old.rs" && files[0].new_path == "new.rs" && !files[0].too_large, "{i} {id}: rename flags");
        assert!(files[1].too_large && files[1].diff.is_empty(), "{i} {id}: GitHub patch null with changes > 0 and GitLab too_large keep too_large");
        if forge == Forge::Gitlab {
            assert!(files[0].collapsed && files[0].generated_file && files[1].deleted_file, "{i} {id}: GitLab flags");
        }
        cache::set_used(&dir.disk(), id, std::time::UNIX_EPOCH);
        let got = hit(&dir, &changed(base), &refs);
        assert_eq!(got, files, "{i} {id}: one refs call returns the saved files");
        assert_ne!(std::fs::metadata(details_dir("saved-diff-hit").join(format!("{:016x}.json", fnv1a(id) as u64))).unwrap().modified().unwrap(), UNIX_EPOCH);
    }
}

#[test]
fn refs_absent_empty_and_counts_miss_like_main_for_every_id() {
    let dir = Dir::new("saved-diff-refs");
    let _clean = Cleanup;
    for (i, (id, forge)) in IDS.into_iter().enumerate() {
        let base = item(forge, id, 2);
        let refs = live(forge);
        let (files, _) = seed(&dir, &base, mixed(forge), refs_json(forge, &refs));
        let item = changed(base);

        let mut variants = vec![moved(forge, &refs, Some('d'), None, None), moved(forge, &refs, None, None, Some('e'))];
        if forge == Forge::Gitlab {
            variants.push(moved(forge, &refs, None, Some('f'), None));
        }
        for live_now in variants {
            let got = miss(&dir, &item, mixed(forge), ok(refs_json(forge, &live_now)), 3);
            assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&live_now)), "{i} {id}: moved refs miss");
        }

        let no_refs = if forge == Forge::Gitlab { r#"{"diff_refs":null}"# } else { "{}" };
        let (_, saved) = seed(&dir, &item, mixed(forge), no_refs.into());
        assert!(saved.is_none(), "{i} {id}: uncached fetch with no refs");
        let got = miss(&dir, &item, mixed(forge), ok(refs_json(forge, &refs)), 3);
        assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&refs)), "{i} {id}: saved detail without refs misses");

        dir.disk().write_detail(&item.id, item.updated_at, &files, Some(&refs), &[]);
        let got = miss(&dir, &item, mixed(forge), ok(no_refs), 3);
        assert_eq!((got.0, got.1), (files.clone(), None), "{i} {id}: live preparing refs miss");

        let empty_reply =
            if forge == Forge::Gitlab { r#"{"diff_refs":{"base_sha":"","start_sha":"","head_sha":""}}"# } else { r#"{"base":{"sha":""},"head":{"sha":""}}"# };
        let empty = DiffRefs { base_sha: String::new(), start_sha: String::new(), head_sha: String::new() };
        let got = miss(&dir, &item, mixed(forge), ok(empty_reply), 3);
        assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&empty)), "{i} {id}: empty live refs miss saved refs");
        dir.disk().write_detail(&item.id, item.updated_at, &files, Some(&empty), &[]);
        let got = miss(&dir, &item, mixed(forge), ok(empty_reply), 3);
        assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&empty)), "{i} {id}: empty saved and live refs still miss");

        if forge == Forge::Github {
            let bad = DiffRefs { start_sha: sha('f'), ..refs.clone() };
            dir.disk().write_detail(&item.id, item.updated_at, &files, Some(&bad), &[]);
            let got = miss(&dir, &item, mixed(forge), ok(refs_json(forge, &refs)), 3);
            assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&refs)), "{i} {id}: stored start mismatch misses");
        }

        let mut short = item.clone();
        short.file_count = 3;
        dir.disk().write_detail(&short.id, short.updated_at, &files, Some(&refs), &[]);
        let got = miss(&dir, &short, mixed(forge), ok(refs_json(forge, &refs)), 3);
        assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&refs)), "{i} {id}: fewer saved files than count miss");

        let mut zero = item.clone();
        zero.file_count = 0;
        dir.disk().write_detail(&zero.id, zero.updated_at, &files, Some(&refs), &[]);
        if forge == Forge::Gitlab {
            let got = hit(&dir, &zero, &refs);
            assert_eq!(got, files, "{i} {id}: GitLab zero count is unknown");
        } else {
            let got = miss(&dir, &zero, mixed(forge), ok(refs_json(forge, &refs)), 3);
            assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&refs)), "{i} {id}: GitHub zero count is known");
        }
    }
}

#[test]
fn wrong_version_detail_misses_and_fetches_normally_for_every_id() {
    let name = "saved-diff-version";
    let dir = Dir::new(name);
    let _clean = Cleanup;
    for (i, (id, forge)) in IDS.into_iter().enumerate() {
        let base = item(forge, id, 2);
        let refs = live(forge);
        let (files, saved) = seed(&dir, &base, mixed(forge), refs_json(forge, &refs));
        assert_eq!(saved.as_ref(), Some(&refs), "{i} {id}: seeded refs");
        let path = details_dir(name).join(format!("{:016x}.json", fnv1a(id) as u64));
        let mut value: Value = serde_json::from_slice(&std::fs::read(&path).expect("detail bytes")).expect("detail json");
        value["version"] = Value::from(cache::VERSION + 1);
        std::fs::write(&path, serde_json::to_vec(&value).expect("encode detail")).expect("write wrong version");
        let got = miss(&dir, &changed(base), mixed(forge), ok(refs_json(forge, &refs)), 3);
        assert_eq!((got.0, got.1.as_ref()), (files, Some(&refs)), "{i} {id}: wrong version misses and fetches normally");
    }
}

#[test]
fn empty_ref_shas_and_empty_saved_files_miss_for_every_id() {
    let dir = Dir::new("saved-diff-empty");
    let _clean = Cleanup;
    for (i, (id, forge)) in IDS.into_iter().enumerate() {
        let fields: &[&str] = if forge == Forge::Gitlab { &["base", "start", "head"] } else { &["base", "head"] };
        for field in fields {
            let base = item(forge, id, 2);
            let mut bad = live(forge);
            match *field {
                "base" => bad.base_sha.clear(),
                "start" => bad.start_sha.clear(),
                _ => bad.head_sha.clear(),
            }
            if forge == Forge::Github && *field == "base" {
                bad.start_sha.clear();
            }
            let (files, saved) = seed(&dir, &base, mixed(forge), refs_json(forge, &bad));
            assert_eq!(saved.as_ref(), Some(&bad), "{i} {id} {field}: saved empty SHA kept for detail");
            let item = changed(base);
            let got = miss(&dir, &item, mixed(forge), ok(refs_json(forge, &bad)), 3);
            assert_eq!((got.0, got.1.as_ref()), (files, Some(&bad)), "{i} {id} {field}: empty SHA on saved and fresh refs must miss");
        }

        let base = item(forge, id, 0);
        let refs = live(forge);
        let (empty, saved) = seed(&dir, &base, "[]".into(), refs_json(forge, &refs));
        assert!(empty.is_empty());
        assert_eq!(saved.as_ref(), Some(&refs), "{i} {id}: empty saved files detail");
        let item = changed(base);
        let got = miss(&dir, &item, mixed(forge), ok(refs_json(forge, &refs)), 3);
        assert_eq!((got.0.len(), got.1.as_ref()), (2, Some(&refs)), "{i} {id}: empty saved files miss, including GitLab unknown count");
    }
}

#[test]
fn retarget_force_push_and_two_moved_refs_miss_like_main_for_every_id() {
    let dir = Dir::new("saved-diff-moves");
    let _clean = Cleanup;
    for (i, (id, forge)) in IDS.into_iter().enumerate() {
        let base = item(forge, id, 2);
        let refs = live(forge);
        let (files, _) = seed(&dir, &base, mixed(forge), refs_json(forge, &refs));
        let item = changed(base);

        let mut retarget = item.clone();
        retarget.target_branch = "release".into();
        let other = moved(forge, &refs, Some('d'), None, None);
        let got = miss(&dir, &retarget, mixed(forge), ok(refs_json(forge, &other)), 3);
        assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&other)), "{i} {id}: retarget with different refs misses");

        let away_head = sha('d');
        let away = moved(forge, &refs, None, None, Some('d'));
        assert_eq!(away.base_sha, refs.base_sha, "{i} {id}: away keeps base");
        assert_eq!(away.start_sha, refs.start_sha, "{i} {id}: away keeps start");
        assert_eq!(away.head_sha, away_head, "{i} {id}: away changes head");
        let got = miss(&dir, &item, json_files(forge, 1, "away"), ok(refs_json(forge, &away)), 3);
        assert_eq!((got.0[0].new_path.as_str(), got.1.as_ref()), ("away0.rs", Some(&away)), "{i} {id}: away misses");
        let back = hit(&dir, &item, &refs);
        assert_eq!(back, files, "{i} {id}: back to the saved head hits");

        let r1 = refs.clone();
        let r2 = moved(forge, &r1, None, None, Some('d'));
        let r3 = moved(forge, &r1, Some('e'), None, None);
        let r4 = moved(forge, &r1, Some('e'), None, Some('f'));
        let old = moved(forge, &r1, None, None, Some('9'));
        dir.disk().write_detail(&item.id, item.updated_at, &files, Some(&old), &[]);
        let files_replies = vec![ok(json_files(forge, 1, "one")), ok(json_files(forge, 1, "two")), ok(json_files(forge, 1, "three"))];
        let refs_replies = vec![ok(refs_json(forge, &r1)), ok(refs_json(forge, &r2)), ok(refs_json(forge, &r3)), ok(refs_json(forge, &r4))];
        let got = run(&dir, &item, files_replies, refs_replies, 7);
        assert_eq!((got.0[0].new_path.as_str(), got.1.as_ref()), ("three0.rs", None), "{i} {id}: refs differing twice then final fetch without refs");
        dir.disk().write_detail(&item.id, item.updated_at, &got.0, None, &[]);
        let later = miss(&dir, &item, json_files(forge, 1, "later"), ok(refs_json(forge, &r1)), 3);
        assert_eq!((later.0[0].new_path.as_str(), later.1.as_ref()), ("later0.rs", Some(&r1)), "{i} {id}: detail saved with no refs cannot hit later");
    }
}

#[test]
fn wrong_id_over_limit_and_failed_first_refs_miss_like_main_for_every_id() {
    let dir = Dir::new("saved-diff-wrong");
    let _clean = Cleanup;
    for (i, (id, forge)) in IDS.into_iter().enumerate() {
        let base = item(forge, id, 2);
        let refs = live(forge);
        let (files, _) = seed(&dir, &base, mixed(forge), refs_json(forge, &refs));

        let id_b = if forge == Forge::Gitlab {
            "gid://gitlab/MergeRequest/8"
        } else if id == PR {
            "PR_kwDOAbCdEg"
        } else {
            "MDExOlB1bGxSZXF1ZXN0NDM="
        };
        let item_b = changed(item(forge, id_b, 2));
        let path = |id: &str| details_dir("saved-diff-wrong").join(format!("{:016x}.json", fnv1a(id) as u64));
        std::fs::copy(path(id), path(id_b)).expect("copy detail under the wrong id path");
        let got = miss(&dir, &item_b, mixed(forge), ok(refs_json(forge, &refs)), 3);
        assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&refs)), "{i} {id}: wrong stored id at the same path misses");

        let big = FileDiff { diff: "x".repeat(MAX_DETAIL_FILE), ..files[0].clone() };
        let big_item = changed(item(forge, id, 1));
        dir.disk().write_detail(&big_item.id, big_item.updated_at, &[big], Some(&refs), &[]);
        assert!(dir.disk().read_detail(&big_item.id, big_item.updated_at).is_none(), "{i} {id}: over-limit detail was not kept");
        let got = miss(&dir, &big_item, mixed(forge), ok(refs_json(forge, &refs)), 3);
        assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&refs)), "{i} {id}: over-limit write misses");

        let seed_item = item(forge, id, 2);
        dir.disk().write_detail(&seed_item.id, seed_item.updated_at, &files, Some(&refs), &[]);
        let retry_item = changed(seed_item);
        let got = run(
            &dir,
            &retry_item,
            vec![ok(json_files(forge, 1, "fresh1")), ok(json_files(forge, 1, "fresh2"))],
            vec![Err("first refs failed".into()), ok(refs_json(forge, &refs)), ok(refs_json(forge, &refs)), ok(refs_json(forge, &refs))],
            6,
        );
        assert_eq!(
            (got.0[0].new_path.as_str(), got.1.as_ref()),
            ("fresh20.rs", Some(&refs)),
            "{i} {id}: failed first refs then full fetch, retry must not hit"
        );
    }
}

#[test]
fn cap_hits_match_fresh_paging_and_near_misses_fall_back_for_every_id() {
    let dir = Dir::new("saved-diff-cap");
    let _clean = Cleanup;
    for (i, (id, forge)) in IDS.into_iter().enumerate() {
        let (cap, pages) = if forge == Forge::Gitlab { (1000usize, 10usize) } else { (3000usize, 30usize) };
        let refs = live(forge);
        let page_replies = || -> Vec<Reply> { (1..=pages).map(|page| ok(json_files(forge, 100, &format!("p{page}_")))).collect() };
        let refs_reply = || ok(refs_json(forge, &refs));
        let base = item(forge, id, cap as i64 + 200);
        let (fresh, fresh_calls) = script(forge, page_replies(), vec![refs_reply()], || base.kind().diffs(&base, None));
        let fresh = fresh.expect("fresh paged diff");
        assert_eq!(fresh.0.len(), cap, "{i} {id}: fresh paging stops at cap");
        assert_eq!(fresh_calls.len(), pages + 2, "{i} {id}: refs, {pages} distinct pages, refs");
        assert_eq!(fresh.0[0].new_path, "p1_0.rs", "{i} {id}: first page file");
        assert_eq!(fresh.0[cap - 1].new_path, format!("p{pages}_99.rs"), "{i} {id}: last page has a distinct file");
        dir.disk().write_detail(&base.id, base.updated_at, &fresh.0, fresh.1.as_ref(), &[]);
        let item = changed(base.clone());
        let got = hit(&dir, &item, &refs);
        assert_eq!(got, fresh.0, "{i} {id}: cap hit equals freshly paged files");

        let mut short = item.clone();
        short.file_count = cap as i64 - 1;
        let got = run(&dir, &short, page_replies(), vec![refs_reply()], fresh_calls.len());
        assert_eq!(got.0, fresh.0, "{i} {id}: count below cap misses and pages fresh");

        dir.disk().write_detail(&base.id, base.updated_at, &fresh.0[..cap - 1], fresh.1.as_ref(), &[]);
        let mut over = item.clone();
        over.file_count = cap as i64 + 1;
        let got = run(&dir, &over, page_replies(), vec![refs_reply()], fresh_calls.len());
        assert_eq!(got.0, fresh.0, "{i} {id}: one file short of cap misses and pages fresh");
    }
}

#[test]
#[cfg(unix)]
fn fifo_detail_path_reads_a_then_atomic_rewrite_reads_b() {
    use std::io::Write;
    use std::os::unix::fs::FileTypeExt;

    let name = "saved-diff-fifo";
    let dir = Dir::new(name);
    let _clean = Cleanup;
    let disk = dir.disk();
    for (i, (id, forge)) in IDS.into_iter().enumerate() {
        let base_a = item(forge, id, 2);
        let refs_a = live(forge);
        let (files_a, saved_a) = seed(&dir, &base_a, mixed(forge), refs_json(forge, &refs_a));
        assert_eq!(saved_a.as_ref(), Some(&refs_a), "{i} {id}: seeded A refs");
        let path = details_dir(name).join(format!("{:016x}.json", fnv1a(id) as u64));
        let a_bytes = std::fs::read(&path).expect("read seeded A bytes");

        let refs_b = moved(forge, &refs_a, Some('d'), None, None);
        let (result_b, calls_b) =
            script(forge, vec![ok(json_files(forge, 2, "b"))], vec![ok(refs_json(forge, &refs_b))], || base_a.kind().diffs(&base_a, None));
        assert_eq!(calls_b.len(), 3, "{i} {id}: real B fetch");
        let (files_b, saved_b) = result_b.expect("B fetch");
        assert_eq!(saved_b.as_ref(), Some(&refs_b), "{i} {id}: B refs differ");
        assert_ne!(files_b, files_a, "{i} {id}: B files differ");

        std::fs::remove_file(&path).expect("remove A detail");
        let status = std::process::Command::new("mkfifo").arg(&path).status().expect("run mkfifo");
        assert!(status.success(), "{i} {id}: mkfifo succeeded");
        assert!(std::fs::metadata(&path).expect("fifo metadata").file_type().is_fifo(), "{i} {id}: detail path is a FIFO");

        let item = changed(base_a.clone());
        let (opened_tx, opened_rx) = std::sync::mpsc::channel();
        let open_path = path.clone();
        let _ = std::thread::spawn(move || {
            let _ = opened_tx.send(std::fs::OpenOptions::new().write(true).open(open_path));
        });
        let got_a = std::thread::scope(|scope| {
            let reader = scope.spawn(|| disk.read_files(&item, &refs_a, 10 * 100));
            let opened = opened_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("{i} {id}: read_files did not open the FIFO detail path within 5s"));
            let mut writer = opened.unwrap_or_else(|e| panic!("{i} {id}: open FIFO writer: {e}"));
            disk.write_detail(&item.id, base_a.updated_at, &files_b, Some(&refs_b), &[]);
            assert!(std::fs::metadata(&path).expect("B metadata").is_file(), "{i} {id}: write_detail replaced FIFO with B");
            writer.write_all(&a_bytes).expect("write A bytes through FIFO");
            drop(writer);
            reader.join().expect("reader thread")
        });
        assert_eq!(got_a, Some(files_a.clone()), "{i} {id}: first read gets A from the open FIFO");
        let got_b = disk.read_files(&item, &refs_b, 10 * 100);
        assert_eq!(got_b, Some(files_b.clone()), "{i} {id}: separate read gets B from the replaced path");
    }
}

#[test]
fn corrupt_prune_and_concurrent_rewrite_are_miss_or_exact_copy() {
    let name = "saved-diff-race";
    let dir = Dir::new(name);
    let _clean = Cleanup;
    let forge = Forge::Gitlab;
    let base = item(forge, GID, 2);
    let refs = live(forge);
    let (files, _) = seed(&dir, &base, mixed(forge), refs_json(forge, &refs));
    let item = changed(base);

    let details = details_dir(name);
    let path = details.join(format!("{:016x}.json", fnv1a(&item.id) as u64));
    let good = std::fs::read(&path).expect("detail written");
    std::fs::write(&path, &good[..good.len() / 2]).expect("truncate detail");
    let got = miss(&dir, &item, mixed(forge), ok(refs_json(forge, &refs)), 3);
    assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&refs)), "corrupt detail misses");
    std::fs::write(&path, &good).expect("restore detail");
    cache::prune(&details, 0, u64::MAX);
    let got = miss(&dir, &item, mixed(forge), ok(refs_json(forge, &refs)), 3);
    assert_eq!((got.0, got.1.as_ref()), (files.clone(), Some(&refs)), "pruned detail misses");

    let fetch = |prefix: &str| {
        script(forge, vec![ok(json_files(forge, 2, prefix))], vec![ok(refs_json(forge, &refs))], || item.kind().diffs(&item, None)).0.expect("fetch").0
    };
    let old_files = fetch("old");
    let new_files = fetch("newer");
    let disk = dir.disk();
    disk.write_detail(&item.id, item.updated_at, &old_files, Some(&refs), &[]);
    let barrier = Barrier::new(4);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            barrier.wait();
            for i in 0..200 {
                let files = if i % 2 == 0 { &old_files } else { &new_files };
                disk.write_detail(&item.id, item.updated_at, files, Some(&refs), &[]);
            }
        });
        scope.spawn(|| {
            barrier.wait();
            for _ in 0..200 {
                cache::prune(&details, 0, u64::MAX);
            }
        });
        for _ in 0..2 {
            scope.spawn(|| {
                barrier.wait();
                for _ in 0..500 {
                    if let Some(got) = disk.read_files(&item, &refs, 10 * 100) {
                        assert!(got == old_files || got == new_files, "concurrent read must be an exact copy");
                    }
                }
            });
        }
    });
    let final_read = disk.read_files(&item, &refs, 10 * 100);
    assert!(
        final_read.is_none() || final_read.as_ref() == Some(&old_files) || final_read.as_ref() == Some(&new_files),
        "final read must be a miss or an exact copy"
    );
}
