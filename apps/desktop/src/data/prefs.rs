//! Settings and small bits of state, kept in one JSON file. The CLIs run off the main thread
//! and read settings too, so everything sits behind one lock.
//!
//! On first launch the Swift app's defaults (`com.zain.mrow`) are imported, so hosts, paths,
//! tabs, read state and viewed files carry over.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{LazyLock, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::diff::DiffMode;
use super::file_category::Hide;
use super::forge::Forge;
use super::inbox;
use super::models::CommitMark;
use super::reviewers::Favourites;
use super::snooze;
use super::turn;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn name(self) -> &'static str {
        match self {
            Appearance::System => "System",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    /// Blank means "find glab on its own".
    pub glab_path: String,
    /// Blank means glab's default host.
    pub hostname: String,
    pub gh_path: String,
    /// Blank means github.com; set for GitHub Enterprise.
    pub github_host: String,
    pub gitlab_enabled: bool,
    pub github_enabled: bool,
    pub active_forge: Forge,
    /// Both accounts' requests in one list (the switcher's All accounts), over `active_forge`.
    pub all_accounts: bool,
    /// How far back the Done list looks.
    pub done_days: i64,
    pub refresh_minutes: i64,
    pub show_drafts: bool,
    /// Experimental: what Guided review still gates, the clone-based checkpoints, comparing two
    /// revisions and function analysis. The key keeps its name so nobody's setting is lost.
    pub experimental_guided_review: bool,
    /// Changes lists the files in reading order, where the request has one (changed again first,
    /// then the author's walkthrough); off, the forge's order.
    pub reading_order: bool,
    /// Experimental: the header's tabs are Rune's tab strip and reorder by dragging (Settings →
    /// Experimental). Off, they're the hand-drawn row, in the order they were kept in.
    pub experimental_tab_reorder: bool,
    /// The experimental Insights sheet: the queue already loaded, counted and charted.
    pub experimental_insights: bool,
    /// Experimental: resting the pointer on a request's reference or someone's picture in a
    /// review shows a card of what Mrow already has on them (`ui::hover`).
    pub experimental_hover_cards: bool,
    /// Experimental: a request opens in a window of its own (Open in New Window).
    pub experimental_windows: bool,
    /// Experimental: one comment on several lines of a diff, picked by their numbers.
    pub experimental_line_ranges: bool,
    /// Experimental: the Changes tab's diffs drawn by rune-kit's `DiffView` (`ui::detail::kit_diff`).
    pub experimental_kit_diff: bool,
    /// Local comparison anchors. Older settings don't say which action saved these, so they
    /// remain usable in Guided review without being treated as submitted verdicts.
    pub review_checkpoints: BTreeMap<String, String>,
    pub reviewed_revisions: BTreeMap<String, super::since::ReviewedRevision>,
    /// How the Changes tab lays out a diff.
    pub diff_mode: DiffMode,
    pub oldest_first: bool,
    /// Banners at all: the master switch over `inbox_levels`.
    pub notify: bool,
    /// Per kind of event: a banner and the inbox, the inbox only, or off. Missing kinds take
    /// their default.
    pub inbox_levels: BTreeMap<inbox::Kind, inbox::Level>,
    /// The inbox, newest first.
    pub inbox: Vec<inbox::Event>,
    /// What the last refresh saw, to tell what changed since. None before the first.
    pub inbox_snapshot: Option<inbox::Snapshot>,
    /// Starred reviewers and the default one, by forge and host (see `reviewers::scope`).
    pub favourite_reviewers: BTreeMap<String, Favourites>,
    /// Requests snoozed or muted out of To review and Mine, by global ID (unique across forges).
    pub snoozed: BTreeMap<String, snooze::Snooze>,
    /// Requests I asked changes on and moved back to To review by hand, by global ID.
    pub moved_back: BTreeMap<String, turn::MovedBack>,
    /// Check for, download and stage new versions in the background (release builds only).
    pub auto_update: bool,
    pub sidebar_width: f64,
    pub ask_width: f64,
    pub ask_visible: bool,
    pub sidebar_visible: bool,
    pub appearance: Appearance,
    /// The theme id used in light appearance and in dark; unknown ids fall back to Mrow's own.
    pub light_theme: String,
    pub dark_theme: String,
    /// The agent CLI for Ask; blank finds `cursor-agent`/`agent` on its own.
    pub agent_path: String,
    /// Ask: the command for each other agent ("claude", "opencode", "pi"), with its arguments,
    /// when it isn't found on its own. Claude's is the `claude` CLI.
    pub agent_commands: BTreeMap<String, String>,
    /// Ask: comments the agent drafted that the user posted, by `Proposal::key`, so a reopened
    /// chat doesn't offer them again.
    pub ask_posted: BTreeSet<String>,
    /// Ask: the agent new chats use.
    pub ask_agent: String,
    /// Ask: on my own merge requests, the agent may edit files and run commands in a checkout of
    /// the branch.
    pub ask_can_edit: bool,
    /// Ask: each agent's models, picks and effort settings, by agent ("cursor", "claude"…).
    /// Cursor's moved here from the `ask_model…` fields below, which are only read once.
    pub ask_rosters: BTreeMap<String, Value>,
    /// When each merge request was last opened here (seconds since 1970), by global ID.
    pub last_seen: BTreeMap<String, f64>,
    /// Merge requests open in tabs, in order, by global ID.
    pub tabs: Vec<String>,
    /// Files marked viewed: merge request → file → the diff's digest when marked.
    pub viewed_files: BTreeMap<String, BTreeMap<String, i64>>,
    /// The Changes tab lists the request's commits instead of its files.
    pub commits_mode: bool,
    /// The categories that filter hides, for every request (`file_category::Category::key`).
    pub quick_filter_hidden: Vec<String>,
    /// Experimental: the snooze menus offer a calendar, to snooze until the morning of a picked
    /// day (Settings → Experimental).
    pub experimental_snooze_date: bool,
    /// Experimental: Find in an open job log (Settings → Experimental → Find in job logs).
    pub experimental_log_search: bool,
    /// Experimental: my own keys for commands (Settings → Experimental, then Settings →
    /// Shortcuts). Off, every command answers to its own keys, whatever `shortcuts` holds.
    pub experimental_shortcuts: bool,
    /// My keys by command id (`actions::COMMANDS`), as `rune::Shortcut` writes them
    /// ("ctrl+shift+a"); blank for a command I took the keys from.
    pub shortcuts: BTreeMap<String, String>,
    /// Experimental: ⌘F with a review open finds in the review instead of going to the queue's
    /// filter (Settings → Experimental).
    pub experimental_find: bool,
    /// Experimental: a field over the Changes tab's file list narrows it to the paths typed
    /// (Settings → Experimental). Off, the list is as it always was.
    pub experimental_file_filter: bool,
    /// Commits viewed or skipped: merge request, then commit sha, then which. A sha never
    /// changes, so there is nothing to notice changing.
    pub commit_marks: BTreeMap<String, BTreeMap<String, CommitMark>>,
    /// "id@seconds" for each review request already notified about, from before the inbox: read
    /// once to seed `inbox_snapshot`.
    pub known_requests: BTreeSet<String>,
    pub known_requests_initialized: bool,
    /// Ask: project path → local clone.
    pub checkouts: BTreeMap<String, String>,
    /// Ask: merge request ID → agent session ID, as "agent\tsession" (a bare ID is Cursor's).
    pub ask_sessions: BTreeMap<String, String>,
    pub ask_model: String,
    pub ask_recent_models: Vec<String>,
    pub ask_efforts: BTreeMap<String, String>,
    /// Ask: models the agent offered last time, so the picker opens filled.
    pub ask_models: Vec<Value>,
    pub ask_models_fetched: f64,
    /// Ask: each model's effort setting as Cursor offers it, learned from sessions on it.
    pub ask_effort_options: BTreeMap<String, Value>,
    /// The version whose "What's new" notes were last seen, blank before any (see `releases`).
    pub whats_new_seen: String,
    /// The window's frame when it last moved, to open it there again. None before the first, and
    /// on Wayland, which keeps a window's place to itself.
    #[serde(deserialize_with = "super::window_frame::lenient")]
    pub window_frame: Option<super::window_frame::WindowFrame>,
    /// Experimental: spelling is checked where comments, summaries and descriptions are written.
    pub experimental_spellcheck: bool,
    /// Experimental: a changed picture's two versions are compared in the Changes tab (Settings →
    /// Experimental). Off, a picture says "No changes to show" and nothing is fetched for it.
    pub experimental_image_diff: bool,
    /// How those two versions are set against each other, for every picture.
    pub picture_mode: PictureMode,
}

