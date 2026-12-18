//! Pictures in markdown: asked for while the view is drawn, then fetched a few at a time and
//! decoded by Rune's image cache, off the UI thread.

use std::cell::RefCell;
use std::collections::HashMap;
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

/// One side of a changed picture, as its row draws it.
#[derive(Clone)]
pub enum Side {
    /// Fetching, or decoding.
    Loading,
    /// The picture, its size in its own pixels (an SVG's as it's written), the file's bytes, and
    /// whether it has text that isn't drawn.
    Ready { image: Image, size: [f32; 2], bytes: Option<usize>, text_lost: bool },
    /// Longer than `data::images::PICTURE_CAP`.
    TooLarge,
    /// The forge wouldn't give it, and why.
    Failed(String),
    /// It was read, and isn't a picture Rune can draw.
    NotPicture,
    /// Never fetched, and can't be: snapshots and benchmarks stay off the network.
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

#[derive(Default)]
struct Shared {
    /// Unset until `connect`: Rune's cache wakes the frame loop when a picture settles.
    cache: Option<ImageCache>,
    /// Every picture asked for, by source key: fetching, decoding, decoded or failed. Rune's
    /// cache forgets a picture nobody holds, so keeping a failed one here is what stops it
    /// being fetched again.
    loaded: HashMap<String, Image>,
    /// Asked for and not settled yet, for `poll` to say when they have.
    pending: Vec<Image>,
    /// What the fetch of each changed picture's side came to, by source key. The fetch threads
    /// write it, so it's the one part of this they share.
    fetched: Arc<Mutex<HashMap<String, Fetched>>>,
    /// The checks drawn behind a picture's see-through parts, light and dark.
    checks: [Option<Image>; 2],
}

#[derive(Default)]
pub struct Images {
    shared: Rc<RefCell<Shared>>,
    /// Snapshots and benchmarks never touch the network.
    pub offline: bool,
    /// Pictures a scene put in before the cache was there to decode them.
    preloaded: Vec<(String, Vec<u8>)>,
    /// Sides a scene settled before the cache was there, and the fetches it left waiting.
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

    /// `bytes` as `source`'s picture, as if it had been fetched: scenes stay offline.
    pub fn preload(&mut self, source: &ImageSource, bytes: Vec<u8>) {
        if self.shared.borrow().cache.is_some() {
            self.shared.borrow_mut().land(source.key(), bytes);
        } else {
            self.preloaded.push((source.key(), bytes));
        }
    }

    /// Leaves a changed picture's side as its fetch would have, for scenes and tests: refused or
    /// too large (`came_to`), or with none still on its way, which it stays.
    pub fn settle(&mut self, source: &ImageSource, came_to: Option<Fetched>) {
        let mut shared = self.shared.borrow_mut();
        shared.forget(&source.key());
        if shared.cache.is_none() {
            self.settled.push((source.clone(), came_to));
            return;
        }
        let key = id(&source.key());
        let image = shared.cache.as_ref().map(|cache| match &came_to {
            // Waits on a sender this keeps, so it never answers and never outlives the app.
            None => {
                let (held, wait) = std::sync::mpsc::channel::<()>();
                self.held.push(held);
                cache.fetch_keyed(key, move |_| {
                    let _ = wait.recv();
                    Err(ImageError("never fetched".into()))
                })
            }
            Some(_) => cache.fetch_keyed(key, |_| Err(ImageError("the picture couldn't be fetched".into()))),
        });
        let Some(image) = image else { return };
        if let Some(came_to) = came_to {
            shared.fetched.lock().unwrap_or_else(|e| e.into_inner()).insert(source.key(), came_to);
        }
        shared.pending.push(image.clone());
        shared.loaded.insert(source.key(), image);
    }

    /// Whether `source` was ever asked for (or put in), for tests of what is and isn't fetched.
    #[cfg(test)]
    pub fn asked(&self, source: &ImageSource) -> bool {
        self.shared.borrow().loaded.contains_key(&source.key())
    }

