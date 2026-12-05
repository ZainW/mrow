//! A diff line: old and new numbers, the sign, and the code coloured by rune-kit's lexers with
//! the words that changed marked. Each file is styled once per content (its digest) and kept.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rune::text::Span;
use rune::{El, Tx, col, el, icon, rich, row, text};
use rune_kit::Kit;
use rune_kit::syntax::{self, Paint, SyntaxTheme};

use crate::app::{App, DraftKey};
use crate::data::diff::{DiffLine, DiffMode, Item, LineKind};
use crate::data::models::FileDiff;
use crate::data::styler::{self, LineStyle};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{Pal, mono};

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
    static THEMES: RefCell<[Option<(ThemeKey, Rc<SyntaxTheme>)>; 2]> = const { RefCell::new([None, None]) };
    /// Files' texts styled whole, by "commit|path": the lines a diff's gaps show.
    static TEXTS: RefCell<HashMap<String, Styles>> = RefCell::new(HashMap::new());
    /// Files' rows in Inline and Split, by "id|digest|mode", laid out once; most recent last.
    static LAYOUTS: RefCell<Lru<Rc<Vec<Item>>>> = RefCell::new((HashMap::new(), Vec::new()));
}

/// How many styled texts are kept before they're all let go.
const TEXT_LIMIT: usize = 40;

const LIMIT: usize = 400;

