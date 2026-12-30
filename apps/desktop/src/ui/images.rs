use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rune::{Image, ImageCache, ImageError, ImageId, Pixels, Waker};

use crate::app::App;
use crate::data::images::{ImageSource, Read};

/// What reading a changed picture's side came to, as its fetch said it: Rune's image says only
/// that there's no picture, not that the file was too large or why it couldn't be read.
#[derive(Clone, Debug, PartialEq)]
pub enum Fetched {
    /// How many bytes the file is, and whether it's an SVG with text in it, which is drawn
    /// without: Rune sets an SVG's text only in fonts handed to it (its `svg-text` feature).
    Bytes {
        len: usize,
        text_lost: bool,
    },
    TooLarge,
    Failed(String),
}

impl Fetched {
    fn read(bytes: &[u8]) -> Fetched {
        let has = |within: &[u8], what: &[u8]| within.windows(what.len()).any(|w| w == what);
        let svg = has(&bytes[..bytes.len().min(4096)], b"<svg");
        Fetched::Bytes { len: bytes.len(), text_lost: svg && has(bytes, b"<text") }
    }
}

#[derive(Clone)]
pub enum Side {
    Loading,
    Ready { image: Image, size: [f32; 2], bytes: Option<usize>, text_lost: bool },
    TooLarge,
    Failed(String),
    NotPicture,
    Offline,
}

fn side_of(image: Option<&Image>, fetched: Option<&Fetched>) -> Side {
    let Some(image) = image else { return Side::Offline };
    let (bytes, text_lost) = match fetched {
        Some(Fetched::TooLarge) => return Side::TooLarge,
        Some(Fetched::Failed(why)) => return Side::Failed(why.clone()),
        Some(Fetched::Bytes { len, text_lost }) => (Some(*len), *text_lost),
        None => (None, false),
    };
    match (image.error(), image.intrinsic_size()) {
        (Some(_), _) => Side::NotPicture,
        (None, Some(size)) if image.is_ready() && size[0] >= 1.0 && size[1] >= 1.0 => Side::Ready { image: image.clone(), size, bytes, text_lost },
        _ => Side::Loading,
    }
}

const BUDGET: usize = 40 * 1024 * 1024;
const ENCODED_BUDGET: usize = 28 * 1024 * 1024;

type BytesSlot = Arc<Mutex<Option<Arc<[u8]>>>>;
type FetchedSlot = Arc<Mutex<Option<Fetched>>>;

fn encoded_len(slot: &BytesSlot) -> usize {
    slot.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |bytes| bytes.len())
}

fn keeps_bytes(key: &str) -> bool {
    key.starts_with("web|") || key.starts_with("file|")
}

fn is_avatar(key: &str) -> bool {
    key.starts_with("avatar|")
}

fn keeps_preview(key: &str) -> bool {
    key.starts_with("web|") || key.starts_with("upload|")
}

const PREVIEW_EDGE: u32 = 64;
const PREVIEWS_MAX: usize = 1024;

struct Preview {
    image: Image,
    original: [u32; 2],
}

#[derive(Default)]
struct Shared {
    /// Unset until `connect`: Rune's cache wakes the frame loop when a picture settles.
    cache: Option<ImageCache>,
    /// The pictures asked for and still held, by source key: fetching, decoding, decoded or failed.
    /// Rune's cache forgets a picture nobody holds, so keeping a failed one here is what stops it being fetched again.
    loaded: HashMap<String, Image>,
    pending: Vec<Image>,
    fetched: HashMap<String, FetchedSlot>,
    checks: [Option<Image>; 2],
    order: Vec<String>,
    encoded: HashMap<String, BytesSlot>,
    encoded_order: Vec<String>,
    previews: HashMap<String, Preview>,
    preview_order: VecDeque<String>,
    pins: HashMap<String, HashSet<String>>,
    visible: HashSet<String>,
    visible_known: bool,
    visible_changed: bool,
    fresh: HashSet<String>,
    #[cfg(test)]
    budget: Option<usize>,
    #[cfg(test)]
    encoded_budget: Option<usize>,
}