    /// True when a picture arrived or was given up on since the last poll, so the view draws it
    /// (or stops waiting for it).
    pub fn poll(&mut self) -> bool {
        let mut shared = self.shared.borrow_mut();
        let waiting = shared.pending.len();
        shared.pending.retain(|image| !settled(image));
        shared.pending.len() != waiting
    }
}

/// Decoded, or failed to fetch or decode.
fn settled(image: &Image) -> bool {
    image.is_ready() || image.error().is_some()
}

/// Rune's cache keys a picture by 32 bytes; ours are a source's key, hashed.
fn id(key: &str) -> ImageId {
    rune_sha::sha256(key.as_bytes())
}

impl Shared {
    fn land(&mut self, key: String, bytes: Vec<u8>) {
        let Some(cache) = &self.cache else { return };
        self.fetched.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), Fetched::read(&bytes));
        let image = cache.load_keyed(id(&key), bytes);
        self.pending.push(image.clone());
        self.loaded.insert(key, image);
    }

    /// The picture under `key`, asking Rune to `fetch` it the first time. It fetches at most four
    /// at once on threads of their own, the ones on screen first. Offline (or before the cache is
    /// there) nothing is asked for, so nothing is remembered either.
    fn ask(&mut self, key: String, offline: bool, fetch: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) -> Option<Image> {
        if let Some(image) = self.loaded.get(&key) {
            return Some(image.clone());
        }
        if offline {
            return None;
        }
        let image =
            self.cache.as_ref()?.fetch_keyed(id(&key), move |_| fetch().map(Arc::from).ok_or_else(|| ImageError("the picture couldn't be fetched".into())));
        self.pending.push(image.clone());
        self.loaded.insert(key, image.clone());
        Some(image)
    }

    fn ask_source(&mut self, source: ImageSource, offline: bool) -> Option<Image> {
        self.ask(source.key(), offline, move || source.fetch())
    }

    /// `ask` for a changed picture's side: `read` runs once on a fetch thread, and what it came
    /// to is kept for `side_of` to say.
    fn ask_side(&mut self, key: String, offline: bool, read: impl FnOnce() -> Read + Send + 'static) -> Side {
        let (fetched, said) = (self.fetched.clone(), key.clone());
        let image = self.ask(key.clone(), offline, move || {
            let (outcome, bytes) = match read() {
                Read::Bytes(bytes) => (Fetched::read(&bytes), Some(bytes)),
                Read::TooLarge => (Fetched::TooLarge, None),
                Read::Failed(why) => (Fetched::Failed(why), None),
            };
            fetched.lock().unwrap_or_else(|e| e.into_inner()).insert(said, outcome);
            bytes
        });
        side_of(image.as_ref(), self.fetched.lock().unwrap_or_else(|e| e.into_inner()).get(&key))
    }

    /// Forgets what `key` came to, so the next ask fetches it again.
    fn forget(&mut self, key: &str) {
        self.fetched.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
        let Some(image) = self.loaded.remove(key) else { return };
        self.pending.retain(|waiting| waiting.id() != image.id());
        if let Some(cache) = &self.cache {
            cache.evict(image.id());
        }
    }
}

/// One side of a changed picture, asking for it the first time: `source` is fetched once, a few
/// at a time with the pictures in comments, and what it came to is remembered until `retry`.
pub fn side(s: &App, source: &ImageSource) -> Side {
    let read = source.clone();
    s.images.shared.borrow_mut().ask_side(source.key(), s.images.offline, move || read.read())
}

