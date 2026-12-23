//! Experimental: spelling checked where words for people are written (Settings → Experimental →
//! Check spelling in comments): a comment or a reply, a comment an agent drafted for me to post,
//! a review's summary, and a request's title and description. The question box in Ask isn't one
//! of them: what's asked of an agent is mostly names and paths. The setting's description lists
//! the same places; a field that starts or stops being checked changes it too. Rune marks the misspelled words with
//! the platform's checker and offers its suggestions in the field's menu; what's here says which
//! parts of a draft aren't prose, so code isn't marked as misspelled.
//!
//! On Linux the checker reads the system's Hunspell dictionaries. With none installed nothing is
//! marked, and nothing else changes.

use std::collections::HashMap;
use std::ops::Range;

use rune::El;

use crate::data::prefs;

/// Whether the experiment is on.
pub fn on() -> bool {
    prefs::read(|p| p.experimental_spellcheck)
}

/// `field` (a kit text field, with whatever frame it was given) over a draft of `text`, its
/// spelling checked when the experiment is on. Off, it's handed back as it came.
pub fn checked(field: El, text: &str) -> El {
    if !on() {
        return field;
    }
    let skip = not_prose(text);
    editor(field, &|e| e.spellcheck(true).spellcheck_skip(skip.iter().cloned()))
}

/// Applies `f` to `e` and everything in it. The kit's fields pass `El::spellcheck` on to the
/// editor they wrap but not `El::spellcheck_skip`, and both do nothing on an element that isn't
/// an editor, so every element of the field is offered them and the editor takes them.
fn editor(mut e: El, f: &dyn Fn(El) -> El) -> El {
    e.children = std::mem::take(&mut e.children).into_iter().map(|child| editor(child, f)).collect();
    f(e)
}

/// The byte ranges of a Markdown draft that aren't written in a language: fenced code blocks,
/// code spans, addresses, link targets, mentions and HTML tags. One pass over the text, a line at
/// a time, so a code span counts only when it closes on the line it opens on.
pub fn not_prose(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    // The fence being read: its character, its length and where its opening line starts.
    let mut fence: Option<(u8, usize, usize)> = None;
    let mut at = 0;
    while at < text.len() {
        let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
        let line = &text[at..end];
        match fence {
            Some((mark, len, start)) => {
                if closes(line, mark, len) {
                    out.push(start..end);
                    fence = None;
                }
            }
            None => match opens(line) {
                Some((mark, len)) => fence = Some((mark, len, at)),
                None => within(line, at, &mut out),
            },
        }
        at = end + 1;
    }
    // A fence still being typed runs to the end of the draft, as Markdown reads it.
    if let Some((_, _, start)) = fence {
        out.push(start..text.len());
    }
    out
}

