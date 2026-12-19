//! A changed picture in the Changes tab: its old and new versions compared, where a file with no
//! lines says "No changes to show". Experimental: behind Settings → Experimental → Compare
//! changed pictures (`prefs.experimental_image_diff`); off, the tab lists no row of this kind, so
//! nothing here runs and nothing is fetched.
//!
//! The two sides are files at commits (`ImageSource::File`): where the file was at the commit the
//! changes start from, and where it is at their head. They're read through the forge's CLI by
//! `ui::images`: a few at a time, what failed remembered, nothing at all in a snapshot. A row
//! asks for its sides only once some of it has been on screen: the list builds rows well past
//! the view's edge, and a request that changes a hundred pictures shouldn't fetch the lot. What
//! was fetched is shared, so a request open in two windows fetches once; where a picture's
//! divider and opacity were left is `Views`, by request and file, and the way of comparing is
//! one setting for every picture.
//!
//! The row is `HEIGHT` tall whatever it shows, so nothing under it moves when the pictures land.
//! The one exception is a file that turns out not to be a picture, which gets the notice it would
//! have had.
//!
//! Three views, built from picture elements, rune-kit's `SegmentedControl` and `Slider`, and its
//! headless slider under the swipe's divider. rune-kit's `MediaViewer` has a two-up and a wipe,
//! but it's a surface for reviewing shots: it fits both sides to one aspect ratio (a picture that
//! changed size would be stretched), ← and → step its frames and not its divider, 1, 2, 3 and G
//! are its own keys while it has focus, and it's built for a size in points, which a row of a
//! page doesn't know.

use std::collections::{HashMap, HashSet};

use rune::{Cursor, El, Image, ImageFilter, IntersectionEntry, IntersectionSpec, Tx, col, el, row, text};
use rune_kit::{Callout, Kit, SegmentedControl, Skeleton, Slider, headless};

use super::{Page, Room};
use crate::app::App;
use crate::data::images::{self as pictures, ImageSource};
use crate::data::models::{FileDiff, MergeRequest};
use crate::data::prefs::{self, PictureMode};
use crate::ui::components::action_button;
use crate::ui::icons as I;
use crate::ui::images::{self, Side};
use crate::ui::lightbox::{self, Entry};
use crate::ui::theme::{MEDIUM, Pal, ui};

/// The control over the pictures, the pictures, and their captions under them.
const BAR: f32 = 46.0;
const STAGE: f32 = 280.0;
const FOOT: f32 = 42.0;
/// The row's height, in every state.
pub const HEIGHT: f32 = BAR + STAGE + FOOT;
const PAD: f32 = 14.0;
/// The tallest a picture is drawn.
const ROOM: f32 = STAGE - 2.0 * PAD;
/// A picture smaller than this on its longer side is drawn larger, pixel for pixel, up to it.
const SMALL: f32 = 96.0;
/// One square of the checks behind a picture's see-through parts.
const CHECK: f32 = 8.0;
/// How far an arrow key moves the swipe's divider.
const NUDGE: f32 = 0.02;

/// Whether changed pictures are compared.
pub fn enabled() -> bool {
    prefs::read(|p| p.experimental_image_diff)
}

/// Whether `file`'s change is drawn as pictures once comparing is on: a picture by its name
/// whose diff has no lines (a binary one), and an SVG, whose lines stay under it.
pub fn compares(file: &FileDiff) -> bool {
    pictures::is_picture(file.path()) && (file.lines.is_empty() || pictures::is_svg(file.path()))
}

/// Where a picture's divider and opacity were left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// How far across the frame the swipe's divider is: the old picture shows left of it.
    pub swipe: f32,
    /// How opaque the new picture is over the old.
    pub onion: f32,
}

impl Default for View {
    fn default() -> Self {
        View { swipe: 0.5, onion: 0.5 }
    }
}