/// The file's line styles, lexing it the first time it's drawn.
pub fn styles(file: &FileDiff) -> Styles {
    let key = format!("{}|{}", file.id(), file.digest);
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
    let lex = |code: &str| -> Vec<(std::ops::Range<usize>, Paint)> {
        match lang {
            Some(l) => syntax::highlight(Some(l), code).iter().cloned().collect(),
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

type ThemeKey = (rune::Color, rune::Color, rune::Color);

fn theme(p: &Pal, k: &Kit) -> Rc<SyntaxTheme> {
    let key = (p.paper, p.text, p.accent);
    THEMES.with(|t| {
        let slot = &mut t.borrow_mut()[p.dark as usize];
        match slot {
            Some((built, theme)) if *built == key => theme.clone(),
            _ => {
                let theme = Rc::new(SyntaxTheme::from_kit(k));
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
    let mut spans = theme(p, k).spans(&style.tokens, 0);
    let mark = if line.kind == LineKind::Added { p.added_word } else { p.removed_word };
    spans.extend(style.marks.iter().map(|r| Span::new(r.start, r.end).bg(mark, 0.0)));
    spans
}

fn column(n: Option<i64>) -> String {
    match n {
        Some(n) => format!("{n:>5}"),
        None => "     ".to_string(),
    }
}

/// A gutter: its numbers and sign, and the comment button over it on a line that takes one.
fn gutter(p: &Pal, numbers: String, sign: &str, sign_color: rune::Color, number_color: rune::Color, width: f32, comment: Option<DraftKey>) -> El {
    let gutter_text = format!("{numbers}{sign}");
    let gutter_spans = vec![Span::new(0, numbers.len()).size(11.0).color(number_color), Span::new(numbers.len(), gutter_text.len()).color(sign_color)];
    let mut gutter = el().w(width).child(rich(gutter_text, gutter_spans).font(mono(12.0, 400.0)).single_line());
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
                .on_press_tx(move |s: &mut App, tx: &mut Tx| crate::ui::detail::comment_on_line(s, tx, key.clone())),
        );
    }
    gutter
}

fn code_cell(code: El) -> El {
    code.font(mono(12.0, 400.0).lines(1.5)).wrap_anywhere().selectable(true).grow(1.0).shrink().min_w(0.0)
}

/// The comment button follows the pointer down the gutter line by line: it shows and hides at
/// once, as a cursor does, so sweeping across the code doesn't leave a trail of fading buttons.
fn hovering(r: El, commentable: bool) -> El {
    if commentable { r.hover_group().hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT) } else { r }
}

/// A diff line's row; `comment` is where its comment button's box writes, on a line that takes one.
pub fn line_view(p: &Pal, line: &DiffLine, spans: Vec<Span>, comment: Option<DraftKey>) -> El {
    let commentable = comment.is_some();
    let numbers = format!("{} {} ", column(line.old_number), column(line.new_number));
    let (sign, sign_color) = match line.kind {
        LineKind::Added => ("+", p.green),
        LineKind::Removed => ("−", p.red),
        _ => ("", p.tertiary),
    };
    let code = match line.kind {
        LineKind::Hunk | LineKind::Note => text(line.text.clone()).color(p.tertiary),
        _ if line.text.is_empty() => text(" ").color(p.text),
        _ => rich(line.text.clone(), spans).color(p.text),
    };
    let fill = match line.kind {
        LineKind::Added => Some(p.added_line),
        LineKind::Removed => Some(p.removed_line),
        LineKind::Hunk => Some(p.well),
        _ => None,
    };
    let number_color = if matches!(line.kind, LineKind::Added | LineKind::Removed) { p.secondary } else { p.tertiary };
    let mut r = row()
        .w_full()
        .items_start()
        .py(if line.kind == LineKind::Hunk { 5.0 } else { 1.0 })
        .pr(12.0)
        .child(gutter(p, numbers, sign, sign_color, number_color, 96.0, comment))
        .child(code_cell(code));
    if let Some(f) = fill {
        r = r.fill(f);
    }
    hovering(r, commentable)
}

/// Inline: the new line with the words the old one had struck in front of those that replaced
/// them, the new words marked, on a row that's both the removed and the added colour.
pub fn merged_view(p: &Pal, k: &Kit, file: &FileDiff, old: usize, new: usize, comment: Option<DraftKey>) -> El {
    let styled = styles(file);
    let (before, after) = (&file.lines[old], &file.lines[new]);
    let (removed, inserted) = (&styled[old].marks, &styled[new].marks);
    let merge = styler::merge_words(&before.text, &after.text, removed, inserted);
    if merge.apart {
        let spans = |l: usize| line_spans(p, k, file, l);
        return col().w_full().child(line_view(p, before, spans(old), None)).child(line_view(p, after, spans(new), comment));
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
    let mut spans = if merge.text.is_empty() { Vec::new() } else { theme(p, k).spans(&tokens, 0) };
    if !merge.whitespace {
        spans.extend(inserted.iter().map(|r| Span::new(merge.shift(r.start, true), merge.shift(r.end, false)).bg(p.added_word, 0.0)));
        spans.extend(merge.removed.iter().map(|r| Span::new(r.start, r.end).color(p.red).bg(p.removed_word, 0.0)));
    }
    let numbers = format!("{} {} ", column(before.old_number), column(after.new_number));
    let code = if merge.text.is_empty() {
        text(" ").color(p.text)
    } else {
        rich(merge.text.clone(), spans).color(p.text).strikes(merge.removed.iter().map(|r| (r.start, r.end, Some(p.red))))
    };
    let r = row()
        .w_full()
        .items_start()
        .py(1.0)
        .pr(12.0)
        .fill(p.merged_line())
        .child(gutter(p, numbers, "~", p.amber, p.secondary, 96.0, comment.clone()))
        .child(code_cell(code));
    hovering(r, comment.is_some())
}

/// One side of a split row: its number and sign, and its code. `None` is the recessed cell where
/// the other side has a line this one doesn't.
fn half(p: &Pal, line: Option<(&DiffLine, Vec<Span>, bool)>, old_side: bool, comment: Option<DraftKey>) -> El {
    let Some((line, spans, tinted)) = line else {
        return row().grow(1.0).min_w(0.0).pr(12.0).fill(p.well);
    };
    let commentable = comment.is_some();
    let number = if old_side { line.old_number } else { line.new_number };
    let (sign, sign_color, fill) = match line.kind {
        LineKind::Added => ("+", p.green, Some(p.added_line)),
        LineKind::Removed if tinted => ("−", p.red, Some(p.removed_line)),
        _ => ("", p.tertiary, None),
    };
    let code = if line.text.is_empty() { text(" ").color(p.text) } else { rich(line.text.clone(), spans).color(p.text) };
    let number_color = if fill.is_some() { p.secondary } else { p.tertiary };
    let mut r = row()
        .grow(1.0)
        .min_w(0.0)
        .items_start()
        .py(1.0)
        .pr(12.0)
        .child(gutter(p, format!("{} ", column(number)), sign, sign_color, number_color, 56.0, comment))
        .child(code_cell(code));
    if let Some(f) = fill {
        r = r.fill(f);
    }
    hovering(r, commentable)
}

/// Split: the old line on the left, the new on the right, on one row as tall as the taller
/// side. `left` and `right` are line indices, each with the box its comment button writes in.
pub fn split_view(p: &Pal, k: &Kit, file: &FileDiff, left: Option<(usize, Option<DraftKey>)>, right: Option<(usize, Option<DraftKey>)>) -> El {
    let styled = styles(file);
    let marked = |l: usize| styled.get(l).is_some_and(|s| !s.marks.is_empty());
    // An insertion has only new words: its old line is shown as it was, not as removed.
    let pure = matches!((&left, &right), (Some((o, _)), Some((n, _))) if o != n && !marked(*o) && marked(*n));
    let side = |at: Option<(usize, Option<DraftKey>)>, old_side: bool| {
        half(p, at.as_ref().map(|(l, _)| (&file.lines[*l], line_spans(p, k, file, *l), !(old_side && pure))), old_side, at.and_then(|(_, key)| key))
    };
    row().w_full().items_stretch().child(side(left, true)).child(el().w(1.0).fill(p.line)).child(side(right, false))
}

/// Split, for a line both sides share (context, or a line shown from a gap).
pub fn split_context(p: &Pal, line: &DiffLine, spans: Vec<Span>, comment: Option<DraftKey>) -> El {
    row().w_full().items_stretch().child(half(p, Some((line, spans.clone(), true)), true, comment.clone())).child(el().w(1.0).fill(p.line)).child(half(
        p,
        Some((line, spans, true)),
        false,
        comment,
    ))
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
        let lex = |code: &str| -> Vec<(std::ops::Range<usize>, Paint)> {
            match lang {
                Some(l) => syntax::highlight(Some(l), code).iter().cloned().collect(),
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
    styled.get(i).map_or_else(Vec::new, |style| theme(p, k).spans(&style.tokens, 0))
}
