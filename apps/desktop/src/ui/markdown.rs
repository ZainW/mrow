//! Descriptions and comments: markdown drawn with rune-kit, in the reading face, with
//! `<details>` sections that fold and pictures loaded through the forge's CLI.

use std::cell::LazyCell;
use std::ops::Range;
use std::rc::Rc;

use rune::{El, InlineAlign, InlineBox, Tx, col, el, row, text};
use rune_kit::markdown::{Block, Dialect, parse_cached_with, parse_cached_with_transform};
use rune_kit::search::Fold;
use rune_kit::{Case, Collapsible, ControlSize, InlineDecorations, InlineTextCtx, InputEdit, InputTransform, Kit, Markdown, MarkdownStyle};
use rune_markdown::{Event, LinkType, Options, Parser, Tag};
use std::collections::{BTreeMap, BTreeSet};

use crate::app::App;
use crate::data::forge::Forge;
use crate::data::markup::{self, Section};
use crate::ui::icons as I;
use crate::ui::images;
use crate::ui::lightbox;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, serif, ui};

mod definitions;

pub struct Doc<'a> {
    /// Names the document, so its folded sections keep their state.
    pub key: &'a str,
    pub source: &'a str,
    /// The project's web URL, for relative links and uploads.
    pub base: Option<String>,
    /// Whose `#12` and `!12` are links to the forge's pages.
    pub forge: Forge,
    pub size: f32,
    pub serif: bool,
    /// The text is still arriving (an answer streaming in), so only its tail is parsed again.
    pub streaming: bool,
    /// Part of the selected review's thread (its description or a comment): its pictures and
    /// diagrams open in the lightbox with the thread's others. Otherwise each opens alone.
    pub in_thread: bool,
    /// A finished thread's comment: its words in the secondary ink, at full strength.
    pub secondary: bool,
}

/// The text's colour, the muted one, a link's and a rule's are the kit's own, which `Pal::kit`
/// takes from the palette.
pub fn style(p: &Pal, k: &Kit, size: f32, reading: bool) -> MarkdownStyle {
    let face = |s: f32, w: f32| if reading { serif(s, w) } else { ui(s, w) };
    let found = crate::ui::theme::find_colors(k);
    MarkdownStyle::from_kit(k)
        .highlight_current_bg(found.current_bg)
        .highlight_current_fg(found.current_fg)
        .highlight_current_ring(found.current_ring)
        .link_underline(p.accent.alpha(0.35))
        .inline_code_bg(p.hover)
        .code_block(p.well, p.line)
        .code_block_padding(12.0, 10.0)
        .wide_fade(28.0)
        .quote(p.strong_line, 2.0, 12.0, p.secondary)
        .body_font(face(size, 400.0).lines(1.5))
        .heading_font(1, face((size * 1.5).round(), SEMIBOLD).lines(1.25))
        .heading_font(2, face((size * 1.3).round(), SEMIBOLD).lines(1.25))
        .heading_font(3, face((size * 1.12).round(), SEMIBOLD).lines(1.3))
        .heading_font(4, face(size, SEMIBOLD).lines(1.3))
        .code_block_font(mono((size * 0.8).round().max(12.0), 400.0).lines(1.45))
        .inline_code_font(0.86, 400.0)
        .strong_weight(SEMIBOLD)
        .list(size * 1.3, size * 0.3)
        .diff(p.added_line, p.removed_line)
}

pub fn markdown(s: &App, p: &Pal, k: &Kit, doc: Doc<'_>) -> El {
    markdown_inside(s, p, k, doc, 0)
}

/// `markdown`, for the body of a section that's the `depth`th inside another.
fn markdown_inside(s: &App, p: &Pal, k: &Kit, doc: Doc<'_>, depth: usize) -> El {
    let sections = markup::parse_inside(doc.source, depth);
    let mut c = col().w_full().gap(doc.size * 0.75);
    for (index, section) in sections.into_iter().enumerate() {
        match section {
            Section::Markdown(text) => c = c.child(block(s, p, k, &doc, index, &text)),
            Section::Details { summary, open, body } => {
                let key = format!("{}#{index}", doc.key);
                let expanded = s.details.get(&key).copied().unwrap_or(open);
                c = c.child(details(s, p, k, &doc, key, &summary, expanded, &body, depth));
            }
        }
    }
    c
}

/// One text `markdown` draws of a document, in the order it draws them: what find reads.
pub struct Part {
    /// The part's name: `block_key` of its document and place there, or its section's key.
    pub key: String,
    /// A block as `Markdown` is given it, or a section's summary as it's written.
    pub source: String,
    /// What makes the block's links whole as it's parsed.
    links: Option<InputTransform>,
    /// A folded section's summary line, which is plain text.
    pub summary: bool,
    /// The sections it's inside, outermost first: the keys `App::details` opens them with, and
    /// whether each is written open.
    pub inside: Rc<[(String, bool)]>,
}

/// The name of block `index` of the document `doc` (`Doc::key`).
pub fn block_key(doc: &str, index: usize) -> String {
    format!("{doc}@{index}")
}

/// Every text `markdown` draws of `source`, the document `key`, folded sections' too.
pub fn parts(key: &str, source: &str, base: Option<&str>) -> Vec<Part> {
    let mut out = Vec::new();
    parts_in(key, source, base, &Rc::default(), &mut out);
    out
}

fn parts_in(key: &str, source: &str, base: Option<&str>, inside: &Rc<[(String, bool)]>, out: &mut Vec<Part>) {
    for (index, section) in markup::parse_inside(source, inside.len()).into_iter().enumerate() {
        match section {
            Section::Markdown(text) => {
                let (source, _sizes) = markup::strip_sizes(&text);
                let links = whole_links(&source, base);
                out.push(Part { key: block_key(key, index), source, links, summary: false, inside: inside.clone() });
            }
            Section::Details { summary, open, body } => {
                let section = format!("{key}#{index}");
                out.push(Part { key: section.clone(), source: summary, links: None, summary: true, inside: inside.clone() });
                let inside = inside.iter().cloned().chain([(section.clone(), open)]).collect();
                parts_in(&section, &body, base, &inside, out);
            }
        }
    }
}

