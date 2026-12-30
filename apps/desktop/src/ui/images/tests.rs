use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::*;

const PICTURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="6"><rect width="8" height="6" fill="#2a7"/></svg>"##;
const BIG_PICTURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="100"><rect width="160" height="100" fill="#2a7"/></svg>"##;

fn connected() -> Images {
    let mut images = Images::default();
    images.connect(Arc::new(|| {}));
    images
}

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
    assert_eq!(ask(&images, &source.key(), &fetches, None).map(|i| i.id()), Some(image.id()));
    assert_eq!(fetches.load(Ordering::SeqCst), 0);
}

const KEY: &str = "file|gitlab||fieldnotes/ledger|5e1f0a|assets/logo.svg";

fn ask_side(images: &Images, reads: &Arc<AtomicUsize>, read: Read) -> Side {
    let reads = reads.clone();
    images.shared.borrow_mut().ask_side(KEY.into(), images.offline, move || {
        reads.fetch_add(1, Ordering::SeqCst);
        read
    })
}

fn settled_side(images: &mut Images, reads: &Arc<AtomicUsize>) -> Side {
    settle(images, KEY);
    ask_side(images, reads, Read::Failed("asked twice".into()))
}

#[test]
fn a_side_is_loading_until_its_bytes_arrive_and_decode_and_then_says_its_sizes() {
    let mut images = connected();
    let reads = Arc::new(AtomicUsize::new(0));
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

#[test]
fn pictures_used_by_any_on_screen_request_stay_even_over_budget() {
    let mut images = connected();
    let fetches = Arc::new(AtomicUsize::new(0));
    let keys = [
        "web|https://example.invalid/req0.svg",
        "web|https://example.invalid/req1.svg",
        "web|https://example.invalid/req2.svg",
        "web|https://example.invalid/req3.svg",
    ];
    let requests = ["req-0", "req-1", "req-2", "req-3"];
    for (key, request) in keys.iter().zip(requests) {
        ask(&images, key, &fetches, Some(PICTURE));
        images.shared.borrow_mut().touch(key, Some(request));
        settle(&mut images, key);
    }
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&requests);
    images.poll();
    for key in keys {
        assert!(images.shared.borrow().loaded.contains_key(key), "{key} is used by a request on screen");
    }
    images.visible(&requests[..3]);
    images.poll();
    let shared = images.shared.borrow();
    for key in &keys[..3] {
        assert!(shared.loaded.contains_key(*key), "{key} is still on screen");
    }
    assert!(!shared.loaded.contains_key(keys[3]), "the request that left lets its picture go");
}

#[test]
fn a_failed_picture_is_remembered_and_eviction_drops_its_metadata() {
    let mut images = connected();
    let fetches = Arc::new(AtomicUsize::new(0));
    let failed = "web|https://example.invalid/gone.svg";
    ask(&images, failed, &fetches, None);
    assert!(settle(&mut images, failed).error().is_some());
    let ok_key = "file|gitlab||fieldnotes/ledger|sha|ok.svg";
    let reads = Arc::new(AtomicUsize::new(0));
    {
        let reads = reads.clone();
        let _ = images.shared.borrow_mut().ask_side_for(ok_key.into(), false, None, move || {
            reads.fetch_add(1, Ordering::SeqCst);
            Read::Bytes(PICTURE.as_bytes().to_vec())
        });
    }
    assert!(settle(&mut images, ok_key).is_ready());
    assert!(images.shared.borrow().fetched_of(ok_key).is_some());
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&[]);
    images.poll();
    {
        let shared = images.shared.borrow();
        assert!(!shared.loaded.contains_key(ok_key), "the successful picture went over budget");
        assert!(shared.fetched_of(ok_key).is_none(), "and its fetched metadata went too");
        assert!(shared.loaded.contains_key(failed), "the failure stays remembered");
    }
    assert!(ask(&images, failed, &fetches, Some(PICTURE)).unwrap().error().is_some());
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(fetches.load(Ordering::SeqCst), 1, "not fetched again");
    assert_eq!(reads.load(Ordering::SeqCst), 1, "not read again");
}

