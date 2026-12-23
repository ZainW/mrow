//! Anyone who can comment on a request chooses what Mrow reads: a forge takes up to a megabyte of
//! it. Nothing they write may take longer than in proportion to its length.

use std::time::Duration;

use crate::app::App;
use crate::data::ask::{EntryKind, Phase, citations, context};
use crate::data::{markup, prefs, store::Loadable};
use crate::test_support::{serial, worked};
use crate::ui::{lightbox, markdown, spelling};

/// Text made to be slow to read, each `n` bytes long or a little less.
fn worst(n: usize) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // One thing over and over.
    #[rustfmt::skip]
    let pieces = [
        "[", "![", "]", "](", "[a](", "[a][", "[a]: b\n", "[a]:", "[a]: <", "[a]: b (", "[a]:\n> ", "[a](b)", "![a](b)", "![a](b){width=1}", "){", "*a_", "*", "_a ", "**a", "~~a", "> ", "- ", "- a\n", "1. ", "    ", "\t", "`", "`a``b", "```\n", "~~~\n",
        "<", "<a ", "<a", "<!--", "<!---->", "<details>", "</details>", "<details></details>", "<details><summary>a</summary></details>", "<summary>", "<img ", "<imgx ", "<img src=\"a\">", "<img src=\"a\" width=\"1\">", "<br>", " <br>", "<b>", "<b ", "<li>", "<a href=\"", "<a href=\"b\">c</a>",
        "&", "&amp;", "&#", "|a", "|-", "\\", "#", "# a\n", ":a", ":a:", "@a", "@", "!1", "#1 [a](b) ", "#1 `a` ", "://", "a://", "http://", "http://a.b ", "<br/>", "```1:1:a\n", "[a] ", "www.", "a@b.", "$$", "$a", "\n", "\r\n", "a\n=\n", "a", "a ", " ", "é", "😺", "\u{200d}", "\u{301}",
        "{", "\"", "/", " a\n", "(", ")", "```comment\n", "```comment a:1\n```\n",
    ];
    for p in pieces {
        out.push((format!("{p:?}"), p.repeat(n / p.len())));
    }
    // Opened many times, then closed as many times, or once at the very end.
    #[rustfmt::skip]
    let pairs = [
        ("[", "]"), ("[", "](a)"), ("(", ")"), ("*", "*"), ("`a", "`"), ("<b>", "</b>"), ("<b ", ">"), ("<!--", "-->"), ("<details>", "</details>"), ("<details ", ">"), ("<summary>", "</summary>"), ("<a ", "</a>"), ("<a >", "</a>"),
        ("<a href=\"b\">", "</a>"), ("<a href=\"b\"><i>", "</a>"), ("<img ", ">"), ("<img src=", "\">"), ("src=", "\">"), ("<imgx ", ">"), ("){a", "}"), ("){width=1", " a}"), ("](", ")"),
    ];
    for (a, b) in pairs {
        let m = n / (a.len() + b.len());
        out.push((format!("{a:?} closed by as many {b:?}"), format!("{}x{}", a.repeat(m), b.repeat(m))));
        out.push((format!("{a:?} closed by one {b:?}"), format!("{}x{b}", a.repeat(n / a.len()))));
    }
    #[rustfmt::skip]
    let framed = [
        ("", "<a ", "></a>"), ("", "<a ", "href=\"b\">c</a>"), ("", "<a ", "href=\"b\"><c></a>"), ("", "<a href=\"b\">", "    </a>"), ("|", "<br>", "|"), ("", "a<br>", ""), ("", " <br>", ""), ("", "<!<!---->--", "-->"), ("", "){width=1", "\u{a0}a}"), ("[a]: ", "b", "\n\n[a] [a] [a]"),
        ("<details>", "<details></details>", "</details>"), ("<details open><summary>", "<b>", "</summary></details>"),
    ];
    for (start, middle, end) in framed {
        out.push((format!("{start:?}, many {middle:?}, {end:?}"), format!("{start}{}{end}", middle.repeat(n / middle.len()))));
    }
    out.push(("a long line of spaces, then many <br>".into(), format!("{}{}", " ".repeat(n / 2), "<br>".repeat(n / 8))));
    out.push(("many links and a long run of spaces before their end".into(), format!("{}{}</a>", "<a href=\"b\">".repeat(n / 24), " ".repeat(n / 2))));
    // Runs of every length, which no other run closes.
    let mut runs = String::new();
    for k in 1.. {
        if runs.len() + k >= n {
            break;
        }
        runs += &"`".repeat(k);
        runs.push('a');
    }
    out.push(("runs of `".into(), runs));
    out.push(("a long table".into(), format!("|a|b|\n|-|-|\n{}", "|c|d|\n".repeat(n / 6))));
    out.push(("a table of <br>".into(), format!("|a|\n|-|\n|{}|", "<br>".repeat(n / 4))));
    out
}

/// What reads the text of a description, a comment, a draft or an answer, with a number made of it.
const READERS: [(&str, fn(&str) -> usize); 7] = [
    ("markup::parse", |s| markup::parse(s).len()),
    ("markup::strip_sizes", |s| markup::strip_sizes(s).0.len()),
    ("lightbox::extract", |s| lightbox::extract(&[("a".into(), s)], None).len()),
    ("find", |s| markdown::parts("a", s, Some("https://a.example/b")).iter().map(|part| part.find("c", Default::default()).len()).sum()),
    ("spelling::not_prose", |s| spelling::not_prose(s).len()),
    ("citations::expand", |s| citations::expand(s, None).len()),
    ("context::strip_comments", |s| context::strip_comments(s).len()),
];