/// A line's text after the up to three spaces a fence may be indented by, and its run of `mark`.
fn fence_run(line: &str) -> Option<(u8, usize, &str)> {
    let indent = line.bytes().take_while(|b| *b == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let mark = *rest.as_bytes().first().filter(|b| matches!(b, b'`' | b'~'))?;
    let len = rest.bytes().take_while(|b| *b == mark).count();
    (len >= 3).then(|| (mark, len, &rest[len..]))
}

/// The fence `line` opens, if it opens one.
fn opens(line: &str) -> Option<(u8, usize)> {
    let (mark, len, info) = fence_run(line)?;
    // Backticks after a backtick fence make it a code span on one line, not a block.
    (mark != b'`' || !info.contains('`')).then_some((mark, len))
}

/// Whether `line` closes a fence of `len` `mark`s.
fn closes(line: &str, mark: u8, len: usize) -> bool {
    fence_run(line).is_some_and(|(m, n, rest)| m == mark && n >= len && rest.trim().is_empty())
}

/// What isn't prose within a line that starts at `base` in the draft.
fn within(line: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let bytes = line.as_bytes();
    // Where the last range left out of this line ends: an address's scheme is found from its
    // colon, looking back, and mustn't reach into what came before it.
    let mut done = 0;
    // Where the last of each thing that closes another is. Past it nothing more closes, and a long
    // line isn't read to its end again to say so.
    let last = |close: u8| bytes.iter().rposition(|b| *b == close).unwrap_or(0);
    let (last_paren, last_angle, last_runs) = (last(b')'), last(b'>'), last_runs(bytes));
    let mut i = 0;
    while i < bytes.len() {
        let found = match bytes[i] {
            b'`' if last_runs.get(&ticks(bytes, i)).is_some_and(|last| *last > i) => code_span(bytes, i).map(|to| (i, to)),
            b':' => address(bytes, i),
            b'@' => mention(bytes, i).map(|to| (i, to)),
            b']' if i < last_paren => link_target(bytes, i).map(|to| (i, to)),
            b'<' if i < last_angle => tag(bytes, i).map(|to| (i, to)),
            _ => None,
        };
        match found {
            Some((from, to)) => {
                out.push(base + from.max(done)..base + to);
                done = to;
                i = to;
            }
            // A run of backticks that closes nowhere is text; step over all of it at once.
            None if bytes[i] == b'`' => i += ticks(bytes, i),
            None => i += 1,
        }
    }
}

/// How many backticks there are in a row from `i`.
fn ticks(bytes: &[u8], i: usize) -> usize {
    bytes[i..].iter().take_while(|b| **b == b'`').count()
}

/// Where the last run of backticks of each length starts.
fn last_runs(bytes: &[u8]) -> HashMap<usize, usize> {
    let mut runs = HashMap::new();
    let mut i = 0;
    while i < bytes.len() {
        let run = ticks(bytes, i);
        if run > 0 {
            runs.insert(run, i);
        }
        i += run.max(1);
    }
    runs
}

/// The end of the code span opening at `i`: its run of backticks, then the next run as long.
fn code_span(bytes: &[u8], i: usize) -> Option<usize> {
    let open = ticks(bytes, i);
    let mut j = i + open;
    while j < bytes.len() {
        if bytes[j] == b'`' {
            let run = ticks(bytes, j);
            if run == open {
                return Some(j + run);
            }
            j += run;
        } else {
            j += 1;
        }
    }
    None
}

/// An address with its colon at `i` (`https://…`): where its scheme starts and where it ends.
fn address(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if !bytes[i..].starts_with(b"://") {
        return None;
    }
    let from = i - bytes[..i].iter().rev().take_while(|b| b.is_ascii_alphabetic()).count();
    if from == i {
        return None;
    }
    let rest = &bytes[i + 3..];
    let len = rest.iter().take_while(|b| !b.is_ascii_whitespace() && !matches!(b, b'<' | b'>' | b')' | b'"')).count();
    (len > 0).then_some((from, i + 3 + len))
}

/// The end of the `@name` at `i`, when the `@` starts a word.
fn mention(bytes: &[u8], i: usize) -> Option<usize> {
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
        return None;
    }
    let len = bytes[i + 1..].iter().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')).count();
    (len > 0).then_some(i + 1 + len)
}

/// The end of the `(target)` after the `]` at `i`.
fn link_target(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i + 1) != Some(&b'(') {
        return None;
    }
    let close = bytes[i + 2..].iter().position(|b| *b == b')')?;
    Some(i + 2 + close + 1)
}