#[test]
fn a_slow_pending_picture_survives_leaving_and_returning() {
    let mut images = connected();
    let fetches = Arc::new(AtomicUsize::new(0));
    let key = "web|https://example.invalid/slow.svg";
    let first = {
        let fetches = fetches.clone();
        images.shared.borrow_mut().ask(key.into(), false, move || {
            fetches.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_secs(3));
            Some(PICTURE.as_bytes().to_vec())
        })
    }
    .expect("a picture on its way");
    images.shared.borrow_mut().touch(key, Some("req-a"));
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&["req-a"]);
    images.poll();
    images.visible(&["req-b"]);
    images.poll();
    {
        let shared = images.shared.borrow();
        assert!(shared.loaded.contains_key(key), "a pending picture is not evicted");
        assert_eq!(shared.loaded.get(key).unwrap().id(), first.id());
    }
    let again = ask(&images, key, &fetches, Some(PICTURE)).expect("still remembered");
    assert_eq!(again.id(), first.id());
    images.shared.borrow_mut().touch(key, Some("req-a"));
    images.visible(&["req-a"]);
    images.poll();
    let image = settle(&mut images, key);
    assert!(image.is_ready() && image.error().is_none());
    images.poll();
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
    assert!(images.shared.borrow().loaded.contains_key(key), "the request on screen keeps it");
}

#[test]
fn an_evicted_web_picture_returns_online_without_fetching_again() {
    let mut images = connected();
    let fetches = Arc::new(AtomicUsize::new(0));
    let key = "web|https://example.invalid/online-return.svg";
    let first = ask(&images, key, &fetches, Some(PICTURE)).expect("asked for");
    let first_id = first.id();
    assert!(settle(&mut images, key).is_ready());
    drop(first);
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&[]);
    images.poll();
    assert!(!images.shared.borrow().loaded.contains_key(key), "evicted over budget");
    images.visible(&["req"]);
    let again = ask(&images, key, &fetches, Some(PICTURE)).expect("encoded bytes reused online");
    assert_eq!(again.id(), first_id);
    images.shared.borrow_mut().touch(key, Some("req"));
    assert!(settle(&mut images, key).is_ready());
    assert_eq!(fetches.load(Ordering::SeqCst), 1, "no fetch online after eviction");
    images.poll();
    assert!(images.shared.borrow().loaded.contains_key(key), "still on screen");
}

#[test]
fn an_evicted_web_picture_returns_offline_without_fetching_again() {
    let mut images = connected();
    let fetches = Arc::new(AtomicUsize::new(0));
    let key = "web|https://example.invalid/return.svg";
    let first = ask(&images, key, &fetches, Some(PICTURE)).expect("asked for");
    let first_id = first.id();
    assert!(settle(&mut images, key).is_ready());
    drop(first);
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&[]);
    images.poll();
    assert!(!images.shared.borrow().loaded.contains_key(key), "evicted over budget");
    assert!(images.shared.borrow().fetched_of(key).is_none(), "metadata went with it");
    images.offline = true;
    images.visible(&["req"]);
    let again = ask(&images, key, &fetches, Some(PICTURE)).expect("encoded bytes kept for offline");
    assert_eq!(again.id(), first_id);
    images.shared.borrow_mut().touch(key, Some("req"));
    assert!(settle(&mut images, key).is_ready());
    assert_eq!(fetches.load(Ordering::SeqCst), 1, "no fetch offline");
    assert_eq!(images.shared.borrow().fetched_of(key), Some(Fetched::Bytes { len: PICTURE.len(), text_lost: false }));
    assert!(images.poll());
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
    assert!(images.shared.borrow().loaded.contains_key(key), "still on screen");
}

#[test]
fn an_evicted_file_side_returns_offline_with_its_metadata() {
    let mut images = connected();
    let key = "file|gitlab||fieldnotes/ledger|sha|offline.svg";
    let reads = Arc::new(AtomicUsize::new(0));
    {
        let reads = reads.clone();
        let _ = images.shared.borrow_mut().ask_side_for(key.into(), false, Some("req"), move || {
            reads.fetch_add(1, Ordering::SeqCst);
            Read::Bytes(PICTURE.as_bytes().to_vec())
        });
    }
    assert!(settle(&mut images, key).is_ready());
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&[]);
    images.poll();
    assert!(!images.shared.borrow().loaded.contains_key(key), "evicted over budget");
    assert!(images.shared.borrow().fetched_of(key).is_none(), "metadata went with it");
    images.offline = true;
    images.visible(&["req"]);
    {
        let reads = reads.clone();
        let side = images.shared.borrow_mut().ask_side_for(key.into(), images.offline, Some("req"), move || {
            reads.fetch_add(1, Ordering::SeqCst);
            Read::Failed("should not be read".into())
        });
        assert!(matches!(side, Side::Loading | Side::Ready { .. }));
    }
    assert!(settle(&mut images, key).is_ready());
    assert_eq!(reads.load(Ordering::SeqCst), 1, "not read again offline");
    assert_eq!(images.shared.borrow().fetched_of(key), Some(Fetched::Bytes { len: PICTURE.len(), text_lost: false }));
    images.poll();
    assert!(images.shared.borrow().loaded.contains_key(key), "still on screen");
}

