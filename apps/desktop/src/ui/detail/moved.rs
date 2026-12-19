//! The notice under a review's bar when the request has commits its changes on screen were
//! loaded without: what's shown stays as it is, and the way to read the new ones is here. An
//! approval is for the head that was read, so this is also where the person learns why one
//! would be stopped.

use rune::{El, Tx, col, row, text};

use super::Page;
use crate::app::App;
use crate::ui::components::{action_button, rule};
use crate::ui::icons as I;
use crate::ui::theme::{Pal, ui};

pub(super) const SAID: &str = "New changes arrived.";

/// None while the changes on screen are at the request's head, or the head isn't known.
pub(super) fn notice(s: &App, p: &Pal, page: &Page) -> Option<El> {
    if !s.store.changes_moved(&page.item) {
        return None;
    }
    let item = page.item.clone();
    let reload = action_button(p, "reload-moved", Some(&I::REFRESH), "Reload", false, true)
        .label(format!("Reload the changes of this {}", item.kind().noun()))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.store.reload_changes(&item);
        });
    let line = row()
        .key("moved-notice")
        .role("status")
        .label(SAID)
        .w_full()
        .min_h(40.0)
        .px(12.0)
        .py(6.0)
        .gap(12.0)
        .center_y()
        .child(text(SAID).font(ui(13.0, 400.0)).color(p.secondary).single_line().shrink().min_w(0.0).a11y_hidden())
        .child(reload);
    Some(col().w_full().child(line).child(rule(p)))
}
