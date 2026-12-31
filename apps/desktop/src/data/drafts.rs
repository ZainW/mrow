use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{TextEdit, Tx, WakeKey};
use serde::{Deserialize, Serialize};

use crate::app::{App, DraftKey};
use crate::data::diff::DiffLine;
use crate::data::models::FileDiff;
use crate::data::store::{Loadable, Store};

pub const VERSION: u32 = 1;
pub const MAX_DRAFTS: usize = 200;
pub const MAX_DRAFT_BYTES: usize = 64 * 1024;
pub const MAX_AGE_SECS: f64 = 30.0 * 24.0 * 60.0 * 60.0;
const SETTLE: f64 = 1.0;
const SETTLED: WakeKey = WakeKey::new(0x6472_6166_7473_7665);

static LIVE: AtomicBool = AtomicBool::new(false);

pub fn set_live(live: bool) {
    LIVE.store(live, Ordering::Relaxed);
}

#[derive(Clone, Debug)]
pub struct Disk {
    dir: PathBuf,
}

impl Disk {
    pub fn standard() -> Disk {
        Disk::at(super::paths::config_dir())
    }

    pub fn at(dir: impl Into<PathBuf>) -> Disk {
        Disk { dir: dir.into() }
    }

    fn path(&self) -> PathBuf {
        self.dir.join("drafts.json")
    }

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

    fn write_at(&self, drafts: &[SavedDraft], now: f64) {
        let mut drafts = drafts.to_vec();
        sanitize(&mut drafts, now);
        let saved = SavedFile { version: VERSION, drafts };
        let Ok(bytes) = serde_json::to_vec_pretty(&saved) else { return };
        write_atomic(&self.path(), &bytes);
    }
}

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

#[derive(Deserialize)]
struct Head {
    version: u32,
}

#[derive(Serialize, Deserialize)]
struct SavedFile {
    version: u32,
    drafts: Vec<SavedDraft>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedDraft {
    key: SavedKey,
    text: String,
    updated_at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    head: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unplaced: bool,
}

impl SavedDraft {
    #[cfg(test)]
    fn plain(key: SavedKey, text: impl Into<String>, updated_at: f64) -> SavedDraft {
        SavedDraft { key, text: text.into(), updated_at, line_text: None, head: None, unplaced: false }
    }

    fn shown(&self) -> Option<Unplaced> {
        match &self.key {
            SavedKey::Line { file, line, .. } | SavedKey::Context { file, line, .. } => {
                Some(Unplaced { path: path_of(file).into(), line: *line, text: self.text.clone() })
            }
            _ => None,
        }
    }