#[test]
fn an_avatar_is_scaled_and_kept_apart_from_the_picture_with_the_same_url() {
    let mut images = connected();
    let fetches = Arc::new(AtomicUsize::new(0));
    let source = ImageSource::Web("https://example.invalid/avatar.svg".into());
    let key = source.key();
    let avatar_key = format!("avatar|{key}");
    let unscaled = ask(&images, &key, &fetches, Some(PICTURE)).expect("picture");
    assert!(settle(&mut images, &key).is_ready());
    let avatar = {
        let fetches = fetches.clone();
        images.shared.borrow_mut().avatar(source.clone(), false, move || {
            fetches.fetch_add(1, Ordering::SeqCst);
            Some(PICTURE.as_bytes().to_vec())
        })
    }
    .expect("avatar");
    assert!(settle(&mut images, &avatar_key).is_ready());
    assert_ne!(avatar.id(), unscaled.id(), "the avatar is its own scaled decode");
    let other_source = ImageSource::Web("https://example.invalid/avatar-other.svg".into());
    let other_key = format!("avatar|{}", other_source.key());
    let other = {
        let fetches = fetches.clone();
        images.shared.borrow_mut().avatar(other_source, false, move || {
            fetches.fetch_add(1, Ordering::SeqCst);
            Some(PICTURE.as_bytes().to_vec())
        })
    }
    .expect("another avatar");
    assert!(settle(&mut images, &other_key).is_ready());
    assert_ne!(other.id(), avatar.id(), "same bytes under another URL are another avatar");
    assert_eq!(fetches.load(Ordering::SeqCst), 3);
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&[]);
    images.poll();
    let shared = images.shared.borrow();
    assert!(!shared.loaded.contains_key(&key), "the unscaled picture went over budget");
    assert!(shared.loaded.contains_key(&avatar_key), "the avatar is outside the budget");
    assert!(shared.loaded.contains_key(&other_key), "every avatar is kept");
    assert!(!shared.order.contains(&avatar_key), "avatars have no eviction order");
}

#[test]
fn a_failed_avatar_is_remembered_and_not_fetched_again() {
    let mut images = connected();
    let fetches = Arc::new(AtomicUsize::new(0));
    let source = ImageSource::Web("https://example.invalid/missing-avatar.svg".into());
    let key = format!("avatar|{}", source.key());
    {
        let fetches = fetches.clone();
        let _ = images.shared.borrow_mut().avatar(source.clone(), false, move || {
            fetches.fetch_add(1, Ordering::SeqCst);
            None
        });
    }
    assert!(settle(&mut images, &key).error().is_some());
    for _ in 0..3 {
        let again = images.shared.borrow_mut().avatar(source.clone(), false, {
            let fetches = fetches.clone();
            move || {
                fetches.fetch_add(1, Ordering::SeqCst);
                Some(PICTURE.as_bytes().to_vec())
            }
        });
        assert!(again.expect("remembered").error().is_some());
    }
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(fetches.load(Ordering::SeqCst), 1, "not fetched again");
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&[]);
    images.poll();
    assert!(images.shared.borrow().loaded.contains_key(&key), "the failed avatar is retained");
}

#[test]
fn an_evicted_web_picture_keeps_a_small_preview_with_its_original_size_while_it_redecodes() {
    let mut images = connected();
    let fetches = Arc::new(AtomicUsize::new(0));
    let key = "web|https://example.invalid/big-preview.svg";
    let picture = ask(&images, key, &fetches, Some(BIG_PICTURE)).expect("asked for");
    let original = settle(&mut images, key).size().expect("decoded size");
    assert!(original[0].max(original[1]) > PREVIEW_EDGE, "{original:?}");
    drop(picture);
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&[]);
    images.poll();
    assert!(!images.shared.borrow().loaded.contains_key(key), "evicted");
    let preview = {
        let shared = images.shared.borrow();
        let preview = shared.previews.get(key).expect("preview stored on eviction");
        assert_eq!(preview.original, original, "original size kept");
        preview.image.clone()
    };
    preview.wait().expect("preview ready");
    let size = preview.size().expect("preview size");
    assert!(size[0].max(size[1]) <= PREVIEW_EDGE, "{size:?}");
    assert!(size[0] * size[1] <= 4096, "{size:?}");
    let preview_id = preview.id();
    let (held, wait) = std::sync::mpsc::channel::<()>();
    let pending = {
        let shared = images.shared.borrow();
        let cache = shared.cache.as_ref().expect("cache");
        cache.fetch_keyed(id(key), move |_| {
            let _ = wait.recv();
            Err(ImageError("never fetched".into()))
        })
    };
    assert!(!pending.is_ready() && pending.error().is_none());
    let shared = images.shared.borrow();
    let shown = shared.preview_for_lookup(key, Some(&pending)).expect("pending re-decode shows preview");
    assert_eq!(shown.id(), preview_id);
    assert_eq!(shared.previews.get(key).map(|preview| preview.original), Some(original));
    drop(shared);
    drop(held);
}

