//! What a block's definitions (`[label]: address`) come to over every link and picture made with
//! them. rune-kit keeps the address again for each: 256 KB of text, half of it one address, took
//! 12 GB. GitHub's parser and GitLab's stop at [`SHARED`], and so does Mrow.
//!
//! They're counted in the text, not in a parse of it. rune-kit blanks out display maths before it
//! parses, and writes over some of what's inline, so nothing else that parses the block finds just
//! the links it does. But each of them is a label in brackets, and those can be counted: all of
//! them, or in a text with no maths, where what's code is sure, the ones outside it.

use rune_markdown::{LinkDef, ReferenceDefinitions};
use std::collections::BTreeMap;
use std::ops::Range;

/// How many bytes a block's definitions may come to, when that's more than the block itself.
pub const SHARED: usize = 100_000;

/// The definitions of one label, any of which may be the one that's used.
#[derive(Default)]
struct Shared {
    /// Where the `:` of each is.
    colons: Vec<usize>,
    /// The longest address, with its title.
    longest: usize,
    /// How many times the label is in brackets.
    places: usize,
}

/// Where the `:` is of each definition in `source` that there's no `room` left for, counting from
/// the first. No label is in what's `literal`, and `grown` is how much longer the definition with
/// its `:` there is made, if there is one.
pub fn past_room(source: &str, literal: &[Range<usize>], mut room: usize, grown: impl Fn(usize) -> Option<usize>) -> Vec<usize> {
    let mut past = Vec::new();
    for one in tally(source, literal, grown) {
        // One of the places is the definition.
        let size = one.longest.saturating_mul(one.places - 1);
        if size <= room {
            room -= size;
        } else {
            past.extend(one.colons);
        }
    }
    past
}

fn tally(source: &str, literal: &[Range<usize>], grown: impl Fn(usize) -> Option<usize>) -> Vec<Shared> {
    let mut found: Vec<Shared> = Vec::new();
    if !source.contains("]:") {
        return found;
    }
    let mut marks = Marks::new(source);
    // It's where the `[` is that says: the words of a label can be code from end to end.
    marks.labels.retain(|label| literal.get(literal.partition_point(|range| range.end < label.start)).is_none_or(|range| label.start <= range.start));
    // Which of `found` a label is, kept as a definition's place: labels match as Rune's parser has it.
    let mut known = ReferenceDefinitions::new();
    let pictures = source.contains("![");
    for label in &marks.labels {
        let colon = label.end + 1;
        if source.as_bytes().get(colon) != Some(&b':') {
            continue;
        }
        let Some(grown) = grown(colon) else { continue };
        let name = name(&source[label.clone()]);
        let next = found.len();
        if known.insert(&name, LinkDef { dest: "".into(), title: None, span: next..next }) {
            found.push(Shared::default());
        }
        let Some(one) = known.get(&name).map(|def| &mut found[def.span.start]) else { continue };
        one.colons.push(colon);
        one.longest = one.longest.max(marks.address(source, colon + 1, pictures) + grown);
    }
    for (i, label) in marks.labels.iter().enumerate() {
        if let Some(def) = known.get(&name(&source[label.clone()])).filter(|_| !words(source, label, marks.labels.get(i + 1))) {
            found[def.span.start].places += 1;
        }
    }
    found
}

/// Whether `label` is only the words of `[words][label]`, before the `next` one: as in
/// `![image1][image1]`, which is one picture. Not so when that one may be cut short by a table's
/// cell or a line, or be too long, or when `label` may be the end of another's `[words][label]`.
fn words(source: &str, label: &Range<usize>, next: Option<&Range<usize>>) -> bool {
    let after = |next: &&Range<usize>| next.start == label.end + 2 && (1..1000).contains(&next.len()) && !source[(*next).clone()].contains(['|', '\n', '\r']);
    next.filter(after).is_some() && !source[..label.start - 1].ends_with(']')
}