impl Part {
    /// Where `query` is in a block as it's drawn, each match as the ranges of `source` that
    /// `Markdown::highlights` takes.
    pub fn find(&self, query: &str, fold: Fold) -> Vec<Vec<Range<usize>>> {
        match &self.links {
            Some(links) => Markdown::find_with_transform(&self.source, query, Case::Folded(fold), Dialect::new(), links),
            None => Markdown::find(&self.source, query, Case::Folded(fold)),
        }
    }
}

fn block(s: &App, p: &Pal, k: &Kit, doc: &Doc<'_>, index: usize, source: &str) -> El {
    let (source, _sizes) = markup::strip_sizes(source);
    let links = whole_links(&source, doc.base.as_deref());
    let found = crate::ui::detail::find::in_block(s, doc.key, index);
    let base = doc.base.clone();
    let base_for_images = doc.base.clone();
    let loaded = images::lookup(s);
    let (pal, mark, refs, size) = (*p, doc.forge, doc.base.clone(), doc.size);
    let cards = crate::ui::hover::references(s, doc.forge, doc.base.as_deref(), doc.key, &source);
    let frames = Rc::new(lightbox::Frames::new(s, doc.key, doc.base.clone(), doc.in_thread));
    let diagrams = frames.clone();
    let diagram_key = {
        let (key, in_thread, showing) = frames.diagram_key();
        (key.to_string(), in_thread, showing.map(str::to_string), pal.dark)
    };
    let style = style(p, k, doc.size, doc.serif);
    let style = if doc.secondary { style.text(p.secondary).muted(p.secondary) } else { style };
    let markdown = Markdown::new(source)
        .style(style)
        .highlights(found)
        .selectable(true)
        .scroll_wide(true)
        .streaming(doc.streaming)
        // Answers arrive a word at a time; the structure streams, the words don't animate.
        .streaming_motion(false)
        .on_inline_text_key((pal.dark, doc.base.clone(), doc.forge, &cards))
        .on_inline_text(move |ctx, content| references(ctx, content, &pal, mark, refs.as_deref(), size, cards.as_ref()))
        .images(move |src| loaded(src, base_for_images.as_deref()))
        .image_frame(move |e, frame| frames.picture(e, frame))
        .diagram_frame(move |card, frame| diagrams.diagram(card, frame))
        .diagram_frame_key(diagram_key)
        // One with no address, as `[a]()` or a definition there was no room for, is only its words.
        .link_targets(|url| !url.is_empty())
        // All the handler reads, so rune-kit keeps a settled block with links as an answer arrives.
        .on_link_key(doc.base.as_deref())
        .on_link_tx(move |_: &mut App, url: &str, tx: &mut Tx| {
            let _ = tx.open_url(&resolve_link(url, base.as_deref()));
        });
    let markdown = match links {
        Some(links) => markdown.input_transform(links),
        None => markdown,
    };
    markdown.build(k).w_full()
}

/// The blocks `source`, a run of markdown on its own, is drawn as. The page keeps the same parse.
pub fn blocks(source: &str, base: Option<&str>) -> Rc<Vec<Block>> {
    let (source, _sizes) = markup::strip_sizes(source);
    match whole_links(&source, base) {
        Some(links) => parse_cached_with_transform(&source, Dialect::new(), &links),
        None => parse_cached_with(&source, Dialect::new()),
    }
}

/// Whether `source` writes a link's destination: after a link's `](`, or a definition's `]:`.
fn writes_links(source: &str) -> bool {
    source.contains("](") || source.contains("]:")
}

/// What makes the links of the block `source` whole as rune-kit parses it, when it writes any:
/// Rune offers Open Link and Copy Link only on a whole address. rune-kit keeps the parse by the
/// block and the project's address, reads only what's new of a block still arriving, and takes
/// matches and highlights by the block as it's written.
fn whole_links(source: &str, base: Option<&str>) -> Option<InputTransform> {
    // Without a project's address, only what the definitions come to needs looking after.
    if !(source.contains("]:") || base.is_some() && writes_links(source)) {
        return None;
    }
    let base = base.map(str::to_string);
    let key = base.clone();
    Some(InputTransform::new(move |written: &str| absolute_links(written, base.as_deref())).key(key))
}

/// A link as written, made absolute against the project's web URL.
pub fn resolve_link(url: &str, base: Option<&str>) -> String {
    if url.contains("://") || url.starts_with("mailto:") {
        return url.to_string();
    }
    let Some(base) = base else { return url.to_string() };
    if let Some(path) = url.strip_prefix('/') {
        // Root-relative: on the forge's host.
        let host_end = base.find("://").map(|s| s + 3).and_then(|s| base[s..].find('/').map(|e| e + s)).unwrap_or(base.len());
        return format!("{}/{path}", &base[..host_end]);
    }
    format!("{}/{url}", base.trim_end_matches('/'))
}

/// What to write into `source` before rune-kit reads it. Each link's destination is made absolute,
/// as [`resolve_link`] reads it. Pictures keep theirs: they load through the forge's CLI. A
/// definition used past what there's room for loses its address, so only the words of its links and
/// pictures are left.
fn absolute_links(source: &str, base: Option<&str>) -> Vec<InputEdit> {
    links_within(source, base, source.len().max(definitions::SHARED))
}

