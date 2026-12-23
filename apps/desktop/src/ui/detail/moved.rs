use rune::{El, Icon, Tx, el, icon, row, text};

use super::Page;
use crate::app::App;
use crate::ui::components::reach;
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, ui};

pub(super) const SAID: &str = "New changes arrived. Reload to read them before you approve.";

pub(super) fn strip(p: &Pal, key: &'static str, says: El, action: El) -> El {
    let line = row().w_full().max_w(super::PAGE_WIDTH).gap(8.0).center_y().child(says).child(el().grow(1.0)).child(action);
    row().key(key).w_full().h(36.0).fill(p.paper).justify_center().center_y().px(super::CHANGES_INSET).border_sides([0.0, 0.0, 1.0, 0.0], p.line).child(line)
}

pub(super) fn strip_words(p: &Pal, says: impl Into<String>) -> El {
    let says = says.into();
    text(says.clone()).font(ui(12.0, MEDIUM).features("'tnum' 1")).color(p.secondary).single_line().truncate().help_when_truncated(says).shrink().min_w(0.0)
}

pub(super) fn strip_button(p: &Pal, key: &'static str, glyph: Option<&'static Icon>, title: &str, label: impl Into<String>) -> El {
    let button = row()
        .key(key)
        .role("button")
        .label(label.into())
        .h(24.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(6.0)
        .hover(p.hover)
        .press(p.selected)
        .children(glyph.map(|g| icon(g, 12.0).color(p.text).a11y_hidden()))
        .child(text(title.to_string()).font(ui(12.0, MEDIUM)).color(p.text).single_line());
    reach(p, button).tab_always(true)
}

pub(super) fn notice(s: &App, p: &Pal, page: &Page) -> Option<El> {
    if !s.store.changes_moved(&page.item) {
        return None;
    }
    let item = page.item.clone();
    let reload = strip_button(p, "reload-moved", Some(&I::REFRESH), "Reload", format!("Reload the changes of this {}", item.kind().noun())).on_press(
        move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.store.reload_changes(&item);
        },
    );
    Some(strip(p, "moved-notice", strip_words(p, SAID).a11y_hidden(), reload).role("status").label(SAID))
}