/// The ways a changed picture's two versions are compared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PictureMode {
    /// The old beside the new, at one scale.
    #[default]
    Side,
    /// One frame, the old left of a divider and the new right of it.
    Swipe,
    /// The new over the old, as see-through as its slider says.
    Onion,
}

impl PictureMode {
    pub const ALL: [PictureMode; 3] = [PictureMode::Side, PictureMode::Swipe, PictureMode::Onion];

    pub fn title(self) -> &'static str {
        match self {
            PictureMode::Side => "Side by Side",
            PictureMode::Swipe => "Swipe",
            PictureMode::Onion => "Onion",
        }
    }
}

/// The queue's width until someone drags it: about a quarter of the default window.
pub const SIDEBAR_WIDTH: f64 = 300.0;
/// The Ask pane's, until someone drags it.
pub const ASK_WIDTH: f64 = 400.0;

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            glab_path: String::new(),
            hostname: String::new(),
            gh_path: String::new(),
            github_host: String::new(),
            gitlab_enabled: true,
            github_enabled: true,
            active_forge: Forge::Gitlab,
            all_accounts: false,
            done_days: 14,
            refresh_minutes: 5,
            show_drafts: true,
            experimental_guided_review: false,
            reading_order: true,
            experimental_tab_reorder: false,
            experimental_insights: false,
            experimental_hover_cards: false,
            experimental_windows: false,
            experimental_line_ranges: false,
            experimental_kit_diff: false,
            review_checkpoints: BTreeMap::new(),
            reviewed_revisions: BTreeMap::new(),
            diff_mode: DiffMode::Unified,
            oldest_first: false,
            notify: true,
            inbox_levels: BTreeMap::new(),
            inbox: Vec::new(),
            inbox_snapshot: None,
            favourite_reviewers: BTreeMap::new(),
            snoozed: BTreeMap::new(),
            moved_back: BTreeMap::new(),
            auto_update: true,
            sidebar_width: SIDEBAR_WIDTH,
            ask_width: ASK_WIDTH,
            ask_visible: false,
            sidebar_visible: true,
            appearance: Appearance::System,
            light_theme: "mrow".into(),
            dark_theme: "mrow".into(),
            agent_path: String::new(),
            agent_commands: BTreeMap::new(),
            ask_posted: BTreeSet::new(),
            ask_agent: String::new(),
            ask_can_edit: false,
            ask_rosters: BTreeMap::new(),
            last_seen: BTreeMap::new(),
            tabs: Vec::new(),
            viewed_files: BTreeMap::new(),
            commits_mode: false,
            experimental_shortcuts: false,
            shortcuts: BTreeMap::new(),
            experimental_file_filter: false,
            quick_filter_hidden: Vec::new(),
            experimental_snooze_date: false,
            experimental_log_search: false,
            experimental_find: false,
            commit_marks: BTreeMap::new(),
            known_requests: BTreeSet::new(),
            known_requests_initialized: false,
            checkouts: BTreeMap::new(),
            ask_sessions: BTreeMap::new(),
            ask_model: String::new(),
            ask_recent_models: Vec::new(),
            ask_efforts: BTreeMap::new(),
            ask_models: Vec::new(),
            ask_models_fetched: 0.0,
            ask_effort_options: BTreeMap::new(),
            whats_new_seen: String::new(),
            window_frame: None,
            experimental_spellcheck: false,
            experimental_image_diff: false,
            picture_mode: PictureMode::Side,
        }
    }
}