/// What the ways a label can be read have in common. In a quote each of its lines starts with `>`,
/// in a table its `|` is written `\|`, and maths writes `a` over `*`, `_` and `~`.
fn name(label: &str) -> String {
    let mut name = String::with_capacity(label.len());
    for word in label.split(|c: char| c == '>' || c.is_whitespace()).filter(|word| !word.is_empty()) {
        if !name.is_empty() {
            name.push(' ');
        }
        for c in word.chars() {
            match c {
                '*' | '_' | '~' => name.push('a'),
                '|' => {
                    name.truncate(name.trim_end_matches('\\').len());
                    name.push('|');
                }
                c => name.push(c),
            }
        }
    }
    if name.is_empty() { ">".into() } else { name }
}

/// Where the marks a definition is read by are, from one pass, so no stretch is searched again for
/// each of any number of definitions.
struct Marks {
    /// What's between each `[` and the first `]` after it, where neither is escaped and there's no
    /// other between them.
    labels: Vec<Range<usize>>,
    /// Each space or line's end, and each `>`, `"`, `'` and `)` that isn't escaped.
    ends: BTreeMap<u8, Vec<usize>>,
}

impl Marks {
    fn new(source: &str) -> Marks {
        let mut marks = Marks { labels: Vec::new(), ends: BTreeMap::new() };
        let (mut open, mut escaped) = (None, false);
        for (at, byte) in source.bytes().enumerate() {
            if byte.is_ascii_whitespace() {
                marks.ends.entry(b' ').or_default().push(at);
            }
            if std::mem::take(&mut escaped) {
                continue;
            }
            match byte {
                b'\\' => escaped = true,
                b'[' => open = Some(at + 1),
                b']' => marks.labels.extend(open.take().map(|from| from..at)),
                b'>' | b'"' | b'\'' | b')' => marks.ends.entry(byte).or_default().push(at),
                _ => {}
            }
        }
        marks
    }

    /// The first `mark` at `from` or after it.
    fn next(&self, mark: u8, from: usize) -> Option<usize> {
        let places = self.ends.get(&mark)?;
        places.get(places.partition_point(|&at| at < from)).copied()
    }

    /// The most that the address written after `from` can come to, with its title if a picture may
    /// want that.
    fn address(&self, source: &str, from: usize, titled: bool) -> usize {
        let start = from + space(&source[from..], false);
        let mut end = start;
        loop {
            let word_end = self.next(b' ', end).unwrap_or(source.len());
            let word = source[end..word_end].trim_start_matches('>');
            if word.starts_with('<') {
                // It can have spaces, up to its `>`.
                end = self.next(b'>', word_end - word.len()).unwrap_or(word_end);
                break;
            }
            end = word_end;
            // A `>` alone can start a line of a quote, with the address after it.
            if !word.is_empty() || end == source.len() {
                break;
            }
            end += space(&source[end..], false);
        }
        let quote = end + space(&source[end..], true);
        let close = match source.as_bytes().get(quote) {
            Some(b'(') => b')',
            Some(&quote @ (b'"' | b'\'')) => quote,
            _ => return end - start,
        };
        let title = self.next(close, quote + 1).filter(|_| titled).map_or(0, |close| close - quote);
        end - start + title
    }
}

