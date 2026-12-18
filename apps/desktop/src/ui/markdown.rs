//! Descriptions and comments: markdown drawn with rune-kit, in the reading face, with
//! `<details>` sections that fold and pictures loaded through the forge's CLI.

use std::cell::RefCell;

use rune::{El, InlineAlign, InlineBox, Tx, col, el, row, text};
use rune_kit::{Collapsible, ControlSize, InlineDecorations, InlineTextCtx, Kit, Markdown, MarkdownStyle};
use rune_markdown::{Event, LinkType, Options, Parser, Tag};

use crate::app::App;
use crate::data::forge::Forge;
use crate::data::markup::{self, Section};
use crate::ui::icons as I;
use crate::ui::images;
use crate::ui::lightbox;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, serif, ui};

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
}

pub fn style(p: &Pal, k: &Kit, size: f32, reading: bool) -> MarkdownStyle {
    let face = |s: f32, w: f32| if reading { serif(s, w) } else { ui(s, w) };
    MarkdownStyle::from_kit(k)
        .text(p.text)
        .muted(p.secondary)
        .link(p.accent)
        .link_underline(p.accent.alpha(0.35))
        .inline_code_bg(p.hover)
        .code_block(p.well, p.line)
        .code_block_padding(12.0, 10.0)
        .quote(p.strong_line, 2.0, 12.0, p.secondary)
        .rule(p.line)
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
    let sections = markup::parse(doc.source);
    let mut c = col().w_full().gap(doc.size * 0.75);
    for (index, section) in sections.into_iter().enumerate() {
        match section {
            Section::Markdown(text) => c = c.child(block(s, p, k, &doc, index, &text)),
            Section::Details { summary, open, body } => {
                let key = format!("{}#{index}", doc.key);
                let expanded = s.details.get(&key).copied().unwrap_or(open);
                c = c.child(details(s, p, k, &doc, key, &summary, expanded, &body));
            }
        }
    }
    c
}

/// One text `markdown` draws of a document, in the order it draws them: what find reads.
pub struct Part {
    /// The part's name: `block_key` of its document and place there, or its section's key.
    pub key: String,
    /// A block as the parser is given it, or a section's summary as it's written.
    pub source: String,
    /// A folded section's summary line, which is plain text.
    pub summary: bool,
    /// The sections it's inside, outermost first: the keys `App::details` opens them with, and
    /// whether each is written open.
    pub inside: Vec<(String, bool)>,
}

/// The name of block `index` of the document `doc` (`Doc::key`).
pub fn block_key(doc: &str, index: usize) -> String {
    format!("{doc}@{index}")
}

/// Every text `markdown` draws of `source`, the document `key`, folded sections' too.
pub fn parts(key: &str, source: &str, base: Option<&str>) -> Vec<Part> {
    let mut out = Vec::new();
    parts_in(key, source, base, &[], &mut out);
    out
}

fn parts_in(key: &str, source: &str, base: Option<&str>, inside: &[(String, bool)], out: &mut Vec<Part>) {
    for (index, section) in markup::parse(source).into_iter().enumerate() {
        match section {
            Section::Markdown(text) => out.push(Part { key: block_key(key, index), source: prepared(&text, base), summary: false, inside: inside.to_vec() }),
            Section::Details { summary, open, body } => {
                let section = format!("{key}#{index}");
                out.push(Part { key: section.clone(), source: summary, summary: true, inside: inside.to_vec() });
                let inside = [inside, &[(section.clone(), open)]].concat();
                parts_in(&section, &body, base, &inside, out);
            }
        }
    }
}

/// A block as the parser is given it.
fn prepared(source: &str, base: Option<&str>) -> String {
    let (source, _sizes) = markup::strip_sizes(source);
    // Rune offers Open Link and Copy Link only on a whole address.
    absolute_links_cached(source, base)
}

fn block(s: &App, p: &Pal, k: &Kit, doc: &Doc<'_>, index: usize, source: &str) -> El {
    let source = prepared(source, doc.base.as_deref());
    let found = crate::ui::detail::find::in_block(s, doc.key, index);
    let base = doc.base.clone();
    let base_for_images = doc.base.clone();
    let loaded = images::lookup(s);
    let (pal, mark, refs, size) = (*p, doc.forge, doc.base.clone(), doc.size);
    let cards = crate::ui::hover::references(s, doc.forge, doc.base.as_deref(), doc.key, &source);
    let frames = std::rc::Rc::new(lightbox::Frames::new(s, doc.key, doc.base.clone(), doc.in_thread));
    let diagrams = frames.clone();
    let diagram_key = {
        let (key, in_thread, showing) = frames.diagram_key();
        (key.to_string(), in_thread, showing.map(str::to_string), pal.dark)
    };
    Markdown::new(source)
        .style(style(p, k, doc.size, doc.serif))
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
        .on_link_tx(move |_: &mut App, url: &str, tx: &mut Tx| {
            let _ = tx.open_url(&resolve_link(url, base.as_deref()));
        })
        .build(k)
        .w_full()
}

thread_local! {
    /// `absolute_links` parses the block with pulldown-cmark, and every block is asked for again
    /// on each repaint, so the answers to the last few are kept.
    static LINKS: RefCell<Vec<(String, Option<String>, String)>> = const { RefCell::new(Vec::new()) };
}

/// Lets go of the answers kept, which are worked out again as their blocks are next drawn.
pub fn forget_links() {
    LINKS.with(|cache| *cache.borrow_mut() = Vec::new());
}

