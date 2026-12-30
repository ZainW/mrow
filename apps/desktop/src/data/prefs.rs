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
    pub glab_path: String,
    pub hostname: String,
    pub gh_path: String,
    pub github_host: String,
    pub gitlab_enabled: bool,
    pub github_enabled: bool,
    pub active_forge: Forge,
    pub all_accounts: bool,
    pub done_days: i64,
    pub refresh_minutes: i64,
    pub show_drafts: bool,
    pub experimental_guided_review: bool,
    pub reading_order: bool,
    pub files_hidden: bool,
    pub experimental_tab_reorder: bool,
    pub experimental_insights: bool,
    pub experimental_hover_cards: bool,
    pub experimental_windows: bool,
    pub experimental_line_ranges: bool,
    pub review_checkpoints: BTreeMap<String, String>,
    pub reviewed_revisions: BTreeMap<String, super::since::ReviewedRevision>,
    pub diff_mode: DiffMode,
    pub oldest_first: bool,
    pub notify: bool,
    pub inbox_levels: BTreeMap<inbox::Kind, inbox::Level>,
    pub inbox: Vec<inbox::Event>,
    pub inbox_snapshot: Option<inbox::Snapshot>,
    pub favourite_reviewers: BTreeMap<String, Favourites>,
    pub snoozed: BTreeMap<String, snooze::Snooze>,
    pub moved_back: BTreeMap<String, turn::MovedBack>,
    pub auto_update: bool,
    pub sidebar_width: f64,
    pub ask_width: f64,
    pub ask_visible: bool,
    pub sidebar_visible: bool,
    pub appearance: Appearance,
    pub light_theme: String,
    pub dark_theme: String,
    pub agent_path: String,
    pub agent_commands: BTreeMap<String, String>,
    pub ask_posted: BTreeSet<String>,
    pub ask_agent: String,
    pub ask_can_edit: bool,
    pub ask_rosters: BTreeMap<String, Value>,
    pub last_seen: BTreeMap<String, f64>,
    pub tabs: Vec<String>,
    pub viewed_files: BTreeMap<String, BTreeMap<String, i64>>,
    pub commits_mode: bool,
    pub quick_filter_hidden: Vec<String>,
    pub experimental_snooze_date: bool,
    pub experimental_log_search: bool,
    pub experimental_shortcuts: bool,
    pub shortcuts: BTreeMap<String, String>,
    pub experimental_find: bool,
    pub experimental_commits_while_loading: bool,
    pub experimental_file_filter: bool,
    pub commit_marks: BTreeMap<String, BTreeMap<String, CommitMark>>,
    pub known_requests: BTreeSet<String>,
    pub known_requests_initialized: bool,
    pub checkouts: BTreeMap<String, String>,
    pub ask_sessions: BTreeMap<String, String>,
    pub ask_model: String,
    pub ask_recent_models: Vec<String>,
    pub ask_efforts: BTreeMap<String, String>,
    pub ask_models: Vec<Value>,
    pub ask_models_fetched: f64,
    pub ask_effort_options: BTreeMap<String, Value>,
    pub whats_new_seen: String,
    /// The window's frame when it last moved, to open it there again. None before the first, and
    /// on Wayland, which keeps a window's place to itself.
    #[serde(deserialize_with = "super::window_frame::lenient")]
    pub window_frame: Option<super::window_frame::WindowFrame>,
    pub experimental_spellcheck: bool,
    pub experimental_image_diff: bool,
    pub picture_mode: PictureMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PictureMode {
    #[default]
    Side,
    Swipe,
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

pub const SIDEBAR_WIDTH: f64 = 300.0;
const FORMER_SIDEBAR_WIDTH: f64 = 340.0;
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
            files_hidden: false,
            experimental_tab_reorder: false,
            experimental_insights: false,
            experimental_hover_cards: false,
            experimental_windows: false,
            experimental_line_ranges: false,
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
            experimental_commits_while_loading: false,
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

    pub fn quick_hide(&self) -> Hide {
        Hide::from_keys(&self.quick_filter_hidden)
    }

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
    persist: bool,
}

static FRESH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn fresh_install() -> bool {
    LazyLock::force(&SHARED);
    FRESH.load(std::sync::atomic::Ordering::Relaxed)
}

static EPHEMERAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static SHARED: LazyLock<RwLock<Shared>> = LazyLock::new(|| {
    let ephemeral = cfg!(test) || EPHEMERAL.load(std::sync::atomic::Ordering::Relaxed);
    let prefs = if ephemeral { Prefs::default() } else { load() };
    RwLock::new(Shared { prefs, persist: !ephemeral })
});

pub fn get() -> Prefs {
    SHARED.read().unwrap().prefs.clone()
}

pub fn read<T>(f: impl FnOnce(&Prefs) -> T) -> T {
    f(&SHARED.read().unwrap().prefs)
}

pub fn update(f: impl FnOnce(&mut Prefs)) {
    let mut shared = SHARED.write().unwrap();
    f(&mut shared.prefs);
    if shared.persist {
        save(&shared.prefs);
    }
}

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
    let missing = matches!(&read, Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    if let Ok(bytes) = read {
        if let Ok(mut prefs) = serde_json::from_slice::<Prefs>(&bytes) {
            if prefs.sidebar_width == FORMER_SIDEBAR_WIDTH {
                prefs.sidebar_width = SIDEBAR_WIDTH;
            }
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

#[cfg(test)]
pub(crate) static SAVES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn save(prefs: &Prefs) {
    #[cfg(test)]
    SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::create_dir_all(folder());
    let Ok(json) = serde_json::to_vec_pretty(prefs) else { return };
    let tmp = file().with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(tmp, file());
    }
}

#[cfg(not(target_os = "macos"))]
fn import_swift_defaults() -> Option<Prefs> {
    None
}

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
    fn showing_commits_while_they_load_is_off_in_settings_that_never_heard_of_it() {
        let p: Prefs = serde_json::from_str(r#"{"hostname":"gitlab.example.com"}"#).unwrap();
        assert!(!p.experimental_commits_while_loading);
        assert!(!Prefs::default().experimental_commits_while_loading);
        let on = Prefs { experimental_commits_while_loading: true, ..Prefs::default() };
        let json = serde_json::to_string(&on).unwrap();
        assert!(json.contains("\"experimentalCommitsWhileLoading\":true"), "named as the other experiments are");
        assert!(serde_json::from_str::<Prefs>(&json).unwrap().experimental_commits_while_loading);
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