fn links_within(source: &str, base: Option<&str>, room: usize) -> Vec<InputEdit> {
    if !writes_links(source) {
        return Vec::new();
    }
    // rune-kit takes maths out before it reads the rest, so what's a link or code to it can differ
    // from what's read here. In nearly every text there's room for all that could be a link.
    let reading = read(source, base);
    if definitions::past_room(source, reading.surely_literal(source), room, |colon| Some(reading.grown(colon))).is_empty() {
        return reading.edits().collect();
    }
    // Where there isn't, maths is written as text. Then the two read the same, so what's code is
    // left out of the count, and what's dropped is a definition and never a line of code.
    let plain = Plain::new(source, &reading);
    let mut reading = read(&plain.text, base);
    let grown = |colon| reading.definitions.contains_key(&colon).then(|| reading.grown(colon));
    let mut edits = Vec::new();
    for colon in definitions::past_room(&plain.text, &reading.literal, room, grown) {
        // Only the address goes. With no definition, another of the same label would take its place,
        // and with nothing after its `:`, it would take the line under it.
        edits.extend(reading.definitions.remove(&colon).map(|(rest, _)| InputEdit::new(rest, " <>")));
    }
    edits.extend(reading.edits());
    for edit in &mut edits {
        edit.range = plain.written(edit.range.start)..plain.written(edit.range.end);
    }
    // rune-kit keeps the first of the edits in one place.
    edits.extend(plain.edits);
    edits
}

/// What's after the `:` of a definition, and what makes its destination absolute.
type Written = (Range<usize>, Option<InputEdit>);

/// What a block's links are, read as rune-kit reads them but for its maths.
struct Reading {
    /// What makes each destination absolute that's written in its link. A link only one of the two
    /// finds stays as it's written, and a click still resolves it.
    links: Vec<InputEdit>,
    /// Each definition, by where its `:` is.
    definitions: BTreeMap<usize, Written>,
    /// What shows as it's written, in order: code, HTML, and addresses in `<` and `>`.
    literal: Vec<Range<usize>>,
    /// Where the last paragraph starts.
    paragraph: usize,
}

impl Reading {
    fn edits(self) -> impl Iterator<Item = InputEdit> {
        self.links.into_iter().chain(self.definitions.into_values().filter_map(|(_, whole)| whole))
    }

    /// What's `literal` to rune-kit too. An equation on lines of its own is blanked out before it
    /// reads what's code, so with one of those nothing is sure. Maths in a line changes none of it.
    fn surely_literal(&self, source: &str) -> &[Range<usize>] {
        let mut start = 0;
        let equation = source.split_inclusive(['\n', '\r']).any(|line| {
            start += line.len();
            // Its first line is only a mark, after those of the quotes and lists it's in.
            let mark = line.trim_end().trim_start_matches(|c: char| c.is_whitespace() || c.is_ascii_digit() || ">-+*.)[]xX".contains(c));
            let at = start - line.len() + (line.trim_end().len() - mark.len());
            matches!(mark, "$$" | "$" | "\\[") && self.literal.get(self.literal.partition_point(|range| range.end <= at)).is_none_or(|range| at < range.start)
        });
        if equation { &[] } else { &self.literal }
    }

    /// How much longer the definition with its `:` at `colon` is made.
    fn grown(&self, colon: usize) -> usize {
        match self.definitions.get(&colon) {
            Some((_, Some(whole))) => whole.replacement.len().saturating_sub(whole.range.len()),
            _ => 0,
        }
    }
}

/// What rune-kit parses with.
const OPTIONS: Options = Options::ENABLE_STRIKETHROUGH.union(Options::ENABLE_TABLES).union(Options::ENABLE_TASKLISTS).union(Options::NO_TABLE_CELL_PADDING);

fn read(source: &str, base: Option<&str>) -> Reading {
    let parser = Parser::new_ext_with_max_block_depth(source, OPTIONS, 1024);
    let definitions = parser.reference_definitions().clone();
    let whole = |within: Range<usize>, dest: &str| {
        let whole = resolve_link(dest, base);
        let (start, written) = (within.start, &source[within]);
        // A destination written with escapes is left as it is; a click still resolves it. Only a
        // space, a quote's mark or a `<` is before one that isn't.
        let first = |at: &usize| written[..*at].trim_start_matches([' ', '\t', '\n', '\r', '>', '<']).is_empty();
        let at = start + written.find(dest).filter(|_| !dest.is_empty() && whole != dest).filter(first)?;
        Some(InputEdit::new(at..at + dest.len(), whole))
    };
    let (mut links, mut literal, mut paragraph) = (Vec::new(), Vec::new(), 0);
    // The definitions pictures use, known by where they're written, since labels match however
    // they're spaced or cased.
    let mut pictured = BTreeSet::new();
    for (event, range) in parser.into_offset_iter() {
        match event {
            Event::Start(Tag::Link { link_type: LinkType::Inline, dest_url, .. }) => {
                links.extend(source[range.clone()].rfind("](").and_then(|at| whole(range.start + at + 2..range.end, &dest_url)));
            }
            Event::Start(Tag::Image { id, .. }) => pictured.extend(definitions.get(&id).map(|def| def.span.start)),
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::Link { link_type: LinkType::Autolink | LinkType::Email, .. })
            | Event::Code(_)
            | Event::InlineHtml(_) => literal.push(range),
            Event::Start(Tag::Paragraph) => paragraph = range.start,
            _ => {}
        }
    }
    // One definition can serve any number of links, and is made whole once.
    let written = definitions.iter().filter_map(|(_, def)| {
        let rest = def.span.start + label_end(&source[def.span.clone()])?..def.span.end;
        let whole = if pictured.contains(&def.span.start) { None } else { whole(rest.clone(), &def.dest) };
        Some((rest.start - 1, (rest, whole)))
    });
    Reading { links, definitions: written.collect(), literal, paragraph }
}

/// A text with nothing in it that rune-kit reads apart from the rest. The marks of maths outside
/// code are written as the characters they are, and so is a `|` the last paragraph starts with,
/// which can be the first line of a table still arriving.
struct Plain {
    text: String,
    edits: Vec<InputEdit>,
    /// Where each edit ends, in `text` and in the text as it was.
    ends: Vec<(usize, usize)>,
}

