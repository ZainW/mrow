//! What Mrow adds to the rows the kit's view draws for lines: the sign beside a changed line's
//! numbers and, in Inline, the words an edit took out.
//!
//! The row stays the kit's, with its cursor, selection, "+", number presses and drags. It comes
//! with its children shared with the kit's own cache; `El::expand_memo` copies them in, and the
//! few that change are changed in place. That and `El`'s fields are public but not documented,
//! so an update of Rune can move them: the tests here say what has to hold.

use std::ops::Range;

use rune::{Color, El, Span, TextHighlight, text};
use rune_kit::diff::{self as kit, DiffRowKind, DiffRowMeta, DiffState, LineRef, Side};

use super::diff_view::{LINE, WORD_WASH, code_font, flat};
use super::{copying, find};
use crate::data::diff::DiffLine;
use crate::data::models::FileDiff;
use crate::data::patch::Lines;
use crate::data::styler;
use crate::ui::theme::Pal;

/// How far a sign reaches past its number's cell: that centres it in the room the kit leaves
/// between a number and the code, where the "+" of a line that can be commented on covers it.
const SIGN_REACH: f32 = 5.5;

const HANG: f32 = 14.0;

/// `struck` finds in the words taken out of a removed line, joined with [`find::BETWEEN`].
/// `picked` is the column of Split a selection takes, where one can be made.
#[allow(clippy::too_many_arguments)]
pub(crate) fn dress(
    p: &Pal,
    file: &FileDiff,
    lines: &Lines,
    diff: &DiffState,
    meta: DiffRowMeta,
    picked: Option<Side>,
    struck: impl FnOnce(usize) -> Vec<TextHighlight>,
    row: El,
) -> El {
    if meta.kind != DiffRowKind::Line {
        return row;
    }
    let split = diff.mode() == kit::DiffMode::Split;
    let index = |side, n: Option<u32>| lines.index(LineRef::new(side, n?));
    let (old, new) = (index(Side::Old, meta.old_line), index(Side::New, meta.new_line));
    let columns = picked.filter(|_| split);
    let changed = old != new;
    let merged = old.zip(new).filter(|_| changed && !split).map(|(old, new)| (&file.lines[old], &file.lines[new]));
    let found = old.filter(|_| merged.is_some()).map(struck).unwrap_or_default();
    let dressed = |mut row: El| {
        let line = if row.key_ref() != Some("line") && has(&mut row, "line") { part(&mut row, &["line"]) } else { Some(&mut row) };
        let Some(line) = line else { return row };
        if let Some((old, new)) = merged {
            sign(line, &["gutter", "nn"], "~", p.amber);
            merge(p, line, old, new, &found);
        } else if split {
            if changed {
                old.inspect(|_| sign(line, &["old", "n"], "−", p.red));
                new.inspect(|_| sign(line, &["new", "n"], "+", p.green));
            }
            columns.inspect(|&picked| copying::columns(p, line, picked));
        } else if changed {
            let (mark, ink) = if old.is_some() { ("−", p.red) } else { ("+", p.green) };
            sign(line, &["gutter", "nn"], mark, ink);
            if let Some(code) = part(line, &["code", "text"]) {
                change(code, |code| code.selectable(true).selection_color(p.selection()));
            }
        }
        let codes: &[&[&str]] = if split { &[&["old", "code"], &["new", "code"]] } else { &[&["code"]] };
        codes.iter().for_each(|path| wrapped(p, line, path));
        row
    };
    // The kit gives a row it has drawn before the same id, so ours is built again only with it.
    let kept = row.memo_built().map(|built| built.id).filter(|_| found.is_empty());
    let Some((id, key)) = kept.zip(row.key_ref().map(str::to_string)) else { return dressed(row) };
    let mark = if columns == Some(Side::Old) { "-" } else { "+" };
    let ours = rune::memo::memo_with_hash(format!("{key}{mark}"), id, || {
        let mut row = dressed(row);
        row.key = rune::el::ElKey::NONE;
        row
    });
    ours.key(key)
}