/// What `side` would say without asking for anything: a side nobody has asked for yet is on its
/// way as far as its row can tell, and is fetched once the row is seen.
pub fn peek(s: &App, source: &ImageSource) -> Side {
    let shared = s.images.shared.borrow();
    let key = source.key();
    match shared.loaded.get(&key) {
        Some(image) => side_of(Some(image), shared.fetched.lock().unwrap_or_else(|e| e.into_inner()).get(&key)),
        None if s.images.offline => Side::Offline,
        None => Side::Loading,
    }
}

/// Fetches a side again that failed, was too large or wasn't a picture.
pub fn retry(s: &mut App, source: &ImageSource) {
    s.images.shared.borrow_mut().forget(&source.key());
}

/// The picture of `source` once it has arrived and decoded, without asking for it.
pub fn ready_source(s: &App, source: &ImageSource) -> Option<Image> {
    s.images.shared.borrow().loaded.get(&source.key()).filter(|image| image.is_ready() && image.error().is_none() && image.size().is_some()).cloned()
}

/// Whether `source` has no picture and won't get one, as `lost` says it for a comment's picture.
pub fn lost_source(s: &App, source: &ImageSource) -> bool {
    match s.images.shared.borrow().loaded.get(&source.key()) {
        Some(image) => image.error().is_some(),
        None => s.images.offline,
    }
}

/// The checks behind a picture's see-through parts: two squares by two, to tile. None before the
/// cache is there.
pub fn checks(s: &App, dark: bool) -> Option<Pixels> {
    let mut shared = s.images.shared.borrow_mut();
    if shared.checks[dark as usize].is_none() {
        let (a, b) = if dark { ([0x2b, 0x2b, 0x2e, 0xff], [0x3a, 0x3a, 0x3e, 0xff]) } else { ([0xff, 0xff, 0xff, 0xff], [0xe3, 0xe3, 0xe6, 0xff]) };
        let bytes: Vec<u8> = [a, b, b, a].concat();
        shared.checks[dark as usize] = Some(shared.cache.as_ref()?.rgba(2, 2, bytes));
    }
    shared.checks[dark as usize].as_ref().map(|image| image.pixels().clone())
}

/// What the markdown view calls for each picture: the image, asking for it the first time. It
/// draws nothing until it has arrived and decoded, and never does if that failed.
pub fn lookup(s: &App) -> impl Fn(&str, Option<&str>) -> Option<Image> + 'static {
    let shared = s.images.shared.clone();
    let offline = s.images.offline;
    move |src, base| shared.borrow_mut().ask_source(ImageSource::resolve(src, base)?, offline)
}

