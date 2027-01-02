mod app;
mod bench;
mod data;
mod fixtures;
#[cfg(test)]
mod hostile_tests;
mod platform;
#[cfg(test)]
mod test_support;
mod ui;

use std::sync::atomic::{AtomicBool, Ordering};

use rune::{AppSpec, Chrome, Tx, Waker};

use app::{App, FoldKey};
use data::ask;
use data::diff::DiffMode;
use data::forge::Forge;
use data::prefs;
use data::snooze::Hold;
use data::store::{QueueMode, Viewed};
use ui::detail::{Jump, Tab};

static HEADLESS: AtomicBool = AtomicBool::new(false);

static SCENE: AtomicBool = AtomicBool::new(false);

fn setup(s: &mut App, waker: Waker) {
    s.store.bg.set_waker(waker.clone());
    s.images.connect(waker.clone());
    s.ask.set_waker(waker.clone());
    s.updater.set_waker(waker.clone());
    if HEADLESS.load(Ordering::Relaxed) {
        s.images.offline = std::env::var_os("MROW_ONLINE_IMAGES").is_none();
        s.ask.offline = true;
        s.ask.remembers_sessions = false;
        s.updater.offline = true;
    } else {
        platform::apply_appearance();
    }
}

fn connection_failure(error: &str) -> bool {
    let e = error.to_lowercase();
    ["error connecting", "dial tcp", "connection reset", "tls handshake timeout"].iter().any(|s| e.contains(s))
}

fn wake_needed(s: &App, minutes: i64, retry: bool) -> bool {
    if minutes <= 0 || s.store.offline || s.store.is_loading {
        return false;
    }
    let now = chrono::Utc::now();
    let eligible = s.store.auto_forges(now);
    let stale = |f: &Forge| s.store.accounts.get(f).and_then(|a| a.last_refreshed).is_none_or(|at| (now - at).num_minutes() >= minutes);
    eligible.iter().any(stale) && (!retry || eligible.iter().all(|f| s.store.accounts.get(f).and_then(|a| a.error.as_deref()).is_some_and(connection_failure)))
}

fn woke(s: &mut App, event: rune::PowerEvent, tx: &mut Tx) {
    let rune::PowerEvent::DidWake { user: true } = event else { return };
    let minutes = prefs::read(|p| p.refresh_minutes);
    if !wake_needed(s, minutes, false) || s.wake_refresh.is_some_and(|(at, _)| at <= tx.clock() + 3.0) {
        return;
    }
    // Give the network 3 seconds to reconnect after sleep; retry waits double until the ordinary refresh.
    let due = tx.clock() + 3.0;
    s.wake_refresh = Some((due, 0.0));
    tx.wake_at(due);
}

fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    s.now = clock;
    let mut changed = false;
    if let Some(mut driver) = s.bench.take() {
        changed |= driver.tick(s, clock, tx);
        s.bench = Some(driver);
    }
    if !s.started {
        s.started = true;
        if !s.store.offline && !HEADLESS.load(Ordering::Relaxed) {
            s.store.restore(data::cache::Disk::standard());
            s.store.refresh();
            changed = true;
            if ui::whats_new::open_at_launch(s, clock) {
                tx.animated();
            }
        }
        if let Some(id) = s.launch_click.take() {
            open_clicked(s, tx, &id);
            changed = true;
        }
    }
    let mut snapped = false;
    changed |= ui::whats_new::tick(s, clock, tx);
    s.window_frame.settle(clock);
    if ui::windows::poll_main(s, tx) {
        snapped = true;
        changed = true;
    }
    let (landed, effects) = s.store.poll(clock);
    changed |= landed;
    changed |= ui::lightbox::poll(s, clock, tx);
    let review_was_open = s.review_panel.is_some();
    changed |= s.settle_posts();
    if !snapped && review_was_open && s.review_panel.is_none() {
        tx.animated();
    }
    {
        let visible = ui::windows::on_screen(s);
        s.images.visible(&visible);
    }
    changed |= s.images.poll();
    changed |= fold_viewed(s);
    changed |= load_commits(s);
    changed |= s.store.find_default_reviewer();
    if let Some(jump) = s.pending_jump.take() {
        snapped = true;
        ui::detail::go(s, tx, jump);
        changed = true;
    }
    if ui::detail::destination::settle(s, tx) {
        snapped = true;
        changed = true;
    }
    ui::detail::history::follow(s, tx);
    changed |= ui::detail::diff_view::follow(s, tx);
    ui::detail::history::land(s, tx);
    changed |= ui::detail::find::poll(s, tx);
    changed |= ui::detail::files::settle(s, tx);
    if s.ask_visible {
        if let Some(item) = s.store.selected().cloned() {
            let mine = s.store.is_mine(&item);
            s.ask.prepare(&item, mine);
            if s.ask.chat(&item.id).is_some_and(|c| !c.entries.is_empty()) {
                s.store.load_details_if_needed(&item);
            }
            let agent = s.ask.agent_for(&item.id);
            s.ask.load_models(agent, false);
        }
    }
    let (asked, ask_wake) = s.ask.poll(&mut s.store);
    changed |= asked;
    if let Some(at) = ask_wake {
        tx.wake_at(clock + (at - crate::data::ask::wall()).max(0.05));
    }
    if let Some(badge) = effects.badge {
        if s.badge != Some(badge) && !HEADLESS.load(Ordering::Relaxed) {
            platform::set_badge(badge);
        }
        s.badge = Some(badge);
    }
    if !effects.notify.is_empty() {
        platform::notify(&effects.notify);
    }
    if let Some(at) = effects.wake_at {
        tx.wake_at(at);
    }
    let (updated, say, check_at) = s.updater.poll(clock, prefs::read(|p| p.auto_update));
    changed |= updated;
    if let Some(line) = say {
        s.store.show(&line);
        changed = true;
    }
    if let Some(at) = check_at {
        tx.wake_at(at);
    }
    if matches!(&s.copied, Some((_, until)) if *until <= clock) {
        s.copied = None;
        changed = true;
    }
    if s.store.walking() && !s.store.offline {
        if clock >= s.walk_refresh {
            if s.walk_refresh > 0.0 {
                s.store.refresh_auto();
                changed = true;
            }
            s.walk_refresh = clock + 20.0;
        }
        tx.wake_at(s.walk_refresh);
    } else {
        s.walk_refresh = 0.0;
    }
    let shown = s.store.selected_id.clone().filter(|id| s.tab(id) == Tab::Overview);
    let (jobs_changed, jobs_wake) = s.store.tick_jobs(clock, shown.as_deref());
    changed |= jobs_changed;
    if let Some(at) = jobs_wake {
        tx.wake_at(at);
    }
    changed |= ui::pipeline::follow(s);
    let wake_finished = s.wake_loading && !s.store.is_loading;
    s.wake_loading &= s.store.is_loading;
    let minutes = prefs::read(|p| p.refresh_minutes);
    if minutes > 0 && !s.store.offline {
        let every = minutes as f64 * 60.0;
        let due = s.wake_refresh.take_if(|(deadline, _)| clock >= *deadline && !s.store.is_loading);
        let due = due.filter(|(_, prev)| wake_needed(s, minutes, *prev > 0.0));
        if s.next_refresh == 0.0 {
            s.next_refresh = clock + every;
        }
        if clock >= s.next_refresh && !s.wake_loading {
            s.wake_refresh = None;
            if !wake_finished || wake_needed(s, minutes, false) {
                s.store.refresh_auto();
            }
            s.next_refresh = clock + every;
            changed = true;
        } else if let Some((_, prev)) = due {
            s.store.refresh_auto();
            changed = true;
            if s.store.is_loading {
                s.wake_loading = true;
                let gap = (prev * 2.0).max(5.0);
                if clock + gap < s.next_refresh {
                    s.wake_refresh = Some((clock + gap, gap));
                }
            }
        }
        if let Some(wait) = s.store.slowdown_ends_in(chrono::Utc::now()) {
            s.next_refresh = s.next_refresh.min(clock + wait + 1.0);
        }
        if s.next_refresh > clock {
            tx.wake_at(s.next_refresh);
        }
        if let Some((deadline, _)) = s.wake_refresh
            && deadline > clock
        {
            tx.wake_at(deadline);
        }
    } else {
        s.wake_refresh = None;
    }
    changed |= ui::hover::poll(s, clock, tx, snapped);
    changed |= ui::toasts::poll(s, clock, tx, snapped);
    changed |= ui::lightbox::follow(s, landed);
    changed |= ui::popup::follow(s, tx);
    changed |= ui::snooze_date::follow(s, tx);
    changed |= ui::overlay::follow(s);
    changed |= data::drafts::poll(s, clock, tx);
    ui::rest::follow(s, tx);
    changed
}

fn open_clicked(s: &mut App, tx: &mut Tx, id: &str) {
    if !s.started {
        s.launch_click = Some(id.to_string());
        return;
    }
    tx.instant();
    if let Some(url) = s.store.open_request(id) {
        let _ = tx.open_url(&url);
    }
}

fn load_commits(s: &mut App) -> bool {
    let Some(item) = s.store.selected().cloned() else { return false };
    if !ui::detail::lists_commits() || s.tab(&item.id) != Tab::Changes || s.store.commits.contains_key(&item.id) {
        return false;
    }
    ui::detail::load_commits(s, &item);
    s.store.commits.contains_key(&item.id)
}

fn fold_viewed(s: &mut App) -> bool {
    let Some(item) = s.store.selected().cloned() else { return false };
    if s.folded_viewed.contains(&item.id) {
        return false;
    }
    let Some(files) = s.store.diffs.get(&item.id).and_then(|l| l.value()) else { return false };
    let viewed = files.iter().filter(|f| s.store.viewed(f, &item) == Viewed::Yes);
    let keys: Vec<FoldKey> = viewed.map(|f| FoldKey::all_changes(&item.id, &f.id())).collect();
    s.folded_viewed.insert(item.id.clone());
    let any = !keys.is_empty();
    s.collapsed.extend(keys);
    any
}

fn fixture(s: &mut App) {
    let (accounts, diffs, threads) = fixtures::load();
    s.store.load_fixture(accounts, diffs, threads);
    s.store.forge = Forge::Gitlab;
    s.store.tabs = vec![];
    let first = s.store.visible_items().first().map(|m| m.id.clone());
    if let Some(id) = &first {
        s.store.last_seen.insert(id.clone(), (chrono::Utc::now() - chrono::Duration::minutes(90)).timestamp() as f64);
    }
    s.store.select(first);
    s.store.inbox = fixtures::events();
    if let Some(id) = std::env::var_os("MROW_SCENE_THEME") {
        let id = id.to_string_lossy().to_string();
        let mut p = prefs::get();
        p.light_theme = id.clone();
        p.dark_theme = id;
        prefs::set_ephemeral(Some(p));
    }
}

fn scene_guide(s: &mut App) {
    fixture(s);
    let item = s.store.selected().cloned().unwrap();
    let id = item.id.clone();
    let mut p = prefs::get();
    p.experimental_guided_review = true;
    p.review_checkpoints.insert(item.web_url.clone(), "a8b3741d15492c59b33704e76549ea14f3d65593".into());
    prefs::set_ephemeral(Some(p));
    let request = s.store.accounts.get_mut(&Forge::Gitlab).unwrap().open.iter_mut().find(|m| m.id == id).unwrap();
    request.file_count = 5;
    request.description = "Stream one batch at a time and keep the export cursor on the replica.\n\n## Review guide\n- `src/export/cursor.rs` — Check how the cursor advances\n- `tests/export_paging.rs` — Verify the empty batch case".into();
    let mut files = data::analysis::sample().files;
    files.extend(fixtures::filter_files(&["web/src/exports.ts", "README.md"]));
    let mut was = files[0].clone();
    was.diff.push_str("+previous\n");
    s.store.set_viewed(true, &was.prepared(), &item);
    s.store.diffs.insert(id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(files)));
    s.store.diff_refs.insert(
        id,
        data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "5e1f0a9c2b7db84372a1520bd84e2ba9a29f0491".into() },
    );
    let range = s.store.comparison_range(s.store.selected_id.as_deref().unwrap()).unwrap();
    let mut result = data::analysis::sample();
    s.store.scoped_files = Some(data::store::Loadable::Loaded(std::rc::Rc::new(std::mem::take(&mut result.files))));
    s.store.comparison = Some((range, data::store::Loadable::Loaded(std::rc::Rc::new(result))));
}
fn scene_comparison(s: &mut App) {
    scene_guide(s);
    s.store.compare(true);
    s.pending_jump = Some(Jump::Tab(Tab::Changes));
}

fn scene_guide_ask(s: &mut App) {
    scene_comparison(s);
    let id = s.store.selected_id.clone().unwrap();
    let files = s.store.review_files(&id).unwrap().value().unwrap();
    let attachment = ui::detail::guide::attachment(&files[0], 0, Some(&s.store.scope.as_ref().unwrap().from));
    s.ask_visible = true;
    s.ask.insert_fixture(&id, Some("/Users/robin/code/ledger".into()), vec![], ask::Phase::Idle);
    s.ask.chat_mut(&id).attachment = Some(attachment);
}

fn scene_functions(s: &mut App) {
    scene_comparison(s);
    let id = s.store.selected_id.clone().unwrap();
    s.store.expanded_notes.insert(format!("{id}|src/export/job.rs"));
}

fn scene_impact(s: &mut App) {
    scene_functions(s);
    s.pending_jump = Some(Jump::File(Some(0)));
}

fn scene_to_review(s: &mut App) {
    fixture(s);
}

fn scene_review_stack(s: &mut App) {
    scene_to_review(s);
    fixtures::review_stack(&mut s.store);
}

fn scene_changes(s: &mut App) {
    fixture(s);
    s.pending_jump = Some(Jump::Tab(Tab::Changes));
}

fn scene_changes_exports(s: &mut App) {
    scene_changes(s);
    let id = s.store.selected_id.clone().unwrap();
    let files = fixtures::exported_changes();
    s.expanded_exports.insert(s.fold_key(&id, &files[0].id()));
    s.store.diffs.insert(id, data::store::Loadable::Loaded(std::rc::Rc::new(files)));
    let mut p = prefs::get();
    p.quick_filter_hidden = vec![data::file_category::EXPORTED_CHANGES.into()];
    prefs::set_ephemeral(Some(p));
}

fn scene_since_review(s: &mut App) {
    scene_changes(s);
    let item = s.store.selected().unwrap().clone();
    let files = s.store.diffs[&item.id].value().unwrap().clone();
    let mut threads = s.store.discussions[&item.id].value().unwrap().as_ref().clone();
    let (review, updated) = fixtures::since_review(&files, &mut threads);
    prefs::update(|p| {
        p.reviewed_revisions.insert(item.web_url.clone(), review);
    });
    for file in &files[..2] {
        s.store.set_viewed(true, file, &item);
    }
    let request = s.store.accounts.get_mut(&item.forge).unwrap().open.iter_mut().find(|m| m.id == item.id).unwrap();
    request.file_count = updated.len() as i64;
    s.store.diffs.insert(item.id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(updated)));
    s.store.discussions.insert(item.id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
    s.store.diff_refs.insert(
        item.id,
        data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "5e1f0a9c2b7db84372a1520bd84e2ba9a29f0491".into() },
    );
}

fn walkthrough(s: &mut App) {
    let id = s.store.selected_id.clone().unwrap();
    let request = s.store.accounts.get_mut(&Forge::Gitlab).unwrap().open.iter_mut().find(|m| m.id == id).unwrap();
    request.description = "Stream one batch at a time and keep the export cursor on the replica.\n\n## Review guide\n- `web/src/exports.ts` — Start with the client: it asks for one batch at a time\n- `src/export/job.rs` — Check how the job resumes".into();
}