/// What's kept of each changed picture, by request and file: its `View` once it was moved, and
/// whether its row has been on screen, which is when its sides are asked for.
#[derive(Default)]
pub struct Views {
    moved: HashMap<String, View>,
    seen: HashSet<String>,
}

impl Views {
    pub fn of(&self, key: &str) -> View {
        self.moved.get(key).copied().unwrap_or_default()
    }

    fn at(&mut self, key: &str) -> &mut View {
        self.moved.entry(key.to_string()).or_default()
    }

    /// Whether `file`'s row in `item` has been on screen.
    #[cfg(test)]
    pub fn seen(&self, item: &MergeRequest, file: &FileDiff) -> bool {
        self.seen.contains(&view_key(item, file))
    }

    /// Leaves `file`'s picture in `item` at `view`, as a drag would have.
    pub fn set(&mut self, item: &MergeRequest, file: &FileDiff, view: View) {
        *self.at(&view_key(item, file)) = view;
    }
}

fn view_key(item: &MergeRequest, file: &FileDiff) -> String {
    format!("{}|{}", item.id, file.id())
}

/// The two sides of `file`: as it was where the changes on screen start, and as it is at their
/// head. An added file has no old side and a deleted one no new. None when the commits aren't
/// known.
pub fn sources(s: &App, item: &MergeRequest, file: &FileDiff) -> Option<(Option<ImageSource>, Option<ImageSource>)> {
    let refs = s.store.diff_refs.get(&item.id)?;
    // A comparison from a checkpoint starts there, not where the branch did.
    let from = match &s.store.scope {
        Some(range) if s.store.scoped(&item.id) => &range.from,
        _ => &refs.base_sha,
    };
    let old = (!file.new_file && !file.old_path.is_empty()).then(|| ImageSource::file(item, &file.old_path, from));
    let new = (!file.deleted_file && !file.new_path.is_empty()).then(|| ImageSource::file(item, &file.new_path, &refs.head_sha));
    (old.is_some() || new.is_some()).then_some((old, new))
}

/// One side, decoded.
#[derive(Clone)]
struct Shown {
    image: Image,
    /// In its own pixels (an SVG's as it's written).
    size: [f32; 2],
    bytes: Option<usize>,
    /// An SVG with text in it, which isn't drawn.
    text_lost: bool,
}

/// What the row shows, from what its sides came to.
#[derive(Clone)]
enum State {
    Loading,
    Ready {
        old: Option<Shown>,
        new: Option<Shown>,
    },
    TooLarge,
    Failed(String),
    /// Not a picture after all, or one that can't be fetched: the notice it would have had.
    Plain,
}

/// The worst of the two decides: a side that failed is said before one still on its way, and
/// the pictures show only when every side there is has arrived.
fn state(old: Option<Side>, new: Option<Side>) -> State {
    let sides = [&old, &new];
    let any = |is: fn(&Side) -> bool| sides.iter().any(|side| side.as_ref().is_some_and(is));
    if let Some(why) = sides.iter().find_map(|side| match side {
        Some(Side::Failed(why)) => Some(why.clone()),
        _ => None,
    }) {
        return State::Failed(why);
    }
    if any(|s| matches!(s, Side::TooLarge)) {
        return State::TooLarge;
    }
    if any(|s| matches!(s, Side::NotPicture | Side::Offline)) || (old.is_none() && new.is_none()) {
        return State::Plain;
    }
    if any(|s| matches!(s, Side::Loading)) {
        return State::Loading;
    }
    let shown = |side: Option<Side>| match side {
        Some(Side::Ready { image, size, bytes, text_lost }) => Some(Shown { image, size, bytes, text_lost }),
        _ => None,
    };
    State::Ready { old: shown(old), new: shown(new) }
}

