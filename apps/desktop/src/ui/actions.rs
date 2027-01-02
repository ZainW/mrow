use std::collections::BTreeMap;

use rune::{MenuItem, Tx};

use crate::app::App;
use crate::data::mine::Standing;
use crate::data::prefs;
use crate::data::store::QueueMode;
use crate::ui::detail::hunks::Command as DiffCommand;
use crate::ui::detail::{Jump, Tab};

pub fn refresh(s: &mut App, _: &mut Tx) {
    s.store.refresh();
}

pub fn show_settings(s: &mut App, tx: &mut Tx) {
    tx.animated();
    s.settings = crate::app::SettingsDraft::load();
    s.settings_open = true;
    tx.focus_when_shown(s.settings_tab.key(), false);
}

pub fn toggle_ask(s: &mut App, tx: &mut Tx) {
    if s.store.selected().is_none() {
        return;
    }
    tx.animated();
    let visible = !s.ask_visible;
    s.set_ask_visible(visible);
    if visible {
        crate::ui::ask::focus_composer(tx);
    }
}

pub fn new_chat(s: &mut App, tx: &mut Tx) {
    let Some(id) = s.store.selected_id.clone() else { return };
    if s.ask_visible {
        tx.instant();
    } else {
        tx.animated();
    }
    s.ask.new_chat(&id);
    s.set_ask_visible(true);
    crate::ui::ask::focus_composer(tx);
}

pub fn choose_model(s: &mut App, tx: &mut Tx) {
    let Some(id) = s.store.selected_id.clone() else { return };
    tx.instant();
    s.set_ask_visible(true);
    crate::ui::ask::open_model_menu(s, tx, &id);
}

pub fn toggle_sidebar(s: &mut App, tx: &mut Tx) {
    tx.animated();
    let v = !s.sidebar_visible;
    s.set_sidebar_visible(v);
    s.inbox_open &= v;
}

pub fn focus_filter(s: &mut App, tx: &mut Tx) {
    if crate::data::first_run::rows(&s.store).is_some() {
        return;
    }
    if !s.sidebar_visible || s.settings_open {
        tx.animated();
    } else {
        tx.instant();
    }
    if !s.sidebar_visible {
        s.set_sidebar_visible(true);
    }
    crate::ui::settings::close(s, tx);
    tx.focus_when_shown("filter", true);
    s.filter.set_selection(0, s.filter.text.len());
}

pub fn find(s: &mut App, tx: &mut Tx) {
    if crate::ui::detail::find::enabled() && crate::ui::pipeline::refocus_find(s, tx) {
        return;
    }
    if !crate::ui::detail::find::open(s, tx) {
        focus_filter(s, tx);
    }
}

fn find_step(s: &mut App, tx: &mut Tx, forward: bool) {
    if !crate::ui::pipeline::step_focused_find(s, tx, forward) && crate::ui::detail::find::enabled() {
        crate::ui::detail::find::step(s, tx, forward);
    }
}

fn find_next(s: &mut App, tx: &mut Tx) {
    find_step(s, tx, true);
}

fn find_previous(s: &mut App, tx: &mut Tx) {
    find_step(s, tx, false);
}

pub fn open_in_browser(s: &mut App, tx: &mut Tx) {
    if let Some(item) = s.store.selected() {
        let _ = tx.open_url(&item.web_url);
    }
}

pub fn copy_link(s: &mut App, tx: &mut Tx) {
    let Some(url) = s.store.selected().map(|m| m.web_url.clone()) else { return };
    tx.copy(url);
    s.store.show("Copied link");
}

pub fn copy(s: &mut App, tx: &mut Tx, value: String) {
    tx.copy(value);
    s.store.show("Copied");
}

pub fn approve(s: &mut App, tx: &mut Tx) {
    let Some(item) = s.store.selected().cloned() else { return };
    if s.store.pending_count(&item) > 0 {
        if s.review_panel.is_none() {
            review(s, tx);
        } else if crate::ui::detail::approves(&item, s.store.is_mine(&item)) {
            tx.focus_when_shown_in("review-panel", crate::ui::detail::outbox::verdict_key(crate::data::models::Verdict::Approve), true);
        }
    } else if item.is_open() && s.store.busy.is_none() {
        s.store.approve(&item);
    }
}

pub fn review(s: &mut App, tx: &mut Tx) {
    let Some(item) = s.store.selected().cloned() else { return };
    tx.animated();
    if s.review_panel.take().is_some() || !crate::ui::detail::offers_review(s, &item) {
        return;
    }
    s.review_panel = Some(item.id);
    tx.focus_when_shown("review-summary", false);
}

pub fn mark_all_read(s: &mut App, _: &mut Tx) {
    s.store.mark_all_seen();
}

pub fn next_item(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.store.select_offset(1);
    reveal(s, tx);
}

pub fn previous_item(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.store.select_offset(-1);
    reveal(s, tx);
}

fn reveal(s: &App, tx: &mut Tx) {
    if let Some(id) = &s.store.selected_id {
        tx.scroll_into_view(format!("rows/{id}"));
    }
}

pub fn keep_in_tab(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if let Some(id) = s.store.selected_id.clone() {
        s.store.open_tab(&id, true);
    }
}

pub fn close_tab(s: &mut App, tx: &mut Tx) {
    if s.settings_open {
        tx.animated();
        crate::ui::settings::close(s, tx);
    } else if let Some(id) = s.store.selected_id.clone() {
        tx.instant();
        s.store.close_tab(&id);
    } else {
        tx.close_window();
    }
}

pub fn close_other_tabs(s: &mut App, tx: &mut Tx) {
    tx.instant();
    if let Some(id) = s.store.selected_id.clone() {
        s.store.close_other_tabs(&id);
    }
}

pub fn next_tab(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.store.select_tab(1);
}

pub fn previous_tab(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.store.select_tab(-1);
}

fn mode(s: &mut App, tx: &mut Tx, mode: QueueMode) {
    tx.instant();
    s.store.set_mode(mode);
}

fn mine_filter(s: &mut App, tx: &mut Tx, standing: Option<Standing>) {
    tx.instant();
    s.store.mine_filter = standing;
}

fn account(s: &mut App, tx: &mut Tx, index: usize) {
    tx.instant();
    let forges = s.store.forges();
    if let Some(f) = forges.get(index) {
        s.store.switch_forge(*f);
    }
}

fn all_accounts(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.store.set_all_accounts(true);
}

fn detail_tab(s: &mut App, tx: &mut Tx, tab: Tab) {
    crate::ui::detail::go(s, tx, Jump::Tab(tab));
}

fn next_file(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::step(s, tx, 1);
}

fn previous_file(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::step(s, tx, -1);
}

fn next_commit(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::step_commit(s, tx, 1);
}

fn previous_commit(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::step_commit(s, tx, -1);
}

fn next_open_thread(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::step_thread(s, tx, true, true);
}

fn previous_open_thread(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::step_thread(s, tx, false, true);
}

fn next_thread(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::step_thread(s, tx, true, false);
}

fn previous_thread(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::step_thread(s, tx, false, false);
}

fn toggle_viewed(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::toggle_viewed(s, tx);
}

fn show_all_files(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::show_all_files(s, tx);
}

fn reply(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::reply_to_picked(s, tx);
}

fn fold_thread(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::fold_picked(s, tx);
}

fn fold_threads(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::fold_all(s, tx, false);
}

fn unfold_threads(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::fold_all(s, tx, true);
}

fn comment(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::write_comment(s, tx);
}

fn resolve_thread(s: &mut App, tx: &mut Tx) {
    crate::ui::detail::resolve_picked(s, tx);
}

pub fn check_for_updates(s: &mut App, _: &mut Tx) {
    if let Some(line) = s.updater.check_now() {
        s.store.show(&line);
    }
}

