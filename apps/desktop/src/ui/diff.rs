//! A diff line: old and new numbers, the sign, and the code coloured by rune-kit's lexers with
//! the words that changed marked. Each file is styled once per content (its digest) and kept.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use rune::color::{over, srgb_decode};
use rune::text::Span;
use rune::{Color, El, PointerButton, PointerEvent, Tx, VirtualDocumentCopyRange, VirtualDocumentEndpoint, col, el, icon, rich, row, text};
use rune_kit::Kit;
use rune_kit::syntax::{self, Highlighter, Paint, SyntaxTheme};

use crate::app::{App, DraftKey};
use crate::data::diff::{DiffLine, DiffMode, Item, LineKind};
use crate::data::models::FileDiff;
use crate::data::styler::{self, LineStyle, Merge};
use crate::ui::detail::ranges;
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, mono};

type Styles = Rc<Vec<LineStyle<Paint>>>;

/// Values by key, and the keys from the oldest used.
type Lru<T> = (HashMap<String, T>, Vec<String>);

/// Keeps `value` under `key`, letting the oldest go past `LIMIT`.
fn keep<T>(cache: &RefCell<Lru<T>>, key: String, value: T) {
    let mut c = cache.borrow_mut();
    c.0.insert(key.clone(), value);
    c.1.push(key);
    while c.1.len() > LIMIT {
        let old = c.1.remove(0);
        c.0.remove(&old);
    }
}

thread_local! {
    /// Styled files by "id|digest", most recent last; the oldest go past `LIMIT`.
    static STYLED: RefCell<Lru<Styles>> = RefCell::new((HashMap::new(), Vec::new()));
    /// Per appearance, the syntax theme and the colours it was derived from, so a theme switch rebuilds it.
    static THEMES: RefCell<[Option<(ThemeKey, Rc<DiffTheme>)>; 2]> = const { RefCell::new([None, None]) };
    /// Files' texts styled whole, by "commit|path": the lines a diff's gaps show.
    static TEXTS: RefCell<HashMap<String, Styles>> = RefCell::new(HashMap::new());
    /// Files' rows in Inline and Split, by "id|digest|mode", laid out once; most recent last.
    static LAYOUTS: RefCell<Lru<Rc<Vec<Item>>>> = RefCell::new((HashMap::new(), Vec::new()));
}

/// How many styled texts are kept before they're all let go.
const TEXT_LIMIT: usize = 40;

const LIMIT: usize = 400;
const WORD_WASH: f32 = 0.30;

/// What a file's styles and layouts are kept under: the file and its content.
pub fn file_key(file: &FileDiff) -> String {
    format!("{}|{}", file.id(), file.digest)
}

/// Lets go of the entries `keep` doesn't take, and of the room they had. How many went.
fn retain<T>(cache: &RefCell<Lru<T>>, keep: impl Fn(&str) -> bool) -> usize {
    let mut c = cache.borrow_mut();
    let (kept, order) = &mut *c;
    let before = kept.len();
    kept.retain(|key, _| keep(key));
    order.retain(|key| kept.contains_key(key));
    kept.shrink_to_fit();
    order.shrink_to_fit();
    before - kept.len()
}

/// Lets go of what's kept for every file but those in `keep` (by `file_key`), and of every whole
/// text but those at the commits `heads`. What's let go is styled again the next time it's drawn,
/// in that frame, so nothing on screen changes for it. How many entries went.
pub fn forget_all_but(keep: &std::collections::HashSet<String>, heads: &[&str]) -> usize {
    let styled = STYLED.with(|s| retain(s, |key| keep.contains(key)));
    // A layout's key ends in its mode.
    let layouts = LAYOUTS.with(|l| retain(l, |key| key.rsplit_once('|').is_some_and(|(file, _)| keep.contains(file))));
    let texts = TEXTS.with(|t| {
        let mut t = t.borrow_mut();
        let before = t.len();
        t.retain(|key, _| heads.iter().any(|sha| key.strip_prefix(sha).is_some_and(|rest| rest.starts_with('|'))));
        t.shrink_to_fit();
        before - t.len()
    });
    styled + layouts + texts
}

/// Whether `file`'s styles are kept, for the tests of what rests.
#[cfg(test)]
pub fn is_kept(file: &FileDiff) -> bool {
    let key = file_key(file);
    STYLED.with(|s| s.borrow().0.contains_key(&key))
}

/// How many files' styles, files' layouts and whole texts are kept, for the tests of what rests.
#[cfg(test)]
pub fn kept() -> (usize, usize, usize) {
    (STYLED.with(|s| s.borrow().0.len()), LAYOUTS.with(|l| l.borrow().0.len()), TEXTS.with(|t| t.borrow().len()))
}

/// The file's line styles, lexing it the first time it's drawn.
pub fn styles(file: &FileDiff) -> Styles {
    let key = file_key(file);
    if let Some(found) = STYLED.with(|s| s.borrow().0.get(&key).cloned()) {
        return found;
    }
    let styled: Styles = Rc::new(style_file(file));
    STYLED.with(|s| keep(s, key, styled.clone()));
    styled
}

/// The rows of `file` in `mode`, laid out the first time and kept. Laying out needs only which
/// lines have changed words, so it doesn't lex the file: that waits for its lines to show.
pub fn items(file: &FileDiff, mode: DiffMode) -> Rc<Vec<Item>> {
    if mode == DiffMode::Unified {
        return Rc::new((0..file.lines.len()).map(Item::Line).collect());
    }
    let key = format!("{}|{}|{mode:?}", file.id(), file.digest);
    if let Some(found) = LAYOUTS.with(|l| l.borrow().0.get(&key).cloned()) {
        return found;
    }
    let styled = STYLED.with(|s| s.borrow().0.get(&format!("{}|{}", file.id(), file.digest)).cloned());
    let items = Rc::new(match styled {
        Some(styled) => styler::layout(&file.lines, mode, |l| styled.get(l).is_some_and(|s| !s.marks.is_empty())),
        None => {
            let mut marked = vec![false; file.lines.len()];
            for (l, _) in styler::word_marks(&file.lines) {
                marked[l] = true;
            }
            styler::layout(&file.lines, mode, |l| marked[l])
        }
    });
    LAYOUTS.with(|l| keep(l, key, items.clone()));
    items
}

/// Lexes a file and marks its changed words, without the cache.
pub fn style_file(file: &FileDiff) -> Vec<LineStyle<Paint>> {
    let lang = syntax::lang_for_path(&file.new_path);
    let lex = |code: &str| -> Vec<(Range<usize>, Paint)> {
        match lang {
            Some(l) => Highlighter::builtin().highlight(Some(l), code).iter().cloned().collect(),
            None => Vec::new(),
        }
    };
    styler::styles(&file.lines, lex)
}

/// Drops every styled file, so the benchmark can time a cold open.
pub fn forget_styles() {
    STYLED.with(|s| *s.borrow_mut() = (HashMap::new(), Vec::new()));
    LAYOUTS.with(|l| *l.borrow_mut() = (HashMap::new(), Vec::new()));
}