/// The row of file `f`.
pub(super) fn compare(s: &App, p: &Pal, k: &Kit, page: &Page, f: usize) -> El {
    let (item, file) = (&page.item, &page.files[f]);
    // An SVG's lines are under it either way; anything else says what it always said.
    let plain = || match super::unshown(item, file) {
        Some(why) => super::notice(s, p, page, f, &why, false),
        None => el(),
    };
    let Some((old, new)) = sources(s, item, file) else { return plain() };
    let key = view_key(item, file);
    let lines_follow = !file.lines.is_empty();
    let mut shell =
        col().key(format!("picture-{key}")).w_full().h(HEIGHT).fill(p.paper).border_sides([0.0, 1.0, if lines_follow { 1.0 } else { 0.0 }, 1.0], p.strong_line);
    // Built isn't seen: until some of the row shows, it draws what's already known of its sides
    // (another window may have fetched them) and asks for nothing.
    let seen = s.picture_views.seen.contains(&key);
    if !seen {
        let key = key.clone();
        shell = shell.on_intersection(IntersectionSpec::new(), move |s: &mut App, entry: IntersectionEntry, _: &mut Tx| {
            if entry.is_intersecting {
                s.picture_views.seen.insert(key.clone());
            }
        });
    }
    let look = |source: &ImageSource| if seen { images::side(s, source) } else { images::peek(s, source) };
    let (bar, stage, foot) = match state(old.as_ref().map(look), new.as_ref().map(look)) {
        State::Plain => return plain(),
        State::Loading => loading(p, k, old.is_some() && new.is_some()),
        // Nothing to compare: the message has the row to itself.
        State::TooLarge => return shell.child(said(too_large(item).build(k))),
        State::Failed(why) => return shell.child(said(failed(p, &key, &why, [old, new]).build(k))),
        State::Ready { old: was, new: now } => compared(s, p, k, &key, file, [old, new], was, now, page.room),
    };
    shell
        .child(row().key("bar").w_full().h(BAR).px(PAD).gap(12.0).center_y().child(bar))
        .child(el().key("stage").w_full().h(STAGE).fill(p.well).border_sides([1.0, 0.0, 1.0, 0.0], p.line).child(stage))
        .child(row().key("foot").w_full().h(FOOT).px(PAD).gap(12.0).center_y().child(foot))
}

// MARK: Waiting, and what went wrong

/// The row's outline while its sides are on their way: the control, a picture a side, a caption each.
fn loading(p: &Pal, k: &Kit, both: bool) -> (El, El, El) {
    let bar = |w: f32, h: f32| Skeleton::new().size(w, h).radius(4.0).color(p.hover).build(k);
    let pane = |key: &'static str| {
        el().key(key).w_frac(if both { 0.5 } else { 1.0 }).h_full().padding(PAD).center().child(bar(if both { 220.0 } else { 300.0 }, 170.0))
    };
    let mut stage = row().w_full().h_full().role("status").label("Loading the picture");
    let mut foot = row().w_full().center_y();
    stage = stage.child(pane("old"));
    foot = foot.child(el().key("old").w_frac(if both { 0.5 } else { 1.0 }).center().child(bar(150.0, 10.0)));
    if both {
        stage = stage.child(pane("new"));
        foot = foot.child(el().key("new").w_frac(0.5).center().child(bar(150.0, 10.0)));
    }
    (bar(if both { 236.0 } else { 64.0 }, 24.0), stage, foot)
}

/// A message in the pictures' place, in their room.
fn said(message: El) -> El {
    el().w_full().h_full().padding(PAD).center().child(message.max_w(560.0))
}

fn too_large(item: &MergeRequest) -> Callout {
    let megabytes = pictures::PICTURE_CAP / (1024 * 1024);
    Callout::neutral()
        .role("note")
        .title("Too large to compare here")
        .description(format!("One version is over {megabytes} MB, so it wasn\u{2019}t read. Open it in {} to see it.", item.kind().name()))
}

