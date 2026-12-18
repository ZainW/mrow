//! Pictures in markdown: asked for while the view is drawn, then fetched a few at a time and
//! decoded by Rune's image cache, off the UI thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Image, ImageCache, ImageError, ImageId, Waker};

use crate::app::App;
use crate::data::images::ImageSource;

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
}

#[derive(Default)]
pub struct Images {
    shared: Rc<RefCell<Shared>>,
    /// Snapshots and benchmarks never touch the network.
    pub offline: bool,
    /// Pictures a scene put in before the cache was there to decode them.
    preloaded: Vec<(String, Vec<u8>)>,
}

impl Images {
    pub fn connect(&mut self, waker: Waker) {
        self.shared.borrow_mut().cache = Some(ImageCache::new(waker));
        for (key, bytes) in std::mem::take(&mut self.preloaded) {
            self.shared.borrow_mut().land(key, bytes);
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