type ThemeKey = [Color; 7];

struct DiffTheme {
    syntax: SyntaxTheme,
    word_fills: [Color; 4],
    word_ink: RefCell<HashMap<[u32; 4], Color>>,
}

impl DiffTheme {
    fn word_color(&self, ink: Color) -> Color {
        let key = [ink.r, ink.g, ink.b, ink.a].map(f32::to_bits);
        *self.word_ink.borrow_mut().entry(key).or_insert_with(|| rune_kit::legible_on_all(ink, &self.word_fills, 4.5))
    }

    /// Keep the hue of syntax on a changed word. The wash still covers only the changed bytes.
    fn mark(&self, spans: &mut Vec<Span>, words: impl Iterator<Item = Range<usize>>, tint: Color) {
        let first_mark = spans.len();
        spans.extend(words.map(|r| Span::new(r.start, r.end).bg(tint.alpha(WORD_WASH), 0.0)));
        let (syntax, marks) = spans.split_at_mut(first_mark);
        if marks.is_empty() {
            return;
        }
        for span in syntax {
            if marks.iter().any(|m| m.start < span.end && span.start < m.end) {
                span.color = span.color.map(|ink| self.word_color(ink));
            }
        }
    }
}

fn theme(p: &Pal, k: &Kit) -> Rc<DiffTheme> {
    let key = [p.paper, p.text, p.accent, p.added_line, p.removed_line, p.added_word, p.removed_word];
    THEMES.with(|t| {
        let slot = &mut t.borrow_mut()[p.dark as usize];
        match slot {
            Some((built, theme)) if *built == key => theme.clone(),
            _ => {
                // Match the renderer's sRGB blending when measuring ink over both washes.
                let fill = |line: Color, word: Color| {
                    let [r, g, b, _] = over(word.alpha(WORD_WASH).premul_srgb(1.0), over(line.premul_srgb(1.0), p.paper.premul_srgb(1.0)));
                    Color { r: srgb_decode(r), g: srgb_decode(g), b: srgb_decode(b), a: 1.0 }
                };
                let word_fills = [
                    fill(p.added_line, p.added_word),
                    fill(p.removed_line, p.removed_word),
                    fill(p.merged_line(), p.added_word),
                    fill(p.merged_line(), p.removed_word),
                ];
                let theme = Rc::new(DiffTheme { syntax: SyntaxTheme::from_kit(k), word_fills, word_ink: RefCell::default() });
                *slot = Some((key, theme.clone()));
                theme
            }
        }
    })
}

/// The spans for line `l` of `file`: syntax colours, then changed-word backgrounds.
pub fn line_spans(p: &Pal, k: &Kit, file: &FileDiff, l: usize) -> Vec<Span> {
    let line = &file.lines[l];
    if matches!(line.kind, LineKind::Hunk | LineKind::Note) || line.text.is_empty() {
        return Vec::new();
    }
    let styled = styles(file);
    let Some(style) = styled.get(l) else { return Vec::new() };
    let theme = theme(p, k);
    let mut spans = theme.syntax.spans(&style.tokens, 0);
    let mark = if line.kind == LineKind::Added { p.added_word } else { p.removed_word };
    theme.mark(&mut spans, style.marks.iter().cloned(), mark);
    spans
}

pub fn number_digits(number: i64) -> usize {
    (number.max(1).ilog10() as usize + 1).max(2)
}

pub fn file_digits(file: &FileDiff) -> usize {
    // Each side counts upwards. Look back from the end for each side's largest number.
    let old = file.lines.iter().rev().find_map(|l| l.old_number).unwrap_or(0);
    let new = file.lines.iter().rev().find_map(|l| l.new_number).unwrap_or(0);
    number_digits(old.max(new))
}

/// The room at a gutter's right end for a thread's mark, between its sign and the code.
pub const MARK_ROOM: f32 = 20.0;

/// The side of the square a thread's mark is pressed in, centred in `MARK_ROOM`: its glyph
/// stands 4 points clear of the sign before it and of the code after.
pub const MARK_TARGET: f32 = 18.0;

/// Between a gutter's two line numbers: more than a digit, so they read as two.
const NUMBER_GAP: f32 = 12.0;

/// How far a gutter reaches, which is where its line's code starts: the gutter holds `columns`
/// line numbers of `digits` each, then the sign and the room for a thread's mark.
pub fn gutter_width(columns: usize, digits: usize) -> f32 {
    8.0 + (7.0 * digits as f32) * columns as f32 + NUMBER_GAP * columns.saturating_sub(1) as f32 + 8.0 + 8.0 + MARK_ROOM
}

/// A gutter: its numbers and sign, the comment button over it on a line that takes one, and the
/// mark of a thread on the line (`mark`, drawn by the thread's own code) at its right end.
fn gutter(p: &Pal, numbers: &[Option<i64>], digits: usize, sign: Option<(&str, Color)>, comment: Option<DraftKey>, mark: Option<El>) -> El {
    let color = if sign.is_some() { p.secondary } else { p.tertiary };
    let columns = row().gap(NUMBER_GAP).children(numbers.iter().map(|n| {
        row()
            .w(7.0 * digits as f32)
            .justify_end()
            .children(n.map(|n| text(n.to_string()).font(mono(11.0, 400.0).lines(18.0 / 11.0)).color(color).single_line()))
    }));
    let mut gutter = row()
        .key("gutter")
        .pl(8.0)
        .pr(MARK_ROOM)
        .gap(8.0)
        .items_start()
        .self_stretch()
        .child(columns)
        .child(el().w(8.0).children(sign.map(|(sign, color)| text(sign).font(mono(12.0, 400.0).lines(1.5)).color(color).single_line())));
    if let Some(key) = comment {
        gutter = gutter.child(
            el().key("comment")
                .role("button")
                .label("Comment on this line")
                .absolute(6.0, 0.0)
                .size(18.0, 18.0)
                .radius(5.0)
                .center()
                .fill(p.accent)
                .group_opacity(0.0, 1.0)
                .help("Comment on this line")
                .child(icon(&I::PLUS, 11.0).color(p.paper))
                .on_press(move |s: &mut App, tx: &mut Tx| crate::ui::detail::comment_on_line(s, tx, key.clone())),
        );
        // Experimental: a drag down the numbers, or from the button, picks several lines.
        gutter = ranges::presses(gutter);
    }
    if let Some(mark) = mark {
        gutter = gutter.child(mark.absolute(gutter_width(numbers.len(), digits) - (MARK_ROOM + MARK_TARGET) / 2.0, 0.0));
    }
    gutter
}

/// The keys of a line's text, by which copying knows which of a row's lines an end of the
/// selection is in: the only line, the old or new one where a row has two, or a header.
const CODE: &str = "diff-code";
const OLD: &str = "diff-old";
const NEW: &str = "diff-new";
const ASIDE: &str = "diff-aside";
const CODE_LEADING: f32 = 18.0;

fn code_cell(code: El) -> El {
    code.font(mono(12.0, 400.0).lines(CODE_LEADING / 12.0)).wrap_anywhere().hanging_indent(14.0).grow(1.0).shrink().min_w(0.0)
}