fn failed(p: &Pal, key: &str, why: &str, sides: [Option<ImageSource>; 2]) -> Callout {
    let again = action_button(p, format!("picture-retry-{key}"), Some(&I::REFRESH), "Try Again", false, true).focusable(true).press_on_return().on_press(
        move |s: &mut App, tx: &mut Tx| {
            // The side that arrived stays; the one that didn't is asked for again.
            for side in sides.iter().flatten() {
                if images::ready_source(s, side).is_none() {
                    images::retry(s, side);
                }
            }
            tx.instant();
        },
    );
    Callout::danger().role("alert").title("Couldn\u{2019}t load this picture").description(why.trim().to_string()).action(again)
}

// MARK: The pictures

/// The frame both sides are drawn in: the larger of their widths and of their heights, in their
/// own pixels, so each keeps its size beside the other.
fn frame(sides: [Option<[f32; 2]>; 2]) -> [f32; 2] {
    let of = |axis: usize| sides.iter().flatten().map(|size| size[axis]).fold(1.0_f32, f32::max);
    [of(0), of(1)]
}

/// How much larger than its pixels a `frame` is drawn: 1 for anything a person can see, more for
/// an icon, whose pixels are then drawn as squares.
fn enlarged(frame: [f32; 2]) -> f32 {
    (SMALL / frame[0].max(frame[1])).clamp(1.0, 8.0)
}

/// A box the shape of `frame`, as large as fits `ROOM` points of height and all the width it's
/// given, and no larger than the frame's own pixels (times `enlarged`). Its width is set and its
/// height follows, so it needs no size from its row: the parts in it are placed by fractions.
fn canvas(frame: [f32; 2]) -> El {
    let ratio = frame[0] / frame[1];
    let height = (frame[1] * enlarged(frame)).min(ROOM);
    el().w(height * ratio).max_w_full().aspect_ratio(ratio)
}

/// Where a side sits in the frame, as fractions of it `[left, top, width, height]`: in the middle
/// beside its other version, and from the top left under or over it, where a screenshot that
/// grew still lines up with what it was.
fn placed(size: [f32; 2], frame: [f32; 2], centred: bool) -> [f32; 4] {
    let (w, h) = (size[0] / frame[0], size[1] / frame[1]);
    if centred { [(1.0 - w) / 2.0, (1.0 - h) / 2.0, w, h] } else { [0.0, 0.0, w, h] }
}

/// The checks that show through a picture, filling whatever they're put in.
fn checks(s: &App, p: &Pal) -> El {
    let e = el().absolute(0.0, 0.0).w_full().h_full().a11y_hidden();
    match images::checks(s, p.dark) {
        Some(tile) => e.pixels_tile(&tile, [2.0 * CHECK, 2.0 * CHECK]).image_filter(ImageFilter::Nearest),
        None => e.fill(p.paper),
    }
}

/// A side's pixels, filling whatever they're put in.
fn pixels(side: &Shown, crisp: bool) -> El {
    let e = el().absolute(0.0, 0.0).w_full().h_full().pixels(side.image.pixels());
    if crisp { e.image_filter(ImageFilter::Nearest) } else { e }
}

/// A side at `at` (fractions of what it's put in), over its checks when `checked`.
fn picture(s: &App, p: &Pal, side: &Shown, at: [f32; 4], crisp: bool, checked: bool) -> El {
    let e = el().absolute_frac(at[0], at[1]).w_frac(at[2]).h_frac(at[3]);
    if checked { e.child(checks(s, p)).child(pixels(side, crisp)) } else { e.child(pixels(side, crisp)) }
}

