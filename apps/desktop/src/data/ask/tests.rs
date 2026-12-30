use super::citations::{dedent, expand};
use super::model::{AgentModel, EffortOptions, featured, pretty};

fn held(path: Option<&str>, line: Option<&str>, body: &str) -> super::review::Held {
    super::review::Held { path: path.map(Into::into), line: line.map(Into::into), reply_to: None, body: body.into() }
}

#[test]
fn held_comments_attach_with_their_places_and_say_what_they_are() {
    use super::review::{CHECK_REVIEW, attachment};
    assert!(attachment(&[]).is_none(), "nothing held, nothing to attach");
    let mut reply = held(Some("src/a.rs"), Some(":12–18"), "Is this safe?\nSecond line.");
    reply.reply_to = Some("maya".into());
    let a = attachment(&[held(Some("src/a.rs"), Some(":28"), "Rename this."), reply, held(None, None, "Looks good overall.")]).unwrap();
    assert_eq!(a.label, "Your review · 3 comments");
    assert!(a.excerpt.starts_with("These are the 3 comments pending in my review. They are private and not yet sent;"));
    assert!(a.excerpt.contains("1. src/a.rs:28\n    Rename this."));
    assert!(a.excerpt.contains("2. src/a.rs:12–18 (a reply in @maya’s thread)\n    Is this safe?\n    Second line."));
    assert!(a.excerpt.contains("3. On the whole request\n    Looks good overall."));
    assert!(!a.excerpt.contains("Not attached") && !a.excerpt.contains("cut at"));
    assert_eq!(attachment(&[held(None, None, "x")]).unwrap().label, "Your review · 1 comment");
    for part in [
        "comments pending in my review, not yet sent",
        "contradicted by another changed file",
        "existing test",
        "author's reply",
        "at most five findings",
        "file and lines",
        "nothing found",
    ] {
        assert!(CHECK_REVIEW.contains(part), "{part}");
    }
}

#[test]
fn held_comments_are_capped_in_number_and_length_and_the_cut_is_said() {
    use super::review::{MAX_CHARS, MAX_COMMENTS, attachment};
    let many: Vec<_> = (0..MAX_COMMENTS + 3).map(|n| held(Some("a.rs"), Some(&format!(":{}", n + 1)), &format!("note {n}"))).collect();
    let a = attachment(&many).unwrap();
    assert_eq!(a.label, format!("Your review · {MAX_COMMENTS} comments"));
    assert!(a.excerpt.contains(&format!("{MAX_COMMENTS}. a.rs:{MAX_COMMENTS}")));
    assert!(!a.excerpt.contains(&format!("{}. a.rs", MAX_COMMENTS + 1)));
    assert!(a.excerpt.contains("Not attached: 3 more pending comments, past the first 40."));
    let long = attachment(&[held(None, None, &"x".repeat(MAX_CHARS + 500)), held(None, None, &"y".repeat(MAX_CHARS))]).unwrap();
    assert!(long.excerpt.contains(&format!("{} …", "x".repeat(MAX_CHARS))) && !long.excerpt.contains(&"x".repeat(MAX_CHARS + 1)));
    assert!(long.excerpt.contains(&"y".repeat(MAX_CHARS)), "exactly the cap is kept whole");
    assert!(long.excerpt.contains("1 comment cut at 2000 characters."));
}

#[test]
fn citations_fill_from_the_clone() {
    let clone = std::env::temp_dir().join(format!("mrow-selftest-{}", std::process::id()));
    std::fs::create_dir_all(clone.join("src")).unwrap();
    std::fs::write(clone.join("src/a.ts"), "one\ntwo\nthree\nfour\n").unwrap();
    let c = Some(clone.as_path());
    assert_eq!(expand("See:\n```2:3:src/a.ts\n```\nso.", c), "See:\n```src/a.ts lines 2–3\ntwo\nthree\n```\nso.");
    assert_eq!(expand(&format!("```1:1:{}/src/a.ts\nmine\n```", clone.display()), c), "```src/a.ts line 1\nmine\n```");
    assert_eq!(expand("```4:9:src/gone.ts\n```", c), "`gone.ts` · lines 4–9\n");
    assert_eq!(expand("```ts\nlet a = 1\n```", c), "```ts\nlet a = 1\n```");
    assert_eq!(dedent("    a\n      b\n\n    c\n"), "a\n  b\n\nc\n");
    let _ = std::fs::remove_dir_all(&clone);
}

