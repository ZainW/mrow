//! What the Rust app's Rune makes of the pictures Mrow's Blood port is checked with. Built and run
//! by `tools/pictures.py`, against the revision of Rune the app itself is built with, whose source
//! it puts for `@RUNE@`: how an animation's frames are put together isn't public.
//!
//!   pictures draw <svgs> <out>        draws each at 1 and 2 pixels to its own, as sizes and RGBA
//!   pictures figures <rust> <blood>   the lines of data/fixtures/svg/rust.txt
//!   pictures score <rust> <blood>     how far apart two folders of drawings are
//!   pictures motion <files>           the lines of data/fixtures/motion/rune.txt

use std::path::Path;
use std::sync::Arc;

use frames::{ApngFrames, CodecFrames, GifFrames, WebPFrames};
pub use rune_image::{ImageError, ImageLimits};

#[path = "@RUNE@/src/animated/frames.rs"]
#[allow(dead_code)]
mod frames;
#[path = "@RUNE@/src/animated/scan.rs"]
#[allow(dead_code)]
mod scan;

/// What those two ask of the rest of the crate. None of the files here say which way up they are.
mod decode {
    pub fn png_filter_overhead<T>(h: u32, _: T) -> u64 {
        u64::from(h) * 8 + 64
    }
    pub mod orient {
        #[derive(Clone, Copy, PartialEq)]
        pub enum Orientation {
            NoTransforms,
        }
        impl Orientation {
            pub fn from_exif_chunk(_: &[u8]) -> Option<Self> {
                None
            }
        }
    }
}
mod scaled {
    use crate::decode::orient::Orientation;
    pub fn webp_exif_orientation(_: &[u8]) -> Orientation {
        Orientation::NoTransforms
    }
    pub fn png_exif_orientation(_: &[u8]) -> Orientation {
        Orientation::NoTransforms
    }
}

/// `data/images_svg_tests.blood`'s grid. The two must agree.
const GRID: usize = 10;
/// How far a channel may be from the other app's at or beside the same place before the pixel
/// counts as apart: the two work out how much of a pixel an edge covers differently.
const SHADE: u8 = 12;

struct Drawing {
    w: usize,
    h: usize,
    /// Premultiplied, so what can't be seen isn't compared.
    pixels: Vec<[u8; 4]>,
}

fn read(path: &Path) -> Option<Drawing> {
    let b = std::fs::read(path).ok()?;
    let side = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
    let part = |v: u8, a: u8| ((u32::from(v) * u32::from(a) + 127) / 255) as u8;
    let pixels = b[8..].chunks_exact(4).map(|p| [part(p[0], p[3]), part(p[1], p[3]), part(p[2], p[3]), p[3]]);
    Some(Drawing { w: side(0), h: side(4), pixels: pixels.collect() })
}

fn names(dir: &Path, end: &str) -> Vec<String> {
    let files = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
    let mut out: Vec<String> = files.filter_map(|f| f.strip_suffix(end).map(String::from)).collect();
    out.sort();
    out
}

fn draw(svgs: &Path, out: &Path) {
    for name in names(svgs, ".svg") {
        let bytes = std::fs::read(svgs.join(format!("{name}.svg"))).unwrap();
        // Rune draws one it's given no size for at two pixels to its own.
        let (w, h, _) = rune_image::svg_rgba(&bytes, 0).unwrap();
        for scale in [1u32, 2] {
            let (w, h, rgba) = rune_image::svg_rgba(&bytes, w.max(h) * scale / 2).unwrap();
            let file = [&w.to_le_bytes()[..], &h.to_le_bytes(), &rgba].concat();
            std::fs::write(out.join(format!("{name}@{scale}.rgba")), file).unwrap();
        }
    }
}

fn figures(d: &Drawing) -> Vec<u64> {
    let cut = |i: usize, n: usize| i * n / GRID;
    let mut out = vec![];
    for row in 0..GRID {
        for col in 0..GRID {
            let (mut sums, mut n) = ([0u64; 4], 0u64);
            for y in cut(row, d.h)..cut(row + 1, d.h) {
                for x in cut(col, d.w)..cut(col + 1, d.w) {
                    (0..4).for_each(|k| sums[k] += u64::from(d.pixels[y * d.w + x][k]));
                    n += 1;
                }
            }
            out.extend(sums.map(|s| if n == 0 { 0 } else { s * 16 / n }));
        }
    }
    out
}