pub fn restart_to_update(s: &mut App, tx: &mut Tx) {
    let Some(ready) = s.updater.ready().cloned() else { return };
    if let Err(e) = crate::data::update::install(&ready) {
        s.store.show(&e);
        return;
    }
    #[cfg(target_os = "macos")]
    tx.relaunch();
    #[cfg(not(target_os = "macos"))]
    match crate::data::update::start_replacement() {
        Ok(()) => tx.quit(),
        Err(e) => s.store.show(&format!("Mrow {} is in place; {e}. Quit and open it again.", ready.version)),
    }
}

pub fn release_notes(s: &mut App, tx: &mut Tx) {
    let url = s.updater.ready().map_or_else(|| format!("{}/tag/v{}", crate::data::update::RELEASES, crate::data::update::VERSION), |r| r.notes_url.clone());
    let _ = tx.open_url(&url);
}

fn hold_selected(s: &mut App, tx: &mut Tx, picked: &str) {
    let Some(item) = s.store.selected().cloned() else { return };
    let held = s.store.hold_of(&item.id).map(|h| h.hold);
    let fits = match picked {
        "unsnooze" => held.is_some_and(|h| !h.muted()),
        "unmute" => held.is_some_and(|h| h.muted()),
        _ => !held.is_some_and(|h| h.muted()) && s.store.can_snooze(&item),
    };
    if fits {
        crate::ui::menus::run_snooze(s, tx, &item.id, picked);
    } else if picked == "unsnooze" || picked == "unmute" {
        s.store.show(if picked == "unmute" { "It isn’t muted." } else { "It isn’t snoozed." });
    } else if held.is_some_and(|h| h.muted()) {
        s.store.show("It’s muted. Unmute it first.");
    } else {
        let noun = item.kind().noun();
        s.store.show(&cannot_snooze(noun));
    }
}

fn cannot_snooze(noun: &str) -> String {
    format!("Only reviews waiting on you and your own open {noun}s can be snoozed.")
}

pub fn snooze_until_tomorrow(s: &mut App, tx: &mut Tx) {
    hold_selected(s, tx, "snooze-morning");
}

pub fn snooze_until_it_changes(s: &mut App, tx: &mut Tx) {
    hold_selected(s, tx, "snooze-change");
}

pub fn snooze_until_a_date(s: &mut App, tx: &mut Tx) {
    if !crate::ui::snooze_date::enabled() {
        return s.store.show(crate::ui::snooze_date::TURN_ON);
    }
    hold_selected(s, tx, crate::ui::snooze_date::PICK);
}

pub fn unsnooze(s: &mut App, tx: &mut Tx) {
    hold_selected(s, tx, "unsnooze");
}

pub fn review_again(s: &mut App, tx: &mut Tx) {
    let Some(id) = s.store.selected().filter(|m| s.store.waits(m)).map(|m| m.id.clone()) else {
        s.store.show("It isn’t waiting on its author.");
        return;
    };
    tx.instant();
    s.store.review_again(&id);
}

pub fn mute(s: &mut App, tx: &mut Tx) {
    hold_selected(s, tx, "mute");
}

pub fn unmute(s: &mut App, tx: &mut Tx) {
    hold_selected(s, tx, "unmute");
}

pub fn cycle_diff_view(_: &mut App, tx: &mut Tx) {
    tx.instant();
    prefs::update(|p| p.diff_mode = p.diff_mode.next());
}

pub fn toggle_drafts(_: &mut App, _: &mut Tx) {
    prefs::update(|p| p.show_drafts = !p.show_drafts);
}

struct Command {
    menu: Option<&'static str>,
    id: &'static str,
    title: &'static str,
    keys: Option<&'static str>,
    other: Option<&'static str>,
    run: fn(&mut App, &mut Tx),
}

const fn sep(menu: &'static str) -> Command {
    Command { menu: Some(menu), id: "", title: "", keys: None, other: None, run: |_, _| {} }
}

const fn cmd(menu: Option<&'static str>, id: &'static str, title: &'static str, keys: Option<&'static str>, run: fn(&mut App, &mut Tx)) -> Command {
    Command { menu, id, title, keys, other: None, run }
}

const F: Option<&str> = Some("File");
const V: Option<&str> = Some("View");
const R: Option<&str> = Some("Review");
const W: Option<&str> = Some("Window");

