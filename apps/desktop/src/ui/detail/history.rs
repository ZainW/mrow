//! Scroll positions reported by the review viewports.

use super::*;

#[derive(Default)]
pub(crate) struct State {
    scrolls: RefCell<HashMap<(String, Tab, bool), Rc<Cell<Scroll>>>>,
}

#[derive(Clone, Copy, Default)]
struct Scroll {
    offset: [f32; 2],
    user_turn: u64,
}

impl State {
    pub(super) fn watch(&self, id: &str, tab: Tab, kit: bool) -> impl Fn(rune::ScrollPos) + 'static {
        let offset = self.scrolls.borrow_mut().entry((id.to_owned(), tab, kit)).or_default().clone();
        move |pos| {
            let mut scroll = offset.get();
            if scroll.offset != pos.offset && matches!(pos.source, rune::ScrollSource::Direct | rune::ScrollSource::Momentum) {
                scroll.user_turn += 1;
            }
            scroll.offset = pos.offset;
            offset.set(scroll);
        }
    }

    pub(super) fn user_turn(&self, id: &str, kit: bool) -> u64 {
        self.scrolls.borrow().get(&(id.to_owned(), Tab::Changes, kit)).map_or(0, |scroll| scroll.get().user_turn)
    }
}
