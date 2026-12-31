use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::forge::Forge;
use super::models::{Date, DiffRefs, Discussion, FileDiff, MergeRequest, Person, fnv1a};

pub const VERSION: u32 = 3;
pub const MAX_DETAILS: usize = 20;
pub const MAX_DETAIL_BYTES: u64 = 64 << 20;
pub const MAX_DETAIL_FILE: usize = 8 << 20;

#[derive(Clone, Debug)]
pub struct Disk {
    dir: PathBuf,
}

impl Disk {
    pub fn standard() -> Disk {
        Disk::at(super::paths::cache_dir().join("saved"))
    }

    pub fn at(dir: impl Into<PathBuf>) -> Disk {
        Disk { dir: dir.into() }
    }

    fn queue_file(&self) -> PathBuf {
        self.dir.join("queue.json")
    }

    fn details_dir(&self) -> PathBuf {
        self.dir.join("details")
    }

    /// One request's file, named by a hash of its ID (IDs hold slashes and colons).
    fn detail_file(&self, id: &str) -> PathBuf {
        self.details_dir().join(format!("{:016x}.json", fnv1a(id) as u64))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedAccount {
    pub host: String,
    pub me: Person,
    pub open: Vec<MergeRequest>,
    pub done: Vec<MergeRequest>,
    pub mine: Vec<MergeRequest>,
    pub mine_error: Option<String>,
    pub refreshed_at: Date,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedQueue {
    pub version: u32,
    pub saved_at: Date,
    pub selected: Option<String>,
    pub accounts: BTreeMap<Forge, SavedAccount>,
}

#[derive(Deserialize)]
struct Head {
    version: u32,
}

fn parse<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Option<T> {
    let head: Head = serde_json::from_slice(bytes).ok()?;
    if head.version != VERSION {
        return None;
    }
    serde_json::from_slice(bytes).ok()
}

impl Disk {
    pub fn read_queue(&self) -> Option<SavedQueue> {
        parse(&std::fs::read(self.queue_file()).ok()?)
    }

    pub fn write_queue(&self, queue: &SavedQueue) {
        let Ok(bytes) = serde_json::to_vec(queue) else { return };
        let (path, turn) = (self.queue_file(), next_turn());
        io(move || write_turn(&path, Some(&bytes), turn));
    }

    pub fn write_queue_now(&self, queue: &SavedQueue) {
        if let Ok(bytes) = serde_json::to_vec(queue) {
            write_turn(&self.queue_file(), Some(&bytes), next_turn());
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub updated_at: Date,
    pub files: Vec<FileDiff>,
    pub refs: Option<DiffRefs>,
    pub threads: Vec<Discussion>,
}

#[derive(Serialize)]
struct DetailOut<'a> {
    version: u32,
    id: &'a str,
    updated_at: Date,
    files: &'a [FileDiff],
    refs: Option<&'a DiffRefs>,
    threads: &'a [Discussion],
}

#[derive(Deserialize)]
struct DetailIn {
    id: String,
    updated_at: Date,
    files: Vec<FileDiff>,
    refs: Option<DiffRefs>,
    threads: Vec<Discussion>,
}

impl Disk {
    pub fn read_detail(&self, id: &str, updated_at: Date) -> Option<Detail> {
        let path = self.detail_file(id);
        let bytes = std::fs::read(&path).ok()?;
        let Some(saved) = parse::<DetailIn>(&bytes) else {
            let _ = std::fs::remove_file(&path);
            return None;
        };
        if saved.id != id || saved.updated_at != updated_at {
            return None;
        }
        touch(&path);
        Some(Detail {
            updated_at: saved.updated_at,
            files: saved.files.into_iter().map(FileDiff::prepared).collect(),
            refs: saved.refs,
            threads: saved.threads,
        })
    }

    pub fn read_files(&self, item: &MergeRequest, refs: &DiffRefs, cap: usize) -> Option<Vec<FileDiff>> {
        #[derive(Deserialize)]
        struct Comparison {
            version: u32,
            id: String,
            refs: Option<DiffRefs>,
        }
        let path = self.detail_file(&item.id);
        let bytes = std::fs::read(&path).ok()?;
        let saved: Comparison = serde_json::from_slice(&bytes).ok()?;
        if saved.version != VERSION {
            return None;
        }
        let kept = saved.refs.as_ref()?;
        let nonempty = |sha: &str| !sha.is_empty();
        if saved.id != item.id || kept != refs || !nonempty(&kept.base_sha) || !nonempty(&kept.start_sha) || !nonempty(&kept.head_sha) {
            return None;
        }
        let saved: DetailIn = serde_json::from_slice(&bytes).ok()?;
        let known = item.forge == Forge::Github || item.file_count > 0;
        if saved.files.is_empty() || saved.files.iter().any(|f| f.missing) || (known && saved.files.len() as i64 != item.file_count.min(cap as i64)) {
            return None;
        }
        touch(&path);
        Some(saved.files.into_iter().map(FileDiff::prepared).collect())
    }

    pub fn write_detail(&self, id: &str, updated_at: Date, files: &[FileDiff], refs: Option<&DiffRefs>, threads: &[Discussion]) {
        let out = DetailOut { version: VERSION, id, updated_at, files, refs, threads };
        let Ok(bytes) = serde_json::to_vec(&out) else { return };
        let (path, dir, turn) = (self.detail_file(id), self.details_dir(), next_turn());
        let bytes = (bytes.len() <= MAX_DETAIL_FILE).then_some(bytes);
        io(move || {
            write_turn(&path, bytes.as_deref(), turn);
            prune(&dir, MAX_DETAILS, MAX_DETAIL_BYTES);
        });
    }
}

pub fn prune(dir: &Path, count: usize, bytes: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let now = SystemTime::now();
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        match path.extension().and_then(|e| e.to_str()) {
            Some("json") => files.push((used, meta.len(), path)),
            Some("tmp") if now.duration_since(used).unwrap_or_default() > Duration::from_secs(600) => {
                let _ = std::fs::remove_file(path);
            }
            _ => {}
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    let mut total = 0;
    for (i, (_, len, path)) in files.into_iter().enumerate() {
        total += len;
        if i >= count || total > bytes {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn io(work: impl FnOnce() + Send + 'static) {
    #[cfg(not(test))]
    std::thread::spawn(work);
    #[cfg(test)]
    match HELD.take() {
        Some(mut held) => {
            held.push(Box::new(work));
            HELD.set(Some(held));
        }
        None => work(),
    }
}

#[cfg(test)]
thread_local! {
    static HELD: std::cell::Cell<Option<Vec<Box<dyn FnOnce()>>>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub fn last_first(ask: impl FnOnce()) {
    HELD.set(Some(Vec::new()));
    ask();
    HELD.take().into_iter().flatten().rev().for_each(|work| work());
}

static TURN: AtomicU64 = AtomicU64::new(0);
static WRITTEN: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());

fn next_turn() -> u64 {
    TURN.fetch_add(1, Ordering::Relaxed) + 1
}

fn write_turn(path: &Path, bytes: Option<&[u8]>, turn: u64) {
    let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    let last = written.entry(path.to_path_buf()).or_default();
    if turn <= *last {
        return;
    }
    *last = turn;
    match bytes {
        Some(bytes) => write_atomic(path, bytes),
        None => drop(std::fs::remove_file(path)),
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

fn touch(path: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

#[cfg(test)]
pub fn set_used(disk: &Disk, id: &str, at: SystemTime) {
    if let Ok(file) = std::fs::File::options().write(true).open(disk.detail_file(id)) {
        let _ = file.set_modified(at);
    }
}

#[cfg(test)]
pub fn has_detail(disk: &Disk, id: &str) -> bool {
    disk.detail_file(id).exists()
}

#[cfg(test)]
pub fn queue_path(disk: &Disk) -> PathBuf {
    disk.queue_file()
}

#[derive(Default)]
pub struct Saved {
    pub disk: Option<Disk>,
    pub restored: std::collections::BTreeSet<Forge>,
    pub asked: std::collections::HashMap<String, Date>,
    pub basis: std::collections::HashMap<String, Date>,
    pub kept: std::collections::HashMap<String, u64>,
}

impl Saved {
    pub fn landed(&mut self, key: String) {
        if let Some(at) = self.asked.get(&key).copied() {
            self.basis.insert(key, at);
        }
    }

    pub fn forget(&mut self, keep: impl Fn(&str) -> bool) {
        let keep_key = |key: &String| key.split_once(' ').is_some_and(|(_, id)| keep(id));
        self.asked.retain(|k, _| keep_key(k));
        self.basis.retain(|k, _| keep_key(k));
        self.kept.retain(|id, _| keep(id));
    }
}

pub fn fingerprint(updated_at: Date, files: &[FileDiff], refs: Option<&DiffRefs>, threads: &[Discussion]) -> u64 {
    use std::fmt::Write;
    let mut text = format!("{}|{refs:?}", updated_at.timestamp_micros());
    for f in files {
        let _ = write!(text, "|{}:{}:{}{}", f.id(), f.digest, f.too_large as u8, f.collapsed as u8);
    }
    text.push_str(&serde_json::to_string(threads).unwrap_or_default());
    fnv1a(&text) as u64
}