/// The control, the pictures and their captions. A card without the room says less: how the
/// bytes changed in place of the whole sentence (nothing beside the control in the tightest),
/// and the onion's slider between the two words alone.
#[allow(clippy::too_many_arguments)]
fn compared(
    s: &App,
    p: &Pal,
    k: &Kit,
    key: &str,
    file: &FileDiff,
    sources: [Option<ImageSource>; 2],
    old: Option<Shown>,
    new: Option<Shown>,
    room: Room,
) -> (El, El, El) {
    let roomy = room == Room::Wide;
    let frame = frame([old.as_ref().map(|side| side.size), new.as_ref().map(|side| side.size)]);
    let crisp = enlarged(frame) > 1.0;
    let name = file.path().rsplit('/').next().unwrap_or(file.path());
    // The viewer steps from the old to the new: each side is a place in it.
    let entries: Vec<Entry> = [(&sources[0], "before"), (&sources[1], "after")]
        .into_iter()
        .filter_map(|(source, when)| Some(Entry::file(source.clone()?, &format!("{name}, {when}"))))
        .collect();
    let (Some(was), Some(now)) = (&old, &new) else {
        // Added or deleted: the one version there is.
        let (side, word, tint) = match (&old, &new) {
            (None, Some(now)) => (now, "Added", p.green),
            (Some(was), _) => (was, "Deleted", p.removed),
            (None, None) => return (el(), el(), el()),
        };
        let stage = pane("only", 1.0, lightbox::thumbnail(s, canvas(frame).child(picture(s, p, side, [0.0, 0.0, 1.0, 1.0], crisp, true)), &entries, 0));
        let bar = text(word).font(ui(13.0, MEDIUM)).color(tint).single_line();
        let mut foot = row().w_full().gap(6.0).justify_center().center_y().child(caption(p, None, side));
        if side.text_lost {
            foot = foot.child(text("· its text isn\u{2019}t drawn").font(ui(12.0, 400.0)).color(p.secondary).single_line());
        }
        return (bar, stage, foot);
    };
    let mode = prefs::read(|p| p.picture_mode);
    let view = s.picture_views.of(key);
    let stage = match mode {
        PictureMode::Side => row()
            .w_full()
            .h_full()
            .child(pane("old", 0.5, lightbox::thumbnail(s, canvas(frame).child(picture(s, p, was, placed(was.size, frame, true), crisp, true)), &entries, 0)))
            .child(pane("new", 0.5, lightbox::thumbnail(s, canvas(frame).child(picture(s, p, now, placed(now.size, frame, true), crisp, true)), &entries, 1))),
        PictureMode::Swipe => pane("swipe", 1.0, swipe(s, p, key, was, now, frame, crisp, view.swipe)),
        PictureMode::Onion => pane(
            "onion",
            1.0,
            canvas(frame)
                .role("image")
                .label(format!("{name}: the new version at {} over the old", percent(view.onion)))
                .child(checks(s, p))
                .child(picture(s, p, was, placed(was.size, frame, false), crisp, false))
                .child(picture(s, p, now, placed(now.size, frame, false), crisp, false).opacity(view.onion).instant_changes()),
        ),
    };
    let summary = match (room, was.bytes, now.bytes) {
        (Room::Wide, ..) => summary(was, now),
        (Room::Narrow, Some(old), Some(new)) => bytes_change(old, new),
        _ => String::new(),
    };
    let mut bar = row().w_full().gap(12.0).center_y().child(switch(k, mode));
    if !summary.is_empty() {
        bar = bar
            .child(el().grow(1.0))
            .child(text(summary).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line().truncate().shrink().min_w(0.0));
    }
    let before = caption(p, Some("Before"), was);
    let after = caption(p, Some("After"), now);
    let word = |which: &str| text(which.to_string()).font(ui(12.0, MEDIUM)).color(p.text).single_line();
    let foot = match mode {
        PictureMode::Side => row().w_full().child(el().w_frac(0.5).min_w(0.0).center().child(before)).child(el().w_frac(0.5).min_w(0.0).center().child(after)),
        PictureMode::Swipe => row().w_full().gap(12.0).center_y().child(before).child(el().grow(1.0)).child(after),
        // The slider runs from the old picture alone to the new one whole, between their captions.
        PictureMode::Onion if roomy => {
            row().w_full().gap(14.0).center_y().child(before).child(el().grow(1.0)).child(opacity(k, key, view.onion, false)).child(el().grow(1.0)).child(after)
        }
        PictureMode::Onion => row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(word("Before"))
            .child(el().grow(1.0).shrink().min_w(0.0).child(opacity(k, key, view.onion, true)))
            .child(word("After")),
    };
    (bar, stage, foot)
}