fn scene_overview_first(s: &mut App) {
    fixture(s);
    walkthrough(s);
}

fn scene_changes_reading(s: &mut App) {
    scene_changes(s);
    walkthrough(s);
}

fn scene_overview_return(s: &mut App) {
    scene_since_review(s);
    walkthrough(s);
    s.pending_jump = Some(Jump::Tab(Tab::Overview));
}

fn scene_changes_stacked(s: &mut App) {
    scene_since_review(s);
    walkthrough(s);
    let item = s.store.selected().unwrap().clone();
    let mut files = s.store.diffs[&item.id].value().unwrap().as_ref().clone();
    files.push(fixtures::new_test_file());
    let request = s.store.accounts.get_mut(&item.forge).unwrap().open.iter_mut().find(|m| m.id == item.id).unwrap();
    request.file_count = files.len() as i64;
    s.store.diffs.insert(item.id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(files)));
    s.store.set_head(&item.id, "c41d7e0a9b3f5d2e8a6c1b0f7e9d4a3c2b1f0e8d".into());
    let mut p = prefs::get();
    p.quick_filter_hidden = vec![data::file_category::Category::Tests.key().into()];
    prefs::set_ephemeral(Some(p));
}

fn scene_insights(s: &mut App) {
    fixture(s);
    let (open, done) = fixtures::insights_queue();
    if let Some(a) = s.store.accounts.get_mut(&Forge::Gitlab) {
        a.open.extend(open);
        a.done.extend(done);
    }
    let mut p = prefs::get();
    p.experimental_insights = true;
    prefs::set_ephemeral(Some(p));
    s.insights = Some(ui::insights::Sheet::default());
}

fn scene_insights_hover(s: &mut App) {
    scene_insights(s);
    s.insights = Some(ui::insights::Sheet { hover: Some((ui::insights::Chart::Pace, 9)) });
}

fn scene_insights_empty(s: &mut App) {
    s.store.offline = true;
    let mut p = prefs::get();
    p.experimental_insights = true;
    prefs::set_ephemeral(Some(p));
    s.insights = Some(ui::insights::Sheet::default());
}

fn scene_insights_quiet(s: &mut App) {
    scene_insights_empty(s);
    s.store.accounts.entry(Forge::Gitlab).or_default().last_refreshed = Some(chrono::Utc::now());
}

fn laid_out(mode: DiffMode) {
    let mut p = prefs::get();
    p.diff_mode = mode;
    prefs::set_ephemeral(Some(p));
}

fn scene_diff_inline(s: &mut App) {
    scene_changes(s);
    laid_out(DiffMode::Inline);
}

fn scene_diff_split(s: &mut App) {
    scene_changes(s);
    laid_out(DiffMode::Split);
}

fn scene_hunk_mark(s: &mut App) {
    scene_changes(s);
    s.pending_jump = Some(Jump::Hunk(0, 0));
}

fn scene_hunk_mark_split(s: &mut App) {
    scene_changes(s);
    laid_out(DiffMode::Split);
    s.pending_jump = Some(Jump::Hunk(0, 0));
}

fn scene_discussion(s: &mut App) {
    fixture(s);
    s.pending_jump = Some(Jump::Tab(Tab::Conversation));
}

fn scene_head_moved(s: &mut App) {
    fixture(s);
    let Some(item) = s.store.selected().cloned() else { return };
    s.store.diff_refs.insert(item.id.clone(), data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "a".repeat(40) });
    s.store.set_head(&item.id, "b".repeat(40));
    s.pending_jump = Some(Jump::Tab(Tab::Changes));
}

fn scene_approve_waits(s: &mut App) {
    fixture(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    s.store.discussions.insert(id.clone(), data::store::Loadable::Loaded(Default::default()));
    s.store.diffs.insert(id, data::store::Loadable::Loading);
    s.tip_held = Some("approve");
}

fn scene_approve_draft(s: &mut App) {
    fixture(s);
    let Some(draft) = s.store.visible_items().into_iter().find(|item| item.iid == "301") else { return };
    s.store.select(Some(draft.id.clone()));
    s.store.diffs.insert(draft.id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(fixtures::filter_files(&["src/a.rs"]))));
    s.store.discussions.insert(draft.id, data::store::Loadable::Loaded(Default::default()));
    s.tip_held = Some("approve");
}

fn scene_approve_failed(s: &mut App) {
    scene_approve_draft(s);
    for account in s.store.accounts.values_mut() {
        for item in account.open.iter_mut().filter(|item| item.iid == "301") {
            item.draft = false;
            item.title = item.title.trim_start_matches("Draft: ").to_string();
        }
    }
}