#[derive(Default)]
pub struct Images {
    shared: Rc<RefCell<Shared>>,
    pub offline: bool,
    preloaded: Vec<(String, Vec<u8>)>,
    settled: Vec<(ImageSource, Option<Fetched>)>,
    held: Vec<std::sync::mpsc::Sender<()>>,
}

impl Images {
    pub fn connect(&mut self, waker: Waker) {
        self.shared.borrow_mut().cache = Some(ImageCache::new(waker));
        for (key, bytes) in std::mem::take(&mut self.preloaded) {
            self.shared.borrow_mut().land(key, bytes);
        }
        for (source, came_to) in std::mem::take(&mut self.settled) {
            self.settle(&source, came_to);
        }
    }

    /// The requests on screen right now: their pins are the pictures eviction must not drop.
    pub fn visible(&self, ids: &[&str]) {
        self.shared.borrow_mut().set_visible(ids);
    }

    pub fn preload(&mut self, source: &ImageSource, bytes: Vec<u8>) {
        if self.shared.borrow().cache.is_some() {
            self.shared.borrow_mut().land(source.key(), bytes);
        } else {
            self.preloaded.push((source.key(), bytes));
        }
    }

    pub fn settle(&mut self, source: &ImageSource, came_to: Option<Fetched>) {
        let mut shared = self.shared.borrow_mut();
        shared.forget(&source.key());
        if shared.cache.is_none() {
            self.settled.push((source.clone(), came_to));
            return;
        }
        let key = id(&source.key());
        let image = shared.cache.as_ref().map(|cache| match &came_to {
            None => {
                let (held, wait) = std::sync::mpsc::channel::<()>();
                self.held.push(held);
                cache.fetch_keyed(key, move |_| {
                    let _ = wait.recv();
                    Err(ImageError("never fetched".into()))
                })
            }
            Some(_) => cache.fetch_keyed(key, |_| Err(ImageError("the picture couldn’t be fetched".into()))),
        });
        let Some(image) = image else { return };
        if let Some(came_to) = came_to {
            shared.set_fetched(&source.key(), came_to);
        }
        shared.pending.push(image.clone());
        shared.insert_loaded(source.key(), image);
    }

    #[cfg(test)]
    pub fn asked(&self, source: &ImageSource) -> bool {
        self.shared.borrow().loaded.contains_key(&source.key())
    }

    #[cfg(test)]
    pub fn test_budget(&mut self, decoded: usize, encoded: usize) {
        let mut shared = self.shared.borrow_mut();
        shared.budget = Some(decoded);
        shared.encoded_budget = Some(encoded);
    }

    #[cfg(test)]
    pub fn test_fail(&mut self, source: &ImageSource) {
        let mut shared = self.shared.borrow_mut();
        let image = match shared.cache.as_ref() {
            Some(cache) => cache.load_keyed(id(&source.key()), b"not a picture".to_vec()),
            None => return,
        };
        let _ = image.wait();
        shared.insert_loaded(source.key(), image);
    }

    pub fn poll(&mut self) -> bool {
        let mut shared = self.shared.borrow_mut();
        let waiting = shared.pending.len();
        shared.pending.retain(|image| !settled(image));
        let mut changed = shared.pending.len() != waiting;
        if changed {
            shared.drop_empty_encoded();
            shared.cap_encoded();
        }
        let visible_changed = std::mem::take(&mut shared.visible_changed);
        if visible_changed {
            changed |= shared.forget_failed_previews();
        }
        if visible_changed || changed {
            changed |= shared.evict();
        }
        changed
    }
}

fn settled(image: &Image) -> bool {
    image.is_ready() || image.error().is_some()
}

/// Rune's cache keys a picture by 32 bytes; ours are a source's key, hashed.
fn id(key: &str) -> ImageId {
    rune_sha::sha256(key.as_bytes())
}

