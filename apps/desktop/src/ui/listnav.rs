//! One way through a list from the search field over it, shared by the command palette and the
//! reviewer picker. The field keeps the caret and every key; rune-kit's headless list navigation
//! says which of them move the row the keyboard is on, and the list builds only the rows in view.

use std::borrow::Cow;

use rune::{El, GrowthSpec, KeyEvent, TextEdit};
use rune_kit::list_nav::{NavAction, NavPolicy, NavStep, page_size};

use crate::app::App;

/// The move a key in a search field asks of its list, None when the key is the field's own (or
/// Return's or Escape's, which the field and its panel answer). ↑ and ↓, ⌃N and ⌃P, Page Up and
/// Page Down always move; Home and End do while nothing is typed, and go to the text's ends
/// once something is. `page` is how many rows a Page key crosses.
pub fn step(ev: &KeyEvent, field: &TextEdit, page: usize) -> Option<NavStep> {
    // An input method composing text has the arrows: they choose among its candidates.
    if field.preedit().is_some() {
        return None;
    }
    match NavPolicy::search_list(field.text.is_empty()).decode(ev, page)? {
        NavAction::Move { step, .. } => Some(step),
        _ => None,
    }
}

/// Where `step` lands from row `at` of `len`, None in an empty list. ↑ and ↓ go round the ends
/// on a press: with the best match first, ↑ from it is the one key to the far end, and a list
/// that stops dead at its last row leaves the key doing nothing. A key held down stops at the
/// end it runs into instead, so holding ↓ reaches the last row and doesn't spin past it. Page
/// and Home/End keys never go round.
pub fn land(step: NavStep, held: bool, at: usize, len: usize) -> Option<usize> {
    step.target(Some(at), len, !held)
}

/// The rows a Page key crosses in a list `viewport` tall: a screenful less one, as the kit's
/// own lists count it.
pub fn page(viewport: f32, row_height: f32) -> usize {
    page_size(viewport, row_height)
}

/// `list` as a listbox that builds only the rows in view. `keys` are its rows' keys in order,
/// `option[i]` is false for a row that's a caption, and `build` makes row `i`. An option says
/// where it stands among the options alone ("3 of 40"), since the rows around it may not exist.
/// It goes inside a scroll viewport, and its rows land at once as the search narrows them.
pub fn rows(list: El, row_height: f32, keys: Vec<String>, option: &[bool], build: impl Fn(&App, usize) -> El + 'static) -> El {
    let total = option.iter().filter(|o| **o).count();
    let mut seen = 0;
    let places: Vec<Option<usize>> = option
        .iter()
        .map(|is| {
            is.then(|| {
                seen += 1;
                seen
            })
        })
        .collect();
    list.role("listbox")
        .instant_changes()
        .growth(GrowthSpec::default())
        .virtual_rows(keys.len(), row_height, move |_: &App, i| Cow::Owned(keys[i].clone()), build)
        .virtual_row_set_pos(move |i| places.get(i).copied().flatten().map(|at| (at, Some(total))))
}

#[cfg(test)]
mod tests {
    use rune::{Key, Mods};

    use super::*;

    fn key(key: Key) -> KeyEvent {
        KeyEvent::from(key)
    }

    fn with(key: Key, mods: Mods) -> KeyEvent {
        KeyEvent { key, mods }
    }

    #[test]
    fn arrows_pages_and_control_letters_move_whatever_is_typed() {
        let ctrl = Mods { ctrl: true, ..Default::default() };
        for typed in ["", "re"] {
            let field = TextEdit::new(typed);
            assert_eq!(step(&key(Key::Down), &field, 7), Some(NavStep::Down), "{typed:?}");
            assert_eq!(step(&key(Key::Up), &field, 7), Some(NavStep::Up));
            assert_eq!(step(&key(Key::PageDown), &field, 7), Some(NavStep::PageDown(7)));
            assert_eq!(step(&key(Key::PageUp), &field, 7), Some(NavStep::PageUp(7)));
            assert_eq!(step(&with(Key::Command('n'), ctrl), &field, 7), Some(NavStep::Down));
            assert_eq!(step(&with(Key::Command('p'), ctrl), &field, 7), Some(NavStep::Up));
        }
    }

    #[test]
    fn home_and_end_are_the_lists_until_there_is_text_to_move_in() {
        let empty = TextEdit::new("");
        assert_eq!(step(&key(Key::Home), &empty, 7), Some(NavStep::Home));
        assert_eq!(step(&key(Key::End), &empty, 7), Some(NavStep::End));
        let typed = TextEdit::new("re");
        assert_eq!(step(&key(Key::Home), &typed, 7), None);
        assert_eq!(step(&key(Key::End), &typed, 7), None);
    }

    #[test]
    fn the_fields_own_keys_stay_the_fields() {
        let field = TextEdit::new("re");
        let alt = Mods { alt: true, ..Default::default() };
        let cmd = Mods { cmd: true, ..Default::default() };
        for ev in [key(Key::Text("n".into())), key(Key::Left), key(Key::Backspace), with(Key::Down, alt), with(Key::Up, cmd)] {
            assert_eq!(step(&ev, &field, 7), None, "{ev:?}");
        }
        // Return and Escape are answered by the field's submit and the panel's modal.
        assert_eq!(step(&key(Key::Enter), &field, 7), None);
        assert_eq!(step(&key(Key::Escape), &field, 7), None);
    }

    #[test]
    fn a_press_goes_round_the_ends_and_a_held_key_stops_at_them() {
        assert_eq!(land(NavStep::Down, false, 4, 5), Some(0));
        assert_eq!(land(NavStep::Up, false, 0, 5), Some(4));
        assert_eq!(land(NavStep::Down, true, 4, 5), Some(4));
        assert_eq!(land(NavStep::Up, true, 0, 5), Some(0));
        assert_eq!(land(NavStep::Down, true, 2, 5), Some(3), "a held key still steps");
        assert_eq!(land(NavStep::Down, false, 0, 0), None, "nothing to land on");
    }

    #[test]
    fn pages_and_ends_never_go_round() {
        assert_eq!(land(NavStep::PageDown(7), false, 2, 5), Some(4));
        assert_eq!(land(NavStep::PageUp(7), false, 2, 5), Some(0));
        assert_eq!(land(NavStep::PageDown(3), false, 10, 40), Some(13));
        assert_eq!(land(NavStep::Home, false, 3, 5), Some(0));
        assert_eq!(land(NavStep::End, false, 1, 5), Some(4));
        assert_eq!(page(374.0, 32.0), 10, "a screenful less one row of context");
    }
}