fn scene_unplaced_draft(s: &mut App) {
    scene_changes(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    s.drafts_save.set_unplaced(
        &id,
        "src/export/job.rs",
        27,
        "`written` should start from the cursor here, or a job that resumes counts its rows twice.\n\nSee the retry path.",
    );
}

fn scene_load_failed(s: &mut App) {
    use ask::EntryKind as K;
    fixture(s);
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.store.discussions.insert(id.clone(), data::store::Loadable::Failed("the forge answered 502 Bad Gateway.".into()));
    s.ask_visible = true;
    s.ask.insert_fixture(
        &id,
        Some("/Users/robin/code/ledger".into()),
        vec![
            (K::Question, "What could break, and where should I look first?", 60.0),
            (K::Failure, "Cursor stopped answering: the connection closed before the reply ended.", 50.0),
        ],
        ask::Phase::Idle,
    );
    s.pending_jump = Some(Jump::Tab(Tab::Conversation));
}

fn scene_start_file(s: &mut App) {
    fixture(s);
    let Some(item) = s.store.selected().cloned() else { return };
    if let Some(file) = s.store.diffs.get(&item.id).and_then(|l| l.value()).map(|f| f[0].clone()) {
        s.store.set_viewed(true, &file, &item);
    }
    s.pending_jump = Some(Jump::File(ui::detail::first_unviewed(s, &item)));
}

fn scene_thread_line(s: &mut App) {
    fixture(s);
    s.pending_jump = Some(Jump::Line("t1".into()));
}

fn scene_thread_fold(s: &mut App) {
    fixture(s);
    let id = s.store.selected_id.clone().unwrap_or_default();
    if let Some(threads) = s.store.discussions.get(&id).and_then(|l| l.value()).cloned() {
        let mut threads = (*threads).clone();
        threads.push(fixtures::read_thread());
        s.store.discussions.insert(id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
    }
    s.pending_jump = Some(Jump::File(Some(1)));
}

fn scene_thread_fold_inline(s: &mut App) {
    scene_thread_fold(s);
    laid_out(DiffMode::Inline);
}

fn scene_thread_fold_split(s: &mut App) {
    scene_thread_fold(s);
    laid_out(DiffMode::Split);
}

fn scene_thread_line_inline(s: &mut App) {
    scene_thread_line(s);
    laid_out(DiffMode::Inline);
}

fn scene_thread_line_split(s: &mut App) {
    scene_thread_line(s);
    laid_out(DiffMode::Split);
}

fn scene_thread_keys(s: &mut App) {
    fixture(s);
    s.pending_jump = ui::detail::pick_thread(s, Tab::Changes, "t1");
}

fn scene_talk_keys(s: &mut App) {
    fixture(s);
    s.pending_jump = ui::detail::pick_thread(s, Tab::Conversation, "t4");
}

fn scene_file_keys(s: &mut App) {
    fixture(s);
    s.pending_jump = Some(Jump::File(Some(1)));
}

fn scene_submit_review(s: &mut App) {
    scene_discussion(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    let summary = "Nice work. Two small things inline; neither blocks.";
    s.drafts.insert(app::DraftKey::Summary(id.clone()), rune::TextEdit::new(summary));
    s.review_panel = Some(id);
}

fn scene_review_outbox(s: &mut App) {
    fixture(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    s.pending_jump = Some(Jump::Tab(Tab::Changes));
    if let Some(data::store::Loadable::Loaded(threads)) = s.store.discussions.get(&id) {
        let mut threads = threads.as_ref().clone();
        let note = |note: &mut data::models::Note| {
            note.position.as_mut().map(|p| p.new_line = Some(212));
            note.id = 24;
        };
        if let Some(mut gone) = threads.iter().find(|t| t.id == "draft-22").cloned() {
            gone.id = "draft-24".into();
            gone.notes.iter_mut().for_each(note);
            gone.notes[0].body = "This loop is quadratic in the batch size.\nCan it collect first?".into();
            threads.push(gone);
        }
        s.store.discussions.insert(id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
    }
    s.drafts.insert(app::DraftKey::Summary(id.clone()), rune::TextEdit::new("Nice work overall. The inline notes are small."));
    s.review_panel = Some(id);
}

fn scene_review_outbox_earlier(s: &mut App) {
    fixture(s);
    s.store.switch_forge(Forge::Github);
    let Some(item) = s.store.open().iter().find(|m| m.iid == "42").cloned() else { return };
    s.store.select(Some(item.id.clone()));
    let mut thread = fixtures::inbox_reply();
    thread.notes.iter_mut().for_each(|n| n.pending = true);
    s.store.discussions.insert(item.id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(vec![thread])));
    let files = fixtures::filter_files(&["src/import/dry_run.rs", "src/import/mod.rs", "tests/dry_run.rs"]);
    s.store.diffs.insert(item.id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(files)));
    s.drafts.insert(app::DraftKey::Summary(item.id.clone()), rune::TextEdit::new("Looks right to me now."));
    s.store.set_review_note(&item);
    s.store.show(&data::store::pending_elsewhere(Forge::Github));
    s.review_panel = Some(item.id);
}

fn pending_on(pattern: &data::models::Discussion, note: i64, path: &str, line: i64, body: &str) -> data::models::Discussion {
    let mut thread = pattern.clone();
    thread.id = format!("draft-{note}");
    for n in &mut thread.notes {
        n.id = note;
        n.body = body.into();
        if let Some(p) = n.position.as_mut() {
            (p.new_path, p.old_path, p.new_line) = (Some(path.into()), Some(path.into()), Some(line));
        }
    }
    thread
}

fn pending_pattern(s: &App) -> Option<data::models::Discussion> {
    let id = s.store.selected_id.clone()?;
    let threads = s.store.discussions.get(&id).and_then(data::store::Loadable::value)?;
    threads.iter().find(|t| t.id == "draft-22").cloned()
}

fn scene_review_outbox_many(s: &mut App) {
    fixture(s);
    let (Some(id), Some(pattern)) = (s.store.selected_id.clone(), pending_pattern(s)) else { return };
    s.pending_jump = Some(Jump::Tab(Tab::Changes));
    const MORE: [(&str, i64, &str); 12] = [
        ("src/export/job.rs", 15, "Worth a word on why the cursor is its own type now."),
        ("src/export/job.rs", 16, "Is `Batch` ever zero? The loop below wouldn’t end."),
        ("src/export/job.rs", 20, "Nit: `batch` first reads better at the call sites."),
        ("src/export/job.rs", 24, "Good comment."),
        ("src/export/job.rs", 26, "`usize` here, but the API returns a `u64`.\nOne of them should give."),
        ("src/export/job.rs", 27, "Could `written` start from the cursor, for a job that resumes?"),
        ("web/src/exports.ts", 3, "This import is unused once the poll below goes."),
        ("web/src/exports.ts", 7, "Ten seconds feels long for the first poll."),
        ("web/src/exports.ts", 9, "What does the dashboard show while this waits?"),
        ("docs/exports.md", 1, "The title could say **batches**, since that’s the change."),
        ("docs/exports.md", 3, "Link the job id to the API reference."),
        ("docs/exports.md", 5, "This paragraph repeats the one above it."),
    ];
    if let Some(data::store::Loadable::Loaded(threads)) = s.store.discussions.get(&id) {
        let mut threads = threads.as_ref().clone();
        threads.extend(MORE.iter().enumerate().map(|(i, (path, line, body))| pending_on(&pattern, 30 + i as i64, path, *line, body)));
        s.store.discussions.insert(id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
    }
    s.drafts.insert(app::DraftKey::Summary(id.clone()), rune::TextEdit::new("Nice work overall. The inline notes are small."));
    s.review_panel = Some(id);
}

fn scene_review_outbox_one(s: &mut App) {
    fixture(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    s.pending_jump = Some(Jump::Tab(Tab::Changes));
    if let Some(data::store::Loadable::Loaded(threads)) = s.store.discussions.get(&id) {
        let mut threads = threads.as_ref().clone();
        threads.retain(|t| t.id == "draft-22" || t.notes.iter().all(|n| !n.pending));
        s.store.discussions.insert(id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
    }
    s.review_panel = Some(id);
}

fn scene_review_outbox_mine(s: &mut App) {
    fixture(s);
    let pattern = pending_pattern(s);
    s.store.set_mode(QueueMode::Mine);
    let Some(item) = s.store.mine().iter().find(|m| m.iid == "90").cloned() else { return };
    s.store.select(Some(item.id.clone()));
    s.pending_jump = Some(Jump::Tab(Tab::Changes));
    if let (Some(pattern), Some(data::store::Loadable::Loaded(threads))) = (pattern, s.store.discussions.get(&item.id)) {
        let mut threads = threads.as_ref().clone();
        threads.push(pending_on(&pattern, 41, "src/hooks/receive.rs", 22, "Note to self: the header’s name should be a constant."));
        threads.push(pending_on(&pattern, 42, "tests/hooks.rs", 45, "Add the case of a missing header before this merges."));
        s.store.discussions.insert(item.id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
    }
    s.review_panel = Some(item.id);
}

fn scene_review_outbox_mine_summary(s: &mut App) {
    scene_review_outbox_mine(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    if let Some(data::store::Loadable::Loaded(threads)) = s.store.discussions.get(&id) {
        let mut threads = threads.as_ref().clone();
        threads.iter_mut().flat_map(|t| &mut t.notes).for_each(|n| n.pending = false);
        s.store.discussions.insert(id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
    }
    s.drafts.insert(app::DraftKey::Summary(id), rune::TextEdit::new("Both notes are for me: I’ll fix them before this merges."));
    s.store.show("Your comments were posted, but your summary couldn’t be: glab: 502 Bad Gateway (HTTP 502). It’s still in the box.");
}

fn scene_edit_draft(s: &mut App) {
    scene_discussion(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    if let Some(note) = s.pending_note(&id, 21) {
        s.edit_pending(&id, &note);
    }
}

fn scene_edit_comment(s: &mut App) {
    scene_discussion(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    s.edit_posted(&id, "t1", 7);
}

fn scene_delete_comment(s: &mut App) {
    scene_discussion(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    s.confirm_delete = Some((id, "t1".into(), 7));
}

fn scene_tabs(s: &mut App) {
    fixture(s);
    let ids: Vec<String> = s.store.visible_items().iter().take(2).map(|m| m.id.clone()).collect();
    for id in &ids {
        s.store.open_tab(id, false);
    }
    if let Some(id) = ids.first() {
        s.store.select(Some(id.clone()));
    }
    s.details.insert(format!("{}#1", ids[0]), true);
}

fn scene_tabs_overflow(s: &mut App) {
    fixture(s);
    let ids = s.store.every_id();
    for id in &ids {
        s.store.open_tab(id, false);
    }
    s.store.select(ids.get(1).cloned());
}

fn scene_tabs_reorder(s: &mut App) {
    fixture(s);
    let mut p = prefs::get();
    p.experimental_tab_reorder = true;
    prefs::set_ephemeral(Some(p));
    let ids: Vec<String> = s.store.visible_items().iter().map(|m| m.id.clone()).collect();
    for id in ids.iter().take(2) {
        s.store.open_tab(id, false);
    }
    s.store.select(ids.get(2).cloned());
}

fn scene_tabs_reorder_overflow(s: &mut App) {
    scene_tabs_overflow(s);
    let mut p = prefs::get();
    p.experimental_tab_reorder = true;
    prefs::set_ephemeral(Some(p));
}

fn scene_line_comment(s: &mut App) {
    scene_changes(s);
    let id = s.store.selected_id.clone().unwrap_or_default();
    let file = s.store.diffs.get(&id).and_then(|l| l.value()).map(|f| f[0].id()).unwrap_or_default();
    s.line_comment = Some(app::DraftKey::Line(id, file, 8));
}

/// Spelling marks come from the system's dictionaries (on Linux, Hunspell's), so a machine
/// without any draws this as it would with the experiment off.
fn scene_composer_spellcheck(s: &mut App) {
    scene_line_comment(s);
    let mut p = prefs::get();
    p.experimental_spellcheck = true;
    prefs::set_ephemeral(Some(p));
    let draft = "Could this recieve its cursor from the primery instead? `replica.rowz()` can lag a second behind.\n\n```rust\nlet cursr = primary.cursor(self.ledger)?;\n```";
    if let Some(key) = s.line_comment.clone() {
        s.drafts.insert(key, rune::TextEdit::new(draft));
    }
}

fn scene_find_changes(s: &mut App) {
    fixture(s);
    ui::detail::find::scene(s, Tab::Changes, "cursor", 2);
}

fn scene_find_empty(s: &mut App) {
    fixture(s);
    ui::detail::find::scene(s, Tab::Changes, "ledger_v2", 0);
}

fn scene_find_discussion(s: &mut App) {
    fixture(s);
    ui::detail::find::scene(s, Tab::Conversation, "the", 1);
}

fn scene_files_hidden(s: &mut App) {
    scene_changes_stacked(s);
    prefs::set_ephemeral(Some(prefs::Prefs { files_hidden: true, ..prefs::get() }));
}

fn scene_line_range(s: &mut App) {
    scene_changes(s);
    let mut p = prefs::get();
    p.experimental_line_ranges = true;
    prefs::set_ephemeral(Some(p));
    let id = s.store.selected_id.clone().unwrap_or_default();
    let Some(file) = s.store.diffs.get(&id).and_then(|l| l.value()).and_then(|f| f.first()).cloned() else { return };
    s.line_comment = s.line_range.pick(&id, &file, false, 12, 14);
}

fn scene_line_range_thread(s: &mut App) {
    fixture(s);
    let mut p = prefs::get();
    p.experimental_line_ranges = true;
    prefs::set_ephemeral(Some(p));
    let id = s.store.selected_id.clone().unwrap_or_default();
    if let Some(threads) = s.store.discussions.get(&id).and_then(|l| l.value()).cloned() {
        let mut threads = (*threads).clone();
        for position in threads.iter_mut().filter(|t| t.id == "t1").flat_map(|t| &mut t.notes).filter_map(|n| n.position.as_mut()) {
            let end = |line: i64| data::models::RangeEnd { line_code: None, kind: Some("new".into()), old_line: None, new_line: Some(line) };
            position.line_range = Some(data::models::LineRange { start: end(24), end: end(28) });
        }
        s.store.discussions.insert(id, data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
    }
    s.pending_jump = ui::detail::pick_thread(s, Tab::Changes, "t1");
}

fn scene_big_diff(s: &mut App) {
    scene_changes(s);
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.store.diffs.insert(id, crate::data::store::Loadable::Loaded(std::rc::Rc::new(fixtures::big_diff(40, 300))));
}

fn scene_quick_filter(s: &mut App, paths: &[&str], hide: &[data::file_category::Category]) {
    scene_changes(s);
    let mut p = prefs::get();
    p.quick_filter_hidden = hide.iter().map(|c| c.key().to_string()).collect();
    prefs::set_ephemeral(Some(p));
    let Some(id) = s.store.selected_id.clone() else { return };
    if let Some(threads) = s.store.discussions.get(&id).and_then(|l| l.value()).cloned() {
        let mut threads: Vec<_> = threads.iter().take(1).cloned().collect();
        if let (Some(thread), Some(on)) = (threads.first_mut(), paths.iter().find(|p| p.ends_with("cursor_test.go"))) {
            for note in &mut thread.notes {
                note.position = Some(data::models::Position {
                    new_path: Some(on.to_string()),
                    old_path: Some(on.to_string()),
                    new_line: Some(2),
                    old_line: None,
                    head_sha: None,
                    line_range: None,
                });
            }
        }
        s.store.discussions.insert(id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
    }
    s.store.diffs.insert(id, data::store::Loadable::Loaded(std::rc::Rc::new(fixtures::filter_files(paths))));
}

fn scene_changes_filtered(s: &mut App) {
    use data::file_category::Category::{Stories, Tests};
    scene_quick_filter(s, fixtures::FILTER_PATHS, &[Tests, Stories]);
}

fn scene_changes_filtered_narrow(s: &mut App) {
    scene_changes_filtered(s);
    s.sidebar_width = 520.0;
}

fn scene_changes_filtered_thread(s: &mut App) {
    scene_changes_filtered(s);
    s.pending_jump = Some(Jump::Line("t1".into()));
}

fn scene_changes_filter_open(s: &mut App) {
    scene_quick_filter(s, fixtures::FILTER_PATHS, &[]);
}

fn scene_changes_filtered_empty(s: &mut App) {
    scene_quick_filter(s, fixtures::FILTER_ONLY_SKIMMABLE, &data::file_category::Category::ALL);
}

fn scene_settings_experimental(s: &mut App) {
    scene_settings_tab(s, ui::settings::Tab::Experimental);
}

fn scene_settings_shortcuts(s: &mut App) {
    let mut p = prefs::get();
    p.experimental_shortcuts = true;
    p.shortcuts.insert("settings".into(), "ctrl+alt+comma".into());
    prefs::set_ephemeral(Some(p));
    scene_settings_tab(s, ui::settings::Tab::Shortcuts);
    if let Some(taken) = ui::actions::keys_for("filter") {
        s.shortcuts.refuse("find", taken);
    }
}

fn scene_big_diff_viewed(s: &mut App) {
    scene_big_diff(s);
    let Some(item) = s.store.selected().cloned() else { return };
    let files = s.store.diffs.get(&item.id).and_then(|l| l.value()).cloned().unwrap_or_default();
    for path in ["src/", "src/export/", "src/db/", "web/"] {
        s.folders.insert(format!("{}|{path}", item.id), true);
    }
    for file in files.iter().filter(|f| f.new_path.starts_with("src/db/") || f.new_path.starts_with("src/export/csv/") || f.new_path == "src/export/job.rs") {
        s.store.set_viewed(true, file, &item);
    }
}

fn scene_changes_tree_cursor(s: &mut App) {
    scene_big_diff_viewed(s);
    let Some(id) = s.store.selected_id.clone() else { return };
    s.file_list.show(&id, "src/export/cursor.rs");
}

fn scene_changes_file_filter(s: &mut App) {
    scene_big_diff(s);
    let mut p = prefs::get();
    p.experimental_file_filter = true;
    prefs::set_ephemeral(Some(p));
    let Some(id) = s.store.selected_id.clone() else { return };
    s.file_list.narrow(&id, "export");
}

fn scene_commits(s: &mut App) {
    scene_commits_fresh(s);
    let Some(item) = s.store.selected().cloned() else { return };
    let set = s.store.commits.get(&item.id).and_then(|l| l.value()).cloned().unwrap_or_default();
    s.store.set_commit_mark(&item, &set.commits[0].sha, Some(data::models::CommitMark::Viewed));
    s.store.set_commit_mark(&item, &set.commits[1].sha, Some(data::models::CommitMark::Skipped));
}

fn scene_commits_fresh(s: &mut App) {
    scene_changes(s);
    let mut p = prefs::get();
    p.commits_mode = true;
    prefs::set_ephemeral(Some(p));
    let id = s.store.selected_id.clone().unwrap_or_default();
    let set = data::models::CommitSet::new(fixtures::commits());
    s.store.commits.insert(id, data::store::Loadable::Loaded(std::rc::Rc::new(set)));
}

fn scene_commits_partial(s: &mut App) {
    use data::models::{Cut, FilesRead};
    scene_commits_fresh(s);
    let mut commits = fixtures::commits();
    commits[1].set_files(Vec::new());
    commits[1].files_read = FilesRead::Failed("HTTP 502".into());
    commits[2].files_read = FilesRead::Capped;
    let set = data::models::CommitSet { cut: Some(Cut::Oldest), ..data::models::CommitSet::new(commits) };
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.store.commits.insert(id, data::store::Loadable::Loaded(std::rc::Rc::new(set)));
}

fn scene_commits_reading(s: &mut App) {
    use data::models::FilesRead;
    scene_changes(s);
    let mut p = prefs::get();
    p.commits_mode = true;
    prefs::set_ephemeral(Some(p));
    let id = s.store.selected_id.clone().unwrap_or_default();
    let mut commits = fixtures::commits();
    for commit in &mut commits[2..] {
        commit.set_files(Vec::new());
        commit.files_read = FilesRead::Waiting;
    }
    let set = data::models::CommitSet::new(commits);
    s.store.commits.insert(id, data::store::Loadable::Loaded(std::rc::Rc::new(set)));
}

#[cfg(test)]
pub(crate) fn land_commits_reading(s: &mut App, count: usize) {
    let id = s.store.selected_id.clone().unwrap_or_default();
    land_commits_reading_of(s, &id, count);
}

#[cfg(test)]
pub(crate) fn land_commits_reading_of(s: &mut App, id: &str, count: usize) {
    let Some(data::store::Loadable::Loaded(set)) = s.store.commits.get_mut(id) else { return };
    let at = set.read();
    let all = fixtures::commits();
    let end = (at + count).min(all.len());
    if at >= end {
        return;
    }
    let landed = all[at..end].to_vec();
    std::rc::Rc::make_mut(set).land(landed);
}

fn scene_huge_diff(s: &mut App) {
    scene_changes(s);
    let id = s.store.selected_id.clone().unwrap_or_default();
    let files = fixtures::big_diff(1000, 20);
    for folder in data::file_tree::FileTree::new(&files).folders {
        s.folders.insert(format!("{id}|{}", folder.path), true);
    }
    s.store.diffs.insert(id, crate::data::store::Loadable::Loaded(std::rc::Rc::new(files)));
}

fn scene_diff_context(s: &mut App) {
    use crate::data::store::Loadable;
    scene_changes(s);
    let Some(item) = s.store.selected().cloned() else { return };
    let mut files = s.store.diffs.get(&item.id).and_then(|l| l.value()).map(|f| f.as_ref().clone()).unwrap_or_default();
    let wide = fixtures::job_rs_wide();
    files[0] = wide.clone();
    s.store.diffs.insert(item.id.clone(), Loadable::Loaded(std::rc::Rc::new(files)));
    let head = fixtures::HEAD.to_string();
    s.store.diff_refs.insert(item.id.clone(), data::models::DiffRefs { base_sha: "a07c3e".into(), start_sha: "a07c3e".into(), head_sha: head.clone() });
    s.store.insert_file_text(&head, &wide.new_path, fixtures::JOB_RS);
    s.pending_jump = Some(Jump::Gap(0, 1));
}

fn scene_ask(s: &mut App) {
    fixture(s);
    s.ask_visible = true;
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.ask.insert_fixture(&id, Some("/Users/robin/code/ledger".into()), vec![], ask::Phase::Idle);
}

fn scene_ask_chat(s: &mut App) {
    use ask::EntryKind as K;
    fixture(s);
    s.ask_visible = true;
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.ask.insert_fixture(
        &id,
        Some("/Users/robin/code/ledger".into()),
        vec![
            (K::Question, "What could break, and where should I look first?", 60.0),
            (K::Context, "Description, 3 changed files, 2 threads", 60.0),
            (K::Thought, "The job now holds a cursor across batches. If the replica lags, a batch could miss rows written after the cursor was taken, so the export would be short without any error.", 52.0),
            (K::Tool { kind: "read".into(), done: Some(true) }, "Read src/export/job.rs (1 - 80)", 40.0),
            (K::Tool { kind: "search".into(), done: Some(true) }, "Grep \"Cursor::after\" in src", 30.0),
            (K::Answer, "Two places deserve a look first.\n\n1. **Replica lag.** `ExportJob` takes its cursor from the replica, so rows written in the last second or two can be skipped. Nothing reports it, the file is just short.\n2. **The batch size.** `Batch::rows(5_000)` is fixed; a ledger with very wide rows could still hold the connection for a while.\n\n```src/export/job.rs lines 28–31\nlet rows = replica.rows(self.ledger, self.cursor.after(), self.batch)?;\nwriter.write_all(&rows)?;\nself.cursor = rows.last_cursor();\n```\n\nI’d add a check that compares the exported count with the primary’s once the job ends.", 20.0),
            (K::Question, "Is there a test for the empty ledger case?", 6.0),
            (K::Tool { kind: "read".into(), done: None }, "Read tests/export_test.rs", 2.0),
        ],
        ask::Phase::Working,
    );
}

fn scene_ask_long(s: &mut App) {
    ask_long(s, 60);
}

fn ask_long(s: &mut App, turns: usize) {
    fixture(s);
    s.ask_visible = true;
    let id = s.store.selected_id.clone().unwrap_or_default();
    let turns = fixtures::long_chat(turns);
    let entries = turns.iter().map(|(kind, text, ago)| (kind.clone(), text.as_str(), *ago)).collect();
    s.ask.insert_fixture(&id, Some("/Users/robin/code/ledger".into()), entries, ask::Phase::Idle);
}

fn scene_ask_edit_new(s: &mut App) {
    scene_mine(s);
    prefs::set_ephemeral(None);
    prefs::update(|p| p.ask_can_edit = true);
    s.ask_visible = true;
    let id = s.store.mine().iter().find(|m| m.iid == "90").map(|m| m.id.clone()).unwrap_or_default();
    s.store.select(Some(id.clone()));
    s.ask.insert_fixture(&id, Some("/Users/robin/code/hooks".into()), vec![], ask::Phase::Idle);
    s.ask.chat_mut(&id).mine = true;
}

fn scene_ask_edit(s: &mut App) {
    use ask::EntryKind as K;
    scene_ask_edit_new(s);
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.ask.insert_fixture(
        &id,
        Some("/Users/robin/code/hooks".into()),
        vec![
            (K::Question, "Address the open review threads: make the changes, then run the relevant tests", 90.0),
            (K::Context, "Description, 2 changed files, 2 threads", 90.0),
            (K::Thought, "Maya wants the signature compared in constant time, and the second thread asks for a test with a stale timestamp.", 84.0),
            (K::Tool { kind: "read".into(), done: Some(true) }, "Read src/hooks/receive.rs", 80.0),
            (K::Tool { kind: "edit".into(), done: Some(true) }, "Edit src/hooks/receive.rs", 70.0),
            (K::Tool { kind: "edit".into(), done: Some(true) }, "Edit tests/hooks.rs", 60.0),
            (K::Tool { kind: "execute".into(), done: Some(true) }, "cargo test --test hooks", 50.0),
            (K::Answer, "Both threads are addressed.\n\n- **Constant-time compare.** `verify` now checks the signature with `subtle::ConstantTimeEq` instead of `==`.\n- **Stale timestamps.** A new test, `rejects_a_stale_timestamp`, sends a delivery signed six minutes ago and expects a 401.\n\nI ran `cargo test --test hooks`: all 9 tests pass. Nothing is committed yet.", 20.0),
        ],
        ask::Phase::Idle,
    );
    let chat = s.ask.chat_mut(&id);
    chat.reach = ask::agents::Reach::Edit;
    let folder = "/Users/robin/Library/Application Support/Mrow/worktrees/fieldnotes-hooks/robin-verify-signatures-5c1e09ab".into();
    chat.workspace = Some(ask::workspace::Workspace { folder, detached_from: Some("origin".into()), at_tip: true });
}

fn scene_ask_steer(s: &mut App) {
    scene_ask_chat(s);
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.ask.steer(&id, "Skip the tests for now. Is the cursor safe if the job restarts halfway?");
}

fn scene_ask_comment(s: &mut App) {
    use ask::EntryKind as K;
    fixture(s);
    s.ask_visible = true;
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.ask.insert_fixture(
        &id,
        Some("/Users/robin/code/ledger".into()),
        vec![
            (K::Question, "Draft comments for the replica lag problem.", 40.0),
            (K::Context, "Description, 3 changed files, 2 threads", 40.0),
            (K::Tool { kind: "read".into(), done: Some(true) }, "Read src/export/job.rs (1 - 80)", 30.0),
            (
                K::Answer,
                "One on the cursor, and one for the whole change:\n\n```comment src/export/job.rs:15\nThe cursor comes from the replica, so rows written in the last second or two before a batch can be skipped. Could the job take its first cursor from the primary?\n```\n\n```comment\nThe export can come out short without an error when the replica lags. A check that compares the exported row count with the primary's when the job ends would catch it.\n```",
                10.0,
            ),
        ],
        ask::Phase::Idle,
    );
}

fn scene_ask_review(s: &mut App) {
    fixture(s);
    s.ask_visible = true;
    s.pending_jump = Some(Jump::Tab(Tab::Changes));
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.ask.insert_fixture(&id, Some("/Users/robin/code/ledger".into()), vec![], ask::Phase::Idle);
    ui::detail::outbox::attach_review(s, &id);
}

fn scene_hunk_ask(s: &mut App) {
    scene_changes(s);
    s.ask_visible = true;
    let id = s.store.selected_id.clone().unwrap_or_default();
    s.ask.insert_fixture(&id, Some("/Users/robin/code/ledger".into()), vec![], ask::Phase::Idle);
}

fn scene_reviewed(s: &mut App) {
    fixture(s);
    s.store.set_mode(QueueMode::Reviewed);
}

fn scene_done(s: &mut App) {
    fixture(s);
    s.store.set_mode(QueueMode::Done);
}

fn scene_mine(s: &mut App) {
    fixture(s);
    s.store.set_mode(QueueMode::Mine);
}

fn scene_snooze_date(s: &mut App) {
    scene_snooze_date_from(s, ui::snooze_date::From::Row);
}

fn scene_snooze_date_command(s: &mut App) {
    scene_snooze_date_from(s, ui::snooze_date::From::Command);
}

fn scene_snooze_date_from(s: &mut App, from: ui::snooze_date::From) {
    fixture(s);
    let mut p = prefs::get();
    p.experimental_snooze_date = true;
    prefs::set_ephemeral(Some(p));
    if let Some(id) = s.store.selected_id.clone() {
        ui::snooze_date::show(s, &id, from);
    }
}

fn scene_snoozed_folded(s: &mut App) {
    fixture(s);
    let more = fixtures::more_reviews();
    if let Some(a) = s.store.accounts.get_mut(&Forge::Gitlab) {
        a.open.extend(more.iter().cloned());
    }
    s.store.holds = fixtures::holds(&more, &[("97", fixtures::tomorrow()), ("312", Hold::Change), ("58", Hold::Mute)], false);
}

fn scene_snoozed(s: &mut App) {
    scene_snoozed_folded(s);
    s.store.snoozed_open = true;
}

fn scene_mine_snoozed(s: &mut App) {
    scene_mine(s);
    let mine = s.store.mine().to_vec();
    s.store.holds = fixtures::holds(&mine, &[("90", fixtures::tomorrow()), ("307", Hold::Change), ("233", Hold::Mute)], true);
    s.store.snoozed_open = true;
}

fn scene_waiting(s: &mut App) {
    scene_snoozed_folded(s);
    if let Some(a) = s.store.accounts.get_mut(&Forge::Gitlab) {
        a.open.push(fixtures::pushed_review());
    }
    s.store.waiting_open = true;
}

fn scene_mine_stack(s: &mut App) {
    scene_mine(s);
    let held = s.store.mine().iter().find(|m| m.iid == "241").map(|m| m.id.clone());
    s.store.select(held);
}

fn scene_mine_open(s: &mut App) {
    scene_mine(s);
    let bottom = s.store.mine().iter().find(|m| m.iid == "240").map(|m| m.id.clone());
    if let Some(key) = &bottom {
        s.store.toggle_stack(key);
    }
    s.store.select(bottom);
}

fn scene_mine_confirm(s: &mut App) {
    scene_mine_open(s);
    if let Some(id) = s.store.selected_id.clone() {
        s.confirm = Some((id, app::Confirm::Stack));
    }
}

fn scene_mine_merging(s: &mut App) {
    scene_mine_open(s);
    if let Some(bottom) = s.store.selected().cloned() {
        s.store.diff_refs.insert(
            bottom.id.clone(),
            data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "5e1f0a9c2b7db84372a1520bd84e2ba9a29f0491".into() },
        );
        s.store.merge_stack(&bottom);
    }
    s.store.busy = Some("Merging !240…".into());
}

fn scene_mine_work(s: &mut App) {
    scene_mine(s);
    let changes = s.store.mine().iter().find(|m| m.iid == "90").map(|m| m.id.clone());
    if let Some(id) = &changes {
        s.store.last_seen.insert(id.clone(), (chrono::Utc::now() - chrono::Duration::minutes(90)).timestamp() as f64);
    }
    s.store.select(changes);
}

fn scene_mine_waiting(s: &mut App) {
    scene_mine(s);
    s.store.mine_filter = Some(data::mine::Standing::Waiting);
    let first = s.store.visible_items().first().map(|m| m.id.clone());
    s.store.select(first);
}

fn scene_mine_quiet(s: &mut App) {
    scene_mine(s);
    let quiet = s.store.mine().iter().find(|m| m.iid == "307").map(|m| m.id.clone());
    s.store.select(quiet);
}

fn favourite_reviewers() {
    let mut favourites = data::reviewers::Favourites::default();
    for person in fixtures::people().iter().filter(|p| ["marta.n", "maya.lind"].contains(&p.username.as_str())) {
        favourites.toggle(person);
    }
    favourites.set_default(Some("maya.lind"));
    let mut p = prefs::get();
    p.favourite_reviewers.insert("gitlab:gitlab.example.com".into(), favourites);
    prefs::set_ephemeral(Some(p));
}

fn project_people(s: &mut App) {
    let Some(item) = s.store.selected().cloned() else { return };
    s.store.people.insert(data::store::Store::people_key(&item, ""), data::store::Loadable::Loaded(std::rc::Rc::new(fixtures::people())));
}

fn scene_mine_ready(s: &mut App) {
    scene_mine(s);
    favourite_reviewers();
    let id = s.store.mine().iter().find(|m| m.iid == "233").map(|m| m.id.clone());
    s.store.select(id.clone());
    project_people(s);
    if let Some(id) = id {
        s.confirm = Some((id, app::Confirm::Ready));
    }
}

fn scene_mine_unasked(s: &mut App) {
    scene_mine_quiet(s);
    favourite_reviewers();
    project_people(s);
    let id = s.store.selected_id.clone();
    if let Some(account) = s.store.accounts.get_mut(&Forge::Gitlab) {
        for m in account.mine.iter_mut().filter(|m| Some(&m.id) == id.as_ref()) {
            m.reviewers.clear();
        }
    }
}

fn scene_reviewers_favourites(s: &mut App) {
    scene_reviewers(s);
    s.people_filter = rune::TextEdit::new("");
}

fn scene_reviewers(s: &mut App) {
    scene_mine_quiet(s);
    favourite_reviewers();
    project_people(s);
    let Some(item) = s.store.selected().cloned() else { return };
    s.pick_reviewers(&item.id);
    s.people_filter = rune::TextEdit::new("ma");
}

fn scene_edit_request(s: &mut App) {
    scene_mine(s);
    let id = s.store.mine().iter().find(|m| m.iid == "231").map(|m| m.id.clone());
    s.store.select(id.clone());
    let Some(id) = id else { return };
    s.edit_request(&id);
    if let Some(edit) = &mut s.request_edit {
        edit.title.focused = true;
        edit.description = rune::TextEdit::new(
            "The v1 export endpoint has had no callers since March.\n\nThis removes the route, its handler and the tests that covered it. Clients on v1 get a 410 with a link to the v2 docs.",
        );
    }
}

fn scene_mine_rebase(s: &mut App) {
    scene_mine(s);
    let id = s.store.mine().iter().find(|m| m.iid == "231").map(|m| m.id.clone());
    if let Some(account) = s.store.accounts.get_mut(&Forge::Gitlab) {
        for m in account.mine.iter_mut().filter(|m| Some(&m.id) == id.as_ref()) {
            m.merge_status = Some("need_rebase".into());
        }
    }
    s.store.select(id);
}

fn scene_mine_close(s: &mut App) {
    scene_mine(s);
    let id = s.store.mine().iter().find(|m| m.iid == "92").map(|m| m.id.clone());
    s.store.select(id.clone());
    if let Some(id) = id {
        s.confirm = Some((id, app::Confirm::Close));
    }
}

fn scene_inbox(s: &mut App) {
    fixture(s);
    s.inbox_open = true;
}

fn scene_inbox_grouped(s: &mut App) {
    use data::store::Loadable;
    use std::rc::Rc;

    scene_inbox(s);
    s.store.inbox = fixtures::grouped_events();
    s.store.discussions.insert(fixtures::request_id(Forge::Github, "fieldnotes/cli", "42"), Loadable::Loaded(Rc::new(vec![fixtures::inbox_reply()])));
    let failed = s.store.inbox.iter().find(|e| e.kind == data::inbox::Kind::PipelineFailed).unwrap();
    let jobs = fixtures::jobs(&failed.url);
    if let Some(job) = jobs.iter().find(|j| j.failed_hard()) {
        let key = data::store::Store::log_key(&failed.request, job.id);
        let log = data::models::JobLog::tail(fixtures::JOB_LOG.as_bytes(), data::models::LOG_LINES);
        s.store.job_logs.insert(key, Loadable::Loaded(Rc::new(log)));
    }
    s.store.jobs.insert(failed.request.clone(), Loadable::Loaded(Rc::new(jobs)));
}

fn scene_inbox_mine(s: &mut App) {
    scene_mine(s);
    s.store.inbox = fixtures::events();
}

fn scene_inbox_empty(s: &mut App) {
    fixture(s);
    s.store.inbox.clear();
    s.inbox_open = true;
}

fn scene_palette(s: &mut App) {
    fixture(s);
    s.palette = ui::palette::Palette { query: rune::TextEdit::new(""), pick: 0, open: true };
}

fn scene_palette_query(s: &mut App) {
    fixture(s);
    s.palette = ui::palette::Palette { query: rune::TextEdit::new("ex"), pick: 1, open: true };
}

fn scene_all_accounts(s: &mut App) {
    fixture(s);
    fixtures::github_extras(&mut s.store.accounts);
    s.store.set_all_accounts(true);
    let first = s.store.visible_items().first().map(|m| m.id.clone());
    s.store.select(first);
}

fn scene_all_accounts_mine(s: &mut App) {
    scene_all_accounts(s);
    s.store.set_mode(QueueMode::Mine);
    for forge in [Forge::Gitlab, Forge::Github] {
        let bottom = s.store.accounts[&forge].mine.iter().find(|m| matches!(m.iid.as_str(), "240" | "44")).map(|m| m.id.clone());
        if let Some(key) = bottom {
            s.store.toggle_stack(&key);
        }
    }
    let github = s.store.accounts[&Forge::Github].mine.iter().find(|m| m.iid == "45").map(|m| m.id.clone());
    s.store.select(github);
}

fn scene_queue_crowded(s: &mut App) {
    scene_all_accounts(s);
    let id = fixtures::request_id(Forge::Gitlab, "fieldnotes/ledger", "214");
    s.store.select(Some(id.clone()));
    fixtures::review_stack(&mut s.store);
    if let Some(item) = s.store.accounts.get_mut(&Forge::Gitlab).and_then(|a| a.open.iter_mut().find(|m| m.id == id)) {
        item.draft = true;
        item.first_requested_at = item.requested_at - chrono::Duration::days(2);
        item.pipeline = Some(data::models::PipelineStatus::Failed);
    }
}

fn scene_footer_full(s: &mut App) {
    scene_all_accounts_offline(s);
    let said = data::limits::message(Forge::Gitlab.name(), Some(chrono::Local::now() + chrono::Duration::minutes(7)));
    let fetch = s.store.start_refresh();
    s.store.land_queue(fetch, vec![(Forge::Gitlab, Err(said))]);
    s.updater.insert_fixture("9.9.9");
}

fn scene_all_accounts_palette(s: &mut App) {
    scene_all_accounts(s);
    s.palette = ui::palette::Palette { query: rune::TextEdit::new("export"), pick: 1, open: true };
}

fn scene_all_accounts_offline(s: &mut App) {
    scene_all_accounts(s);
    if let Some(a) = s.store.accounts.get_mut(&Forge::Github) {
        a.error = Some("gh couldn’t reach github.com.".into());
    }
}

fn scene_github(s: &mut App) {
    fixture(s);
    s.store.switch_forge(Forge::Github);
}

fn scene_empty(s: &mut App) {
    s.store.offline = true;
}

fn scene_queue_loading(s: &mut App) {
    s.store.offline = true;
    s.store.is_loading = true;
}

fn scene_slowed_down(s: &mut App) {
    fixture(s);
    s.store.switch_forge(Forge::Github);
    let said = data::limits::message(Forge::Github.name(), Some(chrono::Local::now() + chrono::Duration::minutes(7)));
    let fetch = s.store.start_refresh();
    s.store.land_queue(fetch, vec![(Forge::Github, Err(said))]);
}

fn first_run_answers(s: &mut App, answers: [(Forge, &str); 2]) {
    s.store.offline = true;
    for (forge, answer) in answers {
        let cli = forge.cli();
        let error = match answer {
            "missing" => format!("Couldn’t find {}. Install it ({}) or set its path in Settings.", cli.name, data::paths::install_hint(cli.name)),
            _ => cli.tidy("no authentication source is provided. Login first", 4),
        };
        s.store.accounts.insert(forge, data::store::Account { error: Some(error), ..Default::default() });
    }
}

fn scene_first_run(s: &mut App) {
    let mut p = prefs::get();
    p.hostname = "git.fieldnotes.example".into();
    prefs::set_ephemeral(Some(p));
    first_run_answers(s, [(Forge::Gitlab, "signed-out"), (Forge::Github, "signed-out")]);
}

fn scene_first_run_one(s: &mut App) {
    first_run_answers(s, [(Forge::Gitlab, "signed-out"), (Forge::Github, "missing")]);
}

fn scene_no_sidebar(s: &mut App) {
    fixture(s);
    s.sidebar_visible = false;
}

fn scene_settings(s: &mut App) {
    fixture(s);
    s.settings_open = true;
}

fn scene_settings_tab(s: &mut App, tab: ui::settings::Tab) {
    fixture(s);
    s.settings_open = true;
    s.settings_tab = tab;
}

fn scene_settings_queue(s: &mut App) {
    scene_settings_tab(s, ui::settings::Tab::Queue);
    favourite_reviewers();
}

fn scene_settings_notifications(s: &mut App) {
    scene_settings_tab(s, ui::settings::Tab::Notifications);
}

fn scene_settings_ask(s: &mut App) {
    scene_settings_tab(s, ui::settings::Tab::Ask);
}

fn scene_settings_appearance(s: &mut App) {
    scene_settings_tab(s, ui::settings::Tab::Appearance);
    let mut p = prefs::get();
    if let Some((id, _)) = ui::theme::theme_options(true).get(2) {
        p.dark_theme = id.to_string();
    }
    p.appearance = prefs::Appearance::Dark;
    prefs::set_ephemeral(Some(p));
}

fn scene_settings_updates(s: &mut App) {
    scene_settings_tab(s, ui::settings::Tab::Updates);
}

fn scene_settings_accounts_long(s: &mut App) {
    scene_settings(s);
    s.settings.hostname = rune::TextEdit::new("gitlab.platform-engineering.internal.fieldnotes.example.com:8443");
    s.settings.glab_path = rune::TextEdit::new("/home/robin/.local/share/toolchains/forge-clis/2026.11/bin/glab");
    if let Some(account) = s.store.accounts.get_mut(&data::forge::Forge::Github) {
        account.me = None;
        account.error = Some(
            "gh couldn\u{2019}t reach github.com: the token in the keyring has expired and the device flow timed out. Run \u{201c}gh auth login\u{201d} in a terminal.".into(),
        );
    }
}

fn scene_settings_experimental_on(s: &mut App) {
    let mut p = prefs::get();
    p.experimental_guided_review = true;
    p.experimental_snooze_date = true;
    p.experimental_insights = true;
    prefs::set_ephemeral(Some(p));
    scene_settings_tab(s, ui::settings::Tab::Experimental);
}

fn scene_whats_new_long(s: &mut App) {
    fixture(s);
    s.whats_new = Some(ui::whats_new::Tour::new(fixtures::long_release(), 0.0));
}

fn scene_update(s: &mut App) {
    fixture(s);
    s.updater.insert_fixture("0.2.0");
    s.settings_open = true;
}

fn scene_toast(s: &mut App) {
    fixture(s);
    s.store.show("Copied maya/batched-exports");
}

fn scene_tooltip(s: &mut App) {
    fixture(s);
    s.tip_held = Some("refresh");
}

fn scene_tooltip_custom(s: &mut App) {
    let mut p = prefs::get();
    p.experimental_shortcuts = true;
    p.shortcuts.insert("refresh".into(), "ctrl+alt+shift+u".into());
    prefs::set_ephemeral(Some(p));
    scene_tooltip(s);
}

fn scene_toast_stack(s: &mut App) {
    fixture(s);
    s.store.show("Copied maya/batched-exports");
    let ids: Vec<String> = s.store.visible_items().iter().take(2).map(|m| m.id.clone()).collect();
    if let [first, second] = &ids[..] {
        s.store.snooze(second, Hold::Mute);
        s.store.snooze(first, fixtures::tomorrow());
    }
}

fn scene_toast_over_sheet(s: &mut App) {
    scene_toast_stack(s);
    s.settings_open = true;
}

fn scene_toast_over_panel(s: &mut App) {
    scene_toast_stack(s);
    s.inbox_open = true;
}

fn with_jobs(s: &mut App, iid: &str, log: bool) {
    let Some(item) = s.store.open().iter().chain(s.store.mine()).find(|m| m.iid == iid).cloned() else { return };
    s.store.select(Some(item.id.clone()));
    let jobs = fixtures::jobs(&item.web_url);
    if log && let Some(failed) = jobs.iter().find(|j| j.failed_hard()) {
        let key = data::store::Store::log_key(&item.id, failed.id);
        let tail = data::models::JobLog::tail(fixtures::JOB_LOG.as_bytes(), data::models::LOG_LINES);
        s.store.job_logs.insert(key.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(tail)));
        s.store.open_logs.insert(key);
    }
    s.store.jobs.insert(item.id, data::store::Loadable::Loaded(std::rc::Rc::new(jobs)));
}

fn scene_pipeline(s: &mut App) {
    fixture(s);
    with_jobs(s, "88", true);
}

fn scene_pipeline_log_search(s: &mut App) {
    scene_pipeline(s);
    let mut p = prefs::get();
    p.experimental_log_search = true;
    prefs::set_ephemeral(Some(p));
    if let Some(key) = s.store.open_logs.iter().next().cloned() {
        ui::pipeline::open_find(s, &key, "failed");
        ui::pipeline::step_find(s, &key, true);
    }
}

fn scene_pipeline_mine(s: &mut App) {
    scene_mine(s);
    with_jobs(s, "92", false);
}

fn demo_release() -> Option<&'static data::releases::Release> {
    match std::env::var("MROW_WHATS_NEW") {
        Ok(version) => data::releases::entry(&version).filter(|r| r.hero.is_some()),
        Err(_) => data::releases::RELEASES.iter().find(|r| r.hero.is_some()),
    }
}

fn scene_whats_new(s: &mut App) {
    fixture(s);
    if let Some(release) = demo_release() {
        s.whats_new = Some(ui::whats_new::Tour::new(release, 0.0));
    }
}

fn scene_whats_new_latest(s: &mut App) {
    fixture(s);
    if let Some(release) = data::releases::RELEASES.first() {
        s.whats_new = Some(ui::whats_new::Tour::new(release, 0.0));
    }
}

fn scene_whats_new_at(s: &mut App, demo: data::releases::Demo, chapter: usize) {
    fixture(s);
    if let Some(release) = data::releases::RELEASES.iter().find(|r| r.hero.as_ref().is_some_and(|hero| hero.demo == demo)) {
        let mut tour = ui::whats_new::Tour::new(release, 0.0);
        tour.hold_at(chapter);
        s.whats_new = Some(tour);
    }
}

fn scene_whats_new_inline(s: &mut App) {
    scene_whats_new_at(s, data::releases::Demo::CommitByCommit, 1);
}

fn scene_whats_new_split(s: &mut App) {
    scene_whats_new_at(s, data::releases::Demo::CommitByCommit, 2);
}

fn scene_whats_new_commits(s: &mut App) {
    scene_whats_new_at(s, data::releases::Demo::CommitByCommit, 3);
}

fn scene_whats_new_revisit(s: &mut App) {
    scene_whats_new_at(s, data::releases::Demo::ReturnVisit, 0);
}

fn scene_whats_new_threads(s: &mut App) {
    scene_whats_new_at(s, data::releases::Demo::ReturnVisit, 1);
}

fn scene_whats_new_finish(s: &mut App) {
    scene_whats_new_at(s, data::releases::Demo::ReturnVisit, 2);
}

fn scene_whats_new_accounts(s: &mut App) {
    scene_whats_new_at(s, data::releases::Demo::ReturnVisit, 3);
}

fn add_screenshots(s: &mut App) {
    let Some(item) = s.store.selected().cloned() else { return };
    if let Some(data::store::Loadable::Loaded(threads)) = s.store.discussions.get_mut(&item.id) {
        std::rc::Rc::make_mut(threads).push(fixtures::screenshots_thread());
    }
    let base = item.project_url();
    for (src, svg) in fixtures::SCREENSHOTS {
        if let Some(source) = data::images::ImageSource::resolve(src, base.as_deref()) {
            s.images.preload(&source, svg.as_bytes().to_vec());
        }
    }
}

fn scene_lightbox_thread(s: &mut App) {
    fixture(s);
    add_screenshots(s);
    s.pending_jump = Some(Jump::Thread("t-shots".into()));
}

fn scene_lightbox(s: &mut App) {
    scene_lightbox_thread(s);
    ui::lightbox::show(s, |e| matches!(e.shot, ui::lightbox::Shot::Picture { .. }));
}

fn scene_lightbox_diagram(s: &mut App) {
    fixture(s);
    let id = s.store.visible_items().iter().find(|m| m.iid == "88").map(|m| m.id.clone());
    s.store.select(id);
    ui::lightbox::show(s, |e| matches!(e.shot, ui::lightbox::Shot::Diagram { .. }));
}

fn scene_pictures(s: &mut App, mode: prefs::PictureMode, at: usize) -> Option<data::models::MergeRequest> {
    scene_changes(s);
    let mut p = prefs::get();
    p.experimental_image_diff = true;
    p.picture_mode = mode;
    prefs::set_ephemeral(Some(p));
    let item = s.store.selected().cloned()?;
    s.store.diffs.insert(item.id.clone(), data::store::Loadable::Loaded(std::rc::Rc::new(fixtures::picture_files())));
    let base = fixtures::PICTURES_BASE.to_string();
    s.store.diff_refs.insert(item.id.clone(), data::models::DiffRefs { base_sha: base.clone(), start_sha: base, head_sha: fixtures::HEAD.into() });
    s.pending_jump = Some(Jump::File(Some(at)));
    Some(item)
}

fn put_pictures(s: &mut App, item: &data::models::MergeRequest) {
    for (path, new, bytes) in fixtures::pictures() {
        s.images.preload(&picture_side(item, path, new), bytes);
    }
}

fn picture_side(item: &data::models::MergeRequest, path: &str, new: bool) -> data::images::ImageSource {
    data::images::ImageSource::file(item, path, if new { fixtures::HEAD } else { fixtures::PICTURES_BASE })
}

fn scene_image_diff(s: &mut App) {
    if let Some(item) = scene_pictures(s, prefs::PictureMode::Side, 0) {
        put_pictures(s, &item);
    }
}

fn scene_image_diff_swipe(s: &mut App) {
    let Some(item) = scene_pictures(s, prefs::PictureMode::Swipe, 0) else { return };
    put_pictures(s, &item);
    let file = fixtures::picture_files().remove(0);
    s.picture_views.set(&item, &file, ui::detail::image_diff::View { swipe: 0.36, onion: 0.5 });
}

fn scene_image_diff_onion(s: &mut App) {
    let Some(item) = scene_pictures(s, prefs::PictureMode::Onion, 0) else { return };
    put_pictures(s, &item);
    let file = fixtures::picture_files().remove(0);
    s.picture_views.set(&item, &file, ui::detail::image_diff::View { swipe: 0.5, onion: 0.7 });
}

fn scene_image_diff_added(s: &mut App) {
    if let Some(item) = scene_pictures(s, prefs::PictureMode::Side, 1) {
        put_pictures(s, &item);
    }
}

fn scene_image_diff_svg(s: &mut App) {
    if let Some(item) = scene_pictures(s, prefs::PictureMode::Side, 3) {
        put_pictures(s, &item);
    }
}

fn scene_image_diff_loading(s: &mut App) {
    let Some(item) = scene_pictures(s, prefs::PictureMode::Side, 0) else { return };
    for new in [false, true] {
        s.images.settle(&picture_side(&item, "assets/brand/logo.png", new), None);
    }
}

fn scene_image_diff_failed(s: &mut App) {
    use ui::images::Fetched;
    let Some(item) = scene_pictures(s, prefs::PictureMode::Side, 0) else { return };
    put_pictures(s, &item);
    let refused = "GitLab said 404 Not Found: the file isn\u{2019}t at that commit.".to_string();
    s.images.settle(&picture_side(&item, "assets/brand/logo.png", false), Some(Fetched::Failed(refused)));
    s.images.settle(&picture_side(&item, "docs/img/export-banner.png", true), Some(Fetched::TooLarge));
}

fn hover_cards_on() {
    let mut p = prefs::get();
    p.experimental_hover_cards = true;
    prefs::set_ephemeral(Some(p));
}

fn scene_hover_reference(s: &mut App) {
    fixture(s);
    hover_cards_on();
    let Some(item) = s.store.selected().cloned() else { return };
    let thread = fixtures::references_thread();
    let note = &thread.notes[0];
    let anchor = ui::hover::reference_key(&format!("note-{}", note.id), &note.body, note.body.find("!240").unwrap_or(0));
    let named = s.store.mine().iter().find(|m| m.iid == "240").map(|m| m.id.clone());
    if let Some(data::store::Loadable::Loaded(threads)) = s.store.discussions.get_mut(&item.id) {
        std::rc::Rc::make_mut(threads).push(thread);
    }
    s.pending_jump = Some(Jump::Thread("t-refs".into()));
    if let Some(id) = named {
        s.hover.pin(ui::hover::Target { anchor, subject: ui::hover::Subject::Request(id) });
    }
}

fn scene_hover_person(s: &mut App) {
    fixture(s);
    hover_cards_on();
    let Some(item) = s.store.selected().cloned() else { return };
    let Some(person) = item.reviewers.iter().map(|r| &r.person).find(|p| p.username == "tomas.v").cloned() else { return };
    let mut favourites = data::reviewers::Favourites::default();
    favourites.toggle(&person);
    let mut p = prefs::get();
    p.favourite_reviewers.insert(data::reviewers::scope(&item), favourites);
    prefs::set_ephemeral(Some(p));
    let anchor = ui::hover::person_key(&format!("reviewer-{}", person.username));
    s.hover.pin(ui::hover::Target { anchor, subject: ui::hover::Subject::Person { person, on: item.id } });
}

fn review_window(s: &mut App) -> Option<data::models::MergeRequest> {
    fixture(s);
    let mut p = prefs::get();
    p.experimental_windows = true;
    prefs::set_ephemeral(Some(p));
    let item = s.store.selected().cloned()?;
    let other = s.store.visible_items().into_iter().find(|m| m.iid == "88").map(|m| m.id);
    s.store.select(other);
    ui::windows::scene(s, &item);
    Some(item)
}

fn scene_window_review(s: &mut App) {
    review_window(s);
}

fn scene_window_review_changes(s: &mut App) {
    if let Some(item) = review_window(s) {
        s.detail_tabs.insert(item.id, Tab::Changes);
    }
}

fn scene_window_review_find(s: &mut App) {
    let Some(item) = review_window(s) else { return };
    ui::windows::staged(s, &ui::windows::key_of(&item.id), |s| {
        ui::detail::find::scene(s, Tab::Changes, "cursor", 2);
        s.pending_jump = None;
    });
    s.detail_tabs.insert(item.id, Tab::Changes);
}

fn scene_window_review_gone(s: &mut App) {
    let Some(item) = review_window(s) else { return };
    for account in s.store.accounts.values_mut() {
        account.open.retain(|m| m.id != item.id);
    }
}

const SCENES: &[(&str, fn(&mut App))] = &[
    ("to-review", scene_to_review),
    ("changes", scene_changes),
    ("since-review", scene_since_review),
    ("overview-first", scene_overview_first),
    ("overview-return", scene_overview_return),
    ("changes-reading", scene_changes_reading),
    ("changes-stacked", scene_changes_stacked),
    ("guide", scene_guide),
    ("comparison", scene_comparison),
    ("functions", scene_functions),
    ("guide-ask", scene_guide_ask),
    ("impact", scene_impact),
    ("diff-inline", scene_diff_inline),
    ("diff-split", scene_diff_split),
    ("hunk-mark", scene_hunk_mark),
    ("hunk-mark-split", scene_hunk_mark_split),
    ("discussion", scene_discussion),
    ("load-failed", scene_load_failed),
    ("head-moved", scene_head_moved),
    ("unplaced-draft", scene_unplaced_draft),
    ("approve-waits", scene_approve_waits),
    ("approve-draft", scene_approve_draft),
    ("approve-failed", scene_approve_failed),
    ("start-file", scene_start_file),
    ("thread-line", scene_thread_line),
    ("thread-line-inline", scene_thread_line_inline),
    ("thread-line-split", scene_thread_line_split),
    ("thread-fold", scene_thread_fold),
    ("thread-fold-inline", scene_thread_fold_inline),
    ("thread-fold-split", scene_thread_fold_split),
    ("thread-keys", scene_thread_keys),
    ("talk-keys", scene_talk_keys),
    ("file-keys", scene_file_keys),
    ("submit-review", scene_submit_review),
    ("review-outbox", scene_review_outbox),
    ("review-outbox-earlier", scene_review_outbox_earlier),
    ("review-outbox-many", scene_review_outbox_many),
    ("review-outbox-one", scene_review_outbox_one),
    ("review-outbox-mine", scene_review_outbox_mine),
    ("review-outbox-mine-summary", scene_review_outbox_mine_summary),
    ("edit-draft", scene_edit_draft),
    ("edit-comment", scene_edit_comment),
    ("delete-comment", scene_delete_comment),
    ("tabs", scene_tabs),
    ("tabs-overflow", scene_tabs_overflow),
    ("tabs-reorder", scene_tabs_reorder),
    ("tabs-reorder-overflow", scene_tabs_reorder_overflow),
    ("line-comment", scene_line_comment),
    ("composer-spellcheck", scene_composer_spellcheck),
    ("files-hidden", scene_files_hidden),
    ("line-range", scene_line_range),
    ("line-range-thread", scene_line_range_thread),
    ("reviewed", scene_reviewed),
    ("done", scene_done),
    ("mine", scene_mine),
    ("mine-stack", scene_mine_stack),
    ("review-stack", scene_review_stack),
    ("snoozed", scene_snoozed),
    ("snoozed-folded", scene_snoozed_folded),
    ("snooze-date", scene_snooze_date),
    ("snooze-date-command", scene_snooze_date_command),
    ("waiting", scene_waiting),
    ("mine-snoozed", scene_mine_snoozed),
    ("mine-open", scene_mine_open),
    ("mine-confirm", scene_mine_confirm),
    ("mine-merging", scene_mine_merging),
    ("mine-work", scene_mine_work),
    ("mine-waiting", scene_mine_waiting),
    ("mine-quiet", scene_mine_quiet),
    ("reviewers", scene_reviewers),
    ("reviewers-favourites", scene_reviewers_favourites),
    ("mine-ready", scene_mine_ready),
    ("mine-unasked", scene_mine_unasked),
    ("edit-request", scene_edit_request),
    ("mine-rebase", scene_mine_rebase),
    ("mine-close", scene_mine_close),
    ("inbox", scene_inbox),
    ("inbox-grouped", scene_inbox_grouped),
    ("inbox-mine", scene_inbox_mine),
    ("inbox-empty", scene_inbox_empty),
    ("palette", scene_palette),
    ("palette-query", scene_palette_query),
    ("github", scene_github),
    ("all-accounts", scene_all_accounts),
    ("all-accounts-mine", scene_all_accounts_mine),
    ("all-accounts-palette", scene_all_accounts_palette),
    ("all-accounts-offline", scene_all_accounts_offline),
    ("queue-crowded", scene_queue_crowded),
    ("footer-full", scene_footer_full),
    ("empty", scene_empty),
    ("queue-loading", scene_queue_loading),
    ("slowed-down", scene_slowed_down),
    ("first-run", scene_first_run),
    ("first-run-one", scene_first_run_one),
    ("no-sidebar", scene_no_sidebar),
    ("settings", scene_settings),
    ("settings-queue", scene_settings_queue),
    ("settings-notifications", scene_settings_notifications),
    ("settings-ask", scene_settings_ask),
    ("settings-appearance", scene_settings_appearance),
    ("settings-updates", scene_settings_updates),
    ("settings-accounts-long", scene_settings_accounts_long),
    ("settings-experimental-on", scene_settings_experimental_on),
    ("whats-new-long", scene_whats_new_long),
    ("toast", scene_toast),
    ("toast-stack", scene_toast_stack),
    ("toast-over-sheet", scene_toast_over_sheet),
    ("toast-over-panel", scene_toast_over_panel),
    ("tooltip", scene_tooltip),
    ("tooltip-custom", scene_tooltip_custom),
    ("update", scene_update),
    ("changes-filtered", scene_changes_filtered),
    ("changes-filtered-thread", scene_changes_filtered_thread),
    ("changes-filtered-narrow", scene_changes_filtered_narrow),
    ("changes-filter-open", scene_changes_filter_open),
    ("changes-exports", scene_changes_exports),
    ("changes-filtered-empty", scene_changes_filtered_empty),
    ("settings-experimental", scene_settings_experimental),
    ("settings-shortcuts", scene_settings_shortcuts),
    ("find-changes", scene_find_changes),
    ("find-empty", scene_find_empty),
    ("find-discussion", scene_find_discussion),
    ("big-diff", scene_big_diff),
    ("big-diff-viewed", scene_big_diff_viewed),
    ("changes-tree-cursor", scene_changes_tree_cursor),
    ("changes-file-filter", scene_changes_file_filter),
    ("huge-diff", scene_huge_diff),
    ("commits", scene_commits),
    ("commits-fresh", scene_commits_fresh),
    ("commits-partial", scene_commits_partial),
    ("commits-reading", scene_commits_reading),
    ("diff-context", scene_diff_context),
    ("ask", scene_ask),
    ("ask-chat", scene_ask_chat),
    ("ask-review", scene_ask_review),
    ("hunk-ask", scene_hunk_ask),
    ("ask-edit", scene_ask_edit),
    ("ask-edit-new", scene_ask_edit_new),
    ("ask-steer", scene_ask_steer),
    ("ask-comment", scene_ask_comment),
    ("ask-long", scene_ask_long),
    ("ask-bench", bench::ask_scene),
    ("bench", bench::scene),
    ("pipeline", scene_pipeline),
    ("pipeline-mine", scene_pipeline_mine),
    ("pipeline-log-search", scene_pipeline_log_search),
    ("whats-new", scene_whats_new),
    ("whats-new-latest", scene_whats_new_latest),
    ("whats-new-inline", scene_whats_new_inline),
    ("whats-new-split", scene_whats_new_split),
    ("whats-new-commits", scene_whats_new_commits),
    ("whats-new-revisit", scene_whats_new_revisit),
    ("whats-new-threads", scene_whats_new_threads),
    ("whats-new-finish", scene_whats_new_finish),
    ("whats-new-accounts", scene_whats_new_accounts),
    ("lightbox", scene_lightbox),
    ("lightbox-thread", scene_lightbox_thread),
    ("lightbox-diagram", scene_lightbox_diagram),
    ("image-diff", scene_image_diff),
    ("image-diff-swipe", scene_image_diff_swipe),
    ("image-diff-onion", scene_image_diff_onion),
    ("image-diff-added", scene_image_diff_added),
    ("image-diff-svg", scene_image_diff_svg),
    ("image-diff-loading", scene_image_diff_loading),
    ("image-diff-failed", scene_image_diff_failed),
    ("insights", scene_insights),
    ("insights-hover", scene_insights_hover),
    ("insights-empty", scene_insights_empty),
    ("insights-quiet", scene_insights_quiet),
    ("hover-reference", scene_hover_reference),
    ("hover-person", scene_hover_person),
    ("window-review", scene_window_review),
    ("window-review-changes", scene_window_review_changes),
    ("window-review-find", scene_window_review_find),
    ("window-review-gone", scene_window_review_gone),
];

fn dump_queue(name: &str) -> i32 {
    let Some(forge) = Forge::from_raw(&name.to_lowercase()) else {
        println!("unknown forge {name}; use gitlab or github");
        return 2;
    };
    let queue = match forge.queue(14) {
        Ok(q) => q,
        Err(e) => {
            println!("error: {e}");
            return 1;
        }
    };
    println!("{} as {} (@{})", forge.name(), queue.me.name, queue.me.username);
    println!("open: {}, done: {}, mine: {}", queue.open.len(), queue.done.len(), queue.mine.len());
    if let Some(e) = &queue.mine_error {
        println!("mine error: {e}");
    }
    let all: Vec<&data::models::MergeRequest> = queue.mine.iter().chain(&queue.open).collect();
    for item in &queue.mine {
        let status = data::mine::status(item, data::mine::below(item, &all));
        println!(
            "  mine {} [{:?}] {} (threads={:?} failed={:?} merge={:?})",
            item.full_reference(),
            status.standing,
            status.step,
            item.unresolved_threads,
            item.failed_job,
            item.merge_status
        );
    }
    for stack in data::mine::stacks(&all) {
        println!("  stack {:?}: {} parts", stack.name, stack.ids.len());
    }
    for item in queue.open.iter().chain(&queue.done) {
        let reviewers: Vec<String> = item.reviewers.iter().map(|r| format!("{}:{:?}", r.person.username, r.state)).collect();
        println!(
            "  {} [{}] mine={:?} asked={} by={} guess={} +{}/-{} files={} ci={} merge={} reviewers=[{}]",
            item.full_reference(),
            item.state,
            item.my_state,
            item.requested_at.to_rfc3339(),
            item.requested_by.as_ref().map_or("?", |p| p.username.as_str()),
            item.requested_at_is_guess,
            item.additions,
            item.deletions,
            item.file_count,
            item.pipeline.map_or("-", |p| p.label()),
            item.merge_status.as_deref().unwrap_or("-"),
            reviewers.join(",")
        );
    }
    if let Some(item) = queue.open.first().or(queue.done.first()) {
        match forge.diffs(item, None) {
            Ok((files, refs)) => println!(
                "diffs of {}: {} files, {} lines, head={}",
                item.full_reference(),
                files.len(),
                files.iter().map(|f| f.lines.len()).sum::<usize>(),
                refs.map_or("nil".to_string(), |r| r.head_sha.chars().take(8).collect())
            ),
            Err(e) => {
                println!("error: {e}");
                return 1;
            }
        }
        match forge.discussions(item) {
            Ok((threads, _)) => println!("threads: {}, on lines: {}", threads.len(), threads.iter().filter(|t| t.position().is_some()).count()),
            Err(e) => {
                println!("error: {e}");
                return 1;
            }
        }
    }
    0
}

fn banner_check() {
    use data::inbox::Notice;
    platform::register();
    let clicked = std::sync::Arc::new(std::sync::Mutex::new(None));
    let seen = clicked.clone();
    platform::listen(move |id, token| {
        println!("clicked, activation token: {}", if token.is_empty() { "none" } else { "given" });
        *seen.lock().unwrap() = Some(id);
    });
    platform::notify(&[Notice {
        request: "example".into(),
        title: "Approved by Maya".into(),
        body: "Ledger: page the export by cursor · harbor/ledger".into(),
    }]);
    println!("posted; click it within 15 seconds to check the click");
    std::thread::sleep(std::time::Duration::from_secs(15));
    println!("clicked request: {:?}", clicked.lock().unwrap().take());
}

fn dump_models() -> i32 {
    prefs::set_ephemeral(Some(prefs::get()));
    let args: Vec<String> = std::env::args().collect();
    let named = args.iter().position(|a| a == "--agent").and_then(|i| args.get(i + 1));
    let agent = match named.map(|n| ask::agents::AgentKind::from_raw(n)) {
        Some(Some(a)) => a,
        Some(None) => {
            eprintln!("--agent takes cursor, claude, opencode or pi");
            return 2;
        }
        None => ask::agents::AgentKind::Cursor,
    };
    let mut store = data::store::Store::default();
    let mut ask = ask::AskStore::default();
    ask.remembers_sessions = false;
    ask.agent = agent;
    let waker: Waker = std::sync::Arc::new(|| {});
    ask.set_waker(waker);
    ask.load_models(agent, true);
    let started = std::time::Instant::now();
    while started.elapsed().as_secs() < 90 {
        ask.poll(&mut store);
        let r = ask.roster(agent);
        if !r.loading {
            if r.models.is_empty() || r.model.is_empty() {
                break;
            }
            let model = r.model.clone();
            ask.describe(agent);
            if ask.roster(agent).efforts.contains_key(&model) {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let r = ask.roster(agent);
    if let Some(e) = &r.error {
        println!("error: {e}");
        return 1;
    }
    let short = if agent == ask::agents::AgentKind::Claude { ask::model::aliases(&r.models) } else { ask::model::featured(&r.models) };
    let featured: Vec<String> = short.iter().map(|m| m.title()).collect();
    println!("{}: {} models ({:.1}s)", agent.name(), r.models.len(), started.elapsed().as_secs_f64());
    println!("featured: {}", featured.join(", "));
    match r.efforts.get(&r.model) {
        Some(e) => {
            println!("{}: effort {} = {} (of {})", r.model, e.config_id, e.current, e.values.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", "))
        }
        None => println!("{}: no effort levels learned", r.model),
    }
    let question = args.iter().skip_while(|a| *a != "--ask-models").nth(1).filter(|q| !q.starts_with("--")).cloned();
    if let Some(question) = question {
        ask.ask("selftest", &question);
        let started = std::time::Instant::now();
        let mut seen_working = false;
        while started.elapsed().as_secs() < 180 {
            ask.poll(&mut store);
            let phase = ask.chat("selftest").map(|c| c.phase);
            seen_working |= phase == Some(ask::Phase::Working);
            if seen_working && phase == Some(ask::Phase::Idle) || phase == Some(ask::Phase::Idle) && started.elapsed().as_secs() > 5 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        println!("answered in {:.1}s; permission requests declined: {}", started.elapsed().as_secs_f64(), ask::acp::agent(agent).declined());
        for e in ask.chat("selftest").map(|c| c.entries.clone()).unwrap_or_default() {
            let text: String = e.text.chars().take(160).collect();
            println!("[{:?}] {}", e.kind, text.replace('\n', " "));
        }
    }
    ask.shutdown();
    0
}

const MIN_SIZE: (f32, f32) = (760.0, 460.0);

fn saved_placement() -> Option<rune::WindowPlacement> {
    if SCENE.load(Ordering::Relaxed) {
        return None;
    }
    prefs::read(|p| p.window_frame).and_then(|f| f.placement(MIN_SIZE))
}

fn window_moved(s: &mut App, placement: rune::WindowPlacement, tx: &mut Tx) -> bool {
    if SCENE.load(Ordering::Relaxed) || tx.window_key().is_some_and(|key| ui::windows::request_of(key).is_some()) {
        return false;
    }
    s.window_frame.moved(&placement, tx);
    false
}

fn window_app() -> rune::App<App> {
    let size = (1240.0, 820.0);
    let spec = AppSpec {
        min_size: Some(MIN_SIZE),
        scenes: SCENES,
        fonts: ui::theme::FONTS,
        families: ui::theme::FAMILIES,
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(ui::actions::on_key),
        ..AppSpec::new("Mrow", size, App::default, ui::view)
    };
    let mut app = rune::App::new(spec)
        // A review reads and copies code; dragging selected code out of the window is off, so a
        // press on another column starts its own selection.
        .text_drag_and_drop(false)
        // Let Rune accumulate wheel notches without rebuilding the view. Precise input
        // follows the fingers and Reduce Motion bypasses the glide.
        .wheel_curve(rune::WheelCurve::Spring(rune::Spring::new(0.2, 0.0)))
        .chrome(Chrome { full_size_content: true, traffic_lights: Some((13.0, 13.0)), drag_regions: true })
        .standard_menus()
        .on_popup_menu(ui::popup::open)
        .turn_scope_with_key(ui::windows::enter, ui::windows::leave)
        // Closing the window keeps the app (and its badge) around, like Mail.
        .keep_running()
        .on_reopen(reopen)
        .on_power(woke)
        .on_placement(window_moved)
        .on_rest(ui::rest::rest)
        .on_visibility(|s: &mut App, visible, tx: &mut Tx| {
            if !visible {
                ui::popup::dismiss(s, tx);
                s.window_frame.save();
            }
        })
        .on_quit(|s: &mut App, _: &mut Tx| {
            s.window_frame.save();
            data::drafts::save_now(s);
            s.ask.shutdown();
            s.store.save_now();
            // A launch that came while quitting starts the next Mrow, which can claim the name now.
            rune::release_instance();
        });
    for item in ui::actions::menu_items() {
        app = app.menu_item(item);
    }
    app
}

/// The Dock icon clicked, or Mrow launched again. Returning true would mean the app handled it
/// and skip Rune's default, which shows the window a close or a minimize put away.
fn reopen(s: &mut App, _visible: bool, tx: &mut Tx) -> bool {
    ui::popup::dismiss(s, tx);
    false
}

fn main() {
    platform::give_back_big_blocks();
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        println!("mrow {}", data::update::VERSION);
        return;
    }
    if args.iter().any(|a| a == "--update") {
        std::process::exit(data::update::run_cli());
    }
    if args.iter().any(|a| a == "--banner") {
        return banner_check();
    }
    if let Some(i) = args.iter().position(|a| a == "--queue") {
        let name = args.get(i + 1).cloned().unwrap_or_default();
        std::process::exit(dump_queue(&name));
    }
    if let Some(i) = args.iter().position(|a| a == "--bench") {
        let Some(folder) = args.get(i + 1) else {
            println!("usage: mrow --bench <folder> [label]");
            std::process::exit(2);
        };
        let label = args.get(i + 2).map_or("rune", String::as_str);
        std::process::exit(bench::run(std::path::Path::new(folder), label));
    }
    if let Some(i) = args.iter().position(|a| a == "--bench-ask") {
        let Some(folder) = args.get(i + 1) else {
            println!("usage: mrow --bench-ask <folder> [label] [turns]");
            std::process::exit(2);
        };
        let label = args.get(i + 2).map_or("rune", String::as_str);
        let turns = args.get(i + 3).and_then(|t| t.parse().ok()).unwrap_or(bench::ASK_TURNS);
        std::process::exit(bench::run_ask(std::path::Path::new(folder), label, turns));
    }
    if args.iter().any(|a| a == "--ask-models") {
        std::process::exit(dump_models());
    }
    if let Some(i) = args.iter().position(|a| a == "--release-notes") {
        if let Some(r) = args.get(i + 1).and_then(|v| data::releases::entry(v)) {
            print!("{}", data::releases::markdown(r, args.get(i + 2).map(String::as_str)));
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--demo-timing") {
        let release = match args.get(i + 1) {
            Some(version) => data::releases::entry(version),
            None => demo_release(),
        };
        if let Some(timing) = release.and_then(ui::whats_new::timing) {
            println!("{timing}");
        }
        return;
    }
    // Rune reports a downgraded backend, a lost device or a surface it couldn't replace through
    // this; launched from the dock there is no console to see it in.
    platform::log_rune_diagnostics();
    let headless = args.iter().any(|a| matches!(a.as_str(), "--snap" | "--tree" | "--script" | "--list-scenes" | "--strip"));
    HEADLESS.store(headless, Ordering::Relaxed);
    SCENE.store(args.iter().any(|a| a == "--scene"), Ordering::Relaxed);
    platform::scene_keys(rune::is_headless(), std::env::var("MROW_SCENE_KEYS").ok().as_deref());
    if headless {
        let mut p = prefs::Prefs::default();
        if let Ok(id) = std::env::var("MROW_SCENE_THEME") {
            p.light_theme = id.clone();
            p.dark_theme = id;
        }
        prefs::set_ephemeral(Some(p));
    } else if data::update::ENABLED && !rune::is_headless() && !rune::single_instance("com.zain.mrow") {
        // Linux starts a process per launch: a second launch of the installed Mrow hands over to
        // the one already running, window closed or not, which shows its window (`on_reopen`).
        // macOS does this itself.
        return;
    }
    // On Linux the window reports this as its Wayland app_id / X11 WM_CLASS, so the desktop
    // matches it to packaging/linux/com.zain.mrow.desktop and its icon.
    rune::set_app_id("com.zain.mrow");
    data::update::remember_exe();
    data::drafts::set_live(!headless && !SCENE.load(Ordering::Relaxed) && !rune::is_headless());
    let mut app = window_app();
    if !headless && !rune::is_headless() {
        if let Some(placement) = saved_placement() {
            app = app.window_placement(placement);
        }
        let handle = app.handle();
        platform::set_handle(handle.clone());
        platform::register();
        platform::listen(move |id, token| {
            handle.update(move |s, tx| open_clicked(s, tx, &id));
            handle.activate(token);
        });
    }
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::forge::QueueResult;

    #[test]
    fn the_merging_scene_merges_its_stack() {
        let _serial = test_support::serial();
        HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| scene_mine_merging(s));
        let store = &rt.state.store;
        assert!(store.walk_of(store.selected_id.as_deref().unwrap()).is_some(), "{:?}", store.toast);
    }

    #[test]
    fn a_scene_in_a_window_leaves_the_saved_frame_alone() {
        let _serial = test_support::serial();
        HEADLESS.store(true, Ordering::Relaxed);
        let at = |x: i32| rune::WindowPlacement { position: (x, 80), content_position: (x, 80), content_size: (2480, 1640), scale: 2.0, ..Default::default() };
        let saved = data::window_frame::WindowFrame::after(None, &at(120));
        prefs::set_ephemeral(Some(prefs::Prefs { window_frame: saved, ..Default::default() }));
        assert_eq!(saved_placement().map(|p| p.position), Some((120, 80)), "the person's own window opens where it was");

        SCENE.store(true, Ordering::Relaxed);
        let opens_at = saved_placement();
        let mut rt = window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, tx| {
            window_moved(s, at(900), tx);
            s.window_frame.save();
        });
        SCENE.store(false, Ordering::Relaxed);
        assert_eq!(opens_at, None, "a scene's window opens as a first launch does");
        assert_eq!(prefs::read(|p| p.window_frame), saved, "and where it's moved to isn't kept");
    }

    #[test]
    fn a_clicked_banner_shows_its_request() {
        let _serial = test_support::serial();
        HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| scene_to_review(s));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.store.mode, QueueMode::ToReview);
        let mine = rt.state.store.items(QueueMode::Mine).first().expect("the fixture has a request of mine").id.clone();
        assert_ne!(rt.state.store.selected_id.as_deref(), Some(mine.as_str()));

        let id = mine.clone();
        rt.update(move |s, tx| open_clicked(s, tx, &id));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.store.mode, QueueMode::Mine);
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(mine.as_str()));

        rt.update(|s, tx| open_clicked(s, tx, "gone"));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(mine.as_str()));
    }

    #[test]
    fn a_click_that_started_the_app_waits_for_its_lists() {
        let _serial = test_support::serial();
        HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut lists = App::default();
        scene_to_review(&mut lists);
        let news = |id: &str| fixtures::events().iter().any(|e| e.request == id && !e.done);
        let mine = lists.store.items(QueueMode::Mine).iter().map(|m| m.id.clone()).find(|id| news(id)).expect("one of mine with news");

        let mut rt = window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        let id = mine.clone();
        rt.update(move |s, tx| {
            s.store.inbox = fixtures::events();
            open_clicked(s, tx, &id);
        });
        assert!(!rt.state.started, "no poll has run yet");
        assert!(rt.state.store.inbox.iter().any(|e| e.request == mine && !e.done), "its news isn't dealt with before it's on screen");

        rt.update(|s, _| {
            let (accounts, diffs, threads) = fixtures::load();
            s.store.load_fixture(accounts, diffs, threads);
            s.store.forge = Forge::Gitlab;
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.store.mode, QueueMode::Mine);
        assert_eq!(rt.state.store.selected_id.as_deref(), Some(mine.as_str()), "shown in the app, in the list it's in");
    }

    #[test]
    fn a_working_ask_wakes_for_the_spark_not_every_move() {
        let _serial = test_support::serial();
        HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| {
            scene_ask(s);
            let id = s.store.selected_id.clone().unwrap_or_default();
            s.ask.insert_fixture(
                &id,
                Some("/Users/robin/code/ledger".into()),
                vec![(ask::EntryKind::Question, "Is there a test for the empty case?", 6.0)],
                ask::Phase::Working,
            );
        });
        for _ in 0..60 {
            if !rt.frame(1.0 / 60.0) {
                break;
            }
        }
        for i in 0..120 {
            rt.pointer_move(700.0 + (i % 7) as f32, 400.0 + (i % 5) as f32);
            rt.frame(1.0 / 120.0);
        }
        let wakes_over = |rt: &mut rune::Runtime<App>, seconds: f64| {
            let end = rt.clock() + seconds;
            let mut wakes = 0;
            while rt.clock() < end {
                let left = end - rt.clock();
                let dt = rt.wake_deadline().map_or(left, |d| (d - rt.clock()).max(1.0 / 120.0));
                if dt >= left {
                    break;
                }
                rt.frame(dt);
                wakes += 1;
            }
            wakes
        };
        let wakes = wakes_over(&mut rt, 1.0);
        assert!((7..=11).contains(&wakes), "the working spark and elapsed label wake about 8 times a second, not every frame: {wakes}");

        rt.update(|s, _| s.ask_visible = false);
        for _ in 0..120 {
            if !rt.frame(1.0 / 60.0) {
                break;
            }
        }
        assert_eq!(wakes_over(&mut rt, 1.0), 0, "a closed panel asks for no spark wakes");
    }

    fn wake_rt(minutes: i64) -> rune::Runtime<App> {
        HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs { refresh_minutes: minutes, ..Default::default() }));
        let mut rt = window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.state.store.accounts = fixtures::load().0;
        rt.state.store.bg.inert = true;
        mark(&mut rt.state, chrono::Utc::now() - chrono::Duration::minutes(30));
        rt
    }

    fn wake(rt: &mut rune::Runtime<App>, user: bool) {
        rt.update(|s, tx| woke(s, rune::PowerEvent::DidWake { user }, tx));
    }

    fn mark(s: &mut App, at: chrono::DateTime<chrono::Utc>) {
        for a in s.store.accounts.values_mut() {
            a.last_refreshed = Some(at);
            a.error = None;
        }
    }

    fn fail(rt: &mut rune::Runtime<App>, fetch: u64, said: &str) {
        let said = said.to_string();
        rt.update(move |s, _| s.store.land_queue(fetch, vec![(Forge::Gitlab, Err(said.clone())), (Forge::Github, Err(said))]));
    }

    fn succeed(rt: &mut rune::Runtime<App>, fetch: u64) {
        rt.update(move |s, _| {
            let results = s
                .store
                .accounts
                .iter()
                .map(|(f, a)| {
                    let result = crate::data::forge::QueueResult {
                        setting: a.setting.clone(),
                        me: a.me.clone().unwrap(),
                        open: a.open.clone(),
                        done: a.done.clone(),
                        mine: a.mine.clone(),
                        mine_error: None,
                    };
                    (*f, Ok(result))
                })
                .collect();
            s.store.land_queue(fetch, results);
        });
    }

    const DIAL: &str = "dial tcp";
    const CHANGED: &str = "Changed on wake";

    fn fetches(rt: &rune::Runtime<App>) -> [Option<u64>; 2] {
        Forge::ALL.map(|f| rt.state.store.fetch_of(f))
    }

    fn reply(rt: &mut rune::Runtime<App>, forge: Forge, ok: bool) {
        let fetch = rt.state.store.fetch_of(forge).expect("a fetch in flight for this forge");
        rt.update(move |s, _| {
            let a = &s.store.accounts[&forge];
            let mut q = QueueResult { setting: String::new(), me: a.me.clone().unwrap(), open: a.open.clone(), done: vec![], mine: vec![], mine_error: None };
            if ok && forge == Forge::Gitlab {
                q.open[0].title = CHANGED.into();
            }
            let result = if ok { Ok(q) } else { Err(DIAL.to_string()) };
            s.store.bg.send(crate::data::store::Msg::Queue(fetch, forge, result));
        });
        rt.frame(0.1);
    }

    fn wake_started() -> rune::Runtime<App> {
        let mut rt = wake_rt(5);
        rt.update(|s, _| s.next_refresh = 10.0);
        wake(&mut rt, true);
        rt.frame(3.0);
        rt
    }

    #[test]
    fn dark_disabled_and_fresh_wakes_do_nothing() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        wake(&mut rt, false);
        rt.frame(4.0);
        assert!(!rt.state.store.is_loading, "dark wakes are ignored");
        let mut rt = wake_rt(0);
        wake(&mut rt, true);
        rt.frame(4.0);
        assert!(!rt.state.store.is_loading, "disabled refresh doesn't wake");
        let mut rt = wake_rt(5);
        mark(&mut rt.state, chrono::Utc::now());
        wake(&mut rt, true);
        rt.frame(4.0);
        assert!(!rt.state.store.is_loading, "all fresh eligible forges skip the wake");
    }

    #[test]
    fn a_mixed_fresh_and_stale_wake_refreshes() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        rt.state.store.accounts.get_mut(&Forge::Github).unwrap().last_refreshed = Some(chrono::Utc::now());
        wake(&mut rt, true);
        rt.frame(4.0);
        assert!(rt.state.store.is_loading, "one stale eligible forge starts the wake");
    }

    fn overdue(minutes: i64) -> rune::Runtime<App> {
        let mut rt = wake_rt(minutes);
        rt.update(|s, _| s.next_refresh = 10.0);
        wake(&mut rt, true);
        rt.frame(3.0);
        assert!(rt.state.store.is_loading, "the wake starts at three seconds");
        rt.frame(7.0);
        rt
    }

    #[test]
    fn an_overdue_failed_wake_starts_the_ordinary_refresh_at_once() {
        let _serial = test_support::serial();
        let mut rt = overdue(5);
        rt.frame(2.0);
        fail(&mut rt, 1, "connection reset by peer");
        rt.frame(0.1);
        assert!(rt.state.store.is_loading, "the held ordinary refresh starts as soon as the failed wake lands");
    }

    #[test]
    fn an_overdue_successful_wake_moves_the_timer_from_completion() {
        let _serial = test_support::serial();
        let mut rt = overdue(5);
        rt.frame(2.0);
        succeed(&mut rt, 1);
        rt.frame(0.1);
        assert!((rt.clock() - 12.1).abs() < 1e-9, "the poll lands at 12.1");
        assert!(!rt.state.store.is_loading, "a successful wake needs no second refresh");
        assert!((312.0..=312.11).contains(&rt.state.next_refresh), "the ordinary timer starts again when the wake lands");
    }

    #[test]
    fn an_overdue_hung_wake_holds_the_ordinary_refresh_until_timeout() {
        let _serial = test_support::serial();
        let mut rt = overdue(5);
        rt.frame(53.0);
        assert!(rt.state.store.is_loading, "a hung wake holds the ordinary timer");
        fail(&mut rt, 1, "gh didn’t answer within a minute, so Mrow stopped it.");
        rt.frame(0.1);
        assert!(rt.state.store.is_loading, "the ordinary refresh starts when the hung wake times out");
    }

    #[test]
    fn duplicate_wakes_share_one_three_second_grace() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        rt.frame(2.0);
        assert!(!rt.state.store.is_loading, "not before three seconds");
        wake(&mut rt, true);
        rt.frame(2.0);
        assert!(rt.state.store.is_loading, "the second wake doesn't move the deadline");
    }

    #[test]
    fn a_manual_success_during_grace_cancels_the_wake() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        mark(&mut rt.state, chrono::Utc::now());
        rt.frame(4.0);
        assert!(!rt.state.store.is_loading, "freshness is rechecked at the deadline");
    }

    #[test]
    fn connection_failure_recognizes_tidied_cli_errors_and_rejects_others() {
        let cases = [
            (Forge::Github, 1, "error connecting to api.github.com\ncheck your internet connection or https://githubstatus.com\n", true),
            (
                Forge::Gitlab,
                1,
                "          \n   ERROR  \n          \n  Post \"https://gitlab.com/api/graphql\": dial tcp: lookup gitlab.com on [::1]:53: read udp [::1]:57051->[::1]:53:     \n  read: connection refused.                                                                                           \n\n",
                true,
            ),
            (Forge::Github, 1, "Post \"https://api.github.com/graphql\": dial tcp 203.0.113.1:443: connect: network is unreachable\n", true),
            (
                Forge::Gitlab,
                1,
                "          \n   ERROR  \n          \n  Post \"https://gitlab.com/api/graphql\": dial tcp 203.0.113.1:443: connect: network is unreachable.                   \n\n",
                true,
            ),
            (Forge::Github, 1, "Post \"https://api.github.com/graphql\": dial tcp 127.0.0.1:443: connect: connection refused\n", true),
            (
                Forge::Gitlab,
                1,
                "          \n   ERROR  \n          \n  Post \"https://gitlab.com/api/graphql\": dial tcp 127.0.0.1:443: connect: connection refused.                         \n\n",
                true,
            ),
            (Forge::Github, 1, "Post \"https://api.github.com/graphql\": proxyconnect tcp: dial tcp 127.0.0.1:9: connect: connection refused\n", true),
            (
                Forge::Gitlab,
                1,
                "          \n   ERROR  \n          \n  Post \"https://gitlab.com/api/graphql\": proxyconnect tcp: dial tcp 127.0.0.1:9: connect: connection refused.         \n\n",
                true,
            ),
            (Forge::Github, 1, "Post \"https://api.github.com/graphql\": read tcp 127.0.0.1:45214->127.0.0.1:443: read: connection reset by peer\n", true),
            (
                Forge::Gitlab,
                1,
                "          \n   ERROR  \n          \n  Post \"https://gitlab.com/api/graphql\": read tcp 127.0.0.1:45228->127.0.0.1:443: read: connection reset by peer.     \n\n",
                true,
            ),
            (Forge::Github, 1, "Post \"https://api.github.com/graphql\": net/http: TLS handshake timeout\n", true),
            (
                Forge::Gitlab,
                1,
                "          \n   ERROR  \n          \n  Post \"https://gitlab.com/api/graphql\": net/http: TLS handshake timeout.                                             \n\n",
                true,
            ),
            (Forge::Github, 1, "Post \"https://api.github.com/graphql\": EOF\n", false),
            (
                Forge::Gitlab,
                1,
                "          \n   ERROR  \n          \n  Post \"https://gitlab.com/api/graphql\": EOF.                                                                         \n\n",
                false,
            ),
            (
                Forge::Github,
                4,
                "To get started with GitHub CLI, please run:  gh auth login\nAlternatively, populate the GH_TOKEN environment variable with a GitHub API authentication token.\n",
                false,
            ),
            (Forge::Gitlab, 1, "glab: 401 Unauthorized (HTTP 401)\n", false),
            (Forge::Github, 1, "gh: Bad credentials (HTTP 401)\n", false),
            (Forge::Gitlab, 1, "glab: 401 Unauthorized (HTTP 401)\n", false),
            (Forge::Github, 1, "gh: Not Found (HTTP 404)\n", false),
            (Forge::Gitlab, 1, "glab: 404 Project Not Found (HTTP 404)\n", false),
            (Forge::Github, 1, "gh: API rate limit exceeded for user ID 1. (HTTP 403)\n", false),
            (Forge::Gitlab, 1, "glab: HTTP 429\nglab: rate limited by throttle_authenticated_api, retry after 1m0s\n", false),
        ];
        for (forge, rc, raw, expected) in cases {
            let tidied = forge.cli().tidy(raw, rc);
            assert_eq!(connection_failure(&tidied), expected, "{forge:?} {tidied}");
        }
        assert!(!connection_failure("gh didn’t answer within a minute, so Mrow stopped it."));
    }

    #[test]
    fn wake_retries_double_until_ordinary_timer_refreshes() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        rt.frame(0.1);
        rt.frame(150.0);
        wake(&mut rt, true);
        let mut starts = Vec::new();
        for second in 1..=149 {
            rt.frame(1.0);
            if rt.state.store.is_loading {
                starts.push(second);
                fail(&mut rt, starts.len() as u64, "connection reset by peer");
            }
        }
        assert!(!rt.state.store.is_loading);
        rt.frame(1.0);
        assert!(rt.state.store.is_loading, "ordinary timer refreshes at 150s despite dead network");
        assert_eq!(starts, vec![3, 8, 18, 38, 78], "retries double until the ordinary timer");
        fail(&mut rt, 6, "connection reset by peer");
        rt.frame(1.0);
        assert!(!rt.state.store.is_loading, "no duplicate after the ordinary timer");
    }

    #[test]
    fn a_second_wake_accelerates_retries_but_never_delays_a_near_one() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        rt.frame(4.0);
        assert!(rt.state.store.is_loading);
        let retry_at = rt.clock() + 5.0;
        fail(&mut rt, 1, "connection reset by peer");
        rt.frame(4.5);
        assert!(!rt.state.store.is_loading);
        assert_eq!(rt.wake_deadline(), Some(retry_at), "the retry wakes in five seconds");
        wake(&mut rt, true);
        rt.frame(0.6);
        assert!(rt.state.store.is_loading, "second wake cannot delay imminent retry");

        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        rt.frame(4.0);
        assert!(rt.state.store.is_loading);
        fail(&mut rt, 1, "connection reset by peer");
        wake(&mut rt, true);
        rt.frame(2.5);
        assert!(!rt.state.store.is_loading, "the accelerated retry still waits three seconds");
        rt.frame(0.7);
        assert!(rt.state.store.is_loading, "a second wake accelerates the five second retry to three");
    }

    #[test]
    fn disabling_refresh_drops_the_wake_series() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        rt.frame(4.0);
        assert!(rt.state.store.is_loading);
        fail(&mut rt, 1, "connection reset by peer");
        prefs::set_ephemeral(Some(prefs::Prefs { refresh_minutes: 0, ..Default::default() }));
        rt.frame(0.1);
        prefs::set_ephemeral(Some(prefs::Prefs { refresh_minutes: 5, ..Default::default() }));
        rt.frame(10.0);
        assert!(!rt.state.store.is_loading, "re-enabling doesn't resume the old series");
    }

    #[test]
    fn a_never_refreshed_account_counts_as_stale() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        for a in rt.state.store.accounts.values_mut() {
            a.last_refreshed = None;
        }
        wake(&mut rt, true);
        rt.frame(4.0);
        assert!(rt.state.store.is_loading);
        fail(&mut rt, 1, "connection reset by peer");
        rt.frame(5.0);
        assert!(rt.state.store.is_loading, "a retry still works without a last refresh time");
        fail(&mut rt, 2, "connection reset by peer");
    }

    #[test]
    fn a_due_wake_that_cannot_start_does_not_retry() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        rt.update(|s, _| {
            let fetch = s.store.start_refresh();
            let said = "GitHub asked Mrow to slow down. Try again in a few minutes.".to_string();
            s.store.land_queue(fetch, vec![(Forge::Gitlab, Err(said.clone())), (Forge::Github, Err(said))]);
        });
        rt.frame(4.0);
        assert!(!rt.state.store.is_loading, "rate-limited doesn't start");
        rt.frame(20.0);
        assert!(!rt.state.store.is_loading, "and doesn't retry");

        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        rt.update(|s, _| s.store.offline = true);
        rt.frame(4.0);
        assert!(!rt.state.store.is_loading, "offline doesn't start");
        rt.update(|s, _| s.store.offline = false);
        rt.frame(20.0);
        assert!(!rt.state.store.is_loading, "or resume");

        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        rt.update(|s, _| s.store.is_loading = true);
        rt.frame(4.0);
        mark(&mut rt.state, chrono::Utc::now());
        rt.update(|s, _| s.store.is_loading = false);
        rt.frame(1.0);
        assert!(!rt.state.store.is_loading, "loading completion leaves no retry when fresh");
    }

    #[test]
    fn a_slow_error_after_the_deadline_still_gets_its_retry() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        rt.frame(4.0);
        assert!(rt.state.store.is_loading);
        rt.frame(6.0);
        assert!(rt.state.store.is_loading, "the retry waits while the slow fetch is still running");
        fail(&mut rt, 1, "connection reset by peer");
        rt.frame(0.1);
        assert!(rt.state.store.is_loading, "the held retry runs as soon as the slow error lands");
        fail(&mut rt, 2, "HTTP 401 Unauthorized");
        rt.frame(25.0);
        assert!(!rt.state.store.is_loading, "and auth isn't retried");
    }

    #[test]
    fn a_partial_success_is_not_retried() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        wake(&mut rt, true);
        rt.frame(4.0);
        assert!(rt.state.store.is_loading);
        fail(&mut rt, 1, "connection reset by peer");
        let gitlab = rt.state.store.accounts.get_mut(&Forge::Gitlab).unwrap();
        gitlab.last_refreshed = Some(chrono::Utc::now());
        gitlab.error = None;
        rt.frame(8.0);
        assert!(!rt.state.store.is_loading, "one forge arriving is not a total failure");
    }

    #[test]
    fn auth_or_limit_failure_is_not_retried() {
        let _serial = test_support::serial();
        for said in ["HTTP 401 Unauthorized", "rate limit exceeded"] {
            let mut rt = wake_rt(5);
            wake(&mut rt, true);
            rt.frame(4.0);
            assert!(rt.state.store.is_loading);
            fail(&mut rt, 1, said);
            rt.frame(8.0);
            assert!(!rt.state.store.is_loading, "not retried: {said}");
        }
    }

    #[test]
    fn a_hung_forge_holds_the_ordinary_refresh_until_timeout() {
        let _serial = test_support::serial();
        let mut rt = wake_started();
        reply(&mut rt, Forge::Gitlab, true);
        assert_eq!(rt.state.store.accounts[&Forge::Gitlab].open[0].title, CHANGED);
        assert!(rt.state.wake_loading && rt.state.next_refresh == 10.0, "the due time is held");
        rt.frame(63.1 - rt.clock());
        assert_eq!(fetches(&rt), [None, Some(1)], "GitHub is still pending");
        let fetch = rt.state.store.fetch_of(Forge::Github).expect("GitHub is still fetching");
        rt.update(move |s, _| {
            s.store.bg.send(crate::data::store::Msg::Queue(fetch, Forge::Github, Err("gh didn’t answer within a minute, so Mrow stopped it.".into())));
        });
        rt.frame(0.1);
        assert_eq!(fetches(&rt), [Some(2), Some(2)], "the ordinary refresh runs once at the timeout");
        assert!(!rt.state.wake_loading);
        assert!(rt.state.wake_refresh.is_none());
        assert!((363.09..=363.21).contains(&rt.state.next_refresh), "ordinary deadline {}", rt.state.next_refresh);
    }

    #[test]
    fn one_dial_failure_with_one_success_does_not_quick_retry() {
        let _serial = test_support::serial();
        for after_due in [false, true] {
            for failed in Forge::ALL {
                let ok = if failed == Forge::Gitlab { Forge::Github } else { Forge::Gitlab };
                for fail_first in [false, true] {
                    let mut rt = if after_due { overdue(5) } else { wake_started() };
                    let order = if fail_first { [failed, ok] } else { [ok, failed] };
                    for forge in order {
                        reply(&mut rt, forge, forge != failed);
                    }
                    if !after_due {
                        rt.frame(5.0);
                        assert!(rt.state.wake_refresh.is_none() && fetches(&rt) == [None, None], "no quick retry");
                        rt.frame(2.0);
                    }
                    assert!(rt.state.next_refresh > rt.clock() + 299.0);
                    assert!(!rt.state.wake_loading && rt.state.wake_refresh.is_none() && fetches(&rt) == [Some(2), Some(2)], "the ordinary refresh runs once");
                }
            }
        }
    }

    #[test]
    fn both_dial_errors_retry_once_as_a_pair_at_five_ten_and_twenty_seconds() {
        let _serial = test_support::serial();
        let mut rt = wake_rt(5);
        rt.state.store.accounts.values_mut().for_each(|a| a.error = Some(DIAL.into()));
        wake(&mut rt, true);
        rt.frame(3.0);
        let mut fetch = fetches(&rt)[0].expect("the wake fetch is running");
        for gap in [5.0, 10.0, 20.0] {
            reply(&mut rt, Forge::Gitlab, false);
            assert!(!wake_needed(&rt.state, 5, true) && fetches(&rt) == [None, Some(fetch)], "no retry between replies");
            reply(&mut rt, Forge::Github, false);
            let (deadline, scheduled) = rt.state.wake_refresh.expect("a paired retry is scheduled");
            assert_eq!((scheduled, fetches(&rt)), (gap, [None, None]));
            rt.frame((deadline - rt.clock()) + 0.01);
            fetch += 1;
            assert_eq!(fetches(&rt), [Some(fetch), Some(fetch)], "both forges retry together");
        }
    }

    #[test]
    fn refreshing_during_a_wake_retry_queues_once_per_busy_forge_and_keeps_the_ordinary_timer() {
        let _serial = test_support::serial();
        for one_loading in [false, true] {
            let mut rt = wake_rt(5);
            wake(&mut rt, true);
            rt.frame(3.0);
            reply(&mut rt, Forge::Gitlab, false);
            reply(&mut rt, Forge::Github, false);
            let deadline = rt.state.wake_refresh.expect("a retry is scheduled").0;
            rt.frame((deadline - rt.clock()) + 0.01);
            let retry = fetches(&rt)[0].expect("the retry is loading");
            let due = rt.state.next_refresh;
            if one_loading {
                reply(&mut rt, Forge::Gitlab, true);
            } else {
                rt.update(|s, _| s.store.refresh());
            }
            rt.update(|s, _| s.store.refresh());
            rt.frame(0.1);
            let [gl, gh] = fetches(&rt).map(|f| f.expect("both forges load after refresh"));
            assert_eq!(gh, retry, "the busy GitHub fetch was not replaced");
            assert_eq!(gl == retry, !one_loading, "busy forges stay and free forges start");
            reply(&mut rt, Forge::Github, true);
            let gh_queued = fetches(&rt)[1].expect("GitHub's queued refresh starts");
            let gl_new = if one_loading {
                gl
            } else {
                reply(&mut rt, Forge::Gitlab, true);
                fetches(&rt)[0].unwrap()
            };
            reply(&mut rt, Forge::Gitlab, true);
            assert_eq!(fetches(&rt), [None, Some(gh_queued)], "one queued refresh each");
            reply(&mut rt, Forge::Github, true);
            assert!(!rt.state.store.is_loading && !rt.state.wake_loading && rt.state.next_refresh == due);
            rt.frame(due - rt.clock() - 0.1);
            assert_eq!(fetches(&rt), [None, None], "the ordinary refresh waits");
            rt.frame(0.2);
            let ordinary = fetches(&rt)[0].expect("the ordinary refresh runs on time");
            assert!(fetches(&rt) == [Some(ordinary); 2] && ordinary > gh_queued.max(gl_new));
        }
    }
}