fn move_to_back(order: &mut Vec<String>, keys: &HashSet<String>) {
    let mut moved = Vec::new();
    order.retain(|key| {
        if keys.contains(key) {
            moved.push(key.clone());
            false
        } else {
            true
        }
    });
    order.extend(moved);
}

fn preview_dims(width: u32, height: u32) -> (u32, u32) {
    let longest = width.max(height);
    let side = |value: u32| (((value as u64 * PREVIEW_EDGE as u64 + longest as u64 / 2) / longest as u64).clamp(1, PREVIEW_EDGE as u64)) as u32;
    (side(width), side(height))
}

/// Rune's mip bytes are sRGB-encoded, linear-premultiplied RGB plus linear alpha. `cache.rgba`
/// wants straight-alpha sRGB, so undo the premultiplication without copying a full-size frame.
fn straight_rgba(pixel: &[u8]) -> [u8; 4] {
    let a = pixel[3];
    if a == 0 {
        return [0, 0, 0, 0];
    }
    if a == 255 {
        return [pixel[0], pixel[1], pixel[2], 255];
    }
    let alpha = a as f32 / 255.0;
    let channel = |value: u8| {
        let c = value as f32 / 255.0;
        let linear = if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        let straight = (linear / alpha).clamp(0.0, 1.0);
        let srgb = if straight <= 0.0031308 { 12.92 * straight } else { 1.055 * straight.powf(1.0 / 2.4) - 0.055 };
        (srgb.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    [channel(pixel[0]), channel(pixel[1]), channel(pixel[2]), a]
}

impl Shared {
    fn budget(&self) -> usize {
        #[cfg(test)]
        if let Some(budget) = self.budget {
            return budget;
        }
        BUDGET
    }

    fn encoded_budget(&self) -> usize {
        #[cfg(test)]
        if let Some(budget) = self.encoded_budget {
            return budget;
        }
        ENCODED_BUDGET
    }

    fn encoded_slot(&mut self, key: &str) -> BytesSlot {
        if let Some(slot) = self.encoded.get(key) {
            return slot.clone();
        }
        let slot: BytesSlot = Arc::new(Mutex::new(None));
        self.encoded.insert(key.to_string(), slot.clone());
        self.encoded_order.retain(|known| known != key);
        self.encoded_order.push(key.to_string());
        slot
    }

    fn saved_bytes(&self, key: &str) -> Option<Arc<[u8]>> {
        self.encoded.get(key).and_then(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    fn set_fetched(&mut self, key: &str, fetched: Fetched) {
        self.fetched.insert(key.to_string(), Arc::new(Mutex::new(Some(fetched))));
    }

    fn fetched_of(&self, key: &str) -> Option<Fetched> {
        self.fetched.get(key).and_then(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    fn insert_loaded(&mut self, key: String, image: Image) {
        self.order.retain(|known| known != &key);
        self.order.push(key.clone());
        self.loaded.insert(key, image);
    }

    fn touch(&mut self, key: &str, request: Option<&str>) {
        if !self.loaded.contains_key(key) {
            return;
        }
        self.fresh.remove(key);
        if let Some(request) = request {
            self.pins.entry(request.to_string()).or_default().insert(key.to_string());
        }
    }

    fn set_visible(&mut self, ids: &[&str]) {
        let same = self.visible_known && ids.iter().all(|id| self.visible.contains(*id)) && self.visible.iter().all(|id| ids.contains(&id.as_str()));
        if same {
            return;
        }
        let next: HashSet<String> = ids.iter().map(|id| id.to_string()).collect();
        let moved: HashSet<String> =
            self.visible.iter().filter(|id| !next.contains(*id)).flat_map(|request| self.pins.get(request).into_iter().flatten().cloned()).collect();
        if !moved.is_empty() {
            move_to_back(&mut self.order, &moved);
            move_to_back(&mut self.encoded_order, &moved);
        }
        self.pins.retain(|request, _| next.contains(request));
        self.visible = next;
        self.visible_known = true;
        self.visible_changed = true;
    }

    fn pinned(&self, key: &str) -> bool {
        self.pins.iter().any(|(request, keys)| (!self.visible_known || self.visible.contains(request)) && keys.contains(key))
    }

    fn decoded_total(&self) -> usize {
        let mut seen = HashSet::new();
        let mut total = 0;
        for (key, image) in &self.loaded {
            if !is_avatar(key) && seen.insert(image.id()) {
                total += image.decoded_bytes();
            }
        }
        total
    }

    fn drop_empty_encoded(&mut self) {
        let failed: Vec<String> = self.loaded.iter().filter(|(_, image)| image.error().is_some()).map(|(key, _)| key.clone()).collect();
        let empty: Vec<String> = self
            .encoded
            .iter()
            .filter(|(key, slot)| encoded_len(slot) == 0 && self.loaded.get(*key).is_some_and(settled))
            .map(|(key, _)| key.clone())
            .collect();
        for key in failed.into_iter().chain(empty) {
            self.encoded.remove(&key);
            self.encoded_order.retain(|known| known != &key);
        }
    }

    fn forget_failed_previews(&mut self) -> bool {
        let failed: Vec<String> = self
            .loaded
            .iter()
            .filter_map(|(key, image)| (image.error().is_some() && self.previews.contains_key(key) && !self.pinned(key)).then(|| key.clone()))
            .collect();
        let mut forgot = false;
        for key in failed {
            if let Some(image) = self.loaded.remove(&key) {
                self.order.retain(|known| known != &key);
                self.fetched.remove(&key);
                self.pending.retain(|waiting| waiting.id() != image.id());
                if let Some(cache) = &self.cache {
                    cache.evict(image.id());
                }
                forgot = true;
            }
        }
        forgot
    }

    fn cap_encoded(&mut self) {
        let budget = self.encoded_budget();
        let mut total: usize = self.encoded.values().map(encoded_len).sum();
        if total <= budget {
            return;
        }
        for pinned in [false, true] {
            let mut at = 0;
            while total > budget && at < self.encoded_order.len() {
                let key = self.encoded_order[at].clone();
                if self.pinned(&key) != pinned {
                    at += 1;
                    continue;
                }
                let len = self.encoded.get(&key).map(encoded_len);
                match len {
                    Some(len) if len > 0 => {
                        self.encoded.remove(&key);
                        self.encoded_order.remove(at);
                        total = total.saturating_sub(len);
                    }
                    Some(_) => at += 1,
                    None => {
                        self.encoded_order.remove(at);
                    }
                }
            }
        }
    }

    fn preview_of(&self, image: &Image) -> Option<Preview> {
        let cache = self.cache.as_ref()?;
        let Some(Some((pw, ph, bytes, original))) = image.with_mip(0, |width, height, bytes| {
            if width == 0 || height == 0 || bytes.len() < width as usize * height as usize * 4 {
                return None;
            }
            let (pw, ph) = preview_dims(width, height);
            let mut out = Vec::with_capacity(pw as usize * ph as usize * 4);
            for y in 0..ph {
                let sy = (((y as u64 * 2 + 1) * height as u64) / (2 * ph as u64)).min(height as u64 - 1) as usize;
                for x in 0..pw {
                    let sx = (((x as u64 * 2 + 1) * width as u64) / (2 * pw as u64)).min(width as u64 - 1) as usize;
                    let at = (sy * width as usize + sx) * 4;
                    out.extend_from_slice(&straight_rgba(&bytes[at..at + 4]));
                }
            }
            Some((pw, ph, out, [width, height]))
        }) else {
            return None;
        };
        let image = cache.rgba(pw, ph, bytes);
        Some(Preview { image, original })
    }

    fn store_preview(&mut self, key: String, preview: Preview) {
        self.previews.insert(key.clone(), preview);
        self.preview_order.retain(|known| known != &key);
        self.preview_order.push_back(key);
        while self.preview_order.len() > PREVIEWS_MAX {
            if let Some(oldest) = self.preview_order.pop_front() {
                self.previews.remove(&oldest);
            }
        }
    }

    fn drop_preview(&mut self, key: &str) {
        if self.previews.remove(key).is_some() {
            self.preview_order.retain(|known| known != key);
        }
    }

    fn preview_for_lookup(&self, key: &str, image: Option<&Image>) -> Option<Image> {
        if image.is_some_and(|image| image.is_ready() && image.error().is_none()) {
            return None;
        }
        let preview = self.previews.get(key)?;
        (preview.image.is_ready() && preview.image.error().is_none()).then(|| preview.image.clone())
    }

    fn evict(&mut self) -> bool {
        let mut evicted = false;
        let budget = self.budget();
        let mut total = self.decoded_total();
        if total > budget {
            let mut at = 0;
            while total > budget && at < self.order.len() {
                let key = self.order[at].clone();
                let can = !self.pinned(&key)
                    && !self.fresh.contains(&key)
                    && self.loaded.get(&key).is_some_and(|image| image.is_ready() && image.error().is_none() && image.size().is_some());
                if can && let Some(image) = self.loaded.remove(&key) {
                    let freed = image.decoded_bytes();
                    if keeps_preview(&key) {
                        // Rune names an rgba image by its bytes, so the same picture gives the same live image.
                        if let Some(preview) = self.preview_of(&image) {
                            self.store_preview(key.clone(), preview);
                        }
                    }
                    self.pending.retain(|waiting| waiting.id() != image.id());
                    self.fetched.remove(&key);
                    total = total.saturating_sub(freed);
                    self.order.remove(at);
                    evicted = true;
                    continue;
                }
                at += 1;
            }
        }
        // A preload that just settled got its chance to be seen by this frame's view; a later
        // eviction may consider it if nobody looked.
        let loaded = &self.loaded;
        self.fresh.retain(|key| !loaded.get(key).is_some_and(settled));
        evicted
    }

    fn land(&mut self, key: String, bytes: Vec<u8>) {
        if self.cache.is_none() {
            return;
        }
        self.drop_preview(&key);
        let bytes: Arc<[u8]> = bytes.into();
        if keeps_bytes(&key) {
            if bytes.len() <= self.encoded_budget() {
                self.encoded.insert(key.clone(), Arc::new(Mutex::new(Some(bytes.clone()))));
                self.encoded_order.retain(|known| known != &key);
                self.encoded_order.push(key.clone());
            } else {
                self.encoded.remove(&key);
                self.encoded_order.retain(|known| known != &key);
            }
        }
        self.set_fetched(&key, Fetched::read(&bytes));
        let image = {
            let cache = self.cache.as_ref().expect("cache checked above");
            cache.load_keyed(id(&key), bytes)
        };
        self.pending.push(image.clone());
        self.insert_loaded(key.clone(), image);
        self.fresh.insert(key);
    }

    fn load_bytes(&mut self, key: String, bytes: Arc<[u8]>, request: Option<&str>) -> Option<Image> {
        let image = {
            let cache = self.cache.as_ref()?;
            cache.load_keyed(id(&key), bytes.clone())
        };
        self.set_fetched(&key, Fetched::read(&bytes));
        self.pending.push(image.clone());
        self.insert_loaded(key.clone(), image.clone());
        self.touch(&key, request);
        Some(image)
    }

    /// The picture under `key`, asking Rune to `fetch` it the first time. It fetches at most four
    /// at once on threads of their own, the ones on screen first. Offline (or before the cache is
    /// there) nothing is asked for, so nothing is remembered either.
    #[cfg(test)]
    fn ask(&mut self, key: String, offline: bool, fetch: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) -> Option<Image> {
        self.ask_with(key, offline, None, fetch)
    }

    fn ask_with(&mut self, key: String, offline: bool, request: Option<&str>, fetch: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) -> Option<Image> {
        if let Some(image) = self.loaded.get(&key).cloned() {
            self.touch(&key, request);
            return Some(image);
        }
        if let Some(bytes) = self.saved_bytes(&key) {
            if self.cache.is_none() {
                return None;
            }
            return self.load_bytes(key, bytes, request);
        }
        if offline || self.cache.is_none() {
            return None;
        }
        let budget = self.encoded_budget();
        let slot = if keeps_bytes(&key) { Some(self.encoded_slot(&key)) } else { None };
        let fetch = move || -> Option<Arc<[u8]>> {
            let bytes: Arc<[u8]> = fetch()?.into();
            if let Some(slot) = slot {
                if bytes.len() <= budget {
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(bytes.clone());
                }
            }
            Some(bytes)
        };
        let image = {
            let cache = self.cache.as_ref()?;
            cache.fetch_keyed(id(&key), move |_| fetch().ok_or_else(|| ImageError("the picture couldn’t be fetched".into())))
        };
        self.pending.push(image.clone());
        self.insert_loaded(key.clone(), image.clone());
        self.touch(&key, request);
        Some(image)
    }

    fn ask_source(&mut self, source: ImageSource, offline: bool, request: Option<&str>) -> Option<Image> {
        let key = source.key();
        self.ask_with(key, offline, request, move || source.fetch())
    }

    fn avatar(&mut self, source: ImageSource, offline: bool, fetch: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) -> Option<Image> {
        let key = format!("avatar|{}", source.key());
        if let Some(image) = self.loaded.get(&key).cloned() {
            return Some(image);
        }
        if offline || self.cache.is_none() {
            return None;
        }
        let image = {
            let cache = self.cache.as_ref()?;
            cache.fetch_keyed_scaled(id(&key), 36.0, 2.0, move |_| fetch().map(Arc::from).ok_or_else(|| ImageError("the picture couldn’t be fetched".into())))
        };
        self.pending.push(image.clone());
        self.loaded.insert(key, image.clone());
        Some(image)
    }

    #[cfg(test)]
    fn ask_side(&mut self, key: String, offline: bool, read: impl FnOnce() -> Read + Send + 'static) -> Side {
        self.ask_side_for(key, offline, None, read)
    }

    fn ask_side_for(&mut self, key: String, offline: bool, request: Option<&str>, read: impl FnOnce() -> Read + Send + 'static) -> Side {
        let slot: FetchedSlot = Arc::new(Mutex::new(None));
        let needs_fetch = !self.loaded.contains_key(&key) && self.saved_bytes(&key).is_none() && !offline && self.cache.is_some();
        if needs_fetch {
            self.fetched.insert(key.clone(), slot.clone());
        }
        let fetch = move || {
            let (outcome, bytes) = match read() {
                Read::Bytes(bytes) => (Fetched::read(&bytes), Some(bytes)),
                Read::TooLarge => (Fetched::TooLarge, None),
                Read::Failed(why) => (Fetched::Failed(why), None),
            };
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
            bytes
        };
        let image = self.ask_with(key.clone(), offline, request, fetch);
        let fetched = self.fetched_of(&key);
        side_of(image.as_ref(), fetched.as_ref())
    }

    fn forget(&mut self, key: &str) {
        self.fetched.remove(key);
        self.encoded.remove(key);
        self.encoded_order.retain(|known| known != key);
        self.drop_preview(key);
        self.fresh.remove(key);
        self.order.retain(|known| known != key);
        for keys in self.pins.values_mut() {
            keys.remove(key);
        }
        let Some(image) = self.loaded.remove(key) else { return };
        self.pending.retain(|waiting| waiting.id() != image.id());
        if let Some(cache) = &self.cache {
            cache.evict(image.id());
        }
    }
}

pub fn side(s: &App, source: &ImageSource) -> Side {
    let read = source.clone();
    let request = s.store.selected_id.as_deref();
    s.images.shared.borrow_mut().ask_side_for(source.key(), s.images.offline, request, move || read.read())
}

pub fn peek(s: &App, source: &ImageSource) -> Side {
    let mut shared = s.images.shared.borrow_mut();
    let key = source.key();
    shared.touch(&key, s.store.selected_id.as_deref());
    let fetched = shared.fetched_of(&key);
    match shared.loaded.get(&key) {
        Some(image) => side_of(Some(image), fetched.as_ref()),
        None if s.images.offline => Side::Offline,
        None => Side::Loading,
    }
}

pub fn retry(s: &mut App, source: &ImageSource) {
    s.images.shared.borrow_mut().forget(&source.key());
}

pub fn ready_source(s: &App, source: &ImageSource) -> Option<Image> {
    let mut shared = s.images.shared.borrow_mut();
    let key = source.key();
    shared.touch(&key, s.store.selected_id.as_deref());
    shared.loaded.get(&key).filter(|image| image.is_ready() && image.error().is_none() && image.size().is_some()).cloned()
}

pub fn lost_source(s: &App, source: &ImageSource) -> bool {
    let mut shared = s.images.shared.borrow_mut();
    let key = source.key();
    shared.touch(&key, s.store.selected_id.as_deref());
    match shared.loaded.get(&key) {
        Some(image) => image.error().is_some(),
        None => s.images.offline,
    }
}

pub fn checks(s: &App, dark: bool) -> Option<Pixels> {
    let mut shared = s.images.shared.borrow_mut();
    if shared.checks[dark as usize].is_none() {
        let (a, b) = if dark { ([0x2b, 0x2b, 0x2e, 0xff], [0x3a, 0x3a, 0x3e, 0xff]) } else { ([0xff, 0xff, 0xff, 0xff], [0xe3, 0xe3, 0xe6, 0xff]) };
        let bytes: Vec<u8> = [a, b, b, a].concat();
        shared.checks[dark as usize] = Some(shared.cache.as_ref()?.rgba(2, 2, bytes));
    }
    shared.checks[dark as usize].as_ref().map(|image| image.pixels().clone())
}

pub fn lookup(s: &App) -> impl Fn(&str, Option<&str>) -> Option<Image> + 'static {
    let shared = s.images.shared.clone();
    let offline = s.images.offline;
    let request = s.store.selected_id.clone();
    move |src, base| {
        let source = ImageSource::resolve(src, base)?;
        let key = source.key();
        let mut state = shared.borrow_mut();
        let image = state.ask_source(source, offline, request.as_deref());
        if let Some(preview) = state.preview_for_lookup(&key, image.as_ref()) {
            return Some(preview);
        }
        image
    }
}

pub struct Standin {
    pub size: [f32; 2],
    pub lost: bool,
}

pub fn preview(s: &App) -> impl Fn(&str, Option<&str>, &Image) -> Option<Standin> + 'static {
    let shared = s.images.shared.clone();
    move |src, base, image| {
        let source = ImageSource::resolve(src, base)?;
        let shared = shared.borrow();
        let preview = shared.previews.get(&source.key())?;
        (preview.image.id() == image.id()).then(|| Standin {
            size: [preview.original[0] as f32, preview.original[1] as f32],
            lost: shared.loaded.get(&source.key()).is_none_or(|full| full.error().is_some()),
        })
    }
}

pub fn want(s: &App, src: &str, base: Option<&str>) {
    let Some(source) = ImageSource::resolve(src, base) else { return };
    let request = s.store.selected_id.as_deref();
    s.images.shared.borrow_mut().ask_source(source, s.images.offline, request);
}

pub fn avatar(s: &App, url: &str) -> Option<Image> {
    let source = ImageSource::resolve(url, None)?;
    let fetch = source.clone();
    s.images.shared.borrow_mut().avatar(source, s.images.offline, move || fetch.fetch())
}

pub fn ready(s: &App, src: &str, base: Option<&str>) -> Option<Image> {
    ready_source(s, &ImageSource::resolve(src, base)?)
}

pub fn lost(s: &App, src: &str, base: Option<&str>) -> bool {
    let Some(source) = ImageSource::resolve(src, base) else { return true };
    lost_source(s, &source)
}

#[cfg(test)]
mod tests;