#[test]
fn encoded_bytes_are_capped_fifo_while_loaded_and_preview_pictures_stay_useful() {
    let mut images = connected();
    let fetches = Arc::new(AtomicUsize::new(0));
    let old = "web|https://example.invalid/encoded-old.svg";
    let screen = "web|https://example.invalid/encoded-screen.svg";
    let new = "web|https://example.invalid/encoded-new.svg";
    images.shared.borrow_mut().encoded_budget = Some(BIG_PICTURE.len());
    let old_pic = ask(&images, old, &fetches, Some(BIG_PICTURE)).expect("old");
    let original = settle(&mut images, old).size().expect("decoded size");
    drop(old_pic);
    images.poll();
    let screen_pic = ask(&images, screen, &fetches, Some(BIG_PICTURE)).expect("screen");
    assert!(settle(&mut images, screen).is_ready());
    drop(screen_pic);
    images.poll();
    let new_pic = ask(&images, new, &fetches, Some(BIG_PICTURE)).expect("new");
    assert!(settle(&mut images, new).is_ready());
    drop(new_pic);
    images.poll();
    {
        let shared = images.shared.borrow();
        assert_eq!(shared.encoded.len(), 1, "only the newest encoded copy stays");
        assert!(shared.encoded.contains_key(new), "newest kept");
        assert_eq!(shared.encoded_order, vec![new.to_string()], "no dangling or duplicate order");
        assert!(shared.loaded.contains_key(old) && shared.loaded.contains_key(screen) && shared.loaded.contains_key(new), "copies only: loaded untouched");
    }
    images.shared.borrow_mut().touch(screen, Some("req"));
    images.shared.borrow_mut().budget = Some(1);
    images.visible(&["req"]);
    images.poll();
    {
        let shared = images.shared.borrow();
        assert!(shared.loaded.contains_key(screen), "on-screen decoded picture remains");
        let shown = shared.loaded.get(screen).expect("on-screen");
        assert!(shown.is_ready() && shown.error().is_none());
        assert_eq!(shown.size(), Some(original), "on-screen keeps full resolution");
        assert!(!shared.loaded.contains_key(old), "oldest decoded picture evicted");
        assert!(!shared.loaded.contains_key(new), "newest decoded picture evicted");
        assert!(shared.previews.contains_key(old), "oldest preview kept");
        assert!(shared.previews.contains_key(new), "newest preview kept");
    }
    images.offline = true;
    let old_again = {
        let fetches = fetches.clone();
        images.shared.borrow_mut().ask(old.into(), true, move || {
            fetches.fetch_add(1, Ordering::SeqCst);
            Some(BIG_PICTURE.as_bytes().to_vec())
        })
    };
    assert!(old_again.is_none(), "no full bytes offline");
    let old_preview = images.shared.borrow().previews.get(old).expect("old preview stored").image.clone();
    old_preview.wait().expect("old preview ready");
    {
        let shared = images.shared.borrow();
        let preview = shared.preview_for_lookup(old, None).expect("preview still shown offline");
        assert!(preview.is_ready() && preview.error().is_none());
        assert_eq!(shared.previews.get(old).map(|preview| preview.original), Some(original));
        assert!(!shared.loaded.contains_key(old), "ready/lost see no full picture");
    }
    let _ = ask(&images, new, &fetches, Some(BIG_PICTURE)).expect("newest from encoded bytes");
    let new_ready = settle(&mut images, new);
    assert!(new_ready.is_ready() && new_ready.size() == Some(original), "full resolution");
    drop(new_ready);
    assert_eq!(fetches.load(Ordering::SeqCst), 3, "no new fetch offline");
    images.poll();
    {
        let shared = images.shared.borrow();
        assert_eq!(shared.encoded_order, vec![new.to_string()], "redecoding does not duplicate order");
    }
    let new_source = ImageSource::Web("https://example.invalid/encoded-new.svg".into());
    images.preload(&new_source, BIG_PICTURE.as_bytes().to_vec());
    assert!(!images.shared.borrow().previews.contains_key(new), "replacement clears stale preview");
    assert!(settle(&mut images, new).is_ready());
    images.poll();
    {
        let shared = images.shared.borrow();
        assert_eq!(shared.encoded_order, vec![new.to_string()], "replacement leaves one order entry");
        assert_eq!(shared.encoded.len(), 1);
    }
    images.offline = false;
    let old_failed = ask(&images, old, &fetches, None).expect("failed refetch remembered");
    assert!(settle(&mut images, old).error().is_some());
    images.poll();
    {
        let shared = images.shared.borrow();
        let image = shared.loaded.get(old).expect("failed full image loaded");
        assert!(image.error().is_some(), "ready/lost see the failure");
        let preview = shared.preview_for_lookup(old, Some(image)).expect("preview survives refetch failure");
        preview.wait().expect("preview ready");
        assert!(preview.error().is_none());
        assert!(shared.previews.contains_key(old), "preview is not removed by refetch failure");
    }
    let bad = "web|https://example.invalid/encoded-fail.svg";
    let bad_image = ask(&images, bad, &fetches, None).expect("failed fetch remembered");
    assert!(settle(&mut images, bad).error().is_some());
    images.poll();
    {
        let shared = images.shared.borrow();
        assert!(!shared.encoded.contains_key(bad));
        assert!(!shared.encoded_order.contains(&bad.to_string()), "no dangling order after failure");
    }
    images.shared.borrow_mut().forget(old);
    images.shared.borrow_mut().forget(new);
    {
        let shared = images.shared.borrow();
        assert!(shared.encoded_order.is_empty(), "no dangling order after forget");
        assert!(shared.encoded.is_empty());
        assert!(!shared.previews.contains_key(old));
        assert!(!shared.previews.contains_key(new));
    }
    drop(old_failed);
    drop(bad_image);
}