/// `absolute_links`, through a small cache keyed by the block and its project address.
fn absolute_links_cached(source: String, base: Option<&str>) -> String {
    if base.is_none() || !(source.contains("](") || source.contains("]:")) {
        return source;
    }
    let base = base.map(str::to_string);
    LINKS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, _, made)) = cache.iter().find(|(block, address, _)| *address == base && *block == source) {
            return made.clone();
        }
        let made = absolute_links(source.clone(), base.as_deref());
        if cache.len() >= 64 {
            cache.remove(0);
        }
        cache.push((source, base, made.clone()));
        made
    })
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

/// `source` with every link's destination made absolute, as [`resolve_link`] reads it.
/// Pictures keep theirs: they load through the forge's CLI.
fn absolute_links(source: String, base: Option<&str>) -> String {
    if base.is_none() || !(source.contains("](") || source.contains("]:")) {
        return source;
    }
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES;
    let parser = Parser::new_ext(&source, options);
    let definitions = parser.reference_definitions().clone();
    // Where each destination is written: after the link's `](`, or its definition's `]:`.
    let mut written = Vec::new();
    let mut used = Vec::new();
    // Definitions a picture uses keep their destination: it loads through the forge's CLI. Known
    // by where they're written, since labels match however they're spaced or cased.
    let mut pictured = std::collections::HashSet::new();
    for (event, range) in parser.into_offset_iter() {
        match event {
            Event::Start(Tag::Link { link_type, dest_url, id, .. }) => match link_type {
                LinkType::Inline => written.extend(source[range.clone()].rfind("](").map(|at| (range.start + at + 2..range.end, dest_url.to_string()))),
                LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut => used.push(id.to_string()),
                _ => {}
            },
            Event::Start(Tag::Image { id, .. }) => pictured.extend(definitions.get(&id).map(|def| def.span.start)),
            _ => {}
        }
    }
    for def in used.iter().filter_map(|id| definitions.get(id)).filter(|def| !pictured.contains(&def.span.start)) {
        let span = def.span.clone();
        written.extend(source[span.clone()].find("]:").map(|at| (span.start + at + 2..span.end, def.dest.to_string())));
    }
    let mut edits: Vec<(usize, usize, String)> = written
        .into_iter()
        .filter_map(|(within, dest)| {
            let whole = resolve_link(&dest, base);
            // A destination written with escapes is left as it is; a click still resolves it.
            let at = within.start + source[within].find(&dest).filter(|_| !dest.is_empty() && whole != dest)?;
            Some((at, at + dest.len(), whole))
        })
        .collect();
    // From the end, so earlier places hold. One definition can serve several links.
    edits.sort_by(|a, b| b.0.cmp(&a.0));
    edits.dedup_by_key(|e| e.0);
    let mut source = source;
    for (start, end, whole) in edits {
        source.replace_range(start..end, &whole);
    }
    source
}

#[allow(clippy::too_many_arguments)]
fn details(s: &App, p: &Pal, k: &Kit, doc: &Doc<'_>, key: String, summary: &str, expanded: bool, body: &str) -> El {
    let size = doc.size;
    let face = if doc.serif { serif(size, MEDIUM) } else { ui(size, MEDIUM) };
    let toggle_key = key.clone();
    let (words, ink) = (summary.to_string(), p.text);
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
        let inner =
            Doc { key: &key, source: body, base: doc.base.clone(), forge: doc.forge, size, serif: doc.serif, streaming: false, in_thread: doc.in_thread };
        // The rule hangs under the chevron and the text under the summary's: the header's chevron
        // box is 16 points and its gap 6.
        fold = fold.child(
            row()
                .w_full()
                .pt(size * 0.6)
                .pl(7.0)
                .gap(13.0)
                .child(el().w(2.0).self_stretch().radius(1.0).fill(p.line))
                .child(markdown(s, p, k, inner).grow(1.0).shrink().min_w(0.0)),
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
            let pill = match cards {
                Some(cards) => cards.pill(pill, forge, mark, number, content, range.start),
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
        let whole = |source: &str| absolute_links(source.to_string(), Some(BASE));
        assert_eq!(whole("[a](docs/a.md \"A\")"), format!("[a]({BASE}/docs/a.md \"A\")"));
        assert_eq!(whole("[root](/uploads/x.log)"), "[root](https://gitlab.example.com/uploads/x.log)");
        assert_eq!(whole("[![shot](/uploads/s.png)](b.md)"), format!("[![shot](/uploads/s.png)]({BASE}/b.md)"));
        assert_eq!(whole("[a][d] and [d]\n\n[d]: docs/d.md"), format!("[a][d] and [d]\n\n[d]: {BASE}/docs/d.md"));
        for kept in ["[x](https://a.example/y)", "![p](/uploads/p.png)", "`[x](y.md)`", "```\n[x](y.md)\n```", "![p][d]\n\n[d]: p.png"] {
            assert_eq!(whole(kept), kept);
        }
        assert_eq!(absolute_links("[a](b.md)".into(), None), "[a](b.md)");
        // A definition a picture shares keeps its address, so the picture still loads through
        // the forge's CLI rather than as a plain web address.
        let shared = "![preview][asset]\n\n[download][asset]\n\n[asset]: /uploads/abc/shot.png\n";
        assert_eq!(whole(shared), shared);
        // Labels match however they're spaced or cased.
        let spaced = "![preview][Asset  one]\n\n[download][asset one]\n\n[asset one]: /uploads/abc/shot.png\n";
        assert_eq!(whole(spaced), spaced);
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
