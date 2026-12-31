use chrono::Utc;

use super::diff::{DiffLine, LineKind};
use super::forge::Forge;
use super::gitlab::{ActivityNote, request_notes};
use super::models::*;

mod review_stacks {
    use super::super::stack::Direction;
    use super::*;
    use crate::data::{github, gitlab};

    fn request() -> MergeRequest {
        let (accounts, _, _) = crate::fixtures::load();
        accounts[&Forge::Gitlab].open[0].clone()
    }

    #[test]
    fn gitlab_filters_open_project_merge_requests_by_either_branch() {
        let item = request();
        assert_eq!(
            gitlab::stack_path(&item, Direction::Below, "exports/v2+csv"),
            "projects/fieldnotes%2Fledger/merge_requests?scope=all&state=opened&per_page=100&source_branch=exports%2Fv2%2Bcsv",
        );
        assert_eq!(
            gitlab::stack_path(&item, Direction::Above, "exports/v2+csv"),
            "projects/fieldnotes%2Fledger/merge_requests?scope=all&state=opened&per_page=100&target_branch=exports%2Fv2%2Bcsv",
        );
        let items = gitlab::stack_parts_from_json(
            br#"[{"iid":7,"title":"Export rows","web_url":"https://gitlab.example/fieldnotes/ledger/-/merge_requests/7",
            "state":"opened","draft":true,"work_in_progress":true,"source_branch":"exports/v2+csv","target_branch":"main",
            "source_project_id":8,"target_project_id":3}]"#,
        )
        .unwrap();
        assert_eq!(items[0].iid, "7");
        assert_eq!(items[0].source, "exports/v2+csv");
        assert_eq!(items[0].target, "main");
        assert_eq!(items[0].source_in_project, Some(false));
        assert_eq!(items[0].state_label(), "Draft");
    }

    #[test]
    fn github_filters_open_pulls_by_owner_qualified_head_or_base() {
        let item = request();
        assert_eq!(
            github::stack_path(&item, Direction::Below, "exports/v2+csv"),
            "repos/fieldnotes/ledger/pulls?state=open&per_page=100&head=fieldnotes%3Aexports%2Fv2%2Bcsv",
        );
        assert_eq!(
            github::stack_path(&item, Direction::Above, "exports/v2+csv"),
            "repos/fieldnotes/ledger/pulls?state=open&per_page=100&base=exports%2Fv2%2Bcsv",
        );
        let items = github::stack_parts_from_json(
            br#"[{"number":7,"title":"Export rows","html_url":"https://github.com/fieldnotes/ledger/pull/7",
            "state":"open","draft":false,"head":{"ref":"exports/v2+csv","repo":{"id":3}},
            "base":{"ref":"main","repo":{"id":3}}}]"#,
        )
        .unwrap();
        assert_eq!(items[0].iid, "7");
        assert_eq!(items[0].source, "exports/v2+csv");
        assert_eq!(items[0].target, "main");
        assert_eq!(items[0].source_in_project, Some(true));
        assert_eq!(items[0].state_label(), "Open");
    }

    #[test]
    fn opening_one_review_fills_places_for_other_loaded_parts_until_its_version_changes() {
        let _serial = crate::test_support::serial();
        let mut app = crate::app::App::default();
        crate::scene_review_stack(&mut app);
        let store = &mut app.store;
        let current = store.selected().unwrap().clone();
        let next = store.open().iter().find(|m| m.iid == "215").unwrap().clone();
        assert_eq!(store.review_stack(&current).place(&current.iid), Some((2, 4)));
        assert_eq!(store.review_stack(&next).place(&next.iid), Some((3, 4)));
        assert_eq!(store.review_stack(&next).parts.iter().filter(|p| store.loaded_stack_part(&next, p).is_some()).count(), 2);

        store.accounts.get_mut(&current.forge).unwrap().open.iter_mut().find(|m| m.id == current.id).unwrap().updated_at += chrono::Duration::seconds(1);
        assert_eq!(store.review_stack(&next).place(&next.iid), Some((2, 2)));
    }
}

#[test]
fn crlf_diff_splits_into_lines() {
    let crlf = DiffLine::parse("@@ -1,2 +1,2 @@\r\n-a\r\n+b\r\n c\r\n");
    assert_eq!(crlf.iter().map(|l| l.kind).collect::<Vec<_>>(), [LineKind::Hunk, LineKind::Removed, LineKind::Added, LineKind::Context]);
    assert_eq!(crlf.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["@@ -1,2 +1,2 @@", "a", "b", "c"]);
    assert_eq!((crlf[3].old_number, crlf[3].new_number), (Some(2), Some(2)));
}

mod held_replies {
    use std::rc::Rc;

    use serde_json::json;

    use super::*;
    use crate::app::{App, DraftKey};
    use crate::data::store::{Loadable, Msg};
    use crate::data::{github, gitlab, prefs};
    use crate::ui::detail::{ReviewAction, review_action};

    fn app() -> (App, MergeRequest) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut app = App::default();
        crate::fixture(&mut app);
        let item = app.store.selected().unwrap().clone();
        (app, item)
    }

    #[test]
    fn gitlab_replies_use_the_discussion_id_without_a_diff_position() {
        let _serial = crate::test_support::serial();
        let (app, item) = app();
        let thread = &app.store.discussions[&item.id].value().unwrap()[0];
        let (path, body) = gitlab::draft_reply_request(&item, thread, "That works.\nThanks!");
        assert_eq!(path, "projects/fieldnotes%2Fledger/merge_requests/214/draft_notes");
        assert_eq!(body, json!({ "note": "That works.\nThanks!", "in_reply_to_discussion_id": "t1" }));
    }

    #[test]
    fn github_opens_a_review_without_submitting_it_then_replies_by_review_and_thread_id() {
        let squeeze = |query: &str| query.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(
            squeeze(github::START_PENDING_REVIEW),
            "mutation($pull: ID!) { addPullRequestReview(input: { pullRequestId: $pull }) { pullRequestReview { id } } }"
        );
        assert_eq!(
            squeeze(github::DRAFT_REPLY),
            "mutation($review: ID!, $thread: ID!, $body: String!) { addPullRequestReviewThreadReply(input: { pullRequestReviewId: $review, pullRequestReviewThreadId: $thread, body: $body }) { comment { id fullDatabaseId } } }"
        );
        assert_eq!(github::database_id(&json!("3123456789")), Some(3_123_456_789));
        assert_eq!(github::database_id(&json!(3_123_456_789_i64)), Some(3_123_456_789));
    }

    #[test]
    fn the_reply_shortcut_adds_to_an_existing_review_and_posts_otherwise() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = app();
        let key = DraftKey::Reply(item.id.clone(), "t1".into());
        assert_eq!(review_action(&app, &key), ReviewAction::AddToReview);
        let mut threads = app.store.discussions[&item.id].value().unwrap().as_ref().clone();
        for thread in &mut threads {
            thread.notes.retain(|n| !n.pending);
        }
        app.store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(threads)));
        assert_eq!(review_action(&app, &key), ReviewAction::StartReview);

        // A forge that keeps a separate review can already have one with no notes.
        let threads = app.store.discussions[&item.id].value().unwrap().as_ref().clone();
        app.store.bg.inert = true;
        app.store.offline = false;
        app.store.discussions.insert(item.id.clone(), Loadable::Failed("Try again".into()));
        app.store.reload_details(&item);
        app.store.offline = true;
        app.store.bg.send(Msg::Threads { id: item.id.clone(), request: 1, result: Ok((threads, true)) });
        app.store.poll(0.0);
        assert_eq!(app.store.pending_count(&item), 0);
        assert_eq!(review_action(&app, &key), ReviewAction::AddToReview);
    }

    #[test]
    fn github_can_hold_replies_only_when_it_has_the_review_threads_id() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = app();
        for account in app.store.accounts.values_mut() {
            account.open.iter_mut().filter(|m| m.id == item.id).for_each(|m| m.forge = Forge::Github);
        }
        let mut threads = app.store.discussions[&item.id].value().unwrap().as_ref().clone();
        threads[0].id = "rc-1".into();
        threads[1].id = "ic-3".into();
        let review = DraftKey::Reply(item.id.clone(), "rc-1".into());
        let conversation = DraftKey::Reply(item.id.clone(), "ic-3".into());
        app.store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(threads.clone())));
        assert!(matches!(review_action(&app, &review), ReviewAction::PostOnly(Some(why)) if why.contains("Refresh")));
        assert!(matches!(review_action(&app, &conversation), ReviewAction::PostOnly(Some(why)) if why.contains("conversation comments")));
        threads[0].node_id = Some("PRRT_1".into());
        app.store.discussions.insert(item.id, Loadable::Loaded(Rc::new(threads)));
        assert_eq!(review_action(&app, &review), ReviewAction::AddToReview);
    }

    #[test]
    fn a_refused_held_reply_stays_in_its_box() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = app();
        let key = DraftKey::Reply(item.id.clone(), "t1".into());
        let count = app.store.pending_count(&item);
        app.replying.insert(format!("{}|t1", item.id));
        app.draft_mut(&key).text = "Please keep these words.".into();
        app.store.answer = Some(Err("Cannot add to your review".into()));
        app.hold(key.clone());
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while app.store.busy.is_some() && std::time::Instant::now() < until {
            app.store.poll(0.0);
            std::thread::yield_now();
        }
        assert!(app.settle_posts());
        assert_eq!(app.draft_text(&key), "Please keep these words.");
        assert!(app.replying.contains(&format!("{}|t1", item.id)));
        assert_eq!(app.store.pending_count(&item), count);
    }
}

#[test]
fn marker_before_a_combining_mark() {
    for (diff, want) in [("@@ -1 +1 @@\n+\u{301}x\n", "\u{301}x"), ("@@ -1 +1 @@\n+😀 \"é\"\n", "😀 \"é\"")] {
        let lines = DiffLine::parse(diff);
        let last = lines.last().unwrap();
        assert_eq!(last.kind, LineKind::Added, "{diff:?}");
        assert_eq!(last.text, want, "{diff:?}");
    }
}

#[test]
fn request_notes_match_whole_handles() {
    let note = |body: &str| vec![ActivityNote::new(body, Utc::now())];
    assert!(request_notes(&note("requested review from @alex.smith"), "alex").is_empty(), "@alex doesn't match @alex.smith");
    assert!(!request_notes(&note("requested review from @alex."), "alex").is_empty(), "@alex. matches");
    assert!(!request_notes(&note("requested review from @bo and @alex"), "alex").is_empty(), "@alex in a list");
    assert!(request_notes(&note("requested review from @bo and removed review request for @alex"), "alex").is_empty());
}

const PULL: &str = r#"
  {"id":"PR_1","number":7,"title":"t","url":"https://github.com/acme/web/pull/7",
   "createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-03T00:00:00Z","mergedAt":null,"closedAt":null,
   "state":"OPEN","isDraft":false,"headRefName":"f","baseRefName":"main","mergeStateStatus":"BEHIND",
   "totalCommentsCount":2,"body":"b","additions":1,"deletions":2,"changedFiles":1,
   "repository":{"nameWithOwner":"acme/web","name":"web"},"author":{"login":"ann","name":"Ann"},
   "reviewRequests":{"nodes":[{"requestedReviewer":{"login":"me","name":"Me"}},
                              {"requestedReviewer":{"slug":"core","name":"Core"}}]},
   "latestReviews":{"nodes":[{"state":"APPROVED","author":{"login":"me"}},
                             {"state":"CHANGES_REQUESTED","author":{"login":"bob"}}]},
   "labels":{"nodes":[{"name":"bug","color":"d73a4a"}]},
   "commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"FAILURE"}}}]},
   "timelineItems":{"nodes":[{},
     {"createdAt":"2026-01-01T01:00:00Z","actor":{"login":"ann"},"requestedReviewer":{"login":"me"}},
     {"createdAt":"2026-01-02T01:00:00Z","actor":{"login":"ann"},"requestedReviewer":{"slug":"core"}},
     {"createdAt":"2026-01-03T01:00:00Z","actor":{"login":"ann"},"requestedReviewer":{"login":"ME"}}]}}"#;

#[test]
fn github_pull_maps_onto_the_shared_model() {
    let pull = super::github::build_from_json(PULL, "me", false).expect("pull request decodes");
    assert_eq!(pull.my_state, ReviewState::Unreviewed, "a re-request puts it back to review");
    assert_eq!(pull.short_reference(), "web#7");
    assert_eq!(pull.kind(), Forge::Github);
    assert_eq!(pull.reference(), "#7");
    let project = pull.project_url().unwrap();
    assert!(pull.web_url.starts_with(&project) && project.ends_with('/'), "project URL for relative links");
    assert_eq!(pull.requested_at.to_rfc3339(), "2026-01-03T01:00:00+00:00");
    assert!(pull.was_re_requested(), "asked at the latest request naming me");
    assert_eq!(pull.reviewers.iter().map(|r| r.person.username.as_str()).collect::<Vec<_>>(), ["me", "core", "bob"]);
    assert_eq!(pull.pipeline, Some(PipelineStatus::Failed));
    assert_eq!(pull.merge_status.as_deref(), Some("need_rebase"));
    assert_eq!(pull.labels[0].color, "#d73a4a");
    assert_eq!(pull.labels[0].text_color, "#ffffff");
    assert_eq!(super::github::text_color("fbca04"), "#1f2328", "dark text on a light label");
}

#[test]
fn viewed_marks_saved_before_still_match() {
    assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325_u64 as i64);
    assert_eq!(fnv1a("foobar"), 0x8594_4171_f739_67e8_u64 as i64);
}

#[test]
fn swift_defaults_import() {
    let v = serde_json::json!({
        "hostname": "gitlab.example.com", "githubEnabled": false, "doneDays": 30, "activeForge": "github",
        "tabs": ["a", "b"], "lastSeen": {"a": 1.5}, "viewedFiles": {"a": {"x→x": -42}}, "appearance": "dark"
    });
    let p = super::prefs::from_swift(&v);
    assert_eq!(p.hostname, "gitlab.example.com");
    assert!(!p.github_enabled && p.gitlab_enabled);
    assert_eq!(p.done_days, 30);
    assert_eq!(p.active_forge, Forge::Github);
    assert_eq!(p.tabs, ["a", "b"]);
    assert_eq!(p.last_seen["a"], 1.5);
    assert_eq!(p.viewed_files["a"]["x→x"], -42);
    assert_eq!(p.appearance, super::prefs::Appearance::Dark);
}

#[test]
fn filter_matches_every_word() {
    let pull = super::github::build_from_json(PULL, "me", false).unwrap();
    assert!(super::store::matches(&pull, "web ann"));
    assert!(super::store::matches(&pull, "bug"));
    assert!(!super::store::matches(&pull, "web zed"));
}

#[test]
fn details_sections() {
    use super::markup::{Section, parse};
    let nested = parse(
        "Intro\n\n<details>\n<summary>🟡 Other (1)</summary><blockquote>\n\n<details>\n<summary>inner</summary>\n\nbody\n\n</details>\n\n</blockquote></details>\n\nAfter",
    );
    assert_eq!(nested.len(), 3, "{nested:?}");
    let Section::Details { summary, open, body } = &nested[1] else { panic!("{nested:?}") };
    assert_eq!(summary, "🟡 Other (1)");
    assert!(!open);
    let Some(Section::Details { summary: inner, .. }) = parse(body).into_iter().next() else { panic!("{body:?}") };
    assert_eq!(inner, "inner");

    assert_eq!(parse("<details open><summary>x</summary>y</details>"), vec![Section::Details { summary: "x".into(), open: true, body: "y".into() }]);
}

#[test]
fn html_becomes_markdown() {
    use super::markup::{Section, clean, parse};
    let fence = "```html\n<b>bold</b>\n```";
    assert_eq!(parse(fence), vec![Section::Markdown(fence.into())]);
    let Section::Markdown(list) = &parse("<ul><li>one <code>x</code></li><li>two</li></ul>")[0] else { panic!() };
    let items: Vec<&str> = list.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    assert_eq!(items, ["- one `x`", "- two"]);
    assert_eq!(
        clean(r#"<a href="https://c.dev/x"><img alt="Open" width="114" height="28" src="https://c.dev/o.png"></a>"#),
        "[![Open](https://c.dev/o.png){width=114 height=28}](https://c.dev/x)"
    );
}

#[test]
fn image_sizes_are_read() {
    let (text, sizes) = super::markup::strip_sizes("Before:\n![image.png](/uploads/abc/image.png){width=900 height=117} after ![ok](https://x.dev/b.svg) done");
    assert!(!text.contains("{width"), "{text}");
    assert!(sizes.iter().any(|(src, w, h)| src == "/uploads/abc/image.png" && *w == Some(900.0) && *h == Some(117.0)), "{sizes:?}");
    let (_, percent) = super::markup::strip_sizes(r#"![wide](/uploads/s/w.png){width="100%"}"#);
    assert!(percent.iter().all(|(_, w, _)| w.is_none()), "{percent:?}");
}

#[test]
fn image_sources_resolve() {
    use super::images::ImageSource;
    let base = Some("https://gitlab.com/group/sub/project");
    let upload = |p: &str, s: &str, f: &str| Some(ImageSource::Upload { project: p.into(), secret: s.into(), file: f.into() });
    assert_eq!(ImageSource::resolve("/uploads/s3cr3t/my%20shot.png", base), upload("group/sub/project", "s3cr3t", "my shot.png"));
    assert_eq!(ImageSource::resolve("https://gitlab.com/group/sub/project/-/uploads/s3cr3t/a.png", base), upload("group/sub/project", "s3cr3t", "a.png"));
    assert_eq!(ImageSource::resolve("/-/project/42/uploads/s3cr3t/a.png", base), upload("42", "s3cr3t", "a.png"));
    assert_eq!(ImageSource::resolve("https://example.com/a.png", base), Some(ImageSource::Web("https://example.com/a.png".into())));
}

mod mine {
    use crate::data::forge::Forge;
    use crate::data::mine::{Standing, Status, below, review_reason, stacks, status};
    use crate::data::models::*;
    use chrono::{Duration, Utc};

    fn request(iid: &str, title: &str, source: &str, target: &str) -> MergeRequest {
        let now = Utc::now();
        MergeRequest {
            id: format!("id-{iid}"),
            iid: iid.into(),
            title: title.into(),
            web_url: String::new(),
            project_path: "group/project".into(),
            project_name: "project".into(),
            author: Person::new("me", "Me Myself"),
            created_at: now,
            updated_at: now,
            merged_at: None,
            closed_at: None,
            state: "opened".into(),
            draft: false,
            source_branch: source.into(),
            target_branch: target.into(),
            merge_status: Some("not_approved".into()),
            comment_count: 0,
            description: String::new(),
            reviewers: vec![],
            approved_by: vec![],
            additions: 0,
            deletions: 0,
            file_count: 0,
            pipeline: Some(PipelineStatus::Success),
            labels: vec![],
            requested_at: now,
            first_requested_at: now,
            requested_by: None,
            requested_at_is_guess: true,
            my_state: ReviewState::Unknown,
            forge: Forge::Gitlab,
            unresolved_threads: Some(0),
            failed_job: None,
            auto_merge: false,
            merge_method: None,
            my_review_at: None,
            pushed_since_review: None,
            head_sha: None,
            source_project: None,
            default_branch: None,
            host: None,
        }
    }

    fn reviewer(name: &str, state: ReviewState) -> Reviewer {
        Reviewer { person: Person::new(&name.to_lowercase(), name), state, approved: state == ReviewState::Approved, kind: ReviewerKind::Person }
    }

    fn approved(mut m: MergeRequest) -> MergeRequest {
        m.reviewers = vec![reviewer("Maya Lind", ReviewState::Approved)];
        m.approved_by = vec!["maya".into()];
        m.merge_status = Some("mergeable".into());
        m
    }

    #[test]
    fn a_quiet_request_offers_to_ask_its_waiting_reviewers_again() {
        use crate::data::mine::{ask_again, explain};
        let mut asked = approved(request("1", "One", "a", "main"));
        asked.reviewers.push(reviewer("Tomás Varga", ReviewState::Unreviewed));
        let waiting = status(&asked, None);
        assert!(ask_again(&asked, &waiting).is_empty(), "a request still fresh isn't nagged");

        asked.updated_at = Utc::now() - Duration::days(4);
        let quiet = status(&asked, None);
        assert_eq!(quiet.standing, Standing::Quiet);
        let who: Vec<String> = ask_again(&asked, &quiet).into_iter().map(|r| r.person.name).collect();
        assert_eq!(who, ["Tomás Varga"], "only the one still to review, not Maya who approved");
        assert!(explain(&asked, &quiet, None, None, false).contains("Ask again"));

        asked.auto_merge = true;
        assert!(ask_again(&asked, &status(&asked, None)).is_empty(), "auto-merge says it merges by itself; nothing to ask");
    }

    #[test]
    fn gitlabs_capitals_say_where_a_request_stands() {
        let said = |word: &str| {
            let raw = serde_json::json!({
                "id": "1", "iid": "1", "title": "One", "webUrl": "https://gitlab.example/g/p/-/merge_requests/1",
                "createdAt": Utc::now(), "updatedAt": Utc::now(), "state": "opened", "draft": false,
                "sourceBranch": "a", "targetBranch": "main", "detailedMergeStatus": word,
                "project": { "fullPath": "g/p", "name": "p" }, "reviewers": { "nodes": [] },
                "approvedBy": { "nodes": [{ "username": "maya" }] }, "notes": { "nodes": [] },
            });
            crate::data::gitlab::request_from_json(&raw.to_string()).expect("a request")
        };
        assert_eq!(status(&said("MERGEABLE"), None).standing, Standing::Ready);
        assert_eq!(status(&said("CONFLICT"), None).step, "Has conflicts");
        let behind = said("NEED_REBASE");
        assert_eq!(status(&behind, None).step, "Needs a rebase");
        assert!(crate::data::mine::needs_update(&behind));
    }

    #[test]
    fn a_branch_behind_its_target_is_offered_an_update() {
        use crate::data::mine::{explain, needs_update};
        let mut behind = approved(request("1", "One", "a", "main"));
        assert!(!needs_update(&behind));
        behind.merge_status = Some("need_rebase".into());
        let st = status(&behind, None);
        assert_eq!((st.standing, st.step.as_str()), (Standing::NeedsYou, "Needs a rebase"));
        assert!(needs_update(&behind));
        assert!(explain(&behind, &st, None, None, false).contains("Rebase it"));
        behind.forge = Forge::Github;
        assert!(explain(&behind, &st, None, None, false).contains("Update the branch"), "GitHub's word for it");
        behind.merge_status = Some("conflict".into());
        assert!(!needs_update(&behind), "a conflict needs a person, not a button");
        behind.merge_status = Some("need_rebase".into());
        behind.state = "closed".into();
        assert!(!needs_update(&behind));
    }

    #[test]
    fn github_keeps_reviewers_who_reviewed() {
        use crate::data::mine::can_remove;
        let mut item = request("1", "One", "a", "main");
        let (asked, done) = (reviewer("Sam", ReviewState::Unreviewed), reviewer("Maya", ReviewState::Approved));
        assert!(can_remove(&item, &asked) && can_remove(&item, &done));
        item.forge = Forge::Github;
        assert!(can_remove(&item, &asked));
        assert!(!can_remove(&item, &done));
    }

    #[test]
    fn editing_a_title_keeps_a_gitlab_drafts_prefix() {
        use crate::data::mine::{edited_title, title_parts};
        let mut item = request("1", "Draft: Cache tenant settings", "a", "main");
        item.draft = true;
        assert_eq!(title_parts(&item), ("Draft: ", "Cache tenant settings"));
        assert_eq!(edited_title(&item, "  Cache settings per request "), "Draft: Cache settings per request");
        for (title, prefix) in [("[Draft] x", "[Draft] "), ("(draft)x", "(draft)"), ("WIP: x", "WIP: "), ("Draft - x", "Draft - ")] {
            item.title = title.into();
            assert_eq!(title_parts(&item).0, prefix, "{title}");
        }
        item.draft = false;
        item.title = "Draft: notes on drafts".into();
        assert_eq!(title_parts(&item), ("", "Draft: notes on drafts"));
        // GitHub keeps the flag apart from the title.
        item.draft = true;
        item.forge = Forge::Github;
        assert_eq!(edited_title(&item, "Draft: x"), "Draft: x");
        assert_eq!(title_parts(&item).0, "");
    }

    #[test]
    fn whose_move_it_is() {
        let plain = request("1", "One", "a", "main");
        assert_eq!(status(&plain, None).step, "No reviewers yet");

        let ready = approved(plain.clone());
        let st = status(&ready, None);
        assert_eq!((st.standing, st.step.as_str()), (Standing::Ready, "Approved by 1 · ready to merge"));

        let mut asked = ready.clone();
        asked.reviewers.push(reviewer("Tomás Varga", ReviewState::Unreviewed));
        let st = status(&asked, None);
        assert_eq!(st.standing, Standing::Waiting);
        assert!(st.step.starts_with("Waiting on Tomás"), "{}", st.step);

        let mut quiet = asked.clone();
        quiet.updated_at = Utc::now() - Duration::days(4);
        assert_eq!(status(&quiet, None).standing, Standing::Quiet);

        let mut chatty = ready.clone();
        chatty.unresolved_threads = Some(1);
        let st = status(&chatty, None);
        assert_eq!((st.standing, st.step.as_str()), (Standing::Ready, "1 thread open · ready to merge"));
        assert_eq!(crate::data::mine::walk_step(Some(&chatty), "main", &[&chatty]), crate::data::mine::WalkStep::Merge);
        for forge_says in [Some("discussions_not_resolved"), Some("checking"), None] {
            chatty.merge_status = forge_says.map(String::from);
            let st = status(&chatty, None);
            assert_eq!((st.standing, st.step.as_str()), (Standing::Ready, "1 thread open · ready to merge"), "{forge_says:?}");
        }
        chatty.approved_by.clear();
        chatty.reviewers.clear();
        assert_eq!(status(&chatty, None).standing, Standing::Waiting, "without an approval it waits");

        let mut changes = asked.clone();
        changes.reviewers[1].state = ReviewState::RequestedChanges;
        changes.unresolved_threads = Some(2);
        let st = status(&changes, None);
        assert_eq!((st.standing, st.step.as_str()), (Standing::NeedsYou, "Tomás asked for changes · 2 threads open"));

        let mut failed = ready.clone();
        failed.pipeline = Some(PipelineStatus::Failed);
        failed.failed_job = Some("lint".into());
        assert_eq!(status(&failed, None).step, "Pipeline failed · lint");

        let mut conflict = ready.clone();
        conflict.merge_status = Some("conflict".into());
        assert_eq!(status(&conflict, None).standing, Standing::NeedsYou);

        let mut draft = failed.clone();
        draft.draft = true;
        assert_eq!(status(&draft, None).standing, Standing::Draft);
    }

    #[test]
    fn a_ready_request_on_an_unmerged_one_is_held() {
        let bottom = approved(request("1", "Paging 1: columns", "paging-1", "main"));
        let top = approved(request("2", "Paging 2: endpoint", "paging-2", "paging-1"));
        let all = [&bottom, &top];
        assert!(below(&bottom, &all).is_none());
        let st = status(&top, below(&top, &all));
        assert_eq!((st.standing, st.step.as_str()), (Standing::Held, "Approved by 1 · held until !1 merges"));
        assert!(st.standing.group() == Standing::Waiting && !st.standing.on_me());
    }

    #[test]
    fn only_a_ready_request_depends_on_what_it_sits_on() {
        let bottom = request("1", "Paging 1: columns", "paging-1", "main");
        let mut item = request("2", "Paging 2: endpoint", "paging-2", "paging-1");
        let merges: [Option<&str>; 10] = [
            None,
            Some("conflict"),
            Some("need_rebase"),
            Some("mergeable"),
            Some("discussions_not_resolved"),
            Some("checking"),
            Some("unchecked"),
            Some("approvals_syncing"),
            Some("not_approved"),
            Some("something_else"),
        ];
        let pipelines: [Option<PipelineStatus>; 8] = [
            None,
            Some(PipelineStatus::Success),
            Some(PipelineStatus::Failed),
            Some(PipelineStatus::Running),
            Some(PipelineStatus::Pending),
            Some(PipelineStatus::Canceled),
            Some(PipelineStatus::Skipped),
            Some(PipelineStatus::Manual),
        ];
        let reviewer_sets: [fn() -> Vec<Reviewer>; 5] = [
            Vec::new,
            || vec![reviewer("Sam Achebe", ReviewState::Unreviewed)],
            || vec![reviewer("Maya Lind", ReviewState::Approved)],
            || vec![reviewer("Tomás Varga", ReviewState::RequestedChanges)],
            || vec![reviewer("Sam Achebe", ReviewState::Unreviewed), reviewer("Maya Lind", ReviewState::Approved)],
        ];
        let approvals: [&[&str]; 3] = [&[], &["maya"], &["maya", "sam"]];
        let threads = [None, Some(0), Some(2)];
        let now = Utc::now();
        let updated = [Duration::minutes(90), Duration::seconds(30), Duration::days(5), Duration::hours(1)];
        let mut seen: Vec<Standing> = Vec::new();
        let mut checked = 0;
        for draft in [false, true] {
            item.draft = draft;
            for (m, merge_status) in merges.iter().enumerate() {
                item.merge_status = merge_status.map(str::to_string);
                for (p, pipeline) in pipelines.iter().enumerate() {
                    item.pipeline = *pipeline;
                    for (f, failed_job) in [None, Some("lint".to_string())].into_iter().enumerate() {
                        item.failed_job = failed_job;
                        for (r, reviewers) in reviewer_sets.iter().enumerate() {
                            item.reviewers = reviewers();
                            for (a, approved_by) in approvals.iter().enumerate() {
                                item.approved_by = approved_by.iter().map(|name| name.to_string()).collect();
                                for (u, unresolved) in threads.into_iter().enumerate() {
                                    item.unresolved_threads = unresolved;
                                    for auto_merge in [false, true] {
                                        item.auto_merge = auto_merge;
                                        for (t, ago) in updated.into_iter().enumerate() {
                                            item.updated_at = now - ago;
                                            let alone = status(&item, None);
                                            let on_top = status(&item, Some(&bottom));
                                            let Status { standing: _, step: _ } = &alone;
                                            if alone.standing != Standing::Ready {
                                                assert_eq!(
                                                    on_top, alone,
                                                    "draft {draft}, merge {m}, pipeline {p}, failed_job {f}, reviewers {r}, approved_by {a}, threads {u}, auto_merge {auto_merge}, updated {t}"
                                                );
                                            } else {
                                                assert_eq!(on_top.standing, Standing::Held);
                                            }
                                            if !seen.contains(&alone.standing) {
                                                seen.push(alone.standing);
                                            }
                                            checked += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for standing in [Standing::Ready, Standing::NeedsYou, Standing::Waiting, Standing::Quiet, Standing::Draft] {
            assert!(seen.contains(&standing), "{standing:?} never came up");
        }
        println!("{checked} combinations");
    }

    #[test]
    fn merging_a_stack_goes_one_ready_part_at_a_time() {
        use crate::data::mine::{WalkStep, walk_step};
        let bottom = approved(request("1", "Paging 1", "paging-1", "main"));
        let mut next = approved(request("2", "Paging 2", "paging-2", "paging-1"));
        assert_eq!(walk_step(None, "main", &[]), WalkStep::Done);
        assert_eq!(walk_step(Some(&next), "main", &[&bottom, &next]), WalkStep::Wait);
        assert_eq!(walk_step(Some(&next), "main", &[&next]), WalkStep::Retarget("main".into()));
        next.target_branch = "main".into();
        assert_eq!(walk_step(Some(&next), "main", &[&next]), WalkStep::Merge);
        next.merge_status = Some("ci_still_running".into());
        next.pipeline = Some(PipelineStatus::Running);
        assert_eq!(walk_step(Some(&next), "main", &[&next]), WalkStep::Wait);
        next.pipeline = Some(PipelineStatus::Failed);
        assert_eq!(walk_step(Some(&next), "main", &[&next]), WalkStep::Stop("Pipeline failed".into()));
        next.pipeline = Some(PipelineStatus::Success);
        next.reviewers.push(reviewer("Sam Achebe", ReviewState::Unreviewed));
        assert!(matches!(walk_step(Some(&next), "main", &[&next]), WalkStep::Stop(why) if why.starts_with("Waiting on Sam")));
        next.reviewers.pop();
        next.draft = true;
        assert!(matches!(walk_step(Some(&next), "main", &[&next]), WalkStep::Stop(_)));
    }

    #[test]
    fn auto_merge_shows_in_the_step() {
        let mut m = request("1", "One", "a", "main");
        m.reviewers = vec![reviewer("Tomás Varga", ReviewState::Unreviewed)];
        m.auto_merge = true;
        let st = status(&m, None);
        assert_eq!(st.standing, Standing::Waiting);
        assert!(st.step.starts_with("Auto-merge on · waiting on Tomás"), "{}", st.step);
    }

    #[test]
    fn stacks_follow_branches_within_a_project() {
        let a = request("10", "Paging 1: columns", "paging-1", "main");
        let b = request("11", "Paging 2: endpoint", "paging-2", "paging-1");
        let c = request("12", "Paging 3: client", "paging-3", "paging-2");
        let alone = request("13", "Something else", "other", "main");
        let mut elsewhere = request("14", "Paging 9", "paging-9", "paging-3");
        elsewhere.project_path = "group/another".into();
        let mut merged = request("15", "Paging 0", "paging-0", "paging-3");
        merged.state = "merged".into();
        let found = stacks(&[&c, &alone, &a, &elsewhere, &b, &merged]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].ids, ["id-10", "id-11", "id-12"]);
        assert_eq!((found[0].key.as_str(), found[0].name.as_str()), ("id-10", "Paging"));
    }

    #[test]
    fn a_stack_with_nothing_in_common_takes_its_branch_name() {
        let a = request("1", "Add columns", "feature", "main");
        let b = request("2", "Use them", "feature-2", "feature");
        assert_eq!(stacks(&[&a, &b])[0].name, "feature");
    }

    #[test]
    fn two_requests_targeting_each_other_are_no_stack() {
        let a = request("1", "A", "x", "y");
        let b = request("2", "B", "y", "x");
        assert!(stacks(&[&a, &b]).is_empty());
    }

    #[test]
    fn review_rows_say_who_asked_or_what_i_said() {
        let mut m = request("1", "One", "a", "main");
        m.author = Person::new("maya", "Maya Lind");
        m.my_state = ReviewState::Unreviewed;
        assert_eq!(review_reason(&m).as_deref(), Some("Maya opened this"));
        m.requested_at_is_guess = false;
        m.requested_by = Some(Person::new("sam", "Sam Achebe"));
        assert_eq!(review_reason(&m).as_deref(), Some("Sam asked for your review"));
        m.first_requested_at = m.requested_at - Duration::hours(5);
        assert_eq!(review_reason(&m).as_deref(), Some("Sam asked again"));
        m.my_state = ReviewState::Approved;
        assert_eq!(review_reason(&m).as_deref(), Some("You approved"));
        m.state = "merged".into();
        assert_eq!(review_reason(&m), None);
    }

    #[test]
    fn a_row_gives_its_reason_a_line_only_when_it_is_news() {
        use crate::data::mine::news_reason;
        let mut m = request("1", "One", "a", "main");
        m.author = Person::new("maya", "Maya Lind");
        m.my_state = ReviewState::Unreviewed;
        m.requested_at_is_guess = true;
        assert_eq!(news_reason(&m), None, "opened by its author: the meta line says so");
        m.requested_at_is_guess = false;
        m.requested_by = Some(Person::new("maya", "Maya Lind"));
        assert_eq!(news_reason(&m), None, "asked by its author");
        m.requested_by = Some(Person::new("sam", "Sam Achebe"));
        assert_eq!(news_reason(&m).as_deref(), Some("Sam asked for your review"), "asked by someone else");
        m.requested_by = Some(Person::new("maya", "Maya Lind"));
        m.first_requested_at = m.requested_at - Duration::hours(5);
        assert_eq!(news_reason(&m).as_deref(), Some("Maya asked again"));
        m.my_state = ReviewState::Approved;
        assert_eq!(news_reason(&m), None, "what I said is the row's mark");
    }
}

mod mine_list {
    use crate::data::forge::Forge;
    use crate::data::mine::Standing;
    use crate::data::prefs;
    use crate::data::store::{MineLine, QueueMode, Rail, Store};

    fn store() -> Store {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (mut accounts, diffs, threads) = crate::fixtures::load();
        crate::test_support::with_heads(&mut accounts);
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        crate::test_support::read_at_their_heads(&mut store);
        store.forge = Forge::Gitlab;
        store.mode = QueueMode::Mine;
        store
    }

    fn shape(store: &Store) -> Vec<String> {
        store
            .mine_lines()
            .into_iter()
            .map(|line| match line {
                MineLine::Header(t) => format!("# {t}"),
                MineLine::Item { item, rail: None, place: None, .. } => item.iid,
                MineLine::Item { item, place: Some((at, of)), .. } => format!("{} ({at} of {of})", item.iid),
                MineLine::Item { item, rail: Some(Rail { first, last }), .. } => {
                    format!("{}{}{}", if first { "┌" } else { "│" }, item.iid, if last { "┘" } else { "" })
                }
                MineLine::StackHead { name, count, open, merging, .. } => {
                    format!("{} {name} ({count}){}", if open { "v" } else { ">" }, if merging { " merging" } else { "" })
                }
                MineLine::Folded { text, rail, .. } => format!("{}{text}", if rail.last { "└ " } else { "│ " }),
                MineLine::Whole { name, text, .. } => format!("> {name}: {text}"),
            })
            .collect()
    }

    #[test]
    fn a_stack_shows_what_is_on_me_and_folds_the_rest() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        assert_eq!(
            shape(&store),
            [
                "# Your move",
                "231",
                "> Ledger paging (4)",
                "┌240",
                "└ 3 more · 1 held, 1 waiting, 1 draft",
                "92",
                "90",
                "# Waiting on reviewers",
                "307",
                "> Exports rework: Stack of 2 · 1 waiting, 1 draft",
                "# Drafts",
                "233",
            ]
        );
        assert_eq!(store.count(QueueMode::Mine), 4);

        let third = store.mine().iter().find(|m| m.iid == "242").unwrap().id.clone();
        store.selected_id = Some(third);
        assert_eq!(shape(&store)[2..7], ["> Ledger paging (4)", "┌240", "│ 1 more · 1 held", "│242", "└ 1 more · 1 draft"]);

        store.unfold_stacks(true);
        assert_eq!(shape(&store)[2..7], ["v Ledger paging (4)", "┌240", "│241", "│242", "│243┘"]);
        assert!(shape(&store).iter().any(|l| l.starts_with("> Exports rework")), "only the selected stack opens");
        store.unfold_stacks(false);
        store.selected_id = None;
        store.unfold_stacks(true);
        let all = shape(&store);
        let exports = all.iter().position(|l| l == "v Exports rework (2)").expect("with nothing selected, every stack opens");
        assert_eq!(all[exports + 1..exports + 3], ["┌61", "│62┘"]);
    }

    #[test]
    fn merging_a_stack_starts_at_a_ready_bottom_and_stops_where_someone_is_needed() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let id = |store: &Store, iid: &str| store.mine().iter().find(|m| m.iid == iid).unwrap().clone();

        store.merge_stack(&id(&store, "241"));
        store.merge_stack(&id(&store, "61"));
        assert!(!store.walking());

        store.merge_stack(&id(&store, "240"));
        let walk = store.walk_of(&id(&store, "243").id).expect("every part of the stack is in the walk");
        assert_eq!((walk.ids.len(), walk.target.as_str()), (4, "main"));
        assert!(shape(&store).contains(&"> Ledger paging (4) merging".to_string()));

        fn gitlab(store: &mut Store) -> &mut crate::data::store::Account {
            store.accounts.get_mut(&Forge::Gitlab).unwrap()
        }
        gitlab(&mut store).mine.retain(|m| m.iid != "240");
        gitlab(&mut store).mine.iter_mut().find(|m| m.iid == "241").unwrap().target_branch = "main".into();
        store.advance_walks();
        assert!(store.walking());
        gitlab(&mut store).mine.retain(|m| m.iid != "241");
        gitlab(&mut store).mine.iter_mut().find(|m| m.iid == "242").unwrap().target_branch = "main".into();
        store.advance_walks();
        assert!(!store.walking());
        assert!(store.toast.as_deref().is_some_and(|t| t.starts_with("Stopped merging the stack at !242: Waiting on Samuel")), "{:?}", store.toast);
    }

    #[test]
    fn a_part_that_leaves_without_the_walk_merging_it_ends_the_walk() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let bottom = store.mine().iter().find(|m| m.iid == "240").unwrap().clone();
        store.merge_stack(&bottom);
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine.retain(|m| m.iid != "240" && m.iid != "241");
        store.advance_walks();
        assert!(!store.walking());
        assert_eq!(store.toast.as_deref(), Some("Stopped merging the stack: a part was closed or merged somewhere else"));
    }

    #[test]
    fn a_walk_whose_only_part_merged_is_done() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let bottom = store.mine().iter().find(|m| m.iid == "240").unwrap().clone();
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine.retain(|m| !m.title.starts_with("Ledger paging") || m.iid == "240" || m.iid == "241");
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine.iter_mut().find(|m| m.iid == "241").unwrap().draft = true;
        store.merge_stack(&bottom);
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine.retain(|m| m.iid != "240");
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine.iter_mut().find(|m| m.iid == "241").unwrap().target_branch = "main".into();
        store.advance_walks();
        assert!(!store.walking());
        assert!(store.toast.as_deref().is_some_and(|t| t.starts_with("Stopped merging the stack at !241: Draft")), "{:?}", store.toast);
    }

    #[test]
    fn a_filter_makes_the_list_flat() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        store.mine_filter = Some(Standing::Waiting);
        assert_eq!(shape(&store), ["# Waiting", "307", "241 (2 of 4)", "61 (1 of 2)", "242 (3 of 4)"]);
        assert_eq!(store.mine_count(Standing::Waiting), 4);
        store.mine_filter = None;
        store.filter = "offset".into();
        assert_eq!(shape(&store), ["# Matches", "243 (4 of 4)"]);
    }
}

mod inbox {
    use std::collections::{BTreeMap, HashSet};

    use chrono::{Duration, Utc};

    use crate::data::forge::Forge;
    use crate::data::inbox::{CAP, Event, Kind, Level, Look, Snapshot, add, detect, notices, prune};
    use crate::data::models::*;

    fn request(iid: &str, author: &str) -> MergeRequest {
        let now = Utc::now() - Duration::hours(1);
        MergeRequest {
            id: format!("id-{iid}"),
            iid: iid.into(),
            title: format!("Request {iid}"),
            web_url: format!("https://example.com/{iid}"),
            project_path: "group/project".into(),
            project_name: "project".into(),
            author: Person::new(author, author),
            created_at: now,
            updated_at: now,
            merged_at: None,
            closed_at: None,
            state: "opened".into(),
            draft: false,
            source_branch: format!("branch-{iid}"),
            target_branch: "main".into(),
            merge_status: Some("not_approved".into()),
            comment_count: 0,
            description: String::new(),
            reviewers: vec![],
            approved_by: vec![],
            additions: 0,
            deletions: 0,
            file_count: 0,
            pipeline: Some(PipelineStatus::Success),
            labels: vec![],
            requested_at: now,
            first_requested_at: now,
            requested_by: Some(Person::new(author, "Maya Lind")),
            requested_at_is_guess: false,
            my_state: ReviewState::Unreviewed,
            forge: Forge::Gitlab,
            unresolved_threads: Some(0),
            failed_job: None,
            auto_merge: false,
            merge_method: None,
            my_review_at: None,
            pushed_since_review: None,
            head_sha: None,
            source_project: None,
            default_branch: None,
            host: None,
        }
    }

    fn own(iid: &str) -> MergeRequest {
        let mut m = request(iid, "me");
        m.my_state = ReviewState::Unknown;
        m.requested_by = None;
        m.reviewers = ["maya", "sam"]
            .iter()
            .map(|u| Reviewer { person: Person::new(u, &format!("{u} name")), state: ReviewState::Unreviewed, approved: false, kind: ReviewerKind::Person })
            .collect();
        m
    }

    fn approve(m: &mut MergeRequest, who: &str) {
        let r = m.reviewers.iter_mut().find(|r| r.person.username == who).unwrap();
        r.state = ReviewState::Approved;
        r.approved = true;
        m.approved_by.push(who.into());
    }

    struct Queue {
        open: Vec<MergeRequest>,
        mine: Vec<MergeRequest>,
        ended: Vec<MergeRequest>,
        capped: bool,
        mine_failed: bool,
    }

    impl Queue {
        fn new(open: Vec<MergeRequest>, mine: Vec<MergeRequest>) -> Queue {
            Queue { open, mine, ended: vec![], capped: false, mine_failed: false }
        }
    }

    fn run(prev: &Snapshot, q: &Queue, merged_here: &HashSet<String>) -> (Snapshot, Vec<Event>) {
        let look =
            Look { forge: Forge::Gitlab, me: "me", open: &q.open, mine: (!q.mine_failed).then_some(q.mine.as_slice()), mine_capped: q.capped, ended: &q.ended };
        detect(prev, &[look], merged_here, Utc::now())
    }

    fn kinds(events: &[Event]) -> Vec<(String, Kind, String)> {
        events.iter().map(|e| (e.request.clone(), e.kind, e.title.clone())).collect()
    }

    #[test]
    fn the_first_look_finds_nothing() {
        let q = Queue::new(vec![request("1", "maya")], vec![own("2")]);
        let (snapshot, events) = run(&Snapshot::default(), &q, &HashSet::new());
        assert!(events.is_empty(), "{events:?}");
        assert!(snapshot.review_forges.contains(&Forge::Gitlab) && snapshot.mine_forges.contains(&Forge::Gitlab));
        assert_eq!((snapshot.reviews.len(), snapshot.mine.len()), (1, 1));
    }

    #[test]
    fn a_list_cut_short_says_nothing_about_what_left_it() {
        let none = HashSet::new();
        let mut q = Queue::new(vec![], vec![own("2"), own("3")]);
        let (snapshot, _) = run(&Snapshot::default(), &q, &none);
        q.mine.pop();
        q.capped = true;
        let (_, events) = run(&snapshot, &q, &none);
        assert!(events.is_empty(), "{events:?}");
        q.capped = false;
        assert_eq!(run(&snapshot, &q, &none).1.len(), 1);
    }

    #[test]
    fn each_change_is_found_once() {
        let none = HashSet::new();
        let mut q = Queue::new(vec![request("1", "maya")], vec![own("2"), own("3"), own("4"), own("5"), own("6")]);
        let (snapshot, _) = run(&Snapshot::default(), &q, &none);

        q.open.push(request("7", "sam"));
        approve(&mut q.mine[0], "maya");
        q.mine[1].reviewers[0].state = ReviewState::RequestedChanges;
        q.mine[2].pipeline = Some(PipelineStatus::Failed);
        q.mine[2].failed_job = Some("test:integration".into());
        q.mine[3].unresolved_threads = Some(2);
        approve(&mut q.mine[4], "maya");
        approve(&mut q.mine[4], "sam");
        q.mine[4].merge_status = Some("mergeable".into());
        let (snapshot, events) = run(&snapshot, &q, &none);
        assert_eq!(
            kinds(&events),
            [
                ("id-7".to_string(), Kind::ReviewAsked, "Maya Lind asked for your review".to_string()),
                ("id-2".into(), Kind::Approved, "maya name approved".into()),
                ("id-3".into(), Kind::ChangesRequested, "maya name asked for changes".into()),
                ("id-4".into(), Kind::PipelineFailed, "Pipeline failed · test:integration".into()),
                ("id-5".into(), Kind::Threads, "2 new threads".into()),
                ("id-6".into(), Kind::Ready, "Ready to merge".into()),
            ]
        );
        assert_eq!(events[0].reference, "project!7");
        assert_eq!(events[3].target, crate::data::inbox::Target::Pipeline(Some("test:integration".into())));
        assert_eq!(events[4].target, crate::data::inbox::Target::OpenThread);

        let (snapshot, events) = run(&snapshot, &q, &none);
        assert!(events.is_empty(), "{events:?}");

        let mut merged = q.mine.remove(4);
        merged.state = "merged".into();
        q.ended.push(merged);
        let gone = q.mine.remove(0);
        let (snapshot, events) = run(&snapshot, &q, &none);
        assert_eq!(kinds(&events), [("id-2".to_string(), Kind::Closed, "Merged or closed".to_string()), ("id-6".into(), Kind::Closed, "Merged".into())]);
        assert!(!snapshot.mine.contains_key(&gone.id));
    }

    #[test]
    fn a_re_request_is_news_and_a_guessed_time_is_not() {
        let none = HashSet::new();
        let mut q = Queue::new(vec![request("1", "maya")], vec![]);
        let (snapshot, _) = run(&Snapshot::default(), &q, &none);

        q.open[0].requested_at += Duration::seconds(30);
        let (snapshot, events) = run(&snapshot, &q, &none);
        assert!(events.is_empty());

        let mut guessed = q.open[0].clone();
        guessed.requested_at = Utc::now();
        guessed.requested_at_is_guess = true;
        let (_, events) = run(&snapshot, &Queue::new(vec![guessed], vec![]), &none);
        assert!(events.is_empty());

        q.open[0].requested_at += Duration::hours(2);
        let (snapshot, events) = run(&snapshot, &q, &none);
        assert_eq!(kinds(&events), [("id-1".to_string(), Kind::AskedAgain, "Maya Lind asked again".to_string())]);
        assert!(run(&snapshot, &q, &none).1.is_empty());

        let (snapshot, _) = run(&snapshot, &Queue::new(vec![], vec![]), &none);
        q.open[0].first_requested_at = q.open[0].requested_at - Duration::hours(5);
        q.open[0].requested_at += Duration::hours(1);
        assert_eq!(run(&snapshot, &q, &none).1[0].kind, Kind::AskedAgain);
    }

    #[test]
    fn a_push_after_my_changes_request_is_news_once() {
        let none = HashSet::new();
        let mut asked = request("1", "maya");
        asked.my_state = ReviewState::RequestedChanges;
        asked.my_review_at = Some(Utc::now() - Duration::hours(3));
        let mut q = Queue::new(vec![asked], vec![]);
        let (snapshot, _) = run(&Snapshot::default(), &q, &none);

        let (snapshot, events) = run(&snapshot, &q, &none);
        assert!(events.is_empty(), "{events:?}");

        let pushed = Utc::now() - Duration::hours(1);
        q.open[0].pushed_since_review = Some(pushed);
        let (snapshot, events) = run(&snapshot, &q, &none);
        assert_eq!(kinds(&events), [("id-1".to_string(), Kind::Pushed, "maya pushed new commits".to_string())]);
        assert_eq!(events[0].target, crate::data::inbox::Target::NewCommits);
        assert!(run(&snapshot, &q, &none).1.is_empty());

        q.open[0].pushed_since_review = Some(pushed + Duration::minutes(30));
        assert_eq!(run(&snapshot, &q, &none).1[0].kind, Kind::Pushed);
    }

    #[test]
    fn my_own_doing_is_no_news() {
        let mut q = Queue::new(vec![request("1", "maya")], vec![own("2"), own("3")]);
        q.mine[0].reviewers.push(Reviewer { person: Person::new("me", "Me"), state: ReviewState::Unreviewed, approved: false, kind: ReviewerKind::Person });
        let (snapshot, _) = run(&Snapshot::default(), &q, &HashSet::new());

        q.open[0].my_state = ReviewState::Approved;
        approve(&mut q.mine[0], "me");
        q.mine.remove(1);
        let merged_here: HashSet<String> = ["id-3".to_string()].into();
        let (_, events) = run(&snapshot, &q, &merged_here);
        assert!(events.is_empty(), "{events:?}");
    }

    #[test]
    fn the_requests_notified_before_the_inbox_carry_over() {
        let mut q = Queue::new(vec![request("1", "maya"), request("2", "sam")], vec![own("3")]);
        let known = [format!("id-1@{}", q.open[0].requested_at.timestamp())].into();
        let waiting: Vec<&MergeRequest> = q.open.iter().collect();
        let snapshot = Snapshot::from_known(&known, &waiting, &[Forge::Gitlab]);
        q.open.push(request("4", "sam"));
        let (_, events) = run(&snapshot, &q, &HashSet::new());
        assert_eq!(events.iter().map(|e| e.request.as_str()).collect::<Vec<_>>(), ["id-2", "id-4"]);
    }

    #[test]
    fn a_failed_fetch_of_mine_says_nothing_about_them() {
        let none = HashSet::new();
        let mut q = Queue::new(vec![], vec![own("2")]);
        let (snapshot, _) = run(&Snapshot::default(), &q, &none);
        q.mine.clear();
        q.mine_failed = true;
        let (snapshot, events) = run(&snapshot, &q, &none);
        assert!(events.is_empty());
        assert!(snapshot.mine.contains_key("id-2"), "kept for when they load again");
    }

    #[test]
    fn a_held_part_becomes_ready_when_the_one_below_merges() {
        let none = HashSet::new();
        let mut bottom = own("1");
        let mut top = own("2");
        top.target_branch = bottom.source_branch.clone();
        for m in [&mut bottom, &mut top] {
            approve(m, "maya");
            approve(m, "sam");
            m.merge_status = Some("mergeable".into());
        }
        let (snapshot, _) = run(&Snapshot::default(), &Queue::new(vec![], vec![bottom.clone(), top.clone()]), &none);
        assert_eq!(snapshot.mine["id-2"].standing, crate::data::mine::Standing::Held);
        top.target_branch = "main".into();
        let merged: HashSet<String> = ["id-1".to_string()].into();
        let (_, events) = run(&snapshot, &Queue::new(vec![], vec![top]), &merged);
        assert_eq!(kinds(&events), [("id-2".to_string(), Kind::Ready, "Ready to merge".to_string())]);
    }

    fn event(request: &str, kind: Kind, hours: i64) -> Event {
        let at = Utc::now() - Duration::hours(hours);
        Event {
            id: format!("{request}|{kind:?}|{}", at.timestamp()),
            request: request.into(),
            forge: Forge::Gitlab,
            kind,
            title: format!("{kind:?}"),
            subject: "A request".into(),
            reference: format!("project!{request}"),
            url: String::new(),
            at,
            target: Default::default(),
            done: false,
        }
    }

    #[test]
    fn the_inbox_keeps_the_newest_and_lets_old_and_gone_ones_go() {
        let mut inbox = Vec::new();
        add(&mut inbox, (0..CAP as i64 + 20).map(|i| event(&format!("{i}"), Kind::Threads, i)).collect());
        add(&mut inbox, vec![event("0", Kind::Threads, 0)]);
        assert_eq!(inbox.len(), CAP + 20, "the same event isn't added twice");
        prune(&mut inbox, Utc::now(), None);
        assert_eq!(inbox.len(), CAP);
        assert_eq!(inbox[0].request, "0", "newest first");

        let mut inbox =
            vec![event("a", Kind::Threads, 15 * 24), event("b", Kind::Threads, 3 * 24), event("c", Kind::Threads, 1), event("d", Kind::Closed, 3 * 24)];
        let live: HashSet<String> = HashSet::new();
        prune(&mut inbox, Utc::now(), Some(&live));
        let left: Vec<&str> = inbox.iter().map(|e| e.request.as_str()).collect();
        assert_eq!(left, ["c", "d"], "too old, and long gone, go; a recent one and the leaving itself stay");
    }

    #[test]
    fn several_events_on_one_request_make_one_banner() {
        let found = vec![event("1", Kind::Threads, 0), event("1", Kind::Ready, 0), event("1", Kind::Approved, 0), event("2", Kind::Approved, 0)];
        let levels = BTreeMap::new();
        let banners = notices(&found, &levels, true);
        assert_eq!(banners.len(), 1, "approvals and threads only go in the inbox by default: {banners:?}");
        assert_eq!(banners[0].title, "Ready");
        assert_eq!(banners[0].body, "project!1 · 3 updates\nA request");
        assert!(notices(&found, &levels, false).is_empty(), "the master switch");

        let levels: BTreeMap<Kind, Level> = [(Kind::Ready, Level::Inbox), (Kind::Approved, Level::Notify)].into();
        let banners = notices(&found, &levels, true);
        assert_eq!(banners.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(), ["Approved", "Approved"]);
    }
}

mod inbox_store {
    use crate::data::forge::Forge;
    use crate::data::prefs;
    use crate::data::store::{QueueMode, Store};

    #[test]
    fn opening_an_event_goes_to_its_list_and_deals_with_it() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        store.inbox = crate::fixtures::events();
        let new = store.news_count();
        assert!(new > 0);
        let pipeline = store.inbox.iter().find(|e| e.reference == "hooks!92").unwrap().id.clone();
        let hooks = crate::fixtures::request_id(Forge::Gitlab, "fieldnotes/hooks", "92");
        assert!(store.has_news(&hooks));
        assert!(store.open_event(&pipeline).is_none());
        assert_eq!((store.mode, store.selected_id.as_deref()), (QueueMode::Mine, Some(hooks.as_str())));
        assert_eq!(store.news_count(), new - 1);

        let review = store.inbox.iter().find(|e| e.reference == "cli#42").unwrap().id.clone();
        store.open_event(&review);
        assert_eq!((store.forge, store.mode), (Forge::Github, QueueMode::ToReview));

        let merged = store.inbox.iter().find(|e| e.reference == "ledger!229").unwrap().id.clone();
        assert!(store.open_event(&merged).is_some_and(|url| url.contains("229")));

        store.mark_all_done();
        assert_eq!(store.news_count(), 0);
    }
}

const GITLAB_THREADS: &str = r#"[
  {"id":"d1","individual_note":false,"notes":[
    {"id":1,"body":"Why a mutex?","author":{"username":"ann","name":"Ann"},"created_at":"2026-01-01T00:00:00Z","system":false,
     "resolvable":true,"resolved":false,"position":{"new_path":"a.rs","old_path":"a.rs","new_line":4,"old_line":null,"head_sha":"h"}}]}]"#;

const GITLAB_DRAFTS: &str = r#"[
  {"id":7,"author_id":3,"merge_request_id":9,"resolve_discussion":false,"discussion_id":"d1","note":"Because of the cache.","commit_id":null,"line_code":null,
   "position":null},
  {"id":8,"author_id":3,"merge_request_id":9,"resolve_discussion":false,"discussion_id":null,"note":"Rename this?","commit_id":null,"line_code":null,
   "position":{"base_sha":"b","start_sha":"b","head_sha":"h","old_path":"a.rs","new_path":"a.rs","position_type":"text","old_line":null,"new_line":9,"line_range":null}},
  {"id":9,"author_id":3,"merge_request_id":9,"resolve_discussion":false,"discussion_id":null,"note":"Looks good overall.","commit_id":null,"line_code":null,
   "position":{"base_sha":null,"start_sha":null,"head_sha":null,"old_path":null,"new_path":null,"position_type":"text","old_line":null,"new_line":null,"line_range":null}}]"#;

#[test]
fn gitlab_drafts_land_in_place_as_pending() {
    let me = Person::new("me", "Me");
    let threads = super::gitlab::discussions_with_drafts_from_json(GITLAB_THREADS, GITLAB_DRAFTS, &me, Utc::now()).expect("drafts decode");
    assert_eq!(threads.len(), 3, "a reply joins its thread; the others are threads of their own");
    let reply = &threads[0].notes[1];
    assert!(reply.pending && reply.body == "Because of the cache." && reply.author == me);
    assert!(!threads[0].notes[0].pending);
    let on_line = &threads[1];
    assert_eq!(on_line.id, "draft-8");
    assert_eq!(on_line.position().and_then(|p| p.new_line), Some(9));
    assert!(!on_line.individual_note);
    let general = &threads[2];
    assert!(general.individual_note && general.position().is_none(), "a position of nulls is no position");
    assert_eq!(threads.iter().flat_map(|t| &t.notes).filter(|n| n.pending).count(), 3);
}

const GH_LINES: &str = r#"[
  {"id":10,"body":"Off by one?","user":{"login":"ann"},"created_at":"2026-01-01T00:00:00Z","path":"a.rs","line":5,"side":"RIGHT",
   "pull_request_review_id":100,"node_id":"PRRC_10"},
  {"id":11,"body":"Yes, fixed.","user":{"login":"bob"},"created_at":"2026-01-01T01:00:00Z","path":"a.rs","line":5,"side":"RIGHT",
   "in_reply_to_id":10,"pull_request_review_id":101,"node_id":"PRRC_11"},
  {"id":21,"body":"Held reply","user":{"login":"me"},"created_at":"2026-01-02T00:00:00Z","path":"a.rs","line":5,"side":"RIGHT",
   "in_reply_to_id":10,"pull_request_review_id":200,"node_id":"PRRC_21"}]"#;

const GH_REVIEWS: &str = r#"[
  {"id":100,"body":"","user":{"login":"ann"},"state":"COMMENTED","submitted_at":"2026-01-01T00:00:00Z"},
  {"id":200,"body":"","user":{"login":"me"},"state":"PENDING"}]"#;

const GH_PENDING: &str = r#"[
  {"id":21,"body":"Held reply","user":{"login":"me"},"created_at":"2026-01-02T00:00:00Z","path":"a.rs","line":5,"side":"RIGHT",
   "in_reply_to_id":10,"pull_request_review_id":200,"node_id":"PRRC_21"},
  {"id":22,"body":"Held thread","user":{"login":"me"},"created_at":"2026-01-02T00:01:00Z","path":"b.rs","line":3,"side":"LEFT",
   "pull_request_review_id":200,"node_id":"PRRC_22"}]"#;

#[test]
fn github_pending_review_comments_land_in_place_and_threads_keep_their_node() {
    let resolved = std::collections::HashMap::from([(10, ("PRRT_1".to_string(), true))]);
    let threads = super::github::discussions_from_json("[]", GH_LINES, GH_REVIEWS, resolved, Some(GH_PENDING)).expect("comments decode");
    assert_eq!(threads.len(), 2, "the pending reply joins its thread once, and the new one stands alone");
    let thread = &threads[0];
    assert_eq!(thread.id, "rc-10");
    assert_eq!(thread.node_id.as_deref(), Some("PRRT_1"), "resolving needs the thread's node id");
    assert_eq!(thread.notes.len(), 3);
    assert!(thread.notes[..2].iter().all(|n| !n.pending && n.resolved == Some(true)));
    let held = &thread.notes[2];
    assert!(held.pending && held.node_id.as_deref() == Some("PRRC_21") && held.author.username == "me");
    let new = &threads[1];
    assert_eq!(new.id, "pc-22");
    assert!(new.notes[0].pending);
    assert_eq!(new.position().map(|p| (p.new_line, p.old_line)), Some((None, Some(3))), "a comment on the left is on the old line");
}

#[test]
fn gitlab_members_become_people_who_can_review() {
    let raw = br#"[
        {"id": 7, "username": "maya.lind", "name": "Maya Lindqvist", "state": "active", "avatar_url": "https://gitlab.example.com/a/7.png", "access_level": 30},
        {"id": 9, "username": "gone", "name": "Left Long Ago", "state": "blocked", "avatar_url": null},
        {"id": 7, "username": "Maya.Lind", "name": "Maya Lindqvist", "state": "active", "avatar_url": null},
        {"id": 11, "username": "sam", "name": "Samuel Achterberg"}
    ]"#;
    let people = super::gitlab::people_from_json(raw).expect("members decode");
    let names: Vec<&str> = people.iter().map(|p| p.username.as_str()).collect();
    assert_eq!(names, ["maya.lind", "sam"], "blocked members can't review, and one inherited twice shows once");
    assert_eq!(people[0].avatar_url.as_deref(), Some("https://gitlab.example.com/a/7.png"));
}

#[test]
fn github_assignable_users_become_people_who_can_review() {
    let json = r#"{"repository": {"assignableUsers": {"nodes": [
        {"login": "maya", "name": "Maya Lindqvist", "avatarUrl": "https://avatars.example/maya"},
        {"login": "octo", "name": null, "avatarUrl": null},
        null
    ]}}}"#;
    let people = super::github::people_from_json(json).expect("users decode");
    assert_eq!(people.len(), 2, "an unreadable user is skipped");
    assert_eq!((people[0].username.as_str(), people[0].name.as_str()), ("maya", "Maya Lindqvist"));
    assert_eq!(people[1].name, "octo", "no name falls back to the login");
    assert!(super::github::people_from_json(r#"{"repository": null}"#).unwrap().is_empty());
}

#[test]
fn verdicts_name_githubs_events() {
    assert_eq!(Verdict::ALL.map(Verdict::event), ["COMMENT", "REQUEST_CHANGES", "APPROVE"]);
}

mod context {
    use crate::data::diff::{self, DiffLine, Gap};

    const FROM_THE_TOP: &str = "@@ -1,3 +1,4 @@ fn main() {\n a\n+b\n c\n d\n@@ -10,2 +11,2 @@ fn other() {\n x\n-y\n+z\n";

    #[test]
    fn a_hunk_at_the_first_line_leaves_no_gap_above_it() {
        let lines = DiffLine::parse(FROM_THE_TOP);
        let gaps = diff::gaps(&lines, Some(20));
        assert_eq!(gaps, [Gap { new_start: 5, old_start: 4, len: Some(6) }, Gap { new_start: 13, old_start: 12, len: Some(8) }]);
        assert_eq!(gaps[0].old_number(11), 10);
        assert_eq!(gaps[1].old_number(20), 19);
        assert_eq!(diff::gaps(&lines, None).last(), Some(&Gap { new_start: 13, old_start: 12, len: None }), "the gap below the last hunk waits for the file");
        assert_eq!(diff::gaps(&lines, Some(12)).len(), 1, "a file that ends at the last hunk has no gap after it");
    }

    #[test]
    fn a_gap_above_the_first_hunk_and_one_after_a_deletion() {
        let lines = DiffLine::parse("@@ -5,4 +5,2 @@\n e\n-f\n-g\n h\n@@ -30 +28 @@\n-old\n+new\n");
        let gaps = diff::gaps(&lines, Some(28));
        assert_eq!(gaps[0], Gap { new_start: 1, old_start: 1, len: Some(4) });
        assert_eq!(gaps[1], Gap { new_start: 7, old_start: 9, len: Some(21) });
        assert_eq!(gaps[1].old_number(27), 29, "the line above the second hunk sits two lower on the old side");
        assert_eq!(gaps.len(), 2, "the file ends at the second hunk");
        let removed = DiffLine::parse("@@ -3,2 +2,0 @@\n-a\n-b\n");
        assert_eq!(diff::gaps(&removed, Some(10)), [Gap { new_start: 1, old_start: 1, len: Some(2) }, Gap { new_start: 3, old_start: 5, len: Some(8) }]);
    }

    #[test]
    fn hunk_headers_without_counts_have_one_line() {
        assert_eq!(diff::hunk_range("@@ -7 +7,2 @@ impl"), Some((7, 1, 7, 2)));
        assert_eq!(diff::hunk_range("@@ -0,0 +1,6 @@"), Some((0, 0, 1, 6)));
        assert_eq!(diff::hunk_range("not a hunk"), None);
    }

    #[test]
    fn a_files_text_splits_into_its_lines() {
        assert_eq!(diff::text_lines("a\r\nb\n"), ["a", "b"]);
        assert_eq!(diff::text_lines("a\n\nb"), ["a", "", "b"]);
        assert!(diff::text_lines("").is_empty());
    }
}

mod ahead {
    use chrono::{Duration, Utc};

    use crate::data::forge::Forge;
    use crate::data::prefs;
    use crate::data::store::{Loadable, QueueMode, Store, stale_ahead};

    fn store() -> Store {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        store.forge = Forge::Gitlab;
        store.mode = QueueMode::ToReview;
        store
    }

    fn ids(store: &Store) -> Vec<String> {
        store.ahead().into_iter().map(|m| m.id).collect()
    }

    #[test]
    fn the_next_request_loads_ahead_then_the_one_before() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let list: Vec<String> = store.visible_items().into_iter().map(|m| m.id).collect();
        assert!(list.len() >= 3);
        store.select(Some(list[0].clone()));
        assert_eq!(ids(&store), [list[1].clone()]);

        store.select(Some(list[1].clone()));
        assert!(ids(&store).is_empty(), "nothing loads ahead until the selection's own details are in");
        store.diffs.insert(list[1].clone(), Loadable::Loaded(Default::default()));
        store.discussions.insert(list[1].clone(), Loadable::Failed("offline".into()));
        assert_eq!(ids(&store), [list[2].clone()]);
        store.diffs.remove(&list[0]);
        assert_eq!(ids(&store), [list[2].clone()], "its threads are in, so it isn't asked for again");
        store.discussions.remove(&list[0]);
        assert_eq!(ids(&store), [list[2].clone(), list[0].clone()], "the next first, then the one before");

        store.diffs.insert(list[2].clone(), Loadable::Loading);
        assert_eq!(ids(&store), [list[0].clone()]);
        for id in ["elsewhere-1", "elsewhere-2"] {
            store.fetched_ahead.insert(id.into(), Utc::now());
            store.diffs.insert(id.into(), Loadable::Loading);
        }
        assert!(ids(&store).is_empty());
    }

    #[test]
    fn with_nothing_selected_the_first_loads_ahead() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let first = store.visible_items()[0].id.clone();
        store.selected_id = None;
        assert!(ids(&store).is_empty(), "the first is loaded already");
        store.diffs.remove(&first);
        store.discussions.remove(&first);
        assert_eq!(ids(&store), [first]);
    }

    #[test]
    fn threads_loaded_ahead_go_stale_after_two_minutes() {
        let now = Utc::now();
        assert!(!stale_ahead(now - Duration::seconds(90), now));
        assert!(stale_ahead(now - Duration::minutes(3), now));
    }
}

#[test]
fn github_addresses_each_kind_of_comment_by_its_thread() {
    let reviews = r#"[{"id":300,"body":"Ship it.","user":{"login":"me"},"state":"APPROVED","submitted_at":"2026-01-03T00:00:00Z"}]"#;
    let issue = r#"[{"id":40,"body":"Thanks!","user":{"login":"me"},"created_at":"2026-01-01T00:00:00Z"}]"#;
    let threads = super::github::discussions_from_json(issue, GH_LINES, reviews, Default::default(), None).expect("comments decode");
    let (accounts, ..) = crate::fixtures::load();
    let item = accounts[&Forge::Github].open[0].clone();
    let repo = format!("repos/{}", item.project_path);
    let find = |id: &str| threads.iter().find(|t| t.id == id).unwrap();
    let endpoint = |thread: &Discussion| super::github::note_endpoint(&item, thread, &thread.notes[0]).unwrap();

    assert_eq!(endpoint(find("ic-40")), (format!("{repo}/issues/comments/40"), "PATCH"));
    assert_eq!(endpoint(find("rc-10")), (format!("{repo}/pulls/comments/10"), "PATCH"));
    assert_eq!(endpoint(find("rv-300")), (format!("{repo}/pulls/{}/reviews/300", item.iid), "PUT"));

    let summary = find("rv-300");
    assert!(!Forge::Github.deletes_note(summary), "a review's summary can only be edited");
    assert!(Forge::Github.deletes_note(find("ic-40")) && Forge::Github.deletes_note(find("rc-10")));
    let (verdict, written) = Forge::Github.written(summary, &summary.notes[0]);
    assert_eq!((verdict.as_str(), written.as_str()), ("**Approved**\n\n", "Ship it."), "the editor holds what I wrote, not the verdict");
}

mod my_comments {
    use std::rc::Rc;

    use crate::data::models::{Discussion, MergeRequest};
    use crate::data::prefs;
    use crate::data::store::{Loadable, Store};

    fn store() -> (Store, MergeRequest) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        let item = store.visible_items()[0].clone();
        (store, item)
    }

    fn threads(store: &Store, id: &str) -> Vec<Discussion> {
        store.discussions[id].value().unwrap().as_ref().clone()
    }

    fn ids(store: &Store, id: &str) -> Vec<String> {
        threads(store, id).into_iter().map(|t| t.id).collect()
    }

    fn body(store: &Store, id: &str, thread: &str, note: i64) -> Option<String> {
        threads(store, id).into_iter().find(|t| t.id == thread)?.notes.into_iter().find(|n| n.id == note).map(|n| n.body)
    }

    fn land(store: &mut Store, ticket: u64) -> bool {
        for _ in 0..400 {
            store.poll(0.0);
            if let Some(ok) = store.finished.remove(&ticket) {
                return ok;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no answer for ticket {ticket}");
    }

    #[test]
    fn only_my_posted_comments_are_mine_to_change() {
        let _serial = crate::test_support::serial();
        let (store, item) = store();
        let t1 = threads(&store, &item.id).into_iter().find(|t| t.id == "t1").unwrap();
        let mine: Vec<i64> = t1.notes.iter().filter(|n| store.wrote(&item, n)).map(|n| n.id).collect();
        assert_eq!(mine, [7], "not someone else's, and not a pending draft");
    }

    #[test]
    fn an_edit_shows_at_once_and_goes_back_if_the_forge_refuses() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let was = body(&store, &item.id, "t1", 7).unwrap();
        let ticket = store.change_note_answered(&item, "t1", 7, Some("Fixed a typo.".into()), Err("no".into()));
        assert_eq!(body(&store, &item.id, "t1", 7).as_deref(), Some("Fixed a typo."), "shown before the forge answers");
        assert!(!land(&mut store, ticket));
        assert_eq!(body(&store, &item.id, "t1", 7), Some(was));
        assert!(store.toast.as_deref().is_some_and(|t| t.starts_with("Couldn’t save")));

        let ticket = store.change_note_answered(&item, "t1", 7, Some("Fixed a typo.".into()), Ok(()));
        assert!(land(&mut store, ticket));
        assert_eq!(body(&store, &item.id, "t1", 7).as_deref(), Some("Fixed a typo."));
    }

    #[test]
    fn deleting_the_only_comment_takes_its_thread_and_a_refusal_puts_it_back() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let mut all = threads(&store, &item.id);
        let mine = all[0].notes.iter().find(|n| n.id == 7).unwrap().clone();
        all.insert(1, Discussion { id: "t9".into(), individual_note: true, notes: vec![crate::data::models::Note { id: 8, ..mine }], node_id: None });
        store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(all)));
        let before = ids(&store, &item.id);

        let ticket = store.change_note_answered(&item, "t9", 8, None, Err("no".into()));
        assert!(!ids(&store, &item.id).contains(&"t9".to_string()), "its thread goes with it");
        assert!(!land(&mut store, ticket));
        assert_eq!(ids(&store, &item.id), before, "back in its place");

        let count = threads(&store, &item.id)[0].notes.len();
        let ticket = store.change_note_answered(&item, "t1", 7, None, Ok(()));
        assert!(land(&mut store, ticket));
        let t1 = threads(&store, &item.id).into_iter().find(|t| t.id == "t1").unwrap();
        assert!(!t1.notes.iter().any(|n| n.id == 7));
        assert_eq!(t1.notes.len(), count - 1);
    }
}

/// GitLab lists a pipeline's jobs newest first.
const GITLAB_JOBS: &str = r#"[
  {"id":307,"name":"deploy:staging","stage":"deploy","status":"manual","web_url":"https://gitlab.example.com/acme/web/-/jobs/307",
   "started_at":null,"finished_at":null,"allow_failure":false},
  {"id":305,"name":"test:e2e","stage":"test","status":"failed","web_url":"https://gitlab.example.com/acme/web/-/jobs/305",
   "started_at":"2026-01-01T10:02:00Z","finished_at":"2026-01-01T10:03:10Z","allow_failure":true},
  {"id":304,"name":"test:unit","stage":"test","status":"running","web_url":"https://gitlab.example.com/acme/web/-/jobs/304",
   "started_at":"2026-01-01T10:02:00Z","finished_at":null,"allow_failure":false},
  {"id":306,"name":"compile","stage":"build","status":"failed","web_url":"https://gitlab.example.com/acme/web/-/jobs/306",
   "started_at":"2026-01-01T10:05:00Z","finished_at":"2026-01-01T10:09:47Z","allow_failure":false},
  {"id":301,"name":"lint","stage":"build","status":"success","web_url":"https://gitlab.example.com/acme/web/-/jobs/301",
   "started_at":"2026-01-01T10:00:00Z","finished_at":"2026-01-01T10:00:41Z","allow_failure":false},
  {"id":303,"name":"test:docs","stage":"test","status":"waiting_for_resource","web_url":"https://gitlab.example.com/acme/web/-/jobs/303",
   "started_at":null,"finished_at":null}
]"#;

#[test]
fn gitlab_jobs_map_by_stage_in_running_order() {
    let jobs = super::gitlab::jobs_from_json(GITLAB_JOBS).expect("jobs decode");
    let names: Vec<&str> = jobs.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, ["lint", "compile", "test:docs", "test:unit", "test:e2e", "deploy:staging"]);
    let job = |name: &str| jobs.iter().find(|j| j.name == name).unwrap();
    assert_eq!(job("compile").status, PipelineStatus::Failed);
    assert!(job("compile").failed_hard() && job("compile").offers_retry());
    assert_eq!(job("compile").seconds(Utc::now()), Some(287));
    assert!(!job("test:e2e").failed_hard(), "allowed to fail");
    assert_eq!(job("test:unit").status, PipelineStatus::Running);
    assert!(job("test:unit").active() && !job("test:unit").offers_retry());
    assert_eq!(job("test:docs").status, PipelineStatus::Pending);
    assert!(!job("test:docs").has_log);
    assert_eq!(job("deploy:staging").status, PipelineStatus::Manual);
    assert!(job("deploy:staging").offers_run() && !job("deploy:staging").has_log);
    assert_eq!(job("lint").web_url, "https://gitlab.example.com/acme/web/-/jobs/301");
}

const CHECK_RUNS: &str = r#"{"total_count":4,"check_runs":[
  {"id":9002,"name":"test (ubuntu)","status":"completed","conclusion":"failure",
   "html_url":"https://github.com/acme/web/actions/runs/1/job/9002","details_url":"https://github.com/acme/web/actions/runs/1/job/9002",
   "started_at":"2026-01-01T10:01:00Z","completed_at":"2026-01-01T10:04:30Z","app":{"slug":"github-actions","name":"GitHub Actions"}},
  {"id":9001,"name":"build","status":"completed","conclusion":"success","html_url":"https://github.com/acme/web/actions/runs/1/job/9001",
   "started_at":"2026-01-01T10:00:00Z","completed_at":"2026-01-01T10:00:50Z","app":{"slug":"github-actions","name":"GitHub Actions"}},
  {"id":9003,"name":"lint","status":"in_progress","conclusion":null,"html_url":"https://github.com/acme/web/actions/runs/1/job/9003",
   "started_at":"2026-01-01T10:02:00Z","completed_at":null,"app":{"slug":"github-actions","name":"GitHub Actions"}},
  {"id":77,"name":"coverage","status":"completed","conclusion":"timed_out","html_url":null,"details_url":"https://ci.example.com/build/77",
   "started_at":"2026-01-01T10:00:30Z","completed_at":"2026-01-01T10:30:30Z","app":{"slug":"example-ci","name":"Example CI"}}
]}"#;

#[test]
fn github_check_runs_map_onto_jobs() {
    let jobs = super::github::jobs_from_json(CHECK_RUNS).expect("check runs decode");
    let names: Vec<&str> = jobs.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, ["build", "test (ubuntu)", "lint", "coverage"], "grouped by app, in the order they started");
    let job = |name: &str| jobs.iter().find(|j| j.name == name).unwrap();
    let test = job("test (ubuntu)");
    assert_eq!((test.id, test.status, test.stage.as_str()), (9002, PipelineStatus::Failed, "GitHub Actions"));
    assert!(test.offers_retry() && test.has_log, "an Actions job re-runs and has its log here");
    assert_eq!(job("lint").status, PipelineStatus::Running);
    assert!(!job("lint").retryable, "not until it's done");
    let other = job("coverage");
    assert_eq!(other.status, PipelineStatus::Failed, "timed out reads as failed");
    assert!(!other.retryable && !other.has_log, "another app's check only links out");
    assert_eq!(other.web_url, "https://ci.example.com/build/77");
    assert_eq!(PipelineStatus::from_check_run("completed", Some("cancelled")), PipelineStatus::Canceled);
    assert_eq!(PipelineStatus::from_check_run("completed", Some("neutral")), PipelineStatus::Skipped);
    assert_eq!(PipelineStatus::from_check_run("queued", None), PipelineStatus::Pending);
}

#[test]
fn ansi_codes_come_out_of_logs() {
    assert_eq!(strip_ansi("\u{1b}[1m\u{1b}[32mok\u{1b}[0m done"), "ok done");
    assert_eq!(strip_ansi("\u{1b}]0;title\u{7}after"), "after");
    assert_eq!(strip_ansi("\u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{1b}\\"), "link");
    assert_eq!(strip_ansi("plain → text"), "plain → text");
}

#[test]
fn a_log_keeps_its_last_lines_as_a_terminal_shows_them() {
    let gitlab = "\u{1b}[0Ksection_start:1:step_script\r\u{1b}[0K\u{1b}[36;1mRunning the script\u{1b}[0;m\r\n\
                  50%\r100%\r\n\
                  \u{1b}[31mFAILED\u{1b}[0m\n\
                  \u{1b}[0Ksection_end:2:step_script\r\u{1b}[0K\n\n\n";
    let log = JobLog::tail(gitlab.as_bytes(), 10);
    assert_eq!(log.lines.plain_text(), "Running the script\n100%\nFAILED");
    assert!(!log.cut);
    let github = "2026-01-01T10:00:00.1234567Z ##[group]Run cargo test\n2026-01-01T10:00:01.0000000Z test a ... ok\nno stamp here";
    assert_eq!(JobLog::tail(github.as_bytes(), 10).lines.plain_text(), "##[group]Run cargo test\ntest a ... ok\nno stamp here");
}

#[test]
fn a_long_log_is_cut_to_its_end() {
    let long: String = (1..=500).map(|n| format!("line {n}\n")).collect();
    let tail = JobLog::tail(long.as_bytes(), LOG_LINES);
    assert!(tail.cut);
    assert_eq!(tail.lines.line_count(), LOG_LINES);
    assert_eq!(tail.lines.evicted_lines(), 300);
    let text = tail.lines.plain_text();
    assert!(text.starts_with("line 301\n") && text.ends_with("line 500"));
    assert_eq!(tail.lines.line(0).map(|l| l.line_number()), Some(301));
    let whole = JobLog::tail(long.as_bytes(), 500);
    assert!(!whole.cut, "a log that fits is all there");
    assert_eq!(whole.lines.line_count(), 500);
}

#[test]
fn a_log_keeps_its_colours_without_their_codes() {
    use rune_kit::AnsiColor::Indexed;
    let log = JobLog::tail(crate::fixtures::JOB_LOG.as_bytes(), LOG_LINES);
    let text = log.lines.plain_text();
    assert!(!text.contains('\u{1b}') && !text.contains("section_"), "{text}");
    assert!(text.starts_with("Preparing environment\n") && text.ends_with("ERROR: Job failed: exit code 101"), "{text}");
    let painted = |start: &str, word: &str| {
        let line = log.lines.lines().find(|l| l.text().starts_with(start)).unwrap_or_else(|| panic!("a line starting {start}"));
        let run = line.runs().iter().find(|r| &line.text()[r.start..r.end] == word).unwrap_or_else(|| panic!("{word} is styled in {:?}", line.text()));
        run.style
    };
    assert_eq!(painted("test settings::caches_per_request", "FAILED").fg, Some(Indexed(1)), "a failure in red");
    assert_eq!(painted("test deliveries::queues_in_order", "ok").fg, Some(Indexed(2)), "a pass in green");
    assert!(painted("12:01:44.203", "12:01:44.203").dim, "a timestamp dimmed");
    let heading = painted("Preparing environment", "Preparing environment");
    assert!(heading.bold && heading.fg == Some(Indexed(6)), "GitLab's section headings in bold cyan");
    let carried = format!("\u{1b}[33m{}", (1..=300).map(|n| format!("line {n}\n")).collect::<String>());
    let tail = JobLog::tail(carried.as_bytes(), 50);
    assert_eq!(tail.lines.line(0).and_then(|l| l.runs().first()).map(|r| r.style.fg), Some(Some(Indexed(3))));
}

#[test]
fn durations_read_short() {
    assert_eq!(duration_label(38), "38s");
    assert_eq!(duration_label(252), "4m 12s");
    assert_eq!(duration_label(3900), "1h 5m");
}

mod shown_on_success {
    use std::collections::BTreeMap;

    use crate::data::forge::{Forge, QueueResult};
    use crate::data::mine::Standing;
    use crate::data::models::{MergeRequest, Person, ReviewRequests, ReviewState, Reviewer, ReviewerKind, Verdict};
    use crate::data::prefs;
    use crate::data::store::{Account, QueueMode, Store};

    fn store() -> (Store, MergeRequest) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (mut accounts, diffs, threads) = crate::fixtures::load();
        crate::test_support::with_heads(&mut accounts);
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        crate::test_support::read_at_their_heads(&mut store);
        let item = store.visible_items()[0].clone();
        assert_eq!(item.my_state, ReviewState::Unreviewed);
        let refs = crate::data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "a".repeat(40) };
        store.diff_refs.insert(item.id.clone(), refs);
        (store, item)
    }

    fn queue(accounts: &BTreeMap<Forge, Account>) -> Vec<(Forge, Result<QueueResult, String>)> {
        let result = |a: &Account| QueueResult {
            setting: a.setting.clone(),
            me: a.me.clone().unwrap(),
            open: a.open.clone(),
            done: a.done.clone(),
            mine: a.mine.clone(),
            mine_error: None,
        };
        accounts.iter().map(|(f, a)| (*f, Ok(result(a)))).collect()
    }

    fn approve(store: &mut Store, item: &MergeRequest, answer: Result<(), String>) {
        store.answer = Some(answer);
        store.approve(item);
        assert!(store.busy.is_some(), "it runs");
    }

    fn state(store: &Store, id: &str) -> ReviewState {
        store.item(id).unwrap().my_state
    }

    fn settle(store: &mut Store) {
        for _ in 0..400 {
            store.poll(0.0);
            if store.busy.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the action never landed");
    }

    #[test]
    fn since_review_records_only_the_successfully_approved_revision() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        store
            .diff_refs
            .insert(item.id.clone(), crate::data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "a".repeat(40) });
        let saved = || prefs::read(|p| p.review_checkpoints.get(&item.web_url).cloned());
        approve(&mut store, &item, Err("declined".into()));
        settle(&mut store);
        assert_eq!(saved(), None);
        approve(&mut store, &item, Ok(()));
        assert_eq!(saved(), None);
        store.diff_refs.get_mut(&item.id).unwrap().head_sha = "b".repeat(40);
        settle(&mut store);
        assert_eq!(saved(), Some("a".repeat(40)));
        store.answer = Some(Ok(()));
        store.comment(&item, "Only one thought on this file.".into());
        settle(&mut store);
        assert_eq!(saved(), Some("a".repeat(40)));
        let head = prefs::read(|p| p.reviewed_revisions[&item.web_url].head.clone());
        assert_eq!(head, Some("a".repeat(40)));
    }

    #[test]
    fn an_approval_shows_as_soon_as_it_goes_through() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        approve(&mut store, &item, Ok(()));
        assert_eq!(state(&store, &item.id), ReviewState::Unreviewed, "not before the forge answers");
        settle(&mut store);
        let now = store.item(&item.id).unwrap().clone();
        assert_eq!(now.my_state, ReviewState::Approved);
        assert!(now.approved_by.iter().any(|u| u == "robin"));
        assert!(now.reviewers.iter().any(|r| r.person.username == "robin" && r.approved && r.state == ReviewState::Approved));
        assert!(!store.items(QueueMode::ToReview).iter().any(|m| m.id == item.id), "off the list waiting on me");
        assert!(store.items(QueueMode::Reviewed).iter().any(|m| m.id == item.id));
    }

    #[test]
    fn a_queue_fetched_before_the_approval_doesnt_undo_it() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let before = store.accounts.clone();
        let stale = store.start_refresh();
        approve(&mut store, &item, Ok(()));
        settle(&mut store);
        store.land_queue(stale, queue(&before));
        assert_eq!(state(&store, &item.id), ReviewState::Approved, "the fetch began before the approval");

        let fresh = store.start_refresh();
        store.land_queue(fresh, queue(&before));
        assert_eq!(state(&store, &item.id), ReviewState::Unreviewed);
        let next = store.start_refresh();
        let now = store.accounts.clone();
        store.land_queue(next, queue(&now));
        assert_eq!(state(&store, &item.id), ReviewState::Unreviewed);
    }

    #[test]
    fn a_failed_fetch_keeps_the_change_until_one_lands() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let before = store.accounts.clone();
        let stale = store.start_refresh();
        approve(&mut store, &item, Ok(()));
        settle(&mut store);
        let failed = store.start_refresh();
        store.land_queue(failed, vec![(item.forge, Err("offline".into()))]);
        assert_eq!(state(&store, &item.id), ReviewState::Approved);
        store.land_queue(stale, queue(&before));
        assert_eq!(state(&store, &item.id), ReviewState::Approved);
        let fresh = store.start_refresh();
        store.land_queue(fresh, queue(&before));
        assert_eq!(state(&store, &item.id), ReviewState::Unreviewed);
    }

    #[test]
    fn a_failed_action_changes_nothing() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let before = store.item(&item.id).cloned();
        approve(&mut store, &item, Err("You can't approve this.".into()));
        settle(&mut store);
        assert_eq!(store.item(&item.id).cloned(), before);
        assert_eq!(store.toast.as_deref(), Some("You can't approve this."));
        let next = store.start_refresh();
        let now = store.accounts.clone();
        store.land_queue(next, queue(&now));
        assert_eq!(store.item(&item.id).cloned(), before);
    }

    #[test]
    fn a_merge_leaves_my_list_at_once_and_stays_merged_over_an_older_fetch() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        store.mode = QueueMode::Mine;
        let ready = store.mine().iter().find(|m| store.status_of(m).standing == Standing::Ready && store.stack_of(m).is_none()).unwrap().clone();
        let before = store.accounts.clone();
        let stale = store.start_refresh();
        store.answer = Some(Ok(()));
        store.merge_here(&ready);
        settle(&mut store);
        let merged = store.item(&ready.id).expect("still on hand for the detail").clone();
        assert_eq!(merged.state, "merged");
        assert!(merged.merged_at.is_some());
        assert!(!store.visible_items().iter().any(|m| m.id == ready.id), "gone from the list");

        store.land_queue(stale, queue(&before));
        assert_eq!(store.item(&ready.id).unwrap().state, "merged");

        let mut after = before.clone();
        after.values_mut().for_each(|a| a.mine.retain(|m| m.id != ready.id));
        let fresh = store.start_refresh();
        store.land_queue(fresh, queue(&after));
        assert!(store.item(&ready.id).is_none());
    }

    #[test]
    fn submitting_a_review_publishes_my_pending_comments() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        assert!(store.pending_count(&item) > 0, "the fixture holds some");
        store.answer = Some(Ok(()));
        store.submit_review(&item, Verdict::RequestChanges, String::new());
        settle(&mut store);
        assert_eq!(store.pending_count(&item), 0);
        assert_eq!(state(&store, &item.id), ReviewState::RequestedChanges);
    }

    #[test]
    fn marking_a_gitlab_draft_ready_takes_the_prefix_off() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        let account = store.accounts.get_mut(&Forge::Gitlab).unwrap();
        let draft = &mut account.mine[0];
        draft.title = format!("Draft: {}", draft.title);
        draft.draft = true;
        let draft = draft.clone();
        store.answer = Some(Ok(()));
        store.mark_ready(&draft, None);
        settle(&mut store);
        let now = store.item(&draft.id).unwrap();
        assert!(!now.draft);
        assert!(!now.title.to_lowercase().starts_with("draft"), "{}", now.title);
    }

    #[test]
    fn the_reviewer_is_asked_only_once_the_draft_is_ready() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        let draft = &mut store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0];
        draft.draft = true;
        draft.reviewers.clear();
        let draft = draft.clone();
        let maya = crate::data::models::Person::new("maya", "Maya Lindqvist");

        store.answer = Some(Err("no".into()));
        store.mark_ready(&draft, Some(maya.clone()));
        settle(&mut store);
        let now = store.item(&draft.id).unwrap();
        assert!(now.draft && now.reviewers.is_empty(), "nothing is asked when it stays a draft");

        store.answer = Some(Ok(()));
        store.host_says = Some(Ok(NOBODY));
        store.mark_ready(&draft, Some(maya));
        store.answer = Some(Ok(()));
        settle(&mut store);
        let now = store.item(&draft.id).unwrap();
        assert!(!now.draft);
        assert_eq!(now.reviewers.iter().map(|r| r.person.username.as_str()).collect::<Vec<_>>(), ["maya"]);
    }

    fn unasked_draft(store: &mut Store) -> MergeRequest {
        let draft = &mut store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0];
        draft.draft = true;
        draft.reviewers.clear();
        draft.clone()
    }

    const NOBODY: ReviewRequests = ReviewRequests { open: true, people: Vec::new() };

    fn asked(username: &str) -> Reviewer {
        Reviewer { person: Person::new(username, username), state: ReviewState::Unreviewed, approved: false, kind: ReviewerKind::Person }
    }

    fn usernames(store: &Store, id: &str) -> Vec<String> {
        store.item(id).unwrap().reviewers.iter().map(|r| r.person.username.clone()).collect()
    }

    #[test]
    fn reviewers_hold_still_while_a_draft_is_being_marked_ready() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        let draft = unasked_draft(&mut store);
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0].reviewers.push(asked("sam"));
        store.answer = Some(Ok(()));
        store.mark_ready(&draft, None);
        assert!(store.is_readying(&draft));

        let now = store.item(&draft.id).unwrap().clone();
        store.answer = Some(Err("no".into()));
        store.add_reviewer(&now, &Person::new("maya", "Maya"));
        store.remove_reviewer(&now, &asked("sam"));
        store.ask_again(&now, vec![asked("sam")]);
        assert!(store.answer.take().is_some(), "none of them ran");
        assert_eq!(usernames(&store, &draft.id), ["sam"]);

        settle(&mut store);
        assert!(!store.is_readying(&draft));
        let now = store.item(&draft.id).unwrap().clone();
        store.answer = Some(Ok(()));
        store.add_reviewer(&now, &Person::new("maya", "Maya"));
        settle(&mut store);
        assert_eq!(usernames(&store, &draft.id), ["sam", "maya"]);
    }

    #[test]
    fn a_refused_edit_leaves_a_draft_marked_ready_meanwhile() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        let draft = unasked_draft(&mut store);
        store.answer = Some(Err("no".into()));
        store.set_open(&draft, false);
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0].draft = false;
        settle(&mut store);
        let now = store.item(&draft.id).unwrap();
        assert!(!now.draft, "not a draft again");
        assert!(now.is_open() && now.closed_at.is_none(), "the refused close is undone");
    }

    #[test]
    fn an_ask_that_no_longer_fits_is_dropped_and_the_queue_still_refreshes() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        let draft = unasked_draft(&mut store);
        store.hold_refreshes();
        store.answer = Some(Ok(()));
        store.host_says = Some(Ok(NOBODY));
        store.mark_ready(&draft, Some(Person::new("maya", "Maya")));
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0].state = "closed".into();
        settle(&mut store);
        assert!(!usernames(&store, &draft.id).contains(&"maya".to_string()));
        assert!(store.refresh_queued(), "nothing else would refresh");
        assert!(store.toast.as_deref().unwrap().contains("Didn’t ask Maya"));
    }

    #[test]
    fn someone_else_asked_meanwhile_still_leaves_the_default_to_ask() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        let draft = unasked_draft(&mut store);
        store.hold_refreshes();
        store.answer = Some(Ok(()));
        store.host_says = Some(Ok(ReviewRequests { open: true, people: vec!["sam".into()] }));
        store.mark_ready(&draft, Some(Person::new("maya", "Maya")));
        store.answer = Some(Ok(()));
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0].reviewers.push(asked("sam"));
        settle(&mut store);
        assert!(usernames(&store, &draft.id).contains(&"maya".to_string()), "{:?}", store.toast);
    }

    fn settle_all(store: &mut Store, count: usize) {
        for _ in 0..400 {
            store.poll(0.0);
            if store.finished.len() >= count {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the actions never landed");
    }

    #[test]
    fn a_request_with_the_same_id_on_another_host_is_left_alone() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        let draft = unasked_draft(&mut store);
        store.answer = Some(Ok(()));
        store.host_says = Some(Ok(NOBODY));
        store.mark_ready(&draft, Some(Person::new("maya", "Maya")));
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0].host = Some("gitlab.other.example".into());
        let other = store.item(&draft.id).unwrap().clone();
        assert!(!store.is_readying(&other), "not the one being marked ready");
        settle(&mut store);
        let now = store.item(&draft.id).unwrap();
        assert!(now.draft && now.reviewers.is_empty(), "neither shown ready nor asked");
        assert!(store.toast.as_deref().unwrap().contains("Didn’t ask Maya"), "{:?}", store.toast);
    }

    #[test]
    fn what_the_host_says_after_mark_ready_decides_the_ask() {
        let _serial = crate::test_support::serial();
        let closed = ReviewRequests { open: false, people: Vec::new() };
        let maya = ReviewRequests { open: true, people: vec!["Maya".into()] };
        for (said, why) in [(Ok(maya), "Maya is asked already"), (Ok(closed), "it isn’t open any more"), (Err("timed out".to_string()), "timed out")] {
            let (mut store, _) = store();
            let draft = unasked_draft(&mut store);
            store.hold_refreshes();
            store.answer = Some(Ok(()));
            store.host_says = Some(said);
            store.mark_ready(&draft, Some(Person::new("maya", "Maya")));
            settle(&mut store);
            assert!(usernames(&store, &draft.id).is_empty(), "{why}");
            assert!(store.toast.as_deref().unwrap().contains(why), "{:?}", store.toast);
            assert!(store.refresh_queued());
        }
    }

    #[test]
    fn a_mark_ready_that_may_have_gone_through_refreshes_once_the_hold_is_off() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        let draft = unasked_draft(&mut store);
        store.hold_refreshes();
        store.answer = Some(Err("glab didn't answer within a minute".into()));
        store.mark_ready(&draft, Some(Person::new("maya", "Maya")));
        assert!(!store.refresh_queued());
        settle(&mut store);
        assert!(!store.is_readying(&draft));
        assert!(store.refresh_queued());
    }

    #[test]
    fn a_refused_reviewer_edit_undoes_only_its_own_reviewer() {
        let _serial = crate::test_support::serial();
        let (mut store, _) = store();
        let draft = unasked_draft(&mut store);
        let item = &mut store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0];
        item.reviewers = vec![asked("sam"), asked("amari")];
        item.reviewers[0].state = ReviewState::Reviewed;
        let maya = Person::new("maya", "maya");

        let now = store.item(&draft.id).unwrap().clone();
        store.answer = Some(Err("no".into()));
        store.add_reviewer(&now, &maya);
        let now = store.item(&draft.id).unwrap().clone();
        store.answer = Some(Ok(()));
        store.remove_reviewer(&now, &asked("amari"));
        settle_all(&mut store, 2);
        assert_eq!(usernames(&store, &draft.id), ["sam"]);

        let now = store.item(&draft.id).unwrap().clone();
        store.answer = Some(Err("no".into()));
        store.remove_reviewer(&now, &now.reviewers[0]);
        let now = store.item(&draft.id).unwrap().clone();
        store.answer = Some(Ok(()));
        store.add_reviewer(&now, &maya);
        settle_all(&mut store, 4);
        assert_eq!(usernames(&store, &draft.id), ["sam", "maya"]);

        let now = store.item(&draft.id).unwrap().clone();
        store.answer = Some(Err("no".into()));
        store.ask_again(&now, vec![now.reviewers[0].clone()]);
        let now = store.item(&draft.id).unwrap().clone();
        store.answer = Some(Ok(()));
        store.add_reviewer(&now, &Person::new("marta", "marta"));
        settle_all(&mut store, 6);
        assert_eq!(usernames(&store, &draft.id), ["sam", "maya", "marta"]);
        assert_eq!(store.item(&draft.id).unwrap().reviewers[0].state, ReviewState::Reviewed);
    }

    #[test]
    fn a_reviewer_saved_before_their_kind_was_kept_is_left_alone() {
        let _serial = crate::test_support::serial();
        let saved = r#"{"person":{"username":"core","name":"Core"},"state":"Unreviewed","approved":false}"#;
        let core: Reviewer = serde_json::from_str(saved).unwrap();
        assert_eq!(core.kind, ReviewerKind::Unknown);
        assert_eq!(crate::data::reviewers::Favourites::default().star(&core), None);

        let (mut store, _) = store();
        let draft = unasked_draft(&mut store);
        let item = &mut store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0];
        item.draft = false;
        item.reviewers = vec![core.clone()];
        item.updated_at -= chrono::Duration::days(30);
        let now = store.item(&draft.id).unwrap().clone();
        assert!(!crate::data::mine::can_remove(&now, &core));
        assert!(crate::data::mine::ask_again(&now, &store.status_of(&now)).is_empty());
        store.answer = Some(Ok(()));
        store.remove_reviewer(&now, &core);
        store.ask_again(&now, vec![core.clone()]);
        store.add_reviewer(&now, &Person::new("core", "Core"));
        assert!(store.answer.take().is_some(), "none of them ran");
        assert_eq!(usernames(&store, &draft.id), ["core"]);
    }
}

mod saved {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::{Duration, SystemTime};

    use chrono::Utc;

    use crate::data::cache::{self, Disk, MAX_DETAILS, VERSION};
    use crate::data::cli::TAPE;
    use crate::data::forge::{Forge, QueueResult};
    use crate::data::inbox::Kind;
    use crate::data::models::{DiffRefs, Discussion, FileDiff, MergeRequest, ReviewState};
    use crate::data::prefs;
    use crate::data::store::{Account, Loadable, Msg, Store, Written};

    pub(super) struct Dir(PathBuf, #[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

    impl Dir {
        pub(super) fn new(name: &str) -> Dir {
            let turn = crate::test_support::serial();
            let path = std::env::temp_dir().join(format!("mrow-saved-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            Dir(path, turn)
        }

        pub(super) fn disk(&self) -> Disk {
            Disk::at(&self.0)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn live(dir: &Dir) -> Store {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut store = Store::default();
        store.bg.inert = true;
        store.restore(dir.disk());
        store
    }

    fn fetch(store: &mut Store, accounts: &BTreeMap<Forge, Account>) {
        let result = |a: &Account| QueueResult {
            setting: a.setting.clone(),
            me: a.me.clone().unwrap(),
            open: a.open.clone(),
            done: a.done.clone(),
            mine: a.mine.clone(),
            mine_error: None,
        };
        let fetch = store.start_refresh();
        store.land_queue(fetch, accounts.iter().map(|(f, a)| (*f, Ok(result(a)))).collect());
    }

    fn load(store: &mut Store, id: &str, files: Vec<FileDiff>, threads: Vec<Discussion>) {
        store.bg.send(Msg::Diffs { id: id.into(), request: 1, result: Ok((files, None)) });
        store.bg.send(Msg::Threads { id: id.into(), request: 1, result: Ok((threads, false)) });
        store.poll(0.0);
    }

    fn refs(n: &str) -> DiffRefs {
        DiffRefs { base_sha: format!("b{n}"), start_sha: format!("s{n}"), head_sha: format!("h{n}") }
    }

    fn land(store: &mut Store, id: &str, result: Result<(Vec<FileDiff>, Option<DiffRefs>), String>) {
        store.land_diffs(id, result);
        store.poll(0.0);
    }

    #[test]
    fn the_same_files_at_the_same_head_keep_the_loaded_copy_and_are_kept_for_the_new_time() {
        let dir = Dir::new("same");
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = live(&dir);
        fetch(&mut store, &accounts);
        let id = store.selected_id.clone().unwrap();
        let files = diffs[&id].clone();
        let threads = threads[&id].clone();
        let r = refs("a");
        store.bg.send(Msg::Threads { id: id.clone(), request: 1, result: Ok((threads.clone(), false)) });
        land(&mut store, &id, Ok((files.clone(), Some(r.clone()))));
        let held = store.diffs[&id].value().unwrap().clone();
        let before = store.item(&id).unwrap().updated_at;
        let now = before + chrono::Duration::minutes(5);
        let mut later = accounts.clone();
        later.values_mut().flat_map(|a| a.open.iter_mut().chain(&mut a.done).chain(&mut a.mine)).filter(|m| m.id == id).for_each(|m| m.updated_at = now);
        fetch(&mut store, &later);
        store.bg.send(Msg::Threads { id: id.clone(), request: 2, result: Ok((threads, false)) });
        store.poll(0.0);
        assert!(dir.disk().read_detail(&id, now).is_none(), "the changes on screen are from before the push");
        land(&mut store, &id, Ok((files, Some(r.clone()))));
        let after = store.diffs[&id].value().unwrap().clone();
        assert!(Rc::ptr_eq(&held, &after), "same files and head keep the copy on screen");
        let detail = dir.disk().read_detail(&id, now).expect("kept at the new time once both halves landed");
        assert_eq!(detail.files, diffs[&id]);
        assert_eq!(detail.refs, Some(r));
    }

    #[test]
    fn changed_refs_replace_the_loaded_copy_and_drop_its_commits() {
        let dir = Dir::new("refs");
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = live(&dir);
        fetch(&mut store, &accounts);
        let id = store.selected_id.clone().unwrap();
        let files = diffs[&id].clone();
        let (r0, r1) = (refs("0"), refs("1"));
        store.bg.send(Msg::Threads { id: id.clone(), request: 1, result: Ok((threads[&id].clone(), false)) });
        land(&mut store, &id, Ok((files.clone(), Some(r0))));
        let held = store.diffs[&id].value().unwrap().clone();
        store.commits.insert(id.clone(), Loadable::Failed("old".into()));
        land(&mut store, &id, Ok((files.clone(), Some(r1.clone()))));
        let next = store.diffs[&id].value().unwrap().clone();
        assert!(!Rc::ptr_eq(&held, &next), "another head is a new copy");
        assert_eq!(next.as_slice(), files.as_slice());
        assert_eq!(store.diff_refs.get(&id), Some(&r1));
        assert!(!store.commits.contains_key(&id), "the old head's commits are dropped");

        store.commits.insert(id.clone(), Loadable::Failed("old".into()));
        land(&mut store, &id, Ok((files.clone(), None)));
        let none = store.diffs[&id].value().unwrap().clone();
        assert!(!Rc::ptr_eq(&next, &none));
        assert_eq!(none.as_slice(), files.as_slice());
        assert!(!store.diff_refs.contains_key(&id), "no refs means the refs are gone");
        assert!(!store.commits.contains_key(&id));
    }

    #[test]
    fn an_error_keeps_the_loaded_copy_and_a_failed_list_shows_the_same_files_again() {
        let dir = Dir::new("failed");
        let (accounts, diffs, _) = crate::fixtures::load();
        let mut store = live(&dir);
        fetch(&mut store, &accounts);
        let id = store.selected_id.clone().unwrap();
        let files = diffs[&id].clone();
        land(&mut store, &id, Ok((files.clone(), None)));
        let held = store.diffs[&id].value().unwrap().clone();
        land(&mut store, &id, Err("no".into()));
        assert!(Rc::ptr_eq(&held, store.diffs[&id].value().unwrap()), "an error leaves what is on screen");
        land(&mut store, &id, Ok((files.clone(), None)));
        assert!(Rc::ptr_eq(&held, store.diffs[&id].value().unwrap()), "and the same files landing keep it");
        store.diffs.insert(id.clone(), Loadable::Failed("old".into()));
        land(&mut store, &id, Ok((files.clone(), None)));
        let shown = store.diffs[&id].value().expect("the files show again");
        assert_eq!(shown.as_slice(), files.as_slice());
    }

    #[test]
    fn a_reload_after_a_change_is_kept_only_once_both_halves_land() {
        let dir = Dir::new("reload");
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = live(&dir);
        fetch(&mut store, &accounts);
        let id = store.selected_id.clone().unwrap();
        load(&mut store, &id, diffs[&id].clone(), threads[&id].clone());
        let before = store.item(&id).unwrap().updated_at;
        assert!(dir.disk().read_detail(&id, before).is_some());

        let mut later = accounts.clone();
        let now = before + chrono::Duration::minutes(5);
        later.values_mut().flat_map(|a| a.open.iter_mut().chain(&mut a.mine)).filter(|m| m.id == id).for_each(|m| m.updated_at = now);
        fetch(&mut store, &later);
        store.bg.send(Msg::Threads { id: id.clone(), request: 2, result: Ok((threads[&id].clone(), false)) });
        store.poll(0.0);
        assert!(dir.disk().read_detail(&id, now).is_none(), "the changes on screen are from before the push");
        store.bg.send(Msg::Diffs { id: id.clone(), request: 2, result: Ok((diffs[&id].clone(), None)) });
        store.poll(0.0);
        assert!(dir.disk().read_detail(&id, now).is_some());
    }

    #[test]
    fn kept_lists_remember_the_host_setting_they_were_fetched_under() {
        let dir = Dir::new("setting");
        let (accounts, ..) = crate::fixtures::load();
        let mut store = live(&dir);
        fetch(&mut store, &accounts);
        prefs::update(|p| p.hostname = "gitlab.other.example".into());
        store.save_now();
        let saved = dir.disk().read_queue().unwrap();
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        assert_eq!(saved.accounts[&Forge::Gitlab].host, "");
    }

    fn lists(a: &Account) -> (Vec<MergeRequest>, Vec<MergeRequest>, Vec<MergeRequest>) {
        (a.open.clone(), a.done.clone(), a.mine.clone())
    }

    #[test]
    fn a_launch_opens_on_what_the_last_refresh_showed_until_the_next_lands() {
        let dir = Dir::new("round-trip");
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut first = live(&dir);
        assert!(first.accounts.is_empty() && !first.from_cache(), "nothing kept yet");
        fetch(&mut first, &accounts);
        let id = first.selected_id.clone().expect("a refresh opens one");
        load(&mut first, &id, diffs[&id].clone(), threads[&id].clone());
        assert!(cache::has_detail(&dir.disk(), &id), "the request on screen keeps its details");

        let saved = dir.disk().read_queue().expect("written after the refresh");
        assert_eq!(saved.version, VERSION);
        assert_eq!(saved.selected.as_deref(), Some(id.as_str()));

        let mut next = live(&dir);
        assert!(next.from_cache());
        for (forge, a) in &accounts {
            let got = &next.accounts[forge];
            assert_eq!(lists(got), lists(a), "{forge:?}");
            assert_eq!(got.me, a.me);
            assert_eq!(got.last_refreshed, first.accounts[forge].last_refreshed, "as old as the refresh it came from");
        }
        assert_eq!(next.selected_id.as_deref(), Some(id.as_str()), "on the request that was on screen");
        assert_eq!(next.diffs.get(&id).and_then(Loadable::value).map(|f| f.as_ref().clone()), Some(diffs[&id].clone()), "its changes at once");
        let shown = next.discussions.get(&id).and_then(Loadable::value).map(|t| t.len());
        assert_eq!(shown, Some(threads[&id].iter().filter(|t| !t.notes.iter().all(|n| n.system)).count()));

        let mut later = accounts.clone();
        later.get_mut(&Forge::Gitlab).unwrap().open.retain(|m| m.id == id);
        fetch(&mut next, &later);
        assert!(!next.from_cache());
        assert_eq!(next.accounts[&Forge::Gitlab].open.len(), 1);
        assert_eq!(dir.disk().read_queue().unwrap().accounts[&Forge::Gitlab].open.len(), 1, "and what's kept follows it");
    }

    #[test]
    fn details_are_reused_only_while_the_request_hasnt_changed() {
        let dir = Dir::new("stale");
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut first = live(&dir);
        fetch(&mut first, &accounts);
        let id = first.selected_id.clone().unwrap();
        load(&mut first, &id, diffs[&id].clone(), threads[&id].clone());
        let at = first.item(&id).unwrap().updated_at;
        assert!(dir.disk().read_detail(&id, at).is_some());
        assert!(dir.disk().read_detail(&id, at + chrono::Duration::seconds(1)).is_none(), "changed since: a push, a comment");

        let mut saved = dir.disk().read_queue().unwrap();
        for m in saved.accounts.values_mut().flat_map(|a| a.open.iter_mut().chain(&mut a.mine)) {
            if m.id == id {
                m.updated_at += chrono::Duration::minutes(5);
            }
        }
        dir.disk().write_queue_now(&saved);
        let next = live(&dir);
        assert_eq!(next.selected_id.as_deref(), Some(id.as_str()));
        assert_eq!(next.diffs.get(&id), Some(&Loadable::Loading), "loads instead of showing what may be out of date");
    }

    #[test]
    fn a_broken_or_older_file_is_ignored_and_written_over() {
        let dir = Dir::new("broken");
        let (accounts, _, _) = crate::fixtures::load();
        let path = cache::queue_path(&dir.disk());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();

        for bad in [r#"{"version":1,"saved_at":"2026-01-0"#.to_string(), "not json".into(), String::new(), r#"{"version":1}"#.into()] {
            std::fs::write(&path, &bad).unwrap();
            assert!(dir.disk().read_queue().is_none(), "{bad:?}");
            let store = live(&dir);
            assert!(store.accounts.is_empty() && !store.from_cache());
        }

        let mut first = live(&dir);
        fetch(&mut first, &accounts);
        let mut queue = dir.disk().read_queue().unwrap();
        queue.version = VERSION + 1;
        std::fs::write(&path, serde_json::to_vec(&queue).unwrap()).unwrap();
        assert!(dir.disk().read_queue().is_none());
        let mut store = live(&dir);
        assert!(store.accounts.is_empty());
        fetch(&mut store, &accounts);
        assert_eq!(dir.disk().read_queue().map(|q| q.version), Some(VERSION), "the refresh writes it over");

        let item = &accounts[&Forge::Gitlab].open[0];
        dir.disk().write_detail(&item.id, item.updated_at, &[], None, &[]);
        assert!(dir.disk().read_detail(&item.id, item.updated_at).is_some());
        let file = std::fs::read_dir(dir.0.join("details")).unwrap().flatten().next().unwrap().path();
        let json = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, json.replace(&format!("\"version\":{VERSION}"), "\"version\":0")).unwrap();
        assert!(dir.disk().read_detail(&item.id, item.updated_at).is_none(), "another version");
        std::fs::write(&file, &json[..json.len() / 2]).unwrap();
        assert!(dir.disk().read_detail(&item.id, item.updated_at).is_none(), "cut short");
        assert!(!file.exists());
    }

    #[test]
    fn an_older_save_never_lands_over_a_newer_one() {
        let dir = Dir::new("order");
        let disk = dir.disk();
        let (accounts, diffs, threads) = crate::fixtures::load();
        let item = &accounts[&Forge::Gitlab].open[0];
        let (files, resolved) = (&diffs[&item.id], &threads[&item.id]);
        let kept = || disk.read_detail(&item.id, item.updated_at).map(|d| d.threads);
        cache::last_first(|| {
            disk.write_detail(&item.id, item.updated_at, files, None, resolved);
            disk.write_detail(&item.id, item.updated_at, files, None, &[]);
        });
        assert_eq!(kept(), Some(Vec::new()));
        cache::last_first(|| {
            disk.write_detail(&item.id, item.updated_at, files, None, resolved);
            disk.write_detail("gitlab:acme/web!1", item.updated_at, files, None, &[]);
        });
        assert_eq!(kept().as_ref(), Some(resolved));
        assert!(cache::has_detail(&disk, "gitlab:acme/web!1"));
    }

    #[test]
    fn review_forges_reversed_per_forge_queue_writes_keep_both_accounts_and_selection() {
        for (name, order) in [("gitlab-first", [Forge::Gitlab, Forge::Github]), ("github-first", [Forge::Github, Forge::Gitlab])] {
            let dir = Dir::new(&format!("forges-{name}"));
            let disk = dir.disk();
            let (lists, ..) = crate::fixtures::load();
            let result = |a: &Account| QueueResult {
                setting: a.setting.clone(),
                me: a.me.clone().unwrap(),
                open: a.open.clone(),
                done: a.done.clone(),
                mine: a.mine.clone(),
                mine_error: None,
            };
            let mut store = live(&dir);
            store.set_all_accounts(true);
            let fetch = store.start_refresh();
            cache::last_first(|| {
                for forge in order {
                    store.bg.send(Msg::Queue(fetch, forge, Ok(result(&lists[&forge]))));
                    store.poll(0.0);
                }
            });
            let saved = disk.read_queue().expect("the newer per-forge save is on disk");
            assert_eq!(saved.accounts.keys().copied().collect::<Vec<_>>(), Forge::ALL.to_vec(), "{name}: both forges are kept");
            assert_eq!(saved.accounts[&Forge::Gitlab].open, lists[&Forge::Gitlab].open, "{name}: GitLab's list is kept");
            assert_eq!(saved.accounts[&Forge::Github].open, lists[&Forge::Github].open, "{name}: GitHub's list is kept");
            assert_eq!(saved.selected, store.selected_id, "{name}: the selection is kept");
            assert!(
                saved.selected.as_deref().and_then(|id| store.item(id)).is_some_and(|item| item.forge == order[0]),
                "{name}: the first forge's request is selected"
            );
        }
    }

    #[test]
    fn only_the_most_recently_used_details_are_kept() {
        let dir = Dir::new("lru");
        let disk = dir.disk();
        let (accounts, diffs, threads) = crate::fixtures::load();
        let item = &accounts[&Forge::Gitlab].open[0];
        let (files, discussions) = (&diffs[&item.id], &threads[&item.id]);
        let ids: Vec<String> = (0..MAX_DETAILS + 5).map(|i| format!("gitlab:acme/web!{i}")).collect();
        let base = SystemTime::now() - Duration::from_secs(3600);
        for (i, id) in ids.iter().enumerate() {
            disk.write_detail(id, item.updated_at, files, None, discussions);
            cache::set_used(&disk, id, base + Duration::from_secs(i as u64));
        }
        let kept: Vec<bool> = ids.iter().map(|id| cache::has_detail(&disk, id)).collect();
        assert_eq!(kept.iter().filter(|k| **k).count(), MAX_DETAILS);
        assert!(kept[..5].iter().all(|k| !k) && kept[5..].iter().all(|k| *k), "{kept:?}");

        let back = disk.read_detail(&ids[5], item.updated_at).expect("kept whole");
        assert_eq!(&back.files, files);
        disk.write_detail("gitlab:acme/web!new", item.updated_at, files, None, discussions);
        assert!(cache::has_detail(&disk, &ids[5]));
        assert!(!cache::has_detail(&disk, &ids[6]));

        let size = std::fs::read_dir(dir.0.join("details")).unwrap().flatten().map(|e| e.metadata().unwrap().len()).max().unwrap();
        cache::prune(&dir.0.join("details"), 100, size * 3 + size / 2);
        assert_eq!(std::fs::read_dir(dir.0.join("details")).unwrap().count(), 3);
        assert!(cache::has_detail(&disk, "gitlab:acme/web!new") && cache::has_detail(&disk, &ids[5]));
    }

    fn wait(store: &mut Store) {
        for _ in 0..40 {
            store.poll(0.0);
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn details_read_from_disk_before_a_refresh_dont_land_after_it() {
        let dir = Dir::new("evicted");
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = live(&dir);
        fetch(&mut store, &accounts);
        let here = store.selected_id.clone().unwrap();
        let other = store.every_id().into_iter().find(|id| *id != here && diffs.contains_key(id) && threads.contains_key(id)).unwrap();
        let at = store.item(&other).unwrap().updated_at;
        dir.disk().write_detail(&other, at, &diffs[&other], None, &threads[&other]);
        let loaded =
            |store: &Store| store.diffs.get(&other).and_then(Loadable::value).is_some() || store.discussions.get(&other).and_then(Loadable::value).is_some();

        *TAPE.lock().unwrap() = Some(Vec::new());
        store.bg.inert = false;
        store.select(Some(other.clone()));
        store.select(Some(here));
        fetch(&mut store, &accounts);
        wait(&mut store);
        assert!(!loaded(&store), "read before the refresh, and shown after it");
        store.select(Some(other.clone()));
        wait(&mut store);
        assert!(loaded(&store));
        *TAPE.lock().unwrap() = None;
    }

    #[test]
    fn an_edit_the_forge_hasnt_taken_isnt_kept() {
        let dir = Dir::new("unsaved");
        let (accounts, ..) = crate::fixtures::load();
        let mut store = live(&dir);
        fetch(&mut store, &accounts);
        let item = accounts[&Forge::Gitlab].mine[0].clone();
        let kept = || {
            let queue = dir.disk().read_queue().unwrap();
            queue.accounts[&Forge::Gitlab].mine.iter().find(|m| m.id == item.id).unwrap().clone()
        };
        let retitle = |store: &mut Store, title: &str| {
            let from = Written { title: item.title.clone(), description: item.description.clone() };
            store.answer = Some(Ok(()));
            store.edit_request(&item, &from, title, &item.description);
        };
        retitle(&mut store, "Mine");
        retitle(&mut store, "Mine, again");
        fetch(&mut store, &accounts);
        assert_eq!(store.item(&item.id).unwrap().title, "Mine, again", "it shows");
        assert_eq!(kept(), item, "written as the refresh landed");
        std::fs::remove_file(cache::queue_path(&dir.disk())).unwrap();
        store.save_now();
        assert_eq!(kept(), item, "and on quitting");

        let mut store = live(&dir);
        *TAPE.lock().unwrap() = Some(Vec::new());
        store.hold_refreshes();
        store.bg.inert = false;
        retitle(&mut store, "Mine");
        wait(&mut store);
        *TAPE.lock().unwrap() = None;
        store.save_now();
        assert_eq!(kept().title, "Mine");
    }

    #[test]
    fn a_resolve_the_forge_hasnt_taken_isnt_kept() {
        for answer in [Ok(()), Err("no".to_string())] {
            let dir = Dir::new("unresolved");
            let (accounts, diffs, _) = crate::fixtures::load();
            let mut store = live(&dir);
            fetch(&mut store, &accounts);
            let id = store.selected_id.clone().unwrap();
            let item = store.item(&id).unwrap().clone();
            let mut thread = crate::fixtures::inbox_reply();
            thread.notes.iter_mut().for_each(|n| (n.resolvable, n.resolved) = (Some(true), Some(false)));
            load(&mut store, &id, diffs[&id].clone(), vec![thread.clone()]);
            let kept = || dir.disk().read_detail(&id, item.updated_at).unwrap().threads[0].notes[0].resolved == Some(true);
            assert!(!kept());

            store.set_resolved(&item, &thread, true);
            fetch(&mut store, &accounts);
            store.bg.send(Msg::Threads { id: id.clone(), request: 2, result: Ok((vec![thread.clone()], false)) });
            store.bg.send(Msg::Diffs { id: id.clone(), request: 2, result: Ok((diffs[&id][..1].to_vec(), None)) });
            store.poll(0.0);
            assert!(!kept(), "it shows resolved, and the forge hasn't said so");
            let took = answer.is_ok();
            store.bg.send(Msg::Resolved { id: id.clone(), thread: thread.id.clone(), resolved: true, result: answer });
            store.poll(0.0);
            assert_eq!(kept(), took);
        }
    }

    #[test]
    fn pr97_restored_marks_survive_disabling_the_forge_but_the_tab_goes() {
        use crate::data::models::CommitMark;

        let dir = Dir::new("pr97-forge-marks");
        let (lists, ..) = crate::fixtures::load();
        let mut first = live(&dir);
        fetch(&mut first, &lists);
        let github = lists[&Forge::Github].open[0].clone();
        let missing = crate::fixtures::request_id(Forge::Gitlab, "fieldnotes/ledger", "999");
        let file = crate::fixtures::big_diff(1, 1).remove(0);
        let gl_sha = "a".repeat(40);
        let gh_sha = "b".repeat(40);
        let viewed = BTreeMap::from([(file.id(), file.digest)]);
        let marks = BTreeMap::from([(gl_sha.clone(), CommitMark::Skipped)]);
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        p.viewed_files.insert(missing.clone(), viewed.clone());
        p.commit_marks.insert(missing.clone(), marks.clone());
        p.last_seen.insert(missing.clone(), 12.5);
        p.tabs = vec![missing.clone(), github.id.clone()];
        prefs::set_ephemeral(Some(p));
        let mut store = Store::default();
        store.bg.inert = true;
        store.restore(dir.disk());
        assert!(store.from_cache(), "the queue was restored from the cache");
        assert!(store.item(&missing).is_none(), "the stale GitLab list has no such request");
        let result = |forge: Forge| -> Result<QueueResult, String> {
            let a = &lists[&forge];
            Ok(QueueResult {
                setting: a.setting.clone(),
                me: a.me.clone().unwrap(),
                open: a.open.clone(),
                done: a.done.clone(),
                mine: a.mine.clone(),
                mine_error: None,
            })
        };
        let land = |store: &mut Store, fetch: u64, forge: Forge, outcome: Result<QueueResult, String>| {
            store.bg.send(Msg::Queue(fetch, forge, outcome));
            store.poll(0.0);
        };

        store.refresh();
        let gl = store.fetch_of(Forge::Gitlab).unwrap();
        let gh = store.fetch_of(Forge::Github).unwrap();
        land(&mut store, gh, Forge::Github, result(Forge::Github));
        store.set_viewed(true, &file, &github);
        store.set_commit_mark(&github, &gh_sha, Some(CommitMark::Viewed));
        store.select(Some(github.id.clone()));
        let kept = |store: &Store, tab: bool| {
            assert_eq!(store.viewed_files.get(&missing), Some(&viewed), "stale GitLab viewed file stays");
            assert_eq!(store.commit_marks.get(&missing), Some(&marks), "stale GitLab commit mark stays");
            assert_eq!(store.last_seen.get(&missing), Some(&12.5), "stale GitLab seen mark stays");
            assert_eq!(store.tabs.contains(&missing), tab, "GitLab tab");
            let saved = prefs::get();
            assert_eq!(saved.viewed_files.get(&missing), Some(&viewed), "stale GitLab viewed file stays saved");
            assert_eq!(saved.commit_marks.get(&missing), Some(&marks), "stale GitLab commit mark stays saved");
            assert_eq!(saved.last_seen.get(&missing), Some(&12.5), "stale GitLab seen mark stays saved");
            assert_eq!(saved.tabs.contains(&missing), tab, "saved GitLab tab");
        };
        kept(&store, true);

        land(&mut store, gl, Forge::Gitlab, Err("GitLab connection dropped".into()));
        kept(&store, true);

        store.refresh();
        let gl_again = store.fetch_of(Forge::Gitlab).expect("GitLab refreshes again");
        let gh_again = store.fetch_of(Forge::Github).expect("GitHub refreshes again");
        assert_ne!(gl_again, gl);
        assert_ne!(gh_again, gh);
        land(&mut store, gh_again, Forge::Github, result(Forge::Github));
        store.set_viewed(true, &file, &github);
        store.set_commit_mark(&github, &gh_sha, Some(CommitMark::Viewed));
        store.select(Some(github.id.clone()));
        kept(&store, true);

        prefs::update(|p| p.gitlab_enabled = false);
        store.refresh();
        let gh2 = store.fetch_of(Forge::Github).expect("GitHub refreshes alone");
        assert_ne!(gh2, gh_again);
        land(&mut store, gh2, Forge::Github, result(Forge::Github));
        assert!(store.tabs.contains(&github.id), "existing tab stays");
        store.set_viewed(true, &file, &github);
        store.set_commit_mark(&github, &gh_sha, Some(CommitMark::Viewed));
        store.select(Some(github.id.clone()));
        kept(&store, false);
        assert!(prefs::get().tabs.contains(&github.id), "existing tab stays saved");
    }

    fn three_launches(dir: &Dir) -> Vec<(String, Kind)> {
        let (accounts, _, _) = crate::fixtures::load();
        let mut first = live(dir);
        fetch(&mut first, &accounts);
        assert!(first.inbox.is_empty(), "a first look is no news");
        let snapshot = prefs::read(|p| p.inbox_snapshot.clone()).expect("the first look keeps a snapshot");

        let mut next = live(dir);
        prefs::update(|p| p.inbox_snapshot = Some(snapshot.clone()));
        assert!(next.from_cache());
        assert!(next.inbox.is_empty());
        assert_eq!(prefs::read(|p| p.inbox_snapshot.clone()).as_ref(), Some(&snapshot), "the cache doesn't count as a look");
        fetch(&mut next, &accounts);
        assert!(next.inbox.is_empty(), "nothing changed: {:?}", next.inbox);
        let snapshot = prefs::read(|p| p.inbox_snapshot.clone()).expect("the refresh keeps a snapshot");

        let mut later = accounts.clone();
        let gitlab = later.get_mut(&Forge::Gitlab).unwrap();
        let mut asked = gitlab.open[0].clone();
        let added = crate::fixtures::request_id(Forge::Gitlab, "fieldnotes/ledger", "999");
        asked.id = added.clone();
        asked.iid = "999".into();
        asked.my_state = ReviewState::Unreviewed;
        asked.requested_at = Utc::now();
        asked.first_requested_at = asked.requested_at;
        asked.requested_at_is_guess = false;
        gitlab.open.push(asked);
        let mut third = live(dir);
        prefs::update(|p| p.inbox_snapshot = Some(snapshot));
        assert!(third.item(&added).is_none(), "not in what was kept");
        fetch(&mut third, &later);
        third.inbox.iter().map(|e| (e.request.clone(), e.kind)).collect()
    }

    #[test]
    fn opening_filled_brings_no_news_and_hides_none() {
        let dir = Dir::new("inbox");
        assert_eq!(three_launches(&dir), [(crate::fixtures::request_id(Forge::Gitlab, "fieldnotes/ledger", "999"), Kind::ReviewAsked)], "news, once");
    }

    #[test]
    fn github_patches_upgrade_drops_v1_cache_and_keeps_prefs() {
        use crate::data::models::CommitMark;

        let dir = Dir::new("upgrade");
        let (accounts, ..) = crate::fixtures::load();
        let mut first = live(&dir);
        fetch(&mut first, &accounts);
        let tab = accounts[&Forge::Gitlab].open[1].clone();
        first.select(Some(tab.id.clone()));
        let files = crate::data::github::commit_files(super::GITHUB_COMMIT.as_bytes()).expect("files decode");
        let viewed = BTreeMap::from([(files[0].id(), files[0].digest)]);
        let marks = BTreeMap::from([("a".repeat(40), CommitMark::Viewed)]);
        load(&mut first, &tab.id, files, vec![]);
        first.save_now();
        let version = format!("\"version\":{VERSION}");
        let stale = |path: &std::path::Path| {
            let json = std::fs::read_to_string(path).unwrap();
            assert!(json.contains(&version), "written at the current version");
            std::fs::write(path, json.replacen(&version, "\"version\":1", 1)).unwrap();
        };
        stale(&cache::queue_path(&dir.disk()));
        let detail = std::fs::read_dir(dir.0.join("details")).unwrap().flatten().next().unwrap().path();
        stale(&detail);
        let mut p = prefs::get();
        p.tabs = vec![tab.id.clone()];
        p.viewed_files.insert(tab.id.clone(), viewed.clone());
        p.commit_marks.insert(tab.id.clone(), marks.clone());
        p.show_drafts = false;
        let p: prefs::Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        prefs::set_ephemeral(Some(p));
        let mut store = Store::default();
        store.bg.inert = true;
        store.restore(dir.disk());
        assert!(store.accounts.is_empty() && !store.from_cache() && store.selected_id.is_none(), "v1 queue is a cold miss");
        assert!(store.diffs.is_empty() && store.discussions.is_empty(), "v1 detail is a cold miss");
        assert!(dir.disk().read_queue().is_none() && dir.disk().read_detail(&tab.id, tab.updated_at).is_none(), "v1 files rejected");
        assert_eq!(store.tabs, vec![tab.id.clone()]);
        assert_eq!((store.viewed_files.get(&tab.id), store.commit_marks.get(&tab.id)), (Some(&viewed), Some(&marks)));
        store.refresh();
        let mut notices = 0;
        for f in Forge::ALL {
            let a = accounts[&f].clone();
            let q = Ok::<_, String>(QueueResult { setting: a.setting, me: a.me.unwrap(), open: a.open, done: a.done, mine: a.mine, mine_error: None });
            store.bg.send(Msg::Queue(store.fetch_of(f).unwrap(), f, q));
            notices += store.poll(0.0).1.notify.len();
        }
        assert_eq!(notices, 0, "no old notices");
        assert!(store.inbox.is_empty() && prefs::get().inbox.is_empty());
        assert_eq!(store.selected_id.as_deref(), Some(tab.id.as_str()), "first refresh selects the saved tab");
        assert!(store.diffs.get(&tab.id).and_then(Loadable::value).is_none(), "no old detail shown");
        let saved = prefs::get();
        assert_eq!(saved.tabs, vec![tab.id.clone()]);
        assert!(!saved.show_drafts && saved.viewed_files.get(&tab.id) == Some(&viewed) && saved.commit_marks.get(&tab.id) == Some(&marks));
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
    }
}

mod snooze {
    use std::collections::{BTreeMap, HashSet};

    use chrono::{Duration, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Utc};

    use crate::data::forge::Forge;
    use crate::data::inbox::{Event, Kind, notices};
    use crate::data::models::*;
    use crate::data::snooze::{
        Hold, Snooze, Wake, back_label, first_day, fold_label, morning_after, morning_word, prune, quiet, until, until_day, wake, wakes,
    };

    fn request(iid: &str) -> MergeRequest {
        let asked = Utc::now() - Duration::hours(5);
        MergeRequest {
            id: format!("id-{iid}"),
            iid: iid.into(),
            title: format!("Request {iid}"),
            web_url: String::new(),
            project_path: "group/project".into(),
            project_name: "project".into(),
            author: Person::new("maya", "Maya Lind"),
            created_at: asked,
            updated_at: asked,
            merged_at: None,
            closed_at: None,
            state: "opened".into(),
            draft: false,
            source_branch: format!("branch-{iid}"),
            target_branch: "main".into(),
            merge_status: Some("not_approved".into()),
            comment_count: 2,
            description: String::new(),
            reviewers: vec![Reviewer { person: Person::new("sam", "Sam"), state: ReviewState::Unreviewed, approved: false, kind: ReviewerKind::Person }],
            approved_by: vec![],
            additions: 10,
            deletions: 4,
            file_count: 2,
            pipeline: Some(PipelineStatus::Running),
            labels: vec![],
            requested_at: asked,
            first_requested_at: asked,
            requested_by: None,
            requested_at_is_guess: false,
            my_state: ReviewState::Unreviewed,
            forge: Forge::Gitlab,
            unresolved_threads: Some(1),
            failed_job: None,
            auto_merge: false,
            merge_method: None,
            my_review_at: None,
            pushed_since_review: None,
            head_sha: None,
            source_project: None,
            default_branch: None,
            host: None,
        }
    }

    fn held(item: &MergeRequest, hold: Hold, mine: bool) -> Snooze {
        Snooze::new(item, hold, mine, Utc::now())
    }

    fn at(day: u32, hour: u32) -> chrono::DateTime<FixedOffset> {
        FixedOffset::east_opt(3600).unwrap().with_ymd_and_hms(2026, 11, day, hour, 30, 0).unwrap()
    }

    #[test]
    fn tomorrow_is_the_next_working_morning() {
        let morning =
            |day: u32, hour: u32| morning_after(&at(day, hour)).with_timezone(&FixedOffset::east_opt(3600).unwrap()).format("%a %d %H:%M").to_string();
        assert_eq!(morning(18, 15), "Thu 19 09:00", "Wednesday afternoon wakes Thursday at 9");
        assert_eq!(morning(20, 15), "Mon 23 09:00", "Friday waits for Monday");
        assert_eq!(morning(21, 11), "Mon 23 09:00", "so does Saturday");
        assert_eq!(morning(22, 11), "Mon 23 09:00", "and Sunday");
        assert_eq!(morning(17, 2), "Tue 17 09:00", "before 5:00 it's still last night");
        assert_eq!(morning(20, 2), "Fri 20 09:00", "a Friday night owl is woken on Friday");
        assert_eq!((morning_word(&at(18, 15)), morning_word(&at(20, 15))), ("Tomorrow", "Monday"));
    }

    #[test]
    fn the_fold_says_when_each_comes_back() {
        let now = at(18, 15);
        let back = |day: u32, hour: u32| back_label(Hold::Time(at(day, hour).to_utc()), &now);
        assert_eq!(back(19, 9), "Back tomorrow at 9:30");
        assert_eq!(back(23, 9), "Back Monday at 9:30");
        assert_eq!(back(18, 20), "Back at 20:30");
        assert_eq!(back(30, 9), "Back on Nov 30 at 9:30");
        assert_eq!(back_label(Hold::Change, &now), "Back when it changes");
        assert_eq!(back_label(Hold::Mute, &now), "Muted");
        assert_eq!((fold_label(3, 0), fold_label(2, 1), fold_label(0, 1)), ("3 snoozed".into(), "2 snoozed, 1 muted".into(), "1 muted".into()));
    }

    #[test]
    fn a_picked_day_wakes_that_morning() {
        let zone = FixedOffset::east_opt(3600).unwrap();
        let day = |d: u32| NaiveDate::from_ymd_opt(2026, 11, d).unwrap();
        let wakes = |d: u32, now: chrono::DateTime<FixedOffset>| match until_day(day(d), &now) {
            Some(Hold::Time(at)) => Some(at.with_timezone(&zone).format("%a %d %H:%M").to_string()),
            _ => None,
        };
        let now = at(18, 15);
        assert_eq!(wakes(19, now).as_deref(), Some("Thu 19 09:00"), "the same morning Snooze Until Tomorrow picks");
        assert_eq!(until_day(day(19), &now), Some(Hold::Time(morning_after(&now))));
        assert_eq!(wakes(21, now).as_deref(), Some("Sat 21 09:00"), "a picked Saturday is taken at its word");
        assert_eq!(wakes(30, now).as_deref(), Some("Mon 30 09:00"));
        assert_eq!(wakes(18, now), None, "this morning is gone by the afternoon");
        assert_eq!(wakes(17, now), None, "and so is yesterday's");
        assert_eq!(first_day(&now), day(19));
        assert_eq!(wakes(18, at(18, 2)).as_deref(), Some("Wed 18 09:00"));
        assert_eq!(first_day(&at(18, 2)), day(18));
        assert_eq!(first_day(&at(18, 9)), day(19), "at 9:30 it has just passed");
    }

    #[derive(Clone, Copy, Debug)]
    struct Springs;

    impl Springs {
        fn local(day: u32, hour: u32) -> NaiveDateTime {
            NaiveDate::from_ymd_opt(2027, 3, day).unwrap().and_hms_opt(hour, 0, 0).unwrap()
        }
    }

    impl TimeZone for Springs {
        type Offset = FixedOffset;

        fn from_offset(_: &FixedOffset) -> Self {
            Springs
        }

        fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<FixedOffset> {
            self.offset_from_local_datetime(&local.and_hms_opt(12, 0, 0).unwrap())
        }

        fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<FixedOffset> {
            if *local < Self::local(28, 2) {
                LocalResult::Single(FixedOffset::east_opt(3600).unwrap())
            } else if *local < Self::local(28, 3) {
                LocalResult::None
            } else {
                LocalResult::Single(FixedOffset::east_opt(7200).unwrap())
            }
        }

        fn offset_from_utc_date(&self, utc: &NaiveDate) -> FixedOffset {
            self.offset_from_utc_datetime(&utc.and_hms_opt(12, 0, 0).unwrap())
        }

        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
            FixedOffset::east_opt(if *utc < Self::local(28, 1) { 3600 } else { 7200 }).unwrap()
        }
    }

    #[test]
    fn a_picked_day_is_nine_on_the_wall_clock_across_a_clock_change() {
        let now = Springs.from_local_datetime(&Springs::local(26, 15)).unwrap();
        let day = |d: u32| NaiveDate::from_ymd_opt(2027, 3, d).unwrap();
        let utc = |d: u32| match until_day(day(d), &now) {
            Some(Hold::Time(at)) => at.format("%d %H:%M").to_string(),
            other => panic!("no snooze until the {d}th: {other:?}"),
        };
        assert_eq!(utc(27), "27 08:00", "9:00 an hour east of UTC");
        assert_eq!(utc(28), "28 07:00", "9:00 two hours east, on the day the clocks change");
        assert_eq!(utc(29), "29 07:00", "and after it: not 72 hours on from Friday's 9:00");
        let monday = until_day(day(29), &now).unwrap();
        assert_eq!(back_label(monday, &now), "Back Monday at 9:00");
        assert_eq!(back_label(until_day(day(27), &now).unwrap(), &now), "Back tomorrow at 9:00");
    }

    #[test]
    fn a_day_further_off_is_said_by_its_date() {
        let zone = FixedOffset::east_opt(3600).unwrap();
        let now = at(18, 15);
        let said = |y: i32, m: u32, d: u32| {
            let hold = until_day(NaiveDate::from_ymd_opt(y, m, d).unwrap(), &now).expect("a morning to come");
            let Hold::Time(when) = hold else { panic!("a time") };
            assert_eq!(when.with_timezone(&zone).format("%Y-%m-%d %H:%M").to_string(), format!("{y}-{m:02}-{d:02} 09:00"));
            (back_label(hold, &now), until(when, &now))
        };
        assert_eq!(said(2026, 11, 24), ("Back Tuesday at 9:00".into(), "Tuesday at 9:00".into()), "within the week, the weekday");
        assert_eq!(said(2026, 11, 25), ("Back on Nov 25 at 9:00".into(), "Nov 25 at 9:00".into()), "a week on, the date");
        assert_eq!(said(2026, 12, 3), ("Back on Dec 3 at 9:00".into(), "Dec 3 at 9:00".into()));
        assert_eq!(said(2027, 1, 5), ("Back on Jan 5, 2027 at 9:00".into(), "Jan 5, 2027 at 9:00".into()), "next year says so");
        assert_eq!(said(2028, 2, 29), ("Back on Feb 29, 2028 at 9:00".into(), "Feb 29, 2028 at 9:00".into()));
        let eve = zone.with_ymd_and_hms(2026, 12, 31, 15, 0, 0).unwrap();
        let first = until_day(NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(), &eve).unwrap();
        assert_eq!(back_label(first, &eve), "Back tomorrow at 9:00");
    }

    #[test]
    fn a_snooze_until_tomorrow_wakes_on_the_clock() {
        let item = request("1");
        let soon = Utc::now() + Duration::hours(12);
        let s = held(&item, Hold::Time(soon), false);
        assert_eq!(wakes(&s, Some(&item), Utc::now()), None);
        let mut commented = item.clone();
        commented.comment_count += 3;
        assert_eq!(wakes(&s, Some(&commented), Utc::now()), None, "comments wait for the morning");
        assert_eq!(wakes(&s, None, soon), Some(Wake::Time), "it comes back even off the list");

        let mut holds = BTreeMap::from([(item.id.clone(), s)]);
        assert!(wake(&mut holds, |_| Some(&item), Utc::now()).is_empty());
        assert_eq!(wake(&mut holds, |_| Some(&item), soon + Duration::seconds(1)), [(item.id.clone(), Wake::Time)]);
        assert!(holds.is_empty());
    }

    #[test]
    fn being_asked_again_ends_a_snooze_until_tomorrow() {
        let item = request("1");
        let s = held(&item, Hold::Time(Utc::now() + Duration::hours(12)), false);
        let mut again = item.clone();
        again.requested_at = Utc::now();
        assert_eq!(wakes(&s, Some(&again), Utc::now()), Some(Wake::Changed));
        let mut guessed = again.clone();
        guessed.requested_at_is_guess = true;
        assert_eq!(wakes(&s, Some(&guessed), Utc::now()), None, "a guessed time is no new ask");
    }

    #[test]
    fn a_review_wakes_on_a_push_a_comment_or_a_new_ask() {
        let item = request("1");
        let s = held(&item, Hold::Change, false);
        let woke = |change: fn(&mut MergeRequest)| {
            let mut m = item.clone();
            change(&mut m);
            wakes(&s, Some(&m), Utc::now())
        };
        assert_eq!(woke(|_| {}), None);
        assert_eq!(woke(|m| m.pipeline = Some(PipelineStatus::Success)), None, "a pipeline finishing isn't a change to look at");
        assert_eq!(woke(|m| m.updated_at = Utc::now()), None, "nor a bare timestamp");
        assert_eq!(woke(|m| m.comment_count += 1), Some(Wake::Changed), "a new comment");
        assert_eq!(woke(|m| m.additions += 6), Some(Wake::Changed), "a new push");
        assert_eq!(woke(|m| m.requested_at = Utc::now()), Some(Wake::Changed), "asked again");
    }

    #[test]
    fn a_list_without_diff_stats_is_no_push() {
        let mut item = request("1");
        (item.additions, item.deletions, item.file_count) = (0, 0, 0);
        let s = held(&item, Hold::Change, false);
        let mut sized = item.clone();
        (sized.additions, sized.deletions, sized.file_count) = (12, 3, 2);
        assert_eq!(wakes(&s, Some(&sized), Utc::now()), None, "the stats arriving isn't a push");
        let s = held(&sized, Hold::Change, false);
        assert_eq!(wakes(&s, Some(&item), Utc::now()), None, "nor them going missing");
    }

    #[test]
    fn one_of_mine_wakes_on_reviewers_not_on_my_own_push() {
        let mut item = request("2");
        item.my_state = ReviewState::Unknown;
        let s = held(&item, Hold::Change, true);
        let woke = |change: fn(&mut MergeRequest)| {
            let mut m = item.clone();
            change(&mut m);
            wakes(&s, Some(&m), Utc::now())
        };
        assert_eq!(woke(|m| m.additions += 40), None, "my own push");
        assert_eq!(woke(|m| m.reviewers[0].state = ReviewState::Unapproved), None, "an approval my push reset");
        assert_eq!(
            woke(|m| {
                m.reviewers[0].state = ReviewState::Approved;
                m.approved_by.push("sam".into());
            }),
            Some(Wake::Changed)
        );
        assert_eq!(woke(|m| m.reviewers[0].state = ReviewState::RequestedChanges), Some(Wake::Changed));
        assert_eq!(woke(|m| m.pipeline = Some(PipelineStatus::Failed)), Some(Wake::Changed));
        assert_eq!(woke(|m| m.unresolved_threads = Some(2)), Some(Wake::Changed));
        assert_eq!(woke(|m| m.unresolved_threads = Some(0)), None, "a thread resolved is no news");
    }

    #[test]
    fn a_mute_holds_through_everything() {
        let item = request("1");
        let s = held(&item, Hold::Mute, false);
        let mut busy = item.clone();
        busy.requested_at = Utc::now();
        busy.comment_count += 9;
        busy.additions += 100;
        assert_eq!(wakes(&s, Some(&busy), Utc::now() + Duration::days(30)), None, "asked again, pushed to and talked about");
    }

    #[test]
    fn holds_go_once_their_request_has() {
        let (a, b, c) = (request("1"), request("2"), request("3"));
        let mut other = request("4");
        other.forge = Forge::Github;
        let mut holds: BTreeMap<String, Snooze> = [&a, &b, &c, &other].iter().map(|m| (m.id.clone(), held(m, Hold::Mute, false))).collect();
        let now = Utc::now();
        let open: HashSet<&str> = HashSet::from([a.id.as_str()]);
        let ended: HashSet<&str> = HashSet::from([b.id.as_str()]);
        prune(&mut holds, Forge::Gitlab, &open, &ended, now);
        assert!(holds.contains_key(&a.id) && !holds.contains_key(&b.id), "a merged or closed one goes at once");
        assert_eq!(holds[&c.id].missing_since, Some(now), "a missing one is given a while");
        assert!(holds.contains_key(&other.id) && holds[&other.id].missing_since.is_none(), "the other account is left alone");

        prune(&mut holds, Forge::Gitlab, &HashSet::from([a.id.as_str(), c.id.as_str()]), &HashSet::new(), now + Duration::hours(1));
        assert_eq!(holds[&c.id].missing_since, None);
        prune(&mut holds, Forge::Gitlab, &open, &HashSet::new(), now + Duration::hours(2));
        prune(&mut holds, Forge::Gitlab, &open, &HashSet::new(), now + Duration::days(2));
        assert!(holds.contains_key(&c.id), "two days from when it went missing, not from the first look");
        prune(&mut holds, Forge::Gitlab, &open, &HashSet::new(), now + Duration::days(2) + Duration::hours(2));
        assert!(!holds.contains_key(&c.id));
    }

    fn event(request: &MergeRequest, kind: Kind) -> Event {
        Event {
            id: format!("{}|{kind:?}", request.id),
            request: request.id.clone(),
            forge: request.forge,
            kind,
            title: format!("{kind:?}"),
            subject: request.title.clone(),
            reference: request.short_reference(),
            url: String::new(),
            at: Utc::now(),
            target: Default::default(),
            done: false,
        }
    }

    #[test]
    fn held_requests_neither_ring_nor_light_the_bell() {
        let (snoozed, muted, free) = (request("1"), request("2"), request("3"));
        let holds = BTreeMap::from([(snoozed.id.clone(), held(&snoozed, Hold::Change, false)), (muted.id.clone(), held(&muted, Hold::Mute, false))]);
        let mut found = vec![event(&snoozed, Kind::AskedAgain), event(&muted, Kind::AskedAgain), event(&free, Kind::ReviewAsked)];
        quiet(&mut found, &holds);
        assert_eq!(found.iter().map(|e| (e.request.as_str(), e.done)).collect::<Vec<_>>(), [("id-1", true), ("id-3", false)]);
        let loud: Vec<Event> = found.into_iter().filter(|e| !e.done).collect();
        let banners = notices(&loud, &BTreeMap::new(), true);
        assert_eq!(banners.iter().map(|n| n.request.as_str()).collect::<Vec<_>>(), ["id-3"]);
    }

    #[test]
    fn a_change_that_ends_a_snooze_is_still_told() {
        let item = request("1");
        let mut holds = BTreeMap::from([(item.id.clone(), held(&item, Hold::Change, false))]);
        let mut again = item.clone();
        again.requested_at = Utc::now();
        assert_eq!(wake(&mut holds, |_| Some(&again), Utc::now()).len(), 1);
        let mut found = vec![event(&again, Kind::AskedAgain)];
        quiet(&mut found, &holds);
        assert!(found.len() == 1 && !found[0].done);
    }
}

mod snooze_store {
    use crate::data::forge::Forge;
    use crate::data::prefs;
    use crate::data::snooze::Hold;
    use crate::data::store::{QueueMode, Reversal, Store};

    fn store(mode: QueueMode) -> Store {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        store.forge = Forge::Gitlab;
        store.mode = mode;
        store
    }

    fn offer(store: &mut Store) -> Reversal {
        store.take_said().pop().and_then(|said| said.undo).expect("the message offers an undo")
    }

    fn ids(store: &Store) -> Vec<String> {
        store.visible_items().into_iter().map(|m| m.id).collect()
    }

    #[test]
    fn undoing_a_snooze_puts_the_row_and_the_selection_back() {
        let _serial = crate::test_support::serial();
        let mut store = store(QueueMode::ToReview);
        let list = ids(&store);
        let count = store.count(QueueMode::ToReview);
        store.select(Some(list[0].clone()));
        store.snooze(&list[0], crate::fixtures::tomorrow());
        assert_eq!(store.selected_id.as_deref(), Some(list[1].as_str()));
        let undo = offer(&mut store);
        assert!(store.undo(&undo));
        assert_eq!((ids(&store), store.count(QueueMode::ToReview)), (list.clone(), count));
        assert_eq!(store.selected_id.as_deref(), Some(list[0].as_str()), "back on the row it left");
        assert!(!store.undo(&undo), "a second press has nothing to take back");

        store.snooze(&list[0], Hold::Mute);
        let undo = offer(&mut store);
        store.select(Some(list[2].clone()));
        assert!(store.undo(&undo));
        assert_eq!(store.selected_id.as_deref(), Some(list[2].as_str()));
        assert!(store.hold_of(&list[0]).is_none());
    }

    #[test]
    fn undoing_the_snooze_of_a_request_that_has_left_keeps_the_selection_on_one_thats_there() {
        let _serial = crate::test_support::serial();
        let mut store = store(QueueMode::ToReview);
        let list = ids(&store);
        store.select(Some(list[0].clone()));
        store.snooze(&list[0], Hold::Change);
        let undo = offer(&mut store);
        assert_eq!(store.selected_id.as_deref(), Some(list[1].as_str()));
        store.accounts.values_mut().for_each(|a| a.open.retain(|m| m.id != list[0]));
        assert!(store.undo(&undo), "the hold is still taken back");
        assert!(store.hold_of(&list[0]).is_none());
        assert_eq!(store.selected_id.as_deref(), Some(list[1].as_str()), "there is no row to go back to");
        assert!(store.selected().is_some(), "and the card still has a request to show");
    }

    #[test]
    fn undoing_a_snooze_makes_its_inbox_events_news_again() {
        let _serial = crate::test_support::serial();
        let mut store = store(QueueMode::Mine);
        store.inbox = crate::fixtures::events();
        let item = store.visible_items().into_iter().find(|m| store.has_news(&m.id) && store.can_snooze(m)).expect("one of mine with news");
        store.snooze(&item.id, Hold::Change);
        assert!(!store.has_news(&item.id), "snoozing deals with them");
        let undo = offer(&mut store);
        assert!(store.undo(&undo));
        assert!(store.has_news(&item.id) && !store.is_held(&item));
    }

    #[test]
    fn an_undo_is_refused_once_the_hold_has_moved_on() {
        let _serial = crate::test_support::serial();
        let mut store = store(QueueMode::ToReview);
        let id = ids(&store)[0].clone();
        store.snooze(&id, Hold::Change);
        let snoozed = offer(&mut store);
        store.snooze(&id, Hold::Mute);
        let muted = offer(&mut store);
        assert!(!store.undo(&snoozed), "it isn't the snooze that message was about any more");
        assert_eq!(store.hold_of(&id).map(|h| h.hold), Some(Hold::Mute));
        assert!(store.undo(&muted));
        assert_eq!(store.hold_of(&id).map(|h| h.hold), Some(Hold::Change), "the mute goes back to the snooze it replaced");

        let was = store.hold_of(&id).cloned();
        store.unsnooze(&id);
        let unsnoozed = offer(&mut store);
        assert!(store.hold_of(&id).is_none());
        assert!(store.undo(&unsnoozed));
        assert_eq!(store.hold_of(&id).cloned(), was);
    }

    #[test]
    fn snoozing_takes_a_review_out_of_the_list_and_the_count() {
        let _serial = crate::test_support::serial();
        let mut store = store(QueueMode::ToReview);
        let list: Vec<String> = store.visible_items().into_iter().map(|m| m.id).collect();
        assert!(list.len() >= 2);
        let (count, waiting) = (store.count(QueueMode::ToReview), store.waiting_count(Forge::Gitlab));
        store.select(Some(list[0].clone()));
        store.snooze(&list[0], Hold::Change);
        assert_eq!(store.selected_id.as_deref(), Some(list[1].as_str()), "the selection moves to the next one");
        assert!(!store.visible_items().iter().any(|m| m.id == list[0]));
        assert_eq!((store.count(QueueMode::ToReview), store.waiting_count(Forge::Gitlab)), (count - 1, waiting - 1));
        assert_eq!(store.held_items().len(), 1, "it waits in the fold");

        let last = store.visible_items().last().unwrap().id.clone();
        let before = store.visible_items().iter().rev().nth(1).unwrap().id.clone();
        store.select(Some(last.clone()));
        store.snooze(&last, Hold::Mute);
        assert_eq!(store.selected_id.as_deref(), Some(before.as_str()));

        store.snoozed_open = true;
        assert_eq!(store.visible_items().iter().rev().take(2).count(), 2);
        assert!(store.visible_items().iter().any(|m| m.id == list[0]));

        store.unsnooze(&list[0]);
        store.unsnooze(&last);
        assert_eq!(store.count(QueueMode::ToReview), count);
        assert!(store.held_items().is_empty() && !store.snoozed_open, "the empty fold closes");
    }

    #[test]
    fn one_of_mine_snoozes_out_of_mine() {
        let _serial = crate::test_support::serial();
        let mut store = store(QueueMode::Mine);
        let first = store.visible_items()[0].clone();
        let shown = store.visible_items().len();
        store.snooze(&first.id, Hold::Change);
        assert_eq!(store.visible_items().len(), shown - 1);
        assert_eq!(store.held_items().iter().map(|(m, h)| (m.id.clone(), h.mine)).collect::<Vec<_>>(), [(first.id.clone(), true)]);
        let reviewed = store.open().iter().find(|m| !m.my_state.needs_review()).unwrap().clone();
        assert!(!store.can_snooze(&reviewed));
    }
}

mod comes_back {
    use chrono::{Duration, Utc};

    use crate::data::forge::Forge;
    use crate::data::gitlab::{ActivityNote, review_activity};
    use crate::data::models::{Date, ReviewState};
    use crate::data::prefs;
    use crate::data::store::{CAME_BACK, QueueMode, Store};
    use crate::data::turn::{MovedBack, Turn};

    fn pull(head: &str, reviewed_oid: &str, head_date: &str) -> String {
        format!(
            r#"{{"id":"PR_9","number":9,"title":"t","url":"https://github.com/acme/web/pull/9",
            "createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-09T00:00:00Z","mergedAt":null,"closedAt":null,
            "state":"OPEN","isDraft":false,"headRefName":"f","headRefOid":"{head}","baseRefName":"main",
            "additions":1,"deletions":2,"changedFiles":1,
            "repository":{{"nameWithOwner":"acme/web","name":"web"}},"author":{{"login":"ann","name":"Ann"}},
            "reviewRequests":{{"nodes":[]}},
            "latestReviews":{{"nodes":[{{"state":"CHANGES_REQUESTED","submittedAt":"2026-01-05T00:00:00Z","commit":{{"oid":"{reviewed_oid}"}},"author":{{"login":"me"}}}}]}},
            "commits":{{"nodes":[{{"commit":{{"committedDate":"{head_date}"}}}}]}},"timelineItems":{{"nodes":[]}}}}"#
        )
    }

    #[test]
    fn github_says_commits_landed_when_the_head_is_not_what_i_reviewed() {
        let build = |json: String| crate::data::github::build_from_json(&json, "me", false).unwrap();
        let pushed = build(pull("bbb", "aaa", "2026-01-07T00:00:00Z"));
        assert_eq!(pushed.my_state, ReviewState::RequestedChanges);
        assert_eq!(pushed.my_review_at.unwrap().to_rfc3339(), "2026-01-05T00:00:00+00:00");
        assert_eq!(pushed.pushed_since_review.unwrap().to_rfc3339(), "2026-01-07T00:00:00+00:00");
        let same = build(pull("aaa", "aaa", "2026-01-04T00:00:00Z"));
        assert_eq!(same.pushed_since_review, None);
        // A rebased old commit keeps its old date: the pull request's update stands for the push.
        let rebased = build(pull("bbb", "aaa", "2026-01-02T00:00:00Z"));
        assert_eq!(rebased.pushed_since_review.unwrap().to_rfc3339(), "2026-01-09T00:00:00+00:00");
    }

    #[test]
    fn gitlab_notes_give_my_last_verdict_and_the_commits_after_it() {
        let _serial = crate::test_support::serial();
        let at = |h: i64| -> Date { Utc::now() - Duration::hours(h) };
        let notes = vec![
            ActivityNote::by("requested changes", at(50), "me"),
            ActivityNote::by("added 2 commits\n\n* abc - fix", at(40), "ann"),
            ActivityNote::by("approved this merge request", at(30), "bob"),
            ActivityNote::by("added 1 commit", at(10), "ann"),
            ActivityNote::by("unapproved this merge request", at(5), "me"),
            ActivityNote::by("added 1 commit", at(20), "ann"),
        ];
        let (reviewed, pushed) = review_activity(&notes, "me");
        assert_eq!(reviewed, Some(notes[0].created_at));
        assert_eq!(pushed, Some(notes[3].created_at), "the newest push after my review");
        let (_, none) = review_activity(&notes[..1], "me");
        assert_eq!(none, None);
        assert_eq!(review_activity(&notes[1..2], "me"), (None, None), "no review of mine, no push since");
    }

    fn store() -> Store {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        store.forge = Forge::Gitlab;
        store.accounts.get_mut(&Forge::Gitlab).unwrap().open.push(crate::fixtures::pushed_review());
        store
    }

    fn iid<'a>(store: &'a Store, n: &str) -> crate::data::models::MergeRequest {
        store.open().iter().find(|m| m.iid == n).unwrap().clone()
    }

    #[test]
    fn asked_changes_lands_by_whether_anything_came_since() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let (rises, waits) = (iid(&store, "181"), iid(&store, "183"));
        assert_eq!((store.turn_of(&rises), store.turn_of(&waits)), (Turn::CameBack, Turn::Waiting));
        let ids = |mode| store.items(mode).into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert!(ids(QueueMode::ToReview).contains(&rises.id) && !ids(QueueMode::ToReview).contains(&waits.id));
        assert!(!ids(QueueMode::Reviewed).contains(&rises.id) && !ids(QueueMode::Reviewed).contains(&waits.id));
        let sections = store.sections();
        assert_eq!(sections[0].title, CAME_BACK);
        assert_eq!(sections[0].items[0].id, rises.id);
        let waiting = store.waiting_items();
        assert!(waiting.iter().any(|m| m.id == waits.id) && !waiting.iter().any(|m| m.id == rises.id));
        assert_eq!(store.count(QueueMode::ToReview), store.waiting_count(Forge::Gitlab));
        assert!(store.items(QueueMode::ToReview).len() >= 2);
        assert!(!store.visible_items().iter().any(|m| m.id == waits.id));
        store.waiting_open = true;
        assert_eq!(store.visible_items().last().map(|m| m.id.clone()), Some(waiting.last().unwrap().id.clone()));
        store.waiting_open = false;
        store.open_request(&waits.id);
        assert!(store.mode == QueueMode::ToReview && store.waiting_open);
    }

    #[test]
    fn reviewing_again_by_hand_lasts_until_i_review() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let waits = iid(&store, "183");
        let before = store.count(QueueMode::ToReview);
        store.review_again(&waits.id);
        assert_eq!(store.turn_of(&waits), Turn::CameBack);
        assert_eq!(store.count(QueueMode::ToReview), before + 1);
        assert_eq!(crate::data::mine::came_back_reason(&waits, true), "You moved this back");

        let mut again = waits.clone();
        again.my_review_at = Some(Utc::now());
        assert_eq!(Turn::of(&again, store.moved_back.get(&waits.id)), Turn::Waiting);
        let mut moved = store.moved_back.clone();
        let open = [&again];
        crate::data::turn::prune(&mut moved, &open, &[Forge::Gitlab]);
        assert!(moved.is_empty());

        let mut moved = store.moved_back.clone();
        crate::data::turn::prune(&mut moved, &[], &[Forge::Github]);
        assert_eq!(moved.len(), 1);
        crate::data::turn::prune(&mut moved, &[], &[Forge::Gitlab]);
        assert!(moved.is_empty());
        let _ = MovedBack::new(&waits, Utc::now());
    }
}

#[test]
fn prefs_round_trip_theme_ids() {
    let d = super::prefs::Prefs::default();
    assert_eq!((d.light_theme.as_str(), d.dark_theme.as_str()), ("mrow", "mrow"));
    let old: super::prefs::Prefs = serde_json::from_str("{}").unwrap();
    assert_eq!(old.dark_theme, "mrow");
    let mut p = d;
    p.light_theme = "alpine-milk".into();
    p.dark_theme = "abyssal-trench".into();
    let back: super::prefs::Prefs = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!((back.light_theme.as_str(), back.dark_theme.as_str()), ("alpine-milk", "abyssal-trench"));
}

const GITLAB_COMMITS: &str = r#"[
  {"id": "b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1", "message": "fix: flush after each batch\n\nSlow readers no longer hold the writer.\n", "author_name": "Maya Lindqvist", "authored_date": "2024-11-14T10:30:00.000+00:00"},
  {"id": "a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0", "message": "feat: batch the export", "author_name": "Maya Lindqvist", "authored_date": "2024-11-13T09:00:00.000+00:00"}
]"#;

#[test]
fn gitlab_commits_read_oldest_first_with_title_and_body() {
    let commits = super::gitlab::commit_list(GITLAB_COMMITS.as_bytes()).expect("commits decode");
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].title, "feat: batch the export");
    assert_eq!(commits[0].body, "");
    assert_eq!(commits[0].short(), "a1b2c3d");
    assert_eq!(commits[1].title, "fix: flush after each batch");
    assert_eq!(commits[1].body, "Slow readers no longer hold the writer.");
    assert_eq!(commits[1].author.name, "Maya Lindqvist");
    assert!(super::gitlab::commit_list(b"{}").is_err());
}

const GITHUB_COMMITS: &str = r#"[
  {"sha": "1111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "commit": {"message": "feat: batch the export\n\nPulls rows from the replica.", "author": {"name": "Maya Lindqvist", "date": "2024-11-13T09:00:00Z"}}, "author": {"login": "maya.lind", "avatar_url": "https://example.com/a.png"}},
  {"sha": "2222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "commit": {"message": "test: resume", "author": {"name": "Tomás Varga", "date": "2024-11-14T10:30:00Z"}}, "author": null}
]"#;

const GITHUB_COMMIT: &str = r#"{"sha": "1111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "files": [
  {"filename": "src/export/job.rs", "status": "modified", "changes": 3, "patch": "@@ -1,2 +1,3 @@\n fn a() {}\n-fn b() {}\n+fn b() { 1 }\n+fn c() {}"},
  {"filename": "Cargo.lock", "status": "modified", "changes": 900}
]}"#;

#[test]
fn github_commits_and_their_files_decode() {
    let mut commits = super::github::commit_list(GITHUB_COMMITS.as_bytes()).expect("commits decode");
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].title, "feat: batch the export");
    assert_eq!(commits[0].body, "Pulls rows from the replica.");
    assert_eq!(commits[0].author.username, "maya.lind");
    assert_eq!(commits[0].author.avatar_url.as_deref(), Some("https://example.com/a.png"));
    assert_eq!(commits[1].author.name, "Tomás Varga");
    let files = super::github::commit_files(GITHUB_COMMIT.as_bytes()).expect("files decode");
    assert_eq!(files.len(), 2);
    assert_eq!((files[0].added, files[0].removed), (2, 1));
    assert!(files[1].too_large, "a patch GitHub left out is too large to show");
    commits[0].set_files(files);
    assert_eq!((commits[0].added, commits[0].removed), (2, 1));
}

#[test]
fn a_commit_set_lays_the_files_end_to_end() {
    let file = |path: &str| {
        FileDiff {
            old_path: path.into(),
            new_path: path.into(),
            diff: "@@ -1 +1 @@\n-a\n+b\n".into(),
            new_file: false,
            renamed_file: false,
            deleted_file: false,
            too_large: false,
            missing: false,
            collapsed: false,
            generated_file: false,
            lines: vec![],
            added: 0,
            removed: 0,
            digest: 0,
        }
        .prepared()
    };
    let mut commits = super::github::commit_list(GITHUB_COMMITS.as_bytes()).unwrap();
    commits[0].set_files(vec![file("a.rs"), file("b.rs")]);
    commits[1].set_files(vec![file("a.rs")]);
    let set = CommitSet::new(commits);
    assert_eq!(set.files.len(), 3);
    assert_eq!(set.spans, vec![0..2, 2..3]);
    assert_eq!(set.owner, vec![0, 0, 1]);
    assert!(set.commits.iter().all(|c| c.files.is_empty()));
    assert_eq!((set.commits[0].added, set.commits[0].removed), (2, 2));
}

#[test]
fn commit_marks_persist_by_request_and_sha() {
    let mut p = super::prefs::Prefs::default();
    p.commits_mode = true;
    p.commit_marks.entry("gitlab:a/b!1".into()).or_default().insert("abc".into(), CommitMark::Skipped);
    let back: super::prefs::Prefs = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert!(back.commits_mode);
    assert_eq!(back.commit_marks["gitlab:a/b!1"]["abc"], CommitMark::Skipped);
    assert!(!super::prefs::Prefs::default().commits_mode);
}

#[test]
fn one_changed_word_on_each_side() {
    use super::styler::changed_ranges;
    let marks = changed_ranges("let total = price * count;", "let total = price * quantity;").unwrap();
    assert_eq!((marks.0.len(), marks.1.len()), (1, 1));
    assert_eq!(&"let total = price * count;"[marks.0[0].clone()], "count");
    assert_eq!(&"let total = price * quantity;"[marks.1[0].clone()], "quantity");
    assert!(changed_ranges("abc", "xyz completely different").is_none());
    assert!(changed_ranges("    return file.url;", "    // The export runs in the background now; poll until the file is there.").is_none());
    assert!(changed_ranges("    cursor: Option<RowId>,", "    cursor: Cursor,").is_some(), "half its words kept is still an edit");
}

#[test]
fn a_pure_insertion_has_only_added_words() {
    let b = "pub fn new(ledger: LedgerId, batch: Batch) -> Self {";
    let (old, new) = super::styler::changed_ranges("pub fn new(ledger: LedgerId) -> Self {", b).unwrap();
    assert!(old.is_empty(), "nothing was removed");
    assert_eq!(&b[new[0].clone()], ", batch: Batch");
}

/// `old` edited into `new`, each word taken out in brackets before what replaced it.
fn edited(old: &str, new: &str) -> String {
    let edit = super::styler::edit(old, new).expect("the two share enough");
    let mut out = String::new();
    let mut last = 0;
    for ((at, _), word) in edit.cuts.iter().zip(edit.struck(old)) {
        out.push_str(&format!("{}[{word}]", &new[last..*at]));
        last = *at;
    }
    out + &new[last..]
}

#[test]
fn removed_words_go_back_just_before_their_replacement() {
    assert_eq!(edited("    cursor: Option<RowId>,", "    cursor: Cursor,"), "    cursor: [Option<RowId>]Cursor,");
    assert_eq!(edited("new(a: A) -> Self {", "new(a: A, b: B) -> Self {"), "new(a: A, b: B) -> Self {");
    assert_eq!(edited("😀 é a", "😀 é b"), "😀 é [a]b");
    assert_eq!(
        edited("let count = old_total + 1;", "let count = new_total - 1;"),
        "let count = [old_total +]new_total - 1;",
        "the space between changed words goes with them"
    );
    assert_eq!(edited("a =é=", " é"), "[a] [=]é[=]");
    assert_eq!(edited(" =é", "ab é é"), "ab [=]é é");
}

#[test]
fn a_change_of_spacing_alone_has_nothing_to_mark() {
    let edit = super::styler::edit("    return x;", "  return x;").unwrap();
    assert!(edit.inserted.is_empty() && edit.cuts.is_empty());
}

fn commit_file(path: &str) -> FileDiff {
    FileDiff {
        old_path: path.into(),
        new_path: path.into(),
        diff: "@@ -1 +1 @@\n-a\n+b\n".into(),
        new_file: false,
        renamed_file: false,
        deleted_file: false,
        too_large: false,
        missing: false,
        collapsed: false,
        generated_file: false,
        lines: vec![],
        added: 0,
        removed: 0,
        digest: 0,
    }
    .prepared()
}

#[test]
fn a_commit_whose_files_fail_keeps_its_place() {
    use super::forge::{CommitCache, with_files};
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;
    let commits = super::github::commit_list(GITHUB_COMMITS.as_bytes()).unwrap();
    let cache = Mutex::new(CommitCache::default());
    let read = |sha: &str| if sha.starts_with('2') { Err("HTTP 502".to_string()) } else { Ok((vec![commit_file("a.rs")], false)) };
    let commits = with_files(commits, &cache, &AtomicBool::new(false), read);
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].files_read, FilesRead::Whole);
    assert_eq!(commits[0].files.len(), 1);
    assert_eq!(commits[1].files_read, FilesRead::Failed("HTTP 502".into()));
    assert!(commits[1].files.is_empty());
    assert!(cache.lock().unwrap().get(&commits[0].sha).is_some());
    assert!(cache.lock().unwrap().get(&commits[1].sha).is_none());
}

#[test]
fn a_push_reads_only_the_new_commits_files() {
    use super::forge::{CommitCache, with_files};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let cache = Mutex::new(CommitCache::default());
    let reads = AtomicUsize::new(0);
    let read = |sha: &str| {
        reads.fetch_add(1, Ordering::Relaxed);
        Ok((vec![commit_file(&format!("{sha}.rs"))], sha.starts_with('1')))
    };
    let first = super::github::commit_list(GITHUB_COMMITS.as_bytes()).unwrap();
    let once = with_files(first[..1].to_vec(), &cache, &AtomicBool::new(false), read);
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert_eq!(once[0].files_read, FilesRead::Capped, "a commit cut short says so");
    let again = with_files(first.clone(), &cache, &AtomicBool::new(false), read);
    assert_eq!(reads.load(Ordering::Relaxed), 2, "the first commit's files came from the cache");
    assert_eq!(again[0], once[0], "and are what was read before, cap and all");
    assert_eq!(again[1].files[0].new_path, format!("{}.rs", first[1].sha));
    let fresh = Mutex::new(CommitCache::default());
    let stopped = with_files(first, &fresh, &AtomicBool::new(true), read);
    assert_eq!(reads.load(Ordering::Relaxed), 2);
    assert!(stopped.iter().all(|c| matches!(c.files_read, FilesRead::Failed(_))));
}

#[test]
fn commits_are_told_as_a_list_first_and_files_finishing_out_of_order_are_told_in_order_once() {
    use super::forge::{CommitCache, CommitsRead, read_commits};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let commits = super::github::commit_list(GITHUB_COMMITS.as_bytes()).unwrap();
    let expected: Vec<String> = commits.iter().map(|c| c.sha.clone()).collect();
    let cache = Mutex::new(CommitCache::default());
    let told = Mutex::new(Vec::new());
    let finished = AtomicUsize::new(0);
    let read = |sha: &str| {
        assert!(matches!(told.lock().unwrap().first(), Some(CommitsRead::List(..))), "the list is told before any read");
        if sha.starts_with('1') {
            while finished.load(Ordering::Relaxed) == 0 {
                std::thread::yield_now();
            }
        } else {
            finished.fetch_add(1, Ordering::Relaxed);
        }
        Ok((vec![commit_file(&format!("{sha}.rs"))], false))
    };
    read_commits(commits, None, &cache, &AtomicBool::new(false), read, &|msg| told.lock().unwrap().push(msg));
    let told = told.into_inner().unwrap();
    assert!(matches!(told[0], CommitsRead::List(..)));
    let mut seen = Vec::new();
    for msg in told.into_iter().skip(1) {
        match msg {
            CommitsRead::Files(run) => seen.extend(run.into_iter().map(|c| c.sha)),
            CommitsRead::List(..) => panic!("the list was told twice"),
            CommitsRead::Failed(e) => panic!("a read failed: {e}"),
        }
    }
    assert_eq!(seen, expected, "files are told in commit order, each once");
}

#[test]
fn commits_in_the_middle_are_told_in_runs_several_times_what_is_shown() {
    use super::forge::{CommitCache, CommitsRead, read_commits};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    let commits: Vec<Commit> = (0..250).map(|i| Commit::new(format!("{i:040}"), "m", Person::new("a", "A"), Utc::now(), Vec::new())).collect();
    let expected: Vec<String> = commits.iter().map(|c| c.sha.clone()).collect();
    let first_sha = commits[0].sha.clone();
    let cache = Mutex::new(CommitCache::default());
    let told = Mutex::new(Vec::new());
    let first = AtomicBool::new(false);
    let read = |sha: &str| {
        if sha != first_sha {
            while !first.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
        }
        Ok((Vec::new(), false))
    };
    let tell = |msg: CommitsRead| {
        if matches!(msg, CommitsRead::Files(_)) {
            first.store(true, Ordering::SeqCst);
        }
        told.lock().unwrap().push(msg);
    };
    read_commits(commits, None, &cache, &AtomicBool::new(false), &read, &tell);
    let told = told.into_inner().unwrap();
    assert!(matches!(told[0], CommitsRead::List(..)));
    let mut runs: Vec<Vec<String>> = Vec::new();
    for msg in told.into_iter().skip(1) {
        match msg {
            CommitsRead::Files(run) => runs.push(run.into_iter().map(|c| c.sha).collect()),
            CommitsRead::List(..) => panic!("the list was told twice"),
            CommitsRead::Failed(e) => panic!("a read failed: {e}"),
        }
    }
    assert!(!runs.is_empty() && runs.iter().all(|run| !run.is_empty()));
    assert!(runs[0].len() < expected.len(), "the first run is told before all are read");
    assert_eq!(runs.iter().flatten().cloned().collect::<Vec<_>>(), expected, "the runs concatenate to every commit in order, each once");
    assert!(runs.len() <= 6, "{} runs after the list", runs.len());
}

#[test]
fn after_a_push_commits_read_before_come_with_the_list_and_only_the_new_ones_are_read() {
    use super::forge::{CommitCache, CommitsRead, read_commits};
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;
    let first = super::github::commit_list(GITHUB_COMMITS.as_bytes()).unwrap();
    let cache = Mutex::new(CommitCache::default());
    let seen = Mutex::new(Vec::new());
    let read = |sha: &str| {
        seen.lock().unwrap().push(sha.to_string());
        Ok((vec![commit_file(&format!("{sha}.rs"))], sha.starts_with('1')))
    };
    let told = Mutex::new(Vec::new());
    read_commits(first[..1].to_vec(), None, &cache, &AtomicBool::new(false), &read, &|msg| told.lock().unwrap().push(msg));
    assert_eq!(seen.lock().unwrap().as_slice(), [first[0].sha.as_str()]);
    seen.lock().unwrap().clear();
    told.lock().unwrap().clear();

    read_commits(first.clone(), None, &cache, &AtomicBool::new(false), &read, &|msg| told.lock().unwrap().push(msg));
    assert_eq!(seen.lock().unwrap().as_slice(), [first[1].sha.as_str()], "only the new commit's files were read");
    let told = told.into_inner().unwrap();
    let list = match &told[0] {
        CommitsRead::List(commits, _) => commits,
        _ => panic!("the list comes first"),
    };
    assert_eq!(list[0].files_read, FilesRead::Capped, "the first commit came with its files, cap and all");
    assert_eq!(list[0].files[0].new_path, format!("{}.rs", first[0].sha));
    assert_eq!(list[1].files_read, FilesRead::Waiting);
    assert!(list[1].files.is_empty());
    let files: Vec<Commit> = told
        .into_iter()
        .skip(1)
        .flat_map(|msg| match msg {
            CommitsRead::Files(run) => run,
            _ => panic!("only files follow the list"),
        })
        .collect();
    assert_eq!(files.iter().map(|c| c.sha.as_str()).collect::<Vec<_>>(), [first[1].sha.as_str()]);
}

#[test]
fn landing_commits_in_the_store_makes_the_same_set_and_keeps_the_crawl_until_the_last() {
    use super::forge::CommitsRead;
    use super::prefs;
    use super::store::{Loadable, Msg, Store};
    let _serial = crate::test_support::serial();
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let (accounts, ..) = crate::fixtures::load();
    let item = accounts[&Forge::Gitlab].open[0].clone();
    let other = accounts[&Forge::Gitlab].open[1].clone();
    let full = crate::fixtures::commits();
    let mut waiting = full.clone();
    for commit in &mut waiting {
        commit.set_files(Vec::new());
        commit.files_read = FilesRead::Waiting;
    }
    let cut = Some(Cut::Oldest);
    let store = |item: &MergeRequest| {
        let mut store = Store::default();
        store.offline = false;
        store.bg.inert = true;
        store.load_commits_if_needed(item, &[]);
        store
    };

    let mut s = store(&item);
    s.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::List(waiting.clone(), cut) });
    s.poll(0.0);
    s.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::Files(full[..2].to_vec()) });
    s.poll(0.0);
    s.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::Files(full[2..].to_vec()) });
    s.poll(0.0);
    let expected = CommitSet { cut, early: true, ..CommitSet::new(full.clone()) };
    assert_eq!(s.commits[&item.id].value().unwrap().as_ref(), &expected);
    let before = s.commits[&item.id].value().unwrap().clone();
    s.bg.send(Msg::Commits { id: item.id.clone(), request: 9, read: CommitsRead::Files(full[..1].to_vec()) });
    s.poll(0.0);
    assert_eq!(s.commits[&item.id].value().unwrap(), &before, "files of a stale request change nothing");

    let mut failed = store(&item);
    failed.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::Failed("HTTP 502".into()) });
    failed.poll(0.0);
    assert!(matches!(&failed.commits[&item.id], Loadable::Failed(e) if e == "HTTP 502"));

    let mut partial = store(&item);
    partial.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::List(waiting.clone(), cut) });
    partial.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::Files(full[..2].to_vec()) });
    partial.poll(0.0);
    partial.load_commits_if_needed(&other, &[]);
    assert!(!partial.commits.contains_key(&item.id), "the crawl is kept until the last commit");
    assert!(matches!(partial.commits.get(&other.id), Some(Loadable::Loading)));

    let mut done = store(&item);
    done.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::List(waiting, cut) });
    done.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::Files(full) });
    done.poll(0.0);
    done.load_commits_if_needed(&other, &[]);
    assert!(done.commits.contains_key(&item.id), "the crawl is over once every commit is read");
    assert!(matches!(done.commits.get(&other.id), Some(Loadable::Loading)));
}

#[test]
fn commits_while_loading_off_takes_one_full_list_and_shows_nothing_before() {
    use super::forge::CommitsRead;
    use super::prefs;
    use super::store::{Loadable, Msg, Store};
    let _serial = crate::test_support::serial();
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let (accounts, ..) = crate::fixtures::load();
    let item = accounts[&Forge::Gitlab].open[0].clone();
    let other = accounts[&Forge::Gitlab].open[1].clone();
    let full = crate::fixtures::commits();
    let cut = Some(Cut::Oldest);
    let store = |item: &MergeRequest| {
        let mut store = Store::default();
        store.offline = false;
        store.bg.inert = true;
        store.load_commits_if_needed(item, &[]);
        store
    };
    let mut s = store(&item);
    assert!(matches!(s.commits[&item.id], Loadable::Loading), "nothing is loaded before the list");
    s.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::List(full.clone(), cut) });
    s.poll(0.0);
    let expected = CommitSet { cut, ..CommitSet::new(full.clone()) };
    assert_eq!(s.commits[&item.id].value().unwrap().as_ref(), &expected, "the one full list is the whole set");

    let mut failed = store(&item);
    failed.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::Failed("HTTP 502".into()) });
    failed.poll(0.0);
    assert!(matches!(&failed.commits[&item.id], Loadable::Failed(e) if e == "HTTP 502"));

    let mut stopped = store(&item);
    assert!(matches!(stopped.commits[&item.id], Loadable::Loading));
    stopped.stop_loading_commits(&item.id);
    assert!(!stopped.commits.contains_key(&item.id), "stopping before the list drops the loading request");
    stopped.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::List(full.clone(), cut) });
    stopped.poll(0.0);
    assert!(!stopped.commits.contains_key(&item.id), "a late full list from a stopped load is ignored");

    let mut two = store(&item);
    two.load_commits_if_needed(&other, &[item.id.clone()]);
    let other_req = two.commits_request(&other.id).expect("the other request");
    assert!(matches!(two.commits[&item.id], Loadable::Loading) && matches!(two.commits[&other.id], Loadable::Loading));
    two.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::List(full.clone(), cut) });
    two.poll(0.0);
    assert!(two.commits[&item.id].value().is_some(), "one request finishes on its own");
    assert!(matches!(two.commits[&other.id], Loadable::Loading), "the other still waits for its list");
    two.bg.send(Msg::Commits { id: other.id.clone(), request: other_req, read: CommitsRead::List(full.clone(), cut) });
    two.poll(0.0);
    assert_eq!(two.commits[&other.id].value().unwrap().as_ref(), &expected);
}

#[test]
fn commits_while_loading_guard_refuses_every_commit_until_the_last_landing_and_reads_the_set() {
    use super::forge::CommitsRead;
    use super::prefs;
    use super::store::{Msg, Store};
    let _serial = crate::test_support::serial();
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let (accounts, ..) = crate::fixtures::load();
    let item = accounts[&Forge::Gitlab].open[0].clone();
    let other = accounts[&Forge::Gitlab].open[1].clone();
    let full = crate::fixtures::commits();
    let mut waiting = full.clone();
    for commit in &mut waiting {
        commit.set_files(Vec::new());
        commit.files_read = FilesRead::Waiting;
    }
    let cut = Some(Cut::Oldest);
    let store = |item: &MergeRequest| {
        let mut store = Store::default();
        store.offline = false;
        store.bg.inert = true;
        store.load_commits_if_needed(item, &[]);
        store
    };
    let mut s = store(&item);
    s.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::List(waiting.clone(), cut) });
    s.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::Files(full[..2].to_vec()) });
    s.poll(0.0);
    assert_eq!(s.commits[&item.id].value().map(|set| (set.read(), set.commits.len())), Some((2, full.len())));
    for c in [0usize, 1, 2] {
        let sha = full[c].sha.clone();
        assert!(!s.set_commit_mark(&item, &sha, Some(CommitMark::Viewed)), "commit {c} is refused while the request is partial");
        assert_eq!(s.commit_mark(&item, &sha), None);
    }
    prefs::update(|p| p.experimental_commits_while_loading = true);
    assert!(!s.set_commit_mark(&item, &full[0].sha, Some(CommitMark::Viewed)), "the guard reads the partial set, not the switch");
    prefs::update(|p| p.experimental_commits_while_loading = false);
    assert!(!s.set_commit_mark(&item, &full[0].sha, Some(CommitMark::Viewed)), "nor when the switch is off again");
    s.bg.send(Msg::Commits { id: item.id.clone(), request: 1, read: CommitsRead::Files(full[2..].to_vec()) });
    s.poll(0.0);
    assert!(s.set_commit_mark(&item, &full[0].sha, Some(CommitMark::Viewed)));
    assert_eq!(s.commit_mark(&item, &full[0].sha), Some(CommitMark::Viewed));

    let mut off = store(&other);
    off.bg.send(Msg::Commits { id: other.id.clone(), request: 1, read: CommitsRead::List(full.clone(), cut) });
    off.poll(0.0);
    assert!(off.set_commit_mark(&other, &full[0].sha, Some(CommitMark::Viewed)), "a full list opens the guard at once");
}

#[test]
fn commits_while_loading_chooses_early_from_the_switch_at_load_start() {
    use super::prefs;
    use super::store::{Loadable, Store};
    use std::io::Write;
    use std::process::Command;
    let _serial = crate::test_support::serial();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            prefs::set_ephemeral(Some(prefs::Prefs::default()));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let folder = std::env::temp_dir().join(format!("mrow-commits-early-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let _cleanup = Cleanup(folder.clone());
    let started = folder.join("started");
    let release = folder.join("release");
    let script = folder.join("glab");
    let sha = "a1f3c09a1f3c09a1f3c09a1f3c09a1f3c09a1f3c09";
    let body = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *\"/repository/commits/\"*\"/diff\"*) touch '{started}'; i=0; while [ ! -f '{release}' ] && [ -e '{started}' ] && [ \"$i\" -lt 3000 ]; do sleep 0.01; i=$((i+1)); done; printf '[]' ;;\n  *\"/commits?\"*) printf '[{{\"id\":\"{sha}\",\"message\":\"m\",\"author_name\":\"A\",\"authored_date\":\"2024-01-01T00:00:00Z\"}}]' ;;\n  *) printf '[]' ;;\nesac\n",
        started = started.display(),
        release = release.display(),
        sha = sha
    );
    let mut child = Command::new("sh").args(["-c", r#"cat > "$1" && chmod +x "$1""#, "sh"]).arg(&script).stdin(std::process::Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    let (accounts, ..) = crate::fixtures::load();
    let item = accounts[&Forge::Gitlab].open[0].clone();
    let start = |pref: bool| {
        prefs::set_ephemeral(Some(prefs::Prefs {
            glab_path: script.to_string_lossy().into_owned(),
            experimental_commits_while_loading: pref,
            ..prefs::Prefs::default()
        }));
        let _ = std::fs::remove_file(&started);
        let _ = std::fs::remove_file(&release);
        let mut store = Store::default();
        store.offline = false;
        store.load_commits_if_needed(&item, &[]);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !started.exists() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(started.exists(), "the file read started");
        store
    };
    let wait_full = |store: &mut Store| {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            store.poll(0.0);
            if store.commits.get(&item.id).and_then(Loadable::value).is_some_and(|set| !set.loading()) {
                break;
            }
            assert!(std::time::Instant::now() < until, "the load finished");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };

    let mut off = start(false);
    off.poll(0.0);
    assert!(matches!(off.commits[&item.id], Loadable::Loading), "off waits for with_files to finish before telling anything");
    std::fs::write(&release, b"").unwrap();
    wait_full(&mut off);
    let off_set = off.commits[&item.id].value().unwrap();
    assert_eq!(off_set.commits.len(), 1);
    assert_eq!(off_set.commits[0].files_read, FilesRead::Whole);

    let mut on = start(true);
    on.poll(0.0);
    let partial = on.commits[&item.id].value().expect("on tells the list before the files are read");
    assert_eq!((partial.commits.len(), partial.read()), (1, 0), "the list lands first");
    assert!(matches!(partial.commits[0].files_read, FilesRead::Waiting));
    std::fs::write(&release, b"").unwrap();
    wait_full(&mut on);
    let on_set = on.commits[&item.id].value().unwrap();
    assert_eq!(on_set.commits.len(), 1);
    assert_eq!(on_set.commits[0].files_read, FilesRead::Whole);
}

#[test]
fn realistic_forge_answers_parse_through_the_real_pages_and_parsers() {
    use super::cli::{REPLIES, TAPE};
    use super::forge::{CommitsRead, Forge};
    use crate::test_support::commits as real;
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            *TAPE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            REPLIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }
    let _serial = crate::test_support::serial();
    let _cleanup = Cleanup;
    for r in real::all() {
        let empty_files = if r.item.kind() == Forge::Gitlab { "[]" } else { "{}" };
        let list_replies = |pages: &[Vec<u8>]| {
            let mut out = Vec::new();
            for i in 0..3 {
                let raw = pages.get(i).map(|p| String::from_utf8(p.clone()).unwrap()).unwrap_or_else(|| "[]".to_string());
                let marker: &'static str = match i {
                    0 => "commits?per_page=100&page=1",
                    1 => "commits?per_page=100&page=2",
                    _ => "commits?per_page=100&page=3",
                };
                out.push((marker, Ok(raw)));
            }
            out
        };
        {
            *TAPE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
            let mut replies = REPLIES.lock().unwrap_or_else(|e| e.into_inner());
            replies.clear();
            replies.extend(list_replies(&r.commit_pages));
            drop(replies);
            let listed = match r.item.kind() {
                Forge::Gitlab => super::gitlab::list_commits(&r.item),
                Forge::Github => super::github::list_commits(&r.item),
            }
            .unwrap();
            assert_eq!(listed.0, r.commits, "{}: list_commits matches commit_list page by page", r.label);
            assert_eq!(listed.1, r.cut, "{}: cut", r.label);
        }
        {
            *TAPE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
            let mut replies = REPLIES.lock().unwrap_or_else(|e| e.into_inner());
            replies.clear();
            for i in 0..3 {
                let raw = r.fail_file_pages.get(i).map(|p| String::from_utf8(p.clone()).unwrap()).unwrap_or_else(|| empty_files.to_string());
                let marker: &'static str = match i {
                    0 => "per_page=100&page=1",
                    1 => "per_page=100&page=2",
                    _ => "per_page=100&page=3",
                };
                replies.push((marker, Ok(raw)));
            }
            drop(replies);
            let read = match r.item.kind() {
                Forge::Gitlab => super::gitlab::files_of_commit(&r.item, &r.fail_sha),
                Forge::Github => super::github::files_of_commit(&r.item, &r.fail_sha),
            }
            .unwrap();
            let parsed = match r.item.kind() {
                Forge::Gitlab => real::parse_gitlab_files(&r.fail_file_pages),
                Forge::Github => real::parse_github_files(&r.fail_file_pages),
            }
            .unwrap();
            assert_eq!(read, parsed, "{}: files_of_commit matches the same parser pages", r.label);
            assert_eq!(read.0.len(), 200, "{}: several pages of files, the last full", r.label);
        }
        assert_eq!(r.commits.len(), 200, "{}: several pages of commits", r.label);
        assert_eq!(r.fail_file_count, 200, "{}: the failing commit's two full file pages were parsed", r.label);
        let off = r.with_files_set();
        let on = r.read_commits_set();
        assert_eq!(off, on, "{}: with_files and read_commits end in the same set", r.label);
        assert_eq!(off, r.full_files_set(), "{}: no waiting commit left", r.label);
        let dup = real::sha(9999);
        assert_eq!(off.commits.iter().filter(|c| c.sha == dup).count(), 2, "{}: the same commit twice across a page boundary", r.label);
        let fail = off.commits.iter().find(|c| c.sha == r.fail_sha).expect("the failing commit");
        assert!(matches!(&fail.files_read, FilesRead::Failed(e) if e == "HTTP 502"));
        let last = &off.commits[199];
        assert_eq!(last.files_read, FilesRead::Whole);
        assert!(last.files.is_empty(), "{}: the last commit is the merge/empty one with no files", r.label);
        assert!(off.spans[199].is_empty());
        let first_span = &off.spans[0];
        assert_eq!(first_span.len(), 2, "{}: same file name twice in one commit", r.label);
        assert_eq!(off.files[first_span.start].id(), off.files[first_span.start + 1].id());
        assert!(off.files.iter().any(|f| f.old_path == "src/old_name.rs" && f.new_path == "src/new_name.rs" && f.renamed_file));
        assert!(off.files.iter().any(|f| f.new_path == "src/export/table.rs" && f.new_file));
        assert!(off.files.iter().any(|f| f.new_path == "src/legacy.rs" && f.deleted_file));
        assert!(off.files.iter().any(|f| f.new_path == "assets/logo.png" && f.diff.is_empty() && !f.too_large));
        assert!(off.files.iter().any(|f| f.new_path == "src/a|b→c=d.rs"), "{}: | → = in a path", r.label);
        assert!(off.files.iter().any(|f| f.too_large || f.collapsed), "{}: a truncated or missing diff", r.label);
        let shared: Vec<usize> = (0..off.files.len()).filter(|&f| off.files[f].new_path == "src/export/job.rs").map(|f| off.owner[f]).collect();
        assert!(shared.contains(&1) && shared.contains(&2), "{}: one file touched by several commits: {shared:?}", r.label);
        let mut seen = std::collections::HashSet::new();
        for msg in r.messages() {
            let kind = match &msg {
                CommitsRead::List(commits, _) => {
                    assert!(commits.iter().all(|c| matches!(c.files_read, FilesRead::Waiting)));
                    "list"
                }
                CommitsRead::Files(run) => {
                    assert!(!run.is_empty());
                    "files"
                }
                CommitsRead::Failed(e) => panic!("unexpected failure: {e}"),
            };
            seen.insert(kind);
        }
        assert!(seen.contains("list") && seen.contains("files"));
    }
}

#[test]
fn realistic_commits_land_the_same_off_on_held_marks_and_empty_last_landing() {
    use super::forge::CommitsRead;
    use super::prefs;
    use super::store::{Loadable, Msg, Store};
    use crate::test_support::commits as real;
    let _serial = crate::test_support::serial();
    prefs::set_ephemeral(Some(prefs::Prefs::default()));
    let all = real::all();
    for r in &all {
        let off_set = r.with_files_set();
        let on_set = r.read_commits_set();
        assert_eq!(off_set, on_set, "{}: on and off end in the same set", r.label);
        let full = r.full_commits();
        let waiting = {
            let mut waiting = r.commits.clone();
            for c in &mut waiting {
                c.set_files(Vec::new());
                c.files_read = FilesRead::Waiting;
            }
            waiting
        };
        let store_with = |item: &MergeRequest| {
            let mut s = Store::default();
            s.offline = false;
            s.bg.inert = true;
            s.accounts.entry(item.forge).or_default().open.push(item.clone());
            s.selected_id = Some(item.id.clone());
            s.load_commits_if_needed(item, &[]);
            s
        };
        let mut off = store_with(&r.item);
        off.bg.send(Msg::Commits { id: r.item.id.clone(), request: 1, read: CommitsRead::List(full.clone(), r.cut) });
        off.poll(0.0);
        assert_eq!(off.commits[&r.item.id].value().unwrap().as_ref(), &off_set, "{}: off store set", r.label);

        let on_expected = CommitSet { early: true, ..off_set.clone() };
        let mut on = store_with(&r.item);
        for msg in r.messages() {
            on.bg.send(Msg::Commits { id: r.item.id.clone(), request: 1, read: msg });
        }
        on.poll(0.0);
        assert_eq!(on.commits[&r.item.id].value().unwrap().as_ref(), &on_expected, "{}: on store set", r.label);

        let mut held = store_with(&r.item);
        held.bg.send(Msg::Commits { id: r.item.id.clone(), request: 1, read: CommitsRead::List(waiting, r.cut) });
        held.bg.send(Msg::Commits { id: r.item.id.clone(), request: 1, read: CommitsRead::Files(full[..199].to_vec()) });
        held.poll(0.0);
        let partial = held.commits[&r.item.id].value().unwrap();
        assert_eq!((partial.read(), partial.commits.len()), (199, 200), "{}: all but the empty last commit", r.label);
        assert!(partial.loading());
        for sha in [&full[0].sha, &full[199].sha] {
            assert!(!held.set_commit_mark(&r.item, sha, Some(CommitMark::Viewed)), "{}: marks wait", r.label);
            assert_eq!(held.commit_mark(&r.item, sha), None);
        }
        assert!(full[199].files.is_empty(), "{}: the last landing brings no files", r.label);
        held.bg.send(Msg::Commits { id: r.item.id.clone(), request: 1, read: CommitsRead::Files(vec![full[199].clone()]) });
        held.poll(0.0);
        let landed = held.commits[&r.item.id].value().unwrap();
        assert!(!landed.loading(), "{}: an empty last landing still finishes the load", r.label);
        assert_eq!(landed.as_ref(), &on_expected, "{}: the empty last landing ends in the same set", r.label);
        assert!(held.set_commit_mark(&r.item, &full[199].sha, Some(CommitMark::Viewed)), "{}: the guard opens after an empty last landing", r.label);
        assert_eq!(held.commit_mark(&r.item, &full[199].sha), Some(CommitMark::Viewed));
    }

    // Two requests in turns, with the real ids.
    let mut two = Store::default();
    two.offline = false;
    two.bg.inert = true;
    let a = &all[0];
    let b = &all[1];
    for r in [a, b] {
        two.accounts.entry(r.item.forge).or_default().open.push(r.item.clone());
    }
    two.selected_id = Some(a.item.id.clone());
    two.load_commits_if_needed(&a.item, &[]);
    let b_req = {
        two.load_commits_if_needed(&b.item, &[a.item.id.clone()]);
        two.commits_request(&b.item.id).expect("the other request")
    };
    two.bg.send(Msg::Commits { id: a.item.id.clone(), request: 1, read: CommitsRead::List(a.full_commits(), a.cut) });
    two.poll(0.0);
    assert_eq!(two.commits[&a.item.id].value().unwrap().as_ref(), &a.with_files_set());
    assert!(matches!(two.commits.get(&b.item.id), Some(Loadable::Loading)));
    two.bg.send(Msg::Commits { id: b.item.id.clone(), request: b_req, read: CommitsRead::List(b.full_commits(), b.cut) });
    two.poll(0.0);
    assert_eq!(two.commits[&b.item.id].value().unwrap().as_ref(), &b.with_files_set());
}

#[test]
fn saved_marks_survive_every_realistic_load_and_only_unlisted_marks_drop_like_main() {
    use super::forge::CommitsRead;
    use super::prefs;
    use super::store::{Loadable, Msg, Store};
    use crate::test_support::commits as real;
    use std::collections::BTreeMap;
    let _serial = crate::test_support::serial();
    let gl = real::gitlab();
    let gh = real::github_new();
    let old = real::github_old();
    let unopened = crate::fixtures::request_id(Forge::Gitlab, "fieldnotes/ledger", "999");
    let gl_last = gl.commits[199].sha.clone();
    let gh_last = gh.commits[199].sha.clone();
    let old_last = old.commits[199].sha.clone();
    let mut marks: BTreeMap<String, BTreeMap<String, CommitMark>> = BTreeMap::new();
    marks.insert(
        gl.item.id.clone(),
        BTreeMap::from([(real::sha(1), CommitMark::Viewed), (gl_last.clone(), CommitMark::Skipped), (gl.fail_sha.clone(), CommitMark::Viewed)]),
    );
    marks.insert(gh.item.id.clone(), BTreeMap::from([(real::sha(2), CommitMark::Viewed), (gh_last.clone(), CommitMark::Skipped)]));
    marks.insert(old.item.id.clone(), BTreeMap::from([(real::sha(3), CommitMark::Skipped), (old_last.clone(), CommitMark::Viewed)]));
    marks.insert(unopened.clone(), BTreeMap::from([(real::sha(1), CommitMark::Viewed)]));
    let prefs_json = serde_json::to_string(&prefs::Prefs { commit_marks: marks.clone(), ..prefs::Prefs::default() }).unwrap();
    let loaded: prefs::Prefs = serde_json::from_str(&prefs_json).unwrap();
    assert_eq!(loaded.commit_marks, marks);
    let expected_bytes = serde_json::to_vec(&marks).unwrap();
    let make_store = || {
        let mut s = Store::default();
        s.offline = false;
        s.bg.inert = true;
        let gitlab = s.accounts.entry(Forge::Gitlab).or_default();
        gitlab.open.push(gl.item.clone());
        gitlab.last_refreshed = Some(Utc::now());
        let github = s.accounts.entry(Forge::Github).or_default();
        github.open.push(gh.item.clone());
        github.mine.push(old.item.clone());
        github.last_refreshed = Some(Utc::now());
        s
    };
    let saved = || {
        let json = prefs::read(|p| serde_json::to_vec(&p).unwrap());
        let parsed: prefs::Prefs = serde_json::from_slice(&json).unwrap();
        serde_json::to_vec(&parsed.commit_marks).unwrap()
    };
    let check = |what: &str| assert_eq!(saved(), expected_bytes, "{what}: every mark stays, byte for byte");
    let gl_full = gl.full_commits();
    let gl_waiting = {
        let mut c = gl.commits.clone();
        for x in &mut c {
            x.set_files(Vec::new());
            x.files_read = FilesRead::Waiting;
        }
        c
    };

    for scenario in ["on", "off", "switched-on", "switched-off", "stopped", "failed"] {
        prefs::set_ephemeral(Some(loaded.clone()));
        let mut s = make_store();
        s.load_commits_if_needed(&gl.item, &[]);
        match scenario {
            "on" => {
                prefs::update(|p| p.experimental_commits_while_loading = true);
                for msg in gl.messages() {
                    s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: msg });
                }
                s.poll(0.0);
                assert!(s.commits[&gl.item.id].value().is_some());
            }
            "off" => {
                prefs::update(|p| p.experimental_commits_while_loading = false);
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::List(gl_full.clone(), gl.cut) });
                s.poll(0.0);
                assert!(s.commits[&gl.item.id].value().is_some());
            }
            "switched-on" => {
                prefs::update(|p| p.experimental_commits_while_loading = false);
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::List(gl_waiting.clone(), gl.cut) });
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::Files(gl_full[..100].to_vec()) });
                s.poll(0.0);
                prefs::update(|p| p.experimental_commits_while_loading = true);
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::Files(gl_full[100..].to_vec()) });
                s.poll(0.0);
                assert!(s.commits[&gl.item.id].value().is_some());
            }
            "switched-off" => {
                prefs::update(|p| p.experimental_commits_while_loading = true);
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::List(gl_waiting.clone(), gl.cut) });
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::Files(gl_full[..100].to_vec()) });
                s.poll(0.0);
                prefs::update(|p| p.experimental_commits_while_loading = false);
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::Files(gl_full[100..].to_vec()) });
                s.poll(0.0);
                assert!(s.commits[&gl.item.id].value().is_some());
            }
            "stopped" => {
                prefs::update(|p| p.experimental_commits_while_loading = true);
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::List(gl_waiting.clone(), gl.cut) });
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::Files(gl_full[..100].to_vec()) });
                s.poll(0.0);
                s.stop_loading_commits(&gl.item.id);
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::Files(gl_full[100..].to_vec()) });
                s.poll(0.0);
                assert!(!s.commits.contains_key(&gl.item.id));
            }
            "failed" => {
                s.bg.send(Msg::Commits { id: gl.item.id.clone(), request: 1, read: CommitsRead::Failed("HTTP 502".into()) });
                s.poll(0.0);
                assert!(matches!(s.commits.get(&gl.item.id), Some(Loadable::Failed(_))));
            }
            _ => unreachable!(),
        }
        check(scenario);
        if scenario == "off" {
            let new_sha = real::sha(77);
            assert!(s.set_commit_mark(&gl.item, &new_sha, Some(CommitMark::Viewed)));
            let mut expected = marks.clone();
            expected.remove(&unopened);
            expected.get_mut(&gl.item.id).unwrap().insert(new_sha, CommitMark::Viewed);
            assert_eq!(
                serde_json::to_vec(&prefs::read(|p| p.commit_marks.clone())).unwrap(),
                serde_json::to_vec(&expected).unwrap(),
                "adding one mark keeps the others and drops only the unlisted request's marks, as main does"
            );
        }
    }
}

#[test]
fn the_cache_lets_the_oldest_commits_go() {
    use super::forge::CommitCache;
    let mut cache = CommitCache::default();
    let files: Vec<FileDiff> = (0..3000).map(|i| commit_file(&format!("f{i}.rs"))).collect();
    cache.put("aaa", &files, false);
    cache.put("bbb", &files, false);
    assert!(cache.get("aaa").is_none(), "6000 files is past what's kept");
    assert_eq!(cache.get("bbb").map(|(f, _)| f.len()), Some(3000));
}

#[test]
fn a_list_read_to_its_last_page_says_whether_it_goes_on() {
    use super::cli::pages;
    let list = |total: usize| move |per: usize, page: usize| -> Result<Vec<usize>, String> { Ok(((page - 1) * per..(page * per).min(total)).collect()) };
    let (short, more) = pages(5, list(250)).unwrap();
    assert_eq!((short.len(), more), (250, false));
    let (exact, more) = pages(5, list(500)).unwrap();
    assert_eq!((exact.len(), more), (500, false), "exactly five full pages isn't cut");
    let (cut, more) = pages(5, list(501)).unwrap();
    assert_eq!((cut.len(), more), (500, true));
    assert_eq!(cut.last(), Some(&499));
    assert!(pages(5, |_, _| -> Result<Vec<usize>, String> { Err("offline".into()) }).is_err());
}

#[test]
fn parallel_map_keeps_order_and_its_bound() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (running, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let items: Vec<usize> = (0..40).collect();
    let out = super::cli::parallel_map(&items, 6, |&i| {
        let now = running.fetch_add(1, Ordering::SeqCst) + 1;
        most.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(2));
        running.fetch_sub(1, Ordering::SeqCst);
        i * 2
    });
    assert_eq!(out, items.iter().map(|i| i * 2).collect::<Vec<_>>());
    assert!(most.load(Ordering::SeqCst) <= 6);
    assert!(super::cli::parallel_map(&[] as &[usize], 6, |&i| i).is_empty());
}

mod favourite_reviewers {
    use super::PULL;
    use crate::data::forge::Forge;
    use crate::data::models::{Person, ReviewState, Reviewer, ReviewerKind};
    use crate::data::prefs::Prefs;
    use crate::data::reviewers::{Favourites, scope, toggle};
    use crate::data::store::{Msg, PEOPLE_PAGE, Store};

    fn person(username: &str, name: &str) -> Person {
        Person::new(username, name)
    }

    fn team() -> Vec<Person> {
        vec![person("amari", "Amari Mensah"), person("maya", "Maya Lindqvist"), person("sam", "Samuel Achterberg"), person("marta", "Marta Nowak")]
    }

    fn starred(names: &[&str]) -> Favourites {
        let mut favourites = Favourites::default();
        for name in names {
            favourites.toggle(&team().into_iter().find(|p| p.username == *name).unwrap_or_else(|| person(name, name)));
        }
        favourites
    }

    fn usernames(list: &[Person]) -> Vec<&str> {
        list.iter().map(|p| p.username.as_str()).collect()
    }

    #[test]
    fn favourites_come_first_in_the_order_they_were_starred() {
        let found = starred(&["marta", "maya"]).offer(&team(), true, "", |_| false);
        assert_eq!(usernames(&found), ["marta", "maya", "amari", "sam"]);
    }

    #[test]
    fn a_search_and_those_already_asked_apply_to_favourites_too() {
        let favourites = starred(&["sam", "maya"]);
        assert_eq!(usernames(&favourites.offer(&team(), true, "MA", |_| false)), ["maya", "amari", "marta"]);
        assert_eq!(usernames(&favourites.offer(&team(), true, "ma lind", |_| false)), ["maya"]);
        assert_eq!(usernames(&favourites.offer(&team(), true, "", |p| p.username == "sam")), ["maya", "amari", "marta"]);
    }

    #[test]
    fn a_favourite_outside_the_project_shows_only_when_the_list_is_cut_short() {
        let favourites = starred(&["elsewhere"]);
        assert!(!usernames(&favourites.offer(&team(), true, "", |_| false)).contains(&"elsewhere"));
        assert_eq!(favourites.offer(&team(), false, "", |_| false)[0].username, "elsewhere");
    }

    #[test]
    fn unstarring_the_default_leaves_no_default() {
        let mut favourites = starred(&["maya", "sam"]);
        favourites.set_default(Some("amari"));
        assert_eq!(favourites.default_person(), None, "only a favourite can be the default");
        favourites.set_default(Some("MAYA"));
        assert_eq!(favourites.default_person().map(|p| p.username.as_str()), Some("maya"));
        favourites.toggle(&person("Maya", "Maya Lindqvist"));
        assert_eq!(favourites.default_person(), None);
        assert_eq!(usernames(&favourites.people), ["sam"]);
    }

    #[test]
    fn the_default_is_offered_only_while_nobody_is_asked() {
        let mut favourites = starred(&["maya"]);
        favourites.set_default(Some("maya"));
        let mut item = crate::fixtures::load().0[&Forge::Gitlab].mine[0].clone();
        item.state = "opened".into();
        item.reviewers.clear();
        let team = team();
        assert!(favourites.default_for(&item, Some(&team), None).is_some());

        let mut asked = item.clone();
        asked.reviewers.push(Reviewer { person: person("sam", "Sam"), state: ReviewState::Unreviewed, approved: false, kind: ReviewerKind::Person });
        assert!(favourites.default_for(&asked, Some(&team), None).is_none());
        let mut own = item.clone();
        own.author = person("maya", "Maya Lindqvist");
        assert!(favourites.default_for(&own, Some(&team), None).is_none(), "nobody reviews their own");
        item.state = "closed".into();
        assert!(favourites.default_for(&item, Some(&team), None).is_none());
    }

    #[test]
    fn the_default_is_offered_only_where_they_can_review() {
        let mut favourites = starred(&["maya"]);
        favourites.set_default(Some("maya"));
        let mut item = crate::fixtures::load().0[&Forge::Gitlab].mine[0].clone();
        item.state = "opened".into();
        item.reviewers.clear();
        let offered = |listed: Option<&[Person]>, searched: Option<&[Person]>| favourites.default_for(&item, listed, searched).map(|p| p.username);
        assert_eq!(offered(None, None), None, "not before the project's people are known");
        assert_eq!(offered(Some(&team()), None), Some("maya".into()));
        let cut: Vec<Person> = (0..PEOPLE_PAGE).map(|i| person(&format!("u{i}"), "Someone")).collect();
        assert_eq!(offered(Some(&cut), None), None, "a list cut short doesn't vouch for them");
        assert_eq!(offered(Some(&cut), Some(&[person("maya.l", "Maya L")])), None, "nor does a near match");
        assert_eq!(offered(Some(&cut), Some(&[person("Maya", "Maya Lindqvist")])), Some("Maya".into()));
    }

    #[test]
    fn a_default_missing_from_the_first_page_is_searched_for() {
        let _serial = crate::test_support::serial();
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut item = accounts[&Forge::Gitlab].mine[0].clone();
        item.state = "opened".into();
        item.reviewers.clear();
        let mut favourites = starred(&["maya"]);
        favourites.set_default(Some("maya"));
        let mut prefs = Prefs::default();
        prefs.favourite_reviewers.insert(scope(&item), favourites);
        crate::data::prefs::set_ephemeral(Some(prefs));
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        store.offline = false;
        store.bg.inert = true;
        store.accounts.get_mut(&Forge::Gitlab).unwrap().mine[0] = item.clone();
        store.selected_id = Some(item.id.clone());

        assert!(store.find_default_reviewer(), "the project's people first");
        assert!(!store.find_default_reviewer(), "once");
        let cut: Vec<Person> = (0..PEOPLE_PAGE).map(|i| person(&format!("u{i}"), "Someone")).collect();
        store.bg.send(Msg::People { key: Store::people_key(&item, ""), result: Ok(cut) });
        store.poll(0.0);
        assert_eq!(store.default_reviewer(&item), None);
        assert!(store.find_default_reviewer(), "then a search for them");
        assert!(!store.find_default_reviewer());
        store.bg.send(Msg::People { key: Store::people_key(&item, "maya"), result: Ok(vec![person("maya", "Maya Lindqvist")]) });
        store.poll(0.0);
        assert_eq!(store.default_reviewer(&item).map(|p| p.username), Some("maya".into()));
        crate::data::prefs::set_ephemeral(Some(Prefs::default()));
    }

    #[test]
    fn a_host_is_passed_to_the_cli_only_when_settings_named_one() {
        let _serial = crate::test_support::serial();
        let echo = || Prefs { glab_path: "/bin/echo".into(), gh_path: "/bin/echo".into(), ..Prefs::default() };
        let asked = |cli: crate::data::cli::Cli| String::from_utf8(cli.api(&["user".into()], None).unwrap()).unwrap();
        for forge in [Forge::Gitlab, Forge::Github] {
            crate::data::prefs::set_ephemeral(Some(echo()));
            let mut item = crate::fixtures::load().0[&Forge::Gitlab].mine[0].clone();
            item.forge = forge;
            item.host = Some(String::new());
            assert_eq!(asked(forge.cli()), "api user\n", "a blank setting leaves the CLI to choose");

            crate::data::prefs::update(|p| {
                p.hostname = " git.example.com:8443 ".into();
                p.github_host = " git.example.com:8443 ".into();
            });
            assert_eq!(asked(forge.cli()), "api --hostname git.example.com:8443 user\n");
            assert_eq!(asked(item.cli()), "api user\n", "blank stays blank");
            item.host = Some("a.example.com".into());
            assert_eq!(asked(item.cli()), "api --hostname a.example.com user\n");
        }
        crate::data::prefs::set_ephemeral(Some(Prefs::default()));
    }

    #[test]
    fn a_host_with_no_favourites_left_is_dropped() {
        let _serial = crate::test_support::serial();
        crate::data::prefs::set_ephemeral(Some(Prefs::default()));
        let mut item = crate::fixtures::load().0[&Forge::Gitlab].mine[0].clone();
        item.host = Some(String::new());
        toggle(&item, &person("maya", "Maya Lindqvist"));
        let starred = crate::data::prefs::read(|p| p.favourite_reviewers.keys().cloned().collect::<Vec<_>>());
        toggle(&item, &person("maya", "Maya Lindqvist"));
        let unstarred = crate::data::prefs::read(|p| p.favourite_reviewers.len());
        assert_eq!((starred, unstarred), (vec!["gitlab:".to_string()], 0));
    }

    #[test]
    fn a_hosts_word_on_who_is_asked_decodes() {
        let gitlab = |json: &str| crate::data::gitlab::review_requests_from_json(json.as_bytes()).map(|r| (r.open, r.people));
        assert_eq!(gitlab(r#"{"state":"opened","reviewers":[]}"#), Ok((true, vec![])));
        assert_eq!(gitlab(r#"{"state":"merged","reviewers":[{"username":"sam"}]}"#), Ok((false, vec!["sam".to_string()])));
        let github = |json: &str| crate::data::github::review_requests_from_json(json.as_bytes()).map(|r| (r.open, r.people));
        assert_eq!(github(r#"{"state":"open","requested_reviewers":[],"requested_teams":[]}"#), Ok((true, vec![])));
        assert_eq!(github(r#"{"state":"open","requested_reviewers":[],"requested_teams":[{"slug":"core"}]}"#), Ok((true, vec![])));
        assert_eq!(github(r#"{"state":"closed","requested_reviewers":[{"login":"sam"}],"requested_teams":[]}"#), Ok((false, vec!["sam".to_string()])));
        assert!(github("{}").is_err());
    }

    #[test]
    fn a_team_never_gets_a_star_even_with_a_favourites_username() {
        let pull = PULL.replace(r#"{"slug":"core","name":"Core"}}]"#, r#"{"slug":"maya","name":"Maya's team"}},{"requestedReviewer":{"login":"maya"}}]"#);
        let item = crate::data::github::build_from_json(&pull, "me", false).unwrap();
        let favourites = starred(&["maya"]);
        let stars: Vec<(ReviewerKind, Option<bool>)> =
            item.reviewers.iter().filter(|r| r.person.username == "maya").map(|r| (r.kind, favourites.star(r))).collect();
        assert_eq!(stars, [(ReviewerKind::Team, None), (ReviewerKind::Person, Some(true))]);
    }

    #[test]
    fn a_team_is_asked_and_withdrawn_as_a_team() {
        use crate::data::github::reviewer_request;
        assert_eq!(reviewer_request("core", true), serde_json::json!({ "reviewers": [], "team_reviewers": ["core"] }));
        assert_eq!(reviewer_request("maya", false), serde_json::json!({ "reviewers": ["maya"] }));
    }

    #[test]
    fn people_are_cached_per_host() {
        let mut item = crate::fixtures::load().0[&Forge::Gitlab].mine[0].clone();
        let here = Store::people_key(&item, "");
        item.web_url = item.web_url.replace("gitlab.example.com", "web.gitlab.example.com:8443");
        assert_eq!(Store::people_key(&item, ""), here, "the page's address doesn't say where to ask");
        item.host = Some("gitlab.other.example".into());
        assert_ne!(Store::people_key(&item, ""), here);
    }

    #[test]
    fn calls_go_to_the_host_a_request_was_fetched_from() {
        let _serial = crate::test_support::serial();
        crate::data::prefs::set_ephemeral(Some(Prefs::default()));
        for forge in [Forge::Gitlab, Forge::Github] {
            let accounts = crate::fixtures::load().0;
            let mut item = accounts[&forge].open.iter().chain(&accounts[&forge].mine).next().expect("a request on each forge").clone();
            item.host = Some("a.example.com".into());
            let mut unset = item.clone();
            unset.host = Some(String::new());
            let mut old = item.clone();
            old.host = None;

            crate::data::prefs::update(|p| {
                p.hostname = "b.example.com".into();
                p.github_host = "b.example.com".into();
            });
            let (fetched, blank, saved_before) = (item.cli().host(), unset.cli().host(), old.cli().host());
            let scopes = (scope(&item), scope(&unset));
            crate::data::prefs::set_ephemeral(Some(Prefs::default()));

            assert_eq!(fetched, "a.example.com");
            assert_eq!(blank, "", "the CLI's default stays the CLI's default");
            assert_eq!(saved_before, "b.example.com", "nothing recorded, so Settings'");
            assert_eq!(scopes, (format!("{}:a.example.com", forge.raw()), format!("{}:", forge.raw())));
        }
    }

    #[test]
    fn favourites_are_kept_per_forge_and_host_and_survive_a_reload() {
        let mut item = crate::fixtures::load().0[&Forge::Gitlab].mine[0].clone();
        item.host = Some("gitlab.example.com".into());
        assert_eq!(scope(&item), "gitlab:gitlab.example.com");
        let mut other = item.clone();
        other.forge = Forge::Github;
        other.host = Some("github.com".into());
        assert_eq!(scope(&other), "github:", "the CLI's own default host is the blank scope");

        let mut favourites = starred(&["maya"]);
        favourites.set_default(Some("maya"));
        let mut prefs = Prefs::default();
        prefs.favourite_reviewers.insert(scope(&item), favourites.clone());
        let saved = serde_json::to_vec(&prefs).unwrap();
        let read: Prefs = serde_json::from_slice(&saved).unwrap();
        assert_eq!(read.favourite_reviewers.get(&scope(&item)), Some(&favourites));
        assert_eq!(read.favourite_reviewers.get(&scope(&other)), None);
        assert!(serde_json::from_str::<Prefs>("{}").unwrap().favourite_reviewers.is_empty());
    }
}

mod line_ranges {
    use serde_json::json;

    use crate::data::cache::Disk;
    use crate::data::diff::{DiffLine, LineKind};
    use crate::data::models::*;
    use crate::data::{github, gitlab};

    const PATH_SHA: &str = "c46b6f3386ba91fc8fcb5f960fd24012ff3c1460";

    fn file(diff: &str) -> FileDiff {
        let mut file = crate::fixtures::big_diff(1, 8).remove(0);
        file.old_path = "src/a.rs".into();
        file.new_path = "src/a.rs".into();
        file.diff = diff.into();
        file.lines = DiffLine::parse(diff);
        file
    }

    const HUNK: &str = "@@ -10,3 +10,4 @@ fn a() {\n ten\n-eleven\n+ELEVEN\n+eleven and a half\n twelve\n";

    fn refs() -> DiffRefs {
        DiffRefs { base_sha: "base".into(), start_sha: "start".into(), head_sha: "head".into() }
    }

    fn line<'a>(file: &'a FileDiff, text: &str) -> &'a DiffLine {
        file.lines.iter().find(|l| l.text == text).unwrap_or_else(|| panic!("no line {text:?}"))
    }

    #[test]
    fn gitlab_takes_the_lines_as_a_line_range_beside_the_last_lines_place() {
        let file = file(HUNK);
        let one = gitlab::line_position(&file, line(&file, "twelve"), None, &refs());
        let place = json!({
            "position_type": "text", "base_sha": "base", "start_sha": "start", "head_sha": "head",
            "old_path": "src/a.rs", "new_path": "src/a.rs", "new_line": 13, "old_line": 12,
        });
        assert_eq!(one, place);

        // From an added line to an unchanged one, on the new side. `position[line_range][start]`
        // and `[end]` each take `line_code`, `type` ("new" for an added line, "old" for a removed
        // one, left out for an unchanged one), `old_line` and `new_line`.
        let from = CommentRange { first: line(&file, "ELEVEN").clone(), old_side: false };
        let several = gitlab::line_position(&file, line(&file, "twelve"), Some(&from), &refs());
        let mut want = place.clone();
        want["line_range"] = json!({
            "start": { "line_code": format!("{PATH_SHA}_12_11"), "type": "new", "new_line": 11 },
            "end": { "line_code": format!("{PATH_SHA}_12_13"), "new_line": 13, "old_line": 12 },
        });
        assert_eq!(several, want);

        let from = CommentRange { first: line(&file, "eleven").clone(), old_side: true };
        let several = gitlab::line_position(&file, line(&file, "twelve"), Some(&from), &refs());
        assert_eq!(several["line_range"]["start"], json!({ "line_code": format!("{PATH_SHA}_11_11"), "type": "old", "old_line": 11 }));
        assert_eq!(several["line_range"]["end"], want["line_range"]["end"]);
    }

    #[test]
    fn gitlab_line_codes_count_on_from_the_hunks_header_as_gitlab_does() {
        // A line code is `<SHA-1 of the path>_<old>_<new>`. An added line has no old number of
        // its own: GitLab says where the old side had got to, counting from the hunk's header.
        let code = |file: &FileDiff, text: &str, from: &str| {
            let range = CommentRange { first: line(file, from).clone(), old_side: false };
            let position = gitlab::line_position(file, line(file, text), Some(&range), &refs());
            position["line_range"]["end"]["line_code"].as_str().map(str::to_string)
        };
        let first = file(HUNK);
        assert_eq!(code(&first, "ten", "ten").as_deref(), Some(format!("{PATH_SHA}_10_10").as_str()));
        assert_eq!(code(&first, "eleven and a half", "ELEVEN").as_deref(), Some(format!("{PATH_SHA}_12_12").as_str()));
        // A hunk that only adds starts its old side on the line before it ("-10,0"), and a second
        // hunk starts over from its own header.
        let two = file("@@ -10,0 +11,2 @@\n+a\n+b\n@@ -40,2 +42,2 @@\n forty\n-forty-one\n+FORTY-ONE\n");
        assert_eq!(code(&two, "b", "a").as_deref(), Some(format!("{PATH_SHA}_10_12").as_str()));
        assert_eq!(code(&two, "FORTY-ONE", "forty").as_deref(), Some(format!("{PATH_SHA}_42_43").as_str()));
        let shown = DiffLine { kind: LineKind::Context, text: "elsewhere".into(), old_number: Some(70), new_number: Some(72) };
        let range = CommentRange { first: shown.clone(), old_side: false };
        let position = gitlab::line_position(&two, &shown, Some(&range), &refs());
        assert_eq!(position["line_range"]["start"]["line_code"], json!(format!("{PATH_SHA}_70_72")));
        // A new file is named by its new path.
        let mut added = file("@@ -0,0 +1,2 @@\n+one\n+two\n");
        added.old_path = "/dev/null".into();
        assert_eq!(code(&added, "two", "one").as_deref(), Some(format!("{PATH_SHA}_0_2").as_str()));
    }

    #[test]
    fn github_takes_the_first_line_and_its_side_beside_the_last() {
        let file = file(HUNK);
        let one = github::review_comment(&file, line(&file, "twelve"), None, &refs(), "Why?").unwrap();
        let place = json!({ "body": "Why?", "commit_id": "head", "path": "src/a.rs", "line": 13, "side": "RIGHT" });
        assert_eq!(one, place);

        // `start_line` and `start_side` are the first line, `line` and `side` the last.
        let from = CommentRange { first: line(&file, "ELEVEN").clone(), old_side: false };
        let several = github::review_comment(&file, line(&file, "twelve"), Some(&from), &refs(), "Why?").unwrap();
        let mut want = place.clone();
        want["start_line"] = json!(11);
        want["start_side"] = json!("RIGHT");
        assert_eq!(several, want);

        // Lines picked on the old side are all on the left, the unchanged ones by their old numbers.
        let from = CommentRange { first: line(&file, "ten").clone(), old_side: true };
        let several = github::review_comment(&file, line(&file, "eleven"), Some(&from), &refs(), "Why?").unwrap();
        assert_eq!(
            several,
            json!({ "body": "Why?", "commit_id": "head", "path": "src/a.rs", "line": 11, "side": "LEFT", "start_line": 10, "start_side": "LEFT" })
        );
        let several = github::review_comment(&file, line(&file, "twelve"), Some(&from), &refs(), "Why?").unwrap();
        assert_eq!((several["line"].clone(), several["side"].clone()), (json!(12), json!("LEFT")));
    }

    #[test]
    fn a_comment_held_in_a_github_review_says_its_first_line_too() {
        let squeeze = |query: String| query.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(
            squeeze(github::draft_thread(true, false)),
            "mutation($review: ID!, $path: String!, $line: Int!, $side: DiffSide!, $body: String!) { addPullRequestReviewThread(input: { pullRequestReviewId: $review, path: $path, line: $line, side: $side, body: $body }) { clientMutationId } }"
        );
        assert_eq!(
            squeeze(github::draft_thread(false, false)),
            "mutation($pull: ID!, $commit: GitObjectID!, $path: String!, $line: Int!, $side: DiffSide!, $body: String!) { addPullRequestReview(input: { pullRequestId: $pull, commitOID: $commit, threads: [{ path: $path, line: $line, side: $side, body: $body }] }) { clientMutationId } }"
        );
        // `AddPullRequestReviewThreadInput` and `DraftPullRequestReviewThread` both take
        // `startLine: Int` and `startSide: DiffSide`.
        assert_eq!(
            squeeze(github::draft_thread(true, true)),
            "mutation($review: ID!, $path: String!, $line: Int!, $side: DiffSide!, $body: String!, $startLine: Int!, $startSide: DiffSide!) { addPullRequestReviewThread(input: { pullRequestReviewId: $review, path: $path, line: $line, side: $side, body: $body, startLine: $startLine, startSide: $startSide }) { clientMutationId } }"
        );
        assert_eq!(
            squeeze(github::draft_thread(false, true)),
            "mutation($pull: ID!, $commit: GitObjectID!, $path: String!, $line: Int!, $side: DiffSide!, $body: String!, $startLine: Int!, $startSide: DiffSide!) { addPullRequestReview(input: { pullRequestId: $pull, commitOID: $commit, threads: [{ path: $path, line: $line, side: $side, body: $body, startLine: $startLine, startSide: $startSide }] }) { clientMutationId } }"
        );
    }

    /// A thread as GitLab's discussions API shows one on several lines (its example's position),
    /// one on a single line, which GitLab writes as a range of that line, and one whose range
    /// isn't in a shape Mrow knows.
    const GITLAB: &str = r#"[
      {"id":"d1","individual_note":false,"notes":[
        {"id":1,"body":"These three?","author":{"username":"ann","name":"Ann"},"created_at":"2026-01-01T00:00:00Z","system":false,
         "resolvable":true,"resolved":false,"position":{"base_sha":"b","start_sha":"s","head_sha":"h","old_path":"package.json","new_path":"package.json",
           "position_type":"text","old_line":null,"new_line":12,"line_range":{
             "start":{"line_code":"588440f66559714280628a4f9799f0c4eb880a4a_10_10","type":"new","old_line":null,"new_line":10},
             "end":{"line_code":"588440f66559714280628a4f9799f0c4eb880a4a_10_12","type":"new","old_line":null,"new_line":12}}}}]},
      {"id":"d2","individual_note":false,"notes":[
        {"id":2,"body":"This one.","author":{"username":"ann","name":"Ann"},"created_at":"2026-01-01T00:00:00Z","system":false,
         "resolvable":true,"resolved":false,"position":{"old_path":"package.json","new_path":"package.json","old_line":27,"new_line":27,"head_sha":"h","line_range":{
             "start":{"line_code":"588440f66559714280628a4f9799f0c4eb880a4a_27_27","type":null,"old_line":27,"new_line":27},
             "end":{"line_code":"588440f66559714280628a4f9799f0c4eb880a4a_27_27","type":null,"old_line":27,"new_line":27}}}}]},
      {"id":"d3","individual_note":false,"notes":[
        {"id":3,"body":"Odd.","author":{"username":"ann","name":"Ann"},"created_at":"2026-01-01T00:00:00Z","system":false,
         "resolvable":true,"resolved":false,"position":{"old_path":"a.rs","new_path":"a.rs","old_line":3,"new_line":null,"head_sha":"h","line_range":{"start":null,"end":7}}}]},
      {"id":"d4","individual_note":false,"notes":[
        {"id":4,"body":"Both gone.","author":{"username":"ann","name":"Ann"},"created_at":"2026-01-01T00:00:00Z","system":false,
         "resolvable":true,"resolved":false,"position":{"old_path":"a.rs","new_path":"a.rs","old_line":9,"new_line":null,"head_sha":"h","line_range":{
             "start":{"line_code":"x_7_7","type":"old","old_line":7,"new_line":null},"end":{"line_code":"x_9_7","type":"old","old_line":9,"new_line":null}}}}]}]"#;

    #[test]
    fn a_gitlab_thread_on_several_lines_reads_its_range() {
        let threads = gitlab::discussions_from_json(GITLAB.as_bytes()).expect("threads decode");
        let lines: Vec<_> = threads.iter().map(|t| t.position().and_then(Position::lines)).collect();
        assert_eq!(lines, [Some((false, 10, 12)), None, None, Some((true, 7, 9))], "new lines 10–12; one line; a shape not known; old lines 7–9");
        assert_eq!(threads[0].position().and_then(|p| p.new_line), Some(12), "the thread sits on its last line");
        assert!(threads[1].position().is_some_and(|p| p.line_range.is_some()), "a range of one line is still read");
        assert_eq!(threads[2].position().map(|p| (p.old_line, p.line_range.clone())), Some((Some(3), None)), "the thread still shows on its line");
    }

    #[test]
    fn a_github_thread_on_several_lines_reads_its_range() {
        // A review comment's `start_line`, `start_side`, `line` and `side`, and for one whose
        // lines have since changed (`line` null) the `original_` ones.
        let lines = r#"[
          {"id":10,"body":"These?","user":{"login":"ann"},"created_at":"2026-01-01T00:00:00Z","path":"a.rs","start_line":3,"start_side":"RIGHT","line":5,"side":"RIGHT","node_id":"PRRC_10"},
          {"id":11,"body":"And these.","user":{"login":"ann"},"created_at":"2026-01-01T01:00:00Z","path":"a.rs","start_line":7,"start_side":"LEFT","line":8,"side":"LEFT","node_id":"PRRC_11"},
          {"id":12,"body":"Just this.","user":{"login":"ann"},"created_at":"2026-01-01T02:00:00Z","path":"a.rs","start_line":null,"start_side":null,"line":9,"side":"RIGHT","node_id":"PRRC_12"},
          {"id":13,"body":"Long gone.","user":{"login":"ann"},"created_at":"2026-01-01T03:00:00Z","path":"a.rs","start_line":null,"original_start_line":20,"start_side":"RIGHT",
           "line":null,"original_line":22,"side":"RIGHT","original_commit_id":"old","node_id":"PRRC_13"}]"#;
        let threads = github::discussions_from_json("[]", lines, "[]", Default::default(), None).expect("comments decode");
        let read: Vec<_> = threads.iter().map(|t| t.position().and_then(Position::lines)).collect();
        assert_eq!(read, [Some((false, 3, 5)), Some((true, 7, 8)), None, Some((false, 20, 22))]);
        assert_eq!(threads[1].position().map(|p| (p.old_line, p.new_line)), Some((Some(8), None)), "it sits on its last line, on the left");
        assert_eq!(threads[3].position().and_then(|p| p.head_sha.clone()).as_deref(), Some("old"), "outdated, as before");
    }

    #[test]
    fn a_range_is_kept_on_disk_and_what_was_kept_before_ranges_still_loads() {
        let threads = gitlab::discussions_from_json(GITLAB.as_bytes()).expect("threads decode");
        let turn = crate::test_support::serial();
        let dir = std::env::temp_dir().join(format!("mrow-saved-{}-line-ranges", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let disk = Disk::at(&dir);
        let at = chrono::Utc::now();
        disk.write_detail("gitlab:a!1", at, &[], None, &threads);
        let mut read = None;
        for _ in 0..200 {
            read = disk.read_detail("gitlab:a!1", at);
            if read.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let read = read.expect("the details were kept");
        assert_eq!(read.threads, threads, "ranges and all");
        assert_eq!(read.threads[0].position().and_then(Position::lines), Some((false, 10, 12)));

        let file = std::fs::read_dir(dir.join("details")).unwrap().flatten().next().unwrap().path();
        let mut saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        for thread in saved["threads"].as_array_mut().unwrap() {
            for note in thread["notes"].as_array_mut().unwrap() {
                assert!(note["position"].as_object_mut().unwrap().remove("line_range").is_some());
            }
        }
        std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
        let old = disk.read_detail("gitlab:a!1", at).expect("the older shape still loads");
        assert_eq!(old.threads.len(), threads.len());
        assert!(old.threads.iter().all(|t| t.position().is_some_and(|p| p.line_range.is_none())));
        assert_eq!(old.threads[0].position().and_then(|p| p.new_line), Some(12));
        let _ = std::fs::remove_dir_all(&dir);
        drop(turn);
    }
}

mod approving_what_was_read {
    use crate::data::forge::Forge;
    use crate::data::models::{DiffRefs, MergeRequest, ReviewState, Verdict};
    use crate::data::store::{AUTO_MERGE_MOVED, HEAD_MOVED, Loadable, MERGE_MOVED, NO_HEAD, Store};
    use crate::data::{github, gitlab, prefs};

    fn store() -> (Store, MergeRequest) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        let item = store.visible_items()[0].clone();
        store.diff_refs.insert(item.id.clone(), DiffRefs { base_sha: "0".into(), start_sha: "0".into(), head_sha: "a".repeat(40) });
        (store, item)
    }

    fn settle(store: &mut Store) {
        for _ in 0..400 {
            store.poll(0.0);
            if store.busy.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the action never landed");
    }

    #[test]
    fn gitlab_names_the_commit_it_approves() {
        assert_eq!(gitlab::approval("abc"), serde_json::json!({ "sha": "abc" }));
        assert!(gitlab::head_moved("glab: SHA does not match HEAD of source branch (HTTP 409)"));
        assert!(gitlab::head_moved("409 Conflict"));
        assert!(!gitlab::head_moved("glab: 401 Unauthorized (HTTP 401)"));
    }

    #[test]
    fn github_names_the_commit_of_an_approval_and_of_nothing_else() {
        assert_eq!(github::review_of(Verdict::Approve, "", Some("abc")), serde_json::json!({ "event": "APPROVE", "commit_id": "abc" }));
        assert_eq!(github::review_of(Verdict::Approve, "Nice", Some("abc")), serde_json::json!({ "event": "APPROVE", "body": "Nice", "commit_id": "abc" }));
        assert_eq!(github::review_of(Verdict::Comment, "Hm", Some("abc")), serde_json::json!({ "event": "COMMENT", "body": "Hm" }));
        assert!(github::head_moved("Unprocessable Entity: commit_id is not part of the pull request (HTTP 422)"));
        assert!(!github::head_moved("Bad credentials (HTTP 401)"));
        assert!(Forge::Gitlab.head_moved("HTTP 409") && !Forge::Github.head_moved("HTTP 409"));
    }

    #[test]
    fn the_notice_is_for_changes_that_trail_the_head() {
        let (mut store, item) = store();
        assert!(!store.changes_moved(&item), "the head isn't known");
        store.set_head(&item.id, "a".repeat(40));
        assert!(!store.changes_moved(&item), "the same head");
        store.set_head(&item.id, "b".repeat(40));
        assert!(store.changes_moved(&item));
        store.diff_refs.remove(&item.id);
        assert!(!store.changes_moved(&item), "nothing is loaded to trail it");
    }

    #[test]
    fn an_approval_over_a_newer_head_isnt_sent() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        store.set_head(&item.id, "b".repeat(40));
        store.answer = Some(Ok(()));
        store.approve(&item);
        assert!(store.busy.is_none(), "nothing was sent");
        assert_eq!(store.toast.as_deref(), Some(HEAD_MOVED));
        assert_eq!(store.item(&item.id).unwrap().my_state, item.my_state);
        let ticket = store.submit_review(&item, Verdict::Approve, String::new());
        assert!(store.busy.is_none());
        assert_eq!(store.finished.get(&ticket), Some(&false));
        store.answer = Some(Ok(()));
        store.submit_review(&item, Verdict::Comment, "A thought".into());
        assert!(store.busy.is_some());
    }

    fn ready() -> (Store, MergeRequest) {
        let (mut store, _) = store();
        let item = store.mine().iter().find(|m| m.iid == "240").unwrap().clone();
        store.diff_refs.insert(item.id.clone(), DiffRefs { base_sha: "0".into(), start_sha: "0".into(), head_sha: "a".repeat(40) });
        (store, item)
    }

    #[test]
    fn a_merge_over_commits_i_havent_seen_isnt_sent() {
        let _serial = crate::test_support::serial();
        for (act, said) in [
            ((|s: &mut Store, m: &MergeRequest| s.merge(m)) as fn(&mut Store, &MergeRequest), MERGE_MOVED),
            (|s, m| s.merge_stack(m), MERGE_MOVED),
            (|s, m| s.set_auto_merge(m, true), AUTO_MERGE_MOVED),
        ] {
            let (mut store, item) = ready();
            store.set_head(&item.id, "b".repeat(40));
            store.answer = Some(Ok(()));
            act(&mut store, &item);
            assert!(store.busy.is_none() && !store.walking(), "nothing was sent");
            assert_eq!(store.toast.as_deref(), Some(said));
            store.set_head(&item.id, "a".repeat(40));
            act(&mut store, &item);
            assert!(store.busy.is_some());
        }
    }

    #[test]
    fn a_merge_that_can_name_no_commit_isnt_sent() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = ready();
        store.diff_refs.clear();
        store.diffs.clear();
        store.answer = Some(Ok(()));
        store.merge(&item);
        assert!(store.busy.is_none());
        assert_eq!(store.toast.as_deref(), Some(NO_HEAD));
    }

    #[test]
    fn a_merge_over_files_whose_commit_isnt_known_isnt_sent() {
        let _serial = crate::test_support::serial();
        for (act, said) in [
            ((|s: &mut Store, m: &MergeRequest| s.merge(m)) as fn(&mut Store, &MergeRequest), MERGE_MOVED),
            (|s, m| s.merge_stack(m), MERGE_MOVED),
            (|s, m| s.set_auto_merge(m, true), AUTO_MERGE_MOVED),
        ] {
            let (mut store, item) = ready();
            store.diffs.insert(item.id.clone(), Loadable::Loaded(Default::default()));
            store.diff_refs.remove(&item.id);
            store.set_head(&item.id, "b".repeat(40));
            store.answer = Some(Ok(()));
            act(&mut store, &item);
            assert!(store.busy.is_none() && !store.walking(), "nothing was sent");
            assert_eq!(store.toast.as_deref(), Some(said));
            store.diffs.remove(&item.id);
            act(&mut store, &item);
            assert!(store.busy.is_some());
        }
    }

    #[test]
    fn a_forge_refusing_a_merge_over_a_newer_head_says_so() {
        assert!(Forge::Github.head_moved("gh: Head branch was modified. Review and try the merge again. (HTTP 409)"));
        assert!(Forge::Gitlab.head_moved("glab: SHA does not match HEAD of source branch (HTTP 409)"));
        assert!(!Forge::Github.head_moved("gh: Pull Request is not mergeable (HTTP 405)"));
    }

    #[test]
    fn a_stack_stops_at_a_part_pushed_to_since_i_agreed() {
        let _serial = crate::test_support::serial();
        let (mut store, bottom) = ready();
        let part = |store: &Store, iid: &str| store.mine().iter().find(|m| m.iid == iid).cloned();
        store.set_head(&bottom.id, "a".repeat(40));
        let second = part(&store, "241").unwrap();
        store.set_head(&second.id, "c".repeat(40));
        store.merge_stack(&bottom);
        assert!(store.walking());
        let mine = &mut store.accounts.get_mut(&Forge::Gitlab).unwrap().mine;
        mine.retain(|m| m.iid != "240");
        mine.iter_mut().find(|m| m.iid == "241").unwrap().target_branch = "main".into();
        store.set_head(&second.id, "d".repeat(40));
        store.answer = Some(Ok(()));
        store.advance_walks();
        assert!(!store.walking() && store.busy.is_none(), "nothing was sent");
        assert_eq!(store.toast.as_deref(), Some(format!("Stopped merging the stack at !241: {MERGE_MOVED}").as_str()));
    }

    #[test]
    fn a_stack_stops_at_a_part_whose_commit_wasnt_known_when_i_agreed() {
        let _serial = crate::test_support::serial();
        let (mut store, bottom) = ready();
        store.set_head(&bottom.id, "a".repeat(40));
        let second = store.mine().iter().find(|m| m.iid == "241").cloned().unwrap();
        assert!(second.head_sha.is_none());
        store.merge_stack(&bottom);
        let mine = &mut store.accounts.get_mut(&Forge::Gitlab).unwrap().mine;
        mine.retain(|m| m.iid != "240");
        mine.iter_mut().find(|m| m.iid == "241").unwrap().target_branch = "main".into();
        store.set_head(&second.id, "d".repeat(40));
        store.answer = Some(Ok(()));
        store.advance_walks();
        assert!(!store.walking() && store.busy.is_none(), "nothing was sent");
        assert_eq!(store.toast.as_deref(), Some(format!("Stopped merging the stack at !241: {NO_HEAD}").as_str()));
    }

    #[test]
    fn a_part_i_didnt_agree_to_keeps_its_target_branch() {
        let _serial = crate::test_support::serial();
        for (known, why) in [(None, NO_HEAD), (Some("c".repeat(40)), MERGE_MOVED)] {
            let (mut store, bottom) = ready();
            store.set_head(&bottom.id, "a".repeat(40));
            let second = store.mine().iter().find(|m| m.iid == "241").cloned().unwrap();
            if let Some(sha) = known {
                store.set_head(&second.id, sha);
            }
            store.merge_stack(&bottom);
            store.busy = None;
            store.accounts.get_mut(&Forge::Gitlab).unwrap().mine.retain(|m| m.iid != "240");
            store.set_head(&second.id, "d".repeat(40));
            store.toast = None;
            store.answer = Some(Ok(()));
            store.advance_walks();
            assert!(!store.walking() && store.busy.is_none(), "it wasn't moved");
            assert_eq!(store.toast.as_deref(), Some(format!("Stopped merging the stack at !241: {why}").as_str()));
        }
    }

    #[test]
    fn a_forge_refusing_the_head_reads_as_new_changes() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        store.answer = Some(Err(HEAD_MOVED.into()));
        store.approve(&item);
        settle(&mut store);
        assert_eq!(store.toast.as_deref(), Some(HEAD_MOVED));
        assert_ne!(store.item(&item.id).unwrap().my_state, ReviewState::Approved);
    }
}

mod all_accounts {
    use crate::data::cli::TAPE;
    use crate::data::forge::Forge;
    use crate::data::mine::Standing;
    use crate::data::models::{MergeRequest, Person, Verdict};
    use crate::data::prefs;
    use crate::data::store::{Loadable, MineLine, QueueMode, Store};

    fn store() -> Store {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (mut accounts, diffs, threads) = crate::fixtures::load();
        crate::fixtures::github_extras(&mut accounts);
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        store.forge = Forge::Gitlab;
        store.set_all_accounts(true);
        store
    }

    fn ids(items: &[MergeRequest]) -> Vec<String> {
        items.iter().map(|m| m.id.clone()).collect()
    }

    fn only(store: &mut Store, forge: Forge) {
        store.set_all_accounts(false);
        store.forge = forge;
    }

    #[test]
    fn the_choice_is_kept_beside_the_old_key_and_old_files_still_read() {
        let _serial = crate::test_support::serial();
        let old: prefs::Prefs = serde_json::from_str(r#"{"activeForge":"github"}"#).unwrap();
        assert_eq!(old.active_forge, Forge::Github);
        assert!(!old.all_accounts, "a settings file from before it has only the old key");
        let mut store = store();
        store.offline = false;
        store.bg.inert = true;
        store.set_all_accounts(false);
        store.set_all_accounts(true);
        assert!(prefs::read(|p| p.all_accounts));
        store.switch_forge(Forge::Github);
        assert!(!store.combined(), "choosing one account leaves it");
        assert!(prefs::read(|p| !p.all_accounts && p.active_forge == Forge::Github));
    }

    #[test]
    fn it_is_offered_only_with_two_accounts() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        prefs::update(|p| p.github_enabled = false);
        assert!(!store.combined(), "one account has nothing to combine");
        store.set_all_accounts(false);
        store.set_all_accounts(true);
        assert!(!store.all_accounts, "and can't be chosen");
    }

    #[test]
    fn every_list_is_both_accounts_sorted_as_one_and_the_counts_are_sums() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        for mode in QueueMode::ALL {
            let both = store.items(mode);
            let (mut gitlab, mut github) = (vec![], vec![]);
            let count = store.count(mode);
            only(&mut store, Forge::Gitlab);
            gitlab.extend(store.items(mode));
            let gitlab_count = store.count(mode);
            only(&mut store, Forge::Github);
            github.extend(store.items(mode));
            let github_count = store.count(mode);
            store.set_all_accounts(true);

            let mut union = ids(&gitlab);
            union.extend(ids(&github));
            union.sort();
            let mut found = ids(&both);
            found.sort();
            assert_eq!(found, union, "{mode:?} is each account's list, together");
            assert!(!gitlab.is_empty() && !github.is_empty() || mode == QueueMode::Reviewed, "{mode:?} has both to mix");
            assert_eq!(count, gitlab_count + github_count, "{mode:?}'s count is the sum");
            let key = |m: &MergeRequest| if mode == QueueMode::Done { m.finished_at() } else { m.requested_at };
            if mode != QueueMode::ToReview && mode != QueueMode::Mine {
                assert!(both.windows(2).all(|w| key(&w[0]) >= key(&w[1])), "{mode:?} runs newest to oldest");
            }
        }
        let forges: std::collections::HashSet<Forge> = store.items(QueueMode::ToReview).iter().map(|m| m.kind()).collect();
        assert_eq!(forges.len(), 2, "To review mixes the two");
    }

    #[test]
    fn to_review_groups_by_time_across_accounts() {
        let _serial = crate::test_support::serial();
        let store = store();
        let sections = store.sections();
        let titles: Vec<&str> = sections.iter().map(|s| s.title).collect();
        let mut once = titles.clone();
        once.dedup();
        assert_eq!(titles, once, "one bucket per span of time, however many accounts are in it");
        assert!(
            sections.iter().any(|s| s.items.iter().any(|m| m.kind() == Forge::Gitlab) && s.items.iter().any(|m| m.kind() == Forge::Github)),
            "a bucket holds both"
        );
        assert_eq!(sections.iter().map(|s| s.items.len()).sum::<usize>(), store.items(QueueMode::ToReview).len());
        let oldest_first = |store: &mut Store| {
            prefs::update(|p| p.oldest_first = true);
            let first = store.items(QueueMode::ToReview);
            prefs::update(|p| p.oldest_first = false);
            first
        };
        let mut store = store;
        let forward = ids(&oldest_first(&mut store));
        let mut back = ids(&store.items(QueueMode::ToReview));
        back.reverse();
        assert_eq!(forward.len(), back.len());
    }

    #[test]
    fn a_stack_never_spans_the_accounts() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let gitlab_bottom = store.item_by_iid(Forge::Gitlab, "240").expect("GitLab's stack");
        let github = store.accounts.get_mut(&Forge::Github).unwrap();
        let part = github.mine.iter_mut().find(|m| m.iid == "45").unwrap();
        part.target_branch = gitlab_bottom.source_branch.clone();
        part.project_path = gitlab_bottom.project_path.clone();
        let part = part.clone();
        assert!(store.stack_of(&part).is_none(), "on another forge there's nothing for it to sit on");
        for item in store.items(QueueMode::Mine) {
            let Some((_, parts)) = store.stack_of(&item) else { continue };
            assert!(parts.iter().all(|p| p.kind() == item.kind()), "{}'s stack stays on its forge", item.reference());
        }
        let lines = store.mine_lines();
        assert!(lines.iter().any(|l| matches!(l, MineLine::StackHead { count: 4, .. })), "GitLab's of four is whole");
        assert!(lines.iter().any(|l| matches!(l, MineLine::Item { item, .. } if item.id == part.id)));
        assert!(store.mine_count(Standing::Ready) > 0);
    }

    #[test]
    fn a_selection_from_either_account_leaves_the_list_and_its_filters_alone() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        store.author_filter = Some("jo-w".into());
        let github = store.item_by_iid(Forge::Github, "42").unwrap();
        store.select(Some(github.id.clone()));
        assert_eq!(store.forge, Forge::Gitlab, "the account on show didn't move");
        assert_eq!(store.author_filter.as_deref(), Some("jo-w"), "nor did the filter");
        assert!(store.visible_items().iter().all(|m| m.author.username == "jo-w"));
        assert!(store.visible_items().iter().any(|m| m.id == github.id));
        store.author_filter = None;
        store.filter = "retry".into();
        let kinds: Vec<Forge> = store.visible_items().iter().map(|m| m.kind()).collect();
        assert!(kinds.contains(&Forge::Gitlab) && kinds.contains(&Forge::Github), "a word finds requests of both: {kinds:?}");
        store.filter.clear();
        let people = store.authors();
        let jo = people.iter().find(|(p, _)| p.username == "jo-w").map(|(_, n)| *n);
        assert!(jo.is_some_and(|n| n >= 2), "{people:?}");
    }

    #[test]
    fn an_account_that_cannot_be_reached_keeps_its_rows_and_is_named() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let before = ids(&store.items(QueueMode::ToReview));
        store.accounts.get_mut(&Forge::Github).unwrap().error = Some("gh couldn't reach github.com".into());
        assert_eq!(ids(&store.items(QueueMode::ToReview)), before, "its rows are from the last good fetch");
        assert_eq!(store.error(), None, "the list is still there");
        assert!(store.is_offline(Forge::Github) && !store.is_offline(Forge::Gitlab));
        store.accounts.get_mut(&Forge::Gitlab).unwrap().error = Some("glab couldn't reach gitlab".into());
        assert!(store.error().is_some(), "with neither, there's nothing to show but why");
    }

    fn reached(store: &mut Store, act: impl FnOnce(&mut Store)) -> Vec<(&'static str, String)> {
        *TAPE.lock().unwrap() = Some(Vec::new());
        store.hold_refreshes();
        act(store);
        for _ in 0..60 {
            store.poll(0.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let tape = TAPE.lock().unwrap().take().unwrap_or_default();
        tape
    }

    fn about_another(args: &str, item: &MergeRequest) -> bool {
        ["merge_requests/", "pulls/"].iter().any(|marker| {
            let Some(at) = args.find(marker) else { return false };
            let number: String = args[at + marker.len()..].chars().take_while(char::is_ascii_digit).collect();
            number != item.iid
        })
    }

    fn cli_of(forge: Forge) -> &'static str {
        forge.cli().name
    }

    fn goes_home(label: &str, gitlab_iid: &str, github_iid: &str, act: impl Fn(&mut Store, &MergeRequest)) {
        for (forge, iid) in [(Forge::Gitlab, gitlab_iid), (Forge::Github, github_iid)] {
            let mut store = store();
            let item = store.item_by_iid(forge, iid).unwrap_or_else(|| panic!("{label}: {forge:?} {iid}"));
            store.forge = if forge == Forge::Gitlab { Forge::Github } else { Forge::Gitlab };
            store.selected_id = Some(item.id.clone());
            for id in store.every_id() {
                store.diffs.entry(id.clone()).or_insert_with(|| Loadable::Loaded(std::rc::Rc::new(vec![])));
                store.discussions.entry(id).or_insert_with(|| Loadable::Loaded(std::rc::Rc::new(vec![])));
            }
            let refs = crate::data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "a".repeat(40) };
            store.diff_refs.insert(item.id.clone(), refs);
            let mut tape = reached(&mut store, |s| act(s, &item));
            tape.retain(|(_, args)| !about_another(args, &item));
            assert!(!tape.is_empty(), "{label} on {forge:?} reached nothing");
            assert!(tape.iter().all(|(c, _)| *c == cli_of(forge)), "{label} on {forge:?} reached {tape:#?}");
        }
    }

    #[test]
    fn reviews_go_to_their_own_forge() {
        let _serial = crate::test_support::serial();
        goes_home("approve", "214", "42", |s, m| s.approve(m));
        goes_home("revoke", "214", "42", |s, m| s.unapprove(m));
        goes_home("submit", "214", "42", |s, m| {
            s.submit_review(m, Verdict::Approve, "Fine.".into());
        });
        goes_home("request changes", "214", "42", |s, m| {
            s.submit_review(m, Verdict::RequestChanges, "Not yet.".into());
        });
    }

    #[test]
    fn comments_and_threads_go_to_their_own_forge() {
        let _serial = crate::test_support::serial();
        goes_home("comment", "214", "42", |s, m| {
            s.comment(m, "Hm.".into());
        });
        // GitHub resolves a thread by its own node, which it has to have said.
        let mut thread = crate::fixtures::inbox_reply();
        thread.node_id = Some("PRRT_thread".into());
        goes_home("reply", "214", "42", |s, m| {
            s.reply(m, &thread, "Yes.".into());
        });
        goes_home("resolve", "214", "42", |s, m| {
            s.discussions.insert(m.id.clone(), Loadable::Loaded(std::rc::Rc::new(vec![thread.clone()])));
            s.set_resolved(m, &thread, true);
        });
    }

    #[test]
    fn merging_and_the_state_of_a_request_go_to_its_own_forge() {
        let _serial = crate::test_support::serial();
        goes_home("merge", "231", "44", |s, m| s.merge(m));
        goes_home("auto-merge", "231", "44", |s, m| s.set_auto_merge(m, true));
        goes_home("close", "231", "44", |s, m| s.set_open(m, false));
        goes_home("edit", "231", "44", |s, m| {
            s.edit_request(m, &Default::default(), "A new title", "A new description");
        });
        goes_home("update branch", "231", "44", |s, m| s.update_branch(m));
    }

    #[test]
    fn asking_people_goes_to_the_requests_own_forge() {
        let _serial = crate::test_support::serial();
        let who = Person::new("zed", "Zed Zhao");
        goes_home("add reviewer", "231", "44", |s, m| s.add_reviewer(m, &who));
        goes_home("find people", "231", "44", |s, m| s.find_people(m, "ze"));
    }

    #[test]
    fn the_name_i_type_is_a_field_of_its_own_to_the_cli() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let item = store.item_by_iid(Forge::Github, "44").unwrap();
        let tape = reached(&mut store, |s| s.find_people(&item, "ze"));
        let (_, asked) = tape.iter().find(|(_, args)| args.contains("assignableUsers")).expect("it asks who can review");
        assert_eq!(asked.matches("-f query=").count(), 1, "`gh` refuses a second `query`: {asked}");
        assert!(asked.contains("-f search=ze"), "{asked}");
    }

    fn merging(act: impl Fn(&mut Store, &MergeRequest)) -> Vec<String> {
        [(Forge::Gitlab, "231"), (Forge::Github, "44")]
            .map(|(forge, iid)| {
                let mut store = store();
                let item = store.item_by_iid(forge, iid).unwrap();
                store.set_head(&item.id, "b".repeat(40));
                crate::test_support::read_at_their_heads(&mut store);
                let tape = reached(&mut store, |s| act(s, &item));
                let merges = tape.into_iter().map(|(_, args)| args).filter(|args| args.ends_with("/merge") || args.contains("AutoMerge("));
                merges.collect::<Vec<_>>().join("\n")
            })
            .into()
    }

    #[test]
    fn a_merge_names_the_commit_i_was_shown() {
        let _serial = crate::test_support::serial();
        let head = "b".repeat(40);
        for merge in merging(|s, m| s.merge(m)) {
            assert!(merge.contains(&format!("\"sha\":\"{head}\"")), "{merge}");
        }
        let auto = merging(|s, m| s.set_auto_merge(m, true));
        assert!(auto[0].contains(&format!("\"sha\":\"{head}\"")) && auto[0].contains("\"auto_merge\":true"), "{}", auto[0]);
        assert!(auto[1].contains("expectedHeadOid: $head") && auto[1].contains(&format!("-f head={head}")), "{}", auto[1]);
        let off = merging(|s, m| {
            s.set_head(&m.id, String::new());
            s.set_auto_merge(m, false);
        });
        assert!(off[1].contains("disablePullRequestAutoMerge") && !off[1].contains("head="), "{}", off[1]);
    }

    #[test]
    fn what_a_request_shows_is_read_from_its_own_forge() {
        let _serial = crate::test_support::serial();
        goes_home("diffs and threads", "214", "42", |s, m| {
            s.diffs.remove(&m.id);
            s.discussions.remove(&m.id);
            s.load_details_if_needed(m);
        });
        goes_home("jobs", "214", "42", |s, m| s.load_jobs(m));
    }

    #[test]
    fn who_i_am_is_the_requests_own_account() {
        let _serial = crate::test_support::serial();
        let store = store();
        assert_eq!(store.me_of(Forge::Github).map(|p| p.username.as_str()), Some("rokafor"));
        assert_eq!(store.me_of(Forge::Gitlab).map(|p| p.username.as_str()), Some("robin"));
        let github = store.item_by_iid(Forge::Github, "44").unwrap();
        assert!(store.is_mine(&github), "mine is told by the request's own account");
    }
}

mod resolving_threads {
    use std::rc::Rc;

    use crate::data::cli::TAPE;
    use crate::data::models::{Discussion, MergeRequest};
    use crate::data::prefs;
    use crate::data::store::{Loadable, Msg, Store};

    fn store() -> (Store, MergeRequest, Discussion) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        let item = store.visible_items()[0].clone();
        let mut thread = crate::fixtures::inbox_reply();
        thread.notes.iter_mut().for_each(|n| (n.resolvable, n.resolved) = (Some(true), Some(false)));
        store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(vec![thread.clone()])));
        for id in store.every_id() {
            store.diffs.entry(id.clone()).or_insert_with(|| Loadable::Loaded(Rc::new(vec![])));
            store.discussions.entry(id).or_insert_with(|| Loadable::Loaded(Rc::new(vec![])));
        }
        *TAPE.lock().unwrap() = Some(Vec::new());
        store.hold_refreshes();
        (store, item, thread)
    }

    fn resolved(store: &Store, item: &MergeRequest) -> bool {
        store.discussions[&item.id].value().unwrap()[0].notes[0].resolved == Some(true)
    }

    fn land(store: &mut Store, then: Option<Result<(), String>>) {
        store.answer = then;
        for _ in 0..40 {
            store.poll(0.0);
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        let reached = TAPE.lock().unwrap().take().unwrap_or_default();
        assert!(reached.is_empty(), "every answer was the test's own: {reached:#?}");
    }

    #[test]
    fn pressed_twice_and_refused_it_stands_as_the_forge_has_it() {
        let _serial = crate::test_support::serial();
        let (mut store, item, thread) = store();
        store.answer = Some(Err("no".into()));
        store.set_resolved(&item, &thread, true);
        store.answer = Some(Err("no".into()));
        store.set_resolved(&item, &thread, false);
        land(&mut store, Some(Err("no".into())));
        assert!(!resolved(&store, &item), "the forge never resolved it");
        assert_eq!(store.toast.as_deref(), Some("Couldn’t resolve the thread: no"));
    }

    #[test]
    fn what_i_pressed_last_goes_out_once_the_first_lands() {
        let _serial = crate::test_support::serial();
        for (second, stands) in [(Ok(()), false), (Err("no".to_string()), true)] {
            let (mut store, item, thread) = store();
            store.answer = Some(Ok(()));
            store.set_resolved(&item, &thread, true);
            store.set_resolved(&item, &thread, false);
            assert!(!resolved(&store, &item), "it shows what I pressed last");
            let said = if second.is_ok() { "Reopened the thread" } else { "Couldn’t reopen the thread: no" };
            land(&mut store, Some(second));
            assert_eq!(resolved(&store, &item), stands);
            assert_eq!(store.toast.as_deref(), Some(said));
        }
    }

    fn ask(store: &mut Store, item: &MergeRequest) {
        let shown = store.discussions.remove(&item.id).unwrap();
        store.load_details_if_needed(item);
        store.discussions.insert(item.id.clone(), shown);
    }

    fn read(store: &mut Store, item: &MergeRequest, n: u64, resolved: bool) {
        let mut threads = store.discussions[&item.id].value().unwrap().as_ref().clone();
        threads[0].notes.iter_mut().for_each(|n| n.resolved = Some(resolved));
        store.bg.send(Msg::Threads { id: item.id.clone(), request: n, result: Ok((threads, false)) });
        store.poll(0.0);
    }

    fn answered(store: &mut Store, item: &MergeRequest, thread: &Discussion, resolved: bool, result: Result<(), String>) {
        store.bg.send(Msg::Resolved { id: item.id.clone(), thread: thread.id.clone(), resolved, result });
        store.poll(0.0);
    }

    #[test]
    fn refused_it_stands_as_a_load_meanwhile_found_it() {
        let _serial = crate::test_support::serial();
        let (mut store, item, thread) = store();
        store.bg.inert = true;
        store.set_resolved(&item, &thread, true);
        ask(&mut store, &item);
        read(&mut store, &item, 1, true);
        assert!(resolved(&store, &item));
        answered(&mut store, &item, &thread, true, Err("no".into()));
        assert!(resolved(&store, &item), "the forge has it resolved");
    }

    #[test]
    fn threads_read_before_it_was_resolved_dont_open_it_again() {
        let _serial = crate::test_support::serial();
        let (mut store, item, thread) = store();
        store.bg.inert = true;
        ask(&mut store, &item);
        store.set_resolved(&item, &thread, true);
        answered(&mut store, &item, &thread, true, Ok(()));
        read(&mut store, &item, 1, false);
        assert!(resolved(&store, &item), "asked for before it was resolved");
        ask(&mut store, &item);
        read(&mut store, &item, 2, false);
        assert!(!resolved(&store, &item));
    }

    #[test]
    fn a_refused_reopening_goes_back_to_resolved_over_threads_read_before_that() {
        let _serial = crate::test_support::serial();
        let (mut store, item, thread) = store();
        store.bg.inert = true;
        ask(&mut store, &item);
        store.set_resolved(&item, &thread, true);
        answered(&mut store, &item, &thread, true, Ok(()));
        store.set_resolved(&item, &thread, false);
        read(&mut store, &item, 1, false);
        answered(&mut store, &item, &thread, false, Err("no".into()));
        assert!(resolved(&store, &item));
    }

    #[test]
    fn pressed_three_times_it_asks_the_forge_once() {
        let _serial = crate::test_support::serial();
        let (mut store, item, thread) = store();
        store.answer = Some(Ok(()));
        for want in [true, false, true] {
            store.set_resolved(&item, &thread, want);
        }
        land(&mut store, Some(Err("asked twice".into())));
        assert!(resolved(&store, &item));
        assert_eq!(store.toast.as_deref(), Some("Resolved the thread"));
    }
}

mod slowing_down {
    use chrono::{Duration, Utc};

    use crate::data::forge::Forge;
    use crate::data::limits;
    use crate::data::prefs;
    use crate::data::store::Store;

    fn store() -> Store {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, diffs, threads);
        store
    }

    fn limited(store: &mut Store, forge: Forge) {
        let fetch = store.start_refresh();
        store.land_queue(fetch, vec![(forge, Err(limits::message::<Utc>(forge.cli().service, None)))]);
    }

    #[test]
    fn a_refresh_that_hits_a_limit_pauses_that_forge_alone() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let now = Utc::now();
        assert_eq!(store.auto_forges(now), [Forge::Gitlab, Forge::Github]);
        limited(&mut store, Forge::Github);
        assert_eq!(store.auto_forges(now), [Forge::Gitlab]);
        let (forge, until) = store.slowed_down(now).expect("it says so");
        assert_eq!(forge, Forge::Github);
        assert!(until > now && until <= now + Duration::minutes(2), "a minute to begin with");
        assert_eq!(store.auto_forges(until + Duration::seconds(1)), [Forge::Gitlab, Forge::Github]);
        assert!(store.slowed_down(until + Duration::seconds(1)).is_none());
    }

    #[test]
    fn a_manual_refresh_isnt_held_back_and_a_success_ends_the_pause() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let now = Utc::now();
        limited(&mut store, Forge::Gitlab);
        assert!(store.slowed_down(now).is_some());
        assert_eq!(store.forges(), [Forge::Gitlab, Forge::Github]);
        let fetch = store.start_refresh();
        let ok = store.accounts.clone();
        let results = ok
            .iter()
            .filter(|(f, _)| **f == Forge::Gitlab)
            .map(|(f, a)| {
                (
                    *f,
                    Ok(crate::data::forge::QueueResult {
                        setting: a.setting.clone(),
                        me: a.me.clone().unwrap(),
                        open: a.open.clone(),
                        done: a.done.clone(),
                        mine: a.mine.clone(),
                        mine_error: None,
                    }),
                )
            })
            .collect();
        store.land_queue(fetch, results);
        assert!(store.slowed_down(now).is_none());
        assert_eq!(store.auto_forges(now), [Forge::Gitlab, Forge::Github]);
    }

    #[test]
    fn other_errors_pause_nothing() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let now = Utc::now();
        let fetch = store.start_refresh();
        store.land_queue(
            fetch,
            vec![
                (Forge::Github, Err("gh: Not Found (HTTP 404)".into())),
                (Forge::Gitlab, Err("glab didn't answer within a minute, so Mrow stopped it.".into())),
            ],
        );
        assert!(store.slowed_down(now).is_none());
        assert_eq!(store.auto_forges(now), [Forge::Gitlab, Forge::Github]);
        assert_eq!(store.accounts[&Forge::Github].error.as_deref(), Some("gh: Not Found (HTTP 404)"), "kept as it came");
    }
}

mod finishing_a_review {
    use std::rc::Rc;

    use crate::app::{App, DraftKey, TYPED_SINCE};
    use crate::data::cli::{REPLIES, TAPE};
    use crate::data::forge::Forge;
    use crate::data::models::{DiffRefs, FileDiff, MergeRequest, ReviewState, Verdict};
    use crate::data::prefs;
    use crate::data::since::{self, Patch, Since};
    use crate::data::store::{HEAD_MOVED, Loadable, NO_COMMIT, NOT_LOADED, Store, pending_elsewhere};

    fn sha(letter: &str) -> String {
        letter.repeat(40)
    }

    fn store(forge: Forge, iid: &str) -> (Store, MergeRequest) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, _, _) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, Default::default(), Default::default());
        let item = store.item_by_iid(forge, iid).expect("the fixture's request");
        (store, item)
    }

    fn load(store: &mut Store, item: &MergeRequest, head: &str, paths: &[&str]) -> Rc<Vec<FileDiff>> {
        let files = Rc::new(crate::fixtures::filter_files(paths));
        store.diff_refs.insert(item.id.clone(), DiffRefs { base_sha: sha("0"), start_sha: sha("0"), head_sha: head.into() });
        store.diffs.insert(item.id.clone(), Loadable::Loaded(files.clone()));
        store.discussions.entry(item.id.clone()).or_insert_with(|| Loadable::Loaded(Rc::new(vec![])));
        files
    }

    fn scripted(store: &mut Store, replies: &[(&'static str, Result<&str, &str>)], act: impl FnOnce(&mut Store)) -> Vec<String> {
        scripted_on(store, |store| store, replies, act)
    }

    pub(super) fn scripted_on<T>(
        on: &mut T,
        store: fn(&mut T) -> &mut Store,
        replies: &[(&'static str, Result<&str, &str>)],
        act: impl FnOnce(&mut T),
    ) -> Vec<String> {
        *REPLIES.lock().unwrap() = replies.iter().map(|(marker, reply)| (*marker, reply.map(str::to_owned).map_err(str::to_owned))).collect();
        *TAPE.lock().unwrap() = Some(Vec::new());
        store(on).hold_refreshes();
        act(on);
        let store = store(on);
        for _ in 0..400 {
            store.poll(0.0);
            if store.busy.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..20 {
            store.poll(0.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        REPLIES.lock().unwrap().clear();
        TAPE.lock().unwrap().take().unwrap_or_default().into_iter().map(|(_, said)| said).collect()
    }

    /// GitHub's answers to a review with nothing pending: no pending review, then the review as
    /// posted, which names the commit GitHub put it on.
    const NO_PENDING: (&str, Result<&str, &str>) = ("reviews(states: PENDING", Ok(r#"{"data":{"node":{"reviews":{"nodes":[]}}}}"#));

    fn approves(call: &str) -> bool {
        call.contains("submitPullRequestReview") || call.contains("-X POST") && ["/approve", "/reviews", "bulk_publish"].iter().any(|at| call.contains(at))
    }

    #[test]
    fn nothing_is_approved_before_the_changes_have_loaded() {
        let _serial = crate::test_support::serial();
        for (forge, iid) in [(Forge::Gitlab, "214"), (Forge::Github, "42")] {
            let (mut first, item) = store(forge, iid);
            let calls = scripted(&mut first, &[], |s| s.approve(&item));
            assert!(!calls.iter().any(|c| approves(c)), "{forge:?} was sent an approval of no commit: {calls:#?}");
            assert_eq!(first.toast.as_deref(), Some(NOT_LOADED));
            assert!(calls.iter().any(|c| c.contains("/diffs") || c.contains("/files")), "the changes are sent for: {calls:#?}");
            assert_ne!(first.item(&item.id).unwrap().my_state, ReviewState::Approved);

            let (mut again, item) = store(forge, iid);
            let mut ticket = 0;
            let calls = scripted(&mut again, &[], |s| ticket = s.submit_review(&item, Verdict::Approve, "Fine.".into()));
            assert!(!calls.iter().any(|c| approves(c)), "{forge:?} was sent a review that approves no commit: {calls:#?}");
            assert_eq!(again.toast.as_deref(), Some(NOT_LOADED));
            assert_eq!(again.finished.get(&ticket), Some(&false), "the summary stays in its box");
        }
    }

    #[test]
    fn nothing_is_approved_while_the_loaded_changes_name_no_commit() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store(Forge::Gitlab, "214");
        load(&mut store, &item, &sha("a"), &["src/a.rs"]);
        store.diff_refs.remove(&item.id);
        let calls = scripted(&mut store, &[], |s| s.approve(&item));
        assert!(!calls.iter().any(|c| approves(c)), "{calls:#?}");
        assert_eq!(store.toast.as_deref(), Some(NO_COMMIT));
        assert!(calls.iter().any(|c| c.contains("/diffs")), "they're read again: {calls:#?}");
    }

    #[test]
    fn a_comment_or_a_request_for_changes_goes_before_the_changes_load() {
        let _serial = crate::test_support::serial();
        for verdict in [Verdict::Comment, Verdict::RequestChanges] {
            let (mut store, item) = store(Forge::Github, "42");
            let calls = scripted(&mut store, &[NO_PENDING, ("/reviews", Ok("{}"))], |s| {
                s.submit_review(&item, verdict, "A thought.".into());
            });
            assert!(calls.iter().any(|c| c.contains("pulls/42/reviews")), "{verdict:?}: {calls:#?}");
        }
    }

    #[test]
    fn a_forge_is_never_asked_to_approve_no_commit() {
        let _serial = crate::test_support::serial();
        for (forge, iid) in [(Forge::Gitlab, "214"), (Forge::Github, "42")] {
            let (_, item) = store(forge, iid);
            *TAPE.lock().unwrap() = Some(Vec::new());
            let answer = forge.submit_review(&item, Verdict::Approve, "Fine.", None);
            let calls = TAPE.lock().unwrap().take().unwrap_or_default();
            assert!(answer.is_err() && calls.is_empty(), "{forge:?} was reached: {calls:#?}");
        }
    }

    fn reviewing(summary: &str) -> (App, MergeRequest) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut app = App::default();
        crate::fixture(&mut app);
        let item = app.store.selected().unwrap().clone();
        assert!(item.kind() == Forge::Gitlab && app.store.pending_count(&item) > 0);
        app.store.diff_refs.insert(item.id.clone(), DiffRefs { base_sha: sha("0"), start_sha: sha("0"), head_sha: sha("a") });
        app.drafts.insert(DraftKey::Summary(item.id.clone()), rune::TextEdit::new(summary));
        app.review_panel = Some(item.id.clone());
        (app, item)
    }

    fn send(app: &mut App, item: &MergeRequest, verdict: Verdict, replies: &[(&'static str, Result<&str, &str>)]) -> Vec<String> {
        let calls = scripted_on(app, |app| &mut app.store, replies, |app| app.submit_review(&item.id, verdict));
        app.settle_posts();
        calls
    }

    fn posts(calls: &[String], end: &str) -> bool {
        calls.iter().any(|c| c.contains("-X POST") && c.ends_with(end))
    }

    const A_DRAFT: (&str, Result<&str, &str>) = ("/draft_notes?", Ok(r#"[{"id":7,"note":"Hm","discussion_id":null,"position":null}]"#));
    const NO_DRAFTS: (&str, Result<&str, &str>) = ("/draft_notes?", Ok("[]"));
    const SUMMARY: &str = "merge_requests/214/notes";

    /// The approval names a commit, so it's the one step GitLab can refuse for a push: it goes
    /// first, and a refusal leaves nothing posted.
    #[test]
    fn gitlab_approves_before_it_posts_the_comments_and_the_summary() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = reviewing("Fine.");
        let pending = app.store.pending_count(&item);
        let moved = ("/approve", Err("glab: SHA does not match HEAD of source branch (HTTP 409)"));
        let calls = send(&mut app, &item, Verdict::Approve, &[A_DRAFT, ("bulk_publish", Ok("{}")), (SUMMARY, Ok("{}")), moved]);
        assert!(posts(&calls, "/approve"), "{calls:#?}");
        assert!(!posts(&calls, "bulk_publish") && !posts(&calls, SUMMARY), "nothing was made public: {calls:#?}");
        assert_eq!(app.store.toast.as_deref(), Some(HEAD_MOVED));
        assert_eq!(app.store.pending_count(&item), pending);
        assert_eq!(app.draft_text(&DraftKey::Summary(item.id.clone())), "Fine.");
        assert!(app.review_panel.is_some(), "the panel stays, to send it again");
    }

    #[test]
    fn an_approval_whose_comments_then_fail_says_so_and_keeps_them_pending() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = reviewing("Fine.");
        let pending = app.store.pending_count(&item);
        let down = ("bulk_publish", Err("glab: 500 Internal Server Error (HTTP 500)"));
        let calls = send(&mut app, &item, Verdict::Approve, &[A_DRAFT, down, (SUMMARY, Ok("{}")), ("/approve", Ok("{}"))]);
        assert!(!posts(&calls, SUMMARY), "the summary waits with the comments: {calls:#?}");
        assert_eq!(
            app.store.toast.as_deref(),
            Some(
                "Approved, but your comments couldn’t be posted: glab: 500 Internal Server Error (HTTP 500). They’re still pending, and your summary is still in the box."
            )
        );
        assert_eq!(app.store.item(&item.id).unwrap().my_state, ReviewState::Approved, "the approval did go through");
        assert_eq!(app.store.pending_count(&item), pending, "the comments are still mine alone");
        assert_eq!(app.draft_text(&DraftKey::Summary(item.id.clone())), "Fine.");
        assert!(app.review_panel.is_some());
        let read = prefs::read(|p| p.reviewed_revisions.get(&item.web_url).and_then(|r| r.head.clone()));
        assert_eq!(read, Some(sha("a")), "what was approved is what was read");
    }

    #[test]
    fn a_verdict_sent_again_never_posts_the_summary_twice() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = reviewing("Not yet.");
        let old = ("mergeRequestRequestChanges", Err("Field 'mergeRequestRequestChanges' doesn't exist on type 'Mutation'"));
        let calls = send(&mut app, &item, Verdict::RequestChanges, &[A_DRAFT, ("bulk_publish", Ok("{}")), (SUMMARY, Ok("{}")), old]);
        assert!(posts(&calls, "bulk_publish") && posts(&calls, SUMMARY), "{calls:#?}");
        assert_eq!(
            app.store.toast.as_deref(),
            Some(
                "Your comments and summary were posted, but changes couldn’t be requested: Field 'mergeRequestRequestChanges' doesn't exist on type 'Mutation'."
            )
        );
        assert_eq!(app.store.pending_count(&item), 0, "the comments show as posted");
        assert_eq!(app.draft_text(&DraftKey::Summary(item.id.clone())), "", "the summary is out of its box");
        assert_ne!(app.store.item(&item.id).unwrap().my_state, ReviewState::RequestedChanges);
        assert!(app.review_panel.is_some() && app.store.verdict_owed(&item), "the verdict is still there to send");
        let done = ("mergeRequestRequestChanges", Ok(r#"{"data":{"mergeRequestRequestChanges":{"errors":[]}}}"#));
        let calls = send(&mut app, &item, Verdict::RequestChanges, &[NO_DRAFTS, (SUMMARY, Ok("{}")), done]);
        assert!(!posts(&calls, SUMMARY) && !posts(&calls, "bulk_publish"), "nothing is posted a second time: {calls:#?}");
        assert_eq!(app.store.item(&item.id).unwrap().my_state, ReviewState::RequestedChanges);
        assert!(app.review_panel.is_none() && !app.store.verdict_owed(&item));
    }

    #[test]
    fn my_own_requests_panel_stays_for_a_summary_that_failed_after_the_comments() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut app = App::default();
        crate::scene_review_outbox_mine(&mut app);
        let item = app.store.selected().unwrap().clone();
        assert!(app.store.is_mine(&item) && item.kind() == Forge::Gitlab && app.store.pending_count(&item) > 0);
        let key = DraftKey::Summary(item.id.clone());
        app.drafts.insert(key.clone(), rune::TextEdit::new("Both notes are for me."));
        let refused = ("merge_requests/90/notes", Err("glab: 502 Bad Gateway (HTTP 502)"));
        let calls = send(&mut app, &item, Verdict::Comment, &[A_DRAFT, ("bulk_publish", Ok("{}")), refused]);
        assert!(posts(&calls, "bulk_publish"), "{calls:#?}");
        assert_eq!(
            app.store.toast.as_deref(),
            Some("Your comments were posted, but your summary couldn’t be: glab: 502 Bad Gateway (HTTP 502). It’s still in the box.")
        );
        assert_eq!(app.store.pending_count(&item), 0, "the comments are out");
        assert_eq!(app.draft_text(&key), "Both notes are for me.");
        assert!(crate::ui::detail::offers_review(&app, &item), "the bar still has the review's button");
        assert!(!crate::ui::overlay::follow(&mut app) && app.review_panel.is_some(), "and its panel is still open on the summary");
        let calls = send(&mut app, &item, Verdict::Comment, &[NO_DRAFTS, ("merge_requests/90/notes", Ok("{}"))]);
        assert!(posts(&calls, "merge_requests/90/notes") && !posts(&calls, "bulk_publish"), "{calls:#?}");
        assert!(app.review_panel.is_none() && !crate::ui::detail::offers_review(&app, &item));
    }

    fn typed_while_sending(app: &mut App, key: &DraftKey, more: &str, send: impl FnOnce(&mut App)) {
        app.store.answer = Some(Ok(()));
        send(app);
        assert!(app.store.busy.is_some(), "it's on its way");
        app.draft_mut(key).text.push_str(more);
        land(app);
    }

    fn land(app: &mut App) {
        for _ in 0..400 {
            app.store.poll(0.0);
            if app.store.busy.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        app.settle_posts();
    }

    #[test]
    fn words_typed_in_the_summary_while_it_was_sent_stay_when_the_verdict_then_fails() {
        let _serial = crate::test_support::serial();
        let old = ("mergeRequestRequestChanges", Err("Field 'mergeRequestRequestChanges' doesn't exist on type 'Mutation'"));
        let replies = [A_DRAFT, ("bulk_publish", Ok("{}")), (SUMMARY, Ok("{}")), old];
        let (mut app, item) = reviewing("Not yet.");
        let key = DraftKey::Summary(item.id.clone());
        scripted_on(
            &mut app,
            |app| &mut app.store,
            &replies,
            |app| {
                app.submit_review(&item.id, Verdict::RequestChanges);
                app.draft_mut(&key).text.push_str("\n\nAnd the retry path?");
            },
        );
        app.settle_posts();
        assert_eq!(app.draft_text(&key), "And the retry path?", "what was typed after sending is still there, and only that");
        assert_eq!(app.store.toast.as_deref(), Some(TYPED_SINCE));
        assert!(app.review_panel.is_some());
        let (mut app, item) = reviewing("Not yet.");
        let key = DraftKey::Summary(item.id.clone());
        scripted_on(
            &mut app,
            |app| &mut app.store,
            &replies,
            |app| {
                app.submit_review(&item.id, Verdict::RequestChanges);
                app.draft_mut(&key).text = "Not quite yet: see the retry path.".into();
            },
        );
        app.settle_posts();
        assert_eq!(app.draft_text(&key), "Not quite yet: see the retry path.");
        assert_eq!(app.store.toast.as_deref(), Some(TYPED_SINCE), "and it's said, so sending it again is no accident");
        let (mut app, item) = reviewing("Not yet");
        let key = DraftKey::Summary(item.id.clone());
        scripted_on(
            &mut app,
            |app| &mut app.store,
            &replies,
            |app| {
                app.submit_review(&item.id, Verdict::RequestChanges);
                app.draft_mut(&key).text.push_str("i again");
            },
        );
        app.settle_posts();
        assert_eq!(app.draft_text(&key), "Not yeti again");
    }

    /// A send that lands while an input method is composing in its box (Japanese, Chinese)
    /// leaves the box alone: rewriting it would throw away the characters being composed.
    #[test]
    fn a_send_landing_never_rewrites_a_box_an_input_method_is_composing_in() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = reviewing("");
        let key = DraftKey::Comment(item.id.clone());
        app.drafts.insert(key.clone(), rune::TextEdit::new("First thought."));
        app.store.answer = Some(Ok(()));
        app.post(key.clone());
        let edit = app.draft_mut(&key);
        edit.set_caret(edit.text.len());
        for word in [" ", "And", " "] {
            edit.key(&rune::KeyEvent::from(rune::Key::Text(word.into())), None);
        }
        edit.ime(&rune::Ime::Preedit("にほ".into(), None, Vec::new()));
        land(&mut app);
        let edit = &app.drafts[&key];
        assert!(edit.is_composing(), "the composition goes on");
        assert_eq!(edit.preedit().map(|(composing, _)| composing), Some("にほ"));
        assert_eq!(edit.text, "First thought. And ", "and nothing under it moved");
        assert_eq!(app.store.toast.as_deref(), Some(TYPED_SINCE), "the box says it still has what was sent");
        app.draft_mut(&key).ime(&rune::Ime::Commit("日本".into()));
        assert_eq!(app.drafts[&key].text, "First thought. And 日本");
    }

    #[test]
    fn no_undo_brings_back_words_that_were_posted() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = reviewing("");
        let key = DraftKey::Comment(item.id.clone());
        app.drafts.insert(key.clone(), rune::TextEdit::new("First thought."));
        app.store.answer = Some(Ok(()));
        app.post(key.clone());
        let edit = app.draft_mut(&key);
        edit.set_caret(edit.text.len());
        let typed = |edit: &mut rune::TextEdit, words: &[&str]| {
            for word in words {
                edit.key(&rune::KeyEvent::from(rune::Key::Text((*word).into())), None);
            }
        };
        typed(edit, &[" ", "And", " ", "a", " ", "second."]);
        land(&mut app);
        let edit = app.draft_mut(&key);
        assert_eq!((edit.text.as_str(), edit.focus), ("And a second.", "And a second.".len()), "the sent words are out, the caret where it was");
        for step in 0..rune::TextEdit::MAX_HISTORY_STEPS {
            edit.undo();
            assert_eq!(edit.text, "And a second.", "undo {step} went back past the landing");
        }
        for step in 0..rune::TextEdit::MAX_HISTORY_STEPS {
            edit.redo();
            assert_eq!(edit.text, "And a second.", "redo {step}");
        }
        typed(edit, &[" ", "Maybe."]);
        assert_eq!(edit.text, "And a second. Maybe.");
        for _ in 0..rune::TextEdit::MAX_HISTORY_STEPS {
            edit.undo();
            assert!(!edit.text.contains("First thought"), "{:?}", edit.text);
        }
        assert_eq!(edit.text, "And a second.");
    }

    #[test]
    fn words_typed_in_any_box_while_it_was_sent_are_still_there_when_it_lands() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = reviewing("");
        let id = item.id.clone();
        let key = DraftKey::Comment(id.clone());
        app.drafts.insert(key.clone(), rune::TextEdit::new("First thought."));
        typed_while_sending(&mut app, &key, " And a second.", |app| app.post(key.clone()));
        assert_eq!(app.draft_text(&key), "And a second.");
        assert_eq!(app.store.toast.as_deref(), Some(TYPED_SINCE));
        typed_while_sending(&mut app, &key, "", |app| app.post(key.clone()));
        assert_eq!(app.draft_text(&key), "");
        let thread = app.store.discussions[&id].value().unwrap()[0].id.clone();
        let key = DraftKey::Reply(id.clone(), thread.clone());
        app.replying.insert(format!("{id}|{thread}"));
        app.drafts.insert(key.clone(), rune::TextEdit::new("Yes."));
        typed_while_sending(&mut app, &key, "\nThough not for exports.", |app| app.post(key.clone()));
        assert_eq!(app.draft_text(&key), "Though not for exports.");
        assert!(app.replying.contains(&format!("{id}|{thread}")), "the box is still open");
        let file = app.store.diffs[&id].value().unwrap()[0].id();
        let key = DraftKey::Line(id.clone(), file, 8);
        app.line_comment = Some(key.clone());
        app.drafts.insert(key.clone(), rune::TextEdit::new("Why a new type?"));
        typed_while_sending(&mut app, &key, " It reads well, mind.", |app| app.post(key.clone()));
        assert_eq!(app.draft_text(&key), "It reads well, mind.");
        assert_eq!(app.line_comment.as_ref(), Some(&key));
        let note = app.store.discussions[&id].value().unwrap().iter().flat_map(|t| &t.notes).find(|n| n.pending).cloned().expect("a pending comment");
        app.edit_pending(&id, &note);
        let key = DraftKey::Edit(id.clone(), note.id);
        app.draft_mut(&key).text = "Reworded.".into();
        typed_while_sending(&mut app, &key, " And once more.", |app| app.post(key.clone()));
        assert_eq!(app.draft_text(&key), "Reworded. And once more.");
        assert_eq!(app.editing.as_ref(), Some(&key), "still open, to save again");
    }

    #[test]
    fn a_summary_that_fails_after_the_comments_stays_in_its_box() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = reviewing("A thought.");
        let calls = send(&mut app, &item, Verdict::Comment, &[A_DRAFT, ("bulk_publish", Ok("{}")), (SUMMARY, Err("glab: 502 Bad Gateway (HTTP 502)"))]);
        assert!(posts(&calls, "bulk_publish"), "{calls:#?}");
        assert_eq!(
            app.store.toast.as_deref(),
            Some("Your comments were posted, but your summary couldn’t be: glab: 502 Bad Gateway (HTTP 502). It’s still in the box.")
        );
        assert_eq!(app.store.pending_count(&item), 0);
        assert_eq!(app.draft_text(&DraftKey::Summary(item.id.clone())), "A thought.");
        assert!(app.review_panel.is_some());
    }

    fn reviewing_on_github(head: &str) -> (App, MergeRequest) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut app = App::default();
        crate::fixture(&mut app);
        let item = app.store.item_by_iid(Forge::Github, "42").expect("the fixture's pull request");
        app.store.selected_id = Some(item.id.clone());
        let mut thread = crate::fixtures::inbox_reply();
        thread.notes.iter_mut().for_each(|n| n.pending = true);
        app.store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(vec![thread])));
        load(&mut app.store, &item, head, &["src/a.rs"]);
        app.store.set_head(&item.id, head.into());
        app.drafts.insert(DraftKey::Summary(item.id.clone()), rune::TextEdit::new("Looks right."));
        app.review_panel = Some(item.id.clone());
        (app, item)
    }

    /// What GitHub answers when asked for my pending review: one started on the commit `at`.
    fn pending_at(at: &str) -> String {
        format!(r#"{{"data":{{"node":{{"reviews":{{"nodes":[{{"id":"PRR_1","commit":{{"oid":"{at}"}}}}]}}}}}}}}"#)
    }

    const SUBMITTED: (&str, Result<&str, &str>) = ("submitPullRequestReview", Ok(r#"{"data":{"submitPullRequestReview":{"clientMutationId":null}}}"#));

    /// A comment held while reading A starts GitHub's pending review on A, and submitting that
    /// review takes no commit: approving with it would approve A's review of B's code. So it
    /// isn't sent; the comments go with Comment, and the approval after names B.
    #[test]
    fn a_pending_review_started_on_another_commit_is_never_submitted_as_an_approval() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = reviewing_on_github(&sha("b"));
        let pending = app.store.pending_count(&item);
        let on_a = pending_at(&sha("a"));
        let calls = send(&mut app, &item, Verdict::Approve, &[("reviews(states: PENDING", Ok(&on_a)), SUBMITTED]);
        assert!(!calls.iter().any(|c| c.contains("submitPullRequestReview")), "the review on A was submitted as an approval: {calls:#?}");
        assert!(!posts(&calls, "/reviews"), "{calls:#?}");
        assert_eq!(app.store.toast.as_deref(), Some(pending_elsewhere(Forge::Github).as_str()));
        assert!(pending_elsewhere(Forge::Github).ends_with("then approve the pull request."), "it says how to finish");
        assert_eq!(app.store.pending_count(&item), pending, "every pending comment is kept");
        assert_eq!(app.draft_text(&DraftKey::Summary(item.id.clone())), "Looks right.");
        assert!(app.review_panel.is_some(), "the panel stays open on it");
        assert_eq!(app.store.review_note(&item), Some(pending_elsewhere(Forge::Github).as_str()), "and goes on saying it");
        assert_ne!(app.store.item(&item.id).unwrap().my_state, ReviewState::Approved);
        let calls = send(&mut app, &item, Verdict::Comment, &[("reviews(states: PENDING", Ok(&on_a)), SUBMITTED]);
        assert!(calls.iter().any(|c| c.contains("submitPullRequestReview") && c.contains("event=COMMENT")), "{calls:#?}");
        assert!(app.review_panel.is_none() && app.store.pending_count(&item) == 0);
        assert_eq!(app.store.review_note(&item), None);
        app.review_panel = Some(item.id.clone());
        let calls = send(&mut app, &item, Verdict::Approve, &[NO_PENDING, ("/reviews", Ok("{}"))]);
        assert!(posts(&calls, "pulls/42/reviews"), "{calls:#?}");
        assert_eq!(app.store.item(&item.id).unwrap().my_state, ReviewState::Approved);
    }

    /// A pending review started on the commit being approved is the approval, comments and all.
    #[test]
    fn a_pending_review_on_the_commit_read_is_submitted_as_the_approval() {
        let _serial = crate::test_support::serial();
        let (mut app, item) = reviewing_on_github(&sha("b"));
        let on_b = pending_at(&sha("b"));
        let calls = send(&mut app, &item, Verdict::Approve, &[("reviews(states: PENDING", Ok(&on_b)), SUBMITTED]);
        assert!(calls.iter().any(|c| c.contains("submitPullRequestReview") && c.contains("event=APPROVE")), "{calls:#?}");
        assert_eq!(app.store.item(&item.id).unwrap().my_state, ReviewState::Approved);
        assert!(app.review_panel.is_none());
    }

    #[test]
    fn the_baseline_is_the_commit_on_screen_not_the_one_the_forge_put_the_verdict_on() {
        let _serial = crate::test_support::serial();
        let (mut store, mut item) = store(Forge::Github, "42");
        item.file_count = 2;
        load(&mut store, &item, &sha("a"), &["src/a.rs", "src/b.rs"]);
        store.set_head(&item.id, sha("b"));
        let posted = format!(r#"{{"id":1,"commit_id":"{}"}}"#, sha("b"));
        let calls = scripted(&mut store, &[NO_PENDING, ("/reviews", Ok(&posted))], |s| {
            s.submit_review(&item, Verdict::RequestChanges, "Not yet.".into());
        });
        assert!(calls.iter().any(|c| c.contains("pulls/42/reviews")), "the review went out: {calls:#?}");
        let recorded = prefs::read(|p| p.reviewed_revisions.get(&item.web_url).cloned()).expect("a verdict was recorded");
        assert_eq!(recorded.head, Some(sha("a")), "what was read is what was on screen");
        assert_eq!(recorded.paths.as_ref().map(|p| p.len()), Some(2), "with its files");
        let files = load(&mut store, &item, &sha("b"), &["src/a.rs", "src/b.rs", "src/c.rs"]);
        let changes = since::Changes { head: Some(&sha("b")), files: Some(&files), complete: true };
        let Since::Updated(update) = since::compare(Some(&recorded), changes, None, None, None, |_| false) else {
            panic!("B was never read, so there is something since the review");
        };
        assert_eq!(update.files.get("src/c.rs").and_then(|f| f.patch), Some(Patch::New));
    }
}

/// A forge older than a field Mrow asks for rejects the whole query, naming the field. The tape
/// plays that forge: the query goes again without the field, and only for that answer.
mod an_older_forge {
    use crate::data::cli::{REPLIES, TAPE};
    use crate::data::forge::Forge;
    use crate::data::github;
    use crate::data::models::MergeRequest;
    use crate::data::prefs;
    use crate::data::store::Store;

    /// What graphql-ruby, which both forges run, says of a field its schema lacks, as each CLI
    /// prints it.
    fn unknown(cli: &str, field: &str, on: &str) -> String {
        format!("{cli}: Field '{field}' doesn't exist on type '{on}'")
    }

    fn page(more: &str) -> String {
        format!(
            r#"{{"data":{{"currentUser":{{"username":"zain","name":"Zain","list":{{"pageInfo":{{"hasNextPage":false}},"nodes":[{{
                "id":"gid://gitlab/MergeRequest/1","iid":"7","title":"Round totals once","webUrl":"https://gitlab.example/fieldnotes/ledger/-/merge_requests/7",
                "createdAt":"2026-03-01T09:00:00Z","updatedAt":"2026-03-02T09:00:00Z","state":"opened","draft":false,
                "sourceBranch":"round-once","targetBranch":"main"{more},
                "reviewers":{{"nodes":[]}},"notes":{{"nodes":[]}}
            }}]}}}}}}}}"#
        )
    }

    const HAS_BOTH: &str = r#","diffHeadSha":"abc123","project":{"fullPath":"fieldnotes/ledger","name":"ledger","repository":{"rootRef":"main"}}"#;
    const NO_HEAD: &str = r#","project":{"fullPath":"fieldnotes/ledger","name":"ledger","repository":{"rootRef":"main"}}"#;
    const NEITHER: &str = r#","project":{"fullPath":"fieldnotes/ledger","name":"ledger"}"#;

    fn queue(host: &str, replies: Vec<(&'static str, Result<String, String>)>) -> (Result<Vec<MergeRequest>, String>, Vec<String>) {
        prefs::set_ephemeral(Some(prefs::Prefs { hostname: host.into(), ..Default::default() }));
        *REPLIES.lock().unwrap() = replies;
        *TAPE.lock().unwrap() = Some(Vec::new());
        let found = Forge::Gitlab.queue(30).map(|queue| queue.open);
        REPLIES.lock().unwrap().clear();
        let calls = TAPE.lock().unwrap().take().unwrap_or_default().into_iter().map(|(_, said)| said).collect();
        (found, calls)
    }

    #[test]
    fn a_gitlab_without_the_head_commit_still_loads_its_queue() {
        let _serial = crate::test_support::serial();
        let old = || vec![("diffHeadSha", Err(unknown("glab", "diffHeadSha", "MergeRequest"))), ("currentUser", Ok(page(NO_HEAD)))];
        let (found, calls) = queue("gitlab.old.example", old());
        let open = found.expect("the queue loads without the field");
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].head_sha, None, "which commit it stands at is unknown");
        assert_eq!(open[0].default_branch.as_deref(), Some("main"), "and everything else is as it came");
        assert!(calls.iter().any(|c| c.contains("diffHeadSha")), "it was asked for first: {calls:#?}");
        assert!(calls.iter().any(|c| c.contains("currentUser") && !c.contains("diffHeadSha") && c.contains("rootRef")), "then left out alone: {calls:#?}");

        let (found, calls) = queue("gitlab.old.example", old());
        assert_eq!(found.map(|open| open.len()), Ok(1));
        assert!(!calls.iter().any(|c| c.contains("diffHeadSha")), "{calls:#?}");
        assert_eq!(calls.len(), 4, "one call for each list: {calls:#?}");

        let (found, calls) = queue("gitlab.new.example", vec![("currentUser", Ok(page(HAS_BOTH)))]);
        assert_eq!(found.expect("a current GitLab")[0].head_sha.as_deref(), Some("abc123"));
        assert!(calls.iter().all(|c| c.contains("diffHeadSha")) && calls.len() == 4, "{calls:#?}");
    }

    #[test]
    fn a_gitlab_without_either_new_field_loads_without_both() {
        let _serial = crate::test_support::serial();
        let (found, calls) = queue(
            "gitlab.older.example",
            vec![
                ("diffHeadSha", Err(unknown("glab", "diffHeadSha", "MergeRequest"))),
                ("rootRef", Err(unknown("glab", "rootRef", "Repository"))),
                ("currentUser", Ok(page(NEITHER))),
            ],
        );
        let open = found.expect("the queue loads without either");
        assert_eq!((open[0].head_sha.as_deref(), open[0].default_branch.as_deref()), (None, None));
        assert!(calls.iter().any(|c| c.contains("currentUser") && !c.contains("diffHeadSha") && !c.contains("rootRef")), "{calls:#?}");
    }

    #[test]
    fn any_other_failure_of_the_queue_is_said_as_it_came_and_not_asked_again() {
        let _serial = crate::test_support::serial();
        for said in [unknown("glab", "detailedMergeStatus", "MergeRequest"), "glab: HTTP 500".to_string(), "glab: diffHeadSha timed out".to_string()] {
            let (found, calls) = queue("gitlab.broken.example", vec![("currentUser", Err(said.clone()))]);
            assert_eq!(found.err(), Some(said.clone()));
            assert_eq!(calls.len(), 4, "{said}: one call for each list, none again: {calls:#?}");
            assert!(calls.iter().all(|c| c.contains("diffHeadSha")), "{said}: nothing was left out: {calls:#?}");
        }
    }

    fn pull(host: &str) -> MergeRequest {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, _, _) = crate::fixtures::load();
        let mut store = Store::default();
        store.load_fixture(accounts, Default::default(), Default::default());
        let mut item = store.item_by_iid(Forge::Github, "42").expect("the fixture's pull request");
        item.host = Some(host.into());
        item
    }

    fn scripted<T>(replies: &[(&'static str, Result<&str, String>)], act: impl FnOnce() -> T) -> (T, Vec<String>) {
        *REPLIES.lock().unwrap() = replies.iter().map(|(marker, reply)| (*marker, reply.clone().map(str::to_owned))).collect();
        *TAPE.lock().unwrap() = Some(Vec::new());
        let out = act();
        REPLIES.lock().unwrap().clear();
        (out, TAPE.lock().unwrap().take().unwrap_or_default().into_iter().map(|(_, said)| said).collect())
    }

    /// GitHub Enterprise Server 3.12 and older have a review comment's `databaseId` and no
    /// `fullDatabaseId`: threads there still say whether they're resolved.
    #[test]
    fn an_older_github_still_says_which_threads_are_resolved() {
        let _serial = crate::test_support::serial();
        let item = pull("ghe.old.example");
        let line = r#"[{"id":77,"body":"Twice?","user":{"login":"mara"},"created_at":"2026-03-01T09:00:00Z","path":"src/a.rs","line":3,"side":"RIGHT","node_id":"C_77"}]"#;
        let threads =
            r#"{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[{"id":"T_1","isResolved":true,"comments":{"nodes":[{"databaseId":77}]}}]}}}}}"#;
        let replies = [
            ("fullDatabaseId", Err(unknown("gh", "fullDatabaseId", "PullRequestReviewComment"))),
            ("reviewThreads", Ok(threads)),
            ("issues/42/comments", Ok("[]")),
            ("pulls/42/comments", Ok(line)),
            ("pulls/42/reviews", Ok("[]")),
        ];
        for round in 0..2 {
            let (found, calls) = scripted(&replies, || Forge::Github.discussions(&item));
            let (found, _) = found.expect("the threads load");
            let thread = found.iter().find(|t| t.notes.iter().any(|n| n.body == "Twice?")).expect("the line's thread");
            assert_eq!((thread.node_id.as_deref(), thread.notes[0].resolved), (Some("T_1"), Some(true)), "round {round}");
            let asked = calls.iter().filter(|c| c.contains("reviewThreads")).count();
            assert_eq!(asked, if round == 0 { 2 } else { 1 }, "asked again once, then never for the missing field: {calls:#?}");
        }
    }

    /// A reply held in a pending review comes back with its number under the older name. The
    /// schema refuses the first mutation before running it, so asking again posts nothing twice.
    #[test]
    fn an_older_github_still_holds_a_reply() {
        let _serial = crate::test_support::serial();
        let item = pull("ghe.older.example");
        let thread = crate::data::models::Discussion { id: "t".into(), individual_note: false, notes: vec![], node_id: Some("T_1".into()) };
        let replies = [
            ("fullDatabaseId", Err(unknown("gh", "fullDatabaseId", "PullRequestReviewComment"))),
            ("addPullRequestReviewThreadReply", Ok(r#"{"data":{"addPullRequestReviewThreadReply":{"comment":{"id":"C_9","databaseId":9}}}}"#)),
            ("reviews(states: PENDING", Ok(r#"{"data":{"node":{"reviews":{"nodes":[{"id":"R_1"}]}}}}"#)),
        ];
        let (held, calls) = scripted(&replies, || github::draft_reply(&item, &thread, "Once is enough."));
        assert_eq!(held, Ok((9, "C_9".to_string())));
        assert_eq!(calls.iter().filter(|c| c.contains("addPullRequestReviewThreadReply")).count(), 2, "{calls:#?}");

        let item = pull("ghe.down.example");
        let replies = [("addPullRequestReviewThreadReply", Err("gh: HTTP 502".to_string())), replies[2].clone()];
        let (held, calls) = scripted(&replies, || github::draft_reply(&item, &thread, "Once is enough."));
        assert_eq!(held, Err("gh: HTTP 502".to_string()));
        assert_eq!(calls.iter().filter(|c| c.contains("addPullRequestReviewThreadReply")).count(), 1, "{calls:#?}");
    }
}

mod landing_out_of_order {
    use std::collections::BTreeMap;

    use super::finishing_a_review::scripted_on;
    use crate::app::App;
    use crate::data::forge::{Forge, QueueResult};
    use crate::data::models::{MergeRequest, Person, ReviewState, Reviewer, ReviewerKind};
    use crate::data::prefs;
    use crate::data::store::{Account, Loadable, Store, Written, description_moved};

    type Reply<'a> = (&'static str, Result<&'a str, &'a str>);

    const MINE: [(Forge, &str); 2] = [(Forge::Gitlab, "231"), (Forge::Github, "44")];
    const SAVES: [Reply; 2] = [("-X PUT", Ok("{}")), ("-X PATCH", Ok("{}"))];

    fn app(forge: Forge, iid: &str) -> (App, String) {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut app = App::default();
        crate::fixture(&mut app);
        crate::fixtures::github_extras(&mut app.store.accounts);
        let id = app.store.item_by_iid(forge, iid).expect("one of mine").id;
        (app, id)
    }

    fn store() -> (Store, MergeRequest) {
        let (app, id) = app(Forge::Gitlab, "231");
        let item = app.store.item(&id).unwrap().clone();
        (app.store, item)
    }

    fn there(accounts: &mut BTreeMap<Forge, Account>, id: &str, change: impl Fn(&mut MergeRequest)) {
        for account in accounts.values_mut() {
            account.open.iter_mut().chain(&mut account.done).chain(&mut account.mine).filter(|m| m.id == id).for_each(&change);
        }
    }

    fn queue(accounts: &BTreeMap<Forge, Account>) -> Vec<(Forge, Result<QueueResult, String>)> {
        let result = |a: &Account| QueueResult {
            setting: a.setting.clone(),
            me: a.me.clone().unwrap(),
            open: a.open.clone(),
            done: a.done.clone(),
            mine: a.mine.clone(),
            mine_error: None,
        };
        accounts.iter().map(|(f, a)| (*f, Ok(result(a)))).collect()
    }

    fn settle(store: &mut Store) {
        for _ in 0..400 {
            store.poll(0.0);
            if store.busy.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the edit never landed");
    }

    fn retitle(store: &mut Store, item: &MergeRequest, title: &str) {
        let from = Written { title: item.title.clone(), description: item.description.clone() };
        store.edit_request(item, &from, title, &item.description);
    }

    fn title(store: &Store, id: &str) -> String {
        store.item(id).unwrap().title.clone()
    }

    fn asked(store: &Store, id: &str) -> Vec<String> {
        store.item(id).unwrap().reviewers.iter().map(|r| r.person.username.clone()).collect()
    }

    fn saves(calls: &[String]) -> Vec<&String> {
        calls.iter().filter(|c| c.contains("-X PUT") || c.contains("-X PATCH")).collect()
    }

    fn save(app: &mut App, replies: &[Reply]) -> Vec<String> {
        let calls = scripted_on(app, |app| &mut app.store, replies, |app| app.save_request_edit());
        app.settle_posts();
        calls
    }

    #[test]
    fn saving_a_title_leaves_a_description_changed_there_meanwhile() {
        let _serial = crate::test_support::serial();
        for (forge, iid) in MINE {
            let (mut app, id) = app(forge, iid);
            app.edit_request(&id);
            there(&mut app.store.accounts, &id, |m| m.description = "Theirs, written since.".into());
            app.request_edit.as_mut().unwrap().title = rune::TextEdit::new("A better title");
            let calls = save(&mut app, &SAVES);
            let sent = saves(&calls);
            assert_eq!(sent.len(), 1, "{forge:?}: {calls:#?}");
            assert!(sent[0].contains("A better title"));
            assert!(!sent[0].contains(r#""description":"#) && !sent[0].contains(r#""body":"#), "{forge:?} was sent the old description: {}", sent[0]);
            assert_eq!(app.store.item(&id).unwrap().description, "Theirs, written since.");
            assert!(app.request_edit.is_none(), "the editor closes");
        }
    }

    #[test]
    fn a_description_changed_there_meanwhile_isnt_overwritten_unasked() {
        let _serial = crate::test_support::serial();
        for (forge, iid) in MINE {
            let (mut app, id) = app(forge, iid);
            app.edit_request(&id);
            app.request_edit.as_mut().unwrap().description = rune::TextEdit::new("Mine.");
            let calls = save(&mut app, &[SAVES[0], SAVES[1], ("", Ok(r#"{"description":"Theirs.","body":"Theirs."}"#))]);
            assert!(saves(&calls).is_empty(), "{forge:?}: {calls:#?}");
            assert_eq!(app.store.toast, Some(description_moved(forge)));
            let edit = app.editing_request(&id).expect("the editor is open again");
            assert_eq!(edit.description.text, "Mine.", "with what I wrote");

            let calls = save(&mut app, &[SAVES[0], SAVES[1], ("", Ok(r#"{"description":"Theirs again.","body":"Theirs again."}"#))]);
            assert!(saves(&calls).is_empty(), "{forge:?}: {calls:#?}");
            let calls = save(&mut app, &[SAVES[0], SAVES[1], ("", Ok(r#"{"description":"Theirs again.","body":"Theirs again."}"#))]);
            assert_eq!(saves(&calls).len(), 1, "{forge:?}: {calls:#?}");
            assert!(saves(&calls)[0].contains("Mine."));
            assert!(app.request_edit.is_none());
        }
    }

    #[test]
    fn a_description_nobody_else_changed_saves_at_once() {
        let _serial = crate::test_support::serial();
        for (forge, iid) in MINE {
            let (mut app, id) = app(forge, iid);
            there(&mut app.store.accounts, &id, |m| m.description = "One.\nTwo.".into());
            app.edit_request(&id);
            there(&mut app.store.accounts, &id, |m| m.title = "Theirs".into());
            app.request_edit.as_mut().unwrap().description = rune::TextEdit::new("Mine.");
            let calls = save(&mut app, &[SAVES[0], SAVES[1], ("", Ok(r#"{"description":"One.\r\nTwo.","body":"One.\r\nTwo."}"#))]);
            assert_eq!(saves(&calls).len(), 1, "{forge:?}: {calls:#?}");
            assert!(!saves(&calls)[0].contains(r#""title":"#), "{}", saves(&calls)[0]);
            assert!(app.request_edit.is_none());
        }
    }

    /// A request's description as GitLab 19.7 says it, with the version a save can name.
    const READ: &str = "merge_requests/231";
    const REST: Reply = ("merge_requests/231/", Err("not now"));
    const STALE: Reply = ("-X PUT", Err("glab: 409 Conflict: Resource lock (HTTP 409)"));

    #[test]
    fn a_description_saved_there_between_my_read_and_my_save_isnt_overwritten() {
        let _serial = crate::test_support::serial();
        let (mut app, id) = app(Forge::Gitlab, "231");
        there(&mut app.store.accounts, &id, |m| m.description = "Before.".into());
        app.edit_request(&id);
        app.request_edit.as_mut().unwrap().description = rune::TextEdit::new("Mine.");
        let read = (READ, Ok(r#"{"description":"Before.","lock_version":7}"#));
        let again = (READ, Ok(r#"{"description":"Theirs.","lock_version":8}"#));
        let calls = save(&mut app, &[REST, STALE, read, again]);
        assert_eq!(saves(&calls).len(), 1, "sent once, and refused: {calls:#?}");
        assert!(saves(&calls)[0].contains(r#""lock_version":7"#), "{}", saves(&calls)[0]);
        assert_eq!(app.store.toast, Some(description_moved(Forge::Gitlab)));
        assert_eq!(app.editing_request(&id).expect("the editor is open again").description.text, "Mine.");

        let calls = save(&mut app, &[REST, SAVES[0], again]);
        assert_eq!(saves(&calls).len(), 1, "{calls:#?}");
        assert!(saves(&calls)[0].contains(r#""lock_version":8"#), "{}", saves(&calls)[0]);
        assert!(app.request_edit.is_none());
    }

    #[test]
    fn a_title_saved_there_between_my_read_and_my_save_doesnt_stop_a_description() {
        let _serial = crate::test_support::serial();
        let (mut app, id) = app(Forge::Gitlab, "231");
        there(&mut app.store.accounts, &id, |m| m.description = "Before.".into());
        app.edit_request(&id);
        app.request_edit.as_mut().unwrap().description = rune::TextEdit::new("Mine.");
        // The version counts titles too: the description is as I read it.
        let read = (READ, Ok(r#"{"description":"Before.","lock_version":7}"#));
        let again = (READ, Ok(r#"{"description":"Before.","lock_version":8}"#));
        let calls = save(&mut app, &[REST, STALE, SAVES[0], read, again]);
        let sent = saves(&calls);
        assert_eq!(sent.len(), 2, "{calls:#?}");
        assert!(sent[1].contains(r#""lock_version":8"#) && sent[1].contains("Mine."), "{}", sent[1]);
        assert!(app.request_edit.is_none());
    }

    #[test]
    fn a_host_that_counts_no_versions_is_sent_none() {
        let _serial = crate::test_support::serial();
        for (forge, iid) in MINE {
            let (mut app, id) = app(forge, iid);
            there(&mut app.store.accounts, &id, |m| m.description = "Before.".into());
            app.edit_request(&id);
            app.request_edit.as_mut().unwrap().description = rune::TextEdit::new("Mine.");
            let calls = save(&mut app, &[SAVES[0], SAVES[1], ("", Ok(r#"{"description":"Before.","body":"Before."}"#))]);
            assert_eq!(saves(&calls).len(), 1, "{forge:?}: {calls:#?}");
            assert!(!saves(&calls)[0].contains("lock_version"), "{}", saves(&calls)[0]);
            assert!(app.request_edit.is_none());
        }
    }

    #[test]
    fn a_description_isnt_sent_when_the_forge_cant_say_what_it_has() {
        let _serial = crate::test_support::serial();
        let (mut app, id) = app(Forge::Gitlab, "231");
        app.edit_request(&id);
        app.request_edit.as_mut().unwrap().description = rune::TextEdit::new("Mine.");
        let calls = save(&mut app, &[SAVES[0], ("", Err("offline"))]);
        assert!(saves(&calls).is_empty(), "{calls:#?}");
        assert_eq!(app.store.toast.as_deref(), Some("offline"));
        assert_eq!(app.editing_request(&id).unwrap().description.text, "Mine.");
    }

    #[test]
    fn a_saved_title_stands_over_lists_read_before_it() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let before = store.accounts.clone();
        let stale = store.start_refresh();
        store.answer = Some(Ok(()));
        retitle(&mut store, &item, "Mine");
        settle(&mut store);
        store.land_queue(stale, queue(&before));
        assert_eq!(title(&store, &item.id), "Mine");
        let fresh = store.start_refresh();
        store.land_queue(fresh, queue(&before));
        assert_eq!(title(&store, &item.id), item.title);
    }

    #[test]
    fn a_title_being_saved_stands_over_lists_read_before_it() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let before = store.accounts.clone();
        let stale = store.start_refresh();
        store.answer = Some(Ok(()));
        retitle(&mut store, &item, "Mine");
        store.land_queue(stale, queue(&before));
        assert_eq!(title(&store, &item.id), "Mine", "while it's on its way");
        settle(&mut store);
        assert_eq!(title(&store, &item.id), "Mine", "and once it's saved");
    }

    #[test]
    fn a_closed_request_stays_closed_over_lists_read_before_it() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let before = store.accounts.clone();
        let stale = store.start_refresh();
        store.answer = Some(Ok(()));
        store.set_open(&item, false);
        settle(&mut store);
        store.land_queue(stale, queue(&before));
        assert!(!store.item(&item.id).unwrap().is_open());
    }

    #[test]
    fn the_second_of_two_people_asked_in_a_row_stays_asked() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        store.answer = Some(Ok(()));
        store.add_reviewer(&item, &Person::new("zed", "Zed Zhao"));
        settle(&mut store);
        let before = store.accounts.clone();
        let stale = store.start_refresh();
        let now = store.item(&item.id).unwrap().clone();
        store.answer = Some(Ok(()));
        store.add_reviewer(&now, &Person::new("ivy", "Ivy Ito"));
        settle(&mut store);
        store.land_queue(stale, queue(&before));
        let names = asked(&store, &item.id);
        for who in ["zed", "ivy"] {
            assert_eq!(names.iter().filter(|n| *n == who).count(), 1, "{who} is asked, once: {names:?}");
        }
    }

    #[test]
    fn threads_left_loading_before_a_refresh_load_again_when_next_opened() {
        let _serial = crate::test_support::serial();
        let (mut app, _) = app(Forge::Gitlab, "231");
        let first = app.store.item_by_iid(Forge::Gitlab, "214").unwrap();
        let other = app.store.item_by_iid(Forge::Github, "42").unwrap();
        app.store.select(None);
        app.store.discussions.remove(&first.id);
        let old: [Reply; 1] = [("/discussions", Ok("[]"))];
        scripted_on(
            &mut app,
            |app| &mut app.store,
            &old,
            |app| {
                app.store.select(Some(first.id.clone()));
                app.store.select(Some(other.id.clone()));
                let lists = queue(&app.store.accounts);
                let fetch = app.store.start_refresh();
                app.store.land_queue(fetch, lists);
            },
        );
        assert!(!matches!(app.store.discussions.get(&first.id), Some(Loadable::Loaded(_))), "read before the refresh, and shown after it");
        let calls = scripted_on(&mut app, |app| &mut app.store, &old, |app| app.store.select(Some(first.id.clone())));
        assert!(calls.iter().any(|c| c.contains("merge_requests/214/discussions")), "its threads are read again: {calls:#?}");
    }

    #[test]
    fn a_refused_title_goes_back_to_what_the_forge_last_said() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let mut lists = store.accounts.clone();
        there(&mut lists, &item.id, |m| m.title = "Theirs".into());
        let fetch = store.start_refresh();
        store.answer = Some(Err("no".into()));
        retitle(&mut store, &item, "Mine");
        store.land_queue(fetch, queue(&lists));
        settle(&mut store);
        assert_eq!(title(&store, &item.id), "Theirs");
        let next = store.start_refresh();
        store.land_queue(next, queue(&lists));
        assert_eq!(title(&store, &item.id), "Theirs", "and nothing of mine is left to come back");
    }

    #[test]
    fn a_refused_ask_leaves_someone_a_refresh_found_already_asked() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = store();
        let zed = Reviewer { person: Person::new("zed", "Zed Zhao"), state: ReviewState::Approved, approved: true, kind: ReviewerKind::Person };
        let mut lists = store.accounts.clone();
        there(&mut lists, &item.id, |m| m.reviewers.push(zed.clone()));
        let fetch = store.start_refresh();
        store.answer = Some(Err("no".into()));
        store.add_reviewer(&item, &zed.person);
        store.land_queue(fetch, queue(&lists));
        settle(&mut store);
        let found: Vec<bool> = store.item(&item.id).unwrap().reviewers.iter().filter(|r| r.person.username == "zed").map(|r| r.approved).collect();
        assert_eq!(found, [true], "as the forge has them");
    }
}

mod each_forge {
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use chrono::{Duration, Utc};

    use crate::data::forge::{Forge, QueueResult};
    use crate::data::inbox::Kind;
    use crate::data::models::{Job, JobLog, LOG_LINES, MergeRequest, PipelineStatus, ReviewState};
    use crate::data::prefs;
    use crate::data::store::{Account, Effects, Loadable, Msg, QueueMode, Store};

    fn accounts() -> BTreeMap<Forge, Account> {
        let (mut accounts, _, _) = crate::fixtures::load();
        crate::fixtures::github_extras(&mut accounts);
        accounts
    }

    fn result(account: &Account) -> Result<QueueResult, String> {
        Ok(QueueResult {
            setting: account.setting.clone(),
            me: account.me.clone().unwrap(),
            open: account.open.clone(),
            done: account.done.clone(),
            mine: account.mine.clone(),
            mine_error: account.mine_error.clone(),
        })
    }

    fn fresh(p: prefs::Prefs) -> Store {
        prefs::set_ephemeral(Some(p));
        let mut store = Store::default();
        store.bg.inert = true;
        store
    }

    fn store() -> Store {
        fresh(prefs::Prefs::default())
    }

    fn land(store: &mut Store, fetch: u64, forge: Forge, result: Result<QueueResult, String>) -> Effects {
        store.bg.send(Msg::Queue(fetch, forge, result));
        store.poll(0.0).1
    }

    fn start(store: &mut Store) -> (u64, u64) {
        store.refresh();
        (store.fetch_of(Forge::Gitlab).unwrap(), store.fetch_of(Forge::Github).unwrap())
    }

    fn finished_job(name: &str) -> Job {
        Job {
            id: 1,
            name: name.into(),
            stage: "test".into(),
            status: PipelineStatus::Success,
            web_url: "https://example.test/job/1".into(),
            started_at: None,
            finished_at: None,
            allow_failure: false,
            retryable: false,
            has_log: true,
            project: None,
        }
    }

    fn deliver_jobs(store: &mut Store, id: &str, request: u64, jobs: Vec<Job>) {
        store.bg.send(Msg::Jobs { id: id.to_string(), request, result: Ok(jobs) });
        store.poll(0.0);
    }

    fn settle_details(store: &mut Store, id: &str) {
        let diffs = store.request_of("diffs", id);
        let threads = store.request_of("threads", id);
        assert!(diffs > 0 && threads > 0, "{id} has details on their way");
        store.bg.send(Msg::Diffs { id: id.to_string(), request: diffs, result: Ok((Vec::new(), None)) });
        store.bg.send(Msg::Threads { id: id.to_string(), request: threads, result: Ok((Vec::new(), false)) });
        store.poll(0.0);
    }

    fn notified(effects: &Effects) -> Vec<String> {
        effects.notify.iter().map(|notice| notice.request.clone()).collect()
    }

    #[test]
    fn github_landing_first_shows_its_list_and_keeps_the_selection_when_gitlab_lands() {
        let _serial = crate::test_support::serial();
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        let mut store = fresh(p);
        let lists = accounts();
        let (gl, gh) = start(&mut store);
        assert!(store.is_loading);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        let github_ids: Vec<String> = lists[&Forge::Github].open.iter().map(|m| m.id.clone()).collect();
        assert!(store.items(QueueMode::ToReview).iter().any(|m| github_ids.contains(&m.id)), "GitHub's list shows");
        let selected = store.selected_id.clone().expect("a GitHub request is selected");
        assert!(github_ids.contains(&selected));
        assert!(store.is_loading, "GitLab is still on its way");
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert!(store.accounts.contains_key(&Forge::Github) && store.accounts.contains_key(&Forge::Gitlab), "both are there");
        assert_eq!(store.selected_id.as_deref(), Some(selected.as_str()), "the selection stays");
        assert!(!store.is_loading);
    }

    #[test]
    fn a_failing_forge_leaves_the_landed_one_and_its_selection_alone() {
        let _serial = crate::test_support::serial();
        for (first, second) in [(Forge::Github, Forge::Gitlab), (Forge::Gitlab, Forge::Github)] {
            let mut p = prefs::Prefs::default();
            p.all_accounts = true;
            let mut store = fresh(p);
            let lists = accounts();
            let (gl, gh) = start(&mut store);
            let fetch = |f| if f == Forge::Gitlab { gl } else { gh };
            land(&mut store, fetch(first), first, result(&lists[&first]));
            let selected = store.selected_id.clone().expect("selected");
            let items = store.every_id();
            land(&mut store, fetch(second), second, Err("offline".into()));
            assert_eq!(store.selected_id.as_deref(), Some(selected.as_str()), "{first:?} selection stays");
            assert_eq!(store.every_id(), items, "{first:?} list stays");
            assert_eq!(store.accounts[&second].error.as_deref(), Some("offline"), "{second:?} has the error");
            assert!(!store.is_loading);
        }
    }

    #[test]
    fn the_slow_forges_tabs_survive_the_other_landing_and_unknown_tabs_go() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let lists = accounts();
        let slow = &lists[&Forge::Gitlab];
        let gone = crate::fixtures::request_id(Forge::Gitlab, "fieldnotes/ledger", "999");
        let tabs = vec![slow.open[0].id.clone(), slow.mine[0].id.clone(), gone.clone()];
        store.tabs = tabs.clone();
        let (gl, gh) = start(&mut store);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        assert_eq!(store.tabs, tabs, "the slow forge's tabs wait for it");
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert!(tabs[..2].iter().all(|t| store.tabs.contains(t)), "its tabs stay: {:?}", store.tabs);
        assert!(!store.tabs.contains(&gone), "a tab in no list goes: {:?}", store.tabs);
    }

    #[test]
    fn a_first_load_is_silent_and_a_new_waiting_request_notifies_once() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let lists = accounts();
        let (gl, gh) = start(&mut store);
        let first_github = land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        assert!(first_github.notify.is_empty(), "first GitHub look is no news");
        let first_gitlab = land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert!(first_gitlab.notify.is_empty(), "first GitLab look is no news");

        let mut later = lists.clone();
        let gitlab = later.get_mut(&Forge::Gitlab).unwrap();
        let mut extra = gitlab.open[0].clone();
        let now = Utc::now();
        extra.id = crate::fixtures::request_id(Forge::Gitlab, "fieldnotes/ledger", "999");
        extra.iid = "999".into();
        extra.title = "A new request waiting on me".into();
        extra.my_state = ReviewState::Unreviewed;
        extra.requested_at = now;
        extra.first_requested_at = now;
        extra.requested_at_is_guess = false;
        gitlab.open.push(extra);

        let (gl, gh) = start(&mut store);
        let github = land(&mut store, gh, Forge::Github, result(&later[&Forge::Github]));
        let gitlab = land(&mut store, gl, Forge::Gitlab, result(&later[&Forge::Gitlab]));
        assert_eq!(github.notify.len() + gitlab.notify.len(), 1, "one notice over both landings: {:?} {:?}", github.notify, gitlab.notify);
        assert_eq!(gitlab.notify.len(), 1, "it came with GitLab's landing");

        let (gl, gh) = start(&mut store);
        let github = land(&mut store, gh, Forge::Github, result(&later[&Forge::Github]));
        let gitlab = land(&mut store, gl, Forge::Gitlab, result(&later[&Forge::Gitlab]));
        assert!(github.notify.is_empty() && gitlab.notify.is_empty(), "the same lists again is no news");
    }

    #[test]
    fn refreshing_during_a_hang_asks_the_healthy_forge_again_and_queues_the_other() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let lists = accounts();
        let (gl, gh) = start(&mut store);
        assert_eq!(gl, gh);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl));
        store.refresh();
        let gh2 = store.fetch_of(Forge::Github).expect("GitHub is asked again");
        assert_ne!(gh2, gh, "a new fetch number");
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl), "GitLab keeps its number");
        assert!(store.refresh_queued(), "GitLab is asked again once it lands");
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        let gl2 = store.fetch_of(Forge::Gitlab).expect("GitLab is asked again after landing");
        assert_ne!(gl2, gl);
        assert!(!store.refresh_queued());

        let mut store = fresh(prefs::Prefs::default());
        let (gl, gh) = start(&mut store);
        store.refresh_auto();
        assert_eq!((store.fetch_of(Forge::Gitlab), store.fetch_of(Forge::Github)), (Some(gl), Some(gh)), "both in flight: auto starts nothing");
        assert!(!store.refresh_queued());
    }

    #[test]
    fn an_older_fetch_landing_after_a_newer_one_changes_nothing() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let lists = accounts();
        let (gl, _) = start(&mut store);
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        store.refresh();
        let newer = store.fetch_of(Forge::Gitlab).expect("a newer GitLab fetch");
        assert_ne!(newer, gl);
        let before = store.accounts[&Forge::Gitlab].open.clone();
        let selected = store.selected_id.clone();
        let mut changed = lists[&Forge::Gitlab].clone();
        changed.open.clear();
        let effects = land(&mut store, gl, Forge::Gitlab, result(&changed));
        assert!(effects.badge.is_none() && effects.notify.is_empty(), "the older landing has no effects");
        assert_eq!(store.accounts[&Forge::Gitlab].open, before, "an older success changes nothing");
        assert_eq!(store.selected_id, selected);
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(newer));
        land(&mut store, gl, Forge::Gitlab, Err("older failure".into()));
        assert_eq!(store.accounts[&Forge::Gitlab].error, None, "an older failure changes nothing");
        assert_eq!(store.accounts[&Forge::Gitlab].open, before);
    }

    #[test]
    fn a_forge_switched_off_while_fetching_leaves_nothing_when_it_lands() {
        let _serial = crate::test_support::serial();
        let mut store = store();
        let lists = accounts();
        let (gl, _) = start(&mut store);
        prefs::update(|p| p.gitlab_enabled = false);
        store.refresh();
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert!(!store.accounts.contains_key(&Forge::Gitlab), "no account for a forge switched off");
        assert_eq!(store.fetch_of(Forge::Gitlab), None, "nothing in flight for it");
        assert!(store.fetch_of(Forge::Github).is_some(), "GitHub is still fetching");
    }

    #[test]
    fn last_seen_for_gitlab_survives_github_landing_first() {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let gitlab_id = lists[&Forge::Gitlab].open[0].id.clone();
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        p.last_seen.insert(gitlab_id.clone(), 1.0);
        let mut store = fresh(p);
        let (_, gh) = start(&mut store);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        assert!(store.last_seen.contains_key(&gitlab_id), "GitHub landing first doesn't forget GitLab's seen marks");
        assert!(store.selected_id.is_some(), "it selected a GitHub request and marked it seen");
    }

    #[test]
    fn gitlab_landing_keeps_github_details_and_the_request_fetched_ahead() {
        let _serial = crate::test_support::serial();
        let mut p = prefs::Prefs::default();
        p.active_forge = Forge::Github;
        let mut store = fresh(p);
        let lists = accounts();
        let (gl, gh) = start(&mut store);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        let selected = store.selected_id.clone().expect("selected");
        let (diffs_request, threads_request) = (store.request_of("diffs", &selected), store.request_of("threads", &selected));
        assert!(diffs_request > 0 && threads_request > 0, "its details are on their way");
        store.bg.send(Msg::Diffs { id: selected.clone(), request: diffs_request, result: Ok((vec![], None)) });
        store.bg.send(Msg::Threads { id: selected.clone(), request: threads_request, result: Ok((vec![], false)) });
        store.poll(0.0);
        let ahead: Vec<String> = store.fetched_ahead.keys().cloned().collect();
        assert_eq!(ahead.len(), 1, "one GitHub request is fetched ahead: {ahead:?}");
        let kept = [selected.clone(), ahead[0].clone()];
        let requests: Vec<(u64, u64)> = kept.iter().map(|id| (store.request_of("diffs", id), store.request_of("threads", id))).collect();
        assert!(requests.iter().all(|(diffs, threads)| *diffs > 0 && *threads > 0));

        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert_eq!(store.fetched_ahead.keys().cloned().collect::<Vec<_>>(), ahead, "fetched ahead stays");
        for (id, before) in kept.iter().zip(&requests) {
            assert_eq!((store.request_of("diffs", id), store.request_of("threads", id)), *before, "no new load starts for {id}");
            assert!(store.diffs.contains_key(id) && store.discussions.contains_key(id), "{id} is kept");
        }
        assert!(matches!(store.diffs.get(&selected), Some(Loadable::Loaded(_))), "the loaded details are kept");
    }

    #[test]
    fn review_forges_github_first_fetches_a_neighbour_ahead_and_refresh_reloads_it_once() {
        let _serial = crate::test_support::serial();
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        p.active_forge = Forge::Gitlab;
        let mut store = fresh(p);
        let lists = accounts();
        let (gl, gh) = start(&mut store);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        let selected = store.selected_id.clone().expect("a GitHub request is selected");
        assert_eq!(store.item(&selected).map(|m| m.forge), Some(Forge::Github));
        settle_details(&mut store, &selected);
        let ahead: Vec<String> = store.fetched_ahead.keys().cloned().collect();
        assert_eq!(ahead.len(), 1, "one GitHub neighbour is fetched ahead: {ahead:?}");
        let neighbour = ahead[0].clone();
        assert_eq!(store.item(&neighbour).map(|m| m.forge), Some(Forge::Github));
        let numbers = |store: &Store, id: &str| (store.request_of("diffs", id), store.request_of("threads", id));
        let before = numbers(&store, &neighbour);
        assert!(before.0 > 0 && before.1 > 0);
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl), "GitLab has not responded");
        settle_details(&mut store, &neighbour);

        store.refresh();
        let gh2 = store.fetch_of(Forge::Github).expect("GitHub is asked again");
        assert_ne!(gh2, gh, "a new GitHub fetch number");
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl), "GitLab keeps its blocked fetch");
        land(&mut store, gh2, Forge::Github, result(&lists[&Forge::Github]));
        assert_eq!(store.selected_id.as_deref(), Some(selected.as_str()));
        settle_details(&mut store, &selected);
        let after = numbers(&store, &neighbour);
        assert!(after.0 > before.0 && after.1 > before.1, "the same neighbour is requested again: {before:?} -> {after:?}");
        assert!(store.fetched_ahead.contains_key(&neighbour), "the same neighbour is fetched ahead again");
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl), "GitLab still has not responded");

        let selected_before = numbers(&store, &selected);
        land(&mut store, gl, Forge::Gitlab, Err("GitLab connection dropped".into()));
        assert_eq!(numbers(&store, &neighbour), after, "a late GitLab failure does not reload GitHub's neighbour");
        assert_eq!(numbers(&store, &selected), selected_before, "a late GitLab failure does not reload the selected GitHub request");
    }

    #[test]
    fn review_forges_ahead_budget_holds_while_the_selection_stays_and_resets_when_it_changes() {
        let _serial = crate::test_support::serial();
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        let mut store = fresh(p);
        let mut lists = accounts();
        let base = Utc::now() - Duration::hours(12);
        let waiting = |m: &mut MergeRequest, at: chrono::DateTime<Utc>| {
            m.my_state = ReviewState::Unreviewed;
            m.draft = false;
            m.pushed_since_review = None;
            m.my_review_at = None;
            m.requested_at = at;
            m.first_requested_at = at;
            m.requested_at_is_guess = false;
        };

        let gitlab = lists.get_mut(&Forge::Gitlab).unwrap();
        gitlab.open.truncate(2);
        let (a, b) = (gitlab.open[0].id.clone(), gitlab.open[1].id.clone());
        waiting(&mut gitlab.open[0], base);
        waiting(&mut gitlab.open[1], base - Duration::hours(3));

        let github = lists.get_mut(&Forge::Github).unwrap();
        github.open.truncate(3);
        let (below, further) = (github.open[1].id.clone(), github.open[2].id.clone());
        waiting(&mut github.open[0], base + Duration::hours(1));
        waiting(&mut github.open[1], base - Duration::hours(1));
        waiting(&mut github.open[2], base - Duration::hours(2));

        let (gl, gh) = start(&mut store);
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert_eq!(store.selected_id.as_deref(), Some(a.as_str()), "A is selected first");
        settle_details(&mut store, &a);
        assert_eq!(store.fetched_ahead.keys().cloned().collect::<Vec<_>>(), vec![b.clone()], "B is fetched ahead");
        settle_details(&mut store, &b);

        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        assert_eq!(store.selected_id.as_deref(), Some(a.as_str()), "the selection stays on A");
        let loading: Vec<String> = store
            .fetched_ahead
            .keys()
            .filter(|id| matches!(store.diffs.get(*id), Some(Loadable::Loading)) || matches!(store.discussions.get(*id), Some(Loadable::Loading)))
            .cloned()
            .collect();
        for id in loading {
            settle_details(&mut store, &id);
        }
        let neighbours: Vec<String> =
            store.every_id().into_iter().filter(|id| id != &a && (store.request_of("diffs", id) > 0 || store.request_of("threads", id) > 0)).collect();
        assert!(neighbours.len() <= 2, "at most two neighbours are requested while A stays selected: {neighbours:?}");
        assert_eq!(store.request_of("diffs", &further), 0, "the further request is not fetched ahead while A stays selected");

        store.select(Some(below.clone()));
        if !matches!(store.diffs.get(&below), Some(Loadable::Loaded(_))) {
            settle_details(&mut store, &below);
        }
        assert!(store.request_of("diffs", &further) > 0, "changing selection resets the budget and fetches a new neighbour");
        assert!(store.request_of("threads", &further) > 0, "its threads too");
    }

    #[test]
    fn a_stack_walk_waits_for_its_own_forges_fetch_not_the_others() {
        let _serial = crate::test_support::serial();
        let (mut accounts, diffs, threads) = crate::fixtures::load();
        crate::fixtures::github_extras(&mut accounts);
        crate::test_support::with_heads(&mut accounts);
        let bottom = |forge: Forge| -> MergeRequest {
            let iid = if forge == Forge::Gitlab { "240" } else { "44" };
            accounts[&forge].mine.iter().find(|m| m.iid == iid).unwrap().clone()
        };
        for forge in Forge::ALL {
            let other = if forge == Forge::Gitlab { Forge::Github } else { Forge::Gitlab };
            for own_first in [true, false] {
                prefs::set_ephemeral(Some(prefs::Prefs::default()));
                let mut store = Store::default();
                store.load_fixture(accounts.clone(), diffs.clone(), threads.clone());
                crate::test_support::read_at_their_heads(&mut store);
                store.offline = false;
                store.bg.inert = true;
                store.refresh();
                let fetch = |f: Forge| store.fetch_of(f).unwrap();
                let (own, other_fetch) = (fetch(forge), fetch(other));
                store.merge_stack(&bottom(forge));
                assert!(store.walking() && store.busy.is_none(), "{forge:?}: the walk waits while its forge fetches");
                if own_first {
                    land(&mut store, own, forge, result(&accounts[&forge]));
                    assert!(store.busy.is_some(), "{forge:?}: it moves on its own forge's fetch even while the other is in flight");
                } else {
                    land(&mut store, other_fetch, other, result(&accounts[&other]));
                    assert!(store.walking() && store.busy.is_none(), "{forge:?}: the other forge landing doesn't wake its walk");
                    land(&mut store, own, forge, result(&accounts[&forge]));
                    assert!(store.busy.is_some(), "{forge:?}: its own landing wakes it");
                }
            }
        }
    }

    #[test]
    fn github_requests_keep_their_jobs_through_gitlab_landing_and_lose_them_when_github_lands() {
        let _serial = crate::test_support::serial();
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        let mut store = fresh(p);
        let lists = accounts();
        let (gl, gh) = start(&mut store);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        let selected = store.selected_id.clone().expect("a GitHub request is selected");
        assert_eq!(store.item(&selected).map(|m| m.forge), Some(Forge::Github));
        store.jobs.insert(selected.clone(), Loadable::Loading);
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert!(matches!(store.jobs.get(&selected), Some(Loadable::Loading)), "GitLab landing keeps GitHub's jobs entry");
        let (_, gh) = start(&mut store);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        assert!(!store.jobs.contains_key(&selected), "GitHub landing drops it");
    }

    #[test]
    fn a_github_request_vanishing_makes_github_landing_select_and_load_a_gitlab_request() {
        let _serial = crate::test_support::serial();
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        let mut store = fresh(p);
        let lists = accounts();
        let (gl, gh) = start(&mut store);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        let github_id = lists[&Forge::Github].open[0].id.clone();
        store.select(Some(github_id));
        assert_eq!(store.selected().map(|m| m.forge), Some(Forge::Github));

        let (gl, gh) = start(&mut store);
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        let empty = Account { me: lists[&Forge::Github].me.clone(), ..Default::default() };
        land(&mut store, gh, Forge::Github, result(&empty));
        let selected = store.selected().cloned().expect("a GitLab request gets selected");
        assert_eq!(selected.forge, Forge::Gitlab);
        assert!(store.diffs.contains_key(&selected.id), "its diffs are asked for");
        assert!(store.discussions.contains_key(&selected.id), "its threads are asked for");
    }

    #[test]
    fn only_github_enabled_fetches_github_alone_and_can_refresh_follows_its_fetch() {
        let _serial = crate::test_support::serial();
        let mut p = prefs::Prefs::default();
        p.gitlab_enabled = false;
        let mut store = fresh(p);
        let lists = accounts();
        assert!(store.can_refresh(), "it can refresh before it begins");
        store.refresh();
        let gh = store.fetch_of(Forge::Github).expect("GitHub is fetched");
        assert_eq!(store.fetch_of(Forge::Gitlab), None, "GitLab is not fetched");
        assert!(!store.can_refresh(), "it cannot refresh while GitHub is in flight");
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        assert!(!store.is_loading);
        assert!(store.can_refresh(), "it can refresh again after GitHub lands");
    }

    #[test]
    fn review_forges_turning_gitlab_off_during_its_fetch_lets_github_finish() {
        let _serial = crate::test_support::serial();
        let mut store = fresh(prefs::Prefs::default());
        let lists = accounts();
        let (gl, gh) = start(&mut store);
        assert_eq!(gl, gh);

        prefs::update(|p| p.gitlab_enabled = false);
        store.refresh();
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl), "the old GitLab fetch is still outstanding");
        assert_eq!(store.fetch_of(Forge::Github), Some(gh), "GitHub keeps its in-flight fetch");
        assert!(store.refresh_queued(), "GitHub is queued to refresh when it lands");

        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        let gh2 = store.fetch_of(Forge::Github).expect("the queued GitHub refresh starts once its fetch lands");
        assert_ne!(gh2, gh);
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl), "GitLab is still outstanding");
        land(&mut store, gh2, Forge::Github, result(&lists[&Forge::Github]));

        assert!(!store.is_loading, "the enabled forge is done; the disabled forge no longer counts as loading");
        assert!(store.can_refresh(), "Refresh is available once the enabled forge is done");
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl), "GitLab's old fetch is still outstanding");
        assert!(!store.accounts.contains_key(&Forge::Gitlab), "the disabled forge has no account");
        assert!(store.accounts.contains_key(&Forge::Github));
    }

    #[test]
    fn review_forges_turning_every_forge_off_during_their_fetches_settles_loading() {
        let _serial = crate::test_support::serial();
        let mut store = fresh(prefs::Prefs::default());
        let lists = accounts();
        let (gl, gh) = start(&mut store);
        assert_eq!(gl, gh);

        prefs::update(|p| {
            p.gitlab_enabled = false;
            p.github_enabled = false;
        });
        store.refresh();
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl), "GitLab's old fetch is still outstanding");
        assert_eq!(store.fetch_of(Forge::Github), Some(gh), "GitHub's old fetch is still outstanding");
        assert!(!store.is_loading, "no enabled forge is being waited on");
        assert!(store.can_refresh(), "with nothing enabled, old fetches do not block Refresh");
        assert!(store.accounts.is_empty());

        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        assert!(!store.is_loading);
        assert!(store.can_refresh());
        assert!(store.accounts.is_empty(), "a result for a disabled forge is not kept");
    }

    #[test]
    fn review_forges_off_then_on_before_gitlab_returns_discards_its_stale_result() {
        let _serial = crate::test_support::serial();
        let mut store = fresh(prefs::Prefs::default());
        let lists = accounts();
        let (gl, gh) = start(&mut store);

        prefs::update(|p| p.gitlab_enabled = false);
        store.refresh();
        prefs::update(|p| p.gitlab_enabled = true);
        store.refresh();
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl), "no second GitLab fetch overlaps the stale one");
        assert_eq!(store.fetch_of(Forge::Github), Some(gh), "no second GitHub fetch overlaps the stale one");

        let mut stale = lists[&Forge::Gitlab].clone();
        stale.open[0].title = "STALE GitLab data that must be discarded".into();
        let effects = land(&mut store, gl, Forge::Gitlab, result(&stale));
        assert!(effects.badge.is_none(), "a stale landing has no effects");
        assert!(effects.notify.is_empty(), "a stale landing has no notices");
        assert!(!store.accounts.contains_key(&Forge::Gitlab), "the stale data is discarded");
        let fresh = store.fetch_of(Forge::Gitlab).expect("one fresh GitLab fetch starts after the stale one is discarded");
        assert_ne!(fresh, gl);
        assert_eq!(store.fetch_of(Forge::Github), Some(gh), "GitHub keeps its old fetch");

        land(&mut store, fresh, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert_eq!(store.accounts[&Forge::Gitlab].open, lists[&Forge::Gitlab].open, "the fresh result lands");
        assert_eq!(store.fetch_of(Forge::Gitlab), None, "exactly one fresh fetch was started");
    }

    #[test]
    fn review_forges_gitlab_queue_failure_with_github_success_reloads_gitlab_details_once() {
        use std::collections::HashMap;

        let _serial = crate::test_support::serial();
        let (mut lists, _, _) = crate::fixtures::load();
        crate::fixtures::github_extras(&mut lists);
        let setup = || {
            let mut store = fresh(prefs::Prefs::default());
            store.load_fixture(lists.clone(), HashMap::new(), HashMap::new());
            store.offline = false;
            let selected = lists[&Forge::Gitlab].open[0].clone();
            let windowed = lists[&Forge::Gitlab].open[1].clone();
            store.select(Some(selected.id.clone()));
            settle_details(&mut store, &selected.id);
            store.show_in_window(&windowed.id);
            settle_details(&mut store, &windowed.id);
            assert!(matches!(store.diffs.get(&selected.id), Some(Loadable::Loaded(_))));
            assert!(matches!(store.discussions.get(&selected.id), Some(Loadable::Loaded(_))));
            assert!(matches!(store.diffs.get(&windowed.id), Some(Loadable::Loaded(_))));
            assert!(matches!(store.discussions.get(&windowed.id), Some(Loadable::Loaded(_))));
            (store, selected, windowed)
        };
        let numbers = |store: &Store, id: &str| (store.request_of("diffs", id), store.request_of("threads", id));

        for order in [[Forge::Gitlab, Forge::Github], [Forge::Github, Forge::Gitlab]] {
            let (mut store, selected, windowed) = setup();
            let (gl, gh) = start(&mut store);
            assert_eq!(gl, gh, "both landings belong to one refresh");
            let selected_before = numbers(&store, &selected.id);
            let windowed_before = numbers(&store, &windowed.id);
            for forge in order {
                let fetch = if forge == Forge::Gitlab { gl } else { gh };
                let outcome = if forge == Forge::Gitlab { Err("GitLab connection dropped".to_string()) } else { result(&lists[&forge]) };
                land(&mut store, fetch, forge, outcome);
            }
            assert_eq!(
                numbers(&store, &selected.id),
                (selected_before.0 + 1, selected_before.1 + 1),
                "the loaded selected GitLab details reload once ({order:?})"
            );
            assert_eq!(
                numbers(&store, &windowed.id),
                (windowed_before.0 + 1, windowed_before.1 + 1),
                "the loaded windowed GitLab details reload once ({order:?})"
            );
        }
    }

    #[test]
    fn review_forges_both_queue_failures_do_not_reload_gitlab_details() {
        use std::collections::HashMap;

        let _serial = crate::test_support::serial();
        let (mut lists, _, _) = crate::fixtures::load();
        crate::fixtures::github_extras(&mut lists);
        let setup = || {
            let mut store = fresh(prefs::Prefs::default());
            store.load_fixture(lists.clone(), HashMap::new(), HashMap::new());
            store.offline = false;
            let selected = lists[&Forge::Gitlab].open[0].clone();
            let windowed = lists[&Forge::Gitlab].open[1].clone();
            store.select(Some(selected.id.clone()));
            settle_details(&mut store, &selected.id);
            store.show_in_window(&windowed.id);
            settle_details(&mut store, &windowed.id);
            (store, selected, windowed)
        };
        let numbers = |store: &Store, id: &str| (store.request_of("diffs", id), store.request_of("threads", id));

        for order in [[Forge::Gitlab, Forge::Github], [Forge::Github, Forge::Gitlab]] {
            let (mut store, selected, windowed) = setup();
            let (gl, gh) = start(&mut store);
            let selected_before = numbers(&store, &selected.id);
            let windowed_before = numbers(&store, &windowed.id);
            for forge in order {
                let fetch = if forge == Forge::Gitlab { gl } else { gh };
                land(&mut store, fetch, forge, Err("connection dropped".into()));
            }
            assert_eq!(numbers(&store, &selected.id), selected_before, "no reload when both fail ({order:?})");
            assert_eq!(numbers(&store, &windowed.id), windowed_before, "no reload when both fail ({order:?})");
        }
    }

    #[test]
    fn review_forges_legacy_known_requests_notify_each_forges_new_request_once() {
        let _serial = crate::test_support::serial();
        let mut lists = accounts();
        for forge in Forge::ALL {
            let account = lists.get_mut(&forge).unwrap();
            account.open.truncate(2);
            assert_eq_two_waiting(account);
        }
        let mut p = prefs::Prefs::default();
        p.known_requests_initialized = true;
        p.inbox_snapshot = None;
        for forge in Forge::ALL {
            let known = &lists[&forge].open[0];
            p.known_requests.insert(format!("{}@{}", known.id, known.requested_at.timestamp()));
        }
        let new_ids: BTreeMap<Forge, String> = Forge::ALL.into_iter().map(|forge| (forge, lists[&forge].open[1].id.clone())).collect();

        for order in [[Forge::Gitlab, Forge::Github], [Forge::Github, Forge::Gitlab]] {
            for restart in [false, true] {
                let (first, second) = (order[0], order[1]);
                let mut store = fresh(p.clone());
                let (gl, gh) = start(&mut store);
                let fetch = |forge: Forge| if forge == Forge::Gitlab { gl } else { gh };
                let first_effects = land(&mut store, fetch(first), first, result(&lists[&first]));
                assert_eq!(
                    notified(&first_effects),
                    vec![new_ids[&first].clone()],
                    "the first forge notifies only its new request ({order:?}, restart={restart})"
                );

                if restart {
                    let saved = prefs::get();
                    let mut store = fresh(saved);
                    let (gl2, gh2) = start(&mut store);
                    let fetch2 = |forge: Forge| if forge == Forge::Gitlab { gl2 } else { gh2 };
                    let second_effects = land(&mut store, fetch2(second), second, result(&lists[&second]));
                    assert_eq!(
                        notified(&second_effects),
                        vec![new_ids[&second].clone()],
                        "the second forge notifies only its new request after a restart ({order:?})"
                    );
                    let first_again = land(&mut store, fetch2(first), first, result(&lists[&first]));
                    assert!(notified(&first_again).is_empty(), "the first forge does not repeat after the restart ({order:?})");
                    let (gl3, gh3) = start(&mut store);
                    let fetch3 = |forge: Forge| if forge == Forge::Gitlab { gl3 } else { gh3 };
                    for forge in order {
                        let effects = land(&mut store, fetch3(forge), forge, result(&lists[&forge]));
                        assert!(notified(&effects).is_empty(), "the same lists again are no news after a restart ({order:?}, {forge:?})");
                    }
                } else {
                    let second_effects = land(&mut store, fetch(second), second, result(&lists[&second]));
                    assert_eq!(notified(&second_effects), vec![new_ids[&second].clone()], "the second forge notifies only its new request ({order:?})");
                    let (gl3, gh3) = start(&mut store);
                    let fetch3 = |forge: Forge| if forge == Forge::Gitlab { gl3 } else { gh3 };
                    for forge in order {
                        let effects = land(&mut store, fetch3(forge), forge, result(&lists[&forge]));
                        assert!(notified(&effects).is_empty(), "the same lists again are no news ({order:?}, {forge:?})");
                    }
                }
            }
        }
    }

    fn assert_eq_two_waiting(account: &Account) {
        assert_eq!(account.open.len(), 2);
        assert!(account.open.iter().all(|m| m.my_state.needs_review()), "both open requests are waiting on me");
    }

    #[test]
    fn pr97_github_landing_first_keeps_persisted_gitlab_viewed_commit_and_seen() {
        use crate::data::models::CommitMark;

        let _serial = crate::test_support::serial();
        let lists = accounts();
        let gitlab = lists[&Forge::Gitlab].open[0].clone();
        let file = crate::fixtures::big_diff(1, 1).remove(0);
        let gl_sha = "a".repeat(40);
        let gh_sha = "b".repeat(40);
        let viewed = BTreeMap::from([(file.id(), file.digest)]);
        let marks = BTreeMap::from([(gl_sha.clone(), CommitMark::Skipped)]);
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        p.viewed_files.insert(gitlab.id.clone(), viewed.clone());
        p.commit_marks.insert(gitlab.id.clone(), marks.clone());
        p.last_seen.insert(gitlab.id.clone(), 12.5);
        let mut store = fresh(p);
        assert!(!store.from_cache(), "no queue cache was restored");
        let (gl, gh) = start(&mut store);
        assert!(store.accounts.is_empty(), "no cached accounts before either lands");

        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        let github = store.selected().expect("a GitHub request is selected").clone();
        assert_eq!(github.forge, Forge::Github);
        store.set_viewed(true, &file, &github);
        store.set_commit_mark(&github, &gh_sha, Some(CommitMark::Viewed));
        store.select(Some(github.id.clone()));

        let kept = |store: &Store| {
            assert_eq!(store.viewed_files.get(&gitlab.id), Some(&viewed), "GitLab viewed file stays");
            assert_eq!(store.commit_marks.get(&gitlab.id), Some(&marks), "GitLab commit mark stays");
            assert_eq!(store.last_seen.get(&gitlab.id), Some(&12.5), "GitLab seen mark stays");
            let saved = prefs::get();
            assert_eq!(saved.viewed_files.get(&gitlab.id), Some(&viewed), "GitLab viewed file stays saved");
            assert_eq!(saved.commit_marks.get(&gitlab.id), Some(&marks), "GitLab commit mark stays saved");
            assert_eq!(saved.last_seen.get(&gitlab.id), Some(&12.5), "GitLab seen mark stays saved");
        };
        kept(&store);

        land(&mut store, gl, Forge::Gitlab, Err("GitLab connection dropped".into()));
        store.set_viewed(true, &file, &github);
        store.set_commit_mark(&github, &gh_sha, Some(CommitMark::Viewed));
        store.select(Some(github.id.clone()));
        kept(&store);
    }

    #[test]
    fn pr97_gitlab_queue_landing_invalidates_only_gitlab_window_jobs_and_logs() {
        use std::collections::HashMap;
        use std::rc::Rc;

        use crate::data::models::{Job, JobLog, LOG_LINES, PipelineStatus};

        let _serial = crate::test_support::serial();
        let lists = accounts();
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        let mut store = fresh(p);
        store.load_fixture(lists.clone(), HashMap::new(), HashMap::new());
        store.offline = false;
        let github = lists[&Forge::Github].open[0].clone();
        let gitlab = lists[&Forge::Gitlab].open[0].clone();
        store.select(Some(github.id.clone()));
        store.show_in_window(&gitlab.id);
        let job = |name: &str| Job {
            id: 1,
            name: name.into(),
            stage: "test".into(),
            status: PipelineStatus::Success,
            web_url: "https://example.test/job/1".into(),
            started_at: None,
            finished_at: None,
            allow_failure: false,
            retryable: false,
            has_log: true,
            project: None,
        };
        let log = || Loadable::Loaded(Rc::new(JobLog::tail(b"fictional log\n", LOG_LINES)));
        let mut gl_job = job("gitlab");
        gl_job.status = PipelineStatus::Running;
        store.jobs.insert(github.id.clone(), Loadable::Loaded(Rc::new(vec![job("github")])));
        store.jobs.insert(gitlab.id.clone(), Loadable::Loaded(Rc::new(vec![gl_job.clone()])));
        let gh_key = Store::log_key(&github.id, 1);
        let gl_key = Store::log_key(&gitlab.id, 1);
        store.job_logs.insert(gh_key.clone(), log());
        store.open_logs.insert(gh_key.clone());
        store.load_jobs(&gitlab);
        let gl_jobs_request = store.request_of("jobs", &gitlab.id);
        store.toggle_log(&gitlab, &gl_job);
        let gl_log_request = store.request_of("log", &gl_key);
        assert!(gl_jobs_request > 0 && gl_log_request > 0, "real polling requests exist");
        assert!(store.open_logs.contains(&gh_key) && store.open_logs.contains(&gl_key), "open logs stay open");

        let (gl, _) = start(&mut store);
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert!(matches!(store.jobs.get(&github.id), Some(Loadable::Loaded(_))), "main GitHub jobs stay");
        assert!(store.job_logs.contains_key(&gh_key) && store.open_logs.contains(&gh_key), "main GitHub log stays");
        assert!(!store.jobs.contains_key(&gitlab.id), "GitLab window jobs are invalidated");
        assert!(!store.job_logs.contains_key(&gl_key) && !store.open_logs.contains(&gl_key), "GitLab window log is invalidated");

        store.bg.send(Msg::Jobs { id: gitlab.id.clone(), request: gl_jobs_request, result: Ok(vec![job("stale")]) });
        store.bg.send(Msg::JobLog { key: gl_key.clone(), request: gl_log_request, result: Ok(JobLog::tail(b"stale log\n", LOG_LINES)) });
        store.poll(0.0);
        assert!(!store.jobs.contains_key(&gitlab.id), "a stale jobs reply doesn't reinsert");
        assert!(!store.job_logs.contains_key(&gl_key), "a stale log reply doesn't reinsert");

        let before_tick = store.request_of("jobs", &gitlab.id);
        let (asked, _) = store.tick_jobs(0.0, Some(gitlab.id.as_str()));
        assert!(asked, "tick_jobs asks for the pipeline again after invalidation");
        assert!(store.request_of("jobs", &gitlab.id) > before_tick, "a new pipeline request starts");
        assert!(matches!(store.jobs.get(&gitlab.id), Some(Loadable::Loading)));
        assert!(matches!(store.jobs.get(&github.id), Some(Loadable::Loaded(_))), "GitHub jobs stay untouched");
        assert!(store.job_logs.contains_key(&gh_key) && store.open_logs.contains(&gh_key), "GitHub log stays untouched");
    }

    #[test]
    fn pr97_busy_forge_failure_after_peer_refresh_reloads_displayed_request_once() {
        use std::collections::HashMap;

        let _serial = crate::test_support::serial();
        let (mut lists, _, _) = crate::fixtures::load();
        crate::fixtures::github_extras(&mut lists);
        let numbers = |store: &Store, id: &str| (store.request_of("diffs", id), store.request_of("threads", id));

        for busy in Forge::ALL {
            let peer = if busy == Forge::Gitlab { Forge::Github } else { Forge::Gitlab };
            let mut p = prefs::Prefs::default();
            p.all_accounts = true;
            let mut store = fresh(p);
            store.load_fixture(lists.clone(), HashMap::new(), HashMap::new());
            store.offline = false;
            let selected = lists[&busy].open[0].clone();
            let windowed = lists[&busy].open[1].clone();
            store.select(Some(selected.id.clone()));
            settle_details(&mut store, &selected.id);
            store.show_in_window(&windowed.id);
            settle_details(&mut store, &windowed.id);
            let selected_before = numbers(&store, &selected.id);
            let windowed_before = numbers(&store, &windowed.id);

            let (gl, gh) = start(&mut store);
            let fetch = |forge: Forge| if forge == Forge::Gitlab { gl } else { gh };
            let (busy_fetch, peer_fetch) = (fetch(busy), fetch(peer));
            land(&mut store, peer_fetch, peer, result(&lists[&peer]));
            assert_eq!(numbers(&store, &selected.id), selected_before, "{busy:?}: peer landing leaves the selected busy request");
            assert_eq!(numbers(&store, &windowed.id), windowed_before, "{busy:?}: peer landing leaves the busy window");

            store.refresh();
            let peer2 = store.fetch_of(peer).expect("the peer starts again");
            assert_ne!(peer2, peer_fetch, "{busy:?}: a new peer fetch");
            assert_eq!(store.fetch_of(busy), Some(busy_fetch), "{busy:?}: busy keeps its original fetch");
            assert!(store.refresh_queued(), "{busy:?}: busy is queued");

            land(&mut store, busy_fetch, busy, Err("connection dropped".into()));
            let queued = store.fetch_of(busy).unwrap_or_else(|| panic!("{busy:?}: the queued busy refresh starts"));
            assert_ne!(queued, busy_fetch);
            assert_eq!(numbers(&store, &selected.id), (selected_before.0 + 1, selected_before.1 + 1), "{busy:?}: selected busy request reloads once");
            assert_eq!(numbers(&store, &windowed.id), (windowed_before.0 + 1, windowed_before.1 + 1), "{busy:?}: windowed busy request reloads once");

            land(&mut store, peer2, peer, result(&lists[&peer]));
            assert_eq!(numbers(&store, &selected.id), (selected_before.0 + 1, selected_before.1 + 1), "{busy:?}: other peer landing adds no reload");
            assert_eq!(numbers(&store, &windowed.id), (windowed_before.0 + 1, windowed_before.1 + 1), "{busy:?}: other peer landing adds no window reload");
        }
    }

    fn pr97_tabs_setup() -> (Store, MergeRequest, MergeRequest, MergeRequest, u64, BTreeMap<Forge, Account>) {
        let lists = accounts();
        let a = lists[&Forge::Github].open[0].clone();
        let b = lists[&Forge::Github].open[1].clone();
        let waiting = lists[&Forge::Gitlab].open[0].clone();
        let mut p = prefs::Prefs::default();
        p.all_accounts = true;
        p.active_forge = Forge::Github;
        p.tabs = vec![a.id.clone(), waiting.id.clone(), b.id.clone()];
        let mut store = fresh(p);
        let (gl, gh) = start(&mut store);
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        assert_eq!(store.tabs, vec![a.id.clone(), waiting.id.clone(), b.id.clone()], "the waiting GitLab tab is kept");
        assert_eq!(store.selected_id.as_deref(), Some(a.id.as_str()), "GitHub A is selected");
        (store, a, waiting, b, gl, lists)
    }

    #[test]
    fn pr97_tabs_next_and_prev_skip_an_unknown_forge_tab() {
        let _serial = crate::test_support::serial();
        let (mut store, a, _waiting, b, _gl, _lists) = pr97_tabs_setup();
        store.select_tab(1);
        assert_eq!(store.selected_id.as_deref(), Some(b.id.as_str()), "next skips the waiting GitLab tab");
        store.select_tab(-1);
        assert_eq!(store.selected_id.as_deref(), Some(a.id.as_str()), "previous skips the waiting GitLab tab");
        store.select_tab(-1);
        assert_eq!(store.selected_id.as_deref(), Some(b.id.as_str()), "previous wraps past the waiting GitLab tab");
    }

    #[test]
    fn pr97_tabs_closing_selected_tabs_skips_unknown_and_ends_with_none() {
        let _serial = crate::test_support::serial();
        let (mut store, a, waiting, b, _gl, _lists) = pr97_tabs_setup();
        store.close_tab(&a.id);
        assert_eq!(store.selected_id.as_deref(), Some(b.id.as_str()), "closing A selects B, not the waiting GitLab tab");
        assert!(store.tabs.contains(&waiting.id), "the waiting GitLab tab stays");
        store.close_tab(&b.id);
        assert_eq!(store.selected_id, None, "no known tab is left to select");
        assert!(store.tabs.contains(&waiting.id), "the waiting GitLab tab still stays");
    }

    #[test]
    fn pr97_tabs_close_other_tabs_keeps_the_unknown_tab_until_it_arrives() {
        let _serial = crate::test_support::serial();
        let (mut store, a, waiting, b, gl, lists) = pr97_tabs_setup();
        store.close_other_tabs(&a.id);
        assert!(!store.tabs.contains(&b.id) && store.closed.contains(&b.id), "B closes");
        assert!(store.tabs.contains(&waiting.id) && !store.closed.contains(&waiting.id), "the waiting GitLab tab stays");
        assert_eq!(prefs::get().tabs, vec![a.id.clone(), waiting.id.clone()], "the waiting GitLab tab stays saved");
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert!(store.tab_items().iter().any(|m| m.id == waiting.id), "the GitLab tab returns once it lands");
        assert_eq!(prefs::get().tabs, vec![a.id.clone(), waiting.id.clone()], "and stays saved");
    }

    #[test]
    fn pr97_selected_jobs_and_open_log_survive_own_forge_landing() {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let mut store = fresh(prefs::Prefs::default());
        let (gl, _) = start(&mut store);
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        let selected = store.selected().cloned().expect("a GitLab request is selected");
        let old_jobs = Rc::new(vec![finished_job("finished")]);
        store.jobs.insert(selected.id.clone(), Loadable::Loaded(old_jobs.clone()));
        let key = Store::log_key(&selected.id, old_jobs[0].id);
        let old_log = Rc::new(JobLog::tail(b"fictional log\nstill here\n", LOG_LINES));
        store.job_logs.insert(key.clone(), Loadable::Loaded(old_log.clone()));
        store.open_logs.insert(key.clone());
        let before = store.request_of("jobs", &selected.id);

        let (gl, _) = start(&mut store);
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert!(matches!(store.jobs.get(&selected.id), Some(Loadable::Loaded(jobs)) if Rc::ptr_eq(jobs, &old_jobs)), "old loaded jobs stay");
        assert!(matches!(store.job_logs.get(&key), Some(Loadable::Loaded(log)) if Rc::ptr_eq(log, &old_log)), "open log text stays");
        assert!(store.open_logs.contains(&key), "open log stays open");

        let (asked, _) = store.tick_jobs(0.0, Some(selected.id.as_str()));
        assert!(asked, "tick_jobs forces one pipeline refresh");
        assert_eq!(store.request_of("jobs", &selected.id), before + 1, "exactly one pipeline request starts");
        assert!(matches!(store.jobs.get(&selected.id), Some(Loadable::Loaded(jobs)) if Rc::ptr_eq(jobs, &old_jobs)), "old jobs show while it runs");
        assert!(matches!(store.job_logs.get(&key), Some(Loadable::Loaded(log)) if Rc::ptr_eq(log, &old_log)));
        assert!(store.open_logs.contains(&key));

        deliver_jobs(&mut store, &selected.id, before + 1, vec![finished_job("newer")]);
        assert!(matches!(store.jobs.get(&selected.id), Some(Loadable::Loaded(jobs)) if jobs[0].name == "newer"), "the new reply lands");
        assert!(matches!(store.job_logs.get(&key), Some(Loadable::Loaded(log)) if Rc::ptr_eq(log, &old_log)), "the log stays with it");
        assert!(store.open_logs.contains(&key));
    }

    #[test]
    fn pr97_selected_inflight_jobs_and_log_polls_stay_valid() {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let mut store = fresh(prefs::Prefs::default());
        let (gl, _) = start(&mut store);
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        let selected = store.selected().cloned().expect("a GitLab request is selected");
        let old_jobs = Rc::new(vec![finished_job("finished")]);
        store.jobs.insert(selected.id.clone(), Loadable::Loaded(old_jobs.clone()));
        store.load_jobs(&selected);
        let jobs_request = store.request_of("jobs", &selected.id);
        assert!(jobs_request > 0, "a jobs poll is in flight");
        store.toggle_log(&selected, &old_jobs[0]);
        let key = Store::log_key(&selected.id, old_jobs[0].id);
        let log_request = store.request_of("log", &key);
        assert!(log_request > 0, "a log poll is in flight");
        assert!(matches!(store.job_logs.get(&key), Some(Loadable::Loading)));
        assert!(store.open_logs.contains(&key));

        let (gl, _) = start(&mut store);
        land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        assert!(matches!(store.jobs.get(&selected.id), Some(Loadable::Loaded(jobs)) if Rc::ptr_eq(jobs, &old_jobs)), "old loaded jobs stay");
        assert_eq!(store.request_of("jobs", &selected.id), jobs_request, "the jobs poll stays valid");
        assert_eq!(store.request_of("log", &key), log_request, "the log poll stays valid");
        assert!(matches!(store.job_logs.get(&key), Some(Loadable::Loading)));
        assert!(store.open_logs.contains(&key));

        store.tick_jobs(0.0, Some(selected.id.as_str()));
        assert_eq!(store.request_of("jobs", &selected.id), jobs_request, "no duplicate jobs request on forced tick");
        assert_eq!(store.request_of("log", &key), log_request, "no duplicate log request on forced tick");

        let newer_log = JobLog::tail(b"newer log\n", LOG_LINES);
        store.bg.send(Msg::JobLog { key: key.clone(), request: log_request, result: Ok(newer_log) });
        deliver_jobs(&mut store, &selected.id, jobs_request, vec![finished_job("newer")]);
        assert!(matches!(store.jobs.get(&selected.id), Some(Loadable::Loaded(jobs)) if jobs[0].name == "newer"), "the old jobs reply lands");
        assert!(
            matches!(store.job_logs.get(&key), Some(Loadable::Loaded(log)) if log.lines.line(0).is_some_and(|line| line.text().contains("newer log"))),
            "the old log reply lands"
        );
    }

    fn pr97_first_jobs(forge: Forge) {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let selected = lists[&forge].open[0].clone();
        let old_pipeline = selected.pipeline.expect("the selected request has a pipeline");
        let updated_pipeline = if old_pipeline == PipelineStatus::Success { PipelineStatus::Failed } else { PipelineStatus::Success };
        let mut refreshed = lists.clone();
        refreshed.get_mut(&forge).unwrap().open.iter_mut().find(|m| m.id == selected.id).unwrap().pipeline = Some(updated_pipeline);
        let previous = vec![finished_job("previous")];
        let fresh_jobs = vec![finished_job("fresh")];
        let fresh_shown = |store: &Store| {
            matches!(store.jobs.get(&selected.id), Some(Loadable::Loaded(jobs))
                if jobs.len() == 1 && jobs[0].name == "fresh" && jobs[0].status == PipelineStatus::Success)
        };
        let own = |gl, gh| if forge == Forge::Gitlab { gl } else { gh };
        let setup = || {
            let mut p = prefs::Prefs::default();
            p.active_forge = forge;
            let mut store = fresh(p);
            let (gl, gh) = start(&mut store);
            land(&mut store, own(gl, gh), forge, result(&lists[&forge]));
            store.select(Some(selected.id.clone()));
            assert_eq!(store.selected_id.as_deref(), Some(selected.id.as_str()), "{forge:?}: the original request is selected");
            let (asked, _) = store.tick_jobs(0.0, Some(&selected.id));
            assert!(asked, "{forge:?}: the first tick starts the pipeline request");
            assert!(matches!(store.jobs.get(&selected.id), Some(Loadable::Loading)), "{forge:?}: the first pipeline request is Loading");
            let first = store.request_of("jobs", &selected.id);
            assert!(first > 0, "{forge:?}: the first pipeline request has a number");
            let (gl, gh) = start(&mut store);
            land(&mut store, own(gl, gh), forge, result(&refreshed[&forge]));
            assert_eq!(store.selected_id.as_deref(), Some(selected.id.as_str()), "{forge:?}: selection survives the own landing");
            assert_eq!(store.item(&selected.id).and_then(|m| m.pipeline), Some(updated_pipeline), "{forge:?}: the updated pipeline lands");
            (store, first)
        };

        for order in ["old-before-tick", "old-before-new", "old-after-new"] {
            let (mut store, first) = setup();
            if order == "old-before-tick" {
                deliver_jobs(&mut store, &selected.id, first, previous.clone());
                assert!(store.jobs.get(&selected.id).and_then(Loadable::value).is_none(), "{forge:?}: a stale reply between landing and tick is ignored");
            }
            let (asked, _) = store.tick_jobs(0.0, Some(&selected.id));
            assert!(asked, "{forge:?}: a tick starts the replacement pipeline request ({order})");
            let replacement = store.request_of("jobs", &selected.id);
            assert!(replacement > first, "{forge:?}: a distinct replacement request ({order}): {first} -> {replacement}");
            assert!(matches!(store.jobs.get(&selected.id), Some(Loadable::Loading)), "{forge:?}: no stale jobs show while replacing ({order})");
            if order == "old-before-new" {
                deliver_jobs(&mut store, &selected.id, first, previous.clone());
                assert!(store.jobs.get(&selected.id).and_then(Loadable::value).is_none(), "{forge:?}: previous finished jobs do not show ({order})");
            }
            deliver_jobs(&mut store, &selected.id, replacement, fresh_jobs.clone());
            assert!(fresh_shown(&store), "{forge:?}: fresh finished jobs show ({order})");
            if order == "old-after-new" {
                deliver_jobs(&mut store, &selected.id, first, previous.clone());
                assert!(fresh_shown(&store), "{forge:?}: fresh finished jobs remain after the stale reply ({order})");
            }
            assert_eq!(store.selected_id.as_deref(), Some(selected.id.as_str()), "{forge:?}: the original request stays selected ({order})");
        }
    }

    #[test]
    fn pr97_first_jobs_gitlab() {
        pr97_first_jobs(Forge::Gitlab);
    }

    #[test]
    fn pr97_first_jobs_github() {
        pr97_first_jobs(Forge::Github);
    }

    #[test]
    fn risk_same_poll_both_replies_pick_combined_top_and_saved_tab_without_touching_loser() {
        let _serial = crate::test_support::serial();
        let mut lists = accounts();
        let base = Utc::now() - Duration::hours(12);
        for (forge, at) in [(Forge::Gitlab, base - Duration::hours(1)), (Forge::Github, base)] {
            let open = &mut lists.get_mut(&forge).unwrap().open;
            open.truncate(1);
            open[0].requested_at = at;
        }
        let (gitlab, github) = (lists[&Forge::Gitlab].open[0].id.clone(), lists[&Forge::Github].open[0].id.clone());
        for saved in [false, true] {
            for order in [[Forge::Gitlab, Forge::Github], [Forge::Github, Forge::Gitlab]] {
                let p = prefs::Prefs { all_accounts: true, tabs: if saved { vec![gitlab.clone()] } else { vec![] }, ..Default::default() };
                let mut store = fresh(p);
                let (gl, gh) = start(&mut store);
                for forge in order {
                    store.bg.send(Msg::Queue(if forge == Forge::Gitlab { gl } else { gh }, forge, result(&lists[&forge])));
                }
                store.poll(0.0);
                let (main, loser) = if saved { (&gitlab, &github) } else { (&github, &gitlab) };
                assert_eq!(store.selected_id.as_deref(), Some(main.as_str()), "saved={saved} {order:?}");
                assert_eq!((store.request_of("diffs", loser), store.request_of("threads", loser)), (0, 0), "saved={saved} {order:?}");
                assert!(!store.last_seen.contains_key(loser), "saved={saved} {order:?}");
            }
        }
    }

    #[test]
    fn risk_toggle_gitlab_off_on_keeps_state_and_rejects_stale() {
        let _serial = crate::test_support::serial();
        let mut lists = accounts();
        lists.get_mut(&Forge::Gitlab).unwrap().open[0].updated_at = Utc::now() + Duration::hours(1);
        let gitlab = lists[&Forge::Gitlab].open[0].id.clone();
        for (combined, early) in [(false, true), (true, true), (false, false), (true, false)] {
            let mut store = fresh(prefs::Prefs { active_forge: Forge::Gitlab, all_accounts: combined, ..Default::default() });
            store.load_fixture(lists.clone(), Default::default(), Default::default());
            store.offline = false;
            store.select(Some(gitlab.clone()));
            store.open_tab(&gitlab, false);
            let (seen, tabs, gl_open) = (store.last_seen.clone(), store.tabs.clone(), store.accounts[&Forge::Gitlab].open.clone());
            let old = early.then(|| start(&mut store));
            prefs::update(|p| p.gitlab_enabled = false);
            store.enabled_changed();
            prefs::update(|p| p.gitlab_enabled = true);
            store.enabled_changed();
            store.refresh();
            let kept = |store: &Store, when: &str| {
                let (saved, gl) = (prefs::get(), store.accounts.get(&Forge::Gitlab).expect("GitLab kept"));
                assert_eq!((store.forge, saved.active_forge), (Forge::Gitlab, Forge::Gitlab), "{when}: active forge");
                assert!(saved.gitlab_enabled && saved.github_enabled && saved.all_accounts == combined, "{when}: preferences");
                assert_eq!(store.selected_id.as_deref(), Some(gitlab.as_str()), "{when}: selection");
                assert!(store.last_seen == seen && saved.last_seen == seen, "{when}: seen marks");
                assert!(store.tabs == tabs && saved.tabs == tabs && gl.open == gl_open && gl.error.is_none(), "{when}: tabs, old data, stale");
            };
            kept(&store, "after toggles");
            let (mut gl, gh) = old.unwrap_or_else(|| (store.fetch_of(Forge::Gitlab).unwrap(), store.fetch_of(Forge::Github).unwrap()));
            if early {
                land(&mut store, gl, Forge::Gitlab, Err("stale GitLab".into()));
                gl = store.fetch_of(Forge::Gitlab).expect("fresh GitLab fetch");
                assert_ne!(gl, old.unwrap().0, "stale GitLab starts a fresh fetch");
            }
            land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
            kept(&store, "after GitHub before GitLab");
            land(&mut store, gl, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
            kept(&store, "at the end");
        }
    }

    fn empty_queue(lists: &BTreeMap<Forge, Account>, forge: Forge) -> Result<QueueResult, String> {
        result(&Account { open: vec![], done: vec![], mine: vec![], ..lists[&forge].clone() })
    }

    fn burst_queue(lists: &BTreeMap<Forge, Account>, forge: Forge, now: chrono::DateTime<Utc>) -> Result<QueueResult, String> {
        let source = MergeRequest { requested_at: now, first_requested_at: now, updated_at: now, ..lists[&forge].open[0].clone() };
        let open = (0..4)
            .map(|i| MergeRequest { iid: format!("9{i}"), id: crate::fixtures::request_id(forge, &source.project_path, &format!("9{i}")), ..source.clone() })
            .collect();
        result(&Account { open, done: vec![], mine: vec![], ..lists[&forge].clone() })
    }

    #[test]
    fn risk_banner_limit_caps_two_forge_burst_at_five_and_keeps_all_eight_in_inbox() {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let now = Utc::now();
        for order in [[Forge::Gitlab, Forge::Github], [Forge::Github, Forge::Gitlab]] {
            let mut store = fresh(prefs::Prefs { all_accounts: true, ..Default::default() });
            let (gl, gh) = start(&mut store);
            land(&mut store, gl, Forge::Gitlab, empty_queue(&lists, Forge::Gitlab));
            land(&mut store, gh, Forge::Github, empty_queue(&lists, Forge::Github));
            let (gl, gh) = start(&mut store);
            let fetch = |f: Forge| if f == Forge::Gitlab { gl } else { gh };
            let (first, second) = (order[0], order[1]);
            let first_effects = land(&mut store, fetch(first), first, burst_queue(&lists, first, now));
            assert_eq!(first_effects.notify.len(), 4, "{order:?}: first arrival shows four notices");
            store.refresh();
            let again = store.fetch_of(first).expect("first forge refreshes independently");
            let again_effects = land(&mut store, again, first, burst_queue(&lists, first, now));
            assert!(again_effects.notify.is_empty(), "{order:?}: unchanged refresh has no notices");
            let second_effects = land(&mut store, fetch(second), second, burst_queue(&lists, second, now));
            assert_eq!(first_effects.notify.len() + again_effects.notify.len() + second_effects.notify.len(), 5, "{order:?}: banners stop at five");
            assert_eq!((store.inbox.len(), prefs::get().inbox.len()), (8, 8), "{order:?}: all eight events saved in the inbox");
        }
    }

    #[test]
    fn when_the_open_request_disappears_both_ready_lists_choose_its_replacement() {
        let _serial = crate::test_support::serial();
        let mut lists = accounts();
        for forge in Forge::ALL {
            lists.get_mut(&forge).unwrap().open.truncate(1);
        }
        let gone = lists[&Forge::Gitlab].open[0].id.clone();
        let old_github = lists[&Forge::Github].open[0].id.clone();
        for order in [[Forge::Gitlab, Forge::Github], [Forge::Github, Forge::Gitlab]] {
            let mut store = fresh(prefs::Prefs { all_accounts: true, known_requests_initialized: true, ..Default::default() });
            let (at, _) = start(&mut store);
            for forge in Forge::ALL {
                land(&mut store, at, forge, result(&lists[&forge]));
            }
            store.select(Some(gone.clone()));
            let mut next = lists.clone();
            next.get_mut(&Forge::Gitlab).unwrap().open.clear();
            let mut new = next[&Forge::Github].open[0].clone();
            new.iid = "777".into();
            new.id = crate::fixtures::request_id(Forge::Github, &new.project_path, "777");
            next.get_mut(&Forge::Github).unwrap().open.insert(0, new.clone());
            let (at, _) = start(&mut store);
            for forge in order {
                store.bg.send(Msg::Queue(at, forge, result(&next[&forge])));
            }
            store.poll(0.0);
            assert_eq!(store.selected_id.as_deref(), Some(new.id.as_str()), "{order:?}");
            assert_eq!((store.request_of("diffs", &old_github), store.request_of("threads", &old_github)), (0, 0), "{order:?}");
            assert!(!store.last_seen.contains_key(&old_github), "{order:?}");
        }
    }

    #[test]
    fn a_stale_peer_cannot_defer_selection_on_adjacent_results() {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let mut store = fresh(prefs::Prefs { all_accounts: true, ..Default::default() });
        let (at, _) = start(&mut store);
        prefs::update(|p| p.gitlab_enabled = false);
        store.enabled_changed();
        prefs::update(|p| p.gitlab_enabled = true);
        store.enabled_changed();
        store.bg.send(Msg::Queue(at, Forge::Github, result(&lists[&Forge::Github])));
        store.bg.send(Msg::Queue(at, Forge::Gitlab, result(&lists[&Forge::Gitlab])));
        store.poll(0.0);
        let selected = store.selected().cloned().expect("a selection");
        assert_eq!(selected.forge, Forge::Github, "GitHub is selected");
        assert!(!store.accounts.contains_key(&Forge::Gitlab), "stale GitLab discarded");
    }

    #[test]
    fn a_mine_error_blocks_saved_tab_and_seen_pruning() {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let gone = lists[&Forge::Gitlab].open[1].id.clone();
        let kept = lists[&Forge::Gitlab].open[0].clone();
        let p = prefs::Prefs { all_accounts: true, tabs: vec![gone.clone()], last_seen: BTreeMap::from([(gone.clone(), 5.0)]), ..Default::default() };
        let mut store = fresh(p);
        let (gl, gh) = start(&mut store);
        let failed = Account { open: vec![kept], done: vec![], mine: vec![], mine_error: Some("Mine failed".into()), ..lists[&Forge::Gitlab].clone() };
        land(&mut store, gl, Forge::Gitlab, result(&failed));
        land(&mut store, gh, Forge::Github, result(&lists[&Forge::Github]));
        store.select(Some(lists[&Forge::Github].open[0].id.clone()));
        assert!(store.tabs.contains(&gone) && store.last_seen.get(&gone) == Some(&5.0));
        assert!(prefs::get().tabs.contains(&gone) && prefs::get().last_seen.get(&gone) == Some(&5.0));
    }

    #[test]
    fn queued_refresh_retries_share_five_banners_and_keep_the_inbox() {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let now = Utc::now();
        for toggled in [false, true] {
            for retry_before_peer in [true, false] {
                let mut store = fresh(prefs::Prefs { all_accounts: true, ..Default::default() });
                let (gl, gh) = start(&mut store);
                land(&mut store, gl, Forge::Gitlab, empty_queue(&lists, Forge::Gitlab));
                land(&mut store, gh, Forge::Github, empty_queue(&lists, Forge::Github));
                let (at, _) = start(&mut store);
                if toggled {
                    for on in [false, true] {
                        prefs::update(|p| {
                            p.gitlab_enabled = on;
                            p.github_enabled = on;
                        });
                        store.enabled_changed();
                    }
                }
                store.refresh();
                let mut notices = 0;
                land(&mut store, at, Forge::Gitlab, empty_queue(&lists, Forge::Gitlab));
                let gl_retry = store.fetch_of(Forge::Gitlab).expect("GitLab retry");
                if retry_before_peer {
                    notices += land(&mut store, gl_retry, Forge::Gitlab, burst_queue(&lists, Forge::Gitlab, now)).notify.len();
                }
                land(&mut store, at, Forge::Github, empty_queue(&lists, Forge::Github));
                let gh_retry = store.fetch_of(Forge::Github).expect("GitHub retry");
                if !retry_before_peer {
                    notices += land(&mut store, gl_retry, Forge::Gitlab, burst_queue(&lists, Forge::Gitlab, now)).notify.len();
                }
                notices += land(&mut store, gh_retry, Forge::Github, burst_queue(&lists, Forge::Github, now)).notify.len();
                assert_eq!(notices, 5, "toggled={toggled} retry_before_peer={retry_before_peer}");
                assert_eq!((store.inbox.len(), prefs::get().inbox.len()), (8, 8));
            }
        }
    }

    #[test]
    fn an_absent_request_keeps_its_seen_time_until_the_other_forge_lands() {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let gl_id = lists[&Forge::Gitlab].open[0].id.clone();
        let gh_id = lists[&Forge::Github].open[0].id.clone();
        let unseen = 42.5;
        for adjacent in [true, false] {
            let seen = BTreeMap::from([(gh_id.clone(), unseen)]);
            let p = prefs::Prefs { all_accounts: true, last_seen: seen.clone(), ..Default::default() };
            let mut store = fresh(p);
            store.last_seen = seen;
            let mut gl_account = lists[&Forge::Gitlab].clone();
            gl_account.error = None;
            gl_account.mine_error = None;
            gl_account.last_refreshed = Some(Utc::now());
            let mut gh_account = lists[&Forge::Github].clone();
            gh_account.open.clear();
            gh_account.done.clear();
            gh_account.mine.clear();
            gh_account.error = None;
            gh_account.mine_error = None;
            gh_account.last_refreshed = Some(Utc::now());
            store.accounts = BTreeMap::from([(Forge::Gitlab, gl_account), (Forge::Github, gh_account)]);
            store.selected_id = Some(gl_id.clone());

            let (gl, gh) = start(&mut store);
            store.bg.send(Msg::Queue(gl, Forge::Gitlab, result(&lists[&Forge::Gitlab])));
            if adjacent {
                store.bg.send(Msg::Queue(gh, Forge::Github, result(&lists[&Forge::Github])));
                store.poll(0.0);
            } else {
                store.poll(0.0);
                assert_eq!(store.last_seen.get(&gh_id), Some(&unseen), "separate: store keeps it after GitLab lands");
                assert_eq!(prefs::get().last_seen.get(&gh_id), Some(&unseen), "separate: prefs keeps it after GitLab lands");
                store.bg.send(Msg::Queue(gh, Forge::Github, result(&lists[&Forge::Github])));
                store.poll(0.0);
            }
            assert_eq!(store.last_seen.get(&gh_id), Some(&unseen), "adjacent={adjacent}: store keeps it after GitHub lands");
            assert_eq!(prefs::get().last_seen.get(&gh_id), Some(&unseen), "adjacent={adjacent}: prefs keeps it after GitHub lands");
        }
    }

    pub(super) fn parsed(forge: Forge, id: &str, at: &str) -> MergeRequest {
        let item = match forge {
            Forge::Gitlab => {
                let raw = serde_json::json!({
                    "id": id, "iid": "7", "title": "Round totals once",
                    "webUrl": "https://gitlab.example/fieldnotes/ledger/-/merge_requests/7",
                    "createdAt": "2026-01-01T00:00:00Z", "updatedAt": at, "state": "opened", "draft": false,
                    "sourceBranch": "f", "targetBranch": "main",
                    "project": {"fullPath": "fieldnotes/ledger", "name": "ledger"},
                    "reviewers": {"nodes": [{"username": "me", "name": "Me", "mergeRequestInteraction": {"reviewState": "UNREVIEWED"}}]},
                    "approvedBy": {"nodes": []},
                    "notes": {"nodes": [{"body": "requested review from @me", "createdAt": at, "author": {"username": "ann", "name": "Ann"}}]},
                });
                crate::data::gitlab::request_from_json(&raw.to_string()).expect("a parsed GitLab request")
            }
            Forge::Github => {
                let raw = super::PULL
                    .replace("\"PR_1\"", &format!("\"{id}\""))
                    .replace("https://github.com/acme/web/pull/7", "https://github.example/acme/web/pull/7");
                crate::data::github::build_from_json(&raw, "me", false).expect("a parsed GitHub request")
            }
        };
        assert_eq!(item.id, id, "the parser keeps the requested id");
        item
    }

    pub(super) fn parsed_list(items: Vec<MergeRequest>, err: Option<&str>) -> Result<QueueResult, String> {
        result(&Account { me: Some(crate::data::models::Person::new("me", "Me")), open: items, mine_error: err.map(str::to_string), ..Default::default() })
    }

    fn saved_marks_for(peer: Forge, peer_item: &MergeRequest, active_item: &MergeRequest, peer_old: &str, active_old: &str) -> prefs::Prefs {
        use crate::data::models::CommitMark;
        let file = crate::fixtures::big_diff(1, 1).remove(0);
        let viewed = BTreeMap::from([(file.id(), file.digest)]);
        let marks = BTreeMap::from([("a".repeat(40), CommitMark::Viewed)]);
        let at = Utc::now() - Duration::days(3);
        let event = |request: &str, forge: Forge| crate::data::inbox::Event {
            id: format!("{request}|{}", at.timestamp()),
            request: request.into(),
            forge,
            kind: Kind::Ready,
            at,
            ..crate::fixtures::events().into_iter().next().unwrap()
        };
        let other = if peer == Forge::Gitlab { Forge::Github } else { Forge::Gitlab };
        let mut prefs = prefs::Prefs { all_accounts: true, ..Default::default() };
        prefs.tabs = vec![peer_item.id.clone(), active_item.id.clone(), active_old.into()];
        prefs.inbox = vec![event(&peer_item.id, peer), event(active_old, other)];
        for id in [peer_item.id.as_str(), active_item.id.as_str(), peer_old, active_old, "opaque-unknown-id"] {
            prefs.last_seen.insert(id.into(), 5.0);
            prefs.viewed_files.insert(id.into(), viewed.clone());
            prefs.commit_marks.insert(id.into(), marks.clone());
        }
        serde_json::from_str(&serde_json::to_string(&prefs).expect("serialize prefs")).expect("prefs roundtrip")
    }

    fn check_saved(store: &Store, state: &str, tabs: &[String], inbox: usize, kept: &[(&str, bool)]) {
        let marks = |s: &Store, key: &str| [s.last_seen.contains_key(key), s.viewed_files.contains_key(key), s.commit_marks.contains_key(key)];
        let saved = prefs::get();
        for (key, want) in kept {
            assert_eq!(marks(store, key), [*want; 3], "{state}: store {key}");
            assert_eq!(
                [saved.last_seen.contains_key(*key), saved.viewed_files.contains_key(*key), saved.commit_marks.contains_key(*key)],
                [*want; 3],
                "{state}: saved {key}"
            );
        }
        assert_eq!((store.tabs.as_slice(), saved.tabs.as_slice()), (tabs, tabs), "{state}: tabs");
        assert_eq!((store.inbox.len(), saved.inbox.len()), (inbox, inbox), "{state}: inbox");
    }

    fn state_store(peer: Forge, other: Forge, base: &prefs::Prefs, peer_item: &MergeRequest, active_item: &MergeRequest, state: &str) -> Store {
        use crate::data::models::Person;
        let mut store = fresh(base.clone());
        if state == "never" {
            let acct = Account { me: Some(Person::new("me", "Me")), open: vec![active_item.clone()], last_refreshed: Some(Utc::now()), ..Default::default() };
            store.accounts.insert(other, acct);
            return store;
        }
        if state == "disabled" {
            let mut p = base.clone();
            p.active_forge = other;
            p.gitlab_enabled = peer != Forge::Gitlab;
            p.github_enabled = peer != Forge::Github;
            store = fresh(p);
        }
        store.refresh();
        let of = store.fetch_of(other).expect("the other forge refreshes");
        let active_empty = state == "all_empty";
        land(&mut store, of, other, parsed_list(if active_empty { vec![] } else { vec![active_item.clone()] }, None));
        if state != "pending" && state != "disabled" {
            let pf = store.fetch_of(peer).expect("the peer refreshes");
            let r = match state {
                "error" => Err("connection reset".into()),
                "mine" => parsed_list(vec![peer_item.clone()], Some("no scope")),
                "empty" | "all_empty" => parsed_list(vec![], None),
                _ => parsed_list(vec![peer_item.clone()], None),
            };
            land(&mut store, pf, peer, r);
        }
        store
    }

    fn act_marks(store: &mut Store, item: &MergeRequest, file: &crate::data::models::FileDiff, sha: &str, select: bool) {
        use crate::data::models::CommitMark;
        if select {
            store.select(Some(item.id.clone()));
        }
        store.set_viewed(true, file, item);
        store.set_commit_mark(item, sha, Some(CommitMark::Viewed));
    }

    fn check_shape(peer: Forge, id: &str, old: &str) {
        let _serial = crate::test_support::serial();
        let other = if peer == Forge::Gitlab { Forge::Github } else { Forge::Gitlab };
        let (other_id, other_old) =
            if other == Forge::Gitlab { ("gid://gitlab/MergeRequest/1", "gid://gitlab/MergeRequest/2") } else { ("PR_kwDOAbCdEf", "PR_kwDOAbCdEg") };
        let at = "2026-01-03T01:00:00Z";
        let peer_item = parsed(peer, id, at);
        let active_item = parsed(other, other_id, at);
        let base = saved_marks_for(peer, &peer_item, &active_item, old, other_old);
        let (file, sha) = (crate::fixtures::new_test_file(), "b".repeat(40));
        let verify = |store: &Store, state: &str, tabs: &[String], inbox: usize| {
            let old_kept = state != "complete";
            let unknown_kept = matches!(state, "pending" | "error" | "mine" | "never" | "all_empty");
            let kept = [
                (peer_item.id.as_str(), true),
                (active_item.id.as_str(), true),
                (old, old_kept),
                (other_old, state == "all_empty"),
                ("opaque-unknown-id", unknown_kept),
            ];
            check_saved(store, state, tabs, inbox, &kept);
        };
        for state in ["pending", "error", "mine", "never", "empty", "all_empty", "disabled", "complete"] {
            let mut store = state_store(peer, other, &base, &peer_item, &active_item, state);
            act_marks(&mut store, &active_item, &file, &sha, state != "all_empty");
            let (tabs, inbox) = match state {
                "pending" | "error" | "mine" | "never" => (base.tabs.clone(), 2),
                "complete" => (vec![peer_item.id.clone(), active_item.id.clone()], 1),
                "all_empty" => (vec![], 0),
                _ => (vec![active_item.id.clone()], 0),
            };
            verify(&store, state, &tabs, inbox);
            if state == "complete" {
                assert_eq!(store.inbox[0].request, peer_item.id, "the live 3-day inbox event stays");
            }
        }
    }

    #[test]
    fn parsed_gitlab_gid_marks_survive_until_complete() {
        check_shape(Forge::Gitlab, "gid://gitlab/MergeRequest/1", "gid://gitlab/MergeRequest/2");
    }

    #[test]
    fn parsed_github_node_marks_survive_until_complete() {
        check_shape(Forge::Github, "PR_kwDOAbCdEf", "PR_kwDOAbCdEg");
    }

    #[test]
    fn parsed_github_legacy_base64_marks_survive_until_complete() {
        check_shape(Forge::Github, "MDExOlB1bGxSZXF1ZXN0MTIz", "MDExOlB1bGxSZXF1ZXN0MTI0");
    }

    #[test]
    fn parsed_ids_notify_same_request_again_while_peer_outstanding_and_prune_known_after_complete() {
        let _serial = crate::test_support::serial();
        let old = (Utc::now() - Duration::days(2)).to_rfc3339();
        let new = Utc::now().to_rfc3339();
        let gl_old = parsed(Forge::Gitlab, "gid://gitlab/MergeRequest/1", &old);
        let gl_new = parsed(Forge::Gitlab, "gid://gitlab/MergeRequest/1", &new);
        let gh = parsed(Forge::Github, "MDExOlB1bGxSZXF1ZXN0MTIz", &old);
        let mut p = prefs::Prefs { all_accounts: true, known_requests_initialized: true, ..Default::default() };
        p.known_requests.insert(format!("{}@{}", gl_old.id, gl_old.requested_at.timestamp()));
        p.known_requests.insert(format!("{}@{}", gh.id, gh.requested_at.timestamp()));
        p.tabs = vec![gl_old.id.clone(), gh.id.clone()];
        let mut store = fresh(serde_json::from_str(&serde_json::to_string(&p).expect("serialize prefs")).expect("prefs roundtrip"));
        let (gl_fetch, gh_fetch) = start(&mut store);
        let first = land(&mut store, gl_fetch, Forge::Gitlab, parsed_list(vec![gl_new.clone()], None));
        assert_eq!(notified(&first), vec![gl_new.id.clone()], "same parsed id newly requested notifies while peer is pending");
        assert!(prefs::get().tabs.contains(&gl_new.id) && store.inbox.iter().any(|e| e.request == gl_new.id) && !prefs::get().known_requests.is_empty());
        let second = land(&mut store, gh_fetch, Forge::Github, parsed_list(vec![gh.clone()], None));
        assert!(notified(&second).is_empty() && prefs::get().known_requests.is_empty() && prefs::get().inbox.iter().any(|e| e.request == gl_new.id));
    }

    fn own_prefs() -> prefs::Prefs {
        prefs::Prefs { active_forge: Forge::Gitlab, github_enabled: false, ..Default::default() }
    }

    fn own_item() -> MergeRequest {
        parsed(Forge::Gitlab, "gid://gitlab/MergeRequest/1", &Utc::now().to_rfc3339())
    }

    fn loaded_own() -> (Store, MergeRequest) {
        let item = own_item();
        let mut store = fresh(own_prefs());
        store.refresh();
        let fetch = store.fetch_of(Forge::Gitlab).expect("GitLab refreshes");
        assert!(store.fetch_of(Forge::Github).is_none(), "own GitLab only");
        land(&mut store, fetch, Forge::Gitlab, parsed_list(vec![item.clone()], None));
        (store, item)
    }

    fn check_own_marks(store: &mut Store, item: &MergeRequest, why: &str) {
        use crate::data::models::CommitMark;
        let file = crate::fixtures::new_test_file();
        let sha = "c".repeat(40);
        store.select(Some(item.id.clone()));
        store.set_viewed(true, &file, item);
        store.set_commit_mark(item, &sha, Some(CommitMark::Viewed));
        let saved = prefs::get();
        assert_eq!(store.viewed(&file, item), crate::data::store::Viewed::Yes, "{why}: viewed in store");
        assert_eq!(store.commit_mark(item, &sha), Some(CommitMark::Viewed), "{why}: commit in store");
        assert_eq!(store.last_seen.get(&item.id), saved.last_seen.get(&item.id), "{why}: seen saved");
        assert_eq!(saved.viewed_files.get(&item.id).and_then(|f| f.get(&file.id())), Some(&file.digest), "{why}: viewed in prefs");
        assert_eq!(saved.commit_marks.get(&item.id).and_then(|m| m.get(&sha)), Some(&CommitMark::Viewed), "{why}: commit in prefs");
        assert!(store.last_seen.contains_key(&item.id), "{why}: seen in store");
    }

    #[test]
    fn own_gitlab_marks_survive_during_refresh() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = loaded_own();
        store.refresh();
        assert!(store.fetch_of(Forge::Gitlab).is_some());
        check_own_marks(&mut store, &item, "during refresh");
    }

    #[test]
    fn own_gitlab_marks_survive_when_mine_fails() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = loaded_own();
        store.refresh();
        let fetch = store.fetch_of(Forge::Gitlab).unwrap();
        land(&mut store, fetch, Forge::Gitlab, parsed_list(vec![item.clone()], Some("no scope")));
        check_own_marks(&mut store, &item, "Mine error");
    }

    #[test]
    fn own_gitlab_marks_survive_after_failure() {
        let _serial = crate::test_support::serial();
        let (mut store, item) = loaded_own();
        store.refresh();
        let fetch = store.fetch_of(Forge::Gitlab).unwrap();
        land(&mut store, fetch, Forge::Gitlab, Err("connection reset".into()));
        check_own_marks(&mut store, &item, "after failure");
    }

    #[test]
    fn own_gitlab_saved_marks_survive_cold_failure_when_github_succeeds() {
        use crate::data::models::CommitMark;
        let _serial = crate::test_support::serial();
        let at = Utc::now().to_rfc3339();
        let gl = parsed(Forge::Gitlab, "gid://gitlab/MergeRequest/1", &at);
        let gh = parsed(Forge::Github, "PR_kwDOAbCdEf", &at);
        let old_file = crate::fixtures::big_diff(1, 1).remove(0);
        let old_sha = "a".repeat(40);
        let mut p = prefs::Prefs { active_forge: Forge::Gitlab, all_accounts: true, ..Default::default() };
        p.last_seen.insert(gl.id.clone(), 5.0);
        p.viewed_files.insert(gl.id.clone(), BTreeMap::from([(old_file.id(), old_file.digest)]));
        p.commit_marks.insert(gl.id.clone(), BTreeMap::from([(old_sha.clone(), CommitMark::Viewed)]));
        let p: prefs::Prefs = serde_json::from_str(&serde_json::to_string(&p).expect("serialize prefs")).expect("prefs roundtrip");
        let mut store = fresh(p);
        let (gl_fetch, gh_fetch) = start(&mut store);
        land(&mut store, gl_fetch, Forge::Gitlab, Err("connection reset".into()));
        land(&mut store, gh_fetch, Forge::Github, parsed_list(vec![gh.clone()], None));
        check_own_marks(&mut store, &gh, "cold launch GitHub");
        assert_eq!(store.viewed(&old_file, &gl), crate::data::store::Viewed::Yes, "saved GitLab viewed mark stays in store");
        assert_eq!(store.commit_mark(&gl, &old_sha), Some(CommitMark::Viewed), "saved GitLab commit mark stays in store");
        assert_eq!(store.last_seen.get(&gl.id), Some(&5.0), "saved GitLab seen mark stays in store");
        let saved = prefs::get();
        assert_eq!(saved.viewed_files.get(&gl.id).and_then(|f| f.get(&old_file.id())), Some(&old_file.digest), "saved GitLab viewed mark stays in prefs");
        assert_eq!(saved.commit_marks.get(&gl.id).and_then(|m| m.get(&old_sha)), Some(&CommitMark::Viewed), "saved GitLab commit mark stays in prefs");
        assert_eq!(saved.last_seen.get(&gl.id), Some(&5.0), "saved GitLab seen mark stays in prefs");
    }

    fn gitlab_marks(store: &Store, gl: &MergeRequest) {
        use crate::data::models::CommitMark;
        let file = crate::fixtures::big_diff(1, 1).remove(0);
        let sha = "a".repeat(40);
        let saved = prefs::get();
        let store_has = [
            store.last_seen.contains_key(&gl.id),
            store.viewed(&file, gl) == crate::data::store::Viewed::Yes,
            store.commit_mark(gl, &sha) == Some(CommitMark::Viewed),
        ];
        let saved_has = [
            saved.last_seen.contains_key(&gl.id),
            saved.viewed_files.get(&gl.id).and_then(|f| f.get(&file.id())) == Some(&file.digest),
            saved.commit_marks.get(&gl.id).and_then(|m| m.get(&sha)) == Some(&CommitMark::Viewed),
        ];
        assert_eq!(store_has, [true; 3], "store GitLab marks");
        assert_eq!(saved_has, [true; 3], "prefs GitLab marks");
        assert_eq!((store.last_seen.get(&gl.id), saved.last_seen.get(&gl.id)), (Some(&5.0), Some(&5.0)), "seen timestamp stays");
    }

    fn disabled_gitlab_after_github() -> (Store, MergeRequest, MergeRequest, u64) {
        let at = Utc::now().to_rfc3339();
        let gl = parsed(Forge::Gitlab, "gid://gitlab/MergeRequest/1", &at);
        let gh = parsed(Forge::Github, "PR_kwDOAbCdEf", &at);
        let base = saved_marks_for(Forge::Gitlab, &gl, &gh, "gid://gitlab/MergeRequest/2", "PR_kwDOAbCdEg");
        let mut store = fresh(base);
        let mut accounts = accounts();
        for (forge, item) in [(Forge::Gitlab, &gl), (Forge::Github, &gh)] {
            let account = accounts.get_mut(&forge).unwrap();
            account.open = vec![item.clone()];
            account.last_refreshed = Some(Utc::now());
        }
        store.accounts = accounts;
        store.select(Some(gh.id.clone()));
        gitlab_marks(&store, &gl);
        let (gl_fetch, gh_fetch) = start(&mut store);
        prefs::update(|p| p.gitlab_enabled = false);
        store.enabled_changed();
        land(&mut store, gh_fetch, Forge::Github, parsed_list(vec![gh.clone()], None));
        let (file, sha) = (crate::fixtures::new_test_file(), "b".repeat(40));
        act_marks(&mut store, &gh, &file, &sha, true);
        (store, gl, gh, gl_fetch)
    }

    #[test]
    fn gitlab_marks_survive_when_enabled_before_old_reply() {
        let _serial = crate::test_support::serial();
        let (mut store, gl, _gh, gl_fetch) = disabled_gitlab_after_github();
        prefs::update(|p| p.gitlab_enabled = true);
        store.enabled_changed();
        land(&mut store, gl_fetch, Forge::Gitlab, parsed_list(vec![gl.clone()], None));
        gitlab_marks(&store, &gl);
    }

    #[test]
    fn gitlab_marks_survive_when_disabled_for_next_refresh() {
        let _serial = crate::test_support::serial();
        let (mut store, gl, gh, _gl_fetch) = disabled_gitlab_after_github();
        store.refresh();
        let gh_fetch = store.fetch_of(Forge::Github).expect("GitHub refreshes again");
        land(&mut store, gh_fetch, Forge::Github, parsed_list(vec![gh.clone()], None));
        let (file, sha) = (crate::fixtures::new_test_file(), "b".repeat(40));
        act_marks(&mut store, &gh, &file, &sha, true);
        gitlab_marks(&store, &gl);
        assert!(!store.tabs.contains(&gl.id) && !prefs::get().tabs.contains(&gl.id), "GitLab tab is gone");
    }

    #[test]
    fn cold_gitlab_marks_survive_switch_off_and_on_without_account() {
        let _serial = crate::test_support::serial();
        let at = Utc::now().to_rfc3339();
        let gl = parsed(Forge::Gitlab, "gid://gitlab/MergeRequest/1", &at);
        let gh = parsed(Forge::Github, "PR_kwDOAbCdEf", &at);
        let mut base = saved_marks_for(Forge::Gitlab, &gl, &gh, "gid://gitlab/MergeRequest/2", "PR_kwDOAbCdEg");
        base.active_forge = Forge::Github;
        let mut store = fresh(base);
        assert!(!store.accounts.contains_key(&Forge::Gitlab), "no GitLab account on a cold launch");
        store.refresh();
        let gh_fetch = store.fetch_of(Forge::Github).expect("GitHub refreshes");
        prefs::update(|p| p.gitlab_enabled = false);
        store.enabled_changed();
        land(&mut store, gh_fetch, Forge::Github, parsed_list(vec![gh.clone()], None));
        assert_eq!(store.selected_id.as_deref(), Some(gh.id.as_str()), "GitHub auto-selects");
        let (file, sha) = (crate::fixtures::new_test_file(), "b".repeat(40));
        act_marks(&mut store, &gh, &file, &sha, true);
        prefs::update(|p| p.gitlab_enabled = true);
        store.enabled_changed();
        gitlab_marks(&store, &gl);
        assert!(!store.tabs.contains(&gl.id) && !prefs::get().tabs.contains(&gl.id), "GitLab tab is gone");
    }

    #[test]
    fn gitlab_retry_while_github_pending_reloads_open_review_once() {
        let _serial = crate::test_support::serial();
        for gl_retry_ok in [false, true] {
            let at = Utc::now().to_rfc3339();
            let gl = parsed(Forge::Gitlab, "gid://gitlab/MergeRequest/1", &at);
            let gh = parsed(Forge::Github, "PR_kwDOAbCdEf", &at);
            let mut store = fresh(prefs::Prefs { all_accounts: true, active_forge: Forge::Gitlab, ..Default::default() });
            let mut accounts = accounts();
            for (forge, item) in [(Forge::Gitlab, &gl), (Forge::Github, &gh)] {
                let account = accounts.get_mut(&forge).unwrap();
                account.open = vec![item.clone()];
                account.last_refreshed = Some(Utc::now());
            }
            store.accounts = accounts;
            store.select(Some(gl.id.clone()));
            settle_details(&mut store, &gl.id);
            let numbers = |store: &Store| (store.request_of("diffs", &gl.id), store.request_of("threads", &gl.id));
            let before = numbers(&store);
            store.refresh();
            let gl_fetch = store.fetch_of(Forge::Gitlab).unwrap();
            let gh_fetch = store.fetch_of(Forge::Github).unwrap();
            land(&mut store, gl_fetch, Forge::Gitlab, Err("connection reset".into()));
            store.refresh();
            let gl_retry = store.fetch_of(Forge::Gitlab).expect("GitLab retries");
            assert_eq!(store.fetch_of(Forge::Github), Some(gh_fetch), "GitHub keeps its pending fetch");
            let gl_retry_result = if gl_retry_ok { parsed_list(vec![gl.clone()], None) } else { Err("connection reset".into()) };
            land(&mut store, gl_retry, Forge::Gitlab, gl_retry_result);
            let once = (before.0 + 1, before.1 + 1);
            if gl_retry_ok {
                assert_eq!(numbers(&store), once, "GitLab retry reloads the open review once");
                settle_details(&mut store, &gl.id);
            } else {
                assert_eq!(numbers(&store), before, "failed GitLab retry does not reload the open review");
            }
            land(&mut store, gh_fetch, Forge::Github, parsed_list(vec![gh.clone()], None));
            assert_eq!(numbers(&store), once, "GitHub landing reloads the open review once");
            settle_details(&mut store, &gl.id);
            let gh_retry = store.fetch_of(Forge::Github).expect("GitHub retries");
            land(&mut store, gh_retry, Forge::Github, parsed_list(vec![gh.clone()], None));
            assert_eq!(numbers(&store), once, "GitHub retry does not reload it again");
        }
    }

    fn marks_shrink(gl: Result<QueueResult, String>) {
        use crate::data::models::CommitMark;

        let lists = accounts();
        let (gh0, gh1) = (lists[&Forge::Github].open[0].clone(), lists[&Forge::Github].open[1].clone());
        let (gl_open, gl_missing) = (lists[&Forge::Gitlab].open[0].clone(), lists[&Forge::Gitlab].open[1].clone());
        let (file, sha) = (crate::fixtures::big_diff(1, 1).remove(0), "a".repeat(40));
        let mut p = prefs::Prefs { active_forge: Forge::Github, ..Default::default() };
        for id in [&gl_open.id, &gl_missing.id] {
            p.last_seen.insert(id.clone(), 5.0);
            p.viewed_files.insert(id.clone(), BTreeMap::from([(file.id(), file.digest)]));
            p.commit_marks.insert(id.clone(), BTreeMap::from([(sha.clone(), CommitMark::Viewed)]));
        }
        let mut store = fresh(p);
        for (turn, gh) in [&gh0, &gh1].into_iter().enumerate() {
            let (gl_fetch, gh_fetch) = start(&mut store);
            land(&mut store, gl_fetch, Forge::Gitlab, gl.clone());
            land(&mut store, gh_fetch, Forge::Github, result(&Account { open: vec![gh.clone()], done: vec![], mine: vec![], ..lists[&Forge::Github].clone() }));
            store.select(Some(gh.id.clone()));
            store.set_viewed(true, &file, gh);
            store.set_commit_mark(gh, &sha, Some(CommitMark::Viewed));
            let saved = prefs::get();
            for id in [&gh.id, &gl_open.id, &gl_missing.id] {
                assert!(saved.last_seen.contains_key(id) && saved.viewed_files.contains_key(id) && saved.commit_marks.contains_key(id), "saved {id}");
            }
            if turn == 1 {
                let id = &gh0.id;
                let kept = [saved.last_seen.contains_key(id), saved.viewed_files.contains_key(id), saved.commit_marks.contains_key(id)];
                assert_eq!(kept, [false; 3], "old GitHub marks shrunk");
            }
        }
    }

    #[test]
    fn marks_shrink_with_a_connection_error() {
        let _serial = crate::test_support::serial();
        marks_shrink(Err("connection reset by peer".into()));
    }

    #[test]
    fn marks_shrink_when_glab_is_missing() {
        let _serial = crate::test_support::serial();
        marks_shrink(Err("Couldn’t find glab. Install it".into()));
    }

    #[test]
    fn marks_shrink_when_mine_fails_with_an_open_list() {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let bad = Account { open: vec![lists[&Forge::Gitlab].open[0].clone()], mine_error: Some("no scope".into()), ..lists[&Forge::Gitlab].clone() };
        marks_shrink(result(&bad));
    }

    fn recovering_forge_keeps(check: impl Fn(&Store, &str, &str, bool)) {
        let _serial = crate::test_support::serial();
        let lists = accounts();
        let gl = lists[&Forge::Gitlab].open[0].clone();
        let mut event = crate::fixtures::events().into_iter().find(|e| e.request == gl.id && e.kind != Kind::Closed).expect("a GitLab fixture event");
        event.at = Utc::now() - Duration::days(3);
        let event_id = event.id.clone();
        let p = prefs::Prefs { all_accounts: true, tabs: vec![gl.id.clone()], inbox: vec![event], ..Default::default() };
        let mut store = fresh(p);
        check(&store, &gl.id, &event_id, true);
        let (gl1, gh1) = start(&mut store);
        let mut omitting = lists[&Forge::Gitlab].clone();
        omitting.open.retain(|m| m.id != gl.id);
        let omitted = || result(&omitting);
        land(&mut store, gh1, Forge::Github, Err("connection reset by peer".into()));
        land(&mut store, gl1, Forge::Gitlab, omitted());
        check(&store, &gl.id, &event_id, true);
        let (gl2, gh2) = start(&mut store);
        land(&mut store, gh2, Forge::Github, result(&lists[&Forge::Github]));
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl2));
        check(&store, &gl.id, &event_id, true);
        land(&mut store, gl2, Forge::Gitlab, result(&lists[&Forge::Gitlab]));
        check(&store, &gl.id, &event_id, true);
        let (gl3, gh3) = start(&mut store);
        store.refresh();
        land(&mut store, gl3, Forge::Gitlab, omitted());
        let gl4 = store.fetch_of(Forge::Gitlab).expect("the queued GitLab fetch starts");
        land(&mut store, gh3, Forge::Github, result(&lists[&Forge::Github]));
        let gh4 = store.fetch_of(Forge::Github).expect("the queued GitHub fetch starts");
        check(&store, &gl.id, &event_id, true);
        land(&mut store, gh4, Forge::Github, result(&lists[&Forge::Github]));
        assert_eq!(store.fetch_of(Forge::Gitlab), Some(gl4), "cleanup waits for the queued GitLab result");
        check(&store, &gl.id, &event_id, true);
        land(&mut store, gl4, Forge::Gitlab, omitted());
        assert_eq!(store.fetch_of(Forge::Gitlab), None);
        check(&store, &gl.id, &event_id, false);
    }

    #[test]
    fn recovering_forge_keeps_saved_tab() {
        recovering_forge_keeps(|store, gl, _, kept| {
            assert_eq!(store.tabs.iter().any(|t| t.as_str() == gl), kept, "tab in store");
            assert_eq!(prefs::get().tabs.iter().any(|t| t.as_str() == gl), kept, "tab in prefs");
        });
    }

    #[test]
    fn recovering_forge_keeps_inbox_event() {
        recovering_forge_keeps(|store, _, event, kept| {
            assert_eq!(store.inbox.iter().any(|e| e.id.as_str() == event), kept, "event in store");
            assert_eq!(prefs::get().inbox.iter().any(|e| e.id.as_str() == event), kept, "event in prefs");
        });
    }

    #[test]
    fn commit_marks_on_both_forges_survive_commit_loads_across_queue_landings_and_stop() {
        use crate::data::forge::CommitsRead;
        use crate::data::models::{CommitMark, FilesRead};
        use crate::test_support::commits as real;

        let _serial = crate::test_support::serial();
        let lists = accounts();
        let gl = lists[&Forge::Gitlab].open[0].clone();
        let gh = lists[&Forge::Github].open.iter().find(|m| m.iid == "47").expect("GitHub request 47").clone();
        let sets = [(Forge::Gitlab, real::gitlab()), (Forge::Github, real::github_new())];
        assert_eq!(sets[0].1.item.id, gl.id, "the realistic GitLab id is the fixture's");
        assert_eq!(sets[1].1.item.id, gh.id, "the realistic GitHub id is the fixture's");
        let (gl_view, gl_skip) = (real::sha(101), real::sha(102));
        let (gh_view, gh_skip) = (real::sha(201), real::sha(202));
        let new_sha = real::sha(303);
        let base_marks: BTreeMap<String, BTreeMap<String, CommitMark>> = BTreeMap::from([
            (gl.id.clone(), BTreeMap::from([(gl_view, CommitMark::Viewed), (gl_skip, CommitMark::Skipped)])),
            (gh.id.clone(), BTreeMap::from([(gh_view, CommitMark::Viewed), (gh_skip, CommitMark::Skipped)])),
        ]);

        let run = |trial: bool, state: &str, target: Forge| -> Vec<String> {
            let target_item = if target == Forge::Gitlab { &gl } else { &gh };
            let other = if target == Forge::Gitlab { Forge::Github } else { Forge::Gitlab };
            let mut p = prefs::Prefs { all_accounts: true, experimental_commits_while_loading: trial, ..Default::default() };
            if state == "other-disabled" {
                match other {
                    Forge::Gitlab => p.gitlab_enabled = false,
                    Forge::Github => p.github_enabled = false,
                }
            }
            p.commit_marks = base_marks.clone();
            let saved = serde_json::to_string(&p).expect("serialize prefs");
            let p: prefs::Prefs = serde_json::from_str(&saved).expect("read prefs back");
            assert_eq!(p.commit_marks, base_marks, "{state} {target:?}: saved marks round trip");
            let mut store = fresh(p);
            let (gl_fetch, gh_fetch) = if state == "other-disabled" {
                store.refresh();
                (store.fetch_of(Forge::Gitlab), store.fetch_of(Forge::Github))
            } else {
                let (gl_fetch, gh_fetch) = start(&mut store);
                (Some(gl_fetch), Some(gh_fetch))
            };
            let fetch = |f| match f {
                Forge::Gitlab => gl_fetch.expect("GitLab fetch"),
                Forge::Github => gh_fetch.expect("GitHub fetch"),
            };
            let (_, target_set) = sets.iter().find(|(f, _)| *f == target).expect("target set");
            let full = target_set.full_commits();
            let cut = target_set.cut;
            let waiting = {
                let mut c = target_set.commits.clone();
                for x in &mut c {
                    x.set_files(Vec::new());
                    x.files_read = FilesRead::Waiting;
                }
                c
            };
            let mut trace = Vec::new();
            let check = |store: &Store, expected: &BTreeMap<String, BTreeMap<String, CommitMark>>, stage: &str, trace: &mut Vec<String>| {
                assert_eq!(&store.commit_marks, expected, "{state} {target:?} trial={trial} {stage}: store marks");
                let ephemeral = prefs::get();
                assert_eq!(&ephemeral.commit_marks, expected, "{state} {target:?} trial={trial} {stage}: ephemeral prefs marks");
                let json = prefs::read(|p| serde_json::to_string(p).expect("serialize prefs"));
                let back: prefs::Prefs = serde_json::from_str(&json).expect("read prefs back");
                assert_eq!(&back.commit_marks, expected, "{state} {target:?} trial={trial} {stage}: prefs written and read back");
                trace.push(format!("{stage}: {:?}", back.commit_marks));
            };
            let send = |store: &mut Store, read: CommitsRead| {
                let request = store.commits_request(&target_item.id).expect("the commits request");
                store.bg.send(Msg::Commits { id: target_item.id.clone(), request, read });
                store.poll(0.0);
            };
            let load = |store: &mut Store| store.load_commits_if_needed(target_item, &[]);
            let land_forge = |store: &mut Store, forge: Forge| {
                land(store, fetch(forge), forge, result(&lists[&forge]));
            };
            let new_mark = if target == Forge::Gitlab { CommitMark::Viewed } else { CommitMark::Skipped };
            let mut expected = base_marks.clone();
            match state {
                "other-fetching" => {
                    land_forge(&mut store, target);
                    check(&store, &base_marks, "target landed, other fetching", &mut trace);
                    load(&mut store);
                    send(&mut store, CommitsRead::List(waiting, cut));
                    check(&store, &base_marks, "commit list landed, other fetching", &mut trace);
                    send(&mut store, CommitsRead::Files(full));
                }
                "other-failed" => {
                    land_forge(&mut store, target);
                    land(&mut store, fetch(other), other, Err("other forge offline".into()));
                    check(&store, &base_marks, "target landed, other failed", &mut trace);
                    load(&mut store);
                    send(&mut store, CommitsRead::List(waiting, cut));
                    check(&store, &base_marks, "commit list landed, other failed", &mut trace);
                    send(&mut store, CommitsRead::Files(full));
                }
                "own-fetching" => {
                    land_forge(&mut store, other);
                    check(&store, &base_marks, "other landed, own fetching", &mut trace);
                    load(&mut store);
                    send(&mut store, CommitsRead::List(waiting, cut));
                    check(&store, &base_marks, "commit list landed, own fetching", &mut trace);
                    send(&mut store, CommitsRead::Files(full));
                }
                "own-failed" => {
                    land_forge(&mut store, other);
                    land(&mut store, fetch(target), target, Err("own forge offline".into()));
                    check(&store, &base_marks, "other landed, own failed", &mut trace);
                    load(&mut store);
                    send(&mut store, CommitsRead::List(waiting, cut));
                    check(&store, &base_marks, "commit list landed, own failed", &mut trace);
                    send(&mut store, CommitsRead::Files(full));
                }
                "queue-between" => {
                    load(&mut store);
                    send(&mut store, CommitsRead::List(waiting, cut));
                    check(&store, &base_marks, "commit list landed, both fetching", &mut trace);
                    land_forge(&mut store, other);
                    check(&store, &base_marks, "other queue landed between commit messages", &mut trace);
                    send(&mut store, CommitsRead::Files(full[..100].to_vec()));
                    check(&store, &base_marks, "first files landed, target fetching", &mut trace);
                    land_forge(&mut store, target);
                    check(&store, &base_marks, "target queue landed between commit messages", &mut trace);
                    send(&mut store, CommitsRead::Files(full[100..].to_vec()));
                }
                "stopped" => {
                    land_forge(&mut store, other);
                    load(&mut store);
                    send(&mut store, CommitsRead::List(waiting, cut));
                    check(&store, &base_marks, "commit list landed, own fetching", &mut trace);
                    let old = store.commits_request(&target_item.id).expect("the commits request before stop");
                    store.stop_loading_commits(&target_item.id);
                    store.poll(0.0);
                    check(&store, &base_marks, "commit load stopped, own fetching", &mut trace);
                    store.bg.send(Msg::Commits { id: target_item.id.clone(), request: old, read: CommitsRead::Files(full) });
                    store.poll(0.0);
                }
                "other-disabled" => {
                    land_forge(&mut store, target);
                    check(&store, &base_marks, "target landed, other switched off", &mut trace);
                    load(&mut store);
                    send(&mut store, CommitsRead::List(waiting, cut));
                    check(&store, &base_marks, "commit list landed, other switched off", &mut trace);
                    send(&mut store, CommitsRead::Files(full));
                }
                _ => unreachable!(),
            }
            check(&store, &base_marks, "after the last commit message", &mut trace);
            if state == "stopped" {
                assert!(store.commits.get(&target_item.id).is_none(), "{state} {target:?}: stopped load is gone");
            } else {
                let set = store.commits.get(&target_item.id).and_then(Loadable::value).expect("commit set");
                assert_eq!((set.read(), set.commits.len()), (set.commits.len(), set.commits.len()), "{state} {target:?}: commits finished");
            }
            assert!(
                store.set_commit_mark(target_item, &new_sha, Some(new_mark)),
                "{state} {target:?} trial={trial}: the new mark is accepted after the last landing"
            );
            expected.entry(target_item.id.clone()).or_default().insert(new_sha.clone(), new_mark);
            check(&store, &expected, "after one new mark", &mut trace);
            trace
        };

        for state in ["other-fetching", "other-failed", "own-fetching", "own-failed", "queue-between", "stopped", "other-disabled"] {
            for target in [Forge::Gitlab, Forge::Github] {
                let on = run(true, state, target);
                let off = run(false, state, target);
                assert_eq!(on, off, "{state} {target:?}: trial on and off must not differ");
            }
        }
    }
}

#[test]
fn refresh_retries_incomplete_commits_once() {
    use super::forge::{CommitsRead, Forge};
    use super::prefs;
    use super::store::{Loadable, Msg, Store};
    let _serial = crate::test_support::serial();
    for incomplete in [false, true] {
        prefs::set_ephemeral(Some(prefs::Prefs { github_enabled: true, gitlab_enabled: false, active_forge: Forge::Github, ..prefs::Prefs::default() }));
        let (accounts, ..) = crate::fixtures::load();
        let item = accounts[&Forge::Github].open[0].clone();
        let mut store = Store::default();
        store.bg.inert = true;
        store.accounts.entry(Forge::Github).or_default().open.push(item.clone());
        store.selected_id = Some(item.id.clone());
        let mut commits = crate::fixtures::commits();
        if incomplete {
            commits[0].files[0].missing = true;
        }
        let set = CommitSet::new(commits.clone());
        store.commits.insert(item.id.clone(), Loadable::Loaded(std::rc::Rc::new(set)));
        store.refresh();
        store.load_commits_if_needed(&item, &[]);
        if !incomplete {
            assert_eq!(store.commits_request(&item.id), None, "a complete set is not reloaded");
            assert!(matches!(store.commits.get(&item.id), Some(Loadable::Loaded(_))));
            continue;
        }
        let request = store.commits_request(&item.id).expect("refresh retries an incomplete set");
        assert!(matches!(store.commits.get(&item.id), Some(Loadable::Loading)));
        store.bg.send(Msg::Commits { id: item.id.clone(), request, read: CommitsRead::List(commits, None) });
        store.poll(0.0);
        assert!(matches!(store.commits.get(&item.id), Some(Loadable::Loaded(set)) if set.files[0].missing));
        for _ in 0..5 {
            store.load_commits_if_needed(&item, &[]);
            store.poll(0.0);
        }
        assert_eq!(store.commits_request(&item.id), Some(request), "render and poll do not load it again");
    }
}

#[test]
fn complete_commits_reuse_cache() {
    use super::forge::{CommitCache, with_files};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let commits = crate::fixtures::commits();
    let reads = AtomicUsize::new(0);
    let cache = Mutex::new(CommitCache::default());
    let read = |sha: &str| {
        reads.fetch_add(1, Ordering::Relaxed);
        let mut files = commits[0].files.clone();
        files[0].missing = sha == commits[1].sha;
        Ok((files, false))
    };
    let first = with_files(commits[..2].to_vec(), &cache, &AtomicBool::new(false), read);
    assert_eq!(reads.load(Ordering::Relaxed), 2);
    assert!(first[1].files.iter().any(|f| f.missing));
    let second = with_files(commits[..2].to_vec(), &cache, &AtomicBool::new(false), |_| {
        reads.fetch_add(1, Ordering::Relaxed);
        Ok((commits[0].files.clone(), false))
    });
    assert_eq!(reads.load(Ordering::Relaxed), 3, "only the incomplete commit is read again");
    assert_eq!(second[0].files, first[0].files, "the complete commit comes from the cache");
}

mod github_patches;
mod saved_diff;
mod saved_diff_routes;
