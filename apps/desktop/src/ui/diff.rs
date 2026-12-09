//! A diff line: old and new numbers, the sign, and the code coloured by rune-kit's lexers with
//! the words that changed marked. Each file is styled once per content (its digest) and kept.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rune::text::Span;
use rune::{El, PointerButton, TextSelection, Tx, col, el, icon, rich, row, text};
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

/// The key of a line's code, by which `copy_code` knows a selection of the diff's lines.
const CODE: &str = "code";

fn code_cell(code: El) -> El {
    code.font(mono(12.0, 400.0).lines(1.5)).wrap_anywhere().grow(1.0).shrink().min_w(0.0)
}

/// A line of the file, which selects and copies with the lines around it.
fn selectable_code(code: El) -> El {
    code_cell(code).key(CODE).selectable(true)
}

/// An empty line's code: a space to give the row its height, which copying leaves out.
fn blank(p: &Pal) -> El {
    text(" ").color(p.text).uncopied(0..1)
}

/// Makes the code of the diff lines in `list` one selection, as a page's paragraphs are: a
/// drag takes the lines it crosses, and copies their code. `split` keeps it to one side.
pub fn selects(list: El, split: bool) -> El {
    let list = list.selection_group(true).selection_copy(copy_code).selection_copy_html(|_| None);
    if !split {
        return list;
    }
    // Runs ahead of the press that starts a selection, so the drag that follows stays on the
    // side it began.
    list.on_any_press(|s: &mut App, button, at, tx: &mut Tx| {
        let inside = at.x >= 0.0 && at.y >= 0.0 && at.x <= at.w && at.y <= at.h;
        let old = at.x < at.w / 2.0;
        if button == PointerButton::Primary && inside && s.selecting_old_side != old {
            s.selecting_old_side = old;
        } else {
            tx.live_only();
        }
    })
}

/// What copying a selection of code takes: its lines, one under another. Rune's own joining
/// runs the newlines of blank lines together. `None` leaves anything else (a comment's text)
/// to copy as it does.
fn copy_code(selection: &TextSelection) -> Option<String> {
    let picked: Vec<_> = selection.texts().iter().filter(|t| t.is_selected()).collect();
    if picked.iter().any(|t| t.key() != Some(CODE)) {
        return None;
    }
    let code = picked.iter().map(|t| t.text()).collect::<Vec<_>>().join("\n");
    (!code.is_empty()).then_some(code)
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
    // A hunk's header and git's notes aren't the file's, so copying a block steps over them.
    let code = match line.kind {
        LineKind::Hunk | LineKind::Note => code_cell(text(line.text.clone()).color(p.tertiary)),
        _ if line.text.is_empty() => selectable_code(blank(p)),
        _ => selectable_code(rich(line.text.clone(), spans).color(p.text)),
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
        .child(code);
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
        blank(p)
    } else {
        let code = rich(merge.text.clone(), spans).color(p.text).strikes(merge.removed.iter().map(|r| (r.start, r.end, Some(p.red))));
        // The struck words are drawn but not copied: what copies is the new line.
        merge.removed.iter().fold(code, |code, r| code.uncopied(r.clone()))
    };
    let r = row()
        .w_full()
        .items_start()
        .py(1.0)
        .pr(12.0)
        .fill(p.merged_line())
        .child(gutter(p, numbers, "~", p.amber, p.secondary, 96.0, comment.clone()))
        .child(selectable_code(code));
    hovering(r, comment.is_some())
}

/// One side of a split row: its number and sign, and its code. `None` is the recessed cell where
/// the other side has a line this one doesn't. A drag selects down one side, so the side that
/// isn't `selecting` keeps its code in a selection of its own, out of the other's.
fn half(p: &Pal, line: Option<(&DiffLine, Vec<Span>, bool)>, old_side: bool, selecting: bool, comment: Option<DraftKey>) -> El {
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
    let code = if line.text.is_empty() { blank(p) } else { rich(line.text.clone(), spans).color(p.text) };
    let number_color = if fill.is_some() { p.secondary } else { p.tertiary };
    let mut r = row()
        .grow(1.0)
        .min_w(0.0)
        .items_start()
        .py(1.0)
        .pr(12.0)
        .selection_group(!selecting)
        .child(gutter(p, format!("{} ", column(number)), sign, sign_color, number_color, 56.0, comment))
        .child(selectable_code(code));
    if let Some(f) = fill {
        r = r.fill(f);
    }
    hovering(r, commentable)
}

