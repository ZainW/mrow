//! Pop-up menus on Linux, where Rune has no native ones: it hands each menu (ours, Copy on
//! selected text, links, images and text fields) to `App::on_popup_menu`, and the window draws
//! it. macOS keeps its native menus and never calls this.

use rune::{El, PopupMenuRequest, Tx};
use rune_kit::{Kit, Menu};

use crate::app::App;
use crate::ui::theme::Pal;

pub fn open(s: &mut App, request: PopupMenuRequest, _: &mut Tx) {
    s.popup = Some(request);
}

/// The open menu's layers over the window. Rune's kit does the arrows, Return, Escape,
/// type-to-select, submenus, a press outside and handing focus back to the button.
pub fn layers(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    let mut layers = Vec::new();
    if let Some(request) = &s.popup {
        Menu::from_popup_menu("popup-menu", request, |s: &mut App, picked, tx: &mut Tx| {
            s.popup = None;
            tx.resolve_popup_menu(picked);
        })
        .surface_fill(p.elevated)
        .build_overlay(k, &mut layers);
    }
    layers
}

/// Linux only: elsewhere Rune opens native menus, which a headless run can't draw.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Key, KeyEvent, Runtime};

    use super::*;
    use crate::data::prefs::{self, Prefs};

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn click_at(rt: &mut Runtime<App>, (x, y): (f32, f32)) {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let at = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        click_at(rt, at);
    }

    fn press(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent::from(key));
        frames(rt);
    }

    /// The window as `main` builds it, on a made-up scene and settings that are never saved.
    fn window(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt);
        rt
    }

    fn closed(rt: &Runtime<App>) -> bool {
        rt.state.popup.is_none() && rt.find("popup-menu-menu").is_none()
    }

    #[test]
    fn a_settings_picker_opens_picks_and_closes() {
        let mut rt = window(crate::scene_settings_queue);

        // Escape closes the menu and nothing else.
        click(&mut rt, "sort-order");
        assert!(rt.find("popup-menu-item-oldest").is_some(), "the menu is drawn");
        press(&mut rt, Key::Escape);
        assert!(closed(&rt));
        assert!(rt.state.settings_open, "the sheet behind the menu stays");
        assert!(!prefs::get().oldest_first);

        click(&mut rt, "sort-order");
        click(&mut rt, "popup-menu-item-oldest");
        assert!(closed(&rt));
        assert!(prefs::get().oldest_first);

        // The arrows start from the checked item.
        click(&mut rt, "sort-order");
        press(&mut rt, Key::Up);
        press(&mut rt, Key::Up);
        press(&mut rt, Key::Enter);
        assert!(closed(&rt));
        assert!(!prefs::get().oldest_first);

        // Typing goes to the item it names.
        click(&mut rt, "refresh-every");
        press(&mut rt, Key::Text("n".into()));
        press(&mut rt, Key::Enter);
        assert!(closed(&rt));
        assert_eq!(prefs::get().refresh_minutes, 0);

        // A press outside and leaving the window both close it without a pick.
        click(&mut rt, "sort-order");
        click_at(&mut rt, (5.0, 400.0));
        assert!(closed(&rt));
        assert!(rt.state.settings_open);
        click(&mut rt, "sort-order");
        rt.window_focus(false);
        frames(&mut rt);
        assert!(closed(&rt));
        assert!(!prefs::get().oldest_first);
        rt.window_focus(true);
        frames(&mut rt);
        click(&mut rt, "sort-order");
        assert!(rt.state.popup.is_some(), "and the next menu still opens");
    }

    #[test]
    fn shortcuts_wait_while_a_menu_is_open() {
        let mut rt = window(crate::scene_to_review);
        let settings = KeyEvent { key: Key::Command(','), mods: rune::Mods { cmd: true, ..Default::default() } };
        click(&mut rt, "more");
        rt.key(settings.clone());
        frames(&mut rt);
        assert!(!rt.state.settings_open);
        press(&mut rt, Key::Escape);
        assert!(closed(&rt));
        rt.key(settings);
        frames(&mut rt);
        assert!(rt.state.settings_open);
    }

    #[test]
    fn a_text_fields_menu_acts_on_it_and_leaves_it_focused() {
        let mut rt = window(crate::scene_to_review);
        click(&mut rt, "filter");
        rt.key(KeyEvent::from(Key::Text("ledger".into())));
        frames(&mut rt);
        assert_eq!(rt.state.filter.text, "ledger");
        let (x, y) = rt.find("filter").unwrap();
        for item in ["popup-menu-item-select-all", "popup-menu-item-cut"] {
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            frames(&mut rt);
            click(&mut rt, item);
            assert!(closed(&rt));
        }
        assert_eq!(rt.state.filter.text, "");
        rt.key(KeyEvent::from(Key::Text("x".into())));
        frames(&mut rt);
        assert_eq!(rt.state.filter.text, "x", "typing still goes to the field");
    }

    #[test]
    fn copy_on_selected_text_reaches_the_clipboard() {
        let mut rt = window(crate::scene_to_review);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        // A word in the description's first paragraph.
        for _ in 0..2 {
            rt.pointer_down(600.0, 331.0);
            rt.pointer_up(600.0, 331.0);
            rt.frame(1.0 / 60.0);
        }
        rt.secondary_down(600.0, 331.0);
        rt.secondary_up(600.0, 331.0);
        frames(&mut rt);
        click(&mut rt, "popup-menu-item-copy");
        assert!(closed(&rt));
        assert!(clipboard.text().is_some_and(|t| !t.trim().is_empty()));
    }
}