/// Where `code` writes an operator of two characters or more (`->`, `!=`, `||`, `/*`). Rune
/// wraps at a space before it cuts a word, but it also takes the break Unicode allows after a
/// hyphen, a bar or a bang, which put `-` at one line's end and `>` at the next's start.
fn operators(code: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = code.as_bytes();
    let mut runs = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let from = at;
        while at < bytes.len() && b"-=!<>|&+*/%^~?:.".contains(&bytes[at]) {
            at += 1;
        }
        if at - from > 1 {
            runs.push(from..at);
        }
        at = at.max(from + 1);
    }
    runs
}

/// A line of `code` that wraps without cutting an operator in two. The scan is a pass over the
/// line's bytes as its row is built, and a line with no such operator allocates nothing.
fn whole_operators(line: El, code: &str) -> El {
    let runs = operators(code);
    if runs.is_empty() { line } else { line.no_wrap_ranges(runs) }
}

/// A line's text, which selects with the lines around it.
fn selectable_code(p: &Pal, code: El, key: &'static str) -> El {
    let code = code_cell(code).key(key).selectable(true);
    if key == ASIDE { code.selection_style(p.quiet_selection()) } else { code.selection_color(p.selection()) }
}

/// Paint continuation marks beside the laid-out text, so only the side that wraps gets marks.
/// Rune still sees the whole source line in one text element for selection and Find.
fn continuations(row: El, p: &Pal, code: &'static str) -> El {
    let ink = p.tertiary.alpha(0.55);
    row.child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).inert().shape_between([code.into()], move |frames, mut shape| {
        let Some([[x, y, _, height]]) = frames else { return shape };
        let mut top = CODE_LEADING;
        while top + CODE_LEADING / 2.0 < height {
            let middle = y + top + CODE_LEADING / 2.0;
            shape = shape.rect([x - 9.0, middle - 3.0, 1.0, 4.0], ink).rect([x - 9.0, middle, 5.0, 1.0], ink);
            top += CODE_LEADING;
        }
        shape
    }))
}

/// An empty line's code: a space to give the row its height, which copying leaves out.
fn blank(p: &Pal) -> El {
    text(" ").color(p.text).uncopied(0..1)
}

/// What a row of the diff has to copy.
pub enum Code {
    /// Nothing of a file: the file list, a file's header, hidden lines.
    None,
    /// A hunk's header or git's note: copied only when the selection stays inside it.
    Aside(String),
    One(String),
    /// Inline's changed line, the old one's struck words among the new.
    Merged(Merge),
    /// Inline's old line over its new one.
    Apart(String, String),
    /// Split's two columns, either missing.
    Split(Option<String>, Option<String>),
}

/// What `item` of `file` has to copy.
pub fn code(file: &FileDiff, item: Item) -> Code {
    let line = |l: usize| file.lines[l].text.clone();
    match item {
        Item::Line(l) if matches!(file.lines[l].kind, LineKind::Hunk | LineKind::Note) => Code::Aside(line(l)),
        Item::Line(l) => Code::One(line(l)),
        Item::Merged { old, new } => {
            let (before, after) = (&file.lines[old].text, &file.lines[new].text);
            let (removed, inserted) = styler::changed_ranges(before, after).unwrap_or_default();
            let merge = styler::merge_words(before, after, &removed, &inserted);
            if merge.apart { Code::Apart(line(old), line(new)) } else { Code::Merged(merge) }
        }
        Item::Pair(old, new) => Code::Split(old.map(line), new.map(line)),
    }
}

impl Code {
    /// Its lines of code, top to bottom or left to right: each one's place among the row's, its
    /// text, and the parts of that which don't copy.
    fn lines(&self) -> impl Iterator<Item = (usize, &str, &[Range<usize>])> {
        let none: &[Range<usize>] = &[];
        let (first, second) = match self {
            Code::None | Code::Aside(_) => (None, None),
            Code::One(line) => (Some((line.as_str(), none)), None),
            Code::Merged(merge) => (Some((merge.text.as_str(), merge.removed.as_slice())), None),
            Code::Apart(old, new) => (Some((old.as_str(), none)), Some((new.as_str(), none))),
            Code::Split(old, new) => (old.as_deref().map(|l| (l, none)), new.as_deref().map(|l| (l, none))),
        };
        [first, second].into_iter().enumerate().filter_map(|(place, line)| line.map(|(text, skip)| (place, text, skip)))
    }

    /// The place among the row's lines of the text keyed `cell`.
    fn place(&self, cell: &str) -> usize {
        usize::from(cell == NEW && matches!(self, Code::Apart(..) | Code::Split(..)))
    }
}

/// An end of a selection in the diff: its row, the key of its text, and the byte there.
#[derive(Clone, Copy)]
struct End<'a> {
    row: usize,
    cell: &'a str,
    at: usize,
}