/// Asks for `src` ahead of its markdown being drawn, as the viewer does for a gallery's pictures
/// in comments not scrolled to yet.
pub fn want(s: &App, src: &str, base: Option<&str>) {
    let Some(source) = ImageSource::resolve(src, base) else { return };
    s.images.shared.borrow_mut().ask_source(source, s.images.offline);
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
    match s.images.shared.borrow().loaded.get(&source.key()) {
        Some(image) => image.error().is_some(),
        None => s.images.offline,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::*;

    const PICTURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="6"><rect width="8" height="6" fill="#2a7"/></svg>"##;

    fn connected() -> Images {
        let mut images = Images::default();
        images.connect(Arc::new(|| {}));
        images
    }

    /// Polls until `key`'s picture is decoded or given up on, as the frame loop does on each wake.
    fn settle(images: &mut Images, key: &str) -> Image {
        let image = images.shared.borrow().loaded.get(key).cloned().expect("asked for");
        let started = Instant::now();
        while !settled(&image) {
            assert!(started.elapsed() < Duration::from_secs(20), "the picture never settled");
            std::thread::sleep(Duration::from_millis(2));
        }
        image
    }

    fn ask(images: &Images, key: &str, fetches: &Arc<AtomicUsize>, bytes: Option<&'static str>) -> Option<Image> {
        let fetches = fetches.clone();
        images.shared.borrow_mut().ask(key.into(), images.offline, move || {
            fetches.fetch_add(1, Ordering::SeqCst);
            bytes.map(|b| b.as_bytes().to_vec())
        })
    }

    #[test]
    fn a_picture_is_fetched_once_and_poll_says_when_it_lands() {
        let mut images = connected();
        let fetches = Arc::new(AtomicUsize::new(0));
        assert!(!images.poll(), "nothing asked for, nothing arrived");
        let first = ask(&images, "web|a", &fetches, Some(PICTURE)).expect("a picture on its way");
        let image = settle(&mut images, "web|a");
        assert!(image.error().is_none() && image.size().is_some(), "decoded");
        assert!(images.poll(), "the view hears that it arrived");
        assert!(!images.poll(), "once");
        // Every later draw gets the same picture without another download.
        let again = ask(&images, "web|a", &fetches, Some(PICTURE)).unwrap();
        assert_eq!(again.id(), first.id());
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_failed_fetch_is_remembered_and_not_tried_again() {
        let mut images = connected();
        let fetches = Arc::new(AtomicUsize::new(0));
        ask(&images, "web|gone", &fetches, None);
        let image = settle(&mut images, "web|gone");
        assert!(image.error().is_some());
        assert!(images.poll(), "the view hears that it won't come");
        // The view asks again on every repaint.
        for _ in 0..3 {
            let again = ask(&images, "web|gone", &fetches, Some(PICTURE)).unwrap();
            assert!(again.error().is_some());
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
        assert!(!images.poll());
    }

    #[test]
    fn bytes_that_are_no_picture_count_as_failed() {
        let mut images = connected();
        let fetches = Arc::new(AtomicUsize::new(0));
        ask(&images, "web|junk", &fetches, Some("<html>not found</html>"));
        assert!(settle(&mut images, "web|junk").error().is_some());
        ask(&images, "web|junk", &fetches, Some(PICTURE));
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn offline_nothing_is_fetched_and_a_preloaded_picture_still_shows() {
        let mut images = connected();
        images.offline = true;
        let fetches = Arc::new(AtomicUsize::new(0));
        assert!(ask(&images, "web|a", &fetches, Some(PICTURE)).is_none());
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(fetches.load(Ordering::SeqCst), 0);
        assert!(images.shared.borrow().loaded.is_empty(), "so it can be fetched once online");

        let source = ImageSource::Web("https://example.invalid/shot.svg".into());
        images.preload(&source, PICTURE.as_bytes().to_vec());
        let image = settle(&mut images, &source.key());
        assert!(image.error().is_none() && image.size().is_some(), "decoded");
        assert!(images.poll());
        // And it's the one a fetch for the same source would have made.
        assert_eq!(ask(&images, &source.key(), &fetches, None).map(|i| i.id()), Some(image.id()));
        assert_eq!(fetches.load(Ordering::SeqCst), 0);
    }

    const KEY: &str = "file|gitlab||fieldnotes/ledger|5e1f0a|assets/logo.svg";

    /// Asks for a changed picture's side whose read answers `read`, counting the reads.
    fn ask_side(images: &Images, reads: &Arc<AtomicUsize>, read: Read) -> Side {
        let reads = reads.clone();
        images.shared.borrow_mut().ask_side(KEY.into(), images.offline, move || {
            reads.fetch_add(1, Ordering::SeqCst);
            read
        })
    }

    /// What the side is once its fetch has settled, asked again as the next repaint does.
    fn settled_side(images: &mut Images, reads: &Arc<AtomicUsize>) -> Side {
        settle(images, KEY);
        ask_side(images, reads, Read::Failed("asked twice".into()))
    }

    #[test]
    fn a_side_is_loading_until_its_bytes_arrive_and_decode_and_then_says_its_sizes() {
        let mut images = connected();
        let reads = Arc::new(AtomicUsize::new(0));
        // The first ask starts the fetch; whatever it finds, the row has nothing to draw yet or
        // has the picture, never a failure.
        assert!(matches!(ask_side(&images, &reads, Read::Bytes(PICTURE.as_bytes().to_vec())), Side::Loading | Side::Ready { .. }));
        match settled_side(&mut images, &reads) {
            Side::Ready { size, bytes, text_lost, .. } => {
                assert_eq!(size, [8.0, 6.0], "an SVG's size as it's written, not as it's drawn");
                assert_eq!(bytes, Some(PICTURE.len()));
                assert!(!text_lost);
            }
            _ => panic!("the picture arrived"),
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1, "read once, however often it's drawn");
        assert!(images.poll(), "the row hears that it arrived");
    }

    #[test]
    fn a_side_that_fails_is_too_large_or_is_no_picture_says_which_and_is_not_read_again() {
        let cases: [(Read, fn(&Side) -> bool); 3] = [
            (Read::Failed("404 Not Found".into()), |side| matches!(side, Side::Failed(why) if why == "404 Not Found")),
            (Read::TooLarge, |side| matches!(side, Side::TooLarge)),
            (Read::Bytes(b"placeholder\n".to_vec()), |side| matches!(side, Side::NotPicture)),
        ];
        for (read, is) in cases {
            let mut images = connected();
            let reads = Arc::new(AtomicUsize::new(0));
            ask_side(&images, &reads, read);
            assert!(is(&settled_side(&mut images, &reads)));
            for _ in 0..3 {
                assert!(is(&ask_side(&images, &reads, Read::Bytes(PICTURE.as_bytes().to_vec()))));
            }
            std::thread::sleep(Duration::from_millis(30));
            assert_eq!(reads.load(Ordering::SeqCst), 1, "what failed is remembered");
        }
    }

    #[test]
    fn trying_again_reads_a_failed_side_once_more() {
        let mut images = connected();
        let reads = Arc::new(AtomicUsize::new(0));
        ask_side(&images, &reads, Read::Failed("timed out".into()));
        assert!(matches!(settled_side(&mut images, &reads), Side::Failed(_)));
        images.shared.borrow_mut().forget(KEY);
        assert!(matches!(ask_side(&images, &reads, Read::Bytes(PICTURE.as_bytes().to_vec())), Side::Loading | Side::Ready { .. }));
        assert!(matches!(settled_side(&mut images, &reads), Side::Ready { .. }));
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn offline_a_side_is_never_read() {
        let mut images = connected();
        images.offline = true;
        let reads = Arc::new(AtomicUsize::new(0));
        assert!(matches!(ask_side(&images, &reads, Read::Bytes(PICTURE.as_bytes().to_vec())), Side::Offline));
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(reads.load(Ordering::SeqCst), 0);
        assert!(images.shared.borrow().loaded.is_empty(), "so it can be read once online");
    }

    #[test]
    fn an_svg_with_text_in_it_says_the_text_is_lost() {
        let plain = Fetched::read(PICTURE.as_bytes());
        assert_eq!(plain, Fetched::Bytes { len: PICTURE.len(), text_lost: false });
        let worded = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="6"><text x="1" y="5">hi</text></svg>"##;
        assert_eq!(Fetched::read(worded.as_bytes()), Fetched::Bytes { len: worded.len(), text_lost: true });
        // A PNG that happens to hold those letters is no SVG.
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&[0; 5000]);
        png.extend_from_slice(b"<text");
        assert_eq!(Fetched::read(&png), Fetched::Bytes { len: png.len(), text_lost: false });
    }

    #[test]
    fn a_picture_put_in_before_the_cache_is_decoded_once_it_is_there() {
        let mut images = Images::default();
        let source = ImageSource::Web("https://example.invalid/early.svg".into());
        images.preload(&source, PICTURE.as_bytes().to_vec());
        assert!(images.shared.borrow().loaded.is_empty());
        images.connect(Arc::new(|| {}));
        assert!(settle(&mut images, &source.key()).size().is_some(), "decoded");
    }
}
