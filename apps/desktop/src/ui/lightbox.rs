//! Pictures and diagrams opened large. A press on one in a description or comment flies it from
//! its place on the page into a viewer over a dark scrim, where it zooms and pans (rune-kit's
//! `Preview`), and ← and → step through every picture and diagram in the review's description
//! and comments in reading order. Closing flies it back. Under Reduce Motion it fades instead.
//! A button beside the zoom bar (and ⌘C) copies what's showing.

use rune::{Color, Cursor, El, Key, KeyEvent, SurfaceFit, Transition, Tx, col, el, row, text};
use rune_kit::{DiagramFrame, IconButton, IconButtonVariant, ImageFrame, ImageZoom, Kit, Preview, Spinner, image_zoom, mermaid};
use rune_markdown::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;

use crate::app::App;
use crate::data::images::ImageSource;
use crate::data::markup::{self, Section};
use crate::data::models::{MergeRequest, fnv1a};
use crate::data::store::Loadable;
use crate::ui::icons as I;
use crate::ui::images;
use crate::ui::markdown;
use crate::ui::theme::{Pal, shade, ui};
use crate::ui::tips::{self, Tipped};

/// What one place in the gallery shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Shot {
    /// `![alt](src)`, with the project address a relative `src` resolves against.
    Picture { src: String, base: Option<String>, alt: String },
    /// A ```` ```mermaid ```` fence's source.
    Diagram { source: String },
    /// One side of a changed picture: a file at a commit, and what to call it.
    File { source: ImageSource, alt: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Keys its thumbnail and names the flight between the thumbnail and the viewer: the document
    /// it's in and what it shows, so it's the same wherever it's worked out.
    pub id: String,
    pub shot: Shot,
}

impl Entry {
    pub fn picture(doc: &str, src: &str, base: Option<String>, alt: &str) -> Entry {
        Entry { id: id(doc, src), shot: Shot::Picture { src: src.to_string(), base, alt: alt.to_string() } }
    }

    /// A changed picture's side, by where it comes from: the same wherever it's worked out.
    pub fn file(source: ImageSource, alt: &str) -> Entry {
        Entry { id: id("changes", &source.key()), shot: Shot::File { source, alt: alt.to_string() } }
    }

    pub fn diagram(doc: &str, source: &str) -> Entry {
        Entry { id: id(doc, &format!("mermaid\u{1f}{}", source.trim())), shot: Shot::Diagram { source: source.to_string() } }
    }

    /// What a screen reader calls it in the viewer.
    fn name(&self) -> String {
        match &self.shot {
            Shot::Picture { alt, .. } | Shot::File { alt, .. } if !alt.trim().is_empty() => alt.trim().to_string(),
            Shot::Picture { .. } | Shot::File { .. } => "Image".to_string(),
            Shot::Diagram { .. } => "Diagram".to_string(),
        }
    }
}

fn id(doc: &str, what: &str) -> String {
    format!("shot-{:016x}", fnv1a(&format!("{doc}\u{1f}{what}")) as u64)
}

/// The gallery on screen.
pub struct Shown {
    /// The review it belongs to: it closes when another is selected.
    pub item: Option<String>,
    pub entries: Vec<Entry>,
    pub at: usize,
    /// Whether `entries` is the review's thread, which is checked again as it refreshes (an
    /// agent's answer shows its picture alone).
    pub thread: bool,
}

impl Shown {
    /// Steps `by` places, round from the last to the first and back. False with nothing to step to.
    pub fn step(&mut self, by: isize) -> bool {
        let count = self.entries.len();
        if count < 2 {
            return false;
        }
        self.at = (self.at as isize + by).rem_euclid(count as isize) as usize;
        true
    }

    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.at)
    }
}

#[derive(Default)]
pub struct Lightbox {
    pub shown: Option<Shown>,
    /// The viewer's zoom and pan, back to fit for each picture.
    pub zoom: ImageZoom,
}

impl Lightbox {
    /// The id of the entry in the viewer, whose thumbnail stays out of sight meanwhile.
    pub fn showing(&self) -> Option<&str> {
        self.shown.as_ref().and_then(Shown::current).map(|e| e.id.as_str())
    }
}

// MARK: The gallery

