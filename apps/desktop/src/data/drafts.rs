//! Unsent comments, kept on disk so quitting, crashing or updating doesn't lose what was typed.
//!
//! One JSON file beside the settings, `drafts.json`. Only drafts that can't be rebuilt from the
//! forge are kept: new comments, replies, comments on a line or context line, and review
//! summaries. Edits of already-posted comments aren't kept, since the posted text may have
//! changed since. A draft is written once its text has been still for a second, when its box
//! closes, and when the app quits; posted or emptied drafts leave the next write. At most
//! `MAX_DRAFTS` drafts of at most `MAX_DRAFT_BYTES` are kept, the oldest go first, and drafts
//! older than `MAX_AGE_SECS` are dropped at launch.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{TextEdit, Tx, WakeKey};
use serde::{Deserialize, Serialize};

use crate::app::{App, DraftKey};
use crate::data::models::FileDiff;
use crate::data::store::{Loadable, Store};

/// Bumped whenever what's written changes shape; other versions are ignored.
pub const VERSION: u32 = 1;
/// The most drafts kept.
pub const MAX_DRAFTS: usize = 200;
/// The most bytes of text kept for one draft.
pub const MAX_DRAFT_BYTES: usize = 64 * 1024;
/// How long a draft is kept without being touched, in seconds.
pub const MAX_AGE_SECS: f64 = 30.0 * 24.0 * 60.0 * 60.0;
/// How long after the last keystroke a draft is written.
const SETTLE: f64 = 1.0;
/// The timer a keystroke keeps pushing back.
const SETTLED: WakeKey = WakeKey::new(0x6472_6166_7473_7665);

/// Whether this process is the person's own window, which reads and writes their drafts. Scenes,
/// benchmarks, headless runs and tests leave the flag off and never touch the drafts file.
static LIVE: AtomicBool = AtomicBool::new(false);

/// Turns reading and writing the person's drafts on for a live window.
pub fn set_live(live: bool) {
    LIVE.store(live, Ordering::Relaxed);
}

/// Where the file goes.
#[derive(Clone, Debug)]
pub struct Disk {
    dir: PathBuf,
}

impl Disk {
    /// The person's own: under the platform's settings folder, beside `settings.json`.
    pub fn standard() -> Disk {
        Disk::at(super::paths::config_dir())
    }

    pub fn at(dir: impl Into<PathBuf>) -> Disk {
        Disk { dir: dir.into() }
    }

    fn path(&self) -> PathBuf {
        self.dir.join("drafts.json")
    }

    /// The kept drafts, as of `now` (Unix seconds): older ones dropped, the count and each text
    /// capped, and nothing at all for a missing, unreadable, other-version or corrupt file.
    fn read_at(&self, now: f64) -> Vec<SavedDraft> {
        let Ok(bytes) = std::fs::read(self.path()) else { return Vec::new() };
        let Ok(head) = serde_json::from_slice::<Head>(&bytes) else { return Vec::new() };
        if head.version != VERSION {
            return Vec::new();
        }
        let Ok(mut saved) = serde_json::from_slice::<SavedFile>(&bytes) else { return Vec::new() };
        sanitize(&mut saved.drafts, now);
        saved.drafts
    }

    /// Writes the drafts now, dropping the oldest beyond the limits.
    fn write_at(&self, drafts: &[SavedDraft], now: f64) {
        let mut drafts = drafts.to_vec();
        sanitize(&mut drafts, now);
        let saved = SavedFile { version: VERSION, drafts };
        let Ok(bytes) = serde_json::to_vec_pretty(&saved) else { return };
        write_atomic(&self.path(), &bytes);
    }
}

/// Writes beside `path` and renames onto it, so a crash mid-write never leaves half a file.
fn write_atomic(path: &Path, bytes: &[u8]) {
    static N: AtomicU64 = AtomicU64::new(0);
    let Some(dir) = path.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!("{name}.{}.{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, path).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(tmp);
}

/// Just the version, read before the rest.
#[derive(Deserialize)]
struct Head {
    version: u32,
}

#[derive(Serialize, Deserialize)]
struct SavedFile {
    version: u32,
    drafts: Vec<SavedDraft>,
}

/// One kept draft: where it goes, what's typed, and when it was last touched (Unix seconds).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedDraft {
    key: SavedKey,
    text: String,
    updated_at: f64,
}