const COMMANDS: &[Command] = &[
    cmd(None, "settings", "Settings…", Some("cmd+comma"), show_settings),
    cmd(None, "check-updates", "Check for Updates…", None, check_for_updates),
    cmd(None, "whats-new", "What’s New…", None, crate::ui::whats_new::show),
    cmd(F, "filter", "Filter", Some("cmd+k"), focus_filter),
    cmd(F, "find", "Find", Some("cmd+f"), find),
    cmd(F, "find-next", "Find Next", Some("cmd+g"), find_next),
    cmd(F, "find-previous", "Find Previous", Some("cmd+shift+g"), find_previous),
    sep("File"),
    cmd(F, "keep", "Keep Open in Tab", Some("cmd+t"), keep_in_tab),
    cmd(F, "open-window", "Open in New Window", Some("cmd+alt+o"), crate::ui::windows::open_selected),
    cmd(F, "close-tab", "Close Tab", Some("cmd+w"), close_tab),
    cmd(F, "close-others", "Close Other Tabs", Some("cmd+alt+w"), close_other_tabs),
    cmd(V, "palette", "Command Palette…", Some("cmd+shift+p"), crate::ui::palette::toggle),
    sep("View"),
    cmd(V, "mode-0", "To review", Some("cmd+1"), |s, tx| mode(s, tx, QueueMode::ToReview)),
    cmd(V, "mode-1", "Reviewed", Some("cmd+2"), |s, tx| mode(s, tx, QueueMode::Reviewed)),
    cmd(V, "mode-2", "Mine", Some("cmd+3"), |s, tx| mode(s, tx, QueueMode::Mine)),
    cmd(V, "mode-3", "Done", Some("cmd+4"), |s, tx| mode(s, tx, QueueMode::Done)),
    cmd(V, "mine-all", "Show Mine: All", None, |s, tx| mine_filter(s, tx, None)),
    cmd(V, "mine-ready", "Show Mine: Ready", None, |s, tx| mine_filter(s, tx, Some(Standing::Ready))),
    cmd(V, "mine-needs-you", "Show Mine: Needs You", None, |s, tx| mine_filter(s, tx, Some(Standing::NeedsYou))),
    cmd(V, "mine-waiting", "Show Mine: Waiting", None, |s, tx| mine_filter(s, tx, Some(Standing::Waiting))),
    cmd(V, "mine-draft", "Show Mine: Draft", None, |s, tx| mine_filter(s, tx, Some(Standing::Draft))),
    sep("View"),
    Command { other: Some("alt+1"), ..cmd(V, "account-0", "Account 1", Some("ctrl+1"), |s, tx| account(s, tx, 0)) },
    Command { other: Some("alt+2"), ..cmd(V, "account-1", "Account 2", Some("ctrl+2"), |s, tx| account(s, tx, 1)) },
    Command { other: Some("alt+0"), ..cmd(V, "account-all", "All Accounts", Some("ctrl+0"), all_accounts) },
    sep("View"),
    cmd(V, "go-overview", "Overview", Some("cmd+alt+1"), |s, tx| detail_tab(s, tx, Tab::Overview)),
    cmd(V, "go-changes", "Changes", Some("cmd+alt+2"), |s, tx| detail_tab(s, tx, Tab::Changes)),
    cmd(V, "go-conversation", "Conversation", Some("cmd+alt+3"), |s, tx| detail_tab(s, tx, Tab::Conversation)),
    // The keys through a review, all plain letters matched in `on_key` on every platform (see
    // `LETTERS`): a menu key equivalent would take the letter from text fields.
    cmd(V, "next-file", "Next File", None, next_file),
    cmd(V, "previous-file", "Previous File", None, previous_file),
    cmd(V, "next-commit", "Next Commit", None, next_commit),
    cmd(V, "previous-commit", "Previous Commit", None, previous_commit),
    cmd(V, "next-open-thread", "Next Open Thread", None, next_open_thread),
    cmd(V, "previous-open-thread", "Previous Open Thread", None, previous_open_thread),
    cmd(V, "next-thread", "Next Thread", None, next_thread),
    cmd(V, "previous-thread", "Previous Thread", None, previous_thread),
    cmd(V, "toggle-viewed", "Toggle File Viewed", None, toggle_viewed),
    cmd(V, "show-all-files", "Show All Files", None, show_all_files),
    cmd(V, "reply", "Reply to Thread", None, reply),
    cmd(V, "resolve-thread", "Resolve Thread", None, resolve_thread),
    cmd(V, "fold-thread", "Fold Thread", None, fold_thread),
    cmd(V, "fold-threads", "Fold All Threads", None, fold_threads),
    cmd(V, "unfold-threads", "Unfold All Threads", None, unfold_threads),
    cmd(V, "comment", "Write a Comment", None, comment),
    cmd(V, "next-hunk", "Next Hunk", None, |s, tx| DiffCommand::Step(true).run(s, tx)),
    cmd(V, "previous-hunk", "Previous Hunk", None, |s, tx| DiffCommand::Step(false).run(s, tx)),
    cmd(V, "fold-file", "Fold File", None, |s, tx| DiffCommand::Fold(true).run(s, tx)),
    cmd(V, "unfold-file", "Unfold File", None, |s, tx| DiffCommand::Fold(false).run(s, tx)),
    cmd(V, "context-above", "Show Context Above", None, |s, tx| DiffCommand::ContextAbove.run(s, tx)),
    cmd(V, "context-below", "Show Context Below", None, |s, tx| DiffCommand::ContextBelow.run(s, tx)),
    cmd(V, "context-all", "Show All Context in File", None, |s, tx| DiffCommand::ContextAll.run(s, tx)),
    cmd(V, "comment-hunk", "Comment on This Hunk’s First Changed Line", None, |s, tx| DiffCommand::Comment.run(s, tx)),
    cmd(V, "copy-file-path", "Copy File Path", None, |s, tx| DiffCommand::CopyPath.run(s, tx)),
    cmd(V, "go-back", "Go Back", Some("cmd+bracketleft"), crate::ui::detail::history::back),
    cmd(V, "ask-hunk", "Ask About This Hunk", None, |s, tx| crate::ui::detail::guide::ask_hunk(s, tx, false)),
    cmd(V, "explain-hunk", "Explain This Hunk", None, |s, tx| crate::ui::detail::guide::ask_hunk(s, tx, true)),
    sep("View"),
    cmd(V, "sidebar", "Toggle Sidebar", Some("cmd+ctrl+s"), toggle_sidebar),
    cmd(V, "ask", "Ask an Agent", Some("cmd+l"), toggle_ask),
    cmd(V, "new-chat", "New Chat", Some("cmd+shift+l"), new_chat),
    cmd(V, "choose-model", "Choose Model…", Some("cmd+alt+l"), choose_model),
    cmd(V, "inbox", "Inbox", Some("cmd+shift+i"), crate::ui::inbox::toggle),
    cmd(V, "toasts", "Go to the Message", None, crate::ui::toasts::focus),
    cmd(V, "insights", "Insights", None, crate::ui::insights::show),
    cmd(V, "drafts", "Show Drafts", None, toggle_drafts),
    cmd(V, "diff-view", "Cycle Diff View", None, cycle_diff_view),
    cmd(V, "refresh", "Refresh", Some("cmd+r"), refresh),
    cmd(R, "next", "Next Review", Some("cmd+alt+bracketright"), next_item),
    cmd(R, "previous", "Previous Review", Some("cmd+alt+bracketleft"), previous_item),
    cmd(R, "next-in-stack", "Next in Stack", None, |s, tx| crate::ui::stack::step(s, tx, crate::data::stack::Direction::Above)),
    cmd(R, "previous-in-stack", "Previous in Stack", None, |s, tx| crate::ui::stack::step(s, tx, crate::data::stack::Direction::Below)),
    sep("Review"),
    cmd(R, "open", "Open in Browser", Some("cmd+o"), open_in_browser),
    cmd(R, "copy-link", "Copy Link", Some("cmd+shift+c"), copy_link),
    cmd(R, "approve", "Approve", Some("cmd+shift+a"), approve),
    cmd(R, "review", "Finish Review…", Some("cmd+shift+r"), review),
    sep("Review"),
    cmd(R, "edit-title", "Edit Title and Description", None, crate::ui::manage::edit_title),
    cmd(R, "edit-reviewers", "Edit Reviewers…", None, crate::ui::manage::edit_reviewers),
    cmd(R, "ask-again", "Ask Reviewers Again", None, crate::ui::manage::ask_again),
    cmd(R, "update-branch", "Update Branch", None, crate::ui::manage::update_branch),
    cmd(R, "close-request", "Close Without Merging…", None, crate::ui::manage::close),
    cmd(R, "reopen", "Reopen", None, crate::ui::manage::reopen),
    sep("Review"),
    cmd(R, "snooze-morning", "Snooze Until Morning", Some("cmd+shift+s"), snooze_until_tomorrow),
    cmd(R, "snooze-change", "Snooze Until It Changes", None, snooze_until_it_changes),
    cmd(R, crate::ui::snooze_date::PICK, "Snooze Until a Date…", None, snooze_until_a_date),
    cmd(R, "unsnooze", "Unsnooze", None, unsnooze),
    cmd(R, "review-again", "Review Again", None, review_again),
    cmd(R, "mute", "Mute", None, mute),
    cmd(R, "unmute", "Unmute", None, unmute),
    // ⌘Z, matched in `on_key` like the review letters: as a menu key equivalent it would take
    // the key from text fields, which undo typing with it.
    cmd(R, "undo", "Undo Snooze or Mute", None, crate::ui::toasts::undo),
    sep("Review"),
    cmd(R, "mark-read", "Mark All as Read", None, mark_all_read),
    cmd(W, "next-tab", "Show Next Tab", Some("cmd+shift+bracketright"), next_tab),
    cmd(W, "previous-tab", "Show Previous Tab", Some("cmd+shift+bracketleft"), previous_tab),
];

const FIND_STEPS: [&str; 2] = ["find-next", "find-previous"];

fn switched_off(p: &prefs::Prefs, id: &str) -> bool {
    match id {
        id if FIND_STEPS.contains(&id) => !(p.experimental_find || p.experimental_log_search),
        "insights" => !p.experimental_insights,
        crate::ui::snooze_date::PICK => !p.experimental_snooze_date,
        _ => false,
    }
}

fn turn_on(id: &str) -> &'static str {
    match id {
        "insights" => "Turn on Insights in Settings → Experimental.",
        crate::ui::snooze_date::PICK => crate::ui::snooze_date::TURN_ON,
        _ => "Turn on Find in a review in Settings → Experimental.",
    }
}

pub struct Listed {
    pub id: &'static str,
    pub title: String,
    pub keys: Option<rune::Shortcut>,
    pub run: fn(&mut App, &mut Tx),
}

pub fn listed(s: &App) -> Vec<Listed> {
    COMMANDS
        .iter()
        .filter(|c| !c.id.is_empty() && c.id != "palette" && not_now(s, c.id).is_none())
        .map(|c| Listed { id: c.id, title: title(s, c), keys: keys_for(c.id), run: c.run })
        .collect()
}

fn title(s: &App, c: &Command) -> String {
    let account = match c.id {
        "account-0" => 0,
        "account-1" => 1,
        "account-all" => return "Show All Accounts".into(),
        "snooze-morning" => return format!("Snooze Until {}", crate::data::snooze::morning_word(&chrono::Local::now())),
        "mode-0" | "mode-1" | "mode-2" | "mode-3" => return format!("Show {}", c.title),
        "go-overview" | "go-changes" | "go-conversation" => return format!("Show {}", c.title),
        "inbox" => return "Show Inbox".into(),
        "insights" => return "Show Insights".into(),
        "filter" => return "Filter the List".into(),
        "find" if crate::ui::detail::find::offered_from_palette(s) => return "Find in Review".into(),
        "find" => return "Find in the List".into(),
        "undo" => return crate::ui::toasts::undo_title(s).unwrap_or_else(|| c.title.to_string()),
        "resolve-thread" if crate::ui::detail::picked_is_resolved(s) == Some(true) => return "Unresolve Thread".into(),
        _ => return crate::ui::windows::command_title(s, c.id).unwrap_or(c.title).to_string(),
    };
    s.store.forges().get(account).map_or_else(|| c.title.to_string(), |f| format!("Switch to {}", f.name()))
}