#[test]
fn a_picture_larger_than_the_offline_budget_leaves_the_other_copies_alone() {
    let small = "web|https://example.invalid/small-copy.svg";
    let big = "web|https://example.invalid/big-copy.svg";
    let check = |images: &mut Images, fetches: &Arc<AtomicUsize>, big_source: Option<&ImageSource>| {
        images.shared.borrow_mut().encoded_budget = Some(PICTURE.len());
        let small_pic = ask(images, small, fetches, Some(PICTURE)).expect("small asked");
        assert!(settle(images, small).is_ready());
        drop(small_pic);
        images.poll();
        if let Some(source) = big_source {
            images.preload(source, BIG_PICTURE.as_bytes().to_vec());
        } else {
            let big_pic = ask(images, big, fetches, Some(BIG_PICTURE)).expect("big asked");
            drop(big_pic);
        }
        let big_pic = settle(images, big);
        assert!(big_pic.is_ready() && big_pic.error().is_none() && big_pic.size().is_some(), "big shown sharp");
        drop(big_pic);
        images.poll();
        {
            let shared = images.shared.borrow();
            assert!(shared.encoded.contains_key(small), "small copy still kept");
            assert!(shared.encoded_order.contains(&small.to_string()));
            assert!(!shared.encoded.contains_key(big), "big copy not kept");
            assert!(!shared.encoded_order.contains(&big.to_string()), "big copy not ordered");
        }
        images.shared.borrow_mut().budget = Some(1);
        images.visible(&[]);
        images.poll();
        images.offline = true;
        let again = ask(images, small, fetches, Some(PICTURE)).expect("small back from bytes");
        drop(again);
        let back = settle(images, small);
        assert!(back.is_ready() && back.error().is_none() && back.size().is_some(), "small back sharp");
        drop(back);
        assert!(ask(images, big, fetches, Some(BIG_PICTURE)).is_none(), "no full big offline");
        let preview = images.shared.borrow().previews.get(big).expect("big preview").image.clone();
        preview.wait().expect("big preview ready");
        assert!(images.shared.borrow().preview_for_lookup(big, None).is_some(), "big shown as preview");
    };
    let fetches = Arc::new(AtomicUsize::new(0));
    let mut images = connected();
    check(&mut images, &fetches, None);
    assert_eq!(fetches.load(Ordering::SeqCst), 2, "small and big fetched once each");
    let fetches = Arc::new(AtomicUsize::new(0));
    let mut images = connected();
    let big_source = ImageSource::Web("https://example.invalid/big-copy.svg".into());
    check(&mut images, &fetches, Some(&big_source));
    assert_eq!(fetches.load(Ordering::SeqCst), 1, "only the small one fetched");
}

fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let pixels = rgba.iter().copied().cycle().take((w * h * 4) as usize).collect::<Vec<_>>();
    rune::encode_png_rgba8(w, h, &pixels).expect("png")
}

fn ask_owned(images: &Images, key: &str, fetches: &Arc<AtomicUsize>, bytes: Vec<u8>) -> Option<Image> {
    let fetches = fetches.clone();
    images.shared.borrow_mut().ask(key.into(), images.offline, move || {
        fetches.fetch_add(1, Ordering::SeqCst);
        Some(bytes)
    })
}

#[test]
fn a_picture_that_changed_at_its_address_gets_a_new_preview() {
    let mut images = connected();
    images.shared.borrow_mut().budget = Some(1);
    images.shared.borrow_mut().encoded_budget = Some(0);
    let fetches = Arc::new(AtomicUsize::new(0));
    let key = "web|https://example.invalid/changed.svg";
    let first = ask_owned(&images, key, &fetches, png(16, 12, [220, 40, 40, 255])).expect("first");
    assert!(settle(&mut images, key).is_ready());
    drop(first);
    images.poll();
    let preview_id = {
        let shared = images.shared.borrow();
        let preview = shared.previews.get(key).expect("first preview");
        assert_eq!(preview.original, [16, 12]);
        preview.image.id()
    };
    let second = ask_owned(&images, key, &fetches, png(320, 200, [40, 60, 220, 255])).expect("second");
    assert!(settle(&mut images, key).is_ready());
    drop(second);
    images.poll();
    {
        let shared = images.shared.borrow();
        let preview = shared.previews.get(key).expect("second preview");
        assert_eq!(preview.original, [320, 200], "the latest picture's preview");
        assert_ne!(preview.image.id(), preview_id, "a new preview image");
        assert_eq!(shared.preview_order.iter().filter(|known| known.as_str() == key).count(), 1, "one place in the preview order");
    }
    assert_eq!(fetches.load(Ordering::SeqCst), 2);
}

#[test]
fn a_picture_read_again_from_our_own_copy_keeps_the_same_preview() {
    let mut images = connected();
    images.shared.borrow_mut().budget = Some(1);
    let fetches = Arc::new(AtomicUsize::new(0));
    let key = "web|https://example.invalid/read-again.svg";
    let first = ask(&images, key, &fetches, Some(PICTURE)).expect("asked");
    let first_id = first.id();
    assert!(settle(&mut images, key).is_ready());
    drop(first);
    images.poll();
    let (preview_id, original) = {
        let shared = images.shared.borrow();
        let preview = shared.previews.get(key).expect("preview");
        (preview.image.id(), preview.original)
    };
    let again = ask(&images, key, &fetches, Some(PICTURE)).expect("from kept bytes");
    assert_eq!(again.id(), first_id);
    assert!(settle(&mut images, key).is_ready());
    drop(again);
    images.poll();
    {
        let shared = images.shared.borrow();
        let preview = shared.previews.get(key).expect("same preview");
        assert_eq!(preview.image.id(), preview_id);
        assert_eq!(preview.original, original);
        assert!(preview.image.is_ready(), "ready at once");
    }
    assert_eq!(fetches.load(Ordering::SeqCst), 1, "no fetch");
}

fn ask_for(images: &Images, key: &str, request: &str, fetches: &Arc<AtomicUsize>, bytes: Option<&'static str>) -> Option<Image> {
    let fetches = fetches.clone();
    images.shared.borrow_mut().ask_with(key.into(), false, Some(request), move || {
        fetches.fetch_add(1, Ordering::SeqCst);
        bytes.map(|b| b.as_bytes().to_vec())
    })
}