/// The end of the HTML tag opening at `i`.
fn tag(bytes: &[u8], i: usize) -> Option<usize> {
    let name = if bytes.get(i + 1) == Some(&b'/') { i + 2 } else { i + 1 };
    if !bytes.get(name).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let close = bytes[name..].iter().position(|b| *b == b'>')?;
    Some(name + close + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `not_prose` leaves out of `text`, as the text it is.
    fn skipped(text: &str) -> Vec<&str> {
        let ranges = not_prose(text);
        for pair in ranges.windows(2) {
            assert!(pair[0].end <= pair[1].start, "in order and apart: {ranges:?}");
        }
        ranges.into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn every_element_of_a_field_is_offered_what_only_its_editor_takes() {
        use rune::{col, el, row};
        let seen = std::cell::Cell::new(0);
        let field = col().child(row().child(el()).child(el().child(el()))).child(el());
        let field = editor(field, &|e| {
            seen.set(seen.get() + 1);
            e
        });
        assert_eq!(seen.get(), 6, "the field, and all five elements in it");
        assert_eq!((field.children.len(), field.children[0].children.len()), (2, 2), "left as they were built");
    }

    /// The window as `main` builds it on `scene`, drawn for half a second.
    fn drawn(scene: fn(&mut crate::app::App), spelling: bool) -> rune::Runtime<crate::app::App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(Default::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(move |s, _| {
            scene(s);
            prefs::update(|p| p.experimental_spellcheck = spelling);
        });
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    #[test]
    fn the_boxes_draw_the_same_with_spelling_checked_or_not() {
        let _serial = crate::test_support::serial();
        // Whatever dictionaries this machine has, checking never moves or resizes a box: the
        // marks are drawn under the words, and the experiment adds nothing else.
        let scenes: [(fn(&mut crate::app::App), &[&str]); 3] = [
            (crate::scene_composer_spellcheck, &["post", "hold", "cancel"]),
            (crate::scene_submit_review, &["review-summary", "verdict-COMMENT"]),
            (crate::scene_edit_request, &["edit-title", "edit-description", "save-edit"]),
        ];
        for (scene, keys) in scenes {
            let plain = drawn(scene, false);
            let checking = drawn(scene, true);
            assert!(on(), "the experiment is on for the second drawing");
            for key in keys {
                let at = plain.find(key);
                assert!(at.is_some(), "{key} is on screen");
                assert_eq!(at, checking.find(key), "{key}");
            }
        }
    }

    #[test]
    fn code_spans_are_left_out_and_the_words_around_them_stay() {
        assert_eq!(skipped("Rename `fetch_rowz` to `fetch_rows`, pleese."), vec!["`fetch_rowz`", "`fetch_rows`"]);
        assert_eq!(skipped("Two ticks: ``a `tick` inside`` and on."), vec!["``a `tick` inside``"]);
        assert_eq!(skipped("No code here, just a speling mistake."), Vec::<&str>::new());
    }

    #[test]
    fn a_backtick_that_never_closes_is_text() {
        assert_eq!(skipped("It's `unclosed and so on"), Vec::<&str>::new());
        assert_eq!(skipped("```` four then `one` after"), vec!["`one`"]);
        // A span closes on its own line: the next line's backtick opens another.
        assert_eq!(skipped("open `here\nand `there` closed"), vec!["`there`"]);
    }

    #[test]
    fn fenced_blocks_are_left_out_whole() {
        let text = "Before.\n\n```rust\nlet rowz = fetch();\n```\n\nAfter `x`.";
        assert_eq!(skipped(text), vec!["```rust\nlet rowz = fetch();\n```", "`x`"]);
        let tildes = "~~~\ncode with ``` inside\n~~~\ndone";
        assert_eq!(skipped(tildes), vec!["~~~\ncode with ``` inside\n~~~"]);
        // A longer fence holds a shorter one, and closes only on one as long.
        let nested = "````md\n```\ninner\n```\n````\ntail";
        assert_eq!(skipped(nested), vec!["````md\n```\ninner\n```\n````"]);
    }

    #[test]
    fn a_fence_still_being_typed_runs_to_the_end() {
        assert_eq!(skipped("Try:\n```suggestion\nlet rows = fetch();"), vec!["```suggestion\nlet rows = fetch();"]);
        assert_eq!(skipped("```"), vec!["```"]);
    }

    #[test]
    fn a_fence_needs_three_marks_at_the_start_of_its_line() {
        assert_eq!(skipped("``\nnot a fence\n``"), Vec::<&str>::new());
        assert_eq!(skipped("     ```\nindented too far to be one"), Vec::<&str>::new());
        assert_eq!(skipped("   ```\nthree spaces is fine\n   ```"), vec!["   ```\nthree spaces is fine\n   ```"]);
        assert_eq!(skipped("```one``` line"), vec!["```one```"], "a code span, not a block");
    }

    #[test]
    fn addresses_link_targets_mentions_and_tags_are_left_out() {
        assert_eq!(
            skipped("See https://gitlab.example.com/team/ledger/-/merge_requests/214 for more."),
            vec!["https://gitlab.example.com/team/ledger/-/merge_requests/214"]
        );
        assert_eq!(skipped("As [the docs](/docs/exprots.md) say"), vec!["](/docs/exprots.md)"]);
        assert_eq!(skipped("cc @maya.lind and @tomas-v, thanks"), vec!["@maya.lind", "@tomas-v"]);
        assert_eq!(skipped("mail robin@example.com about it"), Vec::<&str>::new(), "an address isn't a mention");
        assert_eq!(skipped("<details><summary>Mor</summary>\n\ntext\n\n</details>"), vec!["<details>", "<summary>", "</summary>", "</details>"]);
        assert_eq!(skipped("a < b and b > c, 3 : 4"), Vec::<&str>::new());
        assert_eq!(skipped("![shot](/uploads/5f2c9a/dashbord.png){width=300}"), vec!["](/uploads/5f2c9a/dashbord.png)"]);
    }

    #[test]
    fn ranges_fall_on_characters_whatever_is_written() {
        let text = "Café `naïve_fn` — «voilà» https://example.com/é\n```\n日本語\n```\nñ @zoë";
        for range in not_prose(text) {
            assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end), "{range:?}");
        }
        assert_eq!(skipped(text), vec!["`naïve_fn`", "https://example.com/é", "```\n日本語\n```", "@zo"]);
        assert_eq!(not_prose(""), Vec::<Range<usize>>::new());
    }
}