/// How far the furthest of `ours`' figures is.
fn off(ours: &Drawing, theirs: &Drawing) -> u64 {
    figures(ours).iter().zip(figures(theirs)).map(|(a, b)| a.abs_diff(b)).max().unwrap()
}

/// How many of `ours` are further than `SHADE` from every pixel at or beside them in `theirs`, in
/// ten-thousandths.
fn apart(ours: &Drawing, theirs: &Drawing) -> usize {
    let (w, h) = (ours.w, ours.h);
    let far = (0..w * h).filter(|&i| {
        let (x, y) = (i % w, i / w);
        (0..4).any(|k| {
            let near = (y.saturating_sub(1)..(y + 2).min(h))
                .flat_map(|ny| (x.saturating_sub(1)..(x + 2).min(w)).map(move |nx| ny * w + nx))
                .map(|j| theirs.pixels[j][k]);
            let (lo, hi) = near.fold((255u8, 0u8), |(lo, hi), v| (lo.min(v), hi.max(v)));
            let v = ours.pixels[i][k];
            v < lo.saturating_sub(SHADE) || v > hi.saturating_add(SHADE)
        })
    });
    far.count() * 10_000 / (w * h)
}

/// A file as its line of rune.txt: its frames, how often it plays, and each frame's pixels,
/// hashed, with when it ends.
fn played(path: &Path) -> String {
    let name = path.file_name().unwrap().to_string_lossy();
    let bytes: Arc<[u8]> = std::fs::read(path).unwrap().into();
    let (all, limits) = (bytes.clone(), ImageLimits::new());
    let (mut reel, plays) = match &bytes[..4] {
        b"GIF8" => GifFrames::open(all, limits, false).map(|(f, _, _, p)| (CodecFrames::Gif(f), p)).ok().unwrap(),
        b"RIFF" => {
            let (f, _, _, _, p) = WebPFrames::open(all, limits, false).ok().flatten().unwrap();
            (CodecFrames::WebP(f), p)
        }
        _ => {
            let (f, _, _, _, p) = ApngFrames::open(all, limits, false).ok().flatten().unwrap();
            (CodecFrames::Apng(f), p)
        }
    };
    let (mut count, mut end, mut out) = (0, 0.0, String::new());
    while let Some(Ok(frame)) = reel.next() {
        count += 1;
        end += scan::frame_duration_secs(frame.delay_ms);
        let hash = frame.rgba.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
        out += &format!(" {hash:016x}@{end:.3}");
    }
    // Rune's own cache, which is what the app asks, counts as many.
    let image = rune_image::ImageCache::new(Arc::new(|| {})).load(bytes.clone());
    let _ = image.wait();
    assert_eq!(image.frame_count().max(1), count, "{name}");
    format!("{name} {count} plays={}{out}", if count < 2 { 0 } else { plays.unwrap_or(0) })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let at = |i: usize| Path::new(&args[i]);
    match args[0].as_str() {
        "draw" => draw(at(1), at(2)),
        "figures" => {
            for name in names(at(1), ".rgba") {
                let [d, ours] = [1, 2].map(|i| read(&at(i).join(format!("{name}.rgba"))).unwrap());
                let digits: String = figures(&d).iter().map(|v| format!("{v:03x}")).collect();
                println!("{name} {}x{} {} {digits}", d.w, d.h, off(&ours, &d));
            }
        }
        "motion" => {
            // By their whole names: these files are told apart by their ends too.
            names(at(1), "").iter().for_each(|n| println!("{}", played(&at(1).join(n))));
        }
        "score" => {
            for name in names(at(1), ".rgba") {
                let file = format!("{name}.rgba");
                let theirs = read(&at(1).join(&file)).unwrap();
                match read(&at(2).join(&file)) {
                    Some(ours) if (ours.w, ours.h) == (theirs.w, theirs.h) => {
                        println!("{name} {}", apart(&ours, &theirs));
                    }
                    Some(ours) => println!("{name} size {}x{} for {}x{}", ours.w, ours.h, theirs.w, theirs.h),
                    None => println!("{name} missing"),
                }
            }
        }
        other => panic!("no {other}"),
    }
}