#[test]
fn letting_go_never_leaves_a_failure_behind() {
    let mut images = connected();
    images.shared.borrow_mut().budget = Some(1);
    let fetches = Arc::new(AtomicUsize::new(0));
    let key = "web|https://example.invalid/let-go.svg";
    for round in 0..200 {
        let asked = ask(&images, key, &fetches, Some(PICTURE)).expect("asked");
        assert!(asked.error().is_none(), "round {round}: no error on asking");
        drop(asked);
        let image = settle(&mut images, key);
        assert!(image.error().is_none(), "round {round}: settled without error");
        drop(image);
        let mut gone = false;
        for poll in 0..20 {
            if (round + poll) % 2 == 0 {
                images.visible(&[]);
            } else {
                images.visible(&["r"]);
            }
            images.poll();
            if !images.shared.borrow().loaded.contains_key(key) {
                gone = true;
                break;
            }
        }
        assert!(gone, "round {round}: let go");
        assert!(!images.shared.borrow().loaded.get(key).is_some_and(|image| image.error().is_some()), "round {round}: no failure left");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(fetches.load(Ordering::SeqCst), 1, "one fetch in all");
}

#[test]
fn a_picture_seen_before_that_fails_to_come_back_is_asked_for_again_on_the_next_visit() {
    let mut images = connected();
    images.shared.borrow_mut().budget = Some(1);
    images.shared.borrow_mut().encoded_budget = Some(0);
    let fetches = Arc::new(AtomicUsize::new(0));
    let key = "web|https://example.invalid/seen.svg";
    let first = ask(&images, key, &fetches, Some(PICTURE)).expect("asked");
    assert!(settle(&mut images, key).is_ready());
    drop(first);
    images.visible(&[]);
    images.poll();
    {
        let shared = images.shared.borrow();
        assert!(!shared.loaded.contains_key(key), "evicted");
        assert!(shared.previews.contains_key(key), "has a preview");
    }
    let failed_fetches = Arc::new(AtomicUsize::new(0));
    let f = failed_fetches.clone();
    let failed = images
        .shared
        .borrow_mut()
        .ask_with(key.into(), false, Some("a"), move || {
            f.fetch_add(1, Ordering::SeqCst);
            None
        })
        .expect("asked again");
    assert!(settle(&mut images, key).error().is_some());
    assert_eq!(failed_fetches.load(Ordering::SeqCst), 1);
    images.visible(&["a"]);
    for _ in 0..10 {
        let f = failed_fetches.clone();
        let again = images
            .shared
            .borrow_mut()
            .ask_with(key.into(), false, Some("a"), move || {
                f.fetch_add(1, Ordering::SeqCst);
                Some(PICTURE.as_bytes().to_vec())
            })
            .expect("remembered");
        assert!(again.error().is_some());
        drop(again);
        images.poll();
    }
    assert_eq!(failed_fetches.load(Ordering::SeqCst), 1, "no more fetches while 'a' stays visible");
    images.visible(&["b"]);
    images.poll();
    images.visible(&["a"]);
    let f = failed_fetches.clone();
    let success = images
        .shared
        .borrow_mut()
        .ask_with(key.into(), false, Some("a"), move || {
            f.fetch_add(1, Ordering::SeqCst);
            Some(PICTURE.as_bytes().to_vec())
        })
        .expect("asked on the next visit");
    drop(success);
    let back = settle(&mut images, key);
    assert!(back.error().is_none() && back.is_ready(), "comes back on the next visit");
    drop(back);
    drop(failed);
    assert_eq!(failed_fetches.load(Ordering::SeqCst), 2, "fetched again on the next visit");

    let never = "web|https://example.invalid/never.svg";
    let never_fetches = Arc::new(AtomicUsize::new(0));
    let f = never_fetches.clone();
    let _ = images
        .shared
        .borrow_mut()
        .ask_with(never.into(), false, Some("a"), move || {
            f.fetch_add(1, Ordering::SeqCst);
            None
        })
        .expect("asked");
    assert!(settle(&mut images, never).error().is_some());
    images.visible(&["b"]);
    images.poll();
    images.visible(&["a"]);
    images.poll();
    let f = never_fetches.clone();
    let again = images
        .shared
        .borrow_mut()
        .ask_with(never.into(), false, Some("a"), move || {
            f.fetch_add(1, Ordering::SeqCst);
            Some(PICTURE.as_bytes().to_vec())
        })
        .expect("remembered");
    assert!(again.error().is_some(), "a failure that never decoded stays remembered");
    assert_eq!(never_fetches.load(Ordering::SeqCst), 1, "not fetched again");
}

#[test]
fn the_copies_of_the_request_just_read_outlast_older_ones() {
    let mut images = connected();
    images.shared.borrow_mut().encoded_budget = Some(2 * PICTURE.len());
    let fetches = Arc::new(AtomicUsize::new(0));
    let a = "web|https://example.invalid/copy-a.svg";
    let b = "web|https://example.invalid/copy-b.svg";
    let c = "web|https://example.invalid/copy-c.svg";

    images.visible(&["a"]);
    let a_pic = ask_for(&images, a, "a", &fetches, Some(PICTURE)).expect("a");
    assert!(settle(&mut images, a).is_ready());
    drop(a_pic);
    images.poll();

    images.visible(&["b"]);
    let b_pic = ask_for(&images, b, "b", &fetches, Some(PICTURE)).expect("b");
    assert!(settle(&mut images, b).is_ready());
    drop(b_pic);
    images.poll();

    images.visible(&["a"]);
    let a_pic = ask_for(&images, a, "a", &fetches, Some(PICTURE)).expect("a again");
    drop(a_pic);
    images.poll();

    images.visible(&["c"]);
    let c_pic = ask_for(&images, c, "c", &fetches, Some(PICTURE)).expect("c");
    assert!(settle(&mut images, c).is_ready());
    drop(c_pic);
    images.poll();
    {
        let shared = images.shared.borrow();
        assert!(shared.encoded.contains_key(a), "a's copy stays");
        assert!(shared.encoded.contains_key(c), "c's copy stays");
        assert!(!shared.encoded.contains_key(b), "b's copy went");
        assert_eq!(shared.encoded_order, vec![a.to_string(), c.to_string()], "a and c in order");
    }

    let mut images = connected();
    images.shared.borrow_mut().encoded_budget = Some(2 * PICTURE.len());
    let fetches = Arc::new(AtomicUsize::new(0));
    images.visible(&["a"]);
    let a_pic = ask_for(&images, a, "a", &fetches, Some(PICTURE)).expect("a");
    assert!(settle(&mut images, a).is_ready());
    drop(a_pic);
    images.poll();
    let b_pic = ask_for(&images, b, "b", &fetches, Some(PICTURE)).expect("b");
    assert!(settle(&mut images, b).is_ready());
    drop(b_pic);
    images.poll();
    {
        let shared = images.shared.borrow();
        assert_eq!(shared.encoded_order, vec![a.to_string(), b.to_string()]);
        assert!(shared.pinned(a), "a is open and visible");
        assert!(!shared.pinned(b), "b is not on screen");
    }
    let c_pic = ask_for(&images, c, "c", &fetches, Some(PICTURE)).expect("c");
    assert!(settle(&mut images, c).is_ready());
    drop(c_pic);
    images.poll();
    {
        let shared = images.shared.borrow();
        assert!(shared.encoded.contains_key(a), "a's copy stays while b's is there");
        assert!(!shared.encoded.contains_key(b), "b's copy is dropped first");
        assert!(shared.encoded.contains_key(c), "c's copy stays");
    }
}

#[test]
#[ignore]
fn a_thousand_pictures_settle_quickly() {
    let mut images = connected();
    let keys: Vec<String> = (0..1000).map(|i| format!("web|https://example.invalid/picture-{i}.svg")).collect();
    for key in &keys {
        let source = ImageSource::Web(key.trim_start_matches("web|").to_string());
        images.preload(&source, PICTURE.as_bytes().to_vec());
    }
    for key in &keys {
        assert!(settle(&mut images, key).is_ready());
    }
    images.poll();
    let mut poll_us = Vec::new();
    let mut asks_us = Vec::new();
    for round in 0..50 {
        let key = format!("web|https://example.invalid/more-{round}.svg");
        let source = ImageSource::Web(key.trim_start_matches("web|").to_string());
        images.preload(&source, PICTURE.as_bytes().to_vec());
        assert!(settle(&mut images, &key).is_ready());
        let started = Instant::now();
        let _ = images.poll();
        poll_us.push(started.elapsed().as_secs_f64() * 1e6);
        let started = Instant::now();
        for j in 0..40 {
            let index = (round * 40 + j) % keys.len();
            let fetches = Arc::new(AtomicUsize::new(0));
            let _ = ask(&images, &keys[index], &fetches, None);
        }
        asks_us.push(started.elapsed().as_secs_f64() * 1e6);
    }
    let summary = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        (values[values.len() / 2], values[0], values[values.len() - 1])
    };
    let (poll_median, poll_min, poll_max) = summary(poll_us);
    let (asks_median, asks_min, asks_max) = summary(asks_us);
    println!("poll us: median {poll_median:.1} min {poll_min:.1} max {poll_max:.1}");
    println!("40 asks us: median {asks_median:.1} min {asks_min:.1} max {asks_max:.1}");
}