fn letter_keys(id: &str) -> Option<&'static str> {
    match id {
        "undo" => Some("mod+z"),
        "next-file" => Some("j"),
        "previous-file" => Some("k"),
        "next-hunk" => Some("l"),
        "previous-hunk" => Some("h"),
        "next-commit" => Some("bracketright"),
        "previous-commit" => Some("bracketleft"),
        "next-open-thread" => Some("n"),
        "previous-open-thread" => Some("p"),
        "next-thread" => Some("shift+n"),
        "previous-thread" => Some("shift+p"),
        "toggle-viewed" => Some("v"),
        "reply" => Some("r"),
        "resolve-thread" => Some("e"),
        "comment" => Some("c"),
        _ => None,
    }
}

fn mine(p: &prefs::Prefs) -> Option<&BTreeMap<String, String>> {
    p.experimental_shortcuts.then_some(&p.shortcuts)
}

fn own_keys(c: &Command, platform: rune::KeyPlatform) -> Option<rune::Shortcut> {
    let keys =
        if platform == rune::KeyPlatform::Mac { c.keys?.to_string() } else { c.other.map(str::to_string).or_else(|| Some(c.keys?.replace("cmd", "mod")))? };
    Some(rune::Shortcut::parse_on(&keys, platform).expect("shortcut"))
}

fn bound(c: &Command, mine: Option<&BTreeMap<String, String>>, platform: rune::KeyPlatform) -> Option<rune::Shortcut> {
    if letter_keys(c.id).is_some() {
        return None;
    }
    match mine.and_then(|m| m.get(c.id)).map(|keys| (keys.is_empty(), rune::Shortcut::parse_on(keys, platform))) {
        Some((true, _)) => None,
        Some((false, Ok(keys))) => Some(keys),
        _ => own_keys(c, platform),
    }
}

pub fn keys_for(id: &str) -> Option<rune::Shortcut> {
    let command = COMMANDS.iter().find(|c| c.id == id)?;
    match letter_keys(id) {
        Some(keys) => keys.parse().ok(),
        None => prefs::read(|p| bound(command, mine(p), rune::KeyPlatform::current())),
    }
}

pub fn keys_label(id: &str) -> String {
    keys_for(id).map(|keys| crate::ui::tips::menu_written(&keys)).unwrap_or_default()
}

pub fn on_a_mac(keys: &rune::Shortcut) -> rune::Shortcut {
    static THERE: std::sync::OnceLock<Vec<(rune::Shortcut, rune::Shortcut)>> = std::sync::OnceLock::new();
    let (here, mac) = (rune::KeyPlatform::current(), rune::KeyPlatform::Mac);
    let there = THERE.get_or_init(|| {
        let own = COMMANDS.iter().filter_map(|c| Some((own_keys(c, here)?, own_keys(c, mac)?)));
        let kept = KEPT.iter().filter_map(|(kept, _)| Some((rune::Shortcut::parse_on(kept, here).ok()?, rune::Shortcut::parse_on(kept, mac).ok()?)));
        own.chain(kept).collect()
    });
    match there.iter().find(|(ours, _)| ours == keys) {
        Some((_, theirs)) => theirs.clone(),
        None => rune::Shortcut::parse_on(&keys.to_string().replace("ctrl", "super"), mac).unwrap_or_else(|_| keys.clone()),
    }
}

pub fn tab_command(tab: Tab) -> &'static str {
    match tab {
        Tab::Overview => "go-overview",
        Tab::Changes => "go-changes",
        Tab::Conversation => "go-conversation",
    }
}

fn not_now(s: &App, id: &str) -> Option<String> {
    let store = &s.store;
    let noun = store.noun();
    let idle = store.busy.is_none();
    let wait = || "Wait for the last change to land.".to_string();
    if prefs::read(|p| switched_off(p, id)) {
        return Some(turn_on(id).into());
    }
    match id {
        "next-hunk" => return DiffCommand::Step(true).unavailable(s),
        "previous-hunk" => return DiffCommand::Step(false).unavailable(s),
        "fold-file" => return DiffCommand::Fold(true).unavailable(s),
        "unfold-file" => return DiffCommand::Fold(false).unavailable(s),
        "context-above" => return DiffCommand::ContextAbove.unavailable(s),
        "context-below" => return DiffCommand::ContextBelow.unavailable(s),
        "context-all" => return DiffCommand::ContextAll.unavailable(s),
        "comment-hunk" => return DiffCommand::Comment.unavailable(s),
        "copy-file-path" => return DiffCommand::CopyPath.unavailable(s),
        "go-back" => return crate::ui::detail::history::unavailable(s),
        "find-next" | "find-previous" => {
            return (!crate::ui::detail::find::is_open(s)).then(|| "Open Find in a review first.".into());
        }
        "mine-all" | "mine-ready" | "mine-needs-you" | "mine-waiting" | "mine-draft" => {
            return (store.mode != QueueMode::Mine).then(|| "Show Mine first.".into());
        }
        "account-0" | "account-1" => {
            let index = if id == "account-0" { 0 } else { 1 };
            return match store.forges().get(index) {
                None => Some("Add a second account in Settings first.".into()),
                Some(f) if *f == store.forge && !store.combined() => Some(format!("You’re on {} already.", f.name())),
                Some(_) => None,
            };
        }
        "account-all" => {
            return match (store.forges().len() > 1, store.combined()) {
                (false, _) => Some("Add a second account in Settings first.".into()),
                (true, true) => Some("You’re on All accounts already.".into()),
                _ => None,
            };
        }
        "next" | "previous" => return store.visible_items().is_empty().then(|| "The list is empty.".into()),
        "next-in-stack" | "previous-in-stack" => {
            let direction = if id == "next-in-stack" { crate::data::stack::Direction::Above } else { crate::data::stack::Direction::Below };
            return store
                .selected()
                .and_then(|item| crate::ui::stack::adjacent(s, item, direction))
                .is_none()
                .then(|| "There’s no request in that direction in this stack.".into());
        }
        "filter" | "find" => return crate::data::first_run::rows(store).map(|_| "Connect a forge first: there’s no list to filter yet.".into()),
        "toasts" => return s.toasts.is_empty().then(|| "No message is showing.".into()),
        "undo" => return crate::ui::toasts::undo_title(s).is_none().then(|| crate::ui::toasts::NOTHING_TO_UNDO.into()),
        "next-tab" | "previous-tab" => {
            let previewing = store.selected().is_some_and(|m| !store.tabs.contains(&m.id));
            let mut loaded = store.loaded_tabs();
            let first = loaded.next().is_some();
            let another = loaded.next().is_some();
            let room = another || (previewing && first);
            return (!room).then(|| "There’s no other tab to show.".into());
        }
        "keep"
        | "open-window"
        | "close-tab"
        | "close-others"
        | "open"
        | "copy-link"
        | "ask"
        | "new-chat"
        | "choose-model"
        | "go-overview"
        | "go-changes"
        | "go-conversation"
        | "next-file"
        | "previous-file"
        | "next-commit"
        | "previous-commit"
        | "approve"
        | "review"
        | "edit-title"
        | "edit-reviewers"
        | "update-branch"
        | "close-request"
        | "ask-again"
        | "reopen"
        | "next-open-thread"
        | "previous-open-thread"
        | "next-thread"
        | "previous-thread"
        | "toggle-viewed"
        | "reply"
        | "resolve-thread"
        | "ask-hunk"
        | "explain-hunk"
        | "fold-thread"
        | "fold-threads"
        | "unfold-threads"
        | "comment"
        | "snooze-morning"
        | "snooze-change"
        | "snooze-date"
        | "unsnooze"
        | "review-again"
        | "mute"
        | "unmute" => {}
        _ => return None,
    }
    let Some(item) = store.selected() else { return Some(format!("Open a {noun} first.")) };
    let noun = item.kind().noun();
    let mine = store.is_mine(item);
    let held = store.hold_of(&item.id).map(|h| h.hold);
    let closed = || format!("This {noun} isn’t open.");
    let only_mine = || format!("That works on your own {noun}s only.");
    match id {
        "keep" if store.tabs.contains(&item.id) => Some("It’s open in a tab already.".into()),
        "open-window" => crate::ui::windows::not_now(s),
        "close-others" if !store.loaded_tabs().any(|m| m.id != item.id) => Some("No other tabs are open.".into()),
        "approve" if store.pending_count(item) > 0 => None,
        "approve" | "review" if !item.is_open() => Some(closed()),
        "approve" if mine => Some(format!("You can’t approve your own {noun}.")),
        "approve" if !idle => Some(wait()),
        "approve" if store.approval_waits(item).is_some() => store.approval_waits(item).map(Into::into),
        "review" if !crate::ui::detail::offers_review(s, item) => Some(format!("Leave a comment to send with the review first.")),
        "edit-title" | "edit-reviewers" | "update-branch" | "close-request" | "ask-again" | "reopen" if !mine => Some(only_mine()),
        "edit-title" | "edit-reviewers" | "update-branch" | "close-request" | "ask-again" if !item.is_open() => Some(closed()),
        "ask-again" if crate::ui::manage::waiting_on(item).is_empty() => Some("Nobody is waiting to review it.".into()),
        "reopen" if item.state != "closed" => Some(format!("This {noun} isn’t closed.")),
        "update-branch" | "close-request" | "ask-again" | "reopen" if !idle => Some(wait()),
        "toggle-viewed" | "previous-file" | "fold-thread" | "fold-threads" | "unfold-threads" if s.tab(&item.id) != Tab::Changes => {
            Some("Open the Changes tab first.".into())
        }
        "next-commit" | "previous-commit" if !crate::ui::detail::lists_commits() => Some("Switch the Changes tab to Commits first.".into()),
        "next-commit" | "previous-commit" if s.tab(&item.id) != Tab::Changes => Some("Open the Changes tab first.".into()),
        "resolve-thread" => crate::ui::detail::cannot_resolve(s).map(Into::into),
        "ask-hunk" | "explain-hunk" => crate::ui::detail::guide::cannot_ask_hunk(s).map(Into::into),
        "review-again" if !store.waits(item) => Some("It isn’t waiting on its author.".into()),
        "unsnooze" if !held.is_some_and(|h| !h.muted()) => Some("It isn’t snoozed.".into()),
        "unmute" if !held.is_some_and(|h| h.muted()) => Some("It isn’t muted.".into()),
        "snooze-morning" | "snooze-change" | "snooze-date" | "mute" if held.is_some_and(|h| h.muted()) => Some("It’s muted. Unmute it first.".into()),
        "snooze-morning" | "snooze-change" | "snooze-date" | "mute" if !store.can_snooze(item) => Some(cannot_snooze(noun)),
        _ => None,
    }
}

