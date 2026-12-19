//! A comment that was being written on a line the request no longer has as it was: the author
//! pushed, and the line changed or went. `data::drafts` keeps its words on no line rather than
//! guess at one (posted on the wrong line, it reads as a remark about code it was never about).
//! This is where the review says so: a row of the strip pinned under its bar, on every tab,
//! that says where the comment was and how it began, with Copy to take the words (to a comment
//! box on whichever line they belong on now) and Discard to let them go.
//!
//! Nothing here changes what was written, and nothing posts: both buttons are the person's own
//! press, each is a Tab stop, and a comment stays until one of them is pressed (or thirty days
//! pass, as for every draft).

use rune::{El, Tx, row};

use super::moved::{strip, strip_button, strip_words};
use super::outbox::excerpt;
use crate::app::App;
use crate::data::drafts::Unplaced;
use crate::data::models::MergeRequest;
use crate::ui::icons as I;
use crate::ui::theme::Pal;

/// The most rows shown at once: code keeps the first screen, and the next comment has its row
/// once one before it is dealt with.
const SHOWN: usize = 3;
/// The keys of each row, and of its Copy and its Discard.
const ROWS: [(&str, &str, &str); SHOWN] = [
    ("unplaced-draft-0", "unplaced-copy-0", "unplaced-discard-0"),
    ("unplaced-draft-1", "unplaced-copy-1", "unplaced-discard-1"),
    ("unplaced-draft-2", "unplaced-copy-2", "unplaced-discard-2"),
];

/// Where a comment was: "line 20 of src/a.rs".
fn place(draft: &Unplaced) -> String {
    format!("line {} of {}", draft.line, draft.path)
}

/// What a row says: where the comment was, that the line has changed, and how it began.
pub fn said(draft: &Unplaced) -> String {
    format!("A comment you were writing on {}, which has changed: “{}”", place(draft), excerpt(&draft.text))
}

/// A row for each comment of `item` that's on no line, the oldest first; none when there are none.
pub(super) fn notices(s: &App, p: &Pal, item: &MergeRequest) -> Vec<El> {
    let drafts = s.drafts_save.unplaced(&item.id);
    drafts.iter().zip(ROWS).map(|(draft, keys)| notice(p, item, draft, keys)).collect()
}

fn notice(p: &Pal, item: &MergeRequest, draft: &Unplaced, (key, copy, discard): (&'static str, &'static str, &'static str)) -> El {
    let says = said(draft);
    let text = draft.text.clone();
    let copy = strip_button(p, copy, Some(&I::COPY), "Copy", format!("Copy the comment you were writing on {}", place(draft))).on_press(
        move |s: &mut App, tx: &mut Tx| {
            tx.copy(text.clone());
            s.store.show("Copied your comment");
        },
    );
    // It's told apart by what it says, not by its place among the rows, which another press
    // may have moved since this one was drawn.
    let (id, gone) = (item.id.clone(), draft.clone());
    let discard = strip_button(p, discard, Some(&I::TRASH), "Discard", format!("Discard the comment you were writing on {}", place(draft))).on_press(
        move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.drafts_save.discard_unplaced(&id, &gone);
            s.store.show("Discarded the comment");
        },
    );
    strip(p, key, strip_words(p, says.clone()).a11y_hidden(), row().gap(2.0).center_y().child(copy).child(discard)).role("status").label(says)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Key, KeyEvent, Runtime};

    use super::*;
    use crate::data::prefs::{self, Prefs};

    const WORDS: &str = "`written` should start from the cursor here, or a job that resumes counts its rows twice.\n\nSee the retry path.";

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn window() -> (Runtime<App>, String) {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_unplaced_draft(s));
        frames(&mut rt);
        let id = rt.state.store.selected_id.clone().expect("a review");
        (rt, id)
    }

    fn element(rt: &Runtime<App>, key: &str) -> Option<rune::ElementInfo> {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting)
    }

    /// The row says where the comment was and how it began, on every tab of its review; Copy
    /// takes the words exactly as written and leaves the row; Discard is what lets it go.
    #[test]
    fn a_comment_on_no_line_is_said_copied_whole_and_only_discarded_by_a_press() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window();
        let row = element(&rt, "unplaced-draft-0").expect("its row, under the bar");
        let label = row.label.clone().unwrap_or_default();
        assert_eq!(
            label,
            "A comment you were writing on line 27 of src/export/job.rs, which has changed: “written should start from the cursor here, or a job that resumes counts its rows twice. See the retry path.”"
        );
        for tab in [super::super::Tab::Overview, super::super::Tab::Conversation, super::super::Tab::Changes] {
            rt.update(|s, _| {
                s.detail_tabs.insert(id.clone(), tab);
            });
            frames(&mut rt);
            assert!(element(&rt, "unplaced-draft-0").is_some(), "it's there on {tab:?}");
        }
        // Both buttons are Tab stops with names of their own.
        for (key, name) in [
            ("unplaced-copy-0", "Copy the comment you were writing on line 27 of src/export/job.rs"),
            ("unplaced-discard-0", "Discard the comment you were writing on line 27 of src/export/job.rs"),
        ] {
            let button = element(&rt, key).expect(key);
            assert!(button.focusable && button.label.as_deref() == Some(name), "{key}: {:?}", button.label);
        }
        // Copy: the words as written, and the comment is still kept.
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        rt.update(|_, tx| tx.focus_when_shown("unplaced-copy-0", true));
        frames(&mut rt);
        rt.key(KeyEvent::from(Key::Enter));
        frames(&mut rt);
        assert_eq!(clipboard.text().map(|t| t.to_string()).as_deref(), Some(WORDS));
        assert_eq!(rt.state.drafts_save.unplaced(&id).len(), 1, "copying lets nothing go");
        assert!(rt.state.store.busy.is_none(), "and nothing is posted");
        // Discard, from the keyboard.
        rt.update(|_, tx| tx.focus_when_shown("unplaced-discard-0", true));
        frames(&mut rt);
        rt.key(KeyEvent::from(Key::Enter));
        frames(&mut rt);
        assert!(rt.state.drafts_save.unplaced(&id).is_empty() && element(&rt, "unplaced-draft-0").is_none());
    }

    /// Only three rows at once, the oldest first; the rest come as those are dealt with.
    #[test]
    fn at_most_three_rows_show_at_once() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = window();
        rt.update(|s, _| {
            for line in [30, 31, 32] {
                s.drafts_save.set_unplaced(&id, "web/src/exports.ts", line, "Another one");
            }
        });
        frames(&mut rt);
        assert!(element(&rt, "unplaced-draft-2").is_some() && rt.state.drafts_save.unplaced(&id).len() == 4);
        assert!(rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("unplaced-draft-"))).count() == 3);
    }
}