impl Plain {
    fn new(source: &str, reading: &Reading) -> Plain {
        let mut plain = Plain { text: String::with_capacity(source.len()), edits: Vec::new(), ends: Vec::new() };
        let bytes = source.as_bytes();
        let mut literal = reading.literal.iter().peekable();
        let (mut at, mut done) = (0, 0);
        while at < bytes.len() {
            if let Some(range) = literal.next_if(|range| range.start <= at) {
                at = at.max(range.end);
                continue;
            }
            let (len, shown) = match (bytes[at], bytes.get(at + 1)) {
                (b'$', _) => (1, "&#36;"),
                (b'\\', Some(b'(')) => (2, "&#40;"),
                (b'\\', Some(b'[')) => (2, "&#91;"),
                (b'|', _) if at == reading.paragraph => (1, "&#124;"),
                // What's after another `\` isn't read as a mark.
                (byte, _) => {
                    at += if byte == b'\\' { 2 } else { 1 };
                    continue;
                }
            };
            plain.text.push_str(&source[done..at]);
            plain.text.push_str(shown);
            plain.edits.push(InputEdit::new(at..at + len, shown));
            at += len;
            done = at;
            plain.ends.push((plain.text.len(), done));
        }
        plain.text.push_str(&source[done..]);
        plain
    }

    /// Where what's at `at` of the text is in the text as it was.
    fn written(&self, at: usize) -> usize {
        let before = self.ends.partition_point(|&(end, _)| end <= at);
        self.ends[..before].last().map_or(at, |&(end, was)| was + at - end)
    }
}

/// Where a definition's `]:` ends: at the first bracket that isn't escaped.
fn label_end(definition: &str) -> Option<usize> {
    let mut escaped = false;
    let close = definition.bytes().position(|b| {
        let closes = b == b']' && !escaped;
        escaped = b == b'\\' && !escaped;
        closes
    })?;
    definition[close..].starts_with("]:").then_some(close + 2)
}

#[allow(clippy::too_many_arguments)]
fn details(s: &App, p: &Pal, k: &Kit, doc: &Doc<'_>, key: String, summary: &str, expanded: bool, body: &str, depth: usize) -> El {
    let size = doc.size;
    let face = if doc.serif { serif(size, MEDIUM) } else { ui(size, MEDIUM) };
    let toggle_key = key.clone();
    let (words, ink) = (summary.to_string(), if doc.secondary { p.secondary } else { p.text });
    let found = crate::ui::detail::find::in_summary(s, k, &key);
    let mut fold = Collapsible::new(summary, expanded)
        .key(format!("details-{key}"))
        .control_size(ControlSize::Small)
        .arrow_start()
        .arrow_always()
        .arrow_glyph(&I::CHEVRON_RIGHT)
        .arrow_size(size * 0.7)
        .arrow_color(p.tertiary)
        .grow_header()
        .title_with(move |_, _| text(words).font(face).color(ink).text_highlights(found).wrap().shrink().min_w(0.0))
        .on_toggle_tx(move |s: &mut App, tx: &mut Tx| {
            // Folding a section is a frequent click: it lands at once, chevron and all.
            tx.instant();
            s.details.insert(toggle_key.clone(), !expanded);
        });
    // Built only while open: folded, it has no scroll or field of its own to keep, and Rune keeps
    // the parse by content, so opening it again costs a layout rather than a parse.
    if expanded {
        let inner = Doc {
            key: &key,
            source: body,
            base: doc.base.clone(),
            forge: doc.forge,
            size,
            serif: doc.serif,
            streaming: false,
            in_thread: doc.in_thread,
            secondary: doc.secondary,
        };
        // The rule hangs under the chevron and the text under the summary's: the header's chevron
        // box is 16 points and its gap 6.
        fold = fold.child(
            row()
                .w_full()
                .pt(size * 0.6)
                .pl(7.0)
                .gap(13.0)
                .child(el().w(2.0).self_stretch().radius(1.0).fill(p.line))
                .child(markdown_inside(s, p, k, inner, depth + 1).grow(1.0).shrink().min_w(0.0)),
        );
    }
    fold.build(k)
}

/// `#12` and `!12` in prose become the forge's issue and merge request links, which is what they
/// are on the web. Only what's certain is linked: a cross-project `group/project#12` and marks
/// outside the plain text (code, links, maths) are left as written.
/// A pill for a request Mrow has gets its hover card from `cards` (experimental).
fn references(
    ctx: &InlineTextCtx<'_>,
    content: &str,
    p: &Pal,
    forge: Forge,
    base: Option<&str>,
    size: f32,
    cards: Option<&crate::ui::hover::References>,
) -> InlineDecorations {
    let mut out = InlineDecorations::new();
    let Some(base) = base.map(|b| b.trim_end_matches('/')) else { return out };
    let font = mono((size * 0.86).round().max(11.0), 600.0);
    let cards = LazyCell::new(|| cards.map(|cards| (cards, cards.block_key(content))));
    for run in ctx.plain_runs() {
        for (at, mark, number) in marks(&content[run.clone()]) {
            let range = run.start + at..run.start + at + number.len() + 1;
            let url = match (forge, mark) {
                (Forge::Gitlab, '#') => format!("{base}/-/issues/{number}"),
                (Forge::Gitlab, '!') => format!("{base}/-/merge_requests/{number}"),
                (Forge::Github, '#') => format!("{base}/issues/{number}"),
                // GitHub has no `!12`, and neither forge has a third mark.
                _ => continue,
            };
            let label = &content[range.clone()];
            let width = rune::text::measure(label, &[], font, None).0 + 9.0;
            let slot = InlineBox::new(width, size * 1.15).align(InlineAlign::TextCenter);
            let pill = row()
                .key(format!("ref-{}-{number}", range.start))
                .center()
                .radius(5.0)
                .fill(p.accent_soft)
                .role("link")
                .help(format!("Open in {}", forge.name()))
                .focusable(true)
                .press_on_return()
                .child(text(label.to_string()).font(font).color(p.text))
                .on_press(move |_: &mut App, tx: &mut Tx| {
                    let _ = tx.open_url(&url);
                });
            let pill = match &*cards {
                Some((cards, block)) => cards.pill(pill, forge, mark, number, block, range.start),
                None => pill,
            };
            out.push_box_replacing(range, slot, pill);
        }
    }
    out
}