impl<'a> End<'a> {
    /// `None` for an end in something else a row holds, as a comment's words are.
    fn of(end: &'a VirtualDocumentEndpoint) -> Option<End<'a>> {
        let cell = end.child_path().rsplit('/').next()?;
        [CODE, OLD, NEW, ASIDE].contains(&cell).then_some(End { row: end.row_index(), cell, at: end.byte_offset() })
    }
}

/// Whether `start` to `end` takes all the code there is, as Select All does.
fn all_of(start: End, end: End, rows: usize, code: &dyn Fn(usize) -> Code) -> bool {
    let bare = |row: usize| code(row).lines().next().is_none();
    if start.at != 0 || !(0..start.row).all(bare) || !(end.row + 1..rows).all(bare) {
        return false;
    }
    let (first, last) = (code(start.row), code(end.row));
    first.lines().next().is_none_or(|(place, ..)| place == first.place(start.cell))
        && last.lines().last().is_none_or(|(place, text, _)| place == last.place(end.cell) && end.at >= text.len())
}

/// The split column a selection is in, `true` for the old: where it began. `None` when it has no
/// column of its own (Select All of both, or only headers), which leaves the one last selected in.
/// A drag over everything reads as Select All does, and the press that began it has said which.
fn column(range: &VirtualDocumentCopyRange, rows: usize, code: &dyn Fn(usize) -> Code) -> Option<bool> {
    let (start, end) = (End::of(range.start())?, End::of(range.end())?);
    if !range.backward() && all_of(start, end, rows, code) {
        // A diff that only adds, or only removes, has the one column to take.
        let has = |column: usize| (0..rows).any(|row| code(row).lines().any(|(place, ..)| place == column));
        let (old, new) = (has(0), has(1));
        return (old != new).then_some(old);
    }
    let side = |e: &VirtualDocumentEndpoint| match End::of(e)?.cell {
        OLD => Some(true),
        NEW => Some(false),
        _ => None,
    };
    side(range.anchor()).or_else(|| side(range.focus()))
}

/// Bytes `from..to` of `text`, without the `skip` ranges.
fn part(text: &str, from: usize, to: usize, skip: &[Range<usize>]) -> String {
    let to = to.min(text.len());
    let from = from.min(to);
    let mut at = from;
    let mut out = String::new();
    for r in skip.iter().filter(|r| r.end > from && r.start < to) {
        out.push_str(text.get(at..r.start.max(at)).unwrap_or_default());
        at = r.end.min(to);
    }
    out.push_str(text.get(at..to).unwrap_or_default());
    out
}

/// What copying `range` takes: the code from one end to the other, a line each, read from the
/// diff itself so rows never built copy too. In a split diff it's one column's, `old` saying
/// which when the selection doesn't. `None` leaves a selection of anything else to Rune, which
/// would copy the drawn text: the diff's own selection of no code is empty instead.
fn copied(range: &VirtualDocumentCopyRange, rows: usize, code: &dyn Fn(usize) -> Code, old: bool) -> Option<String> {
    let (start, end) = (End::of(range.start())?, End::of(range.end())?);
    if start.row == end.row {
        if let Code::Aside(text) = code(start.row) {
            return Some(part(&text, start.at, end.at, &[]));
        }
    }
    let old = column(range, rows, code).unwrap_or(old);
    let mut lines = Vec::new();
    for row in start.row..rows.min(end.row + 1) {
        let code = code(row);
        let split = matches!(code, Code::Split(..));
        let first = (row == start.row).then(|| (code.place(start.cell), start.at));
        let last = (row == end.row).then(|| (code.place(end.cell), end.at));
        for (place, text, skip) in code.lines() {
            if split && place != usize::from(!old) {
                continue;
            }
            let from = match first {
                Some((p, at)) if p == place => at,
                // An end in the other column falls just before or after this one's line.
                Some((p, _)) if p > place && split => text.len(),
                Some((p, _)) if p > place => continue,
                _ => 0,
            };
            let to = match last {
                Some((p, at)) if p == place => at,
                Some((p, _)) if p < place && split => 0,
                Some((p, _)) if p < place => continue,
                _ => text.len(),
            };
            lines.push(part(text, from, to, skip));
        }
    }
    Some(lines.join("\n"))
}

/// Makes the code in `list`, a virtual list of `rows` rows each reading as `code` says, one
/// selection, as a page's paragraphs are: a drag takes the lines it crosses, and copies their
/// code. `old_column` is set for a split diff, whose selections keep to one column: whether the
/// old one was last selected in. `revision` changes whenever the rows do.
pub fn selects(list: El, rows: usize, revision: u64, old_column: Option<bool>, code: impl Fn(usize) -> Code + 'static) -> El {
    let code = Rc::new(code);
    let read = code.clone();
    let list = list.selection_group(true).virtual_document_copy(revision, move |range| copied(range, rows, &*read, old_column.unwrap_or_default()));
    if old_column.is_none() {
        return list;
    }
    // Only the column's own lines are highlighted, so say which that is as soon as one begins.
    list.on_selection_change(move |s: &mut App, change, tx: &mut Tx| match change.virtual_document_selection().and_then(|range| column(range, rows, &*code)) {
        Some(old) if s.selecting_old_side != old => s.selecting_old_side = old,
        _ => tx.live_only(),
    })
}

/// Whether a press at `at` is a primary one inside the element observing it.
fn pressed_in(button: PointerButton, at: PointerEvent) -> bool {
    button == PointerButton::Primary && (0.0..at.w).contains(&at.x) && (0.0..at.h).contains(&at.y)
}

/// Makes a click on a split diff's code in `pane`, its scroll view, pick that column, as a
/// selection there does: a bare click selects nothing, but Select All follows it. The code
/// says which column was under the press and the pane, which hears it after, that it was in
/// view. Both only watch, so no line becomes something to press.
pub fn clicks_pick_a_column(pane: El) -> El {
    pane.on_any_press(|s: &mut App, button, at, tx: &mut Tx| match s.pressed_column.take() {
        Some(old) if pressed_in(button, at) && s.selecting_old_side != old => s.selecting_old_side = old,
        _ => tx.live_only(),
    })
}

/// The comment button follows the pointer down the gutter line by line: it shows and hides at
/// once, as a cursor does, so sweeping across the code doesn't leave a trail of fading buttons.
fn hovering(r: El, commentable: bool) -> El {
    if commentable { r.hover_group().hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT) } else { r }
}

pub const HUNK_HEIGHT: f32 = 27.0;

/// A hunk's header with the hairline over it.
pub(super) fn hunk(p: &Pal, header: &str) -> El {
    hunk_text(p, header).border_sides([1.0, 0.0, 0.0, 0.0], p.line)
}

/// A hunk's header alone, for a row that draws the hairline over it edge to edge.
pub(super) fn hunk_text(p: &Pal, header: &str) -> El {
    let context = header.strip_prefix("@@").and_then(|rest| rest.find("@@")).map_or(header.len(), |close| 2 + close + 2);
    let spans = vec![Span::new(context, header.len()).color(p.secondary).weight(MEDIUM)];
    row()
        .w_full()
        .h(HUNK_HEIGHT)
        .px(12.0)
        .center_y()
        .child(selectable_code(p, rich(header.to_owned(), spans).color(p.tertiary), ASIDE).single_line().help_when_truncated(header))
}

/// A diff line's row; `comment` is where its comment button's box writes, on a line that takes one.
pub fn line_view(p: &Pal, line: &DiffLine, spans: Vec<Span>, digits: usize, comment: Option<DraftKey>) -> El {
    line_view_with(p, line, spans, digits, comment, None)
}

/// `line_view` with the mark of a thread on the line in its gutter.
pub fn line_view_with(p: &Pal, line: &DiffLine, spans: Vec<Span>, digits: usize, comment: Option<DraftKey>, mark: Option<El>) -> El {
    if line.kind == LineKind::Hunk {
        return hunk(p, &line.text);
    }
    let commentable = comment.is_some();
    let numbers = [line.old_number, line.new_number];
    let sign = match line.kind {
        LineKind::Added => Some(("+", p.green)),
        LineKind::Removed => Some(("−", p.red)),
        _ => None,
    };
    let key = match line.kind {
        LineKind::Removed => OLD,
        LineKind::Added => NEW,
        LineKind::Hunk | LineKind::Note => ASIDE,
        LineKind::Context => CODE,
    };
    let code = match line.kind {
        LineKind::Hunk | LineKind::Note => selectable_code(p, text(line.text.clone()).color(p.tertiary), key),
        _ if line.text.is_empty() => selectable_code(p, blank(p), key),
        _ => selectable_code(p, whole_operators(rich(line.text.clone(), spans).color(p.text), &line.text), key),
    };
    let fill = match line.kind {
        LineKind::Added => Some(p.added_line),
        LineKind::Removed => Some(p.removed_line),
        _ => None,
    };
    let r = row().w_full().items_start().py(1.0).pr(12.0).child(gutter(p, &numbers, digits, sign, comment, mark)).child(code);
    hovering(continuations(line_wash(r, fill.zip(sign.map(|(_, color)| color))), p, key), commentable)
}