pub fn unavailable(s: &App) -> Vec<(String, String)> {
    COMMANDS.iter().filter(|c| !c.id.is_empty() && c.id != "palette").filter_map(|c| Some((title(s, c), not_now(s, c.id)?))).collect()
}

/// The key equivalent a command's menu item carries. On macOS the menu bar is what answers
/// to a command's keys, so it's `bound`. Elsewhere `on_key` answers, but a desktop that shows
/// the menu bar itself (KDE's global menu) also runs an item by its equivalent: there each
/// item keeps the one it always had, and loses it once I've given the command other keys, so
/// the menu never answers to keys I took away or runs a command a second time.
fn menu_keys(c: &Command, mine: Option<&BTreeMap<String, String>>, platform: rune::KeyPlatform) -> Option<rune::Shortcut> {
    if platform == rune::KeyPlatform::Mac {
        return bound(c, mine, platform);
    }
    if mine.is_some_and(|m| m.contains_key(c.id)) {
        return None;
    }
    c.keys.map(|keys| rune::Shortcut::parse_on(keys, platform).expect("shortcut"))
}

pub fn menu_items() -> Vec<MenuItem<App>> {
    let platform = rune::KeyPlatform::current();
    let shown: Vec<(&Command, Option<rune::Shortcut>)> =
        prefs::read(|p| COMMANDS.iter().filter(|c| !switched_off(p, c.id)).map(|c| (c, menu_keys(c, mine(p), platform))).collect());
    shown
        .into_iter()
        .filter(|(c, keys)| keys.is_some() || !matches!(c.id, "next-in-stack" | "previous-in-stack"))
        .map(|(c, keys)| {
            let item = if c.id.is_empty() {
                MenuItem::separator()
            } else {
                let mut item = MenuItem::with_action(c.title, move |s: &mut App, tx: &mut Tx| {
                    if !crate::ui::windows::route(s, tx, c.id, c.run, true) {
                        (c.run)(s, tx);
                    }
                })
                .id(c.id);
                if let Some(keys) = keys {
                    item = item.key_equivalent(keys);
                }
                item
            };
            match c.menu {
                Some(m) => item.menu(m),
                None => item,
            }
        })
        .collect()
}

fn chorded(ev: &rune::KeyEvent, tx: &Tx) -> Option<&'static Command> {
    prefs::read(|p| answering(p, rune::KeyPlatform::current(), |chord| chord.matches_tx(ev, tx)))
}

fn answering(p: &prefs::Prefs, platform: rune::KeyPlatform, pressed: impl Fn(&rune::Chord) -> bool) -> Option<&'static Command> {
    COMMANDS.iter().filter(|c| !switched_off(p, c.id)).find(|c| bound(c, mine(p), platform).is_some_and(|keys| pressed(&keys.to_chord())))
}

pub struct Binding {
    pub id: &'static str,
    pub menu: Option<&'static str>,
    pub title: String,
    pub keys: Option<rune::Shortcut>,
    pub own: Option<rune::Shortcut>,
    pub fixed: bool,
}

impl Binding {
    pub fn changed(&self) -> bool {
        self.keys != self.own
    }
}

pub fn bindings(s: &App) -> Vec<Binding> {
    let platform = rune::KeyPlatform::current();
    COMMANDS
        .iter()
        .filter(|c| !c.id.is_empty())
        .map(|c| {
            let fixed = letter_keys(c.id).is_some();
            let own = if fixed { keys_for(c.id) } else { own_keys(c, platform) };
            let title = match c.id {
                "snooze-morning" | "resolve-thread" => c.title.to_string(),
                "find" if crate::ui::detail::find::enabled() => "Find in Review".to_string(),
                _ => title(s, c),
            };
            Binding { id: c.id, menu: c.menu, title: title.trim_end_matches('…').to_string(), keys: keys_for(c.id), own, fixed }
        })
        .collect()
}

const KEPT: &[(&str, &str)] = &[
    ("mod+c", "Copy"),
    ("mod+x", "Cut"),
    ("mod+v", "Paste"),
    ("mod+a", "Select All"),
    ("mod+z", "Undo"),
    ("mod+shift+z", "Redo"),
    ("mod+q", "Quit"),
    ("ctrl+tab", "Show Next Tab"),
    ("ctrl+shift+tab", "Show Previous Tab"),
];

/// macOS keeps these for every app's own menus.
const KEPT_ON_MAC: &[(&str, &str)] = &[("cmd+h", "Hide Mrow"), ("cmd+alt+h", "Hide Others"), ("cmd+m", "Minimize"), ("cmd+ctrl+f", "Enter Full Screen")];

pub fn holder(s: &App, id: &str, keys: &rune::Shortcut) -> Option<String> {
    let platform = rune::KeyPlatform::current();
    let kept = KEPT.iter().chain(if platform == rune::KeyPlatform::Mac { KEPT_ON_MAC } else { &[] });
    if let Some((_, name)) = kept.into_iter().find(|(kept, _)| rune::Shortcut::parse_on(kept, platform).is_ok_and(|kept| kept == *keys)) {
        return Some(name.to_string());
    }
    bindings(s).into_iter().find(|b| b.id != id && b.keys.as_ref() == Some(keys)).map(|b| b.title)
}