/// How long `run` takes over the first of two texts, and over the second, a quarter as long, when
/// that's out of proportion. Four times the text takes four times as long, or sixteen when each
/// part of it is read again for every other. What's quick can't be told from noise, and what's
/// slow is run again until it isn't: something else can slow it down, and nothing speeds it up.
fn too_slow(run: impl Fn(&str), long: &str, short: &str) -> Option<(Duration, Duration)> {
    let cost = |text: &str| {
        let began = worked();
        run(text);
        worked() - began
    };
    let began = worked();
    let (mut whole, mut quarter) = (cost(long), Duration::MAX);
    for _ in 0..12 {
        if whole < Duration::from_millis(5) {
            return None;
        }
        quarter = quarter.min(cost(short));
        if whole < 8 * quarter {
            return None;
        }
        if worked() - began > Duration::from_secs(4) {
            break;
        }
        whole = whole.min(cost(long));
    }
    Some((whole, quarter))
}

#[test]
fn no_text_takes_longer_to_read_than_in_proportion_to_its_length() {
    const SIZE: usize = 32_000;
    let mut slow = Vec::new();
    for ((text, long), (_, short)) in worst(SIZE).into_iter().zip(worst(SIZE / 4)) {
        for (name, read) in READERS {
            let run = |text: &str| {
                std::hint::black_box(read(std::hint::black_box(text)));
            };
            if let Some((whole, quarter)) = too_slow(run, &long, &short) {
                slow.push(format!("{name} over {text}: {whole:?}, and {quarter:?} for a quarter of it"));
            }
        }
    }
    assert!(slow.is_empty(), "{} slow:\n{}", slow.len(), slow.join("\n"));
}

#[test]
fn a_paragraph_is_read_once_for_the_cards_of_all_the_requests_it_names() {
    let _serial = serial();
    crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
    prefs::set_ephemeral(Some(Default::default()));
    let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
    rt.update(|s: &mut App, _| {
        crate::scene_hover_reference(s);
        let base = s.store.selected().and_then(|item| item.project_url());
        let (p, forge) = (crate::ui::theme::Pal::new(true), s.store.forge);
        // rune-kit keeps what it made of a document it has drawn, so each time it's another's.
        let drawn = std::cell::Cell::new(0);
        let draw = |source: &str| {
            drawn.set(drawn.get() + 1);
            let doc = markdown::Doc {
                key: &format!("note-{}", drawn.get()),
                source,
                base: base.clone(),
                forge,
                size: 15.0,
                serif: true,
                streaming: false,
                in_thread: true,
                secondary: false,
            };
            std::hint::black_box(markdown::markdown(s, &p, &p.kit(), doc));
        };
        // Plain words between them: rune-kit's own time goes up faster than the references do.
        let paragraph = |requests: usize| format!("!240 {}", "word ".repeat(10)).repeat(requests);
        let slow = too_slow(draw, &paragraph(2_000), &paragraph(500));
        assert!(slow.is_none(), "a paragraph, and a quarter of it: {slow:?}");
    });
}

#[test]
fn sections_stop_nesting_before_they_overflow_the_stack() {
    let _serial = serial();
    let source = format!("{}{}deepest", "<details open><summary>more</summary>word ".repeat(1_000), "> ".repeat(1_000));
    let parts = markdown::parts("a", &source, None);
    let deepest = parts.iter().map(|part| part.inside.len()).max();
    assert_eq!(deepest, Some(markup::NESTED), "drawn, a few hundred overflow the stack");
    let words = |word: &str| parts.iter().map(|part| part.source.matches(word).count()).sum::<usize>();
    assert_eq!((words("more"), words("word"), words("deepest")), (1_000, 1_000, 1), "the words of the ones past that stay");
    assert!(!parts.iter().any(|part| part.source.contains("<details") || part.source.contains("summary>")), "and their tags don't");

    // Each place that draws one, on a test's stack, a quarter of the app's: a description with an
    // answer of Ask's beside it, then a comment with one Ask drafted.
    crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
    prefs::set_ephemeral(Some(Default::default()));
    let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
    let show = |rt: &mut rune::Runtime<App>, description: String, answer: String, comment: String| {
        rt.update(move |s: &mut App, _| {
            crate::scene_ask(s);
            let id = s.store.selected_id.clone().unwrap();
            s.ask.insert_fixture(&id, None, vec![(EntryKind::Answer, &answer, 1.0)], Phase::Idle);
            for item in s.store.accounts.values_mut().flat_map(|account| &mut account.open).filter(|item| item.id == id) {
                item.description = description.clone();
            }
            let mut threads = s.store.discussions[&id].value().unwrap().to_vec();
            for note in threads.iter_mut().flat_map(|thread| &mut thread.notes) {
                note.body = comment.clone();
            }
            s.store.discussions.insert(id, Loadable::Loaded(threads.into()));
        });
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
    };
    show(&mut rt, source.clone(), source.clone(), "A comment.".into());
    // A section's own element is keyed by the document's key and one `#0` or `#1` for each it's in.
    let sections = |rt: &rune::Runtime<App>, of: &str| {
        let depth = |key: &str| key.strip_prefix(of).map_or(0, |inside| inside.matches('#').count());
        rt.elements().iter().filter_map(|e| e.key.as_deref().map(depth)).max()
    };
    let id = rt.state.store.selected_id.clone().unwrap();
    assert_eq!((sections(&rt, &format!("details-ask-{id}")), sections(&rt, &format!("details-{id}"))), (Some(markup::NESTED), Some(markup::NESTED)));
    show(&mut rt, "A description.".into(), format!("```comment\n{source}\n```"), source);
    assert_eq!((sections(&rt, "details-proposal-"), sections(&rt, "details-note-")), (Some(markup::NESTED), Some(markup::NESTED)));
}