/// A share of the stage's width with what it shows in its middle.
fn pane(key: &'static str, share: f32, content: El) -> El {
    el().key(key).w_frac(share).h_full().padding(PAD).center().child(content)
}

/// Side by Side, Swipe and Onion as one control; a pick redraws every picture at once.
fn switch(k: &Kit, now: PictureMode) -> El {
    let names: Vec<&str> = PictureMode::ALL.iter().map(|m| m.title()).collect();
    SegmentedControl::new(&names, PictureMode::ALL.iter().position(|&m| m == now))
        .label("Compare pictures")
        .fit()
        .on_pick(|_: &mut App, index: usize, tx: &mut Tx| {
            tx.instant();
            prefs::update(|p| p.picture_mode = PictureMode::ALL[index]);
        })
        .build(k)
}

/// One frame with the old picture left of a divider and the new right of it. The frame is a
/// slider: a press anywhere on it puts the divider under the pointer and a drag keeps it there,
/// the arrow keys move it a step (Page Up and Down ten, Home and End to an edge), Escape puts a
/// drag back, and a double-click returns it to the middle.
#[allow(clippy::too_many_arguments)]
fn swipe(s: &App, p: &Pal, key: &str, was: &Shown, now: &Shown, frame: [f32; 2], crisp: bool, at: f32) -> El {
    let at = at.clamp(0.0, 1.0);
    let mut inside = canvas(frame).cursor(Cursor::ResizeEw).focus_ring(2.0, 2.0, p.accent);
    // Each side is cut by a box that ends at the divider, and placed in that box as it would be
    // in the frame: its place and size as fractions of the box, which is `share` of the frame.
    let cut = |name: &'static str, side: &Shown, left: f32, share: f32| {
        let [x, y, w, h] = placed(side.size, frame, false);
        el().key(name)
            .absolute_frac(left, 0.0)
            .w_frac(share)
            .h_full()
            .clip_rounded(0.0)
            .instant_changes()
            .child(picture(s, p, side, [(x - left) / share, y, w / share, h], crisp, true).instant_changes())
    };
    if at > 0.001 {
        inside = inside.child(cut("old", was, 0.0, at));
    }
    if at < 0.999 {
        inside = inside.child(cut("new", now, at, 1.0 - at));
    }
    let line = el()
        .key("divider")
        .absolute_frac(at, 0.0)
        .w(0.0)
        .h_full()
        .a11y_hidden()
        .instant_changes()
        .child(el().absolute(-1.0, 0.0).w(2.0).h_full().fill(p.accent))
        .child(
            row()
                .absolute_frac(0.0, 0.5)
                .size(22.0, 22.0)
                .offset(-11.0, -11.0)
                .radius(11.0)
                .fill(p.elevated)
                .border(1.5, p.accent)
                .center()
                .gap(3.0)
                .child(el().size(1.5, 8.0).radius(1.0).fill(p.accent))
                .child(el().size(1.5, 8.0).radius(1.0).fill(p.accent)),
        );
    let (moved, reset) = (key.to_string(), key.to_string());
    headless::Slider::new(format!("picture-swipe-{key}"), at)
        .knobless(true)
        .keyboard_step(NUDGE)
        .label("Divider between the old picture and the new")
        .value_text(format!("{} old, {} new", percent(at), percent(1.0 - at)))
        .content(inside.child(line))
        .on_change_tx(move |s: &mut App, value: f32, _done: bool, tx: &mut Tx| {
            s.picture_views.at(&moved).swipe = value.clamp(0.0, 1.0);
            tx.instant();
        })
        .build()
        .on_double_press(move |s: &mut App, tx: &mut Tx| {
            s.picture_views.at(&reset).swipe = View::default().swipe;
            tx.instant();
        })
}