pub fn rebind(s: &App, id: &str, keys: Option<&rune::Shortcut>) -> Result<(), rune::ShortcutError> {
    let command = COMMANDS.iter().find(|c| c.id == id && letter_keys(id).is_none()).ok_or(rune::ShortcutError::UnknownId)?;
    if keys.is_some_and(|keys| holder(s, id, keys).is_some()) {
        return Err(rune::ShortcutError::Conflict);
    }
    let own = own_keys(command, rune::KeyPlatform::current());
    prefs::update(|p| {
        if keys == own.as_ref() {
            p.shortcuts.remove(id);
        } else {
            p.shortcuts.insert(id.to_string(), keys.map(ToString::to_string).unwrap_or_default());
        }
    });
    crate::platform::rebuild_menu();
    Ok(())
}

pub fn reset_shortcuts() {
    prefs::update(|p| p.shortcuts.clear());
    crate::platform::rebuild_menu();
}

pub fn dispatch(s: &mut App, tx: &mut Tx, id: &'static str, run: fn(&mut App, &mut Tx)) {
    if !crate::ui::windows::route(s, tx, id, run, false) {
        run(s, tx);
    }
}

/// The keys through a review: J and K file by file (commit by commit in commit mode, where ] and [ go too), N and P from open thread to open thread (as
/// GitLab's own N and P go through unresolved ones), ⇧N and ⇧P through every thread, V to mark
/// the file viewed and go on, R to reply to the thread, E to resolve it or reopen it (the key
/// that ends a thing in a mail queue), C to comment. Plain letters: Rune offers
/// them to a focused text field first and to `on_key` only when no field takes them, so they never
/// steal typing. Each returns whether it took the key.
const fn letter(c: char) -> rune::Chord {
    rune::Chord::new(rune::ChordKey::Char(c))
}

const fn shifted(c: char) -> rune::Chord {
    letter(c).with(rune::ChordMod::Shift)
}

const NEXT_FILE: rune::Chord = letter('j');
const PREVIOUS_FILE: rune::Chord = letter('k');
const NEXT_COMMIT: rune::Chord = letter(']');
const PREVIOUS_COMMIT: rune::Chord = letter('[');

type Letter = (rune::Chord, fn(&mut App, &mut Tx) -> bool);

const LETTERS: &[Letter] = &[
    (NEXT_FILE, |s, tx| crate::ui::detail::step(s, tx, 1)),
    (PREVIOUS_FILE, |s, tx| crate::ui::detail::step(s, tx, -1)),
    (letter('l'), |s, tx| {
        DiffCommand::Step(true).run(s, tx);
        true
    }),
    (letter('h'), |s, tx| {
        DiffCommand::Step(false).run(s, tx);
        true
    }),
    (NEXT_COMMIT, |s, tx| crate::ui::detail::step_commit(s, tx, 1)),
    (PREVIOUS_COMMIT, |s, tx| crate::ui::detail::step_commit(s, tx, -1)),
    (letter('n'), |s, tx| crate::ui::detail::step_thread(s, tx, true, true)),
    (letter('p'), |s, tx| crate::ui::detail::step_thread(s, tx, false, true)),
    (shifted('n'), |s, tx| crate::ui::detail::step_thread(s, tx, true, false)),
    (shifted('p'), |s, tx| crate::ui::detail::step_thread(s, tx, false, false)),
    (letter('v'), crate::ui::detail::toggle_viewed),
    (letter('r'), crate::ui::detail::reply_to_picked),
    (letter('e'), crate::ui::detail::resolve_picked),
    (letter('c'), crate::ui::detail::write_comment),
];