/// Which side of a diff a line is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Side {
    Old,
    New,
}

/// A `DraftKey` as it survives a restart. Line comments hold the diff line's index, which only
/// makes sense for the diff loaded then; they're saved as the file and the line's number on its
/// side instead, and put back on that line only when the loaded diff still has it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum SavedKey {
    Comment { item: String },
    Reply { item: String, thread: String },
    Summary { item: String },
    Context { item: String, file: String, line: i64 },
    Line { item: String, file: String, side: Side, line: i64 },
}

impl SavedKey {
    /// The key for a draft that doesn't hold a diff's line index.
    fn direct(&self) -> Option<DraftKey> {
        match self {
            SavedKey::Comment { item } => Some(DraftKey::Comment(item.clone())),
            SavedKey::Reply { item, thread } => Some(DraftKey::Reply(item.clone(), thread.clone())),
            SavedKey::Summary { item } => Some(DraftKey::Summary(item.clone())),
            SavedKey::Context { item, file, line } => Some(DraftKey::Context(item.clone(), file.clone(), *line)),
            SavedKey::Line { .. } => None,
        }
    }

    /// The saved key for an in-memory draft, when it doesn't need the loaded diff to work out.
    fn from_direct(key: &DraftKey) -> Option<SavedKey> {
        match key {
            DraftKey::Comment(item) => Some(SavedKey::Comment { item: item.clone() }),
            DraftKey::Reply(item, thread) => Some(SavedKey::Reply { item: item.clone(), thread: thread.clone() }),
            DraftKey::Summary(item) => Some(SavedKey::Summary { item: item.clone() }),
            DraftKey::Context(item, file, line) => Some(SavedKey::Context { item: item.clone(), file: file.clone(), line: *line }),
            DraftKey::Line(..) | DraftKey::Edit(..) | DraftKey::Revise(..) => None,
        }
    }
}

/// The diff line a `DraftKey::Line` points at: its file, side and number.
fn resolve_line(key: &DraftKey, store: &Store) -> Option<SavedKey> {
    let DraftKey::Line(item, file, index) = key else { return None };
    let files = store.diffs.get(item).and_then(Loadable::value)?;
    let saved = files.iter().find(|f| &f.id() == file)?;
    let line = saved.lines.get(*index)?;
    let (side, line) = match (line.new_number, line.old_number) {
        (Some(number), _) => (Side::New, number),
        (None, Some(number)) => (Side::Old, number),
        (None, None) => return None,
    };
    Some(SavedKey::Line { item: item.clone(), file: file.clone(), side, line })
}

/// Where the saved line is in `files`' diff, if the same line is still there.
fn find_line(files: &[FileDiff], file: &str, side: Side, number: i64) -> Option<usize> {
    let saved = files.iter().find(|f| f.id() == file)?;
    saved.lines.iter().position(|line| match side {
        Side::New => line.new_number == Some(number),
        Side::Old => line.new_number.is_none() && line.old_number == Some(number),
    })
}

/// Keeps the drafts within the limits: no whitespace-only, old or duplicate ones, at most
/// `MAX_DRAFT_BYTES` each, newest `MAX_DRAFTS` kept, oldest dropped first.
fn sanitize(drafts: &mut Vec<SavedDraft>, now: f64) {
    let mut kept: HashMap<SavedKey, SavedDraft> = HashMap::new();
    for mut draft in drafts.drain(..) {
        if draft.text.trim().is_empty() || now - draft.updated_at > MAX_AGE_SECS {
            continue;
        }
        draft.text = cap_text(&draft.text);
        if draft.text.trim().is_empty() {
            continue;
        }
        match kept.get(&draft.key) {
            Some(previous) if previous.updated_at >= draft.updated_at => {}
            _ => {
                kept.insert(draft.key.clone(), draft);
            }
        }
    }
    let mut list: Vec<SavedDraft> = kept.into_values().collect();
    list.sort_by(|a, b| a.updated_at.total_cmp(&b.updated_at).then_with(|| a.key.cmp(&b.key)));
    if list.len() > MAX_DRAFTS {
        let oldest = list.len() - MAX_DRAFTS;
        list.drain(..oldest);
    }
    *drafts = list;
}

