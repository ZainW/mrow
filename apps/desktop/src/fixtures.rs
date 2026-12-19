//! A made-up queue for snapshots and tests: two accounts with a handful of reviews, diffs and
//! threads. Everything here is fictional.

use std::collections::{BTreeMap, HashMap};

use chrono::{Duration, Utc};

use crate::data::forge::Forge;
use crate::data::inbox::{Event, Kind};
use crate::data::models::*;
use crate::data::snooze::{self, Hold, Snooze};
use crate::data::store::Account;

fn ago(hours: i64) -> Date {
    Utc::now() - Duration::hours(hours)
}

fn person(username: &str, name: &str) -> Person {
    let mut p = Person::new(username, name);
    // A generic identicon, fetched only when a headless run allows it (MROW_ONLINE_IMAGES).
    if username == "maya.lind" {
        p.avatar_url = Some("https://www.gravatar.com/avatar/6f1c2a?d=identicon&s=64".into());
    }
    p
}

struct Spec {
    forge: Forge,
    iid: &'static str,
    title: &'static str,
    project: &'static str,
    author: (&'static str, &'static str),
    hours: i64,
    state: &'static str,
    draft: bool,
    my_state: ReviewState,
    pipeline: Option<PipelineStatus>,
    branch: &'static str,
    counts: (i64, i64, i64),
}

/// A request whose author pushed `hours` ago, after my review.
fn pushed(mut m: MergeRequest, hours: i64) -> MergeRequest {
    m.pushed_since_review = Some(ago(hours));
    m
}

fn mr(s: Spec, description: &str) -> MergeRequest {
    let author = person(s.author.0, s.author.1);
    let host = match s.forge {
        Forge::Gitlab => "gitlab.example.com",
        Forge::Github => "github.com",
    };
    let path = if s.forge == Forge::Gitlab { "-/merge_requests" } else { "pull" };
    let name = s.project.rsplit('/').next().unwrap_or(s.project);
    MergeRequest {
        id: format!("{}:{}!{}", s.forge.raw(), s.project, s.iid),
        iid: s.iid.into(),
        title: s.title.into(),
        web_url: format!("https://{host}/{}/{path}/{}", s.project, s.iid),
        project_path: s.project.into(),
        project_name: name.into(),
        author: author.clone(),
        created_at: ago(s.hours + 20),
        updated_at: ago(s.hours.saturating_sub(1).max(0)),
        merged_at: (s.state == "merged").then(|| ago(s.hours)),
        closed_at: (s.state == "closed").then(|| ago(s.hours)),
        state: s.state.into(),
        draft: s.draft,
        source_branch: s.branch.into(),
        target_branch: "main".into(),
        merge_status: Some(if s.state == "opened" { "can_be_merged".into() } else { "unchecked".into() }),
        comment_count: 3,
        description: description.into(),
        reviewers: vec![
            Reviewer { person: person("robin", "Robin Okafor"), state: s.my_state, approved: s.my_state == ReviewState::Approved, kind: ReviewerKind::Person },
            Reviewer { person: person("tomas.v", "Tomás Varga"), state: ReviewState::Approved, approved: true, kind: ReviewerKind::Person },
        ],
        approved_by: if s.my_state == ReviewState::Approved { vec!["robin".into(), "tomas.v".into()] } else { vec!["tomas.v".into()] },
        additions: s.counts.0,
        deletions: s.counts.1,
        file_count: s.counts.2,
        pipeline: s.pipeline,
        labels: if s.iid == "214" {
            vec![
                Label { title: "backend".into(), color: "#3C6A9E".into(), text_color: "#FFFFFF".into() },
                Label { title: "needs-qa".into(), color: "#E9D8A6".into(), text_color: "#1E1C19".into() },
            ]
        } else {
            vec![]
        },
        requested_at: ago(s.hours),
        first_requested_at: ago(s.hours + if s.iid == "88" { 72 } else { 0 }),
        requested_by: Some(author),
        requested_at_is_guess: false,
        my_state: s.my_state,
        forge: s.forge,
        unresolved_threads: None,
        failed_job: None,
        auto_merge: false,
        merge_method: None,
        // Reviewed three quarters of the way from the ask to now; nothing has landed since.
        my_review_at: (s.my_state != ReviewState::Unreviewed).then(|| ago(s.hours * 3 / 4)),
        pushed_since_review: None,
        head_sha: None,
        source_project: None,
        default_branch: None,
        host: Some(host.into()),
    }
}

const DESCRIPTION: &str = r#"Ledger exports used to stream every row through one writer, so a 2 GB export held the lock for minutes and the dashboard timed out behind it.

This moves the export onto its own **read replica** connection and writes CSV in batches of `5_000` rows. The API answers with a job id at once; the file lands in the bucket when it’s ready.

## What changed

- `ExportJob` owns the cursor and the batch size
- The writer flushes after each batch instead of each row
- Failed jobs keep their partial file for an hour, then go

```rust
let job = ExportJob::new(ledger, Batch::rows(5_000));
queue.push(job).await?;
```

| Rows | Before | After |
| ---: | -----: | ----: |
| 10k | 1.2 s | 0.3 s |
| 1M | 94 s | 11 s |

<details>
<summary>How I tested it</summary>

Ran the export against a copy of the staging ledger (about 1.4M rows) with the dashboard open in another tab. It stayed responsive the whole time.

</details>

> Follow-up: the import side has the same single-writer problem.
>
> This was the slow half of #12; the import half is still open.
"#;

/// The selected review is second of four. Only the two middle parts are in the queue.
pub fn review_stack(store: &mut crate::data::store::Store) {
    use crate::data::stack::Part;

    let mut current = store.selected().unwrap().clone();
    current.source_project = Some(current.project_path.clone());
    current.default_branch = Some("main".into());
    current.target_branch = "maya/export-jobs".into();
    let make = |iid: &str, title: &str, source: &str, target: &str| {
        let mut part = current.clone();
        part.iid = iid.into();
        part.id = format!("gitlab:fieldnotes/ledger!{iid}");
        part.web_url = format!("https://gitlab.example.com/fieldnotes/ledger/-/merge_requests/{iid}");
        part.title = title.into();
        part.source_branch = source.into();
        part.target_branch = target.into();
        part
    };
    let bottom = make("213", "Add an export job queue", "maya/export-jobs", "main");
    let mut third = make("215", "Report progress for queued exports", "maya/export-progress", &current.source_branch);
    third.my_state = ReviewState::Approved;
    let mut top = make("216", "Retry exports that stalled", "maya/export-retries", &third.source_branch);
    top.draft = true;
    let a = store.accounts.get_mut(&current.forge).unwrap();
    *a.open.iter_mut().find(|m| m.id == current.id).unwrap() = current.clone();
    a.open.push(third);
    store.review_stacks.insert(current.key(), (current.updated_at, vec![Part::from(&bottom), Part::from(&top)]));
}

