use std::sync::{Mutex, MutexGuard};

static SHARED: Mutex<()> = Mutex::new(());

/// A test that reads or changes the settings, the CLI paths they name or the headless flag holds
/// this for its whole body: they belong to the process, which other tests share.
pub(crate) fn serial() -> MutexGuard<'static, ()> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn with_heads(accounts: &mut std::collections::BTreeMap<crate::data::forge::Forge, crate::data::store::Account>) {
    for item in accounts.values_mut().flat_map(|account| &mut account.mine) {
        item.head_sha = Some("a".repeat(40));
    }
}

pub fn read_at_their_heads(store: &mut crate::data::store::Store) {
    let zero = "0".repeat(40);
    for id in store.diffs.keys().cloned().collect::<Vec<_>>() {
        if let Some(head_sha) = store.item(&id).and_then(|m| m.head_sha.clone()) {
            store.diff_refs.insert(id, crate::data::models::DiffRefs { base_sha: zero.clone(), start_sha: zero.clone(), head_sha });
        }
    }
}

/// The processor time this thread has had. A clock on the wall also counts the wait for a
/// processor, and other tests run beside this one.
#[cfg(target_pointer_width = "64")]
pub fn worked() -> std::time::Duration {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, at: *mut Timespec) -> i32;
    }
    // CLOCK_THREAD_CPUTIME_ID
    let clock = if cfg!(target_os = "macos") { 16 } else { 3 };
    let mut at = Timespec { sec: 0, nsec: 0 };
    // SAFETY: the C library std links, writing one timespec, which is two 64-bit numbers here.
    assert_eq!(unsafe { clock_gettime(clock, &mut at) }, 0);
    std::time::Duration::new(at.sec as u64, at.nsec as u32)
}

/// Realistic forge answers for commits: real parsers, real request ids and 40-hex shas.
/// Every name and message here is fictional.
pub mod commits {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;

    use serde_json::{Value, json};

    use crate::data::forge::{CommitCache, CommitsRead, Forge, read_commits, with_files};
    use crate::data::models::{Commit, CommitSet, Cut, FileDiff, MergeRequest, Person};
    use crate::data::{cli, github, gitlab};

    pub const GITLAB_ID: &str = "gid://gitlab/MergeRequest/1";
    pub const GITHUB_ID: &str = "PR_kwDOA1b2c85abcdE";
    pub const GITHUB_OLD_ID: &str = "MDExOlB1bGxSZXF1ZXN0MTIzNDU2Nzg5";

    pub fn sha(n: u64) -> String {
        format!("{n:040x}")
    }

    pub fn gitlab_item() -> MergeRequest {
        let (accounts, ..) = crate::fixtures::load();
        let mut item = accounts[&Forge::Gitlab].open[0].clone();
        item.id = GITLAB_ID.into();
        item.iid = "1".into();
        item.forge = Forge::Gitlab;
        item.project_path = "fieldnotes/ledger".into();
        item.web_url = "https://gitlab.example/fieldnotes/ledger/-/merge_requests/1".into();
        item.title = "Stream ledger exports in batches".into();
        item
    }

    pub fn github_item(id: &str) -> MergeRequest {
        let (accounts, ..) = crate::fixtures::load();
        let mut item = accounts[&Forge::Gitlab].open[0].clone();
        item.id = id.into();
        item.iid = "1".into();
        item.forge = Forge::Github;
        item.project_path = "fieldnotes/ledger".into();
        item.web_url = "https://github.com/fieldnotes/ledger/pull/1".into();
        item.title = "Stream ledger exports in batches".into();
        item
    }

    fn gl_commit(sha: &str, message: &str) -> Value {
        json!({
            "id": sha,
            "message": message,
            "author_name": "Maya Lindqvist",
            "authored_date": "2024-05-01T10:00:00Z",
        })
    }