/// `text`, cut to `MAX_DRAFT_BYTES` on a character boundary.
fn cap_text(text: &str) -> String {
    if text.len() <= MAX_DRAFT_BYTES {
        return text.to_string();
    }
    let mut end = MAX_DRAFT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// One draft's last seen text and when it last changed.
struct Tracked {
    text: String,
    updated_at: f64,
}

/// What one poll did: whether anything should be drawn again, and when to wake for a write.
struct Step {
    changed: bool,
    due: Option<f64>,
}

/// The drafts file, what was last seen in memory, and when to write it.
pub struct Saver {
    /// None in scenes, benchmarks and tests: nothing is read or written.
    disk: Option<Disk>,
    /// Each in-memory draft's text and when it last changed.
    tracked: HashMap<DraftKey, Tracked>,
    /// Saved keys for line drafts, remembered while their diff is unloaded.
    line_keys: HashMap<DraftKey, SavedKey>,
    /// Saved line drafts waiting for their diff to load so their line can be found.
    pending: Vec<SavedDraft>,
    /// Drafts whose boxes were open at the last poll.
    open: HashSet<DraftKey>,
    /// When the next debounced write is due, on the frame clock.
    due: Option<f64>,
    /// Whether what's in memory differs from what's on disk.
    dirty: bool,
}

impl Default for Saver {
    fn default() -> Saver {
        Saver { disk: None, tracked: HashMap::new(), line_keys: HashMap::new(), pending: Vec::new(), open: HashSet::new(), due: None, dirty: false }
    }
}

impl Saver {
    /// Opens the person's saved drafts at launch, putting what can be put back in `drafts`.
    pub fn open(drafts: &mut HashMap<DraftKey, TextEdit>) -> Saver {
        let disk = (LIVE.load(Ordering::Relaxed) && !cfg!(test)).then(Disk::standard);
        Saver::load(disk, drafts, wall_now())
    }

    fn load(disk: Option<Disk>, drafts: &mut HashMap<DraftKey, TextEdit>, now: f64) -> Saver {
        let mut saver = Saver { disk: disk.clone(), ..Default::default() };
        let Some(disk) = disk else { return saver };
        for draft in disk.read_at(now) {
            if draft.text.trim().is_empty() {
                continue;
            }
            match &draft.key {
                SavedKey::Line { .. } => saver.pending.push(draft),
                key => {
                    let Some(in_memory) = key.direct() else { continue };
                    drafts.entry(in_memory.clone()).or_insert_with(|| TextEdit::new(draft.text.clone()));
                    saver.tracked.entry(in_memory).or_insert(Tracked { text: draft.text, updated_at: draft.updated_at });
                }
            }
        }
        saver
    }

    /// Notice what changed since the last poll, resolve saved line drafts whose diff has loaded,
    /// and write once the text has settled, a box closed, or a draft left.
    fn step(&mut self, drafts: &mut HashMap<DraftKey, TextEdit>, store: &Store, open: HashSet<DraftKey>, clock: f64, wall: f64) -> Step {
        if self.disk.is_none() {
            return Step { changed: false, due: None };
        }
        let mut changed = false;
        let pending = std::mem::take(&mut self.pending);
        for draft in pending {
            let (item, file, side, line) = match &draft.key {
                SavedKey::Line { item, file, side, line } => (item.clone(), file.clone(), *side, *line),
                _ => {
                    self.pending.push(draft);
                    continue;
                }
            };
            let Some(files) = store.diffs.get(&item).and_then(Loadable::value) else {
                self.pending.push(draft);
                continue;
            };
            let Some(index) = find_line(files, &file, side, line) else {
                // The loaded diff no longer has that line: let the saved draft go.
                self.dirty = true;
                self.due = Some(clock);
                continue;
            };
            let key = DraftKey::Line(item, file, index);
            if !self.tracked.contains_key(&key) && !drafts.contains_key(&key) {
                drafts.insert(key.clone(), TextEdit::new(draft.text.clone()));
                self.tracked.insert(key.clone(), Tracked { text: draft.text, updated_at: draft.updated_at });
                changed = true;
            }
            self.line_keys.insert(key, draft.key);
        }
        let (touched, removed) = self.sync(drafts, store, wall);
        if removed {
            self.due = Some(clock);
        } else if touched {
            self.due = Some(clock + SETTLE);
        }
        let closed = self.open.iter().any(|key| !open.contains(key) && self.tracked.contains_key(key));
        self.open = open;
        if closed && self.dirty {
            self.due = Some(clock);
        }
        let mut due = self.due;
        if self.dirty && due.is_some_and(|at| at <= clock) {
            self.write(wall);
            due = None;
        }
        Step { changed, due }
    }

    /// Brings `tracked` in line with the drafts in memory: new and changed draft text (and when
    /// it changed), and drafts that left or are empty. True if any changed, and if any left.
    fn sync(&mut self, drafts: &HashMap<DraftKey, TextEdit>, store: &Store, wall: f64) -> (bool, bool) {
        let mut present = HashSet::new();
        let mut touched = false;
        for (key, edit) in drafts {
            if matches!(key, DraftKey::Edit(..) | DraftKey::Revise(..)) || edit.text.trim().is_empty() {
                continue;
            }
            present.insert(key.clone());
            if matches!(key, DraftKey::Line(..)) {
                if let Some(saved) = resolve_line(key, store) {
                    self.line_keys.insert(key.clone(), saved);
                }
            }
            match self.tracked.get_mut(key) {
                Some(seen) if seen.text == edit.text => {}
                Some(seen) => {
                    seen.text = edit.text.clone();
                    seen.updated_at = wall;
                    touched = true;
                }
                None => {
                    self.tracked.insert(key.clone(), Tracked { text: edit.text.clone(), updated_at: wall });
                    touched = true;
                }
            }
        }
        let gone: Vec<DraftKey> = self.tracked.keys().filter(|key| !present.contains(*key)).cloned().collect();
        for key in &gone {
            self.tracked.remove(key);
            self.line_keys.remove(key);
        }
        if touched || !gone.is_empty() {
            self.dirty = true;
        }
        (touched, !gone.is_empty())
    }

    /// Writes every draft kept now: pending line drafts unchanged, and those in memory.
    fn write(&mut self, wall: f64) {
        let mut out = self.pending.clone();
        for (key, tracked) in &self.tracked {
            let saved = SavedKey::from_direct(key).or_else(|| self.line_keys.get(key).cloned());
            let Some(key) = saved else { continue };
            out.push(SavedDraft { key, text: tracked.text.clone(), updated_at: tracked.updated_at });
        }
        if let Some(disk) = &self.disk {
            disk.write_at(&out, wall);
        }
        self.dirty = false;
        self.due = None;
    }

    /// Writes now, with everything typed since the last poll: when quitting.
    fn save_now(&mut self, drafts: &mut HashMap<DraftKey, TextEdit>, store: &Store, wall: f64) {
        if self.disk.is_none() {
            return;
        }
        self.sync(drafts, store, wall);
        self.write(wall);
        self.open.clear();
    }
}

fn wall_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// The boxes open on screen now, for noticing one closing.
fn open_boxes(app: &App) -> HashSet<DraftKey> {
    let mut open = HashSet::new();
    for entry in &app.replying {
        if let Some((id, thread)) = entry.split_once('|') {
            open.insert(DraftKey::Reply(id.to_string(), thread.to_string()));
        }
    }
    if let Some(key) = &app.line_comment {
        open.insert(key.clone());
    }
    if let Some(id) = &app.review_panel {
        open.insert(DraftKey::Summary(id.clone()));
    }
    open
}

/// Each poll: restores line drafts whose diff has just loaded, notices typed, removed and closed
/// drafts, and writes when they've settled. True when a saved draft was put back.
pub fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    if app.drafts_save.disk.is_none() {
        return false;
    }
    let open = open_boxes(app);
    let wall = wall_now();
    let App { drafts, drafts_save, store, .. } = app;
    let step = drafts_save.step(drafts, store, open, clock, wall);
    if let Some(due) = step.due {
        tx.wake_at_key(SETTLED, due);
    }
    step.changed
}