impl Prefs {
    pub fn is_enabled(&self, forge: Forge) -> bool {
        match forge {
            Forge::Gitlab => self.gitlab_enabled,
            Forge::Github => self.github_enabled,
        }
    }

    pub fn enabled_forges(&self) -> Vec<Forge> {
        Forge::ALL.into_iter().filter(|f| self.is_enabled(*f)).collect()
    }

    /// What the Changes tab's quick filter hides.
    pub fn quick_hide(&self) -> Hide {
        Hide::from_keys(&self.quick_filter_hidden)
    }

    /// Favourites were once kept under the host exactly as typed, so a request on the CLI's own
    /// default host had a scope of its own. It's the blank scope's now. True if anything moved.
    fn fold_default_hosts(&mut self) -> bool {
        let mut folded = false;
        for forge in Forge::ALL {
            let named = format!("{}:{}", forge.raw(), forge.default_host());
            if let Some(starred) = self.favourite_reviewers.remove(&named) {
                self.favourite_reviewers.entry(format!("{}:", forge.raw())).or_default().merge(starred);
                folded = true;
            }
        }
        folded
    }
}

struct Shared {
    prefs: Prefs,
    /// Snapshots and benchmarks never write.
    persist: bool,
}

/// Set when this launch found no settings to load or import: a fresh install.
static FRESH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this launch started with no settings of its own: a fresh install, not an update.
pub fn fresh_install() -> bool {
    LazyLock::force(&SHARED);
    FRESH.load(std::sync::atomic::Ordering::Relaxed)
}