    fn gh_commit(sha: &str, message: &str) -> Value {
        json!({
            "sha": sha,
            "commit": {
                "message": message,
                "author": {"name": "Maya Lindqvist", "date": "2024-05-01T10:00:00Z"},
            },
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn gl_file(old: &str, new: &str, diff: &str, new_file: bool, renamed: bool, deleted: bool, too_large: bool, collapsed: bool) -> Value {
        json!({
            "old_path": old,
            "new_path": new,
            "diff": diff,
            "new_file": new_file,
            "renamed_file": renamed,
            "deleted_file": deleted,
            "too_large": too_large,
            "collapsed": collapsed,
        })
    }

    fn gh_file(filename: &str, previous: Option<&str>, status: &str, changes: i64, patch: Option<&str>) -> Value {
        let mut v = json!({
            "filename": filename,
            "status": status,
            "changes": changes,
        });
        if let Some(previous) = previous {
            v["previous_filename"] = json!(previous);
        }
        if let Some(patch) = patch {
            v["patch"] = json!(patch);
        }
        v
    }

    fn pages_of<T: Clone + serde::Serialize>(items: &[T]) -> Vec<Vec<u8>> {
        items.chunks(100).map(|chunk| serde_json::to_vec(&chunk.to_vec()).unwrap()).collect()
    }

    pub fn parse_gitlab_commits(pages: &[Vec<u8>]) -> Result<(Vec<Commit>, Option<Cut>), String> {
        let (newest, more) = cli::pages(5, |_per, page| {
            let raw = pages.get(page - 1).map(Vec::as_slice).unwrap_or(b"[]");
            let mut parsed = gitlab::commit_list(raw)?;
            parsed.reverse();
            Ok(parsed)
        })?;
        Ok((newest.into_iter().rev().collect(), more.then_some(Cut::Oldest)))
    }

    pub fn parse_gitlab_files(pages: &[Vec<u8>]) -> Result<(Vec<FileDiff>, bool), String> {
        cli::pages(10, |_per, page| {
            let raw = pages.get(page - 1).map(Vec::as_slice).unwrap_or(b"[]");
            gitlab::file_diffs_from_json(raw)
        })
    }

    pub fn parse_github_commits(pages: &[Vec<u8>]) -> Result<(Vec<Commit>, Option<Cut>), String> {
        let (commits, _) = cli::pages(3, |_per, page| {
            let raw = pages.get(page - 1).map(Vec::as_slice).unwrap_or(b"[]");
            github::commit_list(raw)
        })?;
        Ok((commits, None))
    }

    pub fn parse_github_files(pages: &[Vec<u8>]) -> Result<(Vec<FileDiff>, bool), String> {
        cli::pages(5, |_per, page| {
            let raw = pages.get(page - 1).map(Vec::as_slice).unwrap_or(b"{}");
            github::commit_files(raw)
        })
    }

    pub struct Realistic {
        pub label: &'static str,
        pub item: MergeRequest,
        pub commits: Vec<Commit>,
        pub files: HashMap<String, Result<(Vec<FileDiff>, bool), String>>,
        pub cut: Option<Cut>,
        pub fail_sha: String,
        pub fail_file_count: usize,
        pub commit_pages: Vec<Vec<u8>>,
        pub fail_file_pages: Vec<Vec<u8>>,
    }

    impl Realistic {
        pub fn read(&self, sha: &str) -> Result<(Vec<FileDiff>, bool), String> {
            self.files.get(sha).cloned().unwrap_or_else(|| Ok((Vec::new(), false)))
        }

        pub fn full_commits(&self) -> Vec<Commit> {
            let cache = Mutex::new(CommitCache::default());
            with_files(self.commits.clone(), &cache, &AtomicBool::new(false), |sha| self.read(sha))
        }

        pub fn with_files_set(&self) -> CommitSet {
            CommitSet { cut: self.cut, ..CommitSet::new(self.full_commits()) }
        }

        pub fn messages(&self) -> Vec<CommitsRead> {
            let cache = Mutex::new(CommitCache::default());
            let told = Mutex::new(Vec::new());
            read_commits(self.commits.clone(), self.cut, &cache, &AtomicBool::new(false), |sha| self.read(sha), &|msg| told.lock().unwrap().push(msg));
            told.into_inner().unwrap()
        }

        pub fn read_commits_set(&self) -> CommitSet {
            let mut set: Option<CommitSet> = None;
            for msg in self.messages() {
                match msg {
                    CommitsRead::List(commits, cut) => set = Some(CommitSet { cut, ..CommitSet::new(commits) }),
                    CommitsRead::Files(files) => {
                        if let Some(set) = &mut set {
                            set.land(files);
                        }
                    }
                    CommitsRead::Failed(e) => panic!("a realistic read failed: {e}"),
                }
            }
            set.expect("a list was told")
        }

        pub fn full_files_set(&self) -> CommitSet {
            let mut commits = self.commits.clone();
            for c in &mut commits {
                match self.read(&c.sha) {
                    Ok((files, _)) => {
                        c.set_files(files);
                        c.files_read = crate::data::models::FilesRead::Whole;
                    }
                    Err(e) => c.files_read = crate::data::models::FilesRead::Failed(e),
                }
            }
            CommitSet { cut: self.cut, ..CommitSet::new(commits) }
        }
    }

    fn special_files_gitlab() -> Vec<(&'static str, &'static str, Vec<Value>)> {
        vec![
            (
                "c0",
                "feat: add export table",
                vec![
                    gl_file("src/export/table.rs", "src/export/table.rs", "@@ -0,0 +1,2 @@\n+one\n+two\n", true, false, false, false, false),
                    gl_file("src/export/table.rs", "src/export/table.rs", "@@ -10,1 +10,2 @@\n old\n+extra\n", false, false, false, false, false),
                ],
            ),
            (
                "c1",
                "fix: share job and rename",
                vec![
                    gl_file("src/export/job.rs", "src/export/job.rs", "@@ -1,1 +1,1 @@\n-a\n+b\n", false, false, false, false, false),
                    gl_file("src/a|b→c=d.rs", "src/a|b→c=d.rs", "@@ -1,1 +1,1 @@\n-x\n+y\n", false, false, false, false, false),
                    gl_file("src/old_name.rs", "src/new_name.rs", "@@ -1,1 +1,1 @@\n-old\n+new\n", false, true, false, false, false),
                    gl_file("assets/logo.png", "assets/logo.png", "", false, false, false, false, false),
                ],
            ),
            (
                "c2",
                "chore: delete and truncate",
                vec![
                    gl_file("src/legacy.rs", "src/legacy.rs", "@@ -1,1 +0,0 @@\n-gone\n", false, false, true, false, false),
                    gl_file("src/export/job.rs", "src/export/job.rs", "@@ -3,1 +3,1 @@\n-c\n+d\n", false, false, false, false, false),
                    gl_file("assets/huge.bin", "assets/huge.bin", "", false, false, false, true, false),
                    gl_file("src/generated.rs", "src/generated.rs", "", false, false, false, false, true),
                ],
            ),
        ]
    }

    fn special_files_github() -> Vec<(&'static str, &'static str, Vec<Value>)> {
        vec![
            (
                "c0",
                "feat: add export table",
                vec![
                    gh_file("src/export/table.rs", None, "added", 2, Some("@@ -0,0 +1,2 @@\n+one\n+two\n")),
                    gh_file("src/export/table.rs", None, "modified", 1, Some("@@ -10,1 +10,2 @@\n old\n+extra\n")),
                ],
            ),
            (
                "c1",
                "fix: share job and rename",
                vec![
                    gh_file("src/export/job.rs", None, "modified", 2, Some("@@ -1,1 +1,1 @@\n-a\n+b\n")),
                    gh_file("src/a|b→c=d.rs", None, "modified", 2, Some("@@ -1,1 +1,1 @@\n-x\n+y\n")),
                    gh_file("src/new_name.rs", Some("src/old_name.rs"), "renamed", 2, Some("@@ -1,1 +1,1 @@\n-old\n+new\n")),
                    gh_file("assets/logo.png", None, "modified", 0, None),
                ],
            ),
            (
                "c2",
                "chore: delete and truncate",
                vec![
                    gh_file("src/legacy.rs", None, "removed", 1, Some("@@ -1,1 +0,0 @@\n-gone\n")),
                    gh_file("src/export/job.rs", None, "modified", 2, Some("@@ -3,1 +3,1 @@\n-c\n+d\n")),
                    gh_file("assets/huge.bin", None, "modified", 50, None),
                    gh_file("src/generated.rs", None, "modified", 5, None),
                ],
            ),
        ]
    }

    fn fail_files(kind: Forge) -> Vec<Value> {
        (0..200)
            .map(|i| {
                let path = format!("tests/fail_{i}.rs");
                if kind == Forge::Gitlab {
                    gl_file(&path, &path, "@@ -1,1 +1,1 @@\n-a\n+b\n", false, false, false, false, false)
                } else {
                    gh_file(&path, None, "modified", 2, Some("@@ -1,1 +1,1 @@\n-a\n+b\n"))
                }
            })
            .collect()
    }

    pub fn gitlab() -> Realistic {
        build(Forge::Gitlab, "gitlab", gitlab_item())
    }

    pub fn github_new() -> Realistic {
        build(Forge::Github, "github-new", github_item(GITHUB_ID))
    }

    pub fn github_old() -> Realistic {
        build(Forge::Github, "github-old", github_item(GITHUB_OLD_ID))
    }

    pub fn all() -> Vec<Realistic> {
        vec![gitlab(), github_new(), github_old()]
    }

    fn build(forge: Forge, label: &'static str, item: MergeRequest) -> Realistic {
        let gl = forge == Forge::Gitlab;
        let special = if gl { special_files_gitlab() } else { special_files_github() };
        let mut raw: Vec<(String, String, Vec<Value>)> = Vec::new();
        for (n, (_, msg, files)) in special.into_iter().enumerate() {
            raw.push((sha(n as u64 + 1), msg.to_string(), files));
        }
        let fail_sha = sha(4);
        raw.push((fail_sha.clone(), "test: files fail".into(), fail_files(forge)));
        let empty_sha = sha(5);
        raw.push((empty_sha.clone(), "chore: empty commit".into(), Vec::new()));
        for n in 6..=99 {
            raw.push((sha(n), format!("chore: filler {n}"), Vec::new()));
        }
        let dup_sha = sha(9999);
        raw.push((dup_sha.clone(), "chore: duplicated across pages".into(), Vec::new()));
        raw.push((dup_sha, "chore: duplicated across pages".into(), Vec::new()));
        for n in 101..=198 {
            raw.push((sha(n), format!("chore: filler {n}"), Vec::new()));
        }
        let merge_sha = sha(199);
        raw.push((merge_sha.clone(), "Merge branch 'main' into feature".into(), Vec::new()));
        assert_eq!(raw.len(), 200);

        let commit_pages: Vec<Vec<u8>> = if gl {
            let newest: Vec<Value> = raw.iter().rev().map(|(s, m, _)| gl_commit(s, m)).collect();
            pages_of(&newest)
        } else {
            let oldest: Vec<Value> = raw.iter().map(|(s, m, _)| gh_commit(s, m)).collect();
            pages_of(&oldest)
        };
        let (commits, cut) = if gl { parse_gitlab_commits(&commit_pages).unwrap() } else { parse_github_commits(&commit_pages).unwrap() };
        assert_eq!(commits.len(), 200, "{label}: every listed commit parsed");
        assert_eq!(cut, None);

        let mut files: HashMap<String, Result<(Vec<FileDiff>, bool), String>> = HashMap::new();
        let mut fail_file_count = 0;
        let mut fail_file_pages = Vec::new();
        for (s, _, raw_files) in &raw {
            if files.contains_key(s) {
                continue;
            }
            let file_pages = if raw_files.is_empty() {
                if gl { vec![b"[]".to_vec()] } else { vec![b"{}".to_vec()] }
            } else if gl {
                pages_of(raw_files)
            } else {
                raw_files.chunks(100).map(|chunk| serde_json::to_vec(&json!({ "files": chunk })).unwrap()).collect()
            };
            let parsed = if gl { parse_gitlab_files(&file_pages).unwrap() } else { parse_github_files(&file_pages).unwrap() };
            if s == &fail_sha {
                assert_eq!(parsed.0.len(), 200, "{label}: two full pages of failing files parsed");
                assert!(!parsed.1);
                fail_file_count = parsed.0.len();
                fail_file_pages = file_pages.clone();
                files.insert(s.clone(), Err("HTTP 502".into()));
            } else {
                files.insert(s.clone(), Ok(parsed));
            }
        }
        Realistic { label, item, commits, files, cut, fail_sha, fail_file_count, commit_pages, fail_file_pages }
    }

    #[allow(dead_code)]
    pub fn commit_from(sha: &str, message: &str) -> Commit {
        Commit::new(sha.into(), message, Person::new("Maya Lindqvist", "Maya Lindqvist"), chrono::Utc::now(), Vec::new())
    }
}