/// Split: the old line on the left, the new on the right, on one row as tall as the taller
/// side. `left` and `right` are line indices, each with the box its comment button writes in.
/// `old_selecting` says which side a drag selects down.
pub fn split_view(
    p: &Pal,
    k: &Kit,
    file: &FileDiff,
    left: Option<(usize, Option<DraftKey>)>,
    right: Option<(usize, Option<DraftKey>)>,
    old_selecting: bool,
) -> El {
    let styled = styles(file);
    let marked = |l: usize| styled.get(l).is_some_and(|s| !s.marks.is_empty());
    // An insertion has only new words: its old line is shown as it was, not as removed.
    let pure = matches!((&left, &right), (Some((o, _)), Some((n, _))) if o != n && !marked(*o) && marked(*n));
    let side = |at: Option<(usize, Option<DraftKey>)>, old_side: bool| {
        let line = at.as_ref().map(|(l, _)| (&file.lines[*l], line_spans(p, k, file, *l), !(old_side && pure)));
        half(p, line, old_side, old_side == old_selecting, at.and_then(|(_, key)| key))
    };
    row().w_full().items_stretch().child(side(left, true)).child(el().w(1.0).fill(p.line)).child(side(right, false))
}

/// Split, for a line both sides share (context, or a line shown from a gap).
pub fn split_context(p: &Pal, line: &DiffLine, spans: Vec<Span>, comment: Option<DraftKey>, old_selecting: bool) -> El {
    let left = half(p, Some((line, spans.clone(), true)), true, old_selecting, comment.clone());
    let right = half(p, Some((line, spans, true)), false, !old_selecting, comment);
    row().w_full().items_stretch().child(left).child(el().w(1.0).fill(p.line)).child(right)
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

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use rune::{Cx, Env, GrowthSpec, Key, KeyEvent, Mods, Runtime, ScrollSpec};

    use super::*;

    /// The fictional export job's rows, in a list as the Changes tab has them: virtualized, in a
    /// window too short for most of them.
    fn view(s: &App, split: bool, mode: DiffMode) -> El {
        let (_, diffs, _) = crate::fixtures::load();
        let file = Rc::new(diffs.into_values().flatten().find(|f| f.new_path == "src/export/job.rs").expect("the fixture has the job"));
        let rows = items(&file, mode);
        let (count, old_selecting) = (rows.len(), s.selecting_old_side);
        let list = col().key("rows").w_full().growth(GrowthSpec::default()).virtual_rows(
            count,
            20.0,
            |_: &App, i| Cow::Owned(format!("row-{i}")),
            move |_: &App, i| {
                let look = crate::ui::look(true);
                let (p, k) = (&look.p, &*look.k);
                let side = |l: Option<usize>| l.map(|l| (l, None));
                match rows[i] {
                    Item::Line(l) if split && file.lines[l].kind != LineKind::Hunk => {
                        split_context(p, &file.lines[l], line_spans(p, k, &file, l), None, old_selecting)
                    }
                    Item::Line(l) => line_view(p, &file.lines[l], line_spans(p, k, &file, l), None),
                    Item::Merged { old, new } => merged_view(p, k, &file, old, new, None),
                    Item::Pair(old, new) => split_view(p, k, &file, side(old), side(new), old_selecting),
                }
            },
        );
        col().w_full().h_full().child(selects(list, split)).scroll(ScrollSpec { stick_bottom: false })
    }

    fn inline(s: &App, _: &mut Cx<App>) -> El {
        view(s, false, DiffMode::Inline)
    }

    fn split(s: &App, _: &mut Cx<App>) -> El {
        view(s, true, DiffMode::Split)
    }

    fn open(view: fn(&App, &mut Cx<App>) -> El) -> Runtime<App> {
        crate::data::prefs::set_ephemeral(None);
        let mut rt = Runtime::new(App::default(), view, (1000.0, 260.0), Env::new(true, 1.0));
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
        let mut found: Vec<_> =
            rt.elements().into_iter().filter(|e| e.key.as_deref() == Some(CODE) && e.text.as_deref() == Some(line)).map(|e| e.rect).collect();
        found.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        found.dedup_by(|later, first| later[0] == first[0]);
        assert!(!found.is_empty(), "no line {line:?} on screen");
        found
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

    #[test]
    fn a_split_drag_keeps_to_the_side_it_began_on() {
        let mut rt = open(split);
        for (side, want) in [(0, BEFORE), (1, AFTER), (0, BEFORE)] {
            let (first, last) = (cells(&rt, FIRST)[side], cells(&rt, LAST)[side]);
            assert_eq!(drag(&mut rt, start(first), end(last)), want, "side {side}");
        }
    }
}