/// Set before the first read for runs that must not read or write the person's settings.
static EPHEMERAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static SHARED: LazyLock<RwLock<Shared>> = LazyLock::new(|| {
    let ephemeral = EPHEMERAL.load(std::sync::atomic::Ordering::Relaxed);
    let prefs = if ephemeral { Prefs::default() } else { load() };
    RwLock::new(Shared { prefs, persist: !ephemeral })
});

/// A copy of the settings (cheap enough: they're read per refresh, not per frame).
pub fn get() -> Prefs {
    SHARED.read().unwrap().prefs.clone()
}

/// Reads one value without copying the rest.
pub fn read<T>(f: impl FnOnce(&Prefs) -> T) -> T {
    f(&SHARED.read().unwrap().prefs)
}

/// Changes settings and saves them.
pub fn update(f: impl FnOnce(&mut Prefs)) {
    let mut shared = SHARED.write().unwrap();
    f(&mut shared.prefs);
    if shared.persist {
        save(&shared.prefs);
    }
}

/// Stops saving: snapshots, benchmarks and tests look without touching the user's state.
pub fn set_ephemeral(prefs: Option<Prefs>) {
    EPHEMERAL.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut shared = SHARED.write().unwrap();
    shared.persist = false;
    if let Some(prefs) = prefs {
        shared.prefs = prefs;
    }
}

pub fn folder() -> PathBuf {
    super::paths::config_dir()
}

fn file() -> PathBuf {
    folder().join("settings.json")
}

fn load() -> Prefs {
    let read = std::fs::read(file());
    // A file that's there but unreadable is still someone's: only a missing one is a fresh install.
    let missing = matches!(&read, Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    if let Ok(bytes) = read {
        if let Ok(mut prefs) = serde_json::from_slice::<Prefs>(&bytes) {
            // 340 was the width before; a file still holding exactly that was never dragged.
            if prefs.sidebar_width == 340.0 {
                prefs.sidebar_width = SIDEBAR_WIDTH;
            }
            // Favourites were once kept under the host exactly as typed, so a request on the
            // CLI's own default host had a scope of its own. It's the blank scope's now.
            if prefs.fold_default_hosts() {
                save(&prefs);
            }
            return prefs;
        }
    }
    let prefs = import_swift_defaults().unwrap_or_else(|| {
        FRESH.store(missing, std::sync::atomic::Ordering::Relaxed);
        Prefs::default()
    });
    save(&prefs);
    prefs
}

/// How many times this process wrote the settings file, for the tests that say it never does.
#[cfg(test)]
pub(crate) static SAVES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn save(prefs: &Prefs) {
    #[cfg(test)]
    SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::create_dir_all(folder());
    let Ok(json) = serde_json::to_vec_pretty(prefs) else { return };
    // Write beside and rename, so a crash mid-write never leaves half a file.
    let tmp = file().with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(tmp, file());
    }
}

/// Only macOS had the Swift app, so elsewhere there's nothing to import.
#[cfg(not(target_os = "macos"))]
fn import_swift_defaults() -> Option<Prefs> {
    None
}

/// The Swift app's UserDefaults, as JSON through `defaults export` and `plutil`.
#[cfg(target_os = "macos")]
fn import_swift_defaults() -> Option<Prefs> {
    let plist = std::process::Command::new("/usr/bin/defaults").args(["export", "com.zain.mrow", "-"]).output().ok()?;
    if !plist.status.success() || plist.stdout.is_empty() {
        return None;
    }
    let mut child = std::process::Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    use std::io::Write;
    child.stdin.take()?.write_all(&plist.stdout).ok()?;
    let out = child.wait_with_output().ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    Some(from_swift(&v))
}