pub fn on_key(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if crate::ui::hover::key(s, ev) {
        return true;
    }
    if s.popup.is_some() {
        return crate::ui::popup::pick_by_key(s, ev, tx);
    }
    // ⌘Z takes back the newest message that offers Undo, over a sheet or a panel too. A text
    // field undoes its typing first: Rune offers the key here only when no field took it.
    if crate::ui::toasts::undo_key(s, ev, tx) {
        return true;
    }
    if crate::ui::snooze_date::on_key(s, ev, tx) {
        return true;
    }
    if s.whats_new.is_some() {
        return crate::ui::whats_new::on_key(s, ev, tx);
    }
    let panel = crate::ui::detail::reviewing(s).is_some() || crate::ui::manage::picker_request(s).is_some();
    let sheet = s.settings_open || crate::ui::insights::is_open(s);
    let covered = sheet || s.inbox_open || panel || s.confirm_delete.is_some();
    let letter = if sheet || s.inbox_open { None } else { LETTERS.iter().find(|(chord, _)| chord.matches_tx(ev, tx)).map(|(_, run)| *run) };
    match &ev.key {
        rune::Key::Tab if ev.mods.ctrl => {
            if ev.mods.shift {
                dispatch(s, tx, "previous-tab", previous_tab)
            } else {
                dispatch(s, tx, "next-tab", next_tab)
            }
            true
        }
        rune::Key::Escape if sheet || s.inbox_open || panel => false,
        rune::Key::Escape if s.confirm_delete.is_some() => {
            crate::ui::detail::cancel_delete(s, tx);
            true
        }
        rune::Key::Escape if s.confirm.is_some() => {
            s.confirm = None;
            true
        }
        rune::Key::Escape if crate::ui::detail::diff_view::lets_go(s) => true,
        rune::Key::Escape if crate::ui::detail::find::is_open(s) => crate::ui::detail::find::close(s, tx),
        rune::Key::Escape if s.asking() => {
            let id = s.store.selected_id.clone();
            if let Some(id) = id.filter(|id| s.ask.chat(id).is_some_and(crate::data::ask::Chat::stoppable)) {
                s.ask.stop(&id);
            } else {
                s.set_ask_visible(false);
            }
            true
        }
        _ if letter.is_some() => letter.is_some_and(|run| run(s, tx)),
        _ if !covered && crate::ui::detail::diff_view::on_key(s, ev, tx) => true,
        _ if cfg!(not(target_os = "macos")) => match chorded(ev, tx) {
            Some(command) => {
                dispatch(s, tx, command.id, command.run);
                true
            }
            None => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(mine: Option<&BTreeMap<String, String>>, platform: rune::KeyPlatform) -> Vec<(&'static str, rune::Shortcut)> {
        COMMANDS.iter().filter_map(|c| Some((c.id, bound(c, mine, platform)?))).collect()
    }

    fn overrides(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(id, keys)| (id.to_string(), keys.to_string())).collect()
    }

    fn keys(text: &str) -> rune::Shortcut {
        text.parse().expect("a shortcut")
    }

    #[test]
    fn every_commands_keys_parse_and_never_clash() {
        for platform in [rune::KeyPlatform::Mac, rune::KeyPlatform::Linux] {
            let table = table(None, platform);
            assert_eq!(table.len(), COMMANDS.iter().filter(|c| c.keys.is_some()).count());
            for (i, (a, mine)) in table.iter().enumerate() {
                for (b, theirs) in &table[i + 1..] {
                    assert_ne!(mine, theirs, "{a} and {b} are the same keys on {platform:?}");
                    assert!(!mine.to_chord().same_keys(&theirs.to_chord(), platform), "{a} and {b} match the same keys on {platform:?}");
                }
                let kept = KEPT.iter().chain(KEPT_ON_MAC).find(|(kept, _)| rune::Shortcut::parse_on(kept, platform).unwrap() == *mine);
                assert_eq!(kept, None, "{a} has keys Mrow keeps");
            }
        }
    }

    #[test]
    fn the_shortcuts_pane_lists_find_and_its_steps_with_their_keys() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(prefs::Prefs { experimental_find: true, ..Default::default() }));
        let app = App::default();
        let listed = bindings(&app);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let of = |id: &str| listed.iter().find(|b| b.id == id).unwrap_or_else(|| panic!("{id} is listed"));
        assert_eq!(of("find").title, "Find in Review", "with the experiment on, that is what its keys do");
        assert_eq!((of("find-next").title.as_str(), of("find-previous").title.as_str()), ("Find Next", "Find Previous"));
        for platform in [rune::KeyPlatform::Mac, rune::KeyPlatform::Linux] {
            let keys = |id: &str| table(None, platform).into_iter().find(|(i, _)| *i == id).map(|(_, k)| k.to_string());
            let mac = platform == rune::KeyPlatform::Mac;
            assert_eq!(keys("find").as_deref(), Some(if mac { "super+f" } else { "ctrl+f" }));
            assert_eq!(keys("find-next").as_deref(), Some(if mac { "super+g" } else { "ctrl+g" }));
            assert_eq!(keys("find-previous").as_deref(), Some(if mac { "shift+super+g" } else { "ctrl+shift+g" }));
        }
        assert!(!of("find-next").fixed && !of("find-next").changed(), "they can be given other keys");
    }

    #[test]
    fn the_keys_of_an_experiment_that_is_off_are_nobodys() {
        let platform = rune::KeyPlatform::Linux;
        let pressed = |keys: &str| {
            let chord = rune::Shortcut::parse_on(keys, platform).unwrap().to_chord();
            move |other: &rune::Chord| chord.same_keys(other, platform)
        };
        let answers = |p: &prefs::Prefs, keys: &str| answering(p, platform, pressed(keys)).map(|c| c.id);
        let off = prefs::Prefs::default();
        assert_eq!(answers(&off, "ctrl+g"), None, "off, the press isn't swallowed");
        assert_eq!(answers(&off, "ctrl+shift+g"), None);
        assert_eq!(answers(&off, "ctrl+f"), Some("find"), "a command of no experiment still answers");
        let on = prefs::Prefs { experimental_find: true, ..Default::default() };
        assert_eq!(answers(&on, "ctrl+g"), Some("find-next"));
        assert_eq!(answers(&on, "ctrl+shift+g"), Some("find-previous"));
        let log = prefs::Prefs { experimental_log_search: true, ..Default::default() };
        assert_eq!(answers(&log, "ctrl+g"), Some("find-next"));
        let mut mine = prefs::Prefs { experimental_shortcuts: true, ..Default::default() };
        mine.shortcuts.insert("insights".into(), "ctrl+alt+i".into());
        assert_eq!(answers(&mine, "ctrl+alt+i"), None);
        mine.experimental_insights = true;
        assert_eq!(answers(&mine, "ctrl+alt+i"), Some("insights"));
    }

    #[test]
    fn the_menu_bar_carries_an_experiments_commands_only_while_it_is_on() {
        let _serial = crate::test_support::serial();
        let ids = |prefs: prefs::Prefs| {
            prefs::set_ephemeral(Some(prefs));
            menu_items().iter().map(|item| item.item_id().to_string()).collect::<Vec<_>>()
        };
        let off = ids(prefs::Prefs::default());
        assert!(off.iter().any(|i| i == "find"), "⌘F itself is always a command");
        let experiments: [(prefs::Prefs, &[&str]); 4] = [
            (prefs::Prefs { experimental_find: true, ..Default::default() }, &FIND_STEPS),
            (prefs::Prefs { experimental_log_search: true, ..Default::default() }, &FIND_STEPS),
            (prefs::Prefs { experimental_insights: true, ..Default::default() }, &["insights"]),
            (prefs::Prefs { experimental_snooze_date: true, ..Default::default() }, &[crate::ui::snooze_date::PICK]),
        ];
        for (prefs, commands) in experiments {
            let on = ids(prefs);
            for id in commands {
                assert!(!off.iter().any(|i| i == id), "{id} is not in the menu bar with its experiment off");
                assert!(on.iter().any(|i| i == id), "{id} is there with it on");
            }
            assert_eq!(on.len(), off.len() + commands.len(), "and nothing else comes or goes");
        }
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let s = App::default();
        for id in FIND_STEPS.into_iter().chain(["insights", crate::ui::snooze_date::PICK]) {
            assert!(not_now(&s, id).is_some_and(|why| why.contains("Settings → Experimental")), "{id}");
        }
    }

    #[test]
    fn off_macos_ctrl_stands_in_for_cmd_and_the_accounts_take_alt() {
        let linux = table(None, rune::KeyPlatform::Linux);
        let of = |id: &str| linux.iter().find(|(i, _)| *i == id).map(|(_, k)| k.to_string());
        assert_eq!(of("approve").as_deref(), Some("ctrl+shift+a"));
        assert_eq!(of("sidebar").as_deref(), Some("ctrl+s"));
        assert_eq!(of("settings").as_deref(), Some("ctrl+comma"));
        assert_eq!(of("account-0").as_deref(), Some("alt+1"));
        assert_eq!(of("account-all").as_deref(), Some("alt+0"));
        let mac = table(None, rune::KeyPlatform::Mac);
        let of = |id: &str| mac.iter().find(|(i, _)| *i == id).map(|(_, k)| k.to_string());
        assert_eq!(of("approve").as_deref(), Some("shift+super+a"));
        assert_eq!(of("sidebar").as_deref(), Some("ctrl+super+s"));
        assert_eq!(of("account-0").as_deref(), Some("ctrl+1"));
        assert_eq!(of("account-all").as_deref(), Some("ctrl+0"));
    }

    #[test]
    fn all_accounts_is_offered_with_two_accounts_and_not_while_on() {
        let _serial = crate::test_support::serial();
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut s = App::default();
        let (accounts, diffs, threads) = crate::fixtures::load();
        s.store.load_fixture(accounts, diffs, threads);
        assert_eq!(not_now(&s, "account-all"), None);
        s.store.set_all_accounts(true);
        assert_eq!(not_now(&s, "account-all").as_deref(), Some("You’re on All accounts already."));
        assert_eq!(not_now(&s, "account-0"), None, "an account can still be chosen from it");
        crate::data::prefs::update(|p| p.github_enabled = false);
        s.store.set_all_accounts(false);
        assert_eq!(not_now(&s, "account-all").as_deref(), Some("Add a second account in Settings first."));
    }

    #[test]
    fn my_keys_replace_a_commands_own_and_blank_ones_take_them_away() {
        let mine = overrides(&[("approve", "ctrl+shift+y"), ("refresh", ""), ("mute", "ctrl+alt+m"), ("open", "not a key")]);
        for platform in [rune::KeyPlatform::Mac, rune::KeyPlatform::Linux] {
            let (before, after) = (table(None, platform), table(Some(&mine), platform));
            let of = |table: &[(&str, rune::Shortcut)], id: &str| table.iter().find(|(i, _)| *i == id).map(|(_, k)| k.clone());
            assert_eq!(of(&after, "approve"), Some(keys("ctrl+shift+y")));
            assert_eq!(of(&after, "refresh"), None, "blank keys are no keys");
            assert_eq!(of(&before, "mute"), None);
            assert_eq!(of(&after, "mute"), Some(keys("ctrl+alt+m")), "a command with none of its own can be given some");
            assert_eq!(of(&after, "open"), of(&before, "open"), "keys that don't read as a shortcut count as not set");
            assert_eq!(of(&after, "review"), of(&before, "review"), "the rest keep their own");
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_review_letters_are_never_mine_to_change() {
        let mine = overrides(&[("next-file", "ctrl+j")]);
        assert!(table(Some(&mine), rune::KeyPlatform::Linux).iter().all(|(id, _)| *id != "next-file"), "LETTERS matches it, not the table");
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(prefs::Prefs { experimental_shortcuts: true, shortcuts: mine, ..Default::default() }));
        assert_eq!(keys_for("next-file"), Some(keys("j")));
        assert_eq!(rebind(&App::default(), "next-file", Some(&keys("ctrl+j"))), Err(rune::ShortcutError::UnknownId));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn with_custom_shortcuts_off_my_keys_are_ignored() {
        let _serial = crate::test_support::serial();
        let mine = overrides(&[("approve", "ctrl+shift+y"), ("refresh", "")]);
        prefs::set_ephemeral(Some(prefs::Prefs { shortcuts: mine.clone(), ..Default::default() }));
        let own = keys_for("approve");
        assert_eq!(own.as_ref().map(ToString::to_string).as_deref(), Some("ctrl+shift+a"));
        assert!(keys_for("refresh").is_some());
        assert_eq!(keys_label("approve"), "Ctrl+Shift+A");

        prefs::set_ephemeral(Some(prefs::Prefs { experimental_shortcuts: true, shortcuts: mine, ..Default::default() }));
        assert_eq!(keys_for("approve"), Some(keys("ctrl+shift+y")));
        assert_eq!(keys_for("refresh"), None);
        assert_eq!(keys_label("refresh"), "");
        assert_eq!(keys_label("approve"), "Ctrl+Shift+Y");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn keys_something_else_answers_to_are_refused_with_its_name() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(prefs::Prefs { experimental_shortcuts: true, ..Default::default() }));
        let s = App::default();
        assert_eq!(holder(&s, "approve", &keys("ctrl+r")).as_deref(), Some("Refresh"));
        assert_eq!(rebind(&s, "approve", Some(&keys("ctrl+r"))), Err(rune::ShortcutError::Conflict));
        assert_eq!(holder(&s, "approve", &keys("ctrl+c")).as_deref(), Some("Copy"));
        assert_eq!(holder(&s, "approve", &keys("ctrl+shift+tab")).as_deref(), Some("Show Previous Tab"));
        for b in bindings(&s).into_iter().filter(|b| !b.fixed) {
            assert_eq!(b.own.as_ref().and_then(|own| holder(&s, b.id, own)), None, "{}", b.id);
        }
        assert_eq!(keys_for("approve"), Some(keys("ctrl+shift+a")), "a refused change leaves the keys as they were");
        assert_eq!(holder(&s, "approve", &keys("ctrl+shift+a")), None);
        assert_eq!(rebind(&s, "approve", Some(&keys("ctrl+shift+y"))), Ok(()));
        assert_eq!(keys_for("approve"), Some(keys("ctrl+shift+y")));
        assert_eq!(rebind(&s, "mute", Some(&keys("ctrl+shift+a"))), Ok(()));
        assert_eq!(holder(&s, "refresh", &keys("ctrl+shift+y")).as_deref(), Some("Approve"));
        assert_eq!(rebind(&s, "mute", None), Ok(()));
        assert_eq!(rebind(&s, "approve", None), Ok(()));
        assert_eq!(keys_for("approve"), None);
        assert_eq!(prefs::read(|p| p.shortcuts.clone()), overrides(&[("approve", "")]));
        assert_eq!(rebind(&s, "approve", Some(&keys("ctrl+shift+a"))), Ok(()));
        assert!(prefs::read(|p| p.shortcuts.is_empty()));
        rebind(&s, "approve", Some(&keys("ctrl+shift+y"))).unwrap();
        rebind(&s, "refresh", None).unwrap();
        reset_shortcuts();
        assert_eq!(keys_for("approve"), Some(keys("ctrl+shift+a")));
        assert!(keys_for("refresh").is_some());
    }

    #[test]
    fn the_menu_bar_carries_my_keys_on_macos_and_drops_changed_ones_elsewhere() {
        let mine = overrides(&[("approve", "ctrl+shift+y"), ("refresh", "")]);
        let item = |id: &str, mine: Option<&BTreeMap<String, String>>, platform| {
            menu_keys(COMMANDS.iter().find(|c| c.id == id).unwrap(), mine, platform).map(|k| k.to_string())
        };
        let (mac, linux) = (rune::KeyPlatform::Mac, rune::KeyPlatform::Linux);
        assert_eq!(item("approve", None, mac).as_deref(), Some("shift+super+a"));
        assert_eq!(item("approve", None, linux).as_deref(), Some("shift+super+a"));
        assert_eq!(item("review", Some(&mine), linux).as_deref(), Some("shift+super+r"));
        assert_eq!(item("approve", Some(&mine), mac).as_deref(), Some("ctrl+shift+y"));
        assert_eq!(item("refresh", Some(&mine), mac), None);
        assert_eq!(item("approve", Some(&mine), linux), None);
        assert_eq!(item("refresh", Some(&mine), linux), None);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_tabs_tips_name_their_commands_keys() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        for (index, tab) in Tab::ALL.into_iter().enumerate() {
            let command = COMMANDS.iter().find(|c| c.title == tab.title()).expect("a command for each tab");
            assert_eq!(command.keys, Some(format!("cmd+alt+{}", index + 1).as_str()), "{}", tab.title());
            assert_eq!(tab_command(tab), command.id);
            assert_eq!(keys_label(command.id), format!("Ctrl+Alt+{}", index + 1));
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_palette_and_the_tips_write_keys_as_the_platform_does() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        for (id, label) in [("approve", "Ctrl+Shift+A"), ("next", "Ctrl+Alt+]"), ("sidebar", "Ctrl+S"), ("settings", "Ctrl+,"), ("palette", "Ctrl+Shift+P")] {
            assert_eq!(keys_label(id), label);
        }
        for (id, label) in [("next-file", "J"), ("next-commit", "]"), ("next-thread", "Shift+N")] {
            assert_eq!(keys_label(id), label);
        }
        assert_eq!(keys_label("mute"), "", "a command without keys has no hint");
    }

    #[test]
    fn j_and_k_are_plain_letters_on_every_platform() {
        let key = |text: &str, mods: rune::Mods| rune::KeyEvent { key: rune::Key::Text(text.into()), mods };
        for platform in [rune::KeyPlatform::Mac, rune::KeyPlatform::Linux] {
            assert!(NEXT_FILE.matches_on(&key("j", rune::Mods::default()), platform));
            assert!(PREVIOUS_FILE.matches_on(&key("k", rune::Mods::default()), platform));
            let shift = rune::Mods { shift: true, ..Default::default() };
            assert!(!NEXT_FILE.matches_on(&key("J", shift), platform), "Shift+J is typing, not a jump");
        }
    }

    #[test]
    fn the_review_letters_are_plain_and_shifted_letters_on_every_platform() {
        let key = |text: &str, mods: rune::Mods| rune::KeyEvent { key: rune::Key::Text(text.into()), mods };
        let shift = rune::Mods { shift: true, ..Default::default() };
        let cmd = rune::Mods { cmd: true, ..Default::default() };
        let ctrl = rune::Mods { ctrl: true, ..Default::default() };
        let taking = |ev: &rune::KeyEvent, platform| LETTERS.iter().filter(|(chord, _)| chord.matches_on(ev, platform)).count();
        for platform in [rune::KeyPlatform::Mac, rune::KeyPlatform::Linux] {
            for c in ["j", "k", "l", "h", "[", "]", "n", "p", "v", "r", "e", "c"] {
                assert_eq!(taking(&key(c, rune::Mods::default()), platform), 1, "{c} is one command's key");
                assert_eq!(taking(&key(c, cmd), platform), 0, "⌘{c} belongs to the menu, not the review");
                assert_eq!(taking(&key(c, ctrl), platform), 0, "Ctrl+{c} belongs to the menu, not the review");
            }
            for c in ["N", "P"] {
                assert_eq!(taking(&key(c, shift), platform), 1, "⇧{c} goes through every thread");
            }
            for c in ["J", "K", "L", "H", "V", "R", "E", "C"] {
                assert_eq!(taking(&key(c, shift), platform), 0, "Shift+{c} is typing, not a command");
            }
        }
    }

    #[test]
    fn every_review_letter_has_its_menu_command() {
        for id in [
            "next-file",
            "previous-file",
            "next-commit",
            "previous-commit",
            "next-open-thread",
            "previous-open-thread",
            "next-thread",
            "previous-thread",
            "toggle-viewed",
            "reply",
            "resolve-thread",
            "comment",
        ] {
            let command = COMMANDS.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("a command {id}"));
            assert_eq!(command.keys, None, "{id}");
            assert_eq!(command.menu, V, "{id}");
        }
    }
}