/// Every picture and diagram in `docs` (each a document's key and source), in reading order, as
/// the markdown view draws them: `<details>` bodies are their own documents, keyed as
/// `markdown::markdown` keys them, and sizes written after a picture are dropped first.
pub fn extract(docs: &[(String, &str)], base: Option<&str>) -> Vec<Entry> {
    let mut out = Vec::new();
    for (key, source) in docs {
        collect(key, source, base, 0, &mut out);
    }
    out
}

fn collect(key: &str, source: &str, base: Option<&str>, depth: usize, out: &mut Vec<Entry>) {
    for (index, section) in markup::parse_inside(source, depth).into_iter().enumerate() {
        match section {
            Section::Markdown(text) => scan(key, &text, base, out),
            Section::Details { body, .. } => collect(&format!("{key}#{index}"), &body, base, depth + 1, out),
        }
    }
}

fn scan(key: &str, source: &str, base: Option<&str>, out: &mut Vec<Entry>) {
    let (source, _) = markup::strip_sizes(source);
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES;
    // The picture or fence being read: its alt text or its lines so far.
    let mut picture: Option<(Cow<'_, str>, String)> = None;
    let mut fence: Option<String> = None;
    // What the pictures' addresses may come to: once for each written beside its picture, and what
    // the page allows the shared ones.
    let mut room = source.len() + source.len().max(markdown::SHARED);
    for event in Parser::new_ext(&source, options) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => picture = Some((dest_url, String::new())),
            Event::End(TagEnd::Image) => {
                if let Some((src, alt)) = picture.take()
                    && src.len() <= room
                {
                    room -= src.len();
                    out.push(Entry::picture(key, &src, base.map(str::to_string), &alt));
                }
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                // As Rune reads a fence: its first word, before a space or a comma.
                let word = info.split(|c: char| c.is_whitespace() || c == ',').next().unwrap_or("");
                if word.eq_ignore_ascii_case("mermaid") {
                    fence = Some(String::new());
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(source) = fence.take() {
                    out.push(Entry::diagram(key, &source));
                }
            }
            Event::Text(t) | Event::Code(t) => {
                if let Some(source) = &mut fence {
                    source.push_str(&t);
                } else if let Some((_, alt)) = &mut picture {
                    alt.push_str(&t);
                }
            }
            _ => {}
        }
    }
}

/// The review's description and comments, in the order the page reads them.
fn thread(s: &App, item: &MergeRequest) -> Vec<Entry> {
    let mut docs = vec![(item.id.clone(), item.description.as_str())];
    let threads = s.store.discussions.get(&item.id).and_then(Loadable::value);
    for note in threads.iter().flat_map(|t| t.iter()).flat_map(|t| t.notes.iter()).filter(|n| !n.system) {
        docs.push((format!("note-{}", note.id), note.body.as_str()));
    }
    extract(&docs, item.project_url().as_deref())
}

/// Whether the viewer can show it: a picture that has arrived or is on its way, or a diagram Rune
/// draws.
fn can_show(s: &App, entry: &Entry) -> bool {
    match &entry.shot {
        Shot::Picture { src, base, .. } => !images::lost(s, src, base.as_deref()),
        Shot::File { source, .. } => !images::lost_source(s, source),
        Shot::Diagram { source } => mermaid::supported(source),
    }
}

/// The picture a shot shows once it has arrived and decoded; a diagram has none.
fn picture_of(s: &App, shot: &Shot) -> Option<rune::Image> {
    match shot {
        Shot::Picture { src, base, .. } => images::ready(s, src, base.as_deref()),
        Shot::File { source, .. } => images::ready_source(s, source),
        Shot::Diagram { .. } => None,
    }
}

// MARK: Opening, stepping, closing

/// Opens `picked`, with the rest of the review's thread around it when `in_thread`.
pub fn open(s: &mut App, picked: Entry, in_thread: bool, tx: &mut Tx) {
    let item = s.store.selected().cloned();
    let mut entries = match &item {
        Some(item) if in_thread => thread(s, item),
        _ => Vec::new(),
    };
    // Pictures in comments not scrolled to yet haven't been asked for: ask now, so they're there
    // by the time the arrows reach them. Ones that failed are left out.
    for entry in &entries {
        if let Shot::Picture { src, base, .. } = &entry.shot {
            images::want(s, src, base.as_deref());
        }
    }
    entries.retain(|e| can_show(s, e));
    let (entries, at) = match entries.iter().position(|e| e.id == picked.id) {
        Some(at) => (entries, at),
        None => (vec![picked], 0),
    };
    s.lightbox.zoom.reset();
    s.lightbox.shown = Some(Shown { item: item.map(|i| i.id), entries, at, thread: in_thread });
    // The thumbnail sits in the page's scroll view, which would cut the flight off at its edge.
    tx.unclipped_flights();
    tx.focus(image_zoom::KEY, false);
}