/// How opaque the new picture is over the old: 200 points of slider, or with `fill` all the
/// width it's given.
fn opacity(k: &Kit, key: &str, now: f32, fill: bool) -> El {
    let moved = key.to_string();
    let slider = Slider::new(format!("picture-onion-{key}"), now).label("Opacity of the new picture").hide_label().value_text(percent(now));
    if fill { slider.fill() } else { slider.width(200.0) }
        .on_change_tx(move |s: &mut App, value: f32, _done: bool, tx: &mut Tx| {
            s.picture_views.at(&moved).onion = value.clamp(0.0, 1.0);
            tx.instant();
        })
        .build(k)
}

// MARK: Words

/// "Before  640 × 400 · 12.4 KB".
fn caption(p: &Pal, which: Option<&str>, side: &Shown) -> El {
    let mut said = dimensions(side.size);
    if let Some(bytes) = side.bytes {
        said = format!("{said} · {}", size_text(bytes));
    }
    // In a narrow card the numbers give way before the word does.
    let numbers = text(said).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line().truncate().shrink().min_w(0.0);
    match which {
        Some(which) => {
            row().gap(8.0).center_y().shrink().min_w(0.0).child(text(which.to_string()).font(ui(12.0, MEDIUM)).color(p.text).single_line()).child(numbers)
        }
        None => numbers,
    }
}

/// What changed between the two, in words: its dimensions if they did, how its bytes did, and
/// what the drawing of an SVG leaves out.
fn summary(was: &Shown, now: &Shown) -> String {
    let mut parts = Vec::new();
    if dimensions(was.size) != dimensions(now.size) {
        parts.push(format!("Resized from {} to {}", dimensions(was.size), dimensions(now.size)));
    }
    if let (Some(old), Some(new)) = (was.bytes, now.bytes) {
        parts.push(bytes_change(old, new));
    }
    if was.text_lost || now.text_lost {
        parts.push("its text isn\u{2019}t drawn".to_string());
    }
    let mut said = parts.join(" · ");
    // The first word leads the line, whichever part it is.
    if let Some(first) = said.get(..1).map(str::to_uppercase) {
        said.replace_range(..1, &first);
    }
    said
}

/// "640 × 400", in the picture's own pixels.
fn dimensions(size: [f32; 2]) -> String {
    format!("{} × {}", size[0].round() as i64, size[1].round() as i64)
}

/// A file's length as a person says it: "812 bytes", "12.4 KB", "3.2 MB".
fn size_text(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    let n = bytes as f64;
    match bytes {
        1 => "1 byte".into(),
        0..1024 => format!("{bytes} bytes"),
        _ if n < 100.0 * KB => format!("{:.1} KB", n / KB),
        _ if n < KB * KB => format!("{:.0} KB", n / KB),
        _ => format!("{:.1} MB", n / (KB * KB)),
    }
}

/// How the file's length changed: "+12% bytes", "−8% bytes", "same bytes".
fn bytes_change(old: usize, new: usize) -> String {
    if old == new {
        return "same bytes".into();
    }
    if old == 0 {
        return format!("+{}", size_text(new));
    }
    let change = (new as f64 - old as f64) / old as f64 * 100.0;
    let sign = if change > 0.0 { "+" } else { "\u{2212}" };
    match change.abs().round() as i64 {
        0 => format!("{sign}<1% bytes"),
        whole => format!("{sign}{whole}% bytes"),
    }
}

fn percent(share: f32) -> String {
    format!("{}%", (share.clamp(0.0, 1.0) * 100.0).round() as i64)
}

#[cfg(test)]
mod tests;