#[test]
fn agent_models_are_named_and_featured() {
    let catalog: Vec<AgentModel> = [
        "auto-smart",
        "claude-opus-4-8",
        "claude-opus-5-5",
        "claude-opus-5",
        "gpt-5.5",
        "claude-sonnet-5-5",
        "claude-haiku-4-5",
        "gemini-3.1-pro",
        "composer-2.5",
    ]
    .iter()
    .map(|id| AgentModel::new(id, ""))
    .collect();
    let ids: Vec<String> = featured(&catalog).into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["auto-smart", "claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-4-5", "composer-2.5"]);
    assert_eq!(AgentModel::new("gemini-3.1-pro", "").family(), "gemini-pro");
    let sonnet = AgentModel::new("claude-sonnet-5-5", "Claude Sonnet 5.5");
    assert_eq!((sonnet.title().as_str(), sonnet.short_title().as_str(), sonnet.maker()), ("Claude Sonnet 5.5", "Sonnet 5.5", "Anthropic"));
    assert_eq!(AgentModel::new("gpt-5.3-codex", "").title(), "GPT-5.3 Codex");
    assert_eq!(pretty("gemini-3.8-flash"), "Gemini 3.8 Flash");
    assert_eq!(pretty("claude-opus-4-8"), "Claude Opus 4.8");
    assert_eq!(pretty("glm-5p3"), "GLM 5p3");
    assert_eq!(AgentModel::base("claude-sonnet-5-5[context=300k,reasoning_effort=high]"), "claude-sonnet-5-5");
}

#[test]
fn effort_is_read_from_config_options() {
    let options = vec![
        serde_json::json!({"id": "model", "category": "model", "currentValue": "gpt-5.5"}),
        serde_json::json!({"id": "reasoning", "category": "thought_level", "currentValue": "medium",
            "options": [{"value": "none", "name": "None"}, {"value": "medium", "name": "Medium"}, {"value": "extra-high", "name": "Extra High"}]}),
        serde_json::json!({"id": "fast", "category": "model_config", "currentValue": "false"}),
    ];
    let (model, effort) = EffortOptions::from(&options).unwrap();
    assert_eq!((model.as_str(), effort.config_id.as_str(), effort.current.as_str()), ("gpt-5.5", "reasoning", "medium"));
    assert_eq!(effort.values.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["None", "Medium", "Extra High"]);
    assert!(EffortOptions::from(&options[..1]).unwrap().1.values.is_empty(), "model without an effort setting");
}

#[test]
fn tool_titles_drop_the_clone_path() {
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join("code/app");
    let title = |t: String| super::tool_title(&serde_json::json!({"title": t}), Some(&home));
    assert_eq!(title("Read code/app/src/x.ts (1 - 9)".into()), "Read src/x.ts (1 - 9)");
    assert_eq!(title(format!("Read {}/src/x.ts", home.display())), "Read src/x.ts");
}