/// Writes every draft now: when the app quits.
pub fn save_now(app: &mut App) {
    if app.drafts_save.disk.is_none() {
        return;
    }
    let wall = wall_now();
    let App { drafts, drafts_save, store, .. } = app;
    drafts_save.save_now(drafts, store, wall);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own under the system's temporary one, gone afterwards.
    struct Temp {
        path: PathBuf,
    }

    impl Temp {
        fn new(name: &str) -> Temp {
            static N: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!("mrow-drafts-{}-{name}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Temp { path }
        }

        fn disk(&self) -> Disk {
            Disk::at(&self.path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn file(id: &str, diff: &str) -> FileDiff {
        FileDiff {
            old_path: id.into(),
            new_path: id.into(),
            diff: diff.into(),
            new_file: false,
            renamed_file: false,
            deleted_file: false,
            too_large: false,
            collapsed: false,
            generated_file: false,
            lines: Vec::new(),
            added: 0,
            removed: 0,
            digest: 0,
        }
        .prepared()
    }

    fn store_with(id: &str, diff: &str) -> Store {
        let mut store = Store::default();
        store.diffs.insert(id.into(), Loadable::Loaded(std::rc::Rc::new(vec![file("src/a.rs", diff)])));
        store
    }

    fn text_value(disk: &Disk, now: f64) -> Vec<(SavedKey, String)> {
        disk.read_at(now).into_iter().map(|d| (d.key, d.text)).collect()
    }

    #[test]
    fn a_draft_round_trips_through_save_and_load() {
        let temp = Temp::new("round-trip");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        drafts.insert(DraftKey::Comment("gitlab:a!1".into()), TextEdit::new("A new comment"));
        drafts.insert(DraftKey::Reply("gitlab:a!1".into(), "t1".into()), TextEdit::new("A reply"));
        drafts.insert(DraftKey::Summary("gitlab:a!1".into()), TextEdit::new("Looks good"));
        drafts.insert(DraftKey::Context("gitlab:a!1".into(), "src/a.rs→src/a.rs".into(), 42), TextEdit::new("On a context line"));
        let store = Store::default();
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        // Text changed: nothing written until a second has passed.
        saver.step(&mut drafts, &store, HashSet::new(), 0.0, now);
        assert!(text_value(&disk, now).is_empty(), "not on every keystroke");
        saver.step(&mut drafts, &store, HashSet::new(), 1.0, now + 1.0);
        assert_eq!(text_value(&disk, now + 1.0).len(), 4);

        let mut loaded = HashMap::new();
        let _restored = Saver::load(Some(disk), &mut loaded, now + 2.0);
        assert_eq!(loaded.len(), 4);
        for (key, draft) in &drafts {
            assert_eq!(loaded.get(key).map(|e| e.text.as_str()), Some(draft.text.as_str()), "{key:?}");
        }
        assert!(loaded.contains_key(&DraftKey::Comment("gitlab:a!1".into())));
        assert!(loaded.contains_key(&DraftKey::Context("gitlab:a!1".into(), "src/a.rs→src/a.rs".into(), 42)));
    }

    #[test]
    fn edit_drafts_are_not_saved() {
        let temp = Temp::new("edits");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        drafts.insert(DraftKey::Comment("gitlab:a!1".into()), TextEdit::new("Keep me"));
        drafts.insert(DraftKey::Edit("gitlab:a!1".into(), 7), TextEdit::new("An edit of a pending comment"));
        drafts.insert(DraftKey::Revise("gitlab:a!1".into(), "t1".into(), 8), TextEdit::new("An edit of a posted comment"));
        let store = Store::default();
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.step(&mut drafts, &store, HashSet::new(), 0.0, now);
        saver.step(&mut drafts, &store, HashSet::new(), 1.0, now + 1.0);
        let saved = text_value(&disk, now + 1.0);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].0, SavedKey::Comment { item: "gitlab:a!1".into() });
        assert_eq!(saved[0].1, "Keep me");
    }

    #[test]
    fn an_empty_draft_is_removed() {
        let temp = Temp::new("empty");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        drafts.insert(DraftKey::Comment("gitlab:a!1".into()), TextEdit::new("To be emptied"));
        let store = Store::default();
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.step(&mut drafts, &store, HashSet::new(), 0.0, now);
        saver.step(&mut drafts, &store, HashSet::new(), 1.0, now + 1.0);
        assert_eq!(text_value(&disk, now + 1.0).len(), 1);

        // Whitespace only counts as empty: the draft leaves the file on the next poll.
        drafts.insert(DraftKey::Comment("gitlab:a!1".into()), TextEdit::new("  \n\t "));
        saver.step(&mut drafts, &store, HashSet::new(), 2.0, now + 2.0);
        assert!(text_value(&disk, now + 2.0).is_empty(), "an empty draft isn't kept");
    }

    #[test]
    fn the_200_and_30_day_limits_hold() {
        let temp = Temp::new("limits");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let day = 24.0 * 3600.0;
        let make = |i: usize, at: f64| SavedDraft { key: SavedKey::Comment { item: format!("gitlab:a!{i}") }, text: format!("draft {i}"), updated_at: at };
        // A file written with 205 drafts, some older than 30 days: load applies both limits.
        let mut raw: Vec<SavedDraft> = (0..205).map(|i| make(i, now - (205 - i) as f64)).collect();
        raw.push(make(9_999, now - 31.0 * day));
        let saved = SavedFile { version: VERSION, drafts: raw };
        std::fs::write(disk.path(), serde_json::to_vec(&saved).unwrap()).unwrap();
        let loaded = disk.read_at(now);
        assert_eq!(loaded.len(), MAX_DRAFTS, "at most 200 drafts");
        assert!(loaded.iter().all(|d| d.key != (SavedKey::Comment { item: "gitlab:a!9999".into() })), "a draft older than 30 days is dropped");
        assert!(loaded.iter().all(|d| d.updated_at >= now - 30.0 * day));
        // The oldest of the 205 were the ones dropped, the newest kept.
        assert!(loaded.iter().any(|d| d.key == (SavedKey::Comment { item: "gitlab:a!204".into() })));
        assert!(loaded.iter().all(|d| d.key != (SavedKey::Comment { item: "gitlab:a!0".into() })));

        // An individually oversized draft is capped, not kept whole.
        let huge = SavedDraft { key: SavedKey::Comment { item: "gitlab:a!huge".into() }, text: "x".repeat(MAX_DRAFT_BYTES + 100), updated_at: now };
        disk.write_at(&[huge], now);
        let loaded = disk.read_at(now);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].text.len(), MAX_DRAFT_BYTES);

        // Loading into the app restores only what the limits allow.
        let mut drafts = HashMap::new();
        let _saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        assert_eq!(drafts.len(), 1);
        drafts.clear();
        let saved: Vec<SavedDraft> = (0..205).map(|i| make(i, now - (205 - i) as f64)).collect();
        disk.write_at(&saved, now);
        let _ = Saver::load(Some(disk), &mut drafts, now);
        assert_eq!(drafts.len(), MAX_DRAFTS);
    }

    #[test]
    fn a_corrupt_file_loads_as_no_drafts_and_does_not_crash() {
        let temp = Temp::new("corrupt");
        let disk = temp.disk();
        std::fs::write(disk.path(), b"{ not json at all").unwrap();
        assert!(disk.read_at(wall_now()).is_empty());
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        let saver = Saver::load(Some(disk), &mut drafts, wall_now());
        assert!(drafts.is_empty());
        assert!(saver.pending.is_empty() && saver.tracked.is_empty());

        // Some other version is ignored too, rather than read as this one's shape.
        let temp = Temp::new("other-version");
        let disk = temp.disk();
        let saved = SavedFile {
            version: VERSION + 1,
            drafts: vec![SavedDraft { key: SavedKey::Comment { item: "a".into() }, text: "x".into(), updated_at: wall_now() }],
        };
        std::fs::write(disk.path(), serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(disk.read_at(wall_now()).is_empty());
    }

    #[test]
    fn line_drafts_save_the_line_and_come_back_only_while_it_is_still_there() {
        let temp = Temp::new("lines");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let diff = "@@ -1,2 +1,2 @@\n a\n-b\n+c\n";
        let store = store_with("mr", diff);
        // `c` is the added line at index 3, new-side line 2.
        let key = DraftKey::Line("mr".into(), "src/a.rs→src/a.rs".into(), 3);
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        drafts.insert(key.clone(), TextEdit::new("On the added line"));
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.step(&mut drafts, &store, HashSet::new(), 0.0, now);
        saver.step(&mut drafts, &store, HashSet::new(), 1.0, now + 1.0);

        // The saved key holds the file path and line number, not the diff index.
        let saved = text_value(&disk, now + 1.0);
        assert_eq!(saved, vec![(SavedKey::Line { item: "mr".into(), file: "src/a.rs→src/a.rs".into(), side: Side::New, line: 2 }, "On the added line".into())]);

        // A fresh launch with the diff still having line 2 puts the draft back on it.
        let mut loaded = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut loaded, now + 2.0);
        assert!(loaded.is_empty(), "the index isn't known until the diff loads");
        saver.step(&mut loaded, &store, HashSet::new(), 0.0, now + 2.0);
        assert_eq!(loaded.get(&key).map(|e| e.text.as_str()), Some("On the added line"));

        // A diff that no longer has new-side line 2 drops the draft instead of putting it on
        // some other line.
        let mut changed = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut changed, now + 2.0);
        let store = store_with("mr", "@@ -1,1 +1,1 @@\n a\n");
        saver.step(&mut changed, &store, HashSet::new(), 0.0, now + 2.0);
        assert!(changed.is_empty());
        assert!(disk.read_at(now + 2.0).is_empty(), "and the stale draft leaves the file");
    }

    #[test]
    fn posted_and_cancelled_drafts_leave_the_file_on_the_next_write() {
        let temp = Temp::new("removed");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        drafts.insert(DraftKey::Comment("mr".into()), TextEdit::new("posted"));
        drafts.insert(DraftKey::Summary("mr".into()), TextEdit::new("summary"));
        let store = Store::default();
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.step(&mut drafts, &store, HashSet::new(), 0.0, now);
        saver.step(&mut drafts, &store, HashSet::new(), 1.0, now + 1.0);
        assert_eq!(disk.read_at(now + 1.0).len(), 2);

        // Posted (removed from the map) and cancelled: both leave as soon as a poll sees them
        // go, without waiting for the debounce.
        drafts.remove(&DraftKey::Comment("mr".into()));
        drafts.remove(&DraftKey::Summary("mr".into()));
        saver.step(&mut drafts, &store, HashSet::new(), 1.1, now + 1.1);
        assert!(disk.read_at(now + 1.1).is_empty());

        // Quitting writes what was typed since the last poll.
        drafts.insert(DraftKey::Comment("mr".into()), TextEdit::new("half typed"));
        saver.save_now(&mut drafts, &store, now + 1.2);
        assert_eq!(disk.read_at(now + 1.2).len(), 1);
    }

    #[test]
    fn closing_a_box_writes_before_the_second_is_up() {
        let temp = Temp::new("closed");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        let key = DraftKey::Reply("mr".into(), "t1".into());
        drafts.insert(key.clone(), TextEdit::new("a reply"));
        let store = Store::default();
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        // The reply box is open, then the person types.
        saver.step(&mut drafts, &store, HashSet::from([key.clone()]), 0.0, now);
        assert!(disk.read_at(now).is_empty());
        // The box closes a moment later: the draft is written without waiting a full second.
        saver.step(&mut drafts, &store, HashSet::new(), 0.2, now + 0.2);
        assert_eq!(disk.read_at(now + 0.2).len(), 1);
        // The draft stays in memory, as the box keeps it when reopened.
        assert_eq!(drafts.get(&key).map(|e| e.text.as_str()), Some("a reply"));
    }
}