const DIFF_RS: &str = "@@ -12,21 +12,29 @@ use crate::ledger::Ledger;
 /// Writes a ledger out as CSV.
 pub struct ExportJob {
     ledger: LedgerId,
-    cursor: Option<RowId>,
+    cursor: Cursor,
+    batch: Batch,
 }

 impl ExportJob {
-    pub fn new(ledger: LedgerId) -> Self {
-        ExportJob { ledger, cursor: None }
+    pub fn new(ledger: LedgerId, batch: Batch) -> Self {
+        ExportJob { ledger, cursor: Cursor::start(), batch }
     }

-    pub async fn run(&mut self, out: &mut Writer) -> Result<()> {
-        while let Some(row) = self.next_row().await? {
-            out.write_row(&row)?;
+    /// Streams the rows in batches, flushing after each one, so a slow
+    /// reader never holds the writer for long.
+    pub async fn run(&mut self, out: &mut Writer) -> Result<usize> {
+        let mut written = 0;
+        while let Some(rows) = self.next_batch().await? {
+            out.write_rows(&rows)?;
+            out.flush()?;
+            written += rows.len();
         }
-        Ok(())
+        Ok(written)
     }
 }

 impl ExportJob {
-    async fn total(&self) -> Result<u64> {
-        let total = self.ledger.count().await;
-            Ok(total)
+    async fn total(&self) -> Result<u64> {
+        let total = self.ledger.count().await?;
+        Ok(total)
     }
 }
";

const DIFF_TS: &str = "@@ -1,9 +1,12 @@
-import { startExport } from \"./api\";
+import { startExport, exportStatus } from \"./api\";

 export async function exportLedger(id: string) {
-  const file = await startExport(id);
-  return file.url;
+  const job = await startExport(id);
+  // The export runs in the background now; poll until the file is there.
+  const done = await exportStatus(job.id, { every: 2_000 });
+  return done.url;
 }
";

const DIFF_MD: &str = "@@ -0,0 +1,6 @@
+# Exports
+
+Exports run in the background on a read replica. The API returns a job id;
+poll `GET /exports/:id` until `state` is `done`.
+
+Partial files from failed jobs are kept for an hour.
";

const DIFF_HOOK: &str = "@@ -18,5 +18,13 @@ pub async fn receive(req: Request, queue: &Queue) -> Result<Response> {
     let body = req.bytes().await?;
+    let Some(sent) = req.header(\"X-Signature-256\") else {
+        return Ok(Response::unauthorized());
+    };
+    // Compare in constant time, so the check leaks nothing about the secret.
+    if !signature::matches(&secret(), &body, sent) {
+        return Ok(Response::unauthorized());
+    }
     queue.push(Delivery::new(body)).await?;
     Ok(Response::accepted())
 }
";

const DIFF_HOOK_TEST: &str = "@@ -40,3 +40,11 @@ async fn accepts_a_delivery() {
     assert_eq!(queue.len(), 1);
 }
+
+#[tokio::test]
+async fn turns_away_a_bad_signature() {
+    let queue = Queue::default();
+    let res = receive(signed(\"wrong\", BODY), &queue).await.unwrap();
+    assert_eq!(res.status(), 401);
+    assert!(queue.is_empty());
+}
";

const DIFF_LEGACY: &str = "@@ -31,9 +31,6 @@ pub fn routes() -> Router {
     Router::new()
         .route(\"/exports\", post(start))
         .route(\"/exports/:id\", get(status))
-        // The old synchronous export, for clients before 4.2.
-        .route(\"/export.csv\", get(legacy::download))
-        .layer(legacy::warn_header())
 }
";

const DIFF_PAGING: &str = "@@ -9,6 +9,8 @@ pub struct Page {
     pub rows: Vec<Row>,
-    pub offset: usize,
-    pub total: usize,
+    /// Where the next page starts; none on the last one.
+    pub next: Option<Cursor>,
 }
";

/// One of Robin's own merge requests.
struct Own {
    iid: &'static str,
    title: &'static str,
    project: &'static str,
    /// Source and target branch; a target that is another's source stacks it on that one.
    branches: (&'static str, &'static str),
    /// Minutes since anything happened on it.
    minutes: i64,
    draft: bool,
    merge: &'static str,
    pipeline: PipelineStatus,
    reviewers: &'static [(&'static str, &'static str, ReviewState)],
    threads: i64,
    failed: Option<&'static str>,
}

/// Robin's open merge requests: two ready, two that need work, some waiting, a draft, and two
/// stacks (one with its bottom ready, one with nothing to do).
fn mine() -> Vec<MergeRequest> {
    use PipelineStatus::{Failed, Running, Success};
    use ReviewState::{Approved, RequestedChanges, Unreviewed};
    const MAYA: (&str, &str) = ("maya.lind", "Maya Lindqvist");
    const SAM: (&str, &str) = ("sam", "Samuel Achterberg");
    const DEV: (&str, &str) = ("dev.k", "Devika Rao");
    const TOMAS: (&str, &str) = ("tomas.v", "Tomás Varga");
    let both = &[(MAYA.0, MAYA.1, Approved), (SAM.0, SAM.1, Approved)];
    let own = [
        Own {
            iid: "231",
            title: "Drop the legacy export endpoint",
            project: "fieldnotes/ledger",
            branches: ("robin/drop-legacy-export", "main"),
            minutes: 12,
            draft: false,
            merge: "mergeable",
            pipeline: Success,
            reviewers: &[(TOMAS.0, TOMAS.1, Approved), (SAM.0, SAM.1, Approved)],
            threads: 0,
            failed: None,
        },
        Own {
            iid: "240",
            title: "Ledger paging 1: add cursor columns",
            project: "fieldnotes/ledger",
            branches: ("robin/paging-1", "main"),
            minutes: 25,
            draft: false,
            merge: "mergeable",
            pipeline: Success,
            reviewers: both,
            threads: 0,
            failed: None,
        },
        Own {
            iid: "241",
            title: "Ledger paging 2: paginate the endpoint",
            project: "fieldnotes/ledger",
            branches: ("robin/paging-2", "robin/paging-1"),
            minutes: 190,
            draft: false,
            merge: "mergeable",
            pipeline: Success,
            reviewers: both,
            threads: 0,
            failed: None,
        },
        Own {
            iid: "242",
            title: "Ledger paging 3: switch the client to cursors",
            project: "fieldnotes/ledger",
            branches: ("robin/paging-3", "robin/paging-2"),
            minutes: 26 * 60,
            draft: false,
            merge: "not_approved",
            pipeline: Success,
            reviewers: &[(SAM.0, SAM.1, Unreviewed)],
            threads: 0,
            failed: None,
        },
        Own {
            iid: "243",
            title: "Ledger paging 4: remove offset paging",
            project: "fieldnotes/ledger",
            branches: ("robin/paging-4", "robin/paging-3"),
            minutes: 27 * 60,
            draft: true,
            merge: "draft_status",
            pipeline: Success,
            reviewers: &[],
            threads: 0,
            failed: None,
        },
        Own {
            iid: "92",
            title: "Cache tenant settings per request",
            project: "fieldnotes/hooks",
            branches: ("robin/tenant-cache", "main"),
            minutes: 40,
            draft: false,
            merge: "ci_must_pass",
            pipeline: Failed,
            reviewers: &[(DEV.0, DEV.1, Unreviewed)],
            threads: 0,
            failed: Some("test:integration"),
        },
        Own {
            iid: "90",
            title: "Verify webhook signatures before queueing",
            project: "fieldnotes/hooks",
            branches: ("robin/verify-signatures", "main"),
            minutes: 130,
            draft: false,
            merge: "discussions_not_resolved",
            pipeline: Success,
            reviewers: &[(MAYA.0, MAYA.1, RequestedChanges), (TOMAS.0, TOMAS.1, Approved)],
            threads: 2,
            failed: None,
        },
        Own {
            iid: "307",
            title: "Stream audit log exports",
            project: "fieldnotes/billing",
            branches: ("robin/audit-stream", "main"),
            minutes: 3 * 24 * 60 + 90,
            draft: false,
            merge: "not_approved",
            pipeline: Success,
            reviewers: &[(TOMAS.0, TOMAS.1, Unreviewed)],
            threads: 0,
            failed: None,
        },
        Own {
            iid: "61",
            title: "Exports rework 1: move the job to the worker",
            project: "fieldnotes/desktop",
            branches: ("robin/exports-1", "main"),
            minutes: 5 * 60,
            draft: false,
            merge: "not_approved",
            pipeline: Running,
            reviewers: &[(DEV.0, DEV.1, Unreviewed)],
            threads: 0,
            failed: None,
        },
        Own {
            iid: "62",
            title: "Exports rework 2: drop the synchronous path",
            project: "fieldnotes/desktop",
            branches: ("robin/exports-2", "robin/exports-1"),
            minutes: 5 * 60 + 10,
            draft: true,
            merge: "draft_status",
            pipeline: Success,
            reviewers: &[],
            threads: 0,
            failed: None,
        },
        Own {
            iid: "233",
            title: "Spike: move sessions to Redis",
            project: "fieldnotes/ledger",
            branches: ("robin/redis-sessions", "main"),
            minutes: 28 * 60,
            draft: true,
            merge: "draft_status",
            pipeline: Success,
            reviewers: &[],
            threads: 0,
            failed: None,
        },
    ];
    own.into_iter().map(|o| own_request(o, Forge::Gitlab)).collect()
}

/// One of Robin's own requests on `forge`.
fn own_request(o: Own, forge: Forge) -> MergeRequest {
    let spec = Spec {
        forge,
        iid: o.iid,
        title: o.title,
        project: o.project,
        author: ("robin", "Robin Okafor"),
        hours: o.minutes / 60,
        state: "opened",
        draft: o.draft,
        my_state: ReviewState::Unknown,
        pipeline: Some(o.pipeline),
        branch: o.branches.0,
        counts: (48, 12, 4),
    };
    let mut m = mr(spec, "Cursor paging for the ledger, in parts small enough to review in one sitting.");
    m.target_branch = o.branches.1.into();
    m.updated_at = Utc::now() - Duration::minutes(o.minutes);
    m.merge_status = Some(o.merge.into());
    m.reviewers = o
        .reviewers
        .iter()
        .map(|(u, n, state)| Reviewer { person: person(u, n), state: *state, approved: *state == ReviewState::Approved, kind: ReviewerKind::Person })
        .collect();
    m.approved_by = m.reviewers.iter().filter(|r| r.approved).map(|r| r.person.username.clone()).collect();
    m.labels.clear();
    m.requested_by = None;
    m.requested_at_is_guess = true;
    m.unresolved_threads = Some(o.threads);
    m.failed_job = o.failed.map(String::from);
    m
}

/// GitHub's side of a queue with both accounts in it: three more reviews asked of Robin, a
/// merged one, and three of Robin's own (a stack of two and a lone one), under a username that
/// isn't the GitLab one, so the switcher's head can tell the two apart.
pub fn github_extras(accounts: &mut BTreeMap<Forge, Account>) {
    let Some(github) = accounts.get_mut(&Forge::Github) else { return };
    github.me = Some(person("rokafor", "Robin Okafor"));
    let spec = |iid, title, author, hours, state| Spec {
        forge: Forge::Github,
        iid,
        title,
        project: "fieldnotes/cli",
        author,
        hours,
        state,
        draft: false,
        my_state: if state == "merged" { ReviewState::Approved } else { ReviewState::Unreviewed },
        pipeline: Some(PipelineStatus::Success),
        branch: "topic",
        counts: (31, 8, 2),
    };
    github.open.push(mr(spec("47", "Retry flaky registry pulls with a backoff", ("jo-w", "Jo Whitfield"), 3, "opened"), ""));
    github.open.push(mr(spec("40", "Document the --format flag", ("priya", "Priya Nair"), 30, "opened"), ""));
    github.open.push(mr(spec("36", "Pin the release workflow’s actions", ("priya", "Priya Nair"), 80, "opened"), ""));
    github.done.push(mr(spec("39", "Export the config as JSON", ("jo-w", "Jo Whitfield"), 20, "merged"), ""));
    let own = |iid, title, branches, minutes, draft, merge, reviewers| Own {
        iid,
        title,
        project: "fieldnotes/cli",
        branches,
        minutes,
        draft,
        merge,
        pipeline: PipelineStatus::Success,
        reviewers,
        threads: 0,
        failed: None,
    };
    let jo: &'static [(&'static str, &'static str, ReviewState)] = &[("jo-w", "Jo Whitfield", ReviewState::Approved)];
    for o in [
        own("44", "Import 1: read the manifest", ("robin/import-1", "main"), 50, false, "mergeable", jo),
        own("45", "Import 2: stream the entries", ("robin/import-2", "robin/import-1"), 120, false, "mergeable", jo),
        own("46", "Colour the table output", ("robin/colour", "main"), 6 * 60, false, "not_approved", &[]),
    ] {
        github.mine.push(own_request(o, Forge::Github));
    }
}

fn file(old: &str, new: &str, diff: &str, new_file: bool) -> FileDiff {
    FileDiff {
        old_path: old.into(),
        new_path: new.into(),
        diff: diff.into(),
        new_file,
        renamed_file: false,
        deleted_file: false,
        too_large: false,
        collapsed: false,
        generated_file: false,
        lines: vec![],
        added: 0,
        removed: 0,
        digest: 0,
    }
    .prepared()
}

fn note(id: i64, who: (&str, &str), body: &str, hours: i64, position: Option<Position>) -> Note {
    Note {
        id,
        body: body.into(),
        author: person(who.0, who.1),
        created_at: ago(hours),
        system: false,
        resolvable: Some(true),
        resolved: Some(false),
        position,
        pending: false,
        node_id: None,
    }
}

/// One of Robin's comments, held in the review they haven't submitted yet.
fn draft(id: i64, body: &str, position: Option<Position>) -> Note {
    Note { resolvable: None, resolved: None, pending: true, ..note(id, ("robin", "Robin Okafor"), body, 0, position) }
}

fn at(path: &str, line: i64) -> Position {
    Position { new_path: Some(path.into()), old_path: Some(path.into()), new_line: Some(line), old_line: None, head_sha: None, line_range: None }
}

/// An open thread of the old comments (read long ago, nothing of mine pending) on the line of
/// `web/src/exports.ts` the resolved thread `t4` is on, for the scenes of folding.
pub fn read_thread() -> Discussion {
    Discussion {
        id: "t5".into(),
        individual_note: false,
        notes: vec![
            note(
                31,
                ("tomas.v", "Tomás Varga"),
                "Should the poll stop after a while? A job that never finishes keeps this loop going.",
                80,
                Some(at("web/src/exports.ts", 6)),
            ),
            note(
                32,
                ("maya.lind", "Maya Lindqvist"),
                "The job fails itself after ten minutes, and `exportStatus` throws then.",
                79,
                Some(at("web/src/exports.ts", 6)),
            ),
        ],
        node_id: None,
    }
}

pub fn load() -> (BTreeMap<Forge, Account>, HashMap<String, Vec<FileDiff>>, HashMap<String, Vec<Discussion>>) {
    let maya = ("maya.lind", "Maya Lindqvist");
    let dev = ("dev.k", "Devika Rao");
    let sam = ("sam", "Samuel Achterberg");
    let gitlab_open = vec![
        mr(
            Spec {
                forge: Forge::Gitlab,
                iid: "214",
                title: "Stream ledger exports in batches on a read replica",
                project: "fieldnotes/ledger",
                author: maya,
                hours: 3,
                state: "opened",
                draft: false,
                my_state: ReviewState::Unreviewed,
                pipeline: Some(PipelineStatus::Success),
                branch: "maya/batched-exports",
                counts: (31, 9, 3),
            },
            DESCRIPTION,
        ),
        mr(
            Spec {
                forge: Forge::Gitlab,
                iid: "88",
                title: "Retry webhook deliveries with jittered backoff",
                project: "fieldnotes/hooks",
                author: dev,
                hours: 30,
                state: "opened",
                draft: false,
                my_state: ReviewState::Unreviewed,
                pipeline: Some(PipelineStatus::Running),
                branch: "dev/webhook-backoff",
                counts: (64, 12, 4),
            },
            "Deliveries that fail now retry up to five times, waiting 2ⁿ seconds plus up to a second of jitter.\n\n```mermaid\nflowchart LR\n    A[Webhook queued] --> B{Delivered?}\n    B -->|yes| C([Done])\n    B -->|no| D[Wait 2ⁿ s + jitter]\n    D --> E{Tries < 5?}\n    E -->|yes| A\n    E -->|no| F[(Dead letters)]\n```",
        ),
        mr(
            Spec {
                forge: Forge::Gitlab,
                iid: "301",
                title: "Draft: move invoice PDFs to the new renderer",
                project: "fieldnotes/billing",
                author: sam,
                hours: 80,
                state: "opened",
                draft: true,
                my_state: ReviewState::Unreviewed,
                pipeline: Some(PipelineStatus::Failed),
                branch: "sam/pdf-renderer",
                counts: (412, 380, 22),
            },
            "",
        ),
        mr(
            Spec {
                forge: Forge::Gitlab,
                iid: "190",
                title: "Show the sync status in the menu bar",
                project: "fieldnotes/desktop",
                author: dev,
                hours: 120,
                state: "opened",
                draft: false,
                my_state: ReviewState::Approved,
                pipeline: Some(PipelineStatus::Success),
                branch: "dev/menu-status",
                counts: (48, 3, 2),
            },
            "A small status item: a dot while syncing, a warning when the last sync failed.",
        ),
        mr(
            Spec {
                forge: Forge::Gitlab,
                iid: "176",
                title: "Fix the timezone of recurring entries around DST",
                project: "fieldnotes/ledger",
                author: maya,
                hours: 400,
                state: "opened",
                draft: false,
                my_state: ReviewState::RequestedChanges,
                pipeline: Some(PipelineStatus::Success),
                branch: "maya/dst-recurring",
                counts: (22, 18, 2),
            },
            "Recurring entries created in March landed an hour early after the clocks changed.",
        ),
        // Asked changes and nothing has come since: it waits in the fold.
        mr(
            Spec {
                forge: Forge::Gitlab,
                iid: "183",
                title: "Stop double-counting split payments",
                project: "fieldnotes/billing",
                author: sam,
                hours: 30,
                state: "opened",
                draft: false,
                my_state: ReviewState::RequestedChanges,
                pipeline: Some(PipelineStatus::Success),
                branch: "sam/split-payments",
                counts: (28, 9, 2),
            },
            "A split payment was summed once per part; it now counts the whole once.",
        ),
    ];
    let gitlab_done = vec![mr(
        Spec {
            forge: Forge::Gitlab,
            iid: "169",
            title: "Cache account lookups per request",
            project: "fieldnotes/ledger",
            author: sam,
            hours: 50,
            state: "merged",
            draft: false,
            my_state: ReviewState::Approved,
            pipeline: Some(PipelineStatus::Success),
            branch: "sam/account-cache",
            counts: (40, 11, 3),
        },
        "",
    )];
    let github_open = vec![mr(
        Spec {
            forge: Forge::Github,
            iid: "42",
            title: "Add a --dry-run flag to the import command",
            project: "fieldnotes/cli",
            author: ("jo-w", "Jo Whitfield"),
            hours: 6,
            state: "opened",
            draft: false,
            my_state: ReviewState::Unreviewed,
            pipeline: Some(PipelineStatus::Pending),
            branch: "dry-run",
            counts: (57, 4, 3),
        },
        "Prints what an import would change without writing anything.",
    )];
    let me = person("robin", "Robin Okafor");
    let mut accounts = BTreeMap::new();
    let now = Some(Utc::now());
    accounts.insert(
        Forge::Gitlab,
        Account {
            setting: String::new(),
            me: Some(me.clone()),
            open: gitlab_open.clone(),
            done: gitlab_done,
            mine: mine(),
            mine_error: None,
            error: None,
            last_refreshed: now,
        },
    );
    accounts.insert(
        Forge::Github,
        Account { setting: String::new(), me: Some(me), open: github_open, done: vec![], mine: vec![], mine_error: None, error: None, last_refreshed: now },
    );

    let first = &gitlab_open[0];
    let mut diffs = HashMap::new();
    diffs.insert(
        first.id.clone(),
        vec![
            file("src/export/job.rs", "src/export/job.rs", DIFF_RS, false),
            file("web/src/exports.ts", "web/src/exports.ts", DIFF_TS, false),
            file("/dev/null", "docs/exports.md", DIFF_MD, true),
        ],
    );
    let on_line = at("src/export/job.rs", 28);
    let mut threads = HashMap::new();
    // Open and resolved threads, with Robin's review under way: a reply posted and one held in
    // the first thread, a new one on a line, and one on the whole change.
    threads.insert(
        first.id.clone(),
        vec![
            Discussion {
                id: "t1".into(),
                individual_note: false,
                notes: vec![
                    note(1, ("tomas.v", "Tomás Varga"), "Should the flush be optional? On a local disk this is a lot of `fsync`s.", 2, Some(on_line.clone())),
                    note(
                        2,
                        maya,
                        "It’s a buffered writer, so `flush` hands the batch to the OS; it doesn’t sync. I’ll add a comment.",
                        1,
                        Some(on_line.clone()),
                    ),
                    // Robin's own, posted: theirs to edit or delete.
                    note(7, ("robin", "Robin Okafor"), "Fair, I’d missed that it’s buffered.", 1, Some(on_line.clone())),
                    draft(21, "A one-line comment there would settle it for the next reader too.", Some(on_line)),
                ],
                node_id: None,
            },
            Discussion {
                id: "t2".into(),
                individual_note: true,
                notes: vec![note(
                    3,
                    dev,
                    "Looks good to me. The numbers in the table match what I saw on staging.\n\nOne thing: can the job id go in the response header too?",
                    2,
                    None,
                )],
                node_id: None,
            },
            // On a file this change doesn't touch, so it has no line to sit under.
            Discussion {
                id: "t3".into(),
                individual_note: false,
                notes: vec![Note {
                    resolved: Some(true),
                    ..note(
                        4,
                        ("tomas.v", "Tomás Varga"),
                        "`Batch::rows` could take a `NonZeroUsize`, so a zero batch can’t loop forever.",
                        26,
                        Some(at("src/export/batch.rs", 14)),
                    )
                }],
                node_id: None,
            },
            Discussion {
                id: "t4".into(),
                individual_note: false,
                notes: vec![
                    Note {
                        resolved: Some(true),
                        ..note(
                            5,
                            ("tomas.v", "Tomás Varga"),
                            "Every two seconds feels eager for an export that takes minutes.",
                            20,
                            Some(at("web/src/exports.ts", 7)),
                        )
                    },
                    Note {
                        resolved: Some(true),
                        ..note(6, maya, "It backs off to ten seconds after the first minute.", 19, Some(at("web/src/exports.ts", 7)))
                    },
                ],
                node_id: None,
            },
            Discussion {
                id: "draft-22".into(),
                individual_note: false,
                notes: vec![draft(
                    22,
                    "`written` counts rows, but the API docs call it a byte count. Rename it `rows_written`?",
                    Some(at("src/export/job.rs", 31)),
                )],
                node_id: None,
            },
            Discussion {
                id: "draft-23".into(),
                individual_note: true,
                notes: vec![draft(23, "Happy with this once the flush comment is in. The numbers speak for themselves.", None)],
                node_id: None,
            },
        ],
    );
    // Robin's own: one with threads still open (one on a line, one on the whole), the rest quiet.
    for m in mine() {
        let changes = match m.iid.as_str() {
            "90" => {
                vec![file("src/hooks/receive.rs", "src/hooks/receive.rs", DIFF_HOOK, false), file("tests/hooks.rs", "tests/hooks.rs", DIFF_HOOK_TEST, false)]
            }
            "231" => vec![file("src/export/routes.rs", "src/export/routes.rs", DIFF_LEGACY, false)],
            _ => vec![file("src/ledger/page.rs", "src/ledger/page.rs", DIFF_PAGING, false)],
        };
        diffs.insert(m.id.clone(), changes);
        let talk = if m.iid == "90" {
            let at = Position {
                new_path: Some("src/hooks/receive.rs".into()),
                old_path: Some("src/hooks/receive.rs".into()),
                new_line: Some(23),
                old_line: None,
                head_sha: None,
                line_range: None,
            };
            vec![
                Discussion {
                    id: "h1".into(),
                    individual_note: false,
                    notes: vec![note(11, maya, "`secret()` reads the environment on every delivery. Can it load once at startup?", 2, Some(at))],
                    node_id: None,
                },
                Discussion {
                    id: "h2".into(),
                    individual_note: false,
                    notes: vec![note(
                        12,
                        maya,
                        "Can this also turn away deliveries older than five minutes? Otherwise a captured one can be sent again.",
                        1,
                        None,
                    )],
                    node_id: None,
                },
            ]
        } else {
            vec![]
        };
        threads.insert(m.id.clone(), talk);
    }
    (accounts, diffs, threads)
}

/// The people who can review in a project, for the reviewer picker.
pub fn people() -> Vec<Person> {
    [
        ("robin", "Robin Okafor"),
        ("maya.lind", "Maya Lindqvist"),
        ("sam", "Samuel Achterberg"),
        ("dev.k", "Devika Rao"),
        ("tomas.v", "Tomás Varga"),
        ("marta.n", "Marta Nowak"),
        ("amari", "Amari Mensah"),
        ("jonah.ek", "Jonah Ek"),
        ("mathilde", "Mathilde Arnaud"),
    ]
    .into_iter()
    .map(|(u, n)| person(u, n))
    .collect()
}

/// The inbox: four new events (on Robin's own requests and a review asked of them) and some
/// already dealt with, one about a request that has since merged.
pub fn events() -> Vec<Event> {
    let event = |forge: Forge, project: &str, iid: &str, kind: Kind, title: &str, subject: &str, minutes: i64, done: bool| {
        let request = format!("{}:{project}!{iid}", forge.raw());
        let at = Utc::now() - Duration::minutes(minutes);
        let name = project.rsplit('/').next().unwrap_or(project);
        let host = if forge == Forge::Gitlab { "https://gitlab.example.com" } else { "https://github.com" };
        Event {
            id: format!("{request}|{kind:?}|{}", at.timestamp()),
            request,
            forge,
            kind,
            title: title.into(),
            subject: subject.into(),
            reference: format!("{name}{}{iid}", forge.reference_mark()),
            url: format!("{host}/{project}/-/merge_requests/{iid}"),
            at,
            target: Default::default(),
            done,
        }
    };
    use Forge::{Github, Gitlab};
    vec![
        event(Gitlab, "fieldnotes/ledger", "231", Kind::Ready, "Ready to merge", "Drop the legacy export endpoint", 12, false),
        event(Gitlab, "fieldnotes/hooks", "92", Kind::PipelineFailed, "Pipeline failed · test:integration", "Cache tenant settings per request", 40, false),
        event(
            Gitlab,
            "fieldnotes/hooks",
            "90",
            Kind::ChangesRequested,
            "Maya Lindqvist asked for changes",
            "Verify webhook signatures before queueing",
            130,
            false,
        ),
        event(
            Gitlab,
            "fieldnotes/ledger",
            "214",
            Kind::ReviewAsked,
            "Maya Lindqvist asked for your review",
            "Stream ledger exports in batches on a read replica",
            180,
            false,
        ),
        event(Gitlab, "fieldnotes/hooks", "90", Kind::Threads, "2 new threads", "Verify webhook signatures before queueing", 150, true),
        event(Gitlab, "fieldnotes/ledger", "240", Kind::Approved, "Samuel Achterberg approved", "Ledger paging 1: add cursor columns", 300, true),
        event(Github, "fieldnotes/cli", "42", Kind::ReviewAsked, "Jo Whitfield asked for your review", "Add a --dry-run flag to the import command", 360, true),
        event(Gitlab, "fieldnotes/ledger", "229", Kind::Closed, "Merged", "Rename the export settings", 22 * 60, true),
        event(Gitlab, "fieldnotes/hooks", "88", Kind::AskedAgain, "Devika Rao asked again", "Retry webhook deliveries with jittered backoff", 30 * 60, true),
    ]
}

/// Both accounts, with reasons that share a row.
pub fn grouped_events() -> Vec<Event> {
    use crate::data::inbox::Target;

    let mut events = events();
    events.iter_mut().find(|e| e.kind == Kind::PipelineFailed).unwrap().target = Target::Pipeline(Some("test:integration".into()));
    let review = events.iter_mut().find(|e| e.forge == Forge::Github).unwrap();
    review.done = false;
    review.at += Duration::hours(5);
    let reply = Event {
        id: format!("{}|reply", review.request),
        kind: Kind::Reply,
        title: "Ines replied to you".into(),
        target: Target::Thread("t1".into()),
        at: review.at + Duration::minutes(10),
        ..review.clone()
    };
    review.kind = Kind::Pushed;
    review.title = "Jo pushed new commits".into();
    review.target = Target::NewCommits;
    events.push(reply);
    let threads = events.iter_mut().find(|e| e.kind == Kind::Threads).unwrap();
    threads.done = false;
    threads.target = Target::OpenThread;
    events
}

pub fn inbox_reply() -> Discussion {
    Discussion {
        id: "t1".into(),
        individual_note: false,
        notes: vec![
            note(1, ("robin", "Robin Okafor"), "Does this count rows it would skip?", 2, None),
            note(2, ("ines", "Ines"), "Yes. The summary prints the number of rows that would be skipped.", 1, None),
        ],
        node_id: None,
    }
}

/// Asked changes, then the author pushed again: it comes back to the top of To review. Kept out
/// of the default queue, where the first request is the one with recorded changes.
pub fn pushed_review() -> MergeRequest {
    let maya = ("maya.lind", "Maya Lindqvist");
    pushed(
        mr(
            Spec {
                forge: Forge::Gitlab,
                iid: "181",
                title: "Batch the nightly reconciliation job",
                project: "fieldnotes/ledger",
                author: maya,
                hours: 70,
                state: "opened",
                draft: false,
                my_state: ReviewState::RequestedChanges,
                pipeline: Some(PipelineStatus::Success),
                branch: "maya/reconcile-batches",
                counts: (96, 41, 5),
            },
            "Reconciles in batches of 500 so a failure retries one batch, not the night.",
        ),
        2,
    )
}

/// Three more reviews asked of Robin on GitLab, for the snoozed fold to hold.
pub fn more_reviews() -> Vec<MergeRequest> {
    let spec = |iid, title, project, author, hours, counts| Spec {
        forge: Forge::Gitlab,
        iid,
        title,
        project,
        author,
        hours,
        state: "opened",
        draft: false,
        my_state: ReviewState::Unreviewed,
        pipeline: Some(PipelineStatus::Success),
        branch: "topic",
        counts,
    };
    vec![
        mr(spec("97", "Rate-limit webhook replays per tenant", "fieldnotes/hooks", ("sam", "Samuel Achterberg"), 20, (35, 6, 2)), ""),
        mr(spec("312", "Bump the PDF renderer to 4.2", "fieldnotes/billing", ("dev.k", "Devika Rao"), 52, (3, 3, 1)), ""),
        mr(spec("58", "Rename the tray icon assets", "fieldnotes/desktop", ("dev.k", "Devika Rao"), 9 * 24, (0, 0, 14)), ""),
    ]
}

/// Holds on some of `items` by number: back tomorrow morning, back when it changes, or muted.
/// `mine` says they're Robin's own.
pub fn holds(items: &[MergeRequest], picks: &[(&str, Hold)], mine: bool) -> BTreeMap<String, Snooze> {
    picks
        .iter()
        .filter_map(|(iid, hold)| {
            let item = items.iter().find(|m| m.iid == *iid)?;
            Some((item.id.clone(), Snooze::new(item, *hold, mine, ago(1))))
        })
        .collect()
}

/// Tomorrow morning as a snooze until tomorrow sets it.
pub fn tomorrow() -> Hold {
    Hold::Time(snooze::morning_after(&chrono::Local::now()))
}

/// The paths of a large review, a ledger export's: some files at the top, a deep `src/` and a
/// web client beside it, a lone file under `docs/`.
const BIG_DIFF_PATHS: [&str; 40] = [
    "Cargo.toml",
    "docs/exports.md",
    "migrations/0042_cursor_columns.sql",
    "migrations/0043_export_batches.sql",
    "src/api/exports.rs",
    "src/api/routes.rs",
    "src/config.rs",
    "src/db/pool.rs",
    "src/db/replica.rs",
    "src/db/replica/health.rs",
    "src/db/replica/lag.rs",
    "src/export/batch.rs",
    "src/export/csv/escape.rs",
    "src/export/csv/header.rs",
    "src/export/csv/mod.rs",
    "src/export/csv/row.rs",
    "src/export/cursor.rs",
    "src/export/job.rs",
    "src/export/mod.rs",
    "src/export/writer.rs",
    "src/ledger/entry.rs",
    "src/ledger/mod.rs",
    "src/ledger/paging.rs",
    "src/ledger/totals.rs",
    "src/lib.rs",
    "src/main.rs",
    "tests/export_csv.rs",
    "tests/export_paging.rs",
    "tests/fixtures/ledger_small.csv",
    "tests/fixtures/ledger_wide.csv",
    "tests/replica_lag.rs",
    "web/src/exports/ExportButton.tsx",
    "web/src/exports/ExportDialog.tsx",
    "web/src/exports/api.ts",
    "web/src/exports/format.ts",
    "web/src/exports/progress.ts",
    "web/src/settings/ExportSettings.tsx",
    "web/src/settings/defaults.ts",
    "web/tests/exports.test.ts",
    "web/tests/settings.test.ts",
];

/// A large review for timing: `files` files of up to `lines` lines each, sorted by path as the
/// forges list them. Past the forty of a ledger export, generated tables in folders of forty.
pub fn big_diff(files: usize, lines: usize) -> Vec<FileDiff> {
    let mut paths: Vec<String> = BIG_DIFF_PATHS.iter().take(files).map(|p| p.to_string()).collect();
    paths.extend((BIG_DIFF_PATHS.len()..files).map(|f| format!("src/schema/table_{:02}/column_{f:04}.rs", f / 40)));
    paths.sort();
    paths
        .iter()
        .enumerate()
        .map(|(f, path)| {
            let lines = lines / 2 + (f * 37) % (lines / 2 + 1);
            let mut diff = format!("@@ -1,{lines} +1,{lines} @@ impl Ledger {{\n");
            for i in 0..lines {
                match i % 7 {
                    0 => diff.push_str(&format!("-    let total_{i} = price * count; // old {i}\n")),
                    1 => diff.push_str(&format!("+    let total_{i} = price * quantity; // new {i}\n")),
                    2 => diff.push_str(&format!("+    /* a comment that starts here {i}\n")),
                    3 => diff.push_str("+       and ends here */\n"),
                    _ => diff.push_str(&format!("     fn entry_{i}(&self) -> Result<Entry, Error> {{ self.rows.get({i}).cloned().ok_or(Error::Missing) }}\n")),
                }
            }
            file(path, path, &diff, false)
        })
        .collect()
}

/// An author pushed after Robin reviewed the export: two patches to revisit, a new file, and
/// a file no longer in the diff. The author also replied to Robin on an earlier revision.
pub fn since_review(files: &[FileDiff], threads: &mut [Discussion]) -> (crate::data::since::ReviewedRevision, Vec<FileDiff>) {
    let previous = "a8b3741d15492c59b33704e76549ea14f3d65593".to_string();
    let mut paths: std::collections::BTreeSet<_> = files.iter().map(|file| file.path().to_owned()).collect();
    paths.insert("src/export/retry.rs".into());
    let mut updated = files.to_vec();
    updated[0].diff = updated[0].diff.replace("written", "rows_written");
    updated[0] = updated[0].clone().prepared();
    updated.push(file("/dev/null", "tests/export_retry.rs", "@@ -0,0 +1,3 @@\n+#[test]\n+fn retry_resumes_at_the_cursor() {}\n+\n", true));
    let first = &mut threads[0];
    first.notes[0].position.as_mut().unwrap().head_sha = Some(previous.clone());
    first.notes.push(note(42, ("maya.lind", "Maya Lindqvist"), "I’ve pushed the retry and renamed the counter. Does this read better?", 1, None));
    (crate::data::since::ReviewedRevision { head: Some(previous), paths: Some(paths) }, updated)
}

/// A second test the author added in the push after Robin's review, for a scene with five files
/// to revisit.
pub fn new_test_file() -> FileDiff {
    file("/dev/null", "tests/export_cursor.rs", "@@ -0,0 +1,3 @@\n+#[test]\n+fn a_cursor_survives_a_restart() {}\n+\n", true)
}

/// A ledger export's changes with every kind of file the Changes tab's quick filter hides among
/// the source: long paths, 41 files, sorted as a forge lists them.
pub const FILTER_PATHS: &[&str] = &[
    "docs/architecture/exports/streaming-ledger-exports.md",
    "packages/ledger-web/src/__generated__/gql.ts",
    "packages/ledger-web/src/__generated__/graphql.ts",
    "packages/ledger-web/src/features/exports/api/client.ts",
    "packages/ledger-web/src/features/exports/api/exportJob.graphql",
    "packages/ledger-web/src/features/exports/components/ExportProgressPanel/ExportProgressPanel.stories.tsx",
    "packages/ledger-web/src/features/exports/components/ExportProgressPanel/ExportProgressPanel.test.tsx",
    "packages/ledger-web/src/features/exports/components/ExportProgressPanel/ExportProgressPanel.tsx",
    "packages/ledger-web/src/features/exports/components/ExportProgressPanel/index.ts",
    "packages/ledger-web/src/features/exports/components/RetryBanner/RetryBanner.stories.tsx",
    "packages/ledger-web/src/features/exports/components/RetryBanner/RetryBanner.test.tsx",
    "packages/ledger-web/src/features/exports/components/RetryBanner/RetryBanner.tsx",
    "packages/ledger-web/src/features/exports/hooks/__tests__/useCursorPagination.test.ts",
    "packages/ledger-web/src/features/exports/hooks/useCursorPagination.ts",
    "packages/ledger-web/src/features/exports/hooks/useExportProgress.ts",
    "packages/ledger-web/src/features/settings/ExportSettingsForm.tsx",
    "packages/ui/src/components/ProgressBar/ProgressBar.stories.tsx",
    "packages/ui/src/components/ProgressBar/ProgressBar.test.tsx",
    "packages/ui/src/components/ProgressBar/ProgressBar.tsx",
    "packages/ui/src/components/ProgressBar/__snapshots__/ProgressBar.test.tsx.snap",
    "pnpm-lock.yaml",
    "proto/export/v1/export.pb.go",
    "proto/export/v1/export.proto",
    "schema.graphql",
    "services/export/go.mod",
    "services/export/go.sum",
    "services/export/internal/cursor/cursor.go",
    "services/export/internal/cursor/cursor_test.go",
    "services/export/internal/replica/lag.go",
    "services/export/internal/replica/lag_test.go",
    "services/export/internal/replica/testdata/lag_samples.csv",
    "services/export/internal/writer/csv_writer.go",
    "services/export/internal/writer/csv_writer_test.go",
    "services/export/openapi/server_types.go",
    "services/export/server/handler.go",
    "services/export/server/routes.go",
    "spec/openapi/exports.yaml",
    "spec/requests/exports_spec.rb",
    "tests/e2e/export-a-very-large-ledger-and-resume-after-the-replica-falls-behind.spec.ts",
    "tests/fixtures/ledger-with-two-million-rows.json",
    "web/stories/StoryViewer.tsx",
];

/// The one file of `FILTER_PATHS` that only the forge's word calls generated.
pub const FILTER_FORGE_GENERATED: &str = "services/export/openapi/server_types.go";

/// Changes that are all tests, stories and generated files: the filter can hide every one.
pub const FILTER_ONLY_SKIMMABLE: &[&str] = &[
    "packages/ledger-web/src/__generated__/graphql.ts",
    "packages/ledger-web/src/features/exports/components/RetryBanner/RetryBanner.stories.tsx",
    "packages/ledger-web/src/features/exports/components/RetryBanner/RetryBanner.test.tsx",
    "pnpm-lock.yaml",
    "services/export/internal/cursor/cursor_test.go",
    "tests/e2e/export-a-very-large-ledger-and-resume-after-the-replica-falls-behind.spec.ts",
];

/// The files at `paths`, each changing a few lines.
pub fn filter_files(paths: &[&str]) -> Vec<FileDiff> {
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let extra = 2 + (i * 7) % 9;
            let mut diff = format!("@@ -1,4 +1,{} @@\n // {path}\n-const BATCH = 500;\n+const BATCH = 2000;\n", 4 + extra);
            for line in 0..extra {
                diff.push_str(&format!("+const step{line} = cursor.after(rows[{line}]);\n"));
            }
            diff.push_str(" export {};\n");
            let mut f = file(path, path, &diff, path.contains("RetryBanner"));
            f.generated_file = *path == FILTER_FORGE_GENERATED;
            f
        })
        .collect()
}

pub fn exported_changes() -> Vec<FileDiff> {
    let rust =
        "@@ -10,3 +10,4 @@\n-pub struct ExportCursor(i64);\n+pub struct ExportCursor(RowId);\n+pub const BATCH_ROWS: usize = 2000;\n \n fn next_batch() {}\n";
    let typescript = "@@ -1,2 +1,3 @@\n import { cursor } from './cursor';\n+export const resume = () => cursor.read();\n \n";
    let mut files =
        vec![file("src/export/cursor.rs", "src/export/cursor.rs", rust, false), file("web/src/exports.ts", "web/src/exports.ts", typescript, false)];
    files.extend(filter_files(&["tests/export_paging.rs", "README.md"]));
    files
}

/// The commit the first review's changes are shown at, for its files' texts.
pub const HEAD: &str = "5e1f0a9c2b7d";

/// `src/export/job.rs` as the first review leaves it: the lines its diff shows and those around.
pub const JOB_RS: &str = "//! The ledger export: rows out to CSV, a batch at a time.

use std::time::Duration;

use crate::db::Replica;
use crate::export::batch::{Batch, Cursor};
use crate::export::writer::Writer;
use crate::Result;
use crate::ledger::LedgerId;
use crate::ledger::Ledger;

/// Writes a ledger out as CSV.
pub struct ExportJob {
    ledger: LedgerId,
    cursor: Cursor,
    batch: Batch,
}

impl ExportJob {
    pub fn new(ledger: LedgerId, batch: Batch) -> Self {
        ExportJob { ledger, cursor: Cursor::start(), batch }
    }

    /// Streams the rows in batches, flushing after each one, so a slow
    /// reader never holds the writer for long.
    pub async fn run(&mut self, out: &mut Writer) -> Result<usize> {
        let mut written = 0;
        while let Some(rows) = self.next_batch().await? {
            out.write_rows(&rows)?;
            out.flush()?;
            written += rows.len();
        }
        Ok(written)
    }
}

impl ExportJob {
    /// The next batch of rows after the cursor, or none once the ledger is done.
    async fn next_batch(&mut self) -> Result<Option<Vec<Row>>> {
        let replica = Replica::connect().await?;
        self.back_off(replica.lag().await?).await;
        let rows = replica.rows(self.ledger, self.cursor.after(), self.batch).await?;
        if rows.is_empty() {
            return Ok(None);
        }
        self.cursor = rows.last_cursor();
        Ok(Some(rows))
    }

    /// How far along the export is, for the status endpoint.
    pub fn progress(&self, total: usize) -> f32 {
        if total == 0 {
            return 1.0;
        }
        self.cursor.position() as f32 / total as f32
    }

    /// Waits between batches while the replica falls behind, so the export
    /// doesn't read rows the primary hasn't handed over yet.
    async fn back_off(&self, lag: Duration) {
        if lag > Duration::from_secs(2) {
            tokio::time::sleep(lag / 2).await;
        }
    }

    /// The file name a finished export is offered under.
    pub fn file_name(&self, ledger: &Ledger) -> String {
        let day = ledger.closed_on().format(\"%Y-%m-%d\");
        format!(\"{}-{day}.csv\", ledger.slug())
    }

    /// Whether the job can pick up where a crashed one stopped.
    pub fn resumable(&self) -> bool {
        self.cursor != Cursor::start()
    }

    /// Starts again from a cursor kept by a crashed job.
    pub fn resume(ledger: LedgerId, batch: Batch, cursor: Cursor) -> Self {
        ExportJob { ledger, cursor, batch }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_empty_ledger_writes_nothing() {
        let mut job = ExportJob::new(LedgerId::EMPTY, Batch::rows(100));
        let mut out = Writer::memory();
        assert_eq!(job.run(&mut out).await.unwrap(), 0);
        assert!(out.is_empty());
    }

    #[tokio::test]
    async fn batches_are_flushed_one_by_one() {
        let mut job = ExportJob::new(LedgerId::SAMPLE, Batch::rows(2));
        let mut out = Writer::memory();
        job.run(&mut out).await.unwrap();
        assert_eq!(out.flushes(), 3);
    }
}
";

/// A change to `src/export/job.rs` in two hunks far enough apart to leave a long gap between
/// them, a short one above the first and another under the last.
pub fn job_rs_wide() -> FileDiff {
    let fields = "@@ -12,7 +12,8 @@ use crate::ledger::Ledger;
 /// Writes a ledger out as CSV.
 pub struct ExportJob {
     ledger: LedgerId,
-    cursor: Option<RowId>,
+    cursor: Cursor,
+    batch: Batch,
 }

 impl ExportJob {
";
    let tests = "@@ -85,7 +86,7 @@ mod tests {

     #[tokio::test]
     async fn an_empty_ledger_writes_nothing() {
-        let mut job = ExportJob::new(LedgerId::EMPTY);
+        let mut job = ExportJob::new(LedgerId::EMPTY, Batch::rows(100));
         let mut out = Writer::memory();
         assert_eq!(job.run(&mut out).await.unwrap(), 0);
         assert!(out.is_empty());
";
    file("src/export/job.rs", "src/export/job.rs", &format!("{fields}{tests}"), false)
}

/// A pipeline partway through, on `web_url`'s project: passed, failed (one allowed to), running,
/// pending and manual jobs over three stages.
pub fn jobs(web_url: &str) -> Vec<Job> {
    use PipelineStatus::*;
    let project = web_url.split("/-/").next().unwrap_or(web_url);
    let minutes = |m: f64| Utc::now() - Duration::seconds((m * 60.0) as i64);
    let job = |id: i64, name: &str, stage: &str, status: PipelineStatus, ran: Option<(f64, f64)>, allow_failure: bool| Job {
        id,
        name: name.into(),
        stage: stage.into(),
        status,
        web_url: format!("{project}/-/jobs/{id}"),
        started_at: ran.map(|(from, _)| minutes(from)),
        finished_at: ran.and_then(|(from, took)| (took > 0.0).then(|| minutes(from - took))),
        allow_failure,
        retryable: matches!(status, Success | Failed | Canceled | Manual),
        has_log: !matches!(status, Manual | Pending | Skipped),
        project: None,
    };
    vec![
        job(9101, "compile", "build", Success, Some((14.0, 2.23)), false),
        job(9102, "lint", "build", Success, Some((14.0, 0.68)), false),
        job(9103, "test:unit", "test", Success, Some((11.5, 3.03)), false),
        job(9104, "test:integration", "test", Failed, Some((11.5, 4.78)), false),
        job(9105, "test:e2e-flaky", "test", Failed, Some((11.5, 1.17)), true),
        job(9106, "test:migrations", "test", Running, Some((1.5, 0.0)), false),
        job(9107, "deploy:review-app", "deploy", Pending, None, false),
        job(9108, "deploy:staging", "deploy", Manual, None, false),
    ]
}

/// The end of a failed job's log as GitLab sends it: colours (green passes, red failures, dim
/// timestamps), section markers and all.
pub const JOB_LOG: &str = "\u{1b}[0Ksection_start:1731571200:prepare_script\r\u{1b}[0K\u{1b}[0K\u{1b}[36;1mPreparing environment\u{1b}[0;m
Running on runner-x7k2 via ci-shared-4...
\u{1b}[0Ksection_end:1731571203:prepare_script\r\u{1b}[0K
\u{1b}[0Ksection_start:1731571203:step_script\r\u{1b}[0K\u{1b}[0K\u{1b}[36;1mExecuting \"step_script\" stage of the job script\u{1b}[0;m
\u{1b}[32;1m$ cargo test --test integration -- --test-threads 4\u{1b}[0;m
\u{1b}[1m\u{1b}[32m   Compiling\u{1b}[0m hooks v0.4.0 (/builds/fieldnotes/hooks)
\u{1b}[1m\u{1b}[32m    Finished\u{1b}[0m `test` profile [unoptimized + debuginfo] target(s) in 38.12s
\u{1b}[1m\u{1b}[32m     Running\u{1b}[0m tests/integration.rs (target/debug/deps/integration-5c1e)

running 14 tests
test deliveries::accepts_a_signed_delivery ... \u{1b}[32mok\u{1b}[0m
test deliveries::queues_in_order ... \u{1b}[32mok\u{1b}[0m
test deliveries::retries_after_a_timeout ... \u{1b}[32mok\u{1b}[0m
test settings::caches_per_request ... \u{1b}[31mFAILED\u{1b}[0m
test settings::reads_the_tenant_once ... \u{1b}[32mok\u{1b}[0m
test settings::falls_back_without_a_tenant ... \u{1b}[32mok\u{1b}[0m

failures:

---- settings::caches_per_request stdout ----
\u{1b}[2m12:01:44.203\u{1b}[0m \u{1b}[33m WARN\u{1b}[0m hooks::settings: no tenant on the request, reading the default
\u{1b}[2m12:01:44.611\u{1b}[0m \u{1b}[31mERROR\u{1b}[0m hooks::settings: settings read again for request 7f3a
thread 'settings::caches_per_request' panicked at tests/integration.rs:212:9:
assertion `left == right` failed: the second request read the settings again
  left: 2
 right: 1
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

failures:
    settings::caches_per_request

test result: \u{1b}[31mFAILED\u{1b}[0m. 13 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.41s

\u{1b}[31;1merror\u{1b}[0m: test failed, to rerun pass `--test integration`
\u{1b}[0Ksection_end:1731571290:step_script\r\u{1b}[0K
\u{1b}[31;1mERROR: Job failed: exit code 101
\u{1b}[0;m
";

// MARK: Commits

const DIFF_CARGO_TOML: &str = "@@ -14,5 +14,7 @@ [dependencies]
 axum = \"0.7\"
-tokio = { version = \"1.37\", features = [\"rt-multi-thread\", \"macros\"] }
-sqlx = { version = \"0.7\", features = [\"postgres\", \"runtime-tokio\"] }
+tokio = { version = \"1.41\", features = [\"rt-multi-thread\", \"macros\", \"io-util\"] }
+sqlx = { version = \"0.8\", features = [\"postgres\", \"runtime-tokio\", \"tls-rustls\"] }
+csv-async = { version = \"1.3\", features = [\"tokio\"] }
+futures-util = \"0.3\"
 serde = { version = \"1\", features = [\"derive\"] }
 tracing = \"0.1\"
";

const DIFF_BATCH_RS: &str = "@@ -0,0 +1,14 @@
+//! Rows read from the replica a batch at a time.
+
+use crate::Result;
+
+/// How many rows one batch holds, from EXPORT_BATCH_ROWS.
+pub struct Batch {
+    pub rows: usize,
+}
+
+/// Where the last batch ended, so a retry picks up after it.
+#[derive(Clone, Copy)]
+pub struct Cursor(pub i64);
+
+impl Cursor {
+    pub fn start() -> Self {
+        Cursor(0)
+    }
+}
";

const DIFF_REPLICA_RS: &str = "@@ -21,6 +21,12 @@ impl Replica {
         self.pool.acquire().await
     }
+
+    /// The rows after `cursor`, at most `limit` of them.
+    pub async fn rows_after(&self, cursor: Cursor, limit: usize) -> Result<Vec<Row>> {
+        let sql = \"select * from entries where id > $1 order by id limit $2\";
+        Ok(sqlx::query_as(sql).bind(cursor.0).bind(limit as i64).fetch_all(&self.pool).await?)
+    }
 }
";

const DIFF_FLUSH_RS: &str = "@@ -34,7 +34,8 @@ impl ExportJob {
         while let Some(rows) = self.next_batch().await? {
             out.write_rows(&rows)?;
+            out.flush()?;
             written += rows.len();
         }
         Ok(written)
     }
";

const DIFF_RESUME_RS: &str = "@@ -0,0 +1,9 @@
+use ledger::export::{Batch, Cursor, ExportJob};
+
+#[tokio::test]
+async fn resumes_after_a_dropped_connection() {
+    let mut job = ExportJob::new(ledger_id(), Batch { rows: 50 });
+    job.drop_connection_after(2);
+    let written = job.run(&mut sink()).await.unwrap();
+    assert_eq!(written, 180);
+}
";

/// A lockfile diff of `lines` lines: long enough that it waits for a click.
fn lock_diff(lines: usize) -> String {
    let mut diff = format!("@@ -1,{lines} +1,{lines} @@\n");
    for i in 0..lines {
        match i % 6 {
            0 => diff.push_str(" [[package]]\n"),
            1 => diff.push_str(&format!("-name = \"crate-{i}\"\n")),
            2 => diff.push_str(&format!("+name = \"crate-{i}\"\n")),
            3 => diff.push_str(&format!("-version = \"0.{}.{}\"\n", i % 9, i % 7)),
            4 => diff.push_str(&format!("+version = \"0.{}.{}\"\n", i % 9 + 1, i % 5)),
            _ => diff.push_str(&format!(" checksum = \"{:016x}{:016x}\"\n", i * 7919, i * 104_729)),
        }
    }
    diff
}

/// The files of a query-metadata commit: thirty small JSON files, all new.
fn query_files() -> Vec<FileDiff> {
    (0..30u64)
        .map(|i| {
            let path = format!(".sqlx/query-{:08x}{:08x}.json", i * 2_654_435_761 % 0xffff_ffff, i * 40_503 + 17);
            let diff = format!(
                "@@ -0,0 +1,8 @@\n+{{\n+  \"db_name\": \"PostgreSQL\",\n+  \"query\": \"select id, amount from entries where ledger_id = $1 and id > ${}\",\n+  \"describe\": {{\n+    \"columns\": [{{ \"name\": \"id\", \"ordinal\": 0 }}],\n+    \"parameters\": {{ \"Left\": [\"Int8\"] }}\n+  }}\n+}}\n",
                i + 2
            );
            file(&path, &path, &diff, true)
        })
        .collect()
}

/// The first request's commits, oldest first: a dependency bump with a huge lockfile, the query
/// metadata sqlx writes (thirty small files), three hand-written commits (two of them in
/// `job.rs`) and a test under a very long title.
pub fn commits() -> Vec<Commit> {
    let maya = person("maya.lind", "Maya Lindqvist");
    let tomas = person("tomas.v", "Tomás Varga");
    let commit = |sha: &str, hours: i64, author: &Person, message: &str, files: Vec<FileDiff>| {
        Commit::new(format!("{sha}{:0<33}", ""), message, author.clone(), ago(hours), files)
    };
    vec![
        commit(
            "a1f3c09",
            76,
            &maya,
            "chore: bump tokio, sqlx and add csv-async\n\nsqlx 0.8 gives us the streaming fetch the export job needs.\ncsv-async replaces the blocking csv writer in a later commit.",
            vec![file("Cargo.toml", "Cargo.toml", DIFF_CARGO_TOML, false), file("Cargo.lock", "Cargo.lock", &lock_diff(1800), false)],
        ),
        commit(
            "7be2d41",
            75,
            &maya,
            "chore: regenerate sqlx query metadata (cargo sqlx prepare)\n\nGenerated by `cargo sqlx prepare --workspace`. Do not edit by hand.",
            query_files(),
        ),
        commit(
            "c90e5aa",
            50,
            &maya,
            "feat: stream rows in batches with a cursor instead of loading the ledger\n\nThe export job used to load the whole ledger into memory before writing the first row. It now pulls rows in batches from the read replica and keeps a cursor so a retry can resume.\n\nBatch size comes from EXPORT_BATCH_ROWS (default 5,000).",
            vec![
                file("src/export/job.rs", "src/export/job.rs", DIFF_RS, false),
                file("src/export/batch.rs", "src/export/batch.rs", DIFF_BATCH_RS, true),
                file("src/db/replica.rs", "src/db/replica.rs", DIFF_REPLICA_RS, false),
            ],
        ),
        commit(
            "e44b7f2",
            24,
            &maya,
            "fix: flush the writer after each batch so slow readers don't hold it",
            vec![file("src/export/job.rs", "src/export/job.rs", DIFF_FLUSH_RS, false)],
        ),
        commit(
            "0d61a8b",
            3,
            &tomas,
            "test: cover cursor resume after a dropped connection, and a very long commit title that should truncate cleanly in narrow windows",
            vec![file("tests/export_resume.rs", "tests/export_resume.rs", DIFF_RESUME_RS, true)],
        ),
    ]
}

/// A thread with two screenshots and a diagram, for the lightbox's scenes. The pictures are
/// `SCREENSHOTS`, put in as if fetched: scenes stay offline.
pub fn screenshots_thread() -> Discussion {
    Discussion {
        id: "t-shots".into(),
        individual_note: false,
        notes: vec![
            note(
                31,
                ("dev.k", "Devika Rao"),
                "Here’s the dashboard during a 1.4M-row export on staging. No stalls this time:\n\n![The ledger dashboard while an export runs](/uploads/5f2c9a/dashboard.png)",
                3,
                None,
            ),
            note(
                32,
                ("maya.lind", "Maya Lindqvist"),
                "And the export’s own progress, batch by batch:\n\n![Export progress, batch by batch](/uploads/8b41d0/progress.png)\n\n```mermaid\nsequenceDiagram\n    API->>Queue: ExportJob\n    Queue->>Replica: read batch\n    Replica-->>Queue: 5,000 rows\n    Queue->>Bucket: write CSV\n```",
                2,
                None,
            ),
        ],
        node_id: None,
    }
}

/// A comment that names two requests Mrow has (one of Robin's own, one merged) and an issue it
/// doesn't, for the hover card's scenes.
pub fn references_thread() -> Discussion {
    Discussion {
        id: "t-refs".into(),
        individual_note: false,
        notes: vec![note(
            41,
            ("maya.lind", "Maya Lindqvist"),
            "This builds on !240, the cursor columns. !169 already caches the lookups it needs, and #12 tracks the import half.",
            1,
            None,
        )],
        node_id: None,
    }
}

/// Made-up screenshots as SVG, by the address their comment gives them.
pub const SCREENSHOTS: &[(&str, &str)] = &[
    (
        "/uploads/5f2c9a/dashboard.png",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="960" height="560" viewBox="0 0 960 560">
<rect width="960" height="560" rx="10" fill="#f6f5f2"/>
<rect width="960" height="44" rx="10" fill="#e9e6df"/><rect y="34" width="960" height="10" fill="#e9e6df"/>
<circle cx="22" cy="22" r="6" fill="#e0685c"/><circle cx="42" cy="22" r="6" fill="#e3b448"/><circle cx="62" cy="22" r="6" fill="#62b35b"/>
<rect x="300" y="14" width="360" height="16" rx="8" fill="#d8d4cb"/>
<rect x="0" y="44" width="190" height="516" fill="#efece6"/>
<rect x="22" y="72" width="120" height="10" rx="5" fill="#c9c3b7"/><rect x="22" y="100" width="140" height="10" rx="5" fill="#2f6fde"/>
<rect x="22" y="128" width="100" height="10" rx="5" fill="#c9c3b7"/><rect x="22" y="156" width="130" height="10" rx="5" fill="#c9c3b7"/>
<rect x="222" y="72" width="220" height="16" rx="8" fill="#3b3a36"/>
<rect x="222" y="108" width="216" height="92" rx="10" fill="#fff" stroke="#e2ded5"/><rect x="240" y="126" width="90" height="9" rx="4.5" fill="#b9b3a7"/><rect x="240" y="150" width="130" height="26" rx="6" fill="#2f6fde"/>
<rect x="454" y="108" width="216" height="92" rx="10" fill="#fff" stroke="#e2ded5"/><rect x="472" y="126" width="80" height="9" rx="4.5" fill="#b9b3a7"/><rect x="472" y="150" width="104" height="26" rx="6" fill="#3a9a5b"/>
<rect x="686" y="108" width="248" height="92" rx="10" fill="#fff" stroke="#e2ded5"/><rect x="704" y="126" width="100" height="9" rx="4.5" fill="#b9b3a7"/><rect x="704" y="150" width="70" height="26" rx="6" fill="#d9822b"/>
<rect x="222" y="220" width="712" height="312" rx="10" fill="#fff" stroke="#e2ded5"/>
<path d="M250 480 H906" stroke="#e7e3db"/><path d="M250 420 H906" stroke="#f0ede7"/><path d="M250 360 H906" stroke="#f0ede7"/><path d="M250 300 H906" stroke="#f0ede7"/>
<path d="M250 452 L320 440 L390 446 L460 410 L530 418 L600 372 L670 380 L740 338 L810 344 L880 300 L906 296" fill="none" stroke="#2f6fde" stroke-width="3" stroke-linejoin="round"/>
<path d="M250 470 L320 466 L390 468 L460 462 L530 464 L600 458 L670 460 L740 452 L810 456 L880 448 L906 446" fill="none" stroke="#d9822b" stroke-width="3" stroke-linejoin="round" stroke-dasharray="7 6"/>
<rect x="250" y="244" width="160" height="12" rx="6" fill="#3b3a36"/>
</svg>"##,
    ),
    (
        "/uploads/8b41d0/progress.png",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="720" height="400" viewBox="0 0 720 400">
<rect width="720" height="400" rx="10" fill="#1f2228"/>
<rect x="32" y="32" width="220" height="16" rx="8" fill="#e8e6e1"/>
<rect x="32" y="60" width="150" height="10" rx="5" fill="#7d838e"/>
<g fill="#2b2f37"><rect x="32" y="100" width="656" height="34" rx="8"/><rect x="32" y="146" width="656" height="34" rx="8"/><rect x="32" y="192" width="656" height="34" rx="8"/><rect x="32" y="238" width="656" height="34" rx="8"/><rect x="32" y="284" width="656" height="34" rx="8"/></g>
<g fill="#4fb477"><rect x="32" y="100" width="656" height="34" rx="8"/><rect x="32" y="146" width="656" height="34" rx="8"/><rect x="32" y="192" width="656" height="34" rx="8"/></g>
<rect x="32" y="238" width="402" height="34" rx="8" fill="#5b8def"/>
<g fill="#f5f4f0" opacity="0.9"><rect x="48" y="112" width="70" height="10" rx="5"/><rect x="48" y="158" width="70" height="10" rx="5"/><rect x="48" y="204" width="70" height="10" rx="5"/><rect x="48" y="250" width="70" height="10" rx="5"/></g>
<rect x="48" y="296" width="70" height="10" rx="5" fill="#7d838e"/>
<rect x="32" y="342" width="120" height="26" rx="13" fill="#3a3f49"/><rect x="48" y="351" width="88" height="8" rx="4" fill="#c3c7cf"/>
</svg>"##,
    ),
];

/// More of Robin's GitLab queue, for the Insights sheet: seven more reviews asked over the last
/// fortnight, and thirteen Robin reviewed that have merged since. Returns (open, done).
pub fn insights_queue() -> (Vec<MergeRequest>, Vec<MergeRequest>) {
    const MAYA: (&str, &str) = ("maya.lind", "Maya Lindqvist");
    const DEV: (&str, &str) = ("dev.k", "Devika Rao");
    const SAM: (&str, &str) = ("sam", "Samuel Achterberg");
    const TOMAS: (&str, &str) = ("tomas.v", "Tomás Varga");
    const INES: (&str, &str) = ("ines.b", "Inês Barros");
    const KOFI: (&str, &str) = ("kofi", "Kofi Mensah");
    let spec = |iid, title, project, author, hours, state, my_state| Spec {
        forge: Forge::Gitlab,
        iid,
        title,
        project,
        author,
        hours,
        state,
        draft: false,
        my_state,
        pipeline: Some(PipelineStatus::Success),
        branch: "topic",
        counts: (24, 7, 3),
    };
    let asked = |iid, title, project, author, hours| mr(spec(iid, title, project, author, hours, "opened", ReviewState::Unreviewed), "");
    // Merged `merged` hours ago, after Robin's review `reviewed` hours ago.
    let finished = |iid, title, project, author, merged, reviewed| {
        let mut m = mr(spec(iid, title, project, author, merged, "merged", ReviewState::Approved), "");
        m.my_review_at = Some(ago(reviewed));
        m
    };
    let day = 24;
    let open = vec![
        asked("226", "Log slow replica queries with their plan", "fieldnotes/ledger", TOMAS, 2),
        asked("221", "Cap the export batch size from settings", "fieldnotes/ledger", MAYA, 26),
        asked("223", "Show the payer on invoice rows", "fieldnotes/billing", KOFI, 2 * day + 2),
        asked("205", "Retry failed webhooks with backoff", "fieldnotes/hooks", MAYA, 4 * day),
        asked("199", "Move invoice totals to integer cents", "fieldnotes/billing", DEV, 6 * day + 6),
        asked("162", "Split the tray menu into sections", "fieldnotes/desktop", SAM, 9 * day),
        asked("118", "Archive ledgers closed for a year", "fieldnotes/ledger", INES, 16 * day),
    ];
    let done = vec![
        finished("207", "Trim trailing zeros in CSV amounts", "fieldnotes/ledger", DEV, 4, 5),
        finished("203", "Add a dry run to the reconciliation job", "fieldnotes/ledger", MAYA, 20, 28),
        finished("201", "Group tray notifications by project", "fieldnotes/desktop", SAM, 25, 29),
        finished("198", "Round invoice tax per line", "fieldnotes/billing", KOFI, 40, 2 * day + 4),
        finished("196", "Sign webhook payloads with the tenant key", "fieldnotes/hooks", INES, 70, 3 * day + 5),
        finished("193", "Paginate the invoice list", "fieldnotes/billing", DEV, 90, 4 * day + 4),
        finished("188", "Keep export cursors across restarts", "fieldnotes/ledger", MAYA, 110, 5 * day + 4),
        finished("187", "Dim the tray icon while offline", "fieldnotes/desktop", SAM, 120, 5 * day + 5),
        finished("185", "Index ledger entries by posted date", "fieldnotes/ledger", TOMAS, 122, 5 * day + 7),
        finished("179", "Store currency with each invoice", "fieldnotes/billing", DEV, 160, 7 * day + 4),
        finished("171", "Drop webhook retries after a day", "fieldnotes/hooks", KOFI, 210, 9 * day + 6),
        finished("166", "Stream reconciliation reports", "fieldnotes/ledger", MAYA, 260, 11 * day + 6),
        finished("160", "Close ledgers at the tenant’s midnight", "fieldnotes/ledger", INES, 290, 12 * day + 12),
    ];
    (open, done)
}

/// A long chat about the ledger export, the same every time: `turns` questions, each with the
/// agent's steps and an answer, some with a list, code, a table, a link or a drafted comment.
/// Each entry is its kind, its text and how many seconds ago it began.
pub fn long_chat(turns: usize) -> Vec<(crate::data::ask::EntryKind, String, f64)> {
    use crate::data::ask::EntryKind as K;
    const QUESTIONS: [&str; 6] = [
        "What could break, and where should I look first?",
        "Is the cursor safe if the job restarts halfway through a batch?",
        "Are any tests missing for the empty ledger case?",
        "How does the batch size interact with very wide rows?",
        "Walk me through what the replica sees while the export runs.",
        "Which of the open threads does this change still leave unanswered?",
    ];
    const FILES: [&str; 5] = ["src/export/job.rs", "src/export/cursor.rs", "src/export/batch.rs", "tests/export_paging.rs", "src/ledger/replica.rs"];
    let read = |file: &str, to: usize| (K::Tool { kind: "read".into(), done: Some(true) }, format!("Read {file} (1 - {to})"), 30.0);
    let mut out = Vec::new();
    for turn in 0..turns {
        let file = FILES[turn % FILES.len()];
        let name = file.rsplit('/').next().unwrap_or(file);
        out.push((K::Question, format!("{} (round {})", QUESTIONS[turn % QUESTIONS.len()], turn + 1), 60.0));
        if turn == 0 {
            out.push((K::Context, "Description, 3 changed files, 2 threads".into(), 60.0));
        }
        let thought = format!(
            "Round {}: `{name}` holds the part of the export this asks about. The job keeps a cursor across batches, so the question is what happens to rows written between two of them, and whether anything reports a batch that came back short.",
            turn + 1
        );
        out.push((K::Thought, thought, (4 + turn % 9) as f64));
        out.push(read(file, 80 + turn));
        if turn % 2 == 0 {
            out.push((K::Tool { kind: "search".into(), done: Some(true) }, "Grep \"Cursor::after\" in src".into(), 20.0));
        }
        if turn % 3 == 0 {
            out.push(read(FILES[(turn + 2) % FILES.len()], 40 + turn));
        }
        out.push((K::Answer, long_answer(turn, file), 10.0));
    }
    out
}

fn long_answer(turn: usize, file: &str) -> String {
    let name = file.rsplit('/').next().unwrap_or(file);
    let mut parts = vec![format!(
        "In round {} the place to look is `{name}`. **The cursor is taken from the replica**, so a batch can miss rows written in the last second or two before it was read, and nothing in the job says so: the file is only shorter than the ledger.",
        turn + 1
    )];
    if turn % 2 == 0 {
        parts.push(
            "1. **Replica lag.** `ExportJob` reads its cursor from the replica, not the primary.\n2. **The batch size.** `Batch::rows(5_000)` is fixed, whatever the width of a row.\n3. **The last batch.** An empty batch ends the job, and so does one that failed to read."
                .into(),
        );
    }
    if turn % 3 == 0 {
        parts.push(format!(
            "```rust\n// {file}\nlet rows = replica.rows(self.ledger, self.cursor.after(), self.batch)?;\nif rows.is_empty() {{\n    return Ok(Exported::done(self.written));\n}}\nwriter.write_all(&rows)?;\nself.written += rows.len() as u64;\nself.cursor = rows.last_cursor();\n```"
        ));
    }
    if turn % 5 == 0 {
        parts
            .push("| Batch | Rows read | Held for |\n| --- | --- | --- |\n| First | 5,000 | 40 ms |\n| Middle | 5,000 | 55 ms |\n| Last | 312 | 9 ms |".into());
    }
    if turn % 4 == 1 {
        parts.push(format!(
            "- The paging test in `tests/export_paging.rs` covers a full batch and a short one, not an empty one.\n- [The export guide](docs/export.md) says a job may be run again, which `{name}` only allows from its first batch.\n- !88 changed the same lines last month."
        ));
    }
    if turn % 20 == 10 {
        parts.push(
            "```comment src/export/job.rs:15\nThe cursor comes from the replica, so rows written just before a batch can be skipped. Could the job take its first cursor from the primary?\n```".into(),
        );
    }
    parts.push("I’d add a check that compares the exported count with the primary’s once the job ends, and fail the job when they differ.".into());
    parts.join("\n\n")
}

// MARK: Changed pictures

/// The commit the changed pictures' old sides are read at.
pub const PICTURES_BASE: &str = "a07c3e41d2b9";

const DIFF_EXPORT_SVG: &str = "@@ -1,5 +1,6 @@
 <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"120\" viewBox=\"0 0 120 120\">
-  <rect x=\"10\" y=\"10\" width=\"100\" height=\"100\" rx=\"18\" fill=\"#2f6fde\"/>
-  <path d=\"M60 34 V78 M42 62 L60 80 L78 62\" fill=\"none\" stroke=\"#fff\" stroke-width=\"9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>
+  <rect x=\"10\" y=\"10\" width=\"100\" height=\"100\" rx=\"30\" fill=\"#1f8a70\"/>
+  <path d=\"M60 30 V72 M42 56 L60 74 L78 56\" fill=\"none\" stroke=\"#fff\" stroke-width=\"9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>
+  <path d=\"M38 90 H82\" stroke=\"#fff\" stroke-width=\"9\" stroke-linecap=\"round\"/>
   <text x=\"60\" y=\"116\" font-size=\"9\" text-anchor=\"middle\" fill=\"#888\">export</text>
 </svg>
";

/// The SVG icon before and after `DIFF_EXPORT_SVG`.
const EXPORT_SVG: [&str; 2] = [
    r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120" viewBox="0 0 120 120">
  <rect x="10" y="10" width="100" height="100" rx="18" fill="#2f6fde"/>
  <path d="M60 34 V78 M42 62 L60 80 L78 62" fill="none" stroke="#fff" stroke-width="9" stroke-linecap="round" stroke-linejoin="round"/>
  <text x="60" y="116" font-size="9" text-anchor="middle" fill="#888">export</text>
</svg>
"##,
    r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120" viewBox="0 0 120 120">
  <rect x="10" y="10" width="100" height="100" rx="30" fill="#1f8a70"/>
  <path d="M60 30 V72 M42 56 L60 74 L78 56" fill="none" stroke="#fff" stroke-width="9" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="M38 90 H82" stroke="#fff" stroke-width="9" stroke-linecap="round"/>
  <text x="60" y="116" font-size="9" text-anchor="middle" fill="#888">export</text>
</svg>
"##,
];

/// A request that changes pictures, for the image diff's scenes: a logo redrawn a size larger, a
/// banner added, a small icon deleted, an SVG whose lines changed, and a file that only says it's
/// a picture. Their pixels are `pictures`.
pub fn picture_files() -> Vec<FileDiff> {
    let binary = |old: &str, new: &str| file(old, new, "", false);
    let mut added = binary("docs/img/export-banner.png", "docs/img/export-banner.png");
    added.new_file = true;
    let mut deleted = binary("assets/icons/legacy-export.png", "assets/icons/legacy-export.png");
    deleted.deleted_file = true;
    vec![
        binary("assets/brand/logo.png", "assets/brand/logo.png"),
        added,
        deleted,
        file("assets/icons/export.svg", "assets/icons/export.svg", DIFF_EXPORT_SVG, false),
        binary("fixtures/not-a-picture.png", "fixtures/not-a-picture.png"),
    ]
}

/// Each side of `picture_files`, as (path, whether it's the new side, the file's bytes): made-up
/// shapes drawn here and encoded as they're asked for, so no picture is kept in the binary.
pub fn pictures() -> Vec<(&'static str, bool, Vec<u8>)> {
    vec![
        ("assets/brand/logo.png", false, logo(320, 200, [0.18, 0.44, 0.87], false)),
        ("assets/brand/logo.png", true, logo(400, 240, [0.12, 0.54, 0.44], true)),
        ("docs/img/export-banner.png", true, banner(560, 180)),
        ("assets/icons/legacy-export.png", false, icon(16)),
        ("assets/icons/export.svg", false, EXPORT_SVG[0].as_bytes().to_vec()),
        ("assets/icons/export.svg", true, EXPORT_SVG[1].as_bytes().to_vec()),
        ("fixtures/not-a-picture.png", false, b"placeholder\n".to_vec()),
        ("fixtures/not-a-picture.png", true, b"placeholder, until the art lands\n".to_vec()),
    ]
}

type Ink = [f32; 4];

/// `colour` laid over `under` as far as `cover` (0 to 1) says.
fn over(under: Ink, colour: [f32; 3], cover: f32) -> Ink {
    let cover = cover.clamp(0.0, 1.0);
    let alpha = cover + under[3] * (1.0 - cover);
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let mix = |c: usize| (colour[c] * cover + under[c] * under[3] * (1.0 - cover)) / alpha;
    [mix(0), mix(1), mix(2), alpha]
}

/// How much of the pixel at (x, y) a disc covers, its edge a pixel soft.
fn disc(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> f32 {
    r - ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() + 0.5
}

/// The same for a rectangle `[x, y, w, h]` with corners rounded by `r`.
fn tile(x: f32, y: f32, [left, top, w, h]: [f32; 4], r: f32) -> f32 {
    let (dx, dy) = ((x - (left + w / 2.0)).abs() - (w / 2.0 - r), (y - (top + h / 2.0)).abs() - (h / 2.0 - r));
    r - (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() - dx.max(dy).min(0.0) + 0.5
}

/// A picture `w` by `h` whose every pixel is what `ink` says, as a PNG file.
fn png(w: u32, h: u32, ink: impl Fn(f32, f32) -> Ink) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend(ink(x as f32 + 0.5, y as f32 + 0.5).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
    rune::encode_png_rgba8(w, h, &rgba).unwrap_or_default()
}

/// A made-up mark on nothing: a tile, a ring in it and two bars of a name; `redrawn` adds a dot
/// and a third bar.
fn logo(w: u32, h: u32, tint: [f32; 3], redrawn: bool) -> Vec<u8> {
    let side = h as f32 * 0.7;
    let (left, top) = (h as f32 * 0.15, h as f32 * 0.15);
    let (cx, cy) = (left + side / 2.0, top + side / 2.0);
    let words = left + side + h as f32 * 0.14;
    png(w, h, move |x, y| {
        let mut ink = over([0.0; 4], tint, tile(x, y, [left, top, side, side], side * if redrawn { 0.3 } else { 0.18 }));
        ink = over(ink, [1.0, 1.0, 1.0], disc(x, y, cx, cy, side * 0.27).min(-disc(x, y, cx, cy, side * 0.14) + 1.0));
        ink = over(ink, [0.23, 0.23, 0.21], tile(x, y, [words, cy - 26.0, (w as f32 - words) * 0.72, 14.0], 7.0));
        ink = over(ink, [0.62, 0.61, 0.57], tile(x, y, [words, cy + 2.0, (w as f32 - words) * 0.48, 14.0], 7.0));
        if redrawn {
            ink = over(ink, [0.93, 0.55, 0.2], disc(x, y, left + side * 0.82, top + side * 0.18, side * 0.1));
            ink = over(ink, [0.62, 0.61, 0.57], tile(x, y, [words, cy + 30.0, (w as f32 - words) * 0.3, 14.0], 7.0));
        }
        ink
    })
}

/// A made-up banner with no see-through parts: a field of colour, three cards and a rising line.
fn banner(w: u32, h: u32) -> Vec<u8> {
    png(w, h, move |x, y| {
        let t = x / w as f32;
        let mut ink = [0.11 + 0.05 * t, 0.13 + 0.07 * t, 0.2 + 0.12 * t, 1.0];
        for i in 0..3 {
            let left = 28.0 + i as f32 * 118.0;
            ink = over(ink, [0.96, 0.95, 0.93], tile(x, y, [left, 40.0, 100.0, 100.0], 12.0) * 0.92);
            ink = over(ink, [[0.18, 0.44, 0.87], [0.23, 0.6, 0.36], [0.85, 0.51, 0.17]][i], tile(x, y, [left + 14.0, 96.0, 40.0 + i as f32 * 14.0, 26.0], 6.0));
            ink = over(ink, [0.72, 0.7, 0.65], tile(x, y, [left + 14.0, 58.0, 56.0, 9.0], 4.5));
        }
        let rise = 140.0 - (x - 400.0) * 0.55;
        if x > 400.0 && x < w as f32 - 28.0 {
            ink = over(ink, [0.95, 0.72, 0.28], 2.5 - (y - rise).abs());
        }
        ink
    })
}

/// A made-up icon a few pixels across: a dot on nothing.
fn icon(side: u32) -> Vec<u8> {
    let half = side as f32 / 2.0;
    png(side, side, move |x, y| {
        over(over([0.0; 4], [0.85, 0.3, 0.26], disc(x, y, half, half, half - 1.0)), [1.0, 1.0, 1.0], disc(x, y, half, half, half * 0.35))
    })
}

/// A made-up What's New entry that asks the most of the sheet: a long headline, a demo, five
/// features and a long list of the rest. Never shipped: `releases.json` has the real ones.
pub fn long_release() -> &'static crate::data::releases::Release {
    static LONG: std::sync::LazyLock<crate::data::releases::Release> = std::sync::LazyLock::new(|| {
        serde_json::from_value(serde_json::json!({
            "version": "9.9.0",
            "headline": "Every list, every pane and every sheet now answers to the keyboard alone",
            "hero": {
                "title": "Read a change one commit at a time",
                "body": "Changes steps through a request\u{2019}s commits with [ and ], in any of its three diff views, and remembers which you\u{2019}ve read.",
                "demo": "commit-by-commit"
            },
            "features": [
                { "title": "A reading order", "body": "Changes lists what changed again first, then the author\u{2019}s walkthrough.", "visual": "shape" },
                { "title": "Favourites, and a default reviewer among them", "body": "Star people in the picker to keep them at its top.", "visual": "reviewers" },
                { "title": "Panes that move", "body": "The sidebar and Ask slide open and closed, and the review beside them follows their edge.", "visual": "panes" },
                { "title": "Readable in every theme", "body": "Small and muted text meets contrast in all forty-one themes.", "visual": "themes" },
                { "title": "An agent on your own branch", "body": "Ask can edit and run commands in a checkout of a request of yours, and leaves pushing to you.", "visual": "agent-edits" }
            ],
            "also": [
                "Every control in a review is a Tab stop, on through the rows a long diff hasn\u{2019}t drawn yet.",
                "E resolves the thread the keys are on, or reopens it.",
                "A failed load of the changes or the conversation can be tried again from its card."
            ]
        }))
        .expect("the made-up release parses")
    });
    &LONG
}