/// Opens `entries` at `at`, on their own: a changed picture's sides, the old a step from the new.
pub fn open_set(s: &mut App, entries: Vec<Entry>, at: usize, tx: &mut Tx) {
    if at >= entries.len() {
        return;
    }
    s.lightbox.zoom.reset();
    s.lightbox.shown = Some(Shown { item: s.store.selected_id.clone(), entries, at, thread: false });
    tx.unclipped_flights();
    tx.focus(image_zoom::KEY, false);
}

/// Opens the selected review's first entry `pick` takes, for the scenes: their pictures are put
/// in as the scene starts, so they haven't decoded yet to be checked.
pub fn show(s: &mut App, pick: impl Fn(&Entry) -> bool) {
    let Some(item) = s.store.selected().cloned() else { return };
    let entries = thread(s, &item);
    let Some(at) = entries.iter().position(pick) else { return };
    s.lightbox.zoom.reset();
    s.lightbox.shown = Some(Shown { item: Some(item.id), entries, at, thread: true });
}

pub fn close(s: &mut App, tx: &mut Tx) {
    let Some(shown) = s.lightbox.shown.take() else { return };
    tx.unclipped_flights();
    // Back to the thumbnail of what was showing, which it flies back to.
    if let Some(entry) = shown.current() {
        tx.return_focus(entry.id.clone(), tx.focus_visible());
    }
}

/// Steps through the gallery at once, each picture back to fit.
fn step(s: &mut App, by: isize, tx: &mut Tx) {
    if s.lightbox.shown.as_mut().is_some_and(|shown| shown.step(by)) {
        s.lightbox.zoom.reset();
        tx.instant();
    }
}

/// What Copy puts on the clipboard for a shot, and what it's called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Copies {
    /// The picture, as an image.
    Image,
    /// A picture that hasn't arrived yet: nothing, until it has.
    NotYet,
    /// A diagram's source. It's drawn from that each time, so there are no pixels of it to copy.
    Source,
}

impl Copies {
    fn label(self) -> &'static str {
        match self {
            Copies::Image | Copies::NotYet => "Copy Image",
            Copies::Source => "Copy Diagram Source",
        }
    }

    /// The button's tip: what it does and the keys that do it, or why it can't yet.
    fn tip(self) -> (&'static str, Option<rune::Shortcut>) {
        match self {
            Copies::NotYet => ("The image is still loading", None),
            _ => (self.label(), tips::keys("mod+c")),
        }
    }
}

fn copies(s: &App, entry: &Entry) -> Copies {
    match &entry.shot {
        Shot::Diagram { .. } => Copies::Source,
        shot if picture_of(s, shot).is_some() => Copies::Image,
        _ => Copies::NotYet,
    }
}

/// Copies what the viewer shows. A picture is encoded off the event thread, so its toast waits
/// for the clipboard to have it.
pub fn copy(s: &mut App, tx: &mut Tx) {
    let Some(entry) = s.lightbox.shown.as_ref().and_then(Shown::current).cloned() else { return };
    match &entry.shot {
        shot @ (Shot::Picture { .. } | Shot::File { .. }) => {
            let Some(image) = picture_of(s, shot) else { return };
            tx.copy_image_then(&image, |s: &mut App, result, _: &mut Tx| {
                if let Some(said) = copied(&result) {
                    s.store.show(said);
                }
            });
        }
        Shot::Diagram { source } => {
            tx.copy(source.trim().to_string());
            s.store.show("Copied diagram source");
        }
    }
}

/// What to say once the clipboard answered. Nothing when something copied since took its place:
/// that copy says its own.
fn copied(result: &Result<(), rune::CopyImageError>) -> Option<&'static str> {
    match result {
        Ok(()) => Some("Copied image"),
        Err(rune::CopyImageError::Superseded) => None,
        Err(rune::CopyImageError::TooLarge) => Some("That image is too large to copy"),
        Err(_) => Some("Couldn’t copy the image"),
    }
}

