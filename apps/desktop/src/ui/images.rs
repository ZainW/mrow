//! Pictures in markdown: asked for while the view is drawn, fetched on background threads a few
//! at a time, and decoded by Rune's image cache.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::{Image, ImageCache, Waker};

use crate::app::App;
use crate::data::images::ImageSource;

/// At most this many downloads at once.
const PARALLEL: usize = 4;

#[derive(Default)]
struct Shared {
    /// Decoded (or decoding) pictures by source key.
    loaded: HashMap<String, Image>,
    /// Sources that failed, so they aren't asked for again.
    failed: HashSet<String>,
    /// Asked for by the view, not yet fetching.
    wanted: VecDeque<ImageSource>,
    queued: HashSet<String>,
    /// Wakes the frame loop so `poll` starts what the view just asked for.
    waker: Option<Waker>,
}

pub struct Images {
    shared: Rc<RefCell<Shared>>,
    cache: Option<ImageCache>,
    waker: Option<Waker>,
    tx: Sender<(String, Option<Vec<u8>>)>,
    rx: Receiver<(String, Option<Vec<u8>>)>,
    active: usize,
    /// Snapshots and benchmarks never touch the network.
    pub offline: bool,
    /// Pictures a scene put in before the cache was there to decode them.
    preloaded: Vec<(String, Vec<u8>)>,
}

impl Default for Images {
    fn default() -> Self {
        let (tx, rx) = channel();
        Images { shared: Rc::default(), cache: None, waker: None, tx, rx, active: 0, offline: false, preloaded: Vec::new() }
    }
}

impl Images {
    pub fn connect(&mut self, waker: Waker) {
        self.cache = Some(ImageCache::new(waker.clone()));
        self.shared.borrow_mut().waker = Some(waker.clone());
        self.waker = Some(waker);
        for (key, bytes) in std::mem::take(&mut self.preloaded) {
            self.land(key, bytes);
        }
    }

    /// `bytes` as `source`'s picture, as if it had been fetched: scenes stay offline.
    pub fn preload(&mut self, source: &ImageSource, bytes: Vec<u8>) {
        match &self.cache {
            Some(_) => self.land(source.key(), bytes),
            None => self.preloaded.push((source.key(), bytes)),
        }
    }

    fn land(&mut self, key: String, bytes: Vec<u8>) {
        if let Some(cache) = &self.cache {
            self.shared.borrow_mut().loaded.insert(key, cache.load(bytes));
        }
    }

    /// Lands finished downloads and starts the next ones. True when a picture arrived.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((key, bytes)) = self.rx.try_recv() {
            self.active -= 1;
            let mut shared = self.shared.borrow_mut();
            match (bytes, &self.cache) {
                (Some(bytes), Some(cache)) => {
                    shared.loaded.insert(key, cache.load(bytes));
                    changed = true;
                }
                _ => {
                    shared.failed.insert(key);
                }
            }
        }
        if self.offline || self.cache.is_none() {
            return changed;
        }
        while self.active < PARALLEL {
            let Some(source) = self.shared.borrow_mut().wanted.pop_front() else { break };
            self.active += 1;
            let tx = self.tx.clone();
            let waker = self.waker.clone();
            std::thread::spawn(move || {
                let bytes = source.fetch();
                let _ = tx.send((source.key(), bytes));
                if let Some(w) = waker {
                    w();
                }
            });
        }
        changed
    }
}

/// What the markdown view calls for each picture: the image once it's there, asking for it
/// the first time.
pub fn lookup(s: &App) -> impl Fn(&str, Option<&str>) -> Option<Image> + 'static {
    let shared = s.images.shared.clone();
    move |src, base| {
        let source = ImageSource::resolve(src, base)?;
        let key = source.key();
        let mut shared = shared.borrow_mut();
        if let Some(image) = shared.loaded.get(&key) {
            return Some(image.clone());
        }
        shared.ask(source, key);
        None
    }
}

/// Asks for `src` ahead of its markdown being drawn, as the viewer does for a gallery's pictures
/// in comments not scrolled to yet.
pub fn want(s: &App, src: &str, base: Option<&str>) {
    let Some(source) = ImageSource::resolve(src, base) else { return };
    let key = source.key();
    let mut shared = s.images.shared.borrow_mut();
    if !shared.loaded.contains_key(&key) {
        shared.ask(source, key);
    }
}

impl Shared {
    fn ask(&mut self, source: ImageSource, key: String) {
        if !self.failed.contains(&key) && self.queued.insert(key) {
            self.wanted.push_back(source);
            if let Some(w) = &self.waker {
                w();
            }
        }
    }
}

/// The picture for `src` when it has arrived and decoded, without asking for it.
pub fn ready(s: &App, src: &str, base: Option<&str>) -> Option<Image> {
    let key = ImageSource::resolve(src, base)?.key();
    s.images.shared.borrow().loaded.get(&key).filter(|image| image.is_ready() && image.error().is_none() && image.size().is_some()).cloned()
}

/// Whether `src` has no picture to show and won't get one: it failed to fetch or decode, or it was
/// never fetched and can't be (offline). A picture still on its way isn't lost.
pub fn lost(s: &App, src: &str, base: Option<&str>) -> bool {
    let Some(source) = ImageSource::resolve(src, base) else { return true };
    let key = source.key();
    let shared = s.images.shared.borrow();
    match shared.loaded.get(&key) {
        Some(image) => image.error().is_some(),
        None => s.images.offline || shared.failed.contains(&key),
    }
}