#[test]
fn checkouts_match_remotes() {
    let dir = std::env::temp_dir().join(format!("mrow-clone-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git/config"), "[remote \"origin\"]\n\turl = git@gitlab.com:Fieldnotes/Ledger.git\n").unwrap();
    assert!(super::checkouts::matches(&dir, "fieldnotes/ledger"));
    assert!(!super::checkouts::matches(&dir, "fieldnotes/hooks"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saved_chats_show_only_the_question() {
    let mut chat = super::Chat::new("x");
    chat.stream(super::EntryKind::Question, &format!("context…\n{}\n\nWhy?", super::context::END));
    chat.trim_context();
    assert_eq!(chat.entries.len(), 2);
    assert_eq!(chat.entries[0].kind, super::EntryKind::Context);
    assert_eq!(chat.entries[1].text, "Why?");
}

#[test]
fn models_come_from_settings_or_the_model_list() {
    // opencode: the models are a setting's choices, some in groups.
    let opencode = serde_json::json!({"configOptions": [
        {"id": "model", "category": "model", "currentValue": "openai/gpt-5.5", "options": [
            {"value": "claude-agent/sonnet", "name": "claude-agent/Sonnet 5.5"},
            {"group": "openai", "name": "OpenAI", "options": [{"value": "openai/gpt-5.5", "name": "openai/GPT-5.5"}]}
        ]},
        {"id": "mode", "category": "mode", "currentValue": "build", "options": [{"value": "build", "name": "Build"}, {"value": "plan", "name": "Plan"}]}
    ]});
    let ids: Vec<String> = super::models_in(&opencode).into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["claude-agent/sonnet", "openai/gpt-5.5"]);
}

#[test]
fn tools_follow_one_list() {
    use super::agents::Reach;
    assert_eq!(super::agents::pi_tools(Reach::Read), "read,grep,find,ls");
    assert_eq!(super::agents::pi_tools(Reach::Edit), "read,grep,find,ls,edit,write,bash");
    let claude = super::agents::claude_allowed(Reach::Read);
    assert!(!claude.contains(&"Bash") && !claude.contains(&"Edit") && claude.contains(&"Read"));
    assert!(super::agents::claude_allowed(Reach::Edit).contains(&"Edit"));
    assert_eq!(Reach::from_params(&serde_json::json!({"_meta": {"mrow": {"reach": "edit"}}})), Reach::Edit);
    assert_eq!(Reach::from_params(&serde_json::json!({"cwd": "/"})), Reach::Read);
    assert!(!Reach::Edit.allows("delegate"));
    let oc = super::agents::opencode_permissions();
    assert_eq!((oc["*"].as_str(), oc["bash"].as_str(), oc["grep"].as_str()), (Some("deny"), None, Some("allow")));
    assert_eq!(oc["read"]["*.env"], "deny");
}

#[test]
fn provider_prefixed_models_group_by_maker() {
    let pi = AgentModel::new("anthropic/claude-opus-4-8", "Claude Opus 4.8");
    assert_eq!((pi.maker(), pi.family().as_str(), pi.version()), ("Anthropic", "claude-opus", vec![4, 8]));
    assert_eq!(AgentModel::new("claude-agent/sonnet", "claude-agent/Sonnet 5.5").short_title(), "Sonnet 5.5");
    assert_eq!(AgentModel::new("openai/gpt-6-sol", "").maker(), "OpenAI");
    assert_eq!(AgentModel::new("opencode/big-pickle", "").maker(), "Other");
}

#[test]
fn pi_tool_calls_read_like_the_others() {
    let line = |name: &str, args: serde_json::Value| super::pi::tool_line(name, &args);
    assert_eq!(line("read", serde_json::json!({"path": "src/x.rs"})), ("Read src/x.rs".to_string(), "read"));
    assert_eq!(line("grep", serde_json::json!({"pattern": "fn main", "path": "src"})), ("Grep \"fn main\" in src".to_string(), "search"));
    assert_eq!(line("ls", serde_json::json!({})), ("List".to_string(), "search"));
}

#[test]
fn steering_stops_the_turn_and_sends_next() {
    use super::{AskStore, EntryKind, Msg, Phase};
    let mut ask = AskStore { remembers_sessions: false, offline: true, ..AskStore::default() };
    ask.insert_fixture("mr", None, vec![(EntryKind::Question, "Why?", 5.0), (EntryKind::Answer, "Because", 1.0)], Phase::Working);
    ask.steer("mr", "  Look at the tests instead ");
    ask.steer("mr", "and the docs");
    assert_eq!(ask.chat("mr").unwrap().steer.as_deref(), Some("Look at the tests instead\n\nand the docs"));
    ask.chat_mut("mr").draft = rune::TextEdit::new("half typed");
    ask.land(Msg::Answered { chat: "mr".into(), generation: 0, stop: Some("cancelled".into()) });
    let chat = ask.chat("mr").unwrap();
    let texts: Vec<_> = chat.entries.iter().filter(|e| e.kind != EntryKind::Context).map(|e| (e.kind.clone(), e.text.as_str())).collect();
    assert_eq!(&texts[2..], [(EntryKind::Note, "Interrupted"), (EntryKind::Question, "Look at the tests instead\n\nand the docs")]);
    assert_eq!((chat.phase, chat.steer.is_none(), chat.draft.text.as_str()), (Phase::Starting, true, "half typed"));
}

#[test]
fn stopping_returns_a_steer_to_the_composer() {
    use super::{AskStore, EntryKind, Phase};
    let mut ask = AskStore { remembers_sessions: false, offline: true, ..AskStore::default() };
    ask.insert_fixture("mr", None, vec![(EntryKind::Question, "Why?", 5.0)], Phase::Working);
    ask.steer("mr", "Actually, never mind");
    ask.stop("mr");
    let chat = ask.chat("mr").unwrap();
    assert_eq!((chat.steer.is_none(), chat.draft.text.as_str()), (true, "Actually, never mind"));
}

#[test]
fn stopping_while_the_checkout_is_made_drops_the_question() {
    let _serial = crate::test_support::serial();
    use super::{AskStore, EntryKind, Msg, Phase, Reach, workspace::Workspace};
    crate::data::prefs::set_ephemeral(None);
    let mut store = AskStore { remembers_sessions: false, ..AskStore::default() };
    store.ask("x", "Fix the threads");
    let chat = store.chat_mut("x");
    chat.reach = Reach::Edit;
    chat.prepares = 1;
    chat.preparing = Some(1);
    assert!(chat.stoppable() && chat.preparing());
    store.stop("x");
    let chat = store.chat("x").unwrap();
    assert_eq!(chat.phase, Phase::Idle);
    assert!(chat.pending.is_none() && !chat.stoppable() && chat.preparing.is_none());
    assert_eq!(chat.entries.iter().map(|e| e.kind.clone()).collect::<Vec<_>>(), [EntryKind::Question, EntryKind::Note]);

    let (generation, before) = (chat.generation, chat.entries.len());
    let late = |folder: &str| Workspace { folder: folder.into(), detached_from: None, at_tip: false };
    store.land(Msg::Workspace { chat: "x".into(), generation, prepare: 1, result: Ok(late("/tmp/mrow-late")) });
    store.land(Msg::Workspace { chat: "x".into(), generation, prepare: 1, result: Err("Couldn't check out x".into()) });
    let chat = store.chat("x").unwrap();
    assert_eq!((chat.workspace.is_none(), chat.reach, chat.entries.len(), chat.phase), (true, Reach::Edit, before, Phase::Idle));

    store.ask("x", "Fix the threads, please");
    let chat = store.chat_mut("x");
    chat.prepares = 2;
    chat.preparing = Some(2);
    store.land(Msg::Workspace { chat: "x".into(), generation, prepare: 1, result: Ok(late("/tmp/mrow-late")) });
    let chat = store.chat("x").unwrap();
    assert_eq!((chat.preparing, chat.workspace.is_none()), (Some(2), true));
    store.land(Msg::Workspace { chat: "x".into(), generation, prepare: 2, result: Ok(late("/tmp/mrow-fresh")) });
    let chat = store.chat("x").unwrap();
    assert_eq!(chat.preparing, None);
    assert_eq!(chat.workspace.as_ref().map(|w| w.folder.as_path()), Some(std::path::Path::new("/tmp/mrow-fresh")));
}

#[test]
fn a_saved_checkout_thats_gone_starts_over_to_read() {
    let _serial = crate::test_support::serial();
    use super::{AskStore, EntryKind, Msg, Phase, Reach, agents::AgentKind};
    crate::data::prefs::set_ephemeral(None);
    let mut store = AskStore { remembers_sessions: false, offline: true, ..AskStore::default() };
    let saved = Some((AgentKind::Claude, "s1".to_string(), Some("/tmp/mrow-gone-for-good".into())));
    store.land(Msg::Checkout { chat: "x".into(), path: Some("/tmp/mrow-clone".into()), saved, reopened: None });
    let chat = store.chat("x").unwrap();
    assert_eq!((chat.reach, chat.workspace.is_none(), chat.session.is_none(), chat.phase), (Reach::Read, true, true, Phase::Idle));
    assert_eq!(chat.folder(), Some(std::path::Path::new("/tmp/mrow-clone")));
    assert!(chat.entries.iter().any(|e| e.kind == EntryKind::Note && e.text.contains("is gone")));
    assert!(!chat.edits(), "it says it only reads, and does");
}

#[test]
fn a_saved_checkout_on_another_branch_reopens_there_to_read() {
    let _serial = crate::test_support::serial();
    use super::{AskStore, EntryKind, Msg, Reach, agents::AgentKind};
    crate::data::prefs::set_ephemeral(None);
    let moved = std::env::temp_dir().join(format!("mrow-moved-{}", std::process::id()));
    std::fs::create_dir_all(&moved).unwrap();
    let mut store = AskStore { remembers_sessions: false, offline: true, ..AskStore::default() };
    let saved = Some((AgentKind::Claude, "s1".to_string(), Some(moved.clone())));
    store.land(Msg::Checkout { chat: "x".into(), path: Some("/tmp/mrow-clone".into()), saved, reopened: None });
    let chat = store.chat("x").unwrap();
    assert_eq!((chat.reach, chat.workspace.is_none(), chat.session.as_deref(), chat.reopening), (Reach::Read, true, Some("s1"), true));
    for msg in store.rx.try_iter().collect::<Vec<_>>() {
        store.land(msg);
    }
    let chat = store.chat("x").unwrap();
    assert!(chat.session.is_none() && !chat.reopening);
    assert_eq!(chat.entries.len(), 1);
    assert!(chat.entries[0].kind == EntryKind::Note && chat.entries[0].text.contains("only reads"));
    let _ = std::fs::remove_dir_all(moved);
}

#[test]
fn opencode_only_reads() {
    let _serial = crate::test_support::serial();
    use super::{AskStore, Reach, agents::AgentKind};
    crate::data::prefs::set_ephemeral(None);
    crate::data::prefs::update(|p| p.ask_can_edit = true);
    let mut store = AskStore { remembers_sessions: false, offline: true, ..AskStore::default() };
    for (agent, edits) in [(AgentKind::Opencode, false), (AgentKind::Claude, true)] {
        let chat = store.chat_mut(agent.raw());
        (chat.agent, chat.mine, chat.checkout, chat.checkout_looked) = (agent, true, Some("/tmp/mrow-clone".into()), true);
        assert_eq!((chat.edits(), chat.agent_only_reads()), (edits, !edits), "{agent:?}");
        store.agent = agent;
        store.ask(agent.raw(), "Fix it");
        assert_eq!(store.chat(agent.raw()).unwrap().reach, if edits { Reach::Edit } else { Reach::Read });
    }
    crate::data::prefs::update(|p| p.ask_can_edit = false);
}

#[test]
fn comments_are_taken_out_of_what_a_chat_is_told_and_one_that_never_closes_stays() {
    let slowly = |text: &str| {
        let mut text = text.to_string();
        while let Some(start) = text.find("<!--")
            && let Some(end) = text[start..].find("-->")
        {
            text.replace_range(start..start + end + 3, "");
        }
        text
    };
    let strip = super::context::strip_comments;
    assert_eq!(strip("a <!-- b --> c <!-- d"), "a  c <!-- d");
    let pieces = ["<!--", "-->", "<!", "--", "-", ">", "<", "!", "a", " \n"];
    for n in 0..100_000 {
        let text: String = (0..5).map(|at| pieces[n / 10_usize.pow(at) % 10]).collect();
        assert_eq!(strip(&text), slowly(&text), "{text:?}");
    }
}

#[test]
fn models_that_load_forget_the_earlier_failures() {
    let _serial = crate::test_support::serial();
    use super::{AskStore, Msg, agents::AgentKind};
    crate::data::prefs::set_ephemeral(None);
    let mut store = AskStore { remembers_sessions: false, offline: true, ..AskStore::default() };
    super::set_wall(Some(1000.0));
    for _ in 0..3 {
        store.land(Msg::ModelsLoaded(AgentKind::Cursor, Err("no".into())));
    }
    assert_eq!(store.roster(AgentKind::Cursor).retry_at, 1008.0);
    store.land(Msg::ModelsLoaded(AgentKind::Cursor, Ok(())));
    store.land(Msg::ModelsLoaded(AgentKind::Cursor, Err("no".into())));
    assert_eq!(store.roster(AgentKind::Cursor).retry_at, 1002.0);
    super::set_wall(None);
}

#[test]
fn my_pending_comments_stay_out_of_what_a_chat_is_told() {
    let (accounts, _, _) = crate::fixtures::load();
    let item = accounts[&crate::data::forge::Forge::Gitlab].open[0].clone();
    let thread = |held: &[usize]| {
        let mut thread = crate::fixtures::inbox_reply();
        held.iter().for_each(|&n| thread.notes[n].pending = true);
        thread
    };
    let told = |threads: &[crate::data::models::Discussion]| super::context::build(&item, &[], threads, None, None);
    let (asked, answered) = ("Does this count rows it would skip?", "The summary prints the number of rows");

    let sent = told(&[thread(&[])]);
    assert!(sent.text.contains(asked) && sent.text.contains(answered) && !sent.text.contains("pending"));

    let reply = told(&[thread(&[1])]);
    assert!(reply.text.contains(asked) && !reply.text.contains(answered), "{}", reply.text);
    assert!(reply.text.contains("I also have 1 comment pending in my review. It isn’t sent yet"));
    let whole = told(&[thread(&[0, 1])]);
    assert!(!whole.text.contains(asked) && !whole.text.contains(answered), "{}", whole.text);
    assert_eq!(whole.threads, 0);
    assert!(whole.text.contains("## Discussion (0 threads)") && whole.text.contains("I also have 2 comments pending"));
}
