use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::models::{Discussion, FileDiff, Note, fnv1a};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewedRevision {
    pub head: Option<String>,
    pub paths: Option<BTreeSet<String>>,
}

pub struct Changes<'a> {
    pub head: Option<&'a str>,
    pub files: Option<&'a [FileDiff]>,
    pub complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Patch {
    Changed,
    New,
    Gone,
    Unviewed,
    Unavailable,
}

#[derive(Debug, Default)]
pub struct File {
    pub patch: Option<Patch>,
    pub current: Option<usize>,
    pub reply: Option<String>,
    pub older_thread: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    Reply,
    Changed,
    OlderThread,
    New,
    Gone,
    Unviewed,
    Unavailable,
}

impl File {
    pub fn reasons(&self) -> Vec<Reason> {
        let patch = self.patch.map(|patch| match patch {
            Patch::Changed => Reason::Changed,
            Patch::New => Reason::New,
            Patch::Gone => Reason::Gone,
            Patch::Unviewed => Reason::Unviewed,
            Patch::Unavailable => Reason::Unavailable,
        });
        let mut reasons: Vec<Reason> =
            [self.reply.as_ref().map(|_| Reason::Reply), patch, self.older_thread.as_ref().map(|_| Reason::OlderThread)].into_iter().flatten().collect();
        reasons.sort();
        reasons
    }