/// Has the code at `path` wrap as code is read: a line that goes on is set in, with a mark beside
/// each row it goes on to, and no operator is cut in two.
fn wrapped(p: &Pal, line: &mut El, path: &[&str]) {
    let Some(code) = part(line, path) else { return };
    let Some(text) = part(code, &["text"]) else { return };
    let whole = text.text.as_deref().map(|spec| operators(&spec.content)).unwrap_or_default();
    change(text, |text| {
        let text = text.hanging_indent(HANG);
        if whole.is_empty() { text } else { text.no_wrap_ranges(whole) }
    });
    let ink = p.tertiary.alpha(0.55);
    let marks = rune::el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).inert().shape_between(["text".into()], move |frames, mut shape| {
        let Some([[x, y, _, height]]) = frames else { return shape };
        for row in 1..(height / LINE).round() as usize {
            let middle = y + (row as f32 + 0.5) * LINE;
            shape = shape.rect([x - 9.0, middle - 3.0, 1.0, 4.0], ink).rect([x - 9.0, middle, 5.0, 1.0], ink);
        }
        shape
    });
    change(code, |code| code.child(marks));
}

/// Where `code`, as it's drawn, writes an operator of two characters or more (`->`, `!=`, `||`).
/// Rune wraps at a space before it cuts a word, but it also takes the break Unicode allows after a
/// hyphen, a bar or a bang, and the kit writes one of its own after a dot and a slash.
fn operators(code: &str) -> Vec<Range<usize>> {
    let mut runs = Vec::new();
    let mut run = 0..0;
    for (at, ch) in code.char_indices().chain([(code.len(), ' ')]) {
        if "-=!<>|&+*/%^~?:.".contains(ch) {
            run = if run.is_empty() { at } else { run.start }..at + 1;
        } else if ch != '\u{200b}' {
            if run.len() > 1 {
                runs.push(run);
            }
            run = 0..0;
        }
    }
    runs
}

/// The most the kit draws of a line, in bytes.
const SHOWN: usize = 4096;

/// Where `drawn`, an offset in what's drawn of `line`, is in the line itself, an edited one's
/// when `was` is the text it replaced. What isn't the line's is passed over: a tab's padding, the
/// breaks a long chain may take, and the struck words. Past what the kit draws of a very long
/// line is the end of it.
pub(super) fn offset(line: &str, was: Option<&str>, drawn: usize) -> usize {
    let edit = was.and_then(|was| Some((was, styler::edit(was, line)?)));
    let struck = edit.map(|(was, edit)| edit.struck(was).into_iter().zip(edit.cuts).map(|(word, (cut, _))| (cut, word.len())).collect::<Vec<_>>());
    let mut struck = struck.unwrap_or_default().into_iter().peekable();
    let (mut at, mut column) = (0, 0);
    let mut chars = line.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        while let Some((_, len)) = struck.next_if(|&(cut, _)| cut <= i) {
            at += len;
        }
        if drawn <= at {
            return i;
        }
        at += ch.len_utf8();
        if at > SHOWN {
            break;
        }
        column += 1;
        if ch == '\t' {
            let pad = 3 - (column - 1) % 4;
            at += pad;
            column += pad;
        } else if matches!(ch, '.' | '(' | '[' | '/') && chars.peek().is_some_and(|(_, next)| !next.is_whitespace()) {
            at += '\u{200b}'.len_utf8();
        }
    }
    line.len()
}

fn has(el: &mut El, key: &str) -> bool {
    part(el, &[key]).is_some()
}

pub(super) fn part<'a>(el: &'a mut El, keys: &[&str]) -> Option<&'a mut El> {
    let Some((key, keys)) = keys.split_first() else { return Some(el) };
    el.expand_memo();
    part(el.children.iter_mut().find(|child| child.key_ref() == Some(key))?, keys)
}

pub(super) fn change(el: &mut El, with: impl FnOnce(El) -> El) {
    *el = with(std::mem::replace(el, rune::el()));
}

fn sign(line: &mut El, number: &[&str], sign: &'static str, ink: Color) {
    if let Some(number) = part(line, number) {
        let mark = text(sign).font(code_font()).color(ink).single_line().pin(None, Some(0.0), Some(-SIGN_REACH), None);
        change(number, |number| number.child(mark));
    }
}

