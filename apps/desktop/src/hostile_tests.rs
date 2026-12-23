//! Anyone who can comment on a request chooses what Mrow reads: a forge takes up to a megabyte of
//! it.

use crate::app::App;
use crate::data::ask::{EntryKind, Phase};
use crate::data::{markup, prefs};
use crate::test_support::serial;
use crate::ui::markdown;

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

    // A description, and an answer of Ask's beside it, on a test's stack: a quarter of the app's.
    crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
    prefs::set_ephemeral(Some(Default::default()));
    let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
    rt.update(move |s: &mut App, _| {
        crate::scene_ask(s);
        let id = s.store.selected_id.clone().unwrap();
        s.ask.insert_fixture(&id, None, vec![(EntryKind::Answer, &source, 1.0)], Phase::Idle);
        for item in s.store.accounts.values_mut().flat_map(|account| &mut account.open).filter(|item| item.id == id) {
            item.description = source.clone();
        }
    });
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    // A section's own element is keyed by the document's key and one `#0` or `#1` for each it's in.
    let sections = |of: &str| {
        let depth = |key: &str| key.strip_prefix(of).map_or(0, |inside| inside.matches('#').count());
        rt.elements().iter().filter_map(|e| e.key.as_deref().map(depth)).max()
    };
    let id = rt.state.store.selected_id.clone().unwrap();
    assert_eq!((sections(&format!("details-ask-{id}")), sections(&format!("details-{id}"))), (Some(markup::NESTED), Some(markup::NESTED)));
}