fn line_wash(row: El, wash: Option<(Color, Color)>) -> El {
    match wash {
        Some((fill, stripe)) => row.fill(fill).border_sides([0.0, 0.0, 0.0, 2.0], stripe),
        None => row,
    }
}

/// Inline: the new line with the words the old one had struck in front of those that replaced
/// them, the new words marked, on a row that's both the removed and the added colour.
pub fn merged_view(p: &Pal, k: &Kit, file: &FileDiff, old: usize, new: usize, digits: usize, comment: Option<DraftKey>) -> El {
    merged_view_with(p, k, file, old, new, digits, comment, (None, None))
}

/// `merged_view` with the marks of the threads on its old and new lines; a row that shows both
/// as one line has one gutter, and the new line's mark is the one it draws.
#[allow(clippy::too_many_arguments)]
pub fn merged_view_with(
    p: &Pal,
    k: &Kit,
    file: &FileDiff,
    old: usize,
    new: usize,
    digits: usize,
    comment: Option<DraftKey>,
    (old_mark, new_mark): (Option<El>, Option<El>),
) -> El {
    let styled = styles(file);
    let (before, after) = (&file.lines[old], &file.lines[new]);
    let (removed, inserted) = (&styled[old].marks, &styled[new].marks);
    let merge = styler::merge_words(&before.text, &after.text, removed, inserted);
    if merge.apart {
        let spans = |l: usize| line_spans(p, k, file, l);
        return col().w_full().child(line_view_with(p, before, spans(old), digits, None, old_mark)).child(line_view_with(
            p,
            after,
            spans(new),
            digits,
            comment,
            new_mark,
        ));
    }
    // The new line's colours, split where words went back in and moved past them.
    let mut tokens = Vec::new();
    for (range, paint) in &styled[new].tokens {
        let mut from = range.start;
        for &(pos, _) in merge.cuts.iter().filter(|&&(pos, _)| pos > range.start && pos < range.end) {
            tokens.push((merge.shift(from, true)..merge.shift(pos, false), paint.clone()));
            from = pos;
        }
        tokens.push((merge.shift(from, true)..merge.shift(range.end, false), paint.clone()));
    }
    let theme = theme(p, k);
    let mut spans = if merge.text.is_empty() { Vec::new() } else { theme.syntax.spans(&tokens, 0) };
    if !merge.whitespace {
        let removed = p.removed_word.alpha(WORD_WASH);
        let struck = theme.word_color(p.red);
        theme.mark(&mut spans, inserted.iter().map(|r| merge.shift(r.start, true)..merge.shift(r.end, false)), p.added_word);
        spans.extend(merge.removed.iter().map(|r| Span::new(r.start, r.end).color(struck).bg(removed, 0.0)));
    }
    let numbers = [before.old_number, after.new_number];
    let code = if merge.text.is_empty() {
        blank(p)
    } else {
        let code =
            whole_operators(rich(merge.text.clone(), spans).color(p.text), &merge.text).strikes(merge.removed.iter().map(|r| (r.start, r.end, Some(p.red))));
        // The struck words are drawn but not copied: what copies is the new line.
        merge.removed.iter().fold(code, |code, r| code.uncopied(r.clone()))
    };
    let r = row()
        .w_full()
        .items_start()
        .py(1.0)
        .pr(12.0)
        .fill(p.merged_line())
        .child(gutter(p, &numbers, digits, Some(("~", p.amber)), comment.clone(), new_mark.or(old_mark)))
        .child(selectable_code(p, code, CODE));
    hovering(continuations(r, p, CODE), comment.is_some())
}

/// One side of a split row: its number and sign, and its code. `None` is the recessed cell where
/// the other side has a line this one doesn't. A selection keeps to one column, so with `unlit`
/// the highlight of one that runs through this side isn't drawn.
fn half(p: &Pal, line: Option<(&DiffLine, Vec<Span>)>, digits: usize, old_side: bool, unlit: bool, comment: Option<DraftKey>, mark: Option<El>) -> El {
    let cell = row().grow(1.0).flex_basis(0.0).min_w(0.0).pr(12.0);
    let Some((line, spans)) = line else {
        return cell.fill(p.well);
    };
    let commentable = comment.is_some();
    let number = if old_side { line.old_number } else { line.new_number };
    let (sign, wash) = match line.kind {
        LineKind::Added => (Some(("+", p.green)), Some((p.added_line, p.green))),
        LineKind::Removed => (Some(("−", p.red)), Some((p.removed_line, p.red))),
        _ => (None, None),
    };
    let code = if line.text.is_empty() { blank(p) } else { whole_operators(rich(line.text.clone(), spans).color(p.text), &line.text) };
    let key = if old_side { OLD } else { NEW };
    let mut code = selectable_code(p, code, key);
    if unlit {
        code = code.selection_color(Color::TRANSPARENT);
    }
    let r = cell.items_start().py(1.0).child(gutter(p, &[number], digits, sign, comment, mark)).child(code.on_any_press(
        move |s: &mut App, button, at, tx: &mut Tx| {
            // Shift goes on from where the selection began, in that column.
            if pressed_in(button, at) && !tx.mods().shift {
                s.pressed_column = Some(old_side);
            }
            tx.live_only();
        },
    ));
    hovering(continuations(line_wash(r, wash), p, key), commentable)
}

/// Split: the old line on the left, the new on the right, on one row as tall as the taller
/// side. `left` and `right` are line indices, each with the box its comment button writes in.
/// `old_column` is `selects`'.
pub fn split_view(
    p: &Pal,
    k: &Kit,
    file: &FileDiff,
    left: Option<(usize, Option<DraftKey>)>,
    right: Option<(usize, Option<DraftKey>)>,
    digits: usize,
    old_column: Option<bool>,
) -> El {
    split_view_with(p, k, file, left, right, digits, old_column, (None, None))
}

/// `split_view` with the marks of the threads on its left and right lines.
#[allow(clippy::too_many_arguments)]
pub fn split_view_with(
    p: &Pal,
    k: &Kit,
    file: &FileDiff,
    left: Option<(usize, Option<DraftKey>)>,
    right: Option<(usize, Option<DraftKey>)>,
    digits: usize,
    old_column: Option<bool>,
    (left_mark, right_mark): (Option<El>, Option<El>),
) -> El {
    let side = |at: Option<(usize, Option<DraftKey>)>, old_side: bool, mark: Option<El>| {
        let line = at.as_ref().map(|(l, _)| (&file.lines[*l], line_spans(p, k, file, *l)));
        half(p, line, digits, old_side, old_column.is_some_and(|old| old != old_side), at.and_then(|(_, key)| key), mark)
    };
    row().w_full().items_stretch().child(side(left, true, left_mark).key(OLD)).child(el().w(1.0).fill(p.line)).child(side(right, false, right_mark).key(NEW))
}