fn merge(p: &Pal, line: &mut El, old: &DiffLine, new: &DiffLine, found: &[TextHighlight]) {
    let paper = Color { a: 1.0, ..p.paper };
    let tint = flat(p.merged_line(), paper);
    let tinted = |el: &mut El| {
        if el.vis.fill == paper {
            el.vis.fill = tint;
        } else if el.vis.fill == rune_kit::over(p.hover, paper) {
            el.vis.fill = rune_kit::over(p.hover, tint);
        }
    };
    tinted(line);
    part(line, &["gutter"]).map(tinted);
    if let Some(code) = part(line, &["code", "text"]) {
        change(code, |code| words(p, tint, code, &old.text, &new.text, found));
    }
    let number = new.new_number.unwrap_or_default();
    change(line, |line| line.label(format!("changed line {number}: {}, was: {}", new.text, old.text)));
}

/// The kit's `code` of `new`, with the words it replaced struck before what replaced them.
///
/// The kit draws more than the line has: a tab's four columns, and a zero-width space where a
/// long chain may break. It lists what it put in as `uncopied`, which is how an offset in the
/// line is found in what's drawn.
fn words(p: &Pal, tint: Color, mut code: El, old: &str, new: &str, found: &[TextHighlight]) -> El {
    let Some(edit) = styler::edit(old, new) else { return code };
    let Some(spec) = code.text.as_deref_mut() else { return code };
    let pads: Vec<Range<usize>> = spec.cold.uncopied.iter().map(|&(start, end)| start as usize..end as usize).collect();
    let drawn = |at: usize| pads.iter().fold(at, |at, pad| if pad.start <= at { at + pad.len() } else { at });
    let gone: Vec<(usize, String)> = edit.struck(old).into_iter().zip(&edit.cuts).map(|(word, &(at, _))| (drawn(at), word)).collect();
    let before = |within: &dyn Fn(usize) -> bool| gone.iter().filter(|(cut, _)| within(*cut)).map(|(_, word)| word.len()).sum::<usize>();
    let start = |at: usize| at + before(&|cut| cut <= at);
    let end = |at: usize| at + before(&|cut| cut < at);
    let pieces = |range: Range<usize>| {
        let mut from = range.start;
        let mut pieces = Vec::new();
        for cut in gone.iter().map(|&(cut, _)| cut).filter(|cut| (range.start + 1..range.end).contains(cut)).chain([range.end]) {
            if from < cut {
                pieces.push(start(from)..end(cut));
                from = cut;
            }
        }
        pieces
    };

    let mut shown = String::with_capacity(spec.content.len() + old.len());
    let mut struck = Vec::new();
    let mut from = 0;
    for (cut, word) in &gone {
        shown.push_str(&spec.content[from..*cut]);
        struck.push(shown.len()..shown.len() + word.len());
        shown.push_str(word);
        from = *cut;
    }
    shown.push_str(&spec.content[from..]);

    let marks: Vec<Range<usize>> = edit.inserted.iter().map(|r| start(drawn(r.start))..end(drawn(r.end))).collect();
    let legible = |ink: Color, word: Color| rune_kit::legible_on_all(ink, &[flat(word.alpha(WORD_WASH), tint)], 4.5);
    let mut spans = Vec::new();
    for span in spec.spans.iter() {
        for r in pieces(span.start as usize..span.end as usize) {
            let mut piece = Span { start: r.start as u32, end: r.end as u32, ..span.clone() };
            if marks.iter().any(|m| m.start < r.end && r.start < m.end) {
                piece.color = piece.color.map(|ink| legible(ink, p.added_word));
            }
            spans.push(piece);
        }
    }
    spans.extend(marks.into_iter().map(|r| Span::new(r.start, r.end).bg(p.added_word.alpha(WORD_WASH), 0.0)));
    let red = legible(p.red, p.removed_word);
    spans.extend(struck.iter().map(|r| Span::new(r.start, r.end).color(red).bg(p.removed_word.alpha(WORD_WASH), 0.0)));

    let kept = std::mem::take(&mut spec.cold.highlights);
    let mut highlights: Vec<TextHighlight> = kept.iter().flat_map(|h| pieces(h.range()).into_iter().map(|r| h.clone().with_range(r))).collect();
    let mut at = 0;
    for word in &struck {
        let here = found.iter().filter(|h| h.range().start >= at && h.range().end <= at + word.len());
        highlights.extend(here.map(|h| h.clone().with_range(h.range().start - at + word.start..h.range().end - at + word.start)));
        at += word.len() + find::BETWEEN.len();
    }

    spec.cold.uncopied.clear();
    spec.content = shown.into();
    spec.spans = spans.into();
    spec.clear_shape();
    let code = code.text_highlights(highlights).strikes(struck.iter().map(|r| (r.start, r.end, Some(p.red))));
    let code = pads.into_iter().map(|pad| start(pad.start)..end(pad.end)).fold(code, El::uncopied);
    struck.into_iter().fold(code, |code, r| code.uncopied(r.clone()).a11y_exclude(r))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use rune::{Key, KeyEvent, Mods, Runtime};
    use rune_kit::diff::Expand;

    use super::super::diff_view::tests::*;
    use super::super::{Tab, find, hunks};
    use super::*;
    use crate::app::{App, DraftKey};
    use crate::data::diff::DiffMode;
    use crate::data::prefs;
    use crate::data::store::Loadable;

    fn laid_out(rt: &mut Runtime<App>, mode: DiffMode) {
        rt.update(move |_, _| prefs::update(|p| p.diff_mode = mode));
        frames(rt);
    }

    /// The request's changes as one file, `a.rs`.
    fn showing(diff: &str, mode: DiffMode) -> Runtime<App> {
        let mut rt = window(crate::scene_changes);
        let (id, mut file) = (id(&rt), files(&rt)[0].clone());
        file.diff = diff.into();
        let file = file.prepared();
        rt.update(move |s, _| {
            s.store.diffs.insert(id, Loadable::Loaded(Arc::new(vec![file])));
        });
        laid_out(&mut rt, mode);
        rt
    }

    /// Every line of code on screen as it's drawn, top to bottom, without the breaks a long one
    /// may take, and the sign beside it.
    fn code(rt: &Runtime<App>) -> Vec<(String, String)> {
        let all = rt.elements();
        let of = |key: &str| all.iter().filter(move |e| e.path.contains("/diff/") && e.path.ends_with(key)).collect::<Vec<_>>();
        let signs: Vec<_> = all.iter().filter(|e| matches!(e.text.as_deref(), Some("+" | "−" | "~")) && e.path.contains("/rows/df")).collect();
        let mut lines: Vec<_> = of("/code/text")
            .into_iter()
            .map(|line| {
                let beside = signs.iter().filter(|sign| (sign.rect[1] - line.rect[1]).abs() < 2.0 && sign.rect[0] < line.rect[0]);
                let sign = beside.max_by(|a, b| a.rect[0].total_cmp(&b.rect[0])).filter(|sign| line.rect[0] - sign.rect[0] < 20.0);
                (line.rect, sign.and_then(|s| s.text.as_deref()).unwrap_or(" ").to_string(), line.text.as_deref().unwrap_or("").replace('\u{200b}', ""))
            })
            .collect();
        lines.sort_by(|(a, ..), (b, ..)| (a[1], a[0]).partial_cmp(&(b[1], b[0])).unwrap());
        lines.into_iter().map(|(_, sign, text)| (sign, text)).collect()
    }

    fn drawn(rows: &[(&str, &str)]) -> Vec<(String, String)> {
        rows.iter().map(|(sign, text)| (sign.to_string(), text.to_string())).collect()
    }

    fn copy_all(rt: &mut Runtime<App>, on: &str) -> String {
        let line = text_at(rt, on).expect("a line of code");
        rt.pointer_move(line[0] + 2.0, line[1] + 8.0);
        rt.pointer_down(line[0] + 2.0, line[1] + 8.0);
        rt.pointer_up(line[0] + 2.0, line[1] + 8.0);
        rt.frame(1.0 / 60.0);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        for c in ['a', 'c'] {
            rt.key(KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ..Default::default() } });
            rt.frame(1.0 / 60.0);
        }
        clipboard.text().expect("copying wrote the clipboard").to_string()
    }

    #[test]
    fn an_operator_is_one_word_through_the_breaks_the_kit_writes() {
        let line = "    pub async fn run(&mut self, out: &mut Writer) -> Result<()> {";
        let arrow = line.find("->").unwrap();
        assert_eq!(operators(line), [arrow..arrow + 2], "a lone & or < is nothing to keep together");
        assert_eq!(operators("for i in 0.\u{200b}.\u{200b}=n"), [10..19]);
        assert!(operators("self.\u{200b}rows(\u{200b}.\u{200b}5)").is_empty());
    }

    const EDITS: &str = "@@ -1,5 +1,5 @@\n fn start() {\n-\tlet total = store.price(&count);\n+\tlet total = store.price(&quantity).unwrap();\n-    return x;\n-abc\n+  return x;\n+xyz completely different\n }\n";

    #[test]
    fn a_changed_line_has_its_sign_in_every_layout() {
        let _serial = crate::test_support::serial();
        let old = "\t   let total = store.price(&count);";
        let new = "\t   let total = store.price(&quantity).unwrap();";
        let mut rt = showing(EDITS, DiffMode::Unified);
        let unified = [
            (" ", "fn start() {"),
            ("−", old),
            ("−", "    return x;"),
            ("−", "abc"),
            ("+", new),
            ("+", "  return x;"),
            ("+", "xyz completely different"),
            (" ", "}"),
        ];
        assert_eq!(code(&rt), drawn(&unified));
        laid_out(&mut rt, DiffMode::Split);
        let split = [
            (" ", "fn start() {"),
            (" ", "fn start() {"),
            ("−", old),
            ("+", new),
            ("−", "    return x;"),
            ("+", "  return x;"),
            ("−", "abc"),
            ("+", "xyz completely different"),
            (" ", "}"),
            (" ", "}"),
        ];
        assert_eq!(code(&rt), drawn(&split));
        laid_out(&mut rt, DiffMode::Inline);
        let inline = [
            (" ", "fn start() {"),
            ("~", "\t   let total = store.price(&countquantity).unwrap();"),
            ("~", "  return x;"),
            ("−", "abc"),
            ("+", "xyz completely different"),
            (" ", "}"),
        ];
        assert_eq!(code(&rt), drawn(&inline));
    }

    #[test]
    fn a_copy_has_neither_signs_nor_struck_words() {
        let _serial = crate::test_support::serial();
        let edited = "\tlet total = store.price(&quantity).unwrap();\n  return x;\n";
        let unified = format!("\tlet total = store.price(&count);\n    return x;\nabc\n{edited}");
        for (mode, lines) in [(DiffMode::Unified, unified), (DiffMode::Inline, format!("{edited}abc\n"))] {
            let copied = copy_all(&mut showing(EDITS, mode), "fn start()");
            assert_eq!(copied, format!("fn start() {{\n{lines}xyz completely different\n}}"), "{mode:?}");
        }
    }

    #[test]
    fn a_screen_reader_hears_what_became_of_a_line_and_not_its_sign() {
        let _serial = crate::test_support::serial();
        let rt = showing(EDITS, DiffMode::Inline);
        let labels: Vec<String> = rt.elements().into_iter().filter(|e| e.role == "listitem").filter_map(|e| e.label).map(|l| l.to_string()).collect();
        for says in [
            "changed line 3:   return x;, was:     return x;",
            "removed line 4: abc",
            "added line 4: xyz completely different",
            "unchanged line 1: fn start() {",
        ] {
            assert!(labels.iter().any(|l| l == says), "{says:?} in {labels:?}");
        }
        let tree = rt.a11y_json();
        assert!(tree.contains("abc") && !["\"~\"", "\"+\"", "\"−\"", "countquantity"].iter().any(|drawn| tree.contains(drawn)), "{tree}");
    }

    const MERGED: &str = "    cursor: Option<RowId>Cursor,";

    #[test]
    fn a_comment_on_an_edited_line_is_on_the_new_one() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_diff_inline);
        press_plus(&mut rt, MERGED, false);
        let file = &files(&rt)[0];
        let new = file.lines.iter().position(|l| l.text == "    cursor: Cursor,").unwrap();
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(id(&rt), file.id(), new)));
        assert!(notes(&rt).contains(&(0, Side::New, 15, "c".into())));
    }

    #[test]
    fn threads_of_either_line_hang_under_the_edited_one() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_diff_inline);
        let on = id(&rt);
        rt.update(move |s, _| {
            let mut threads = s.store.discussions.get(&on).and_then(Loadable::value).map(|t| t.as_ref().clone()).unwrap();
            for (name, old, new) in [("was", Some(15), None), ("now", None, Some(15))] {
                let mut thread = threads[0].clone();
                thread.id = name.into();
                thread.notes.truncate(1);
                thread.notes[0].id = if old.is_some() { 9_001 } else { 9_002 };
                let position = thread.notes[0].position.as_mut().unwrap();
                (position.old_line, position.new_line) = (old, new);
                threads.push(thread);
            }
            s.store.discussions.insert(on, Loadable::Loaded(Rc::new(threads)));
        });
        frames(&mut rt);
        let row_of = |thread: &str| {
            let card = rt.elements().into_iter().find(|e| e.path.contains(&format!("/a.t{thread}/"))).unwrap_or_else(|| panic!("{thread} is drawn"));
            card.path.split("/notes/").next().unwrap().to_string()
        };
        let line = rt.elements().into_iter().find(|e| e.text.as_deref() == Some(MERGED)).expect("the edited line").path;
        assert_eq!(row_of("was"), row_of("now"));
        assert!(line.starts_with(&row_of("was")), "{line} {}", row_of("was"));
        assert_eq!(code(&rt).iter().find(|(_, text)| text == MERGED).map(|(sign, _)| sign.as_str()), Some("~"), "its sign shows on a thread's tint");
    }

    #[test]
    fn changing_the_layout_keeps_the_place_the_box_and_an_opened_fold() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_diff_context);
        let (id, file) = (id(&rt), files(&rt)[0].clone());
        let old = file.lines.iter().position(|l| l.old_number == Some(15) && l.new_number.is_none()).unwrap();
        let key = DraftKey::Line(id.clone(), file.id(), old);
        rt.update({
            let key = key.clone();
            move |s, tx| {
                s.draft_mut(&key).text = "Why drop the option?".into();
                s.line_comment = Some(key);
                super::super::diff_view::reveal_context(s, tx, &id, 0, &[(0, Expand::All)]);
                super::super::diff_view::to_line(s, tx, &id, 0, old);
            }
        });
        frames(&mut rt);
        let place = |rt: &Runtime<App>| {
            let rows = diff(rt).visible_rows();
            rows.filter_map(|r| diff(rt).row_meta(r)).find(|m| m.kind == DiffRowKind::Line).and_then(|m| m.new_line).unwrap()
        };
        let was = place(&rt);
        for mode in [DiffMode::Inline, DiffMode::Split, DiffMode::Inline, DiffMode::Unified] {
            laid_out(&mut rt, mode);
            assert!(place(&rt).abs_diff(was) <= 3, "{mode:?}: {} was {was}", place(&rt));
            assert_eq!(diff(&rt).hidden(0, 0), Some(0), "{mode:?}");
            assert_eq!(rt.state.line_comment, Some(key.clone()), "{mode:?}");
            assert!(notes(&rt).contains(&(0, Side::Old, 15, "c".into())), "{mode:?}");
            assert!(rt.elements().iter().any(|e| e.path.contains("/a.c/") && e.text.as_deref() == Some("Why drop the option?")), "{mode:?}");
        }
    }

    #[test]
    fn opened_lines_have_the_numbers_the_unified_layout_gives_them() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_diff_context);
        let id = id(&rt);
        let opened = |rt: &mut Runtime<App>| {
            let gaps = diff(rt).files()[0].hunks.len();
            let id = id.clone();
            rt.update(move |s, tx| {
                let gaps: Vec<_> = (0..=gaps).map(|gap| (gap, Expand::All)).collect();
                super::super::diff_view::reveal_context(s, tx, &id, 0, &gaps);
            });
            frames(rt);
            let st = diff(rt);
            let lines = (0..st.row_count()).filter_map(|r| st.row_meta(r)).filter(|m| m.file == 0);
            lines.filter_map(|m| Some((m.old_line?, m.new_line?, st.line_text(0, LineRef::new(Side::New, m.new_line?))?.to_string()))).collect::<Vec<_>>()
        };
        let unified = opened(&mut rt);
        laid_out(&mut rt, DiffMode::Inline);
        let inline = opened(&mut rt);
        let source: Vec<&str> = crate::fixtures::JOB_RS.lines().collect();
        assert!(unified.iter().all(|line| inline.contains(line)));
        assert!(inline.iter().all(|(_, new, text)| source[*new as usize - 1] == text));
        assert!(inline.len() > unified.len(), "the edited lines have both numbers too");
    }

    #[test]
    fn the_keys_for_hunks_and_threads_stop_where_they_do_in_unified() {
        let _serial = crate::test_support::serial();
        let went = |mode: DiffMode| {
            let mut rt = window(crate::scene_changes);
            laid_out(&mut rt, mode);
            let mut stops = Vec::new();
            for key in ["l", "l", "h", "n", "n", "n", "p"] {
                letter(&mut rt, key);
                let thread = rt.state.spies[&id(&rt)].thread.iter().flatten().next().map(|on| on.what.clone());
                stops.push((key, hunks::current(&rt.state).ok(), thread));
            }
            assert!(stops.iter().any(|(_, hunk, _)| hunk.is_some()) && stops.iter().any(|(.., thread)| thread.is_some()), "{stops:?}");
            stops
        };
        assert_eq!(went(DiffMode::Inline), went(DiffMode::Unified));
    }

    #[test]
    fn find_reads_the_new_text_past_struck_words_and_the_struck_words_apart() {
        let _serial = crate::test_support::serial();
        let mut rt = showing(EDITS, DiffMode::Inline);
        for (query, status) in [("price(&quantity)", "1 of 1"), ("countquantity", "No matches"), ("count", "1 of 1"), ("return x", "1 of 1")] {
            rt.update(move |s, _| find::scene(s, Tab::Changes, query, 0));
            frames(&mut rt);
            let said = rt.elements().into_iter().find(|e| e.role == "status" && e.path.contains("find-bar")).and_then(|e| e.label);
            assert_eq!(said.as_deref(), Some(status), "{query}");
        }
    }

    /// The parts of an edited line a find of `new` and of the struck words paints.
    fn painted(old: &str, new: &str, on_new: Range<usize>, on_struck: Option<Range<usize>>) -> (String, Vec<String>) {
        let p = Pal::new(true);
        let mark = |r: Range<usize>| TextHighlight::new(r, p.amber);
        let kit = rune::rich(new.to_string(), vec![]).text_highlights([mark(on_new)]);
        let found: Vec<_> = on_struck.map(mark).into_iter().collect();
        let drawn = words(&p, p.paper, kit, old, new, &found);
        let spec = drawn.text.as_ref().unwrap();
        (spec.content.to_string(), spec.cold.highlights.iter().map(|h| spec.content[h.range()].to_string()).collect())
    }

    #[test]
    fn a_match_is_painted_around_the_struck_words_and_in_them() {
        let (old, new) = ("price(count, tax)", "price(quantity, tax)");
        assert_eq!(painted(old, new, 5..14, Some(1..3)), ("price(countquantity, tax)".into(), vec!["(".into(), "quantity".into(), "ou".into()]));
        let (old, new) = ("é = sum(a) + 1", "é = sum(b) + 2");
        assert_eq!(painted(old, new, 0..new.len(), Some(2..3)), ("é = sum(ab) + 12".into(), ["é = sum(", "b) + ", "2", "1"].map(String::from).into()));
    }
}