    fn item(&self) -> &str {
        match &self.key {
            SavedKey::Comment { item } | SavedKey::Reply { item, .. } | SavedKey::Summary { item } => item,
            SavedKey::Context { item, .. } | SavedKey::Line { item, .. } => item,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Side {
    Old,
    New,
}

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
    fn direct(&self) -> Option<DraftKey> {
        match self {
            SavedKey::Comment { item } => Some(DraftKey::Comment(item.clone())),
            SavedKey::Reply { item, thread } => Some(DraftKey::Reply(item.clone(), thread.clone())),
            SavedKey::Summary { item } => Some(DraftKey::Summary(item.clone())),
            SavedKey::Context { .. } | SavedKey::Line { .. } => None,
        }
    }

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

#[derive(Clone, Debug, PartialEq)]
struct Mark {
    key: SavedKey,
    text: Option<String>,
    head: Option<String>,
    digest: Option<i64>,
}

fn head_of(store: &Store, item: &str) -> Option<String> {
    store.diff_refs.get(item).map(|refs| refs.head_sha.clone())
}

fn side_of(line: &DiffLine) -> Option<(Side, i64)> {
    match (line.new_number, line.old_number) {
        (Some(number), _) => Some((Side::New, number)),
        (None, Some(number)) => Some((Side::Old, number)),
        (None, None) => None,
    }
}

fn mark_line(key: &DraftKey, store: &Store) -> Option<Mark> {
    let DraftKey::Line(item, file, index) = key else { return None };
    let files = store.diffs.get(item).and_then(Loadable::value)?;
    let found = files.iter().find(|f| &f.id() == file)?;
    let line = found.lines.get(*index)?;
    let (side, number) = side_of(line)?;
    let key = SavedKey::Line { item: item.clone(), file: file.clone(), side, line: number };
    Some(Mark { key, text: Some(line.text.clone()), head: head_of(store, item), digest: Some(found.digest) })
}

fn mark_context(key: &DraftKey, store: &Store) -> Option<Mark> {
    let saved = SavedKey::from_direct(key).filter(|_| matches!(key, DraftKey::Context(..)))?;
    Some(Mark { key: saved, text: None, head: head_of(store, key.item()), digest: None })
}

fn find_line(files: &[FileDiff], file: &str, side: Side, number: i64, text: Option<&str>, same_head: bool) -> Option<usize> {
    let saved = files.iter().find(|f| f.id() == file)?;
    let on_side = |line: &DiffLine| side_of(line).filter(|(on, _)| *on == side).map(|(_, number)| number);
    let at = saved.lines.iter().position(|line| on_side(line) == Some(number));
    let Some(text) = text else { return at.filter(|_| same_head) };
    if let Some(index) = at.filter(|&index| saved.lines[index].text == text) {
        return Some(index);
    }
    let mut same = saved.lines.iter().enumerate().filter(|(_, line)| on_side(line).is_some() && line.text == text).map(|(index, _)| index);
    match (same.next(), same.next()) {
        (Some(index), None) => Some(index),
        _ => None,
    }
}

#[derive(Clone)]
enum Place {
    NotKnownYet,
    Gone,
    On(DraftKey),
}

fn place(draft: &SavedDraft, store: &Store) -> Place {
    let Some(files) = store.diffs.get(draft.item()).and_then(Loadable::value) else { return Place::NotKnownYet };
    let head = head_of(store, draft.item());
    let same_head = draft.head.is_some() && draft.head == head;
    match &draft.key {
        SavedKey::Line { item, file, side, line } => find_line(files, file, *side, *line, draft.line_text.as_deref(), same_head)
            .map_or(Place::Gone, |index| Place::On(DraftKey::Line(item.clone(), file.clone(), index))),
        SavedKey::Context { .. } if head.is_none() => Place::NotKnownYet,
        SavedKey::Context { item, file, line } if same_head => Place::On(DraftKey::Context(item.clone(), file.clone(), *line)),
        SavedKey::Context { .. } => Place::Gone,
        _ => Place::NotKnownYet,
    }
}

fn shared(ends: impl Iterator<Item = DraftKey>) -> HashSet<DraftKey> {
    let mut seen = HashSet::new();
    let mut twice = HashSet::new();
    for end in ends {
        if !seen.insert(end.clone()) {
            twice.insert(end);
        }
    }
    twice
}

fn sanitize(drafts: &mut Vec<SavedDraft>, now: f64) {
    let mut kept: HashMap<(SavedKey, Option<String>), SavedDraft> = HashMap::new();
    for mut draft in drafts.drain(..) {
        if draft.text.trim().is_empty() || now - draft.updated_at > MAX_AGE_SECS {
            continue;
        }
        draft.text = cap_text(&draft.text);
        if draft.text.trim().is_empty() {
            continue;
        }
        let same = (draft.key.clone(), draft.unplaced.then(|| draft.text.clone()));
        match kept.get(&same) {
            Some(previous) if previous.updated_at >= draft.updated_at => {}
            _ => {
                kept.insert(same, draft);
            }
        }
    }
    let mut list: Vec<SavedDraft> = kept.into_values().collect();
    list.sort_by(|a, b| a.updated_at.total_cmp(&b.updated_at).then_with(|| a.key.cmp(&b.key)).then_with(|| a.text.cmp(&b.text)));
    if list.len() > MAX_DRAFTS {
        let oldest = list.len() - MAX_DRAFTS;
        list.drain(..oldest);
    }
    *drafts = list;
}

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

struct Tracked {
    text: String,
    updated_at: f64,
}

struct Step {
    changed: bool,
    due: Option<f64>,
    moved: Vec<(DraftKey, Option<DraftKey>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unplaced {
    pub path: String,
    pub line: i64,
    pub text: String,
}

fn path_of(file: &str) -> &str {
    match file.split_once('→') {
        Some((old, "")) => old,
        Some((_, new)) => new,
        None => file,
    }
}

pub struct Saver {
    disk: Option<Disk>,
    tracked: HashMap<DraftKey, Tracked>,
    marks: HashMap<DraftKey, Mark>,
    pending: Vec<SavedDraft>,
    unplaced: Vec<SavedDraft>,
    open: HashSet<DraftKey>,
    due: Option<f64>,
    dirty: bool,
}

impl Default for Saver {
    fn default() -> Saver {
        Saver {
            disk: None,
            tracked: HashMap::new(),
            marks: HashMap::new(),
            pending: Vec::new(),
            unplaced: Vec::new(),
            open: HashSet::new(),
            due: None,
            dirty: false,
        }
    }
}

impl Saver {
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
            match draft.key.direct() {
                _ if draft.unplaced => saver.unplaced.push(draft),
                None => saver.pending.push(draft),
                Some(in_memory) => {
                    drafts.entry(in_memory.clone()).or_insert_with(|| TextEdit::new(draft.text.clone()));
                    saver.tracked.entry(in_memory).or_insert(Tracked { text: draft.text, updated_at: draft.updated_at });
                }
            }
        }
        saver
    }

    pub fn unplaced(&self, item: &str) -> Vec<Unplaced> {
        self.unplaced.iter().filter(|draft| draft.item() == item).filter_map(SavedDraft::shown).collect()
    }

    pub fn discard_unplaced(&mut self, item: &str, gone: &Unplaced) {
        let Some(at) = self.unplaced.iter().position(|draft| draft.item() == item && draft.shown().as_ref() == Some(gone)) else { return };
        self.unplaced.remove(at);
        self.dirty = true;
        self.due = Some(f64::MIN);
    }

    pub fn set_unplaced(&mut self, item: &str, path: &str, line: i64, text: &str) {
        let key = SavedKey::Line { item: item.into(), file: format!("{path}→{path}"), side: Side::New, line };
        self.unplaced.push(SavedDraft { key, text: text.into(), updated_at: wall_now(), line_text: None, head: None, unplaced: true });
    }

    fn unplace(&mut self, mut draft: SavedDraft) {
        draft.unplaced = true;
        self.unplaced.push(draft);
        self.dirty = true;
    }

    fn restore(&mut self, draft: SavedDraft, to: Option<DraftKey>, shared: bool, drafts: &mut HashMap<DraftKey, TextEdit>, store: &Store) {
        let Some(key) = to.filter(|key| !shared && !self.tracked.contains_key(key) && !drafts.contains_key(key)) else {
            return self.unplace(draft);
        };
        let mark = mark_line(&key, store).or_else(|| mark_context(&key, store));
        self.marks.extend(mark.map(|mark| (key.clone(), mark)));
        drafts.insert(key.clone(), TextEdit::new(draft.text.clone()));
        self.tracked.insert(key, Tracked { text: draft.text, updated_at: draft.updated_at });
    }

    fn follow(&mut self, drafts: &mut HashMap<DraftKey, TextEdit>, store: &Store, busy: &HashSet<DraftKey>, wall: f64) -> Vec<(DraftKey, Option<DraftKey>)> {
        let mut leaving: Vec<(DraftKey, Option<DraftKey>)> = Vec::new();
        let on_lines: Vec<DraftKey> =
            drafts.keys().filter(|key| matches!(key, DraftKey::Line(..) | DraftKey::Context(..)) && !busy.contains(*key)).cloned().collect();
        for key in on_lines {
            let Some(files) = store.diffs.get(key.item()).and_then(Loadable::value) else { continue };
            let head = head_of(store, key.item());
            let Some(mark) = self.marks.get(&key) else {
                self.marks
                    .extend(mark_line(&key, store).or_else(|| mark_context(&key, store).filter(|mark| mark.head.is_some())).map(|mark| (key.clone(), mark)));
                continue;
            };
            let to = match (&key, &mark.key) {
                (DraftKey::Line(item, file, index), SavedKey::Line { side, line, .. }) => {
                    let digest = files.iter().find(|f| &f.id() == file).map(|f| f.digest);
                    if digest.is_some() && digest == mark.digest {
                        continue;
                    }
                    let same_head = mark.head.is_some() && mark.head == head;
                    let found = find_line(files, file, *side, *line, mark.text.as_deref(), same_head);
                    if found == Some(*index) {
                        self.marks.extend(mark_line(&key, store).map(|mark| (key.clone(), mark)));
                        continue;
                    }
                    found.map(|index| DraftKey::Line(item.clone(), file.clone(), index))
                }
                (DraftKey::Context(..), _) if head.is_none() || mark.head == head => continue,
                _ => None,
            };
            leaving.push((key, to));
        }
        let going: HashSet<DraftKey> = leaving.iter().map(|(from, _)| from.clone()).collect();
        let twice = shared(leaving.iter().filter_map(|(_, to)| to.clone()));
        let free = |to: &DraftKey| !twice.contains(to) && (going.contains(to) || !drafts.contains_key(to));
        let mut lifted = Vec::new();
        for (from, to) in leaving {
            let to = to.filter(|to| free(to));
            lifted.push((to, self.marks.remove(&from), self.tracked.remove(&from), from));
        }
        let lifted: Vec<_> = lifted.into_iter().filter_map(|(to, mark, tracked, from)| Some((to, mark, tracked, drafts.remove(&from)?, from))).collect();
        let mut moved = Vec::new();
        let mut unplaced = Vec::new();
        for (to, mark, tracked, edit, from) in lifted {
            match &to {
                Some(to) => {
                    self.marks.extend(mark_line(to, store).map(|mark| (to.clone(), mark)));
                    self.tracked.extend(tracked.map(|tracked| (to.clone(), tracked)));
                    drafts.insert(to.clone(), edit);
                }
                None => {
                    if let Some(mark) = mark.filter(|_| !edit.text.trim().is_empty()) {
                        let updated_at = tracked.map_or(wall, |tracked| tracked.updated_at);
                        unplaced.push(SavedDraft { key: mark.key, text: edit.text.clone(), updated_at, line_text: mark.text, head: mark.head, unplaced: true });
                    }
                }
            }
            moved.push((from, to));
            self.dirty = true;
        }
        unplaced.sort_by(|a, b| a.updated_at.total_cmp(&b.updated_at).then_with(|| a.key.cmp(&b.key)).then_with(|| a.text.cmp(&b.text)));
        unplaced.into_iter().for_each(|draft| self.unplace(draft));
        moved
    }

    fn step(
        &mut self,
        drafts: &mut HashMap<DraftKey, TextEdit>,
        store: &Store,
        open: HashSet<DraftKey>,
        busy: &HashSet<DraftKey>,
        clock: f64,
        wall: f64,
    ) -> Step {
        if self.disk.is_none() {
            return Step { changed: false, due: None, moved: Vec::new() };
        }
        let mut changed = false;
        let unplaced = self.unplaced.len();
        let moved = self.follow(drafts, store, busy, wall);
        let pending: Vec<(Place, SavedDraft)> = std::mem::take(&mut self.pending).into_iter().map(|draft| (place(&draft, store), draft)).collect();
        let twice = shared(pending.iter().filter_map(|(place, _)| if let Place::On(key) = place { Some(key.clone()) } else { None }));
        for (place, draft) in pending {
            let to = match place {
                Place::NotKnownYet => {
                    self.pending.push(draft);
                    continue;
                }
                Place::Gone => None,
                Place::On(key) => Some(key),
            };
            let together = to.as_ref().is_some_and(|to| twice.contains(to));
            self.restore(draft, to, together, drafts, store);
            changed = true;
        }
        changed |= !moved.is_empty();
        if self.unplaced.len() != unplaced {
            self.due = Some(clock);
        }
        let (touched, removed) = self.sync(drafts, wall);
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
        Step { changed, due, moved }
    }

    fn sync(&mut self, drafts: &HashMap<DraftKey, TextEdit>, wall: f64) -> (bool, bool) {
        let mut present = HashSet::new();
        let mut touched = false;
        for (key, edit) in drafts {
            if matches!(key, DraftKey::Edit(..) | DraftKey::Revise(..)) || edit.text.trim().is_empty() {
                continue;
            }
            present.insert(key.clone());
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
        }
        self.marks.retain(|key, _| drafts.contains_key(key));
        if touched || !gone.is_empty() {
            self.dirty = true;
        }
        (touched, !gone.is_empty())
    }

    fn write(&mut self, wall: f64) {
        let mut out = self.pending.clone();
        out.extend(self.unplaced.iter().cloned());
        for (key, tracked) in &self.tracked {
            let mark = self.marks.get(key);
            let Some(saved) = mark.map(|mark| mark.key.clone()).or_else(|| SavedKey::from_direct(key)) else { continue };
            let (line_text, head) = mark.map_or((None, None), |mark| (mark.text.clone(), mark.head.clone()));
            out.push(SavedDraft { key: saved, text: tracked.text.clone(), updated_at: tracked.updated_at, line_text, head, unplaced: false });
        }
        if let Some(disk) = &self.disk {
            disk.write_at(&out, wall);
        }
        self.dirty = false;
        self.due = None;
    }

    fn save_now(&mut self, drafts: &mut HashMap<DraftKey, TextEdit>, store: &Store, wall: f64) {
        if self.disk.is_none() {
            return;
        }
        self.follow(drafts, store, &HashSet::new(), wall);
        self.sync(drafts, wall);
        self.write(wall);
        self.open.clear();
    }
}

fn wall_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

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

pub fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    if app.drafts_save.disk.is_none() {
        return false;
    }
    let open = open_boxes(app);
    let busy: HashSet<DraftKey> = app.posting.values().cloned().collect();
    let wall = wall_now();
    let App { drafts, drafts_save, store, .. } = app;
    let step = drafts_save.step(drafts, store, open, &busy, clock, wall);
    if let Some(due) = step.due {
        tx.wake_at_key(SETTLED, due);
    }
    if let Some((_, to)) = step.moved.iter().find(|(from, _)| app.line_comment.as_ref() == Some(from)) {
        app.line_comment = to.clone();
    }
    for (from, _) in &step.moved {
        app.line_range.forget(from);
    }
    step.changed
}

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
            missing: false,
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

    fn at_head(mut store: Store, id: &str, head: &str) -> Store {
        let refs = crate::data::models::DiffRefs { base_sha: "base".into(), start_sha: "base".into(), head_sha: head.into() };
        store.diff_refs.insert(id.into(), refs);
        store
    }

    fn on_lines(drafts: &HashMap<DraftKey, TextEdit>) -> Vec<(usize, String)> {
        let mut found: Vec<(usize, String)> =
            drafts.iter().filter_map(|(key, edit)| if let DraftKey::Line(_, _, index) = key { Some((*index, edit.text.clone())) } else { None }).collect();
        found.sort();
        found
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
        let store = at_head(store_with("gitlab:a!1", "@@ -1,2 +1,2 @@\n a\n-b\n+c\n"), "gitlab:a!1", "head-a");
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.0, now);
        assert!(text_value(&disk, now).is_empty(), "not on every keystroke");
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 1.0, now + 1.0);
        assert_eq!(text_value(&disk, now + 1.0).len(), 4);