/// Every `#12` or `!12` in `prose` as its byte offset, mark and number, skipping ones that carry
/// on from a word or path (`abc#12`, `group/project#12`) or read as something else (`#12a`).
fn marks(prose: &str) -> Vec<(usize, char, &str)> {
    let bytes = prose.as_bytes();
    let joins = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'/' | b'.' | b'-' | b':');
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let mark = bytes[i];
        if (mark == b'#' || mark == b'!') && (i == 0 || !joins(bytes[i - 1])) {
            let mut end = i + 1;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > i + 1 && (end == bytes.len() || !joins(bytes[end])) {
                found.push((i, mark as char, &prose[i + 1..end]));
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://gitlab.example.com/team/ledger";

    #[test]
    fn links_are_made_whole_and_pictures_are_left() {
        // The block as rune-kit parses it: edits in order, the first of a place kept.
        let whole = |source: &str| {
            let mut edits = whole_links(source, Some(BASE)).map_or(Vec::new(), |_| absolute_links(source, Some(BASE)));
            edits.sort_by_key(|edit| edit.range.start);
            edits.dedup_by_key(|edit| edit.range.start);
            let mut made = source.to_string();
            for edit in edits.into_iter().rev() {
                made.replace_range(edit.range, &edit.replacement);
            }
            made
        };
        assert_eq!(whole("[a](docs/a.md \"A\")"), format!("[a]({BASE}/docs/a.md \"A\")"));
        assert_eq!(whole("[root](/uploads/x.log)"), "[root](https://gitlab.example.com/uploads/x.log)");
        assert_eq!(whole("[![shot](/uploads/s.png)](b.md)"), format!("[![shot](/uploads/s.png)]({BASE}/b.md)"));
        assert_eq!(whole("[a][d] and [d]\n\n[d]: docs/d.md"), format!("[a][d] and [d]\n\n[d]: {BASE}/docs/d.md"));
        assert_eq!(absolute_links(&format!("{}\n\n[d]: docs/d.md", "[d] ".repeat(100)), Some(BASE)).len(), 1, "written over once, however many links use it");
        for kept in [
            "[x](\\_y.md)",
            "[x][d]\n\n[d]: \\_y.md \"_y.md\"",
            "[x](https://a.example/y)",
            "![p](/uploads/p.png)",
            "`[x](y.md)`",
            "```\n[x](y.md)\n```",
            "![p][d]\n\n[d]: p.png",
        ] {
            assert_eq!(whole(kept), kept);
        }
        // What the forges read as a footnote is a link to rune-kit, however deep.
        assert_eq!(whole("[^a]\n\n[^a]: docs/a.md"), format!("[^a]\n\n[^a]: {BASE}/docs/a.md"));
        let quoted = "> ".repeat(400);
        assert_eq!(whole(&format!("{quoted}[a](a.md)")), format!("{quoted}[a]({BASE}/a.md)"));
        assert!(whole_links("[a](b.md)", None).is_none());
        // A definition a picture shares keeps its address, so the picture still loads through
        // the forge's CLI rather than as a plain web address.
        let shared = "![preview][asset]\n\n[download][asset]\n\n[asset]: /uploads/abc/shot.png\n";
        assert_eq!(whole(shared), shared);
        // Labels match however they're spaced or cased.
        let spaced = "![preview][Asset  one]\n\n[download][asset one]\n\n[asset one]: /uploads/abc/shot.png\n";
        assert_eq!(whole(spaced), spaced);
    }

    /// The blocks `source` is drawn as, with no copy of them left in rune-kit's cache.
    fn parsed(source: &str, base: Option<&str>) -> Vec<Block> {
        match whole_links(source, base) {
            Some(links) => rune_kit::markdown::parse_with_transform(source, Dialect::new(), &links),
            None => rune_kit::markdown::parse_with(source, Dialect::new()),
        }
    }

    /// The bytes rune-kit keeps of the addresses in `source`, and of its pictures' titles.
    fn addresses_kept(source: &str, base: Option<&str>) -> usize {
        definitions::tests::kept(&parsed(source, base)).iter().map(|address| address.len()).sum()
    }

    #[test]
    fn an_address_written_once_is_not_copied_for_any_number_of_links() {
        let long = "b".repeat(16_000);
        let many = |piece: &str| piece.repeat(4_000);
        // Each comes to 64 MB of copies.
        for (uses, definition) in [
            (many("[a] "), format!("[a]: {long}")),
            (many("[a]\n\n"), format!("[a]: {long} \"A title\"")),
            (many("- [b][a]\n"), format!("> [a]:\n> <{long}>")),
            (format!("|a|\n|-|\n{}", many("|[a]|\n")), format!("[a]: {long}")),
            (many("![x][a]\n\n"), format!("[a]: {long}")),
            (many("![x][a]\n\n"), format!("[a]: c \"{long}\"")),
            (many("[a\\]: x] "), format!("[a\\]: x]: {long}")),
            // The second would take the first one's place.
            (many("[a] "), format!("[a]: {long}\n[a]: {long}")),
            // A footnote's label on the forge, and a link's here.
            (many("[^a] "), format!("[^a]: {long}")),
            (format!("{}{}", "> ".repeat(400), many("[a] ")), format!("{}[a]: {long}", "> ".repeat(400))),
            // The maths before it ends the paragraph, which makes it a definition.
            (many("[a] "), format!("$$\nx\n$$\n[a]: {long}")),
            // The "`" in it is blanked out with it, so what's after it is links and not code.
            (format!("$$\n`\n$$\n{}`", many("[a] ")), format!("[a]: {long}")),
            (format!("> - $$\n>   `\n>   $$\n>   {}`", many("[a] ")), format!("[a]: {long}")),
            (format!("\\[\n`\n\\]\n{}`", many("[a] ")), format!("[a]: {long}")),
            (format!("$\n`\n$\n{}`", many("[a] ")), format!("[a]: {long}")),
            // Maths is read with `a` written over the marks in it.
            (format!("$x*y$ z* {}", many("[$*$] ")), format!("[$a$]: {long}")),
            (format!("|a|\n|-|\n{}", many("|[a\\|b]|\n")), format!("[a|b]: {long}")),
            (many("> [a\n> b]\n"), format!("[a b]: {long}")),
            // Too long to be a label, so the one before it is.
            (format!("[a][{}] ", "x".repeat(1_000)).repeat(500), format!("[a]: {long}")),
        ] {
            let source = format!("{uses}\n\n{definition}\n\n[c]\n\n[c]: https://a.example/c\n");
            for base in [None, Some(BASE)] {
                let kept = addresses_kept(&source, base);
                assert!((19..=2 * definitions::SHARED).contains(&kept), "{kept} bytes for {:?}…", source.chars().take(24).collect::<String>());
            }
            let pictures = lightbox::extract(&[("a".into(), &source)], None).len();
            assert!(pictures <= 2 * definitions::SHARED / long.len() || definition.contains(" c "), "{pictures} pictures in the viewer");
        }
        // As many as anyone writes keep theirs, and so do pictures written into a comment.
        let source = format!("{}\n\n[a]: https://a.example/{}", "[a] ".repeat(400), "b".repeat(200));
        assert_eq!(addresses_kept(&source, Some(BASE)), 400 * 218);
        let picture = format!("data:image/png;base64,{}", "b".repeat(150_000));
        let source = format!("![][1]\n\n![image2][image2]\n\n[1]: <{picture}>\n\n[image2]: <{picture}> \"Two\"");
        assert_eq!(addresses_kept(&source, Some(BASE)), 2 * picture.len() + 3);
    }

    /// Python with a line like a definition: `[0]`, and an address of a thousand letters. Were each
    /// `a[0]` over it a link, there'd be no room for them.
    fn python() -> String {
        format!("{}if a[0]: test(\"{}\")", "print(a[0])\n".repeat(110), "x".repeat(1_000))
    }

    const DOCS: &str = "https://docs.example/a.md";

    #[test]
    fn code_is_not_counted_as_links_and_is_never_written_into() {
        use definitions::tests::{code, kept};
        let python = python();
        let each = |start: &str| python.lines().map(|line| format!("{start}{line}\n")).collect::<String>();
        let fence = format!("```python\n{python}\n```");
        let line = python.replace('\n', " ");
        for (written, shown) in [
            (fence.clone(), &python),
            (format!("~~~\n{python}\n~~~"), &python),
            (each("    "), &python),
            (format!("> ```\n{}> ```", each("> ")), &python),
            (format!("- ```\n{}  ```", each("  ")), &python),
            (format!("Run `{line}` first."), &line),
            (format!("It costs $5 to run.\n\n{fence}"), &python),
            // Such an equation can change what's code, so here it's written as text.
            (format!("$$\nx\n$$\n\n{fence}"), &python),
        ] {
            let source = format!("The [docs][0] say how.\n\n[0]: {DOCS}\n\n{written}\n");
            for base in [None, Some(BASE)] {
                let blocks = parsed(&source, base);
                assert_eq!(kept(&blocks), [DOCS], "{:?}…", &written[..24]);
                assert!(code(&blocks) == [shown.as_str()], "the code of {:?}… is as it was written", &written[..24]);
            }
            assert!(written.contains("$$") || absolute_links(&source, Some(BASE)).is_empty());
            // The same with another definition that there's no room for.
            let source = format!("{source}\n{}\n\n[a]: {}\n", "[a] ".repeat(4_000), "b".repeat(16_000));
            let blocks = parsed(&source, Some(BASE));
            assert_eq!(kept(&blocks).iter().filter(|address| !address.is_empty()).collect::<Vec<_>>(), [&DOCS]);
            assert!(code(&blocks) == [shown.as_str()], "the code of {:?}… is as it was written", &written[..24]);
        }
        // An equation in a line stays one beside it, and so does a prompt alone on a line of code.
        let source = format!("The [docs][0] say $x^2$.\n\n[0]: {DOCS}\n\n{fence}\n\n```sh\n$\n```\n");
        assert_eq!(absolute_links(&source, Some(BASE)), []);
        assert_eq!(code(&parsed(&source, Some(BASE))), ["$x^2$", &python, "$"]);
        // Nothing is written into an ordinary comment, maths or not, with a thousand lines of code.
        let code = "if a[0]: print(b[1], \"$HOME\")\n".repeat(1_000);
        let source = format!("As [the docs][0] and [1] say, $x*y$ is *less*.\n\n```python\n{code}```\n\nSee `a[0]: b`.\n\n[0]: {DOCS}\n[1]: {DOCS}\n");
        assert_eq!(absolute_links(&source, None), []);
        assert_eq!(absolute_links(&source, Some(BASE)), []);
    }

    #[test]
    fn code_is_copied_as_it_was_written() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        describe(&mut rt, format!("The [docs][0] say how.\n\n[0]: {DOCS}\n\n```python\n{}\n```\n", python()));
        assert!(rt.find(DOCS).is_some(), "the link keeps its address");
        let line = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|text| text.starts_with("print(a[0])"))).expect("the code");
        let (x, y) = (line.rect[0] + 2.0, line.rect[1] + 8.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        for key in ['a', 'c'] {
            rt.key(rune::KeyEvent { key: rune::Key::Command(key), mods: rune::Mods { cmd: true, ..Default::default() } });
            rt.frame(1.0 / 60.0);
        }
        let copied = clipboard.text().expect("copying wrote the clipboard").to_string();
        assert!(copied.contains(&python()), "{copied}");
    }

    #[test]
    fn a_details_section_opens_from_the_keyboard_and_says_it_is_open() {
        use rune::{Env, Key, KeyEvent};
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_to_review(s));
        let settle = |rt: &mut rune::Runtime<App>| {
            for _ in 0..30 {
                if !rt.frame(1.0 / 60.0) {
                    break;
                }
            }
        };
        settle(&mut rt);
        let fold = |rt: &rune::Runtime<App>| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("details-") && k.ends_with("-trigger")))
                .expect("the description's section")
        };
        let head = fold(&rt);
        assert_eq!((head.role, head.expanded, head.focusable, head.label.as_deref()), ("button", Some(false), true, Some("How I tested it")));
        let key = head.key.clone().unwrap();
        for (with, open) in [(Key::Enter, true), (Key::Text(" ".into()), false)] {
            let focus = key.clone();
            rt.update(move |_, tx| tx.focus(focus.clone(), true));
            settle(&mut rt);
            rt.key(KeyEvent::from(with));
            settle(&mut rt);
            assert_eq!(fold(&rt).expanded, Some(open));
            assert_eq!(rt.state.details.values().copied().collect::<Vec<_>>(), [open], "the app still holds which are open");
            assert_eq!(rt.elements().iter().any(|e| e.role == "region" && e.label.as_deref() == Some("How I tested it")), open);
        }
    }

    /// The window as `main` builds it, on a made-up scene, with find in a review switched on.
    fn window(scene: fn(&mut App)) -> rune::Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        let prefs = crate::data::prefs::Prefs { experimental_find: true, ..Default::default() };
        crate::data::prefs::set_ephemeral(Some(prefs));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(move |s, _| scene(s));
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut rune::Runtime<App>) {
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }
    }

    /// The selected request's project address and its host's, neither ending in a slash.
    fn addresses(rt: &rune::Runtime<App>) -> (String, String) {
        let base = rt.state.store.selected().and_then(|item| item.project_url()).expect("the request's project");
        let base = base.trim_end_matches('/').to_string();
        let host = base.match_indices('/').nth(2).map_or(base.clone(), |(at, _)| base[..at].to_string());
        (base, host)
    }

    /// Writes `text` as the selected request's description.
    fn describe(rt: &mut rune::Runtime<App>, text: String) {
        rt.update(move |s, _| {
            let id = s.store.selected_id.clone().expect("a selected request");
            let open = &mut s.store.accounts.get_mut(&s.store.forge).expect("the account").open;
            open.iter_mut().find(|m| m.id == id).expect("the selected request").description = text.clone();
        });
        settle(rt);
    }

    /// Everything the window draws: where each element is and what it says.
    fn drawn(rt: &rune::Runtime<App>) -> Vec<String> {
        rt.elements().into_iter().map(|e| format!("{} {:?} {} {:?} {:?} {:?}", e.path, e.key, e.role, e.label, e.text, e.rect)).collect()
    }

    /// A description with every kind of link there is, each destination written as `at` gives it.
    fn linked(at: impl Fn(&str) -> String) -> String {
        [
            format!(
                "[Notes]({} \"Notes\") and [up]({}), [here]({}), [cdn]({}), [root]({}),",
                at("docs/notes.md"),
                at("../other/README.md"),
                at("#testing"),
                at("//cdn.example.com/lib.js"),
                at("/uploads/x.log")
            ),
            "[whole](https://example.com/a) and [mail](mailto:robin@example.com).\n".into(),
            "[First][doc] and [doc] again, `[code](left.md)` in the notes.\n".into(),
            "![shot][asset one] [download][Asset  One]\n".into(),
            "![inline](/uploads/abc/inline.png){width=120 height=40} after the sized picture, notes included\n".into(),
            format!("| where | what |\n|---|---|\n| [cell]({}) | notes |\n", at("docs/cell.md")),
            // A section is a document of its own, so the definitions come before it.
            format!("[doc]: {}\n[asset one]: /uploads/abc/shot.png\n", at("docs/d.md")),
            format!("<details open><summary>More notes</summary>\n\n[inside]({}) the notes\n\n</details>", at("docs/in.md")),
        ]
        .join("\n")
    }

    #[test]
    fn a_link_draws_as_its_whole_address_wherever_it_is_written() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        let (base, host) = addresses(&rt);
        describe(&mut rt, linked(str::to_string));
        let whole = [
            format!("{base}/docs/notes.md"),
            format!("{base}/../other/README.md"),
            format!("{base}/#testing"),
            format!("{host}//cdn.example.com/lib.js"),
            format!("{host}/uploads/x.log"),
            "https://example.com/a".to_string(),
            "mailto:robin@example.com".to_string(),
            format!("{base}/docs/d.md"),
            format!("{base}/docs/cell.md"),
            format!("{base}/docs/in.md"),
            // A definition a picture shares keeps its address, which a click still resolves.
            "/uploads/abc/shot.png".to_string(),
        ];
        for address in &whole {
            assert!(rt.find(address).is_some(), "a link to {address}");
        }
        for written in [
            "docs/notes.md",
            "../other/README.md",
            "#testing",
            "//cdn.example.com/lib.js",
            "/uploads/x.log",
            "docs/d.md",
            "docs/cell.md",
            "docs/in.md",
            "left.md",
        ] {
            assert!(rt.find(written).is_none(), "no link is left as {written}");
        }
        let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
        assert!(texts.iter().any(|t| t.contains("after the sized picture")) && !texts.iter().any(|t| t.contains("width=")), "a picture's size isn't printed");
        // It draws as the same description does with every address written whole.
        let relative = drawn(&rt);
        let mut rt = window(crate::scene_to_review);
        describe(&mut rt, linked(|dest| resolve_link(dest, Some(&base))));
        assert_eq!(relative, drawn(&rt));
    }

    #[test]
    fn a_link_with_no_address_is_only_its_words() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        // There's room for the first address ten times, and for the second.
        let past = "[past][a] ".repeat(12);
        let source = format!("[nowhere]() then [somewhere](docs/a.md) then {past}\n\n[under][b]\n\n[a]: /{}\n[b]: docs/b.md", "a".repeat(10_000));
        describe(&mut rt, source);
        let elements = rt.elements();
        let links: Vec<&str> = elements.iter().filter(|e| e.role == "link").filter_map(|e| e.label.as_deref()).collect();
        assert_eq!(links, ["somewhere", "under"]);
        let words = format!("nowhere then somewhere then {}", ["past"; 12].join(" "));
        assert!(elements.iter().any(|e| e.text.as_deref() == Some(&words)), "the words of the others stay");
    }

    #[test]
    fn find_marks_the_same_words_around_a_link_made_whole() {
        let _serial = crate::test_support::serial();
        let marks = |source: &dyn Fn(&str) -> String| {
            let mut rt = window(crate::scene_to_review);
            let (base, _) = addresses(&rt);
            describe(&mut rt, source(&base));
            let find = crate::ui::actions::listed(&rt.state).into_iter().find(|c| c.id == "find").expect("find is a command").run;
            rt.update(move |s, tx| find(s, tx));
            settle(&mut rt);
            for c in "notes".chars() {
                rt.key(rune::KeyEvent::from(rune::Key::Text(c.to_string().into())));
                rt.frame(1.0 / 60.0);
            }
            settle(&mut rt);
            let marks: Vec<String> = rt.elements().into_iter().filter(|e| e.role == "mark").map(|e| format!("{:?} {:?}", e.key, e.rect)).collect();
            let status = rt.elements().into_iter().find(|e| e.role == "status" && e.label.as_deref().is_some_and(|l| l.contains(" of "))).and_then(|e| e.label);
            (marks, status)
        };
        let (relative, status) = marks(&|_| linked(str::to_string));
        // Notes, the code's line, the picture's line, the table's cell, the section's summary and its line.
        assert_eq!(status.as_deref(), Some("1 of 6"));
        assert!(relative.len() >= 6, "{relative:?}");
        assert_eq!((relative, status), marks(&|base| linked(|dest| resolve_link(dest, Some(base)))));
    }

    #[test]
    fn an_answer_arriving_has_its_links_whole_at_every_step() {
        use crate::data::ask::{EntryKind, Phase};
        let _serial = crate::test_support::serial();
        let answer = |at: &dyn Fn(&str) -> String| {
            [
                format!("See [the job]({}) and [its test][t], then `Cursor`.\n", at("src/export/job.rs")),
                format!(
                    "| file | why |\n|---|---|\n| [job]({}) | the cursor |\n| [queue]({}) | the batches |\n",
                    at("src/export/job.rs"),
                    at("src/export/queue.rs")
                ),
                format!("1. [The docs]({}) say more.\n2. So does [the test][t].\n", at("docs/export.md")),
                format!("[t]: {}\n", at("tests/export_test.rs")),
            ]
            .join("\n")
        };
        // The answer arriving a few letters at a time, and what the window draws once it's all there.
        let arrive = |text: String, written: &[&str]| {
            let mut rt = window(crate::scene_to_review);
            let id = rt.state.store.selected_id.clone().expect("a selected request");
            rt.update(|s, _| {
                s.ask_visible = true;
                let id = s.store.selected_id.clone().unwrap_or_default();
                s.ask.insert_fixture(&id, None, vec![(EntryKind::Question, "Where should I look?", 9.0), (EntryKind::Answer, "", 2.0)], Phase::Working);
            });
            let letters: Vec<char> = text.chars().collect();
            for chunk in letters.chunks(3) {
                let more: String = chunk.iter().collect();
                let id = id.clone();
                rt.update(move |s, _| s.ask.chat_mut(&id).entries.last_mut().expect("the answer").text.push_str(&more));
                rt.frame(1.0 / 60.0);
                for written in written {
                    assert!(rt.find(written).is_none(), "no link is left as {written}");
                }
            }
            settle(&mut rt);
            rt
        };
        let written = ["src/export/job.rs", "src/export/queue.rs", "docs/export.md", "tests/export_test.rs"];
        let rt = arrive(answer(&|dest| dest.to_string()), &written);
        let (base, _) = addresses(&rt);
        for written in written {
            assert!(rt.find(&format!("{base}/{written}")).is_some(), "a link to {written} in the project");
        }
        let whole = arrive(answer(&|dest| resolve_link(dest, Some(&base))), &[]);
        assert_eq!(drawn(&rt), drawn(&whole));
    }

    #[test]
    fn the_text_link_and_rule_colours_are_the_kits_own_in_every_theme() {
        use crate::ui::theme::{pal_for, theme_options};
        for dark in [true, false] {
            for (id, _) in theme_options(dark) {
                let p = pal_for(dark, id);
                let k = p.kit();
                // Setting a link's colour sets its underline too, which `style` makes fainter.
                let spelled = style(&p, &k, 15.0, true).text(p.text).muted(p.secondary).link(p.accent).link_underline(p.accent.alpha(0.35)).rule(p.line);
                assert_eq!(format!("{:?}", style(&p, &k, 15.0, true)), format!("{spelled:?}"), "the {id} theme, dark: {dark}");
            }
        }
    }

    fn found(prose: &str) -> Vec<(usize, char, &str)> {
        marks(prose)
    }

    #[test]
    fn a_reference_is_its_mark_and_number() {
        assert_eq!(found("#12 and !7"), vec![(0, '#', "12"), (8, '!', "7")]);
        assert_eq!(found("see (#3)."), vec![(5, '#', "3")]);
        assert_eq!(found("#1"), vec![(0, '#', "1")]);
    }

    #[test]
    fn a_reference_inside_a_word_or_path_is_left_as_written() {
        assert!(found("abc#12").is_empty());
        assert!(found("group/project#12").is_empty());
        assert!(found("file.rs:12:4#3").is_empty());
    }

    #[test]
    fn a_mark_that_isnt_a_reference_is_left_alone() {
        assert!(found("#12a").is_empty());
        assert!(found("# 12").is_empty());
        assert!(found("#").is_empty());
        assert!(found("!important").is_empty());
    }

    #[test]
    fn a_reference_may_begin_after_punctuation() {
        assert_eq!(found("(#12"), vec![(1, '#', "12")]);
        assert_eq!(found("word #12"), vec![(5, '#', "12")]);
        assert_eq!(found("\"#12\""), vec![(1, '#', "12")]);
    }
}