/// Split, for a line both sides share (context, or a line shown from a gap).
pub fn split_context(p: &Pal, line: &DiffLine, spans: Vec<Span>, digits: usize, comment: Option<DraftKey>, old_column: Option<bool>) -> El {
    let left = half(p, Some((line, spans.clone())), digits, true, old_column == Some(false), comment.clone(), None);
    let right = half(p, Some((line, spans)), digits, false, old_column == Some(true), comment, None);
    row().w_full().items_stretch().child(left.key(OLD)).child(el().w(1.0).fill(p.line)).child(right.key(NEW))
}

/// The spans for line `i` of a file's text (`lines`, by "commit|path" in `key`), lexed whole
/// the first time, so a string or comment that spans lines colours right.
pub fn text_spans(p: &Pal, k: &Kit, key: &str, path: &str, lines: &[String], i: usize) -> Vec<Span> {
    if lines.get(i).is_none_or(|l| l.is_empty()) {
        return Vec::new();
    }
    let styled = TEXTS.with(|t| t.borrow().get(key).cloned()).unwrap_or_else(|| {
        // As added lines, so the text is lexed once, as the new side.
        let as_diff: Vec<DiffLine> = lines.iter().map(|l| DiffLine { kind: LineKind::Added, text: l.clone(), old_number: None, new_number: None }).collect();
        let lang = syntax::lang_for_path(path);
        let lex = |code: &str| -> Vec<(Range<usize>, Paint)> {
            match lang {
                Some(l) => Highlighter::builtin().highlight(Some(l), code).iter().cloned().collect(),
                None => Vec::new(),
            }
        };
        let styled: Styles = Rc::new(styler::styles(&as_diff, lex));
        TEXTS.with(|t| {
            let mut t = t.borrow_mut();
            if t.len() >= TEXT_LIMIT {
                t.clear();
            }
            t.insert(key.to_string(), styled.clone());
        });
        styled
    });
    styled.get(i).map_or_else(Vec::new, |style| theme(p, k).syntax.spans(&style.tokens, 0))
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use rune::{Cx, Env, GrowthSpec, Key, KeyEvent, Mods, PhysicalInput, PointerButton, Runtime, ScrollSpec};

    use super::*;

    thread_local! {
        /// What a middle click last read of the primary selection.
        static PRIMARY: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// The fictional export job's rows, in a list as the Changes tab has them (virtualized, in a
    /// window too short for most of them), under a bar.
    fn view(s: &App, split: bool, mode: DiffMode) -> El {
        view_of(s, job(), split, mode)
    }

    #[test]
    fn a_wrapped_line_keeps_its_operators_whole() {
        let line = "pub async fn run(&mut self, out: &mut Writer) -> Result<()> {";
        let arrow = line.find("->").unwrap();
        assert_eq!(operators(line), vec![arrow..arrow + 2], "the arrow is one word; a lone & or < is nothing to keep together");
        assert_eq!(operators("if a != b || c <= d { x /* y */ }").len(), 5);
        assert!(operators("let rows = replica.rows(self.ledger);").is_empty(), "most lines have none, and allocate nothing");
        assert!(operators("naïve — é").is_empty(), "bytes past ASCII are no operator's");
    }

    #[test]
    fn letting_go_keeps_the_files_asked_for_and_the_texts_at_their_commit() {
        forget_all_but(&Default::default(), &[]);
        let look = crate::ui::look(true);
        let (p, k) = (&look.p, &*look.k);
        let kept_file = job();
        let other = FileDiff { new_path: "src/export/other.rs".into(), ..job() };
        for file in [&kept_file, &other] {
            styles(file);
            items(file, DiffMode::Split);
            items(file, DiffMode::Inline);
        }
        let text = vec!["fn main() {}".to_string()];
        text_spans(p, k, "abc123|src/main.rs", "src/main.rs", &text, 0);
        text_spans(p, k, "abc1234|src/main.rs", "src/main.rs", &text, 0);
        assert_eq!(kept(), (2, 4, 2));

        let keep = std::collections::HashSet::from([file_key(&kept_file)]);
        assert_eq!(forget_all_but(&keep, &["abc123"]), 1 + 2 + 1, "the other file's styles, its two layouts and the other commit's text");
        assert_eq!(kept(), (1, 2, 1));
        // What's left is the kept file's: asking for it again makes nothing new.
        let again = styles(&kept_file);
        assert!(Rc::ptr_eq(&again, &styles(&kept_file)));
        items(&kept_file, DiffMode::Split);
        items(&kept_file, DiffMode::Inline);
        assert_eq!(kept(), (1, 2, 1));
        // And what went comes back when it's next drawn, as it was.
        assert_eq!(styles(&other).len(), other.lines.len());
        assert_eq!(kept().0, 2);
        // The oldest still go first once the limit is passed.
        assert_eq!(forget_all_but(&Default::default(), &[]), 2 + 2 + 1);
        assert_eq!(kept(), (0, 0, 0));
    }

    fn job() -> FileDiff {
        let (_, diffs, _) = crate::fixtures::load();
        diffs.into_values().flatten().find(|f| f.new_path == "src/export/job.rs").expect("the fixture has the job")
    }

    fn view_of(s: &App, file: FileDiff, split: bool, mode: DiffMode) -> El {
        let file = Rc::new(file);
        let rows = items(&file, mode);
        let rows: Rc<Vec<Item>> = Rc::new(
            rows.iter()
                .map(|&item| match item {
                    Item::Line(l) if split && file.lines[l].kind == LineKind::Context => Item::Pair(Some(l), Some(l)),
                    item => item,
                })
                .collect(),
        );
        let (count, old_column) = (rows.len(), split.then_some(s.selecting_old_side));
        let digits = file_digits(&file);
        let (drawn, shown) = (file.clone(), rows.clone());
        let list = col().key("rows").w_full().growth(GrowthSpec::default()).virtual_rows(
            count,
            20.0,
            |_: &App, i| Cow::Owned(format!("row-{i}")),
            move |_: &App, i| {
                let look = crate::ui::look(true);
                let (p, k) = (&look.p, &*look.k);
                let side = |l: Option<usize>| l.map(|l| (l, None));
                match shown[i] {
                    Item::Line(l) => line_view(p, &drawn.lines[l], line_spans(p, k, &drawn, l), digits, None),
                    Item::Merged { old, new } => merged_view(p, k, &drawn, old, new, digits, None),
                    Item::Pair(old, new) => split_view(p, k, &drawn, side(old), side(new), digits, old_column),
                }
            },
        );
        let bar = el().key("bar").w_full().h(30.0).on_middle_press(|_: &mut App, tx: &mut Tx| {
            tx.read_primary_selection(|_: &mut App, text, _| PRIMARY.set(text));
        });
        let list = selects(list, count, 1, old_column, move |i| code(&file, rows[i]));
        let mut pane = col().w_full().grow(1.0).min_h(0.0).child(list).scroll(ScrollSpec { stick_bottom: false });
        if split {
            pane = clicks_pick_a_column(pane);
        }
        col().w_full().h_full().child(bar).child(pane)
    }

    fn inline(s: &App, _: &mut Cx<App>) -> El {
        view(s, false, DiffMode::Inline)
    }

    fn split(s: &App, _: &mut Cx<App>) -> El {
        view(s, true, DiffMode::Split)
    }

    fn open(view: fn(&App, &mut Cx<App>) -> El) -> Runtime<App> {
        crate::data::prefs::set_ephemeral(None);
        let mut rt = Runtime::new(App::default(), view, (1000.0, 290.0), Env::new(true, 1.0));
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut Runtime<App>) {
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
    }

    /// The highest code cell reading `line` in each column, left to right.
    fn cells(rt: &Runtime<App>, line: &str) -> Vec<[f32; 4]> {
        let mut found: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| [CODE, OLD, NEW].contains(&k)) && e.text.as_deref() == Some(line))
            .map(|e| e.rect)
            .collect();
        found.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        found.dedup_by(|later, first| later[0] == first[0]);
        assert!(!found.is_empty(), "no line {line:?} on screen");
        found
    }

    /// Where the first text that starts with `start` is.
    fn at(rt: &Runtime<App>, start: &str) -> ([f32; 4], String) {
        rt.elements()
            .into_iter()
            .find_map(|e| e.text.filter(|t| t.starts_with(start)).map(|t| (e.rect, t.to_string())))
            .unwrap_or_else(|| panic!("no text starting {start:?} on screen"))
    }

    fn command(rt: &mut Runtime<App>, c: char) {
        rt.key(KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ..Mods::default() } });
        rt.frame(1.0 / 60.0);
    }

    fn copied(rt: &mut Runtime<App>) -> String {
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        command(rt, 'c');
        clipboard.text().expect("copying wrote the clipboard").to_string()
    }

    /// Drags from one point to another, a frame between moves as a hand's drag has, and copies.
    fn drag(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) -> String {
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        rt.frame(1.0 / 60.0);
        for step in 1..=4 {
            let t = step as f32 / 4.0;
            rt.pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_up(to.0, to.1);
        settle(rt);
        copied(rt)
    }

    fn start(cell: [f32; 4]) -> (f32, f32) {
        (cell[0] + 0.5, cell[1] + 9.0)
    }

    fn end(cell: [f32; 4]) -> (f32, f32) {
        (cell[0] + cell[2] - 1.0, cell[1] + 9.0)
    }

    const FIRST: &str = "/// Writes a ledger out as CSV.";
    const LAST: &str = "impl ExportJob {";
    const BEFORE: &str = "/// Writes a ledger out as CSV.\npub struct ExportJob {\n    ledger: LedgerId,\n    cursor: Option<RowId>,\n}\n\nimpl ExportJob {";
    const AFTER: &str =
        "/// Writes a ledger out as CSV.\npub struct ExportJob {\n    ledger: LedgerId,\n    cursor: Cursor,\n    batch: Batch,\n}\n\nimpl ExportJob {";

    #[test]
    fn a_drag_copies_the_lines_it_crossed() {
        let _serial = crate::test_support::serial();
        let mut rt = open(inline);
        let (first, last) = (cells(&rt, FIRST)[0], cells(&rt, LAST)[0]);
        // The struck words stay behind, and the blank line stays.
        assert_eq!(drag(&mut rt, start(first), end(last)), AFTER);
        assert_eq!(drag(&mut rt, end(last), start(first)), AFTER, "dragged up");

        // All of it, rows not built included: the code, without hunk headers.
        command(&mut rt, 'a');
        let all = copied(&mut rt);
        assert!(all.starts_with(AFTER), "{all}");
        assert!(all.contains("Ok(written)") && !all.contains("@@"), "{all}");
    }

    const SECOND: &str = "pub struct ExportJob {";

    #[test]
    fn a_drag_keeps_the_line_breaks_at_its_ends() {
        let _serial = crate::test_support::serial();
        let mut rt = open(inline);
        let (first, second) = (cells(&rt, FIRST)[0], cells(&rt, SECOND)[0]);
        assert_eq!(drag(&mut rt, end(first), end(second)), format!("\n{SECOND}"));
        assert_eq!(drag(&mut rt, end(second), end(first)), format!("\n{SECOND}"), "dragged up");
        assert_eq!(drag(&mut rt, end(first), start(second)), "\n", "the break alone");
        // Over the blank line.
        let (brace, last) = (cells(&rt, "}")[0], cells(&rt, LAST)[0]);
        assert_eq!(drag(&mut rt, end(brace), start(last)), "\n\n");
    }

    #[test]
    fn a_hunk_header_copies_only_on_its_own() {
        let _serial = crate::test_support::serial();
        let mut rt = open(inline);
        let (header, words) = at(&rt, "@@");
        assert_eq!(drag(&mut rt, start(header), end(header)), words);
        let first = cells(&rt, FIRST)[0];
        assert_eq!(drag(&mut rt, start(header), end(first)), FIRST);
    }

    #[test]
    fn a_selected_hunk_header_takes_the_ink_of_ordinary_text() {
        let _serial = crate::test_support::serial();
        let mut rt = open(inline);
        rt.set_srgb_blend(false);
        rt.frame(1.0 / 60.0);
        let p = Pal::new(true);
        let (header, _) = at(&rt, "@@");
        // Its letters in each ink.
        let drawn = |rt: &Runtime<App>| {
            let letters = |ink: Color| {
                let ink = ink.premul(1.0);
                let on_it = |r: &[f32; 4]| r[1] >= header[1] && r[1] < header[1] + header[3] && r[0] >= header[0] && r[2] < 20.0;
                rt.core().instances.iter().filter(|i| i.fill == ink && on_it(&i.rect)).count()
            };
            (letters(p.text), letters(p.tertiary))
        };
        let (plain, quiet) = drawn(&rt);
        assert!(plain == 0 && quiet > 0, "{plain} {quiet}");
        drag(&mut rt, start(header), end(header));
        let (plain, quiet) = drawn(&rt);
        assert!(plain > 0 && quiet == 0, "{plain} {quiet}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_primary_selection_reads_as_a_copy_does() {
        let _serial = crate::test_support::serial();
        let mut rt = open(inline);
        let (first, last) = (cells(&rt, FIRST)[0], cells(&rt, LAST)[0]);
        let want = drag(&mut rt, start(first), end(last));
        rt.pointer_move(500.0, 10.0);
        rt.button_down(500.0, 10.0, PointerButton::Middle);
        rt.button_up(500.0, 10.0, PointerButton::Middle);
        settle(&mut rt);
        assert_eq!(PRIMARY.take(), Some(want));
    }

    /// A press, a move and a release that all land before the next frame.
    fn flick(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) -> String {
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        rt.pointer_move(to.0, to.1);
        rt.pointer_up(to.0, to.1);
        settle(rt);
        copied(rt)
    }

    #[test]
    fn a_split_selection_takes_the_column_it_began_in() {
        let _serial = crate::test_support::serial();
        // Select All with nothing selected yet takes the new column.
        let mut rt = open(split);
        command(&mut rt, 'a');
        assert!(copied(&mut rt).starts_with(AFTER));

        // The old column, which isn't the one a selection was last in, in a single frame.
        let mut rt = open(split);
        let (first, last) = (cells(&rt, FIRST)[0], cells(&rt, LAST)[0]);
        assert_eq!(flick(&mut rt, start(first), end(last)), BEFORE);
        command(&mut rt, 'a');
        assert!(copied(&mut rt).starts_with(BEFORE), "and then Select All takes it");

        // Shift-click in the other column goes on down the one it began in.
        let mut rt = open(split);
        let (old, new) = (cells(&rt, FIRST)[0], cells(&rt, SECOND)[1]);
        drag(&mut rt, start(old), end(old));
        let shift = Mods { shift: true, ..Mods::default() };
        rt.physical_input(PhysicalInput::Modifiers(shift));
        let to = end(new);
        assert_eq!(flick(&mut rt, to, to), format!("{FIRST}\n{SECOND}"));
        assert!(rt.state.selecting_old_side);
    }

    #[test]
    fn a_split_selection_is_drawn_in_its_own_column_alone() {
        let _serial = crate::test_support::serial();
        let mut rt = open(split);
        // Linear colours, so a highlight is told by the one it was given.
        rt.set_srgb_blend(false);
        rt.frame(1.0 / 60.0);
        let wash = Pal::new(true).selection().premul(1.0);
        let drawn = |rt: &Runtime<App>| -> Vec<f32> { rt.core().instances.iter().filter(|i| i.fill == wash).map(|i| i.rect[0]).collect() };
        assert!(drawn(&rt).is_empty(), "nothing is selected yet");
        for column in [0, 1] {
            let (first, last) = (cells(&rt, FIRST)[column], cells(&rt, LAST)[column]);
            drag(&mut rt, start(first), end(last));
            let lit = drawn(&rt);
            assert!(!lit.is_empty(), "column {column}: the highlight shows");
            assert!(lit.iter().all(|x| (*x < 500.0) == (column == 0)), "column {column}: {lit:?}");
        }
    }

    /// Split, with only what the job's diff takes out.
    fn removals(s: &App, _: &mut Cx<App>) -> El {
        let mut file = job();
        file.lines.retain(|l| matches!(l.kind, LineKind::Hunk | LineKind::Removed));
        file.digest += 1;
        view_of(s, file, true, DiffMode::Split)
    }

    #[test]
    fn select_all_of_a_diff_that_only_removes_takes_the_old_column() {
        let _serial = crate::test_support::serial();
        let mut rt = open(removals);
        command(&mut rt, 'a');
        settle(&mut rt);
        assert!(copied(&mut rt).contains("cursor: Option<RowId>,"));
        assert!(rt.state.selecting_old_side, "so its highlight is drawn");
    }

    #[test]
    fn a_press_outside_the_pane_leaves_the_column() {
        let _serial = crate::test_support::serial();
        let mut rt = open(split);
        // Rows scrolled up under the bar.
        rt.wheel(500.0, 150.0, -80.0);
        settle(&mut rt);
        rt.pointer_move(100.0, 10.0);
        rt.pointer_down(100.0, 10.0);
        rt.pointer_up(100.0, 10.0);
        settle(&mut rt);
        assert!(!rt.state.selecting_old_side);
        command(&mut rt, 'a');
        let all = copied(&mut rt);
        assert!(all.contains("cursor: Cursor,") && !all.contains("cursor: Option<RowId>,"), "{all}");
    }

    /// Split, down to the first hunk's `LAST`, so every row fits on screen.
    fn short(s: &App, _: &mut Cx<App>) -> El {
        let mut file = job();
        let last = file.lines.iter().position(|l| l.text == LAST).expect("the job has its impl");
        file.lines.truncate(last + 1);
        file.digest += 2;
        view_of(s, file, true, DiffMode::Split)
    }

    #[test]
    fn a_split_drag_over_everything_is_not_select_all() {
        let _serial = crate::test_support::serial();
        let mut rt = open(short);
        let (first, last) = (cells(&rt, FIRST)[0], cells(&rt, LAST)[1]);
        assert_eq!(flick(&mut rt, start(first), end(last)), BEFORE);

        // A click, then Shift-click at the far end of the other column, each in a single frame.
        let mut rt = open(short);
        let (first, last) = (cells(&rt, FIRST)[0], cells(&rt, LAST)[1]);
        click(&mut rt, start(first), PointerButton::Primary);
        rt.physical_input(PhysicalInput::Modifiers(Mods { shift: true, ..Mods::default() }));
        assert_eq!(flick(&mut rt, end(last), end(last)), BEFORE);
    }

    /// Copies over a clipboard already holding something, which stays if nothing is written.
    fn copy_over(rt: &mut Runtime<App>) -> String {
        let clipboard = rune::clipboard::memory();
        clipboard.set_text("before");
        rt.use_clipboard(&clipboard);
        command(rt, 'c');
        clipboard.text().expect("the clipboard holds text").to_string()
    }

    #[test]
    fn a_selection_of_no_code_copies_none_of_the_drawn_text() {
        let _serial = crate::test_support::serial();
        let nothing = |copied: String| assert!(copied.is_empty() || copied == "before", "copied {copied:?}");

        // From the end of an old line into a row only the new side has.
        let mut rt = open(split);
        let (old, new) = (cells(&rt, "    cursor: Option<RowId>,")[0], cells(&rt, "    batch: Batch,")[0]);
        drag(&mut rt, end(old), end(new));
        nothing(copy_over(&mut rt));

        // From a hunk header to the start of the first line.
        let mut rt = open(inline);
        let (header, _) = at(&rt, "@@");
        let first = cells(&rt, FIRST)[0];
        drag(&mut rt, start(header), start(first));
        nothing(copy_over(&mut rt));
    }

    fn click(rt: &mut Runtime<App>, at: (f32, f32), button: PointerButton) {
        rt.pointer_move(at.0, at.1);
        rt.button_down(at.0, at.1, button);
        rt.button_up(at.0, at.1, button);
        settle(rt);
    }

    #[test]
    fn a_click_on_split_code_picks_its_column() {
        let _serial = crate::test_support::serial();
        let mut rt = open(split);
        let (old, new) = (cells(&rt, FIRST)[0], cells(&rt, FIRST)[1]);
        click(&mut rt, start(old), PointerButton::Primary);
        command(&mut rt, 'a');
        settle(&mut rt);
        assert!(copied(&mut rt).starts_with(BEFORE));

        click(&mut rt, start(new), PointerButton::Primary);
        command(&mut rt, 'a');
        settle(&mut rt);
        assert!(copied(&mut rt).starts_with(AFTER));

        // A right click, as before Copy in a menu, leaves it.
        click(&mut rt, start(old), PointerButton::Secondary);
        assert!(!rt.state.selecting_old_side);
    }

    #[test]
    fn a_split_drag_keeps_to_the_side_it_began_on() {
        let _serial = crate::test_support::serial();
        let mut rt = open(split);
        for (side, want) in [(0, BEFORE), (1, AFTER), (0, BEFORE)] {
            let (first, last) = (cells(&rt, FIRST)[side], cells(&rt, LAST)[side]);
            assert_eq!(drag(&mut rt, start(first), end(last)), want, "side {side}");
        }
    }
}