        let mut loaded = HashMap::new();
        let mut restored = Saver::load(Some(disk), &mut loaded, now + 2.0);
        assert_eq!(loaded.len(), 3, "the one on a line waits for its diff");
        restored.step(&mut loaded, &store, HashSet::new(), &HashSet::new(), 0.0, now + 2.0);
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
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.0, now);
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 1.0, now + 1.0);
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
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.0, now);
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 1.0, now + 1.0);
        assert_eq!(text_value(&disk, now + 1.0).len(), 1);

        drafts.insert(DraftKey::Comment("gitlab:a!1".into()), TextEdit::new("  \n\t "));
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 2.0, now + 2.0);
        assert!(text_value(&disk, now + 2.0).is_empty(), "an empty draft isn't kept");
    }

    #[test]
    fn the_200_and_30_day_limits_hold() {
        let temp = Temp::new("limits");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let day = 24.0 * 3600.0;
        let make = |i: usize, at: f64| SavedDraft::plain(SavedKey::Comment { item: format!("gitlab:a!{i}") }, format!("draft {i}"), at);
        let mut raw: Vec<SavedDraft> = (0..205).map(|i| make(i, now - (205 - i) as f64)).collect();
        raw.push(make(9_999, now - 31.0 * day));
        let saved = SavedFile { version: VERSION, drafts: raw };
        std::fs::write(disk.path(), serde_json::to_vec(&saved).unwrap()).unwrap();
        let loaded = disk.read_at(now);
        assert_eq!(loaded.len(), MAX_DRAFTS, "at most 200 drafts");
        assert!(loaded.iter().all(|d| d.key != (SavedKey::Comment { item: "gitlab:a!9999".into() })), "a draft older than 30 days is dropped");
        assert!(loaded.iter().all(|d| d.updated_at >= now - 30.0 * day));
        assert!(loaded.iter().any(|d| d.key == (SavedKey::Comment { item: "gitlab:a!204".into() })));
        assert!(loaded.iter().all(|d| d.key != (SavedKey::Comment { item: "gitlab:a!0".into() })));

        let huge = SavedDraft::plain(SavedKey::Comment { item: "gitlab:a!huge".into() }, "x".repeat(MAX_DRAFT_BYTES + 100), now);
        disk.write_at(&[huge], now);
        let loaded = disk.read_at(now);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].text.len(), MAX_DRAFT_BYTES);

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

        let temp = Temp::new("other-version");
        let disk = temp.disk();
        let saved = SavedFile { version: VERSION + 1, drafts: vec![SavedDraft::plain(SavedKey::Comment { item: "a".into() }, "x", wall_now())] };
        std::fs::write(disk.path(), serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(disk.read_at(wall_now()).is_empty());
    }

    #[test]
    fn line_drafts_save_the_line_and_what_it_said_and_come_back_on_it() {
        let temp = Temp::new("lines");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let diff = "@@ -1,2 +1,2 @@\n a\n-b\n+c\n";
        let store = store_with("mr", diff);
        let key = DraftKey::Line("mr".into(), "src/a.rs→src/a.rs".into(), 3);
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        drafts.insert(key.clone(), TextEdit::new("On the added line"));
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.0, now);
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 1.0, now + 1.0);

        let saved = disk.read_at(now + 1.0);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].key, SavedKey::Line { item: "mr".into(), file: "src/a.rs→src/a.rs".into(), side: Side::New, line: 2 });
        assert_eq!((saved[0].text.as_str(), saved[0].line_text.as_deref(), saved[0].unplaced), ("On the added line", Some("c"), false));

        let mut loaded = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut loaded, now + 2.0);
        assert!(loaded.is_empty(), "the index isn't known until the diff loads");
        saver.step(&mut loaded, &store, HashSet::new(), &HashSet::new(), 0.0, now + 2.0);
        assert_eq!(loaded.get(&key).map(|e| e.text.as_str()), Some("On the added line"));
    }

    fn saved_on_c(disk: &Disk, now: f64) -> DraftKey {
        let store = store_with("mr", "@@ -1,2 +1,2 @@\n a\n-b\n+c\n");
        let key = DraftKey::Line("mr".into(), "src/a.rs→src/a.rs".into(), 3);
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        drafts.insert(key.clone(), TextEdit::new("Why c and not b?"));
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.save_now(&mut drafts, &store, now);
        key
    }

    fn kept_texts(disk: &Disk, now: f64) -> Vec<String> {
        disk.read_at(now).into_iter().map(|d| d.text).collect()
    }

    #[test]
    fn a_saved_line_draft_never_comes_back_on_other_code_that_took_its_number() {
        let temp = Temp::new("renumbered");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        saved_on_c(&disk, now);
        let store = store_with("mr", "@@ -1,2 +1,2 @@\n a\n-b\n+something_else()\n");
        let mut loaded = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut loaded, now + 2.0);
        saver.step(&mut loaded, &store, HashSet::new(), &HashSet::new(), 0.0, now + 2.0);
        assert!(loaded.keys().all(|key| !matches!(key, DraftKey::Line(..))), "it sits under no line: {:?}", loaded.keys().collect::<Vec<_>>());
        assert_eq!(kept_texts(&disk, now + 2.0), ["Why c and not b?"], "and what was written is still kept");
        assert_eq!(saver.unplaced("mr"), [Unplaced { path: "src/a.rs".into(), line: 2, text: "Why c and not b?".into() }]);
        assert!(saver.unplaced("another").is_empty());
        let mut again = HashMap::new();
        let mut next = Saver::load(Some(disk.clone()), &mut again, now + 3.0);
        next.step(&mut again, &store_with("mr", "@@ -1,2 +1,2 @@\n a\n-b\n+c\n"), HashSet::new(), &HashSet::new(), 0.0, now + 3.0);
        assert!(again.is_empty() && next.unplaced("mr").len() == 1);
        let shown = next.unplaced("mr").remove(0);
        next.discard_unplaced("mr", &shown);
        next.step(&mut again, &store, HashSet::new(), &HashSet::new(), 0.1, now + 3.1);
        assert!(next.unplaced("mr").is_empty() && kept_texts(&disk, now + 3.1).is_empty());
    }

    #[test]
    fn a_saved_line_draft_follows_its_line_when_only_one_line_says_the_same() {
        let temp = Temp::new("moved");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        saved_on_c(&disk, now);
        let store = store_with("mr", "@@ -1,2 +1,4 @@\n a\n-b\n+one()\n+two()\n+c\n");
        let mut loaded = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut loaded, now + 2.0);
        saver.step(&mut loaded, &store, HashSet::new(), &HashSet::new(), 0.0, now + 2.0);
        assert_eq!(on_lines(&loaded), [(5, "Why c and not b?".to_string())], "on the line that reads c, now new-side line 4");
        assert!(saver.unplaced("mr").is_empty());
        saver.save_now(&mut loaded, &store, now + 3.0);
        assert_eq!(disk.read_at(now + 3.0)[0].key, SavedKey::Line { item: "mr".into(), file: "src/a.rs→src/a.rs".into(), side: Side::New, line: 4 });

        let temp = Temp::new("twice");
        let disk = temp.disk();
        saved_on_c(&disk, now);
        let store = store_with("mr", "@@ -1,2 +1,4 @@\n a\n-b\n+one()\n+c\n+c\n");
        let mut loaded = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut loaded, now + 2.0);
        saver.step(&mut loaded, &store, HashSet::new(), &HashSet::new(), 0.0, now + 2.0);
        assert!(loaded.is_empty(), "neither c is known to be the one");
        assert_eq!(saver.unplaced("mr").len(), 1);
    }

    #[test]
    fn a_line_is_only_found_on_its_own_side() {
        let files = [file("src/a.rs", "@@ -1,3 +1,3 @@\n a\n-gone()\n+kept()\n-kept()\n+other()\n")];
        let id = files[0].id();
        assert_eq!(find_line(&files, &id, Side::Old, 3, Some("kept()"), false), Some(4));
        assert_eq!(find_line(&files, &id, Side::New, 9, Some("kept()"), false), Some(3), "moved, and the only one on its side");
        assert_eq!(find_line(&files, &id, Side::Old, 2, Some("was_here()"), true), None, "another line has its number");
        assert_eq!(find_line(&files, "src/b.rs→src/b.rs", Side::New, 2, Some("kept()"), true), None, "the file isn't in the diff");
    }

    #[test]
    fn a_draft_saved_without_its_lines_text_still_loads_and_is_only_placed_at_the_same_head() {
        let now = 1_800_000_000.0;
        let line = r#"{ "key": { "kind": "line", "item": "mr", "file": "src/a.rs→src/a.rs", "side": "new", "line": 2 }, "text": "From before", "updatedAt": 1800000000.0 }"#;
        let old = format!(r#"{{ "version": 1, "drafts": [{line}] }}"#);
        let with_head = old.replace(r#""text": "From before""#, r#""text": "From before", "head": "head-a""#);
        let diff = "@@ -1,2 +1,2 @@\n a\n-b\n+c\n";
        let temp = Temp::new("old-file");
        let disk = temp.disk();
        std::fs::write(disk.path(), &old).unwrap();
        let mut loaded = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut loaded, now + 1.0);
        saver.step(&mut loaded, &at_head(store_with("mr", diff), "mr", "head-a"), HashSet::new(), &HashSet::new(), 0.0, now + 1.0);
        assert!(loaded.is_empty());
        assert_eq!(saver.unplaced("mr"), [Unplaced { path: "src/a.rs".into(), line: 2, text: "From before".into() }]);
        let temp = Temp::new("old-file-same-head");
        let disk = temp.disk();
        std::fs::write(disk.path(), &with_head).unwrap();
        let mut loaded = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut loaded, now + 1.0);
        saver.step(&mut loaded, &at_head(store_with("mr", diff), "mr", "head-a"), HashSet::new(), &HashSet::new(), 0.0, now + 1.0);
        assert_eq!(on_lines(&loaded), [(3, "From before".to_string())]);
        let temp = Temp::new("old-file-new-head");
        let disk = temp.disk();
        std::fs::write(disk.path(), &with_head).unwrap();
        let mut loaded = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut loaded, now + 1.0);
        saver.step(&mut loaded, &at_head(store_with("mr", diff), "mr", "head-b"), HashSet::new(), &HashSet::new(), 0.0, now + 1.0);
        assert!(loaded.is_empty() && saver.unplaced("mr").len() == 1);
    }

    #[test]
    fn a_draft_on_a_line_outside_the_diff_stands_only_while_the_head_does() {
        let temp = Temp::new("context");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let diff = "@@ -1,2 +1,2 @@\n a\n-b\n+c\n";
        let key = DraftKey::Context("mr".into(), "src/a.rs→src/a.rs".into(), 42);
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        drafts.insert(key.clone(), TextEdit::new("Does this still hold?"));
        let mut store = at_head(store_with("mr", diff), "mr", "head-a");
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.save_now(&mut drafts, &store, now);
        assert_eq!(disk.read_at(now)[0].head.as_deref(), Some("head-a"));
        let mut loaded = HashMap::new();
        let mut next = Saver::load(Some(disk.clone()), &mut loaded, now + 1.0);
        assert!(loaded.is_empty(), "it waits for the changes, which say the head");
        next.step(&mut loaded, &store, HashSet::new(), &HashSet::new(), 0.0, now + 1.0);
        assert_eq!(loaded.get(&key).map(|e| e.text.as_str()), Some("Does this still hold?"));
        store = at_head(store, "mr", "head-b");
        let step = next.step(&mut loaded, &store, HashSet::new(), &HashSet::new(), 0.1, now + 1.1);
        assert!(loaded.is_empty());
        assert_eq!(step.moved, [(key, None)], "its box closes with it");
        assert_eq!(next.unplaced("mr"), [Unplaced { path: "src/a.rs".into(), line: 42, text: "Does this still hold?".into() }]);
        assert_eq!(kept_texts(&disk, now + 1.1), ["Does this still hold?"]);
    }

    #[test]
    fn unplaced_drafts_keep_to_the_limits_and_never_stand_in_for_each_other() {
        let now = 1_800_000_000.0;
        let on_line = |text: &str, at: f64| SavedDraft {
            key: SavedKey::Line { item: "mr".into(), file: "src/a.rs→src/a.rs".into(), side: Side::New, line: 2 },
            text: text.into(),
            updated_at: at,
            line_text: Some("c".into()),
            head: Some("head-a".into()),
            unplaced: true,
        };
        let mut drafts = vec![on_line("first", now - 5.0), on_line("second", now - 4.0), on_line("first", now - 3.0)];
        drafts.push(SavedDraft { unplaced: false, ..on_line("placed", now - 2.0) });
        drafts.push(on_line("old", now - 31.0 * 24.0 * 3600.0));
        drafts.push(on_line(&"x".repeat(MAX_DRAFT_BYTES + 10), now - 1.0));
        sanitize(&mut drafts, now);
        let texts: Vec<&str> = drafts.iter().map(|d| if d.text.len() > 20 { "long" } else { d.text.as_str() }).collect();
        assert_eq!(texts, ["second", "first", "placed", "long"], "the same words twice are once; thirty days still ends one");
        assert!(drafts.iter().all(|d| d.text.len() <= MAX_DRAFT_BYTES));
    }

    #[test]
    fn a_saved_line_draft_whose_line_is_gone_is_kept() {
        let temp = Temp::new("gone");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        saved_on_c(&disk, now);
        let store = store_with("mr", "@@ -1,1 +1,1 @@\n a\n");
        let mut loaded = HashMap::new();
        let mut saver = Saver::load(Some(disk.clone()), &mut loaded, now + 2.0);
        saver.step(&mut loaded, &store, HashSet::new(), &HashSet::new(), 0.0, now + 2.0);
        assert!(loaded.is_empty());
        assert_eq!(kept_texts(&disk, now + 2.0), ["Why c and not b?"], "its words are still in the file");
    }

    #[test]
    fn a_draft_being_written_stays_with_its_line_when_the_changes_are_read_again() {
        let temp = Temp::new("reloaded");
        let disk = temp.disk();
        let now = 1_800_000_000.0;
        let mut store = store_with("mr", "@@ -1,2 +1,2 @@\n a\n-b\n+c\n");
        let key = DraftKey::Line("mr".into(), "src/a.rs→src/a.rs".into(), 3);
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::new();
        drafts.insert(key.clone(), TextEdit::new("Why c and not b?"));
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.0, now);
        store.diffs.insert("mr".into(), Loadable::Loaded(std::rc::Rc::new(vec![file("src/a.rs", "@@ -1,2 +1,3 @@\n a\n-b\n+new_line()\n+c\n")])));
        let step = saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.1, now + 0.1);
        let lines: Vec<usize> = drafts.keys().filter_map(|key| if let DraftKey::Line(_, _, index) = key { Some(*index) } else { None }).collect();
        assert_eq!(lines, [4], "it followed its line");
        let there = DraftKey::Line("mr".into(), "src/a.rs→src/a.rs".into(), 4);
        assert_eq!(step.moved, [(key, Some(there.clone()))], "and its box goes with it");
        store.diffs.insert("mr".into(), Loadable::Loaded(std::rc::Rc::new(vec![file("src/a.rs", "@@ -1,2 +1,3 @@\n a\n-b\n+new_line()\n+d\n")])));
        let step = saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.2, now + 0.2);
        assert!(drafts.is_empty());
        assert_eq!(step.moved, [(there.clone(), None)]);
        assert_eq!(saver.unplaced("mr"), [Unplaced { path: "src/a.rs".into(), line: 3, text: "Why c and not b?".into() }]);
        assert_eq!(kept_texts(&disk, now + 0.2), ["Why c and not b?"], "written at once, as unplaced");
        assert!(disk.read_at(now + 0.2)[0].unplaced);
        let mut sending: HashMap<DraftKey, TextEdit> = HashMap::from([(there.clone(), TextEdit::new("Sent"))]);
        store.diffs.insert("mr".into(), Loadable::Loaded(std::rc::Rc::new(vec![file("src/a.rs", "@@ -1,2 +1,3 @@\n a\n-b\n+new_line()\n+c\n")])));
        let mut saver = Saver::load(Some(temp.disk()), &mut sending, now);
        saver.step(&mut sending, &store, HashSet::new(), &HashSet::new(), 0.0, now);
        store.diffs.insert("mr".into(), Loadable::Loaded(std::rc::Rc::new(vec![file("src/a.rs", "@@ -1,2 +1,2 @@\n a\n-b\n+zzz\n")])));
        let step = saver.step(&mut sending, &store, HashSet::new(), &HashSet::from([there.clone()]), 0.1, now + 0.1);
        assert!(step.moved.is_empty() && sending.contains_key(&there));
    }

    fn reload(store: &mut Store, diff: &str) {
        store.diffs.insert("mr".into(), Loadable::Loaded(std::rc::Rc::new(vec![file("src/a.rs", diff)])));
    }

    fn line(index: usize) -> DraftKey {
        DraftKey::Line("mr".into(), "src/a.rs→src/a.rs".into(), index)
    }

    const ROUNDS: usize = 200;

    #[test]
    fn drafts_on_neighbouring_lines_each_follow_their_own_line() {
        let now = 1_800_000_000.0;
        for round in 0..ROUNDS {
            let temp = Temp::new("neighbours");
            let mut store = store_with("mr", "@@ -1,1 +1,4 @@\n a\n+one()\n+two()\n+three()\n");
            let mut drafts: HashMap<DraftKey, TextEdit> =
                HashMap::from([(line(2), TextEdit::new("About one")), (line(3), TextEdit::new("About two")), (line(4), TextEdit::new("About three"))]);
            let mut saver = Saver::load(Some(temp.disk()), &mut drafts, now);
            saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.0, now);
            reload(&mut store, "@@ -1,1 +1,5 @@\n a\n+added()\n+one()\n+two()\n+three()\n");
            let step = saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.1, now + 0.1);
            let placed = [(3, "About one".to_string()), (4, "About two".to_string()), (5, "About three".to_string())];
            assert_eq!(on_lines(&drafts), placed, "round {round}: each is one line down");
            assert!(saver.unplaced("mr").is_empty(), "round {round}: none lost its line: {:?}", saver.unplaced("mr"));
            let mut moved = step.moved.clone();
            moved.sort_by_key(|(from, _)| if let DraftKey::Line(_, _, index) = from { *index } else { 0 });
            assert_eq!(moved, [(line(2), Some(line(3))), (line(3), Some(line(4))), (line(4), Some(line(5)))], "round {round}");
            reload(&mut store, "@@ -1,1 +1,4 @@\n a\n+one()\n+two()\n+three()\n");
            saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.2, now + 0.2);
            assert_eq!(on_lines(&drafts).iter().map(|(index, _)| *index).collect::<Vec<_>>(), [2, 3, 4], "round {round}");
            assert!(saver.unplaced("mr").is_empty(), "round {round}");
        }
    }

    #[test]
    fn two_drafts_that_would_end_on_one_line_both_go_on_none() {
        let temp = Temp::new("one-line-for-two");
        let now = 1_800_000_000.0;
        let before = "@@ -1,1 +1,4 @@\n a\n+same()\n+between()\n+same()\n";
        let after = "@@ -1,1 +1,5 @@\n a\n+x()\n+y()\n+z()\n+same()\n";
        for round in 0..ROUNDS {
            let temp = Temp::new("one-line-for-two");
            let mut store = store_with("mr", before);
            let mut drafts: HashMap<DraftKey, TextEdit> =
                HashMap::from([(line(2), TextEdit::new("The first same")), (line(4), TextEdit::new("The second same"))]);
            let mut saver = Saver::load(Some(temp.disk()), &mut drafts, now);
            saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.0, now);
            reload(&mut store, after);
            saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.1, now + 0.1);
            assert!(drafts.is_empty(), "round {round}: {:?}", on_lines(&drafts));
            let kept: Vec<String> = saver.unplaced("mr").into_iter().map(|draft| draft.text).collect();
            assert_eq!(kept, ["The first same", "The second same"], "round {round}: both kept, in the order they'll be listed");
        }
        let disk = temp.disk();
        let store = store_with("mr", before);
        let mut drafts: HashMap<DraftKey, TextEdit> = HashMap::from([(line(2), TextEdit::new("The first same")), (line(4), TextEdit::new("The second same"))]);
        let mut saver = Saver::load(Some(disk.clone()), &mut drafts, now);
        saver.save_now(&mut drafts, &store, now);
        let mut loaded = HashMap::new();
        let mut next = Saver::load(Some(disk), &mut loaded, now + 1.0);
        next.step(&mut loaded, &store_with("mr", after), HashSet::new(), &HashSet::new(), 0.0, now + 1.0);
        assert!(loaded.is_empty(), "neither is put on the line: {:?}", on_lines(&loaded));
        assert_eq!(next.unplaced("mr").len(), 2);
    }

    #[test]
    fn the_open_box_follows_its_own_draft_among_neighbours() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((900.0, 600.0), rune::Env::new(true, 1.0));
        for round in 0..ROUNDS {
            let temp = Temp::new("box");
            rt.update(|s, tx| {
                reload(&mut s.store, "@@ -1,1 +1,3 @@\n a\n+one()\n+two()\n");
                s.drafts = HashMap::from([(line(2), TextEdit::new("About one")), (line(3), TextEdit::new("About two"))]);
                s.drafts_save = Saver::load(Some(temp.disk()), &mut s.drafts, 1_800_000_000.0);
                s.line_comment = Some(line(2));
                poll(s, 0.0, tx);
                reload(&mut s.store, "@@ -1,1 +1,4 @@\n a\n+added()\n+one()\n+two()\n");
                poll(s, 0.1, tx);
                assert_eq!(s.line_comment, Some(line(3)), "round {round}: the box is on the line that reads one()");
                assert_eq!(s.drafts.get(&line(3)).map(|edit| edit.text.as_str()), Some("About one"), "round {round}");
                s.drafts_save = Saver::default();
                s.drafts.clear();
                s.line_comment = None;
            });
        }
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
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.0, now);
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 1.0, now + 1.0);
        assert_eq!(disk.read_at(now + 1.0).len(), 2);

        drafts.remove(&DraftKey::Comment("mr".into()));
        drafts.remove(&DraftKey::Summary("mr".into()));
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 1.1, now + 1.1);
        assert!(disk.read_at(now + 1.1).is_empty());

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
        saver.step(&mut drafts, &store, HashSet::from([key.clone()]), &HashSet::new(), 0.0, now);
        assert!(disk.read_at(now).is_empty());
        saver.step(&mut drafts, &store, HashSet::new(), &HashSet::new(), 0.2, now + 0.2);
        assert_eq!(disk.read_at(now + 0.2).len(), 1);
        assert_eq!(drafts.get(&key).map(|e| e.text.as_str()), Some("a reply"));
    }
}