    pub fn thread(&self, reason: Reason) -> Option<&str> {
        match reason {
            Reason::Reply => self.reply.as_deref(),
            Reason::OlderThread => self.older_thread.as_deref(),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub enum Since {
    NoVerdict,
    UnknownHead,
    SameHead,
    Updated(Update),
}

#[derive(Debug, Default)]
pub struct Update {
    pub files: BTreeMap<String, File>,
    pub unchanged: usize,
    pub has_marks: bool,
    pub files_loaded: bool,
    pub files_complete: bool,
    pub paths_recorded: bool,
    pub threads_loaded: bool,
}

pub fn compare(
    review: Option<&ReviewedRevision>,
    changes: Changes<'_>,
    viewed: Option<&BTreeMap<String, i64>>,
    threads: Option<&[Discussion]>,
    me: Option<&str>,
    fresh: impl Fn(&Note) -> bool,
) -> Since {
    let Some(review) = review else { return Since::NoVerdict };
    let Some((before, head)) = review.head.as_deref().zip(changes.head) else { return Since::UnknownHead };
    if before == head {
        return Since::SameHead;
    }
    let mut update = Update {
        has_marks: viewed.is_some_and(|marks| !marks.is_empty()),
        files_loaded: changes.files.is_some(),
        files_complete: changes.complete,
        paths_recorded: review.paths.is_some(),
        threads_loaded: threads.is_some(),
        ..Update::default()
    };
    let files = changes.files.unwrap_or_default();
    let current: BTreeMap<_, _> = files.iter().enumerate().map(|(i, f)| (f.path(), i)).collect();
    for (i, file) in files.iter().enumerate() {
        let was = viewed.and_then(|marks| marks.get(&file.id()));
        let available = !file.missing && !file.diff.is_empty() && !file.too_large && !file.collapsed && was != Some(&fnv1a(""));
        let patch = if available && was == Some(&file.digest) {
            update.unchanged += 1;
            None
        } else if file.missing {
            Some(Patch::Unavailable)
        } else if review.paths.as_ref().is_some_and(|paths| !paths.contains(file.path())) {
            Some(Patch::New)
        } else if !available {
            Some(Patch::Unavailable)
        } else if was.is_some() {
            Some(Patch::Changed)
        } else {
            Some(Patch::Unviewed)
        };
        if let Some(patch) = patch {
            update.files.insert(file.path().into(), File { patch: Some(patch), current: Some(i), ..File::default() });
        }
    }
    if changes.complete
        && let Some(paths) = &review.paths
    {
        for path in paths.iter().filter(|path| !current.contains_key(path.as_str())) {
            update.files.insert(path.clone(), File { patch: Some(Patch::Gone), ..File::default() });
        }
    }
    if let Some(me) = me {
        for thread in threads.unwrap_or_default() {
            let Some(position) = thread.notes.iter().find(|n| !n.system).and_then(|n| n.position.as_ref()) else { continue };
            let Some(path) = position.new_path.as_ref().or(position.old_path.as_ref()) else { continue };
            let Some(mine) = thread.notes.iter().position(|n| !n.system && !n.pending && n.author.username == me) else { continue };
            let reply = thread.notes[mine + 1..].iter().any(|n| !n.system && !n.pending && n.author.username != me && fresh(n));
            let older = position.head_sha.as_deref().is_some_and(|at| at != head);
            if reply || older {
                let entry = update.files.entry(path.clone()).or_insert_with(|| File { current: current.get(path.as_str()).copied(), ..File::default() });
                if reply {
                    entry.reply.get_or_insert_with(|| thread.id.clone());
                }
                if older {
                    entry.older_thread.get_or_insert_with(|| thread.id.clone());
                }
            }
        }
    }
    Since::Updated(update)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    fn changes<'a>(head: &'a str, files: &'a [FileDiff]) -> Changes<'a> {
        Changes { head: Some(head), files: Some(files), complete: true }
    }

    fn review(paths: &[&str]) -> ReviewedRevision {
        ReviewedRevision { head: Some("before".into()), paths: Some(paths.iter().map(|path| path.to_string()).collect()) }
    }

    fn updated(since: Since) -> Update {
        match since {
            Since::Updated(update) => update,
            other => panic!("expected an update, got {other:?}"),
        }
    }

    #[test]
    fn nothing_recorded_cannot_be_compared() {
        let files = fixtures::filter_files(&["src/a.rs"]);
        assert!(matches!(compare(None, changes("now", &files), None, None, None, |_| false), Since::NoVerdict));
        let missing = ReviewedRevision { head: None, paths: None };
        assert!(matches!(compare(Some(&missing), changes("now", &files), None, None, None, |_| false), Since::UnknownHead));
    }

    #[test]
    fn the_same_head_is_not_a_return_after_a_push() {
        let files = fixtures::filter_files(&["src/a.rs"]);
        assert!(matches!(compare(Some(&review(&["src/a.rs"])), changes("before", &files), None, None, None, |_| false), Since::SameHead));
    }

    #[test]
    fn distinguishes_changed_new_gone_and_unchanged_patches() {
        let mut files = fixtures::filter_files(&["a.rs", "b.rs", "c.rs"]);
        let marks = BTreeMap::from([(files[0].id(), files[0].digest), (files[1].id(), files[1].digest)]);
        files[0].diff.push_str("+another line\n");
        files[0] = files[0].clone().prepared();
        let update = updated(compare(Some(&review(&["a.rs", "b.rs", "gone.rs"])), changes("now", &files), Some(&marks), None, None, |_| false));
        assert_eq!(update.unchanged, 1);
        assert_eq!(update.files.keys().map(String::as_str).collect::<Vec<_>>(), ["a.rs", "c.rs", "gone.rs"]);
        assert_eq!(update.files["a.rs"].patch, Some(Patch::Changed));
        assert_eq!(update.files["c.rs"].patch, Some(Patch::New), "new to this diff even if not new to the repository");
        assert_eq!(update.files["gone.rs"].patch, Some(Patch::Gone));
        assert_eq!(update.files["gone.rs"].current, None);
    }

    #[test]
    fn there_is_no_guess_when_viewed_marks_or_the_file_inventory_are_missing() {
        let files = fixtures::filter_files(&["a.rs"]);
        let review = ReviewedRevision { head: Some("before".into()), paths: None };
        let update = updated(compare(Some(&review), changes("now", &files), None, None, None, |_| false));
        assert!(!update.has_marks && !update.paths_recorded);
        assert_eq!(update.files["a.rs"].patch, Some(Patch::Unviewed));
        assert_eq!(update.unchanged, 0);
    }

    #[test]
    fn a_new_file_leaves_the_list_once_its_patch_is_viewed() {
        let files = fixtures::filter_files(&["a.rs"]);
        let marks = BTreeMap::from([(files[0].id(), files[0].digest)]);
        let update = updated(compare(Some(&review(&[])), changes("now", &files), Some(&marks), None, None, |_| false));
        assert!(update.files.is_empty());
        assert_eq!(update.unchanged, 1);
    }

    #[test]
    fn a_missing_patch_is_unavailable_even_when_new_and_has_its_own_digest() {
        let mut empty = fixtures::filter_files(&["a.rs"]).remove(0);
        empty.diff.clear();
        let empty = empty.prepared();
        assert!(empty.diff.is_empty());
        assert_eq!(empty.digest, fnv1a(""));
        let mut missing = empty.clone();
        missing.missing = true;
        let missing = missing.prepared();
        assert!(missing.diff.is_empty());
        assert_ne!(missing.digest, fnv1a(""));
        assert_ne!(missing.digest, empty.digest);
        let patch = fixtures::filter_files(&["b.rs"]).remove(0);
        assert_eq!(patch.digest, fnv1a(&patch.diff));
        let mut large = patch.clone();
        large.too_large = true;
        let large = large.prepared();
        assert_eq!(large.digest, fnv1a(&large.diff), "too_large keeps the patch digest");
        let update = updated(compare(Some(&review(&[])), changes("now", &[missing]), None, None, None, |_| false));
        assert_eq!(update.files["a.rs"].patch, Some(Patch::Unavailable));
        assert_eq!(update.unchanged, 0);
        let marks = BTreeMap::from([(empty.id(), fnv1a(""))]);
        let update = updated(compare(Some(&review(&["a.rs"])), changes("now", &[empty]), Some(&marks), None, None, |_| false));
        assert_eq!(update.files["a.rs"].patch, Some(Patch::Unavailable), "an empty digest mark never counts as viewed");
        let marks = BTreeMap::from([(patch.id(), fnv1a(""))]);
        let update = updated(compare(Some(&review(&["b.rs"])), changes("now", &[patch]), Some(&marks), None, None, |_| false));
        assert_eq!(update.files["b.rs"].patch, Some(Patch::Unavailable), "an empty digest mark never counts a patch as viewed");
    }

    #[test]
    fn a_rebase_that_changes_all_patch_digests_reopens_all_viewed_patches() {
        let paths = ["a.rs", "b.rs", "c.rs"];
        let files = fixtures::filter_files(&paths);
        let marks: BTreeMap<_, _> = files.iter().map(|file| (file.id(), file.digest)).collect();
        let rebased: Vec<_> = files
            .into_iter()
            .map(|mut file| {
                file.diff = file.diff.replacen("@@ -1,4 +1,", "@@ -2,4 +2,", 1);
                file.prepared()
            })
            .collect();
        let update = updated(compare(Some(&review(&paths)), changes("rebased", &rebased), Some(&marks), None, None, |_| false));
        assert_eq!(update.unchanged, 0);
        assert_eq!(update.files.len(), 3);
        assert!(update.files.values().all(|file| file.patch == Some(Patch::Changed)));
    }

    #[test]
    fn an_unseen_reply_and_older_thread_share_the_files_row() {
        let (_, diffs, threads) = fixtures::load();
        let (id, files) = diffs.iter().find(|(_, files)| files.first().is_some_and(|f| f.path() == "src/export/job.rs")).unwrap();
        let mut threads = threads[id].clone();
        let (review, files) = fixtures::since_review(files, &mut threads);
        let update = updated(compare(Some(&review), changes("now", &files), None, Some(&threads), Some("robin"), |n| n.id == 42));
        let file = &update.files["src/export/job.rs"];
        assert_eq!(file.reply.as_deref(), Some("t1"));
        assert_eq!(file.older_thread.as_deref(), Some("t1"));
        let seen = updated(compare(Some(&review), changes("now", &files), None, Some(&threads), Some("robin"), |_| false));
        assert!(seen.files["src/export/job.rs"].reply.is_none());
    }

    #[test]
    fn a_files_reasons_come_most_pressing_first() {
        let thread = || Some("t1".to_string());
        let file = File { patch: Some(Patch::Changed), current: Some(0), reply: thread(), older_thread: thread() };
        assert_eq!(file.reasons(), [Reason::Reply, Reason::Changed, Reason::OlderThread]);
        assert_eq!(file.thread(Reason::Reply), Some("t1"));
        assert_eq!(file.thread(Reason::Changed), None);
        let file = File { patch: Some(Patch::New), current: Some(0), reply: None, older_thread: thread() };
        assert_eq!(file.reasons(), [Reason::OlderThread, Reason::New]);
        let file = File { patch: Some(Patch::Unviewed), current: Some(0), reply: thread(), older_thread: None };
        assert_eq!(file.reasons(), [Reason::Reply, Reason::Unviewed]);
        assert!(File::default().reasons().is_empty());
    }

    #[test]
    fn legacy_comparison_anchors_and_viewed_marks_load_without_inventing_a_verdict() {
        let prefs: super::super::prefs::Prefs = serde_json::from_value(serde_json::json!({
            "reviewCheckpoints": {"request-url": "before"},
            "viewedFiles": {"request-id": {"a.rs→a.rs": 123}}
        }))
        .unwrap();
        assert_eq!(prefs.review_checkpoints["request-url"], "before");
        assert_eq!(prefs.viewed_files["request-id"]["a.rs→a.rs"], 123);
        assert!(prefs.reviewed_revisions.is_empty());
    }
}