/// ⌘C, or Ctrl+C off the Mac.
fn copy_keys() -> &'static rune::Chord {
    static KEYS: std::sync::OnceLock<rune::Chord> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| rune::Chord::parse("mod+c").expect("chord"))
}

fn keys(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // Text selected on the page behind is what the keys copy first, as everywhere else.
    if copy_keys().matches_tx(ev, tx) && tx.text_selection().is_none() {
        copy(s, tx);
        return true;
    }
    let m = ev.mods;
    if m.cmd || m.ctrl || m.alt || m.logo || m.shift {
        return false;
    }
    let by = match ev.key {
        Key::Left => -1,
        Key::Right => 1,
        _ => return false,
    };
    step(s, by, tx);
    true
}

/// Closes the viewer when its review is no longer selected, or (when the thread `refreshed`) what
/// it shows is gone from it. True when it closed.
pub fn follow(s: &mut App, refreshed: bool) -> bool {
    let Some(shown) = &s.lightbox.shown else { return false };
    // A picture that failed to decode would leave the viewer empty and its thumbnail hidden.
    let lost = match shown.current().map(|e| &e.shot) {
        Some(Shot::Picture { src, base, .. }) => images::lost(s, src, base.as_deref()),
        Some(Shot::File { source, .. }) => images::lost_source(s, source),
        _ => false,
    };
    let gone = if shown.item != s.store.selected_id || lost {
        true
    } else if refreshed && shown.thread {
        let current = shown.current().map(|e| e.id.clone());
        let still = s.store.selected().map(|item| thread(s, item)).unwrap_or_default();
        current.is_none_or(|id| !still.iter().any(|e| e.id == id))
    } else {
        false
    };
    if gone {
        s.lightbox.shown = None;
    }
    gone
}

/// Steps the zoom's glide; true while one runs.
pub fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    s.lightbox.shown.is_some() && s.lightbox.zoom.gliding() && s.lightbox.zoom.poll(clock, tx)
}

// MARK: Thumbnails

/// How one document's pictures and diagrams open: in its review's thread (`in_thread`), or alone.
pub struct Frames {
    key: String,
    base: Option<String>,
    in_thread: bool,
    showing: Option<String>,
}

impl Frames {
    pub fn new(s: &App, key: &str, base: Option<String>, in_thread: bool) -> Frames {
        Frames { key: key.to_string(), base, in_thread, showing: s.lightbox.showing().map(str::to_string) }
    }

    /// What a document's diagrams depend on beyond their source, for Rune's memo.
    pub fn diagram_key(&self) -> (&str, bool, Option<&str>) {
        (&self.key, self.in_thread, self.showing.as_deref())
    }

    pub fn picture(&self, e: El, frame: &ImageFrame<'_>) -> El {
        // Wrapped: the markdown view keys what it's given by its place in the block, and the
        // picture needs a key of its own to take focus back and to come back new on close.
        let entry = Entry::picture(&self.key, frame.src, self.base.clone(), frame.alt);
        // It opens on a press, so a screen reader hears a button that says so, not a bare image.
        let e = e.role("button").label(format!("Open Image: {}", entry.name()));
        col().w_full().child(self.thumbnail(e, entry))
    }

    pub fn diagram(&self, card: El, frame: &DiagramFrame<'_>) -> El {
        // Still arriving: it has nothing settled to open yet.
        if frame.open {
            return card;
        }
        let entry = Entry::diagram(&self.key, frame.source);
        self.thumbnail(el().w_full().role("button").label("Open Diagram").cursor(Cursor::ZoomIn).child(card), entry)
    }

    fn thumbnail(&self, e: El, entry: Entry) -> El {
        if self.showing.as_deref() == Some(entry.id.as_str()) {
            // In the viewer: it keeps its room, out of sight, under another key, so the one that
            // comes back on close is new and the picture flies home into it.
            return e.key(format!("{}-away", entry.id)).opacity(0.0).a11y_hidden();
        }
        let in_thread = self.in_thread;
        e.key(entry.id.clone())
            .matched(entry.id.clone())
            .focusable(true)
            .press_on_return()
            .on_press(move |s: &mut App, tx: &mut Tx| open(s, entry.clone(), in_thread, tx))
    }
}