/// How long the space `text` starts with is, or that and the `>`s of a quote.
fn space(text: &str, quotes: bool) -> usize {
    text.bytes().take_while(|b| b.is_ascii_whitespace() || quotes && *b == b'>').count()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::ui::markdown::{OPTIONS, Plain, links_within, read};
    use rune_kit::InputTransform;
    use rune_kit::markdown::{Block, Dialect, Inline, Style, parse_with_transform};
    use rune_markdown::{Event, Parser, Tag, TagEnd};

    /// The addresses rune-kit keeps of `blocks`, and its pictures' titles.
    pub fn kept(blocks: &[Block]) -> Vec<&str> {
        let mut out = Vec::new();
        for block in blocks {
            match block {
                Block::Para(line) | Block::Heading(_, line) => out.extend(line.links.iter().map(|link| link.2.as_str())),
                Block::List { items, .. } => out.extend(items.iter().flat_map(|item| kept(item))),
                Block::Quote(inside) => out.extend(kept(inside)),
                Block::Table(table) => {
                    let cells = table.head.iter().chain(table.rows.iter().flatten());
                    out.extend(cells.flat_map(|cell| &cell.links).map(|link| link.2.as_str()));
                }
                Block::Image { src, title, .. } => out.extend([src.as_str(), title.as_str()]),
                _ => {}
            }
        }
        out
    }

    /// What `blocks` show as it's written: each block of code, and each run of code or maths in a line.
    pub fn code(blocks: &[Block]) -> Vec<String> {
        let runs = |line: &Inline| {
            line.spans
                .iter()
                .filter(|span| matches!(span.2, Style::Code | Style::Math))
                .map(|span| line.text[span.0 as usize..span.1 as usize].to_string())
                .collect::<Vec<_>>()
        };
        let mut out = Vec::new();
        for block in blocks {
            match block {
                Block::Code(text) | Block::Diff(text) | Block::Mermaid(text) => out.push(text.clone()),
                Block::Para(line) | Block::Heading(_, line) => out.extend(runs(line)),
                Block::List { items, .. } => out.extend(items.iter().flat_map(|item| code(item))),
                Block::Quote(inside) => out.extend(code(inside)),
                Block::Table(table) => out.extend(table.head.iter().chain(table.rows.iter().flatten()).flat_map(runs)),
                _ => {}
            }
        }
        out
    }

    /// The code in `source`, read with no thought of maths.
    fn code_written(source: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut block: Option<String> = None;
        for event in Parser::new_ext_with_max_block_depth(source, OPTIONS, 1024) {
            match event {
                Event::Start(Tag::CodeBlock(_)) => block = Some(String::new()),
                Event::End(TagEnd::CodeBlock) => out.extend(block.take().map(|text| text.strip_suffix('\n').map_or(text.clone(), str::to_string))),
                Event::Text(text) => block.iter_mut().for_each(|block| block.push_str(&text)),
                Event::Code(text) => out.push(text.to_string()),
                _ => {}
            }
        }
        out
    }

    /// Checked against rune-kit's own reading of texts made of everything the two could differ on.
    #[test]
    fn the_count_is_never_less_than_what_rune_kit_keeps() {
        #[rustfmt::skip]
        let pieces = [
            "[a]", "[a]", "[^a]", "[b*]", "[a][x]", "![a][a]", "[a][x|x]", "[a][x\n\nx]", "[x [x] x]", "[$*$]", "[$a$]", "[a\\|b]", "[a|b]", "[a\n> a]", "[a a]", "[>]", "[ ]", "[\\]]", "[A]", "\u{212a}", "![a]", "![", "[", "]", "][", "\\", "x",
            "[a]: zz", "[^a]: zzz", "[ba]: zz", "[$a$]: zzz", "[$*$]: zz", "[a|b]: zz", "[a a]: zz", "[a a]:\n> zzz", "[>]: >zz", "[\\]]: <1z \\>z>", "[a]: zz \"zzz\"", "[a]: zz\n'z\nz'", "[a]: <1zz", "[`a`]:\\)zz", "[a]: \\_zz '_zz'", ":", "]: zz",
            "$", "$x*y$ z* ", "$x$", "$$", "\\(", "\\)", "\n$$\n", "\n$$\nx\n$$\n", "\n$$\n`\n$$\n", "\n- $$\n  `\n  $$\n  ", "\n$\nx\n$\n", "\n\\[\nx\n\\]\n",
            "\n", "\n", "\n", "\n\n", "\n\n", "\n\n", " ", " ", "    ", "\t", "\n> ", "\n>", "\n- ", "\n1. ", "\n# ", "\n```\n", "\n```\n", "\n~~~\n", "`", "`", "``", "[`a`]", "[`a`]: zz", "`x[a]: zzzz`", "`a|[a]: zzzz`", "\n\n|`a|`$`|", "\n```\nx[a]\nif x[a]: zzzzzzzz\n[a]: zzzzz\n```\n", "\n~~~sh\n$x[a]: zzzzzz\n$$\n",
            "\n\n    x[a]\n    [a]: zzzzzz\n\n", "\n> ```\n> [a]: zzzz $\n> ```\n", "<a:$b$>", "<b c=\"$\">", "&#36;", "\n|a|b|\n|-|-|\n|", "\n\n|a|\n|-|\n|[a\\|b]|\n\n", "|", "\n---\n", "\n===\n", "<b ", "<!--", "-->", "\n<div>\n", ">", "*", "_", "~~", "\"", "'", "&amp;",
        ];
        let mut seed = 1_u64;
        let mut pick = |of: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % of
        };
        // `MROW_ROUNDS=2000000` looks further, in a quarter of an hour.
        let rounds = std::env::var("MROW_ROUNDS").map_or(20_000, |n| n.parse().unwrap());
        let (mut shared, mut dropped) = (0, 0);
        for _ in 0..rounds {
            let source: String = (0..4 + pick(20)).map(|_| pieces[pick(pieces.len())]).collect();
            // Nothing but a definition, or code like one, writes a `z`.
            let drawn = |source: &str, base: Option<&'static str>, room: usize| {
                let edits = InputTransform::new(move |written: &str| links_within(written, base, room));
                parse_with_transform(source, Dialect::new(), &edits)
            };
            let bytes = |blocks: &[Block]| kept(blocks).iter().filter(|address| address.contains('z')).map(|address| address.len()).sum::<usize>();
            let counted = |shared: Vec<Shared>| shared.iter().map(|one| one.longest * (one.places - 1)).sum::<usize>();
            let plain = Plain::new(&source, &read(&source, None)).text;
            let (shows, written) = (code(&drawn(&plain, None, usize::MAX)), code_written(&source));
            assert!(shows.iter().all(|code| written.contains(code)), "{shows:?} shows as code or maths in {plain:?}, from {source:?}");
            let room = pick(12);
            for base in [None, Some("b://c")] {
                // Any reading of the text as it's written, and the one reading of it with no maths.
                let reading = read(&source, base);
                let sure = reading.surely_literal(&source);
                let (keeps, all) = (bytes(&drawn(&source, base, usize::MAX)), counted(tally(&source, sure, |colon| Some(reading.grown(colon)))));
                assert!(keeps <= all, "rune-kit keeps {keeps} bytes and {all} are counted in {source:?}");
                shared += usize::from(keeps > 0);
                let reading = read(&plain, base);
                let known = |colon| reading.definitions.contains_key(&colon).then(|| reading.grown(colon));
                let (keeps, links) = (bytes(&drawn(&plain, base, usize::MAX)), counted(tally(&plain, &reading.literal, known)));
                assert!(keeps <= links, "rune-kit keeps {keeps} bytes and {links} are counted in {plain:?}");
                let blocks = drawn(&source, base, room);
                let keeps = bytes(&blocks);
                assert!(keeps <= room, "{keeps} bytes are kept with room for {room} in {source:?}");
                // Where any are dropped, what shows as code is still what was written.
                if all > room {
                    let shows = code(&blocks);
                    assert!(shows.iter().all(|code| written.contains(code)), "{shows:?} shows as code in {source:?}");
                    dropped += usize::from(!shows.is_empty());
                }
            }
        }
        assert!(shared > rounds / 20, "{shared} of {rounds} used a definition");
        assert!(dropped > rounds / 20, "{dropped} of {rounds} dropped one and had code");
    }
}