/// Maps the Swift app's keys (mostly the same names) onto `Prefs`.
#[cfg(any(target_os = "macos", test))]
pub fn from_swift(v: &Value) -> Prefs {
    let mut p = Prefs::default();
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let b = |k: &str| v.get(k).and_then(Value::as_bool);
    let n = |k: &str| v.get(k).and_then(Value::as_f64);
    if let Some(x) = s("glabPath") {
        p.glab_path = x
    }
    if let Some(x) = s("hostname") {
        p.hostname = x
    }
    if let Some(x) = s("ghPath") {
        p.gh_path = x
    }
    if let Some(x) = s("githubHost") {
        p.github_host = x
    }
    if let Some(x) = s("agentPath") {
        p.agent_path = x
    }
    if let Some(x) = b("gitlabEnabled") {
        p.gitlab_enabled = x
    }
    if let Some(x) = b("githubEnabled") {
        p.github_enabled = x
    }
    if let Some(x) = b("showDrafts") {
        p.show_drafts = x
    }
    if let Some(x) = b("oldestFirst") {
        p.oldest_first = x
    }
    if let Some(x) = b("notify") {
        p.notify = x
    }
    if let Some(x) = b("askVisible") {
        p.ask_visible = x
    }
    if let Some(x) = b("knownRequestsInitialized") {
        p.known_requests_initialized = x
    }
    if let Some(x) = n("doneDays") {
        p.done_days = x as i64
    }
    if let Some(x) = n("refreshMinutes") {
        p.refresh_minutes = x as i64
    }
    if let Some(x) = n("sidebarWidth") {
        p.sidebar_width = x
    }
    if let Some(x) = n("askWidth") {
        p.ask_width = x
    }
    if let Some(f) = s("activeForge").and_then(|f| Forge::from_raw(&f)) {
        p.active_forge = f
    }
    p.appearance = match s("appearance").as_deref() {
        Some("light") => Appearance::Light,
        Some("dark") => Appearance::Dark,
        _ => Appearance::System,
    };
    if let Some(Value::Object(m)) = v.get("lastSeen") {
        p.last_seen = m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_f64()?))).collect();
    }
    if let Some(Value::Array(a)) = v.get("tabs") {
        p.tabs = a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
    }
    if let Some(Value::Array(a)) = v.get("knownRequests") {
        p.known_requests = a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
    }
    if let Some(Value::Object(m)) = v.get("viewedFiles") {
        p.viewed_files = m
            .iter()
            .filter_map(|(k, v)| {
                let files = v.as_object()?.iter().filter_map(|(f, d)| Some((f.clone(), d.as_i64()?))).collect();
                Some((k.clone(), files))
            })
            .collect();
    }
    let strings = |k: &str| -> BTreeMap<String, String> {
        v.get(k).and_then(Value::as_object).map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default()
    };
    p.checkouts = strings("checkouts");
    p.ask_sessions = strings("askSessions");
    p.ask_efforts = strings("askEfforts");
    if let Some(x) = s("askModel") {
        p.ask_model = x
    }
    if let Some(Value::Array(a)) = v.get("askRecentModels") {
        p.ask_recent_models = a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::file_category::Category;

    #[test]
    fn the_quick_filter_hides_nothing_in_settings_that_never_heard_of_it() {
        let p: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com"}"#).unwrap();
        assert_eq!(p.quick_hide(), Hide::default());
    }

    #[test]
    fn snoozing_until_a_date_is_off_in_settings_that_never_heard_of_it() {
        let p: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com"}"#).unwrap();
        assert!(!p.experimental_snooze_date);
        assert!(!Prefs::default().experimental_snooze_date);
    }

    #[test]
    fn comparing_pictures_is_off_and_side_by_side_in_settings_that_never_heard_of_it() {
        let p: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com"}"#).unwrap();
        assert!(!p.experimental_image_diff && !Prefs::default().experimental_image_diff);
        assert_eq!(p.picture_mode, PictureMode::Side);
        let kept = Prefs { experimental_image_diff: true, picture_mode: PictureMode::Onion, ..Prefs::default() };
        let json = serde_json::to_string(&kept).unwrap();
        assert!(json.contains(r#""experimentalImageDiff":true"#) && json.contains(r#""pictureMode":"onion""#), "{json}");
        let back: Prefs = serde_json::from_str(&json).unwrap();
        assert!(back.experimental_image_diff);
        assert_eq!(back.picture_mode, PictureMode::Onion, "one mode, for every picture");
    }

    #[test]
    fn the_reading_order_is_on_and_the_old_guided_review_switch_keeps_its_key() {
        let p: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com","experimentalGuidedReview":true}"#).unwrap();
        assert!(p.reading_order, "on for settings that never heard of it");
        assert!(p.experimental_guided_review, "the checkpoints stay on for whoever turned Guided review on");
        let off: Prefs = serde_json::from_str(r#"{"readingOrder":false}"#).unwrap();
        assert!(!off.reading_order && !off.experimental_guided_review);
    }

    #[test]
    fn find_in_a_review_is_off_in_settings_that_never_heard_of_it() {
        let p: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com"}"#).unwrap();
        assert!(!p.experimental_find);
    }

    #[test]
    fn what_it_hides_is_saved_and_an_old_experiment_switch_still_loads() {
        let p = Prefs { quick_filter_hidden: vec!["tests".into(), "from-the-future".into()], ..Prefs::default() };
        let back: Prefs = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(back.quick_hide(), Hide::default().toggled(Category::Tests), "an unknown key is skipped");
        let old: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com","experimentalQuickFilter":true,"quickFilterHidden":["tests"]}"#).unwrap();
        assert_eq!(old.quick_hide(), Hide::default().toggled(Category::Tests), "the old switch is ignored, what it hid is kept");
    }

    #[test]
    fn settings_from_before_custom_shortcuts_load_with_none_and_mine_come_back() {
        let old: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com","experimentalShape":true}"#).unwrap();
        assert!(!old.experimental_shortcuts);
        assert!(old.shortcuts.is_empty());
        assert_eq!(old.hostname, "gitlab.example.com");

        let mut p = old;
        p.experimental_shortcuts = true;
        p.shortcuts.insert("approve".into(), "ctrl+shift+y".into());
        p.shortcuts.insert("refresh".into(), String::new());
        let saved = serde_json::to_string(&p).unwrap();
        assert!(!saved.contains("experimentalShape"), "retired preferences aren't written back");
        assert!(saved.contains(r#""experimentalShortcuts":true"#) && saved.contains(r#""shortcuts":{"approve":"ctrl+shift+y","refresh":""}"#), "{saved}");
        let back: Prefs = serde_json::from_str(&saved).unwrap();
        assert!(back.experimental_shortcuts);
        assert_eq!(back.shortcuts, p.shortcuts);
    }

    #[test]
    fn spelling_isnt_checked_in_settings_that_never_heard_of_it() {
        let p: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com"}"#).unwrap();
        assert!(!p.experimental_spellcheck);
        let on = Prefs { experimental_spellcheck: true, ..Prefs::default() };
        let json = serde_json::to_string(&on).unwrap();
        assert!(json.contains("\"experimentalSpellcheck\":true"), "named as the other experiments are");
        assert!(serde_json::from_str::<Prefs>(&json).unwrap().experimental_spellcheck);
    }

    #[test]
    fn the_windows_frame_is_kept_and_settings_from_before_it_still_load() {
        use crate::data::window_frame::WindowFrame;
        let old: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com","sidebarWidth":320}"#).unwrap();
        assert_eq!(old.window_frame, None);
        assert_eq!(old.sidebar_width, 320.0, "and the rest of the file is read as before");
        let frame = WindowFrame { position: (-1800, 240), size: (2480, 1640), scale: 2.0, maximized: true, full_screen: false };
        let p = Prefs { window_frame: Some(frame), ..Prefs::default() };
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"windowFrame\""), "named as the file's other keys are");
        let back: Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back.window_frame, Some(frame));
        // A frame written some other way loses the frame, not the settings around it.
        for odd in [r#"null"#, r#""left""#, r#"{"position":[1,2]}"#, r#"{"position":"here","size":[9,9],"scale":1}"#] {
            let p: Prefs = serde_json::from_str(&format!(r#"{{"hostname":"h","windowFrame":{odd}}}"#)).unwrap_or_else(|e| panic!("{odd}: {e}"));
            assert_eq!((p.window_frame, p.hostname.as_str()), (None, "h"), "{odd}");
        }
    }

    #[test]
    fn favourites_saved_under_the_clis_own_host_fold_into_the_blank_scope() {
        let mut p = Prefs::default();
        let mut starred = crate::data::reviewers::Favourites::default();
        starred.people.push(crate::data::models::Person::new("maya", "Maya Lindqvist"));
        starred.set_default(Some("maya"));
        p.favourite_reviewers.insert("github:github.com".into(), starred);
        p.favourite_reviewers.insert("gitlab:gitlab.example.com".into(), Default::default());

        assert!(p.fold_default_hosts());
        let folded = p.favourite_reviewers.get("github:").expect("the blank scope's favourites");
        assert_eq!(folded.default_person().map(|p| p.username.as_str()), Some("maya"));
        assert!(!p.favourite_reviewers.contains_key("github:github.com"));
        assert!(p.favourite_reviewers.contains_key("gitlab:gitlab.example.com"), "another host is another place");
        assert!(!p.fold_default_hosts(), "and folding twice moves nothing");
    }
}