/// A picture that isn't in a comment (a changed file's side) as a thumbnail: a press opens
/// `entries` at `at`, and while the viewer shows it, it keeps its room out of sight.
pub fn thumbnail(s: &App, e: El, entries: &[Entry], at: usize) -> El {
    let entry = &entries[at];
    let e = e.role("button").label(format!("Open Image: {}", entry.name())).cursor(Cursor::ZoomIn);
    if s.lightbox.showing() == Some(entry.id.as_str()) {
        return e.key(format!("{}-away", entry.id)).opacity(0.0).a11y_hidden();
    }
    let entries = entries.to_vec();
    e.key(entry.id.clone())
        .matched(entry.id.clone())
        .focusable(true)
        .press_on_return()
        .on_press(move |s: &mut App, tx: &mut Tx| open_set(s, entries.clone(), at, tx))
}

// MARK: The viewer

/// The scrim, then the viewer, over a `window` of points.
pub fn layers(s: &App, p: &Pal, k: &Kit, window: [f32; 2], reduced: bool) -> Vec<El> {
    let Some(shown) = &s.lightbox.shown else { return Vec::new() };
    let Some(entry) = shown.current() else { return Vec::new() };
    let Some((content, natural)) = content(s, p, k, entry, window) else { return Vec::new() };
    let mut preview = Preview::new(|s: &mut App| &mut s.lightbox.zoom, natural, content)
        .labels("Zoom Out", "Zoom to Fit", "Zoom In", "Close")
        .controls_transition(Transition::opacity())
        .on_close(close)
        .on_key(keys);
    let count = shown.entries.len();
    let copy = copy_button(k, copies(s, entry));
    // Copy sits outside the arrows, which keep their places either side of the zoom bar.
    preview = preview.leading(if count > 1 { row().gap(8.0).center_y().child(copy).child(arrow(k, &I::CHEVRON_LEFT, "Previous Image", -1)) } else { copy });
    if count > 1 {
        let counter = format!("{} of {count}", shown.at + 1);
        preview = preview.trailing(
            row().gap(10.0).center_y().child(arrow(k, &I::CHEVRON_RIGHT, "Next Image", 1)).child(
                text(counter.clone())
                    .font(ui(13.0, 500.0).features("'tnum' 1"))
                    .color(Color::WHITE.alpha(0.82))
                    .single_line()
                    .role("status")
                    .label(format!("Image {counter}")),
            ),
        );
    }
    let viewer = preview.build(&s.lightbox.zoom, k, window, reduced).role("dialog").label(entry.name());
    vec![
        el().key("lightbox-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(shade(if p.dark { 0.86 } else { 0.82 }))
            .a11y_hidden()
            .transition(Transition::opacity()),
        el().key("lightbox").absolute(0.0, 0.0).w_full().h_full().child(viewer),
    ]
}

/// A pill like the zoom bar's, for one button beside it.
fn pill(key: &'static str, k: &Kit) -> El {
    row().key(key).padding(2.0).radius(8.0).fill(k.c.layer_01).shadow(4.0, 14.0, shade(0.3))
}

/// Copy, on its own pill. While a picture is on its way it stays where it is, dimmed, and says why.
fn copy_button(k: &Kit, what: Copies) -> El {
    let b = IconButton::new(&I::COPY).variant(IconButtonVariant::Ghost).label(what.label()).aria_disabled(what == Copies::NotYet).on_press(copy);
    pill("lightbox-copy", k).child(match what.tip() {
        // Why it can't is the button's description too.
        (why, None) => b.help(why).build(k),
        (does, keys) => b.build(k).tip(does, keys),
    })
}

/// ‹ or › on a pill like the zoom bar's.
fn arrow(k: &Kit, glyph: &'static rune::Icon, label: &str, by: isize) -> El {
    pill(if by < 0 { "lightbox-previous" } else { "lightbox-next" }, k).child(
        IconButton::new(glyph)
            .variant(IconButtonVariant::Ghost)
            .label(label)
            .on_press(move |s: &mut App, tx: &mut Tx| step(s, by, tx))
            .build(k)
            .tip(label, tips::keys(if by < 0 { "left" } else { "right" })),
    )
}

/// The element the viewer places and sizes, and the size it fits, in points.
fn content(s: &App, p: &Pal, k: &Kit, entry: &Entry, window: [f32; 2]) -> Option<(El, [f32; 2])> {
    match &entry.shot {
        shot @ (Shot::Picture { alt, .. } | Shot::File { alt, .. }) => {
            let Some((image, [w, h])) = picture_of(s, shot).and_then(|i| Some((i.clone(), i.size()?))) else {
                return Some(loading(k, entry));
            };
            let picture = el()
                .key(format!("{}-large", entry.id))
                .role("image")
                .label(if alt.trim().is_empty() { "Image" } else { alt.trim() })
                .pixels_fit(image.pixels(), SurfaceFit::Fill)
                .matched(entry.id.clone())
                .transition(Transition::opacity());
            Some((picture, [w as f32, h as f32]))
        }
        Shot::Diagram { source } => diagram(s, p, k, entry, source, window),
    }
}

/// A picture still on its way, stepped to before it arrived: a quiet card with a spinner, which
/// the picture fades in over.
fn loading(k: &Kit, entry: &Entry) -> (El, [f32; 2]) {
    let card = el()
        .key(format!("{}-loading", entry.id))
        .fill(k.c.layer_01)
        .clip_rounded(k.radius.md)
        .center()
        .role("image")
        .label("Loading Image")
        .child(Spinner::new().size(18.0).build(k))
        .transition(Transition::opacity());
    (card, [480.0, 320.0])
}

/// Room around a diagram on its card.
const CARD_PAD: f32 = 28.0;
/// The most a diagram grows past its own size to fill the viewer.
const DIAGRAM_GROWTH: f32 = 2.0;

/// A diagram, drawn as vectors on its card, laid out for the window's width as a viewer should.
///
/// `Preview` sizes the element it's given to the fit times the zoom, which for a picture is
/// right: its pixels fill the box. A diagram's layout has a size of its own, so it has to be
/// scaled to that box, and the box's size is the preview's to know. Rather than measure it a
/// frame late (which would lag a glide), the diagram is first fitted here to a little less room
/// than the preview has, and that's the size it's handed: one the preview never shrinks, so the
/// box is always that size times the zoom, and the drawing is scaled by exactly the same.
fn diagram(s: &App, p: &Pal, k: &Kit, entry: &Entry, source: &str, window: [f32; 2]) -> Option<(El, [f32; 2])> {
    let room = room(k, window);
    let style = markdown::style(p, k, 14.0, false);
    let drawing = mermaid::drawing(source, &style, (room[0] - 2.0 * CARD_PAD).max(240.0))?;
    let card = [drawing.size[0] + 2.0 * CARD_PAD, drawing.size[1] + 2.0 * CARD_PAD];
    let fit = (room[0] / card[0]).min(room[1] / card[1]).min(DIAGRAM_GROWTH);
    let scale = fit * s.lightbox.zoom.view().scale;
    let drawn = el().absolute(0.0, 0.0).size(card[0], card[1]).padding(CARD_PAD).child(drawing.el).origin(0.0, 0.0).scale(scale).instant_changes();
    let framed = el()
        .key(format!("{}-large", entry.id))
        .fill(drawing.surface)
        .border(1.0, drawing.surface_border)
        .clip_rounded(k.radius.md)
        .child(drawn)
        .matched(entry.id.clone())
        .transition(Transition::opacity());
    Some((framed, [card[0] * fit, card[1] * fit]))
}

/// The room `Preview` fits a picture into in a `window` of points (its side margins, the bands
/// above and below for the zoom bar, and its padding), with a few points to spare.
fn room(k: &Kit, window: [f32; 2]) -> [f32; 2] {
    let side = (window[0] * 0.03).clamp(8.0, 36.0);
    let band = 44.0 + (k.text_size(24.0) - 24.0).max(0.0) + 8.0;
    [(window[0] - 2.0 * side - 24.0 - 4.0).max(120.0), (window[1] - 2.0 * band - 24.0 - 4.0).max(120.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://gitlab.example.com/team/ledger/";

    fn shots(docs: &[(&str, &str)]) -> Vec<Entry> {
        let docs: Vec<(String, &str)> = docs.iter().map(|(k, s)| (k.to_string(), *s)).collect();
        extract(&docs, Some(BASE))
    }

    #[test]
    fn pictures_and_diagrams_come_in_reading_order_across_documents() {
        let found = shots(&[
            ("mr-1", "Before ![first](/uploads/a/one.png) and\n\n```mermaid\ngraph LR\n  A --> B\n```\n\n![second](https://example.com/two.png)"),
            ("note-7", "Nothing to see."),
            ("note-8", "```rust\nlet x = 1;\n```\n\n![third](uploads/c/three.png)"),
        ]);
        let what: Vec<&Shot> = found.iter().map(|e| &e.shot).collect();
        assert_eq!(
            what,
            vec![
                &Shot::Picture { src: "/uploads/a/one.png".into(), base: Some(BASE.into()), alt: "first".into() },
                &Shot::Diagram { source: "graph LR\n  A --> B\n".into() },
                &Shot::Picture { src: "https://example.com/two.png".into(), base: Some(BASE.into()), alt: "second".into() },
                &Shot::Picture { src: "uploads/c/three.png".into(), base: Some(BASE.into()), alt: "third".into() },
            ]
        );
    }

    #[test]
    fn a_relative_picture_resolves_against_the_project_as_the_page_loads_it() {
        let found = shots(&[("mr-1", "![shot](/uploads/abc123/shot%20one.png){width=300 height=200}")]);
        let [Entry { shot: Shot::Picture { src, base, .. }, .. }] = found.as_slice() else { panic!("one picture: {found:?}") };
        // The size after it is the markdown view's to drop, as it is here.
        assert_eq!(src, "/uploads/abc123/shot%20one.png");
        let source = crate::data::images::ImageSource::resolve(src, base.as_deref());
        assert_eq!(
            source,
            Some(crate::data::images::ImageSource::Upload { project: "team/ledger".into(), secret: "abc123".into(), file: "shot one.png".into() })
        );
    }

    #[test]
    fn html_pictures_and_folded_sections_count_with_their_own_keys() {
        let found = shots(&[(
            "mr-1",
            "<img src=\"/uploads/a/b.png\" alt=\"html\">\n\n<details>\n<summary>More</summary>\n\n![inside](/uploads/c/d.png)\n\n</details>",
        )]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].id, Entry::picture("mr-1", "/uploads/a/b.png", Some(BASE.into()), "html").id);
        // A `<details>` body is its own document, keyed by its place, as the markdown view keys it.
        assert_eq!(found[1].id, Entry::picture("mr-1#1", "/uploads/c/d.png", Some(BASE.into()), "inside").id);
    }

    #[test]
    fn a_fence_that_isnt_mermaid_and_a_picture_in_code_are_not_shots() {
        assert!(shots(&[("n", "```text\n![no](x.png)\n```\n\n`![no](y.png)`")]).is_empty());
        assert_eq!(shots(&[("n", "```Mermaid title=\"flow\"\ngraph TD\n  A --> B\n```")]).len(), 1, "a fence names its language first, in any case");
    }

    #[test]
    fn the_same_picture_in_two_comments_is_two_entries() {
        let found = shots(&[("note-1", "![a](/uploads/a/p.png)"), ("note-2", "![a](/uploads/a/p.png)")]);
        assert_eq!(found.len(), 2);
        assert_ne!(found[0].id, found[1].id, "each flies to its own place");
    }

    #[test]
    fn a_diagrams_id_ignores_the_fences_trailing_newline() {
        assert_eq!(Entry::diagram("d", "graph LR\n  A --> B\n").id, Entry::diagram("d", "graph LR\n  A --> B").id);
    }

    fn shown(count: usize, at: usize) -> Shown {
        let entries = (0..count).map(|i| Entry::picture("d", &format!("/uploads/a/{i}.png"), None, "")).collect();
        Shown { item: None, entries, at, thread: true }
    }

    #[test]
    fn stepping_wraps_round_the_ends() {
        let mut g = shown(3, 0);
        assert!(g.step(1));
        assert_eq!(g.at, 1);
        assert!(g.step(1) && g.step(1));
        assert_eq!(g.at, 0, "past the last, the first");
        assert!(g.step(-1));
        assert_eq!(g.at, 2, "before the first, the last");
    }

    #[test]
    fn one_picture_has_nothing_to_step_to() {
        let mut g = shown(1, 0);
        assert!(!g.step(1) && !g.step(-1));
        assert_eq!(g.at, 0);
    }

    // MARK: Copying

    use rune::{Env, Mods, Runtime};

    /// The window as `main` builds it on `scene`, on settings that are never saved, once the
    /// picture in the viewer (if it shows one) has decoded.
    fn viewer(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(Default::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(move |s, _| scene(s));
        for _ in 0..600 {
            rt.frame(1.0 / 60.0);
            let s = &rt.state;
            let entry = s.lightbox.shown.as_ref().and_then(Shown::current).expect("the viewer is open");
            if copies(s, entry) != Copies::NotYet {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        frames(&mut rt);
        // Drawn, not only decoded: the spinner a picture waits behind has given way to it.
        let id = rt.state.lightbox.showing().expect("the viewer is open").to_string();
        assert!(rt.find(&format!("{id}-large")).is_some() && rt.find(&format!("{id}-loading")).is_none(), "the viewer shows what it opened");
        rt
    }

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    /// ⌘C on the Mac, Ctrl+C elsewhere.
    fn copy_key() -> KeyEvent {
        let mac = cfg!(target_os = "macos");
        KeyEvent { key: Key::Text("c".into()), mods: Mods { cmd: mac, ctrl: !mac, ..Default::default() } }
    }

    #[test]
    fn the_copy_button_puts_the_picture_on_the_clipboard_and_says_so_once_its_there() {
        let _serial = crate::test_support::serial();
        let mut rt = viewer(crate::scene_lightbox);
        click(&mut rt, "lightbox-copy");
        let write = rt.take_copy_request().expect("a copy was asked for");
        assert!(write.has_pending_image(), "the picture itself, not its address");
        assert_eq!(rt.state.store.toast, None, "nothing is said before the clipboard has it");
        assert!(rt.complete_copy(write.id().expect("it waits to hear"), Ok(())));
        frames(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some("Copied image"));
        assert!(rt.state.lightbox.shown.is_some(), "and the viewer stays open");
    }

    #[test]
    fn a_copy_the_clipboard_refuses_says_so_too() {
        let _serial = crate::test_support::serial();
        let mut rt = viewer(crate::scene_lightbox);
        click(&mut rt, "lightbox-copy");
        let write = rt.take_copy_request().expect("a copy was asked for");
        assert!(rt.complete_copy(write.id().expect("it waits to hear"), Err(rune::CopyError::Failed("no clipboard".into()))));
        frames(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some("Couldn’t copy the image"));
    }

    #[test]
    fn the_copy_keys_copy_the_picture_in_the_viewer() {
        let _serial = crate::test_support::serial();
        let mut rt = viewer(crate::scene_lightbox);
        rt.key(copy_key());
        frames(&mut rt);
        assert!(rt.take_copy_request().is_some_and(|w| w.has_pending_image()));
        // A plain C is the review's own key, and isn't a copy.
        rt.key(KeyEvent::from(Key::Text("c".into())));
        frames(&mut rt);
        assert!(rt.take_copy_request().is_none());
    }

    #[test]
    fn a_diagram_copies_as_its_source() {
        let _serial = crate::test_support::serial();
        let mut rt = viewer(crate::scene_lightbox_diagram);
        let entry = rt.state.lightbox.shown.as_ref().and_then(Shown::current).cloned().expect("a diagram");
        let Shot::Diagram { source } = &entry.shot else { panic!("{entry:?}") };
        assert_eq!(copies(&rt.state, &entry), Copies::Source);
        click(&mut rt, "lightbox-copy");
        let write = rt.take_copy_request().expect("a copy was asked for");
        assert!(!write.has_pending_image());
        assert_eq!(write.content().text(), source.trim());
        assert_eq!(rt.state.store.toast.as_deref(), Some("Copied diagram source"));
    }

    #[test]
    fn what_copy_says_follows_what_the_clipboard_answered() {
        use rune::CopyImageError as E;
        assert_eq!(copied(&Ok(())), Some("Copied image"));
        assert_eq!(copied(&Err(E::TooLarge)), Some("That image is too large to copy"));
        assert_eq!(copied(&Err(E::Failed("denied".into()))), Some("Couldn’t copy the image"));
        assert_eq!(copied(&Err(E::NotReady)), Some("Couldn’t copy the image"));
        assert_eq!(copied(&Err(E::Superseded)), None, "something copied since has its own say");
    }

    #[test]
    fn the_button_names_what_it_copies_and_why_it_cant_yet() {
        assert_eq!(Copies::Image.label(), "Copy Image");
        assert_eq!(Copies::Source.label(), "Copy Diagram Source");
        assert_eq!(Copies::Image.tip(), ("Copy Image", tips::keys("mod+c")), "its keys are the tip's keycaps, not its words");
        assert!(tips::keys("mod+c").is_some());
        assert_eq!(Copies::NotYet.label(), "Copy Image", "the button keeps its name while the picture loads");
        assert_eq!(Copies::NotYet.tip(), ("The image is still loading", None));
    }
}
