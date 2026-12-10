//! Descriptions and comments: markdown drawn with rune-kit, in the reading face, with
//! `<details>` sections that fold and pictures loaded through the forge's CLI.

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use rune::{El, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Markdown, MarkdownStyle};

use crate::app::App;
use crate::data::markup::{self, Section};
use crate::ui::icons as I;
use crate::ui::images;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, serif, ui};

pub struct Doc<'a> {
    /// Names the document, so its folded sections keep their state.
    pub key: &'a str,
    pub source: &'a str,
    /// The project's web URL, for relative links and uploads.
    pub base: Option<String>,
    pub size: f32,
    pub serif: bool,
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
            Section::Markdown(text) => c = c.child(block(s, p, k, &doc, &text)),
            Section::Details { summary, open, body } => {
                let key = format!("{}#{index}", doc.key);
                let expanded = s.details.get(&key).copied().unwrap_or(open);
                c = c.child(details(s, p, k, &doc, key, &summary, expanded, &body));
            }
        }
    }
    c
}

fn block(s: &App, p: &Pal, k: &Kit, doc: &Doc<'_>, source: &str) -> El {
    let (source, _sizes) = markup::strip_sizes(source);
    // Rune offers Open Link and Copy Link only on a whole address.
    let source = absolute_links(source, doc.base.as_deref());
    let base = doc.base.clone();
    let base_for_images = doc.base.clone();
    let loaded = images::lookup(s);
    Markdown::new(source)
        .style(style(p, k, doc.size, doc.serif))
        .selectable(true)
        .scroll_wide(true)
        .images(move |src| loaded(src, base_for_images.as_deref()))
        .on_link_tx(move |_: &mut App, url: &str, tx: &mut Tx| {
            let _ = tx.open_url(&resolve_link(url, base.as_deref()));
        })
        .build(k)
        .w_full()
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
    let mut links = Parser::new_ext(&source, options).into_offset_iter();
    // Where each destination is written: after the link's `](`, or its definition's `]:`.
    let mut written = Vec::new();
    let mut used = Vec::new();
    // Definitions a picture uses keep their destination: it loads through the forge's CLI.
    let mut pictured = std::collections::HashSet::new();
    for (event, range) in links.by_ref() {
        match event {
            Event::Start(Tag::Link { link_type, dest_url, id, .. }) => match link_type {
                LinkType::Inline => written.extend(source[range.clone()].rfind("](").map(|at| (range.start + at + 2..range.end, dest_url.to_string()))),
                LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut => used.push(id.to_string()),
                _ => {}
            },
            Event::Start(Tag::Image { id, .. }) if !id.is_empty() => {
                pictured.insert(id.to_lowercase());
            }
            _ => {}
        }
    }
    for id in used.into_iter().filter(|id| !pictured.contains(&id.to_lowercase())) {
        let Some(def) = links.reference_definitions().get(&id) else { continue };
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
    let head = row()
        .key(format!("details-{key}"))
        .role("button")
        .label(summary.to_string())
        .gap(7.0)
        .items_center()
        .w_full()
        .child(el().w(size * 0.7).center().child(icon(if expanded { &I::CHEVRON_DOWN } else { &I::CHEVRON_RIGHT }, size * 0.7).color(p.tertiary)))
        .child(text(summary.to_string()).font(face).color(p.text).wrap().grow(1.0).shrink().min_w(0.0))
        .on_press(move |s: &mut App| {
            let now = !expanded;
            s.details.insert(toggle_key.clone(), now);
        });
    let mut c = col().w_full().gap(size * 0.6).child(head);
    if expanded {
        let inner = Doc { key: &key, source: body, base: doc.base.clone(), size, serif: doc.serif };
        c = c.child(
            row()
                .w_full()
                .pl(size * 0.3)
                .gap(size * 0.75)
                .child(el().w(2.0).self_stretch().radius(1.0).fill(p.line))
                .child(markdown(s, p, k, inner).grow(1.0).shrink().min_w(0.0)),
        );
    }
    c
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
    }
}
