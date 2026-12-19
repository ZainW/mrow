//! Pop-up menus on Linux, where Rune has no native ones: it hands each menu (ours, Copy on
//! selected text, links, images and text fields) to `App::on_popup_menu`, and the window draws
//! it. macOS keeps its native menus and never calls this.

use rune::{El, PopupAnchor, PopupMenu, PopupMenuRequest, Tx};
use rune_kit::{Kit, Menu};

use crate::app::App;
use crate::data::forge::Forge;
use crate::ui::theme::Pal;

/// The menu the window is drawing.
pub struct Open {
    pub request: PopupMenuRequest,
    /// The review it opened over.
    over: (Forge, Option<String>),
}

fn review(s: &App) -> (Forge, Option<String>) {
    (s.store.forge, s.store.selected_id.clone())
}

pub fn open(s: &mut App, request: PopupMenuRequest, _: &mut Tx) {
    s.popup = Some(Open { request, over: review(s) });
}

/// Opens one of Mrow's own menus. All of them come through here: Rune answers a menu it gives
/// up on (its button left the window, the window hid, another menu opened) with nothing, and
/// this is where the drawn one comes down.
pub fn menu(tx: &mut Tx, menu: PopupMenu, anchor: impl Into<PopupAnchor>, on_pick: impl FnOnce(&mut App, Option<&str>, &mut Tx) + 'static) {
    #[cfg(test)]
    assert_eq!(problem(&menu), None, "Rune refuses the whole menu");
    tx.popup_menu(menu, anchor, move |s: &mut App, picked, tx| {
        crate::ui::windows::menu_answered(s, picked.is_some());
        s.popup = None;
        on_pick(s, picked, tx);
    });
}

/// Why Rune would refuse `menu`: an item without an id, or one id used twice anywhere in it.
#[cfg(test)]
pub fn problem(menu: &PopupMenu) -> Option<String> {
    fn walk(menu: &PopupMenu, seen: &mut std::collections::HashSet<String>) -> Option<String> {
        menu.entries().iter().find_map(|entry| match entry {
            rune::PopupEntry::Item(item) if item.id().is_empty() => Some(format!("no id on {:?}", item.title())),
            rune::PopupEntry::Item(item) => (!seen.insert(item.id().to_string())).then(|| format!("{:?} is used twice", item.id())),
            rune::PopupEntry::Submenu { menu, .. } => walk(menu, seen),
            _ => None,
        })
    }
    walk(menu, &mut Default::default())
}

/// Picks the item whose shortcut `ev` is, as a native menu does while it's open: the drawn
/// menu has the keyboard, so the keys it shows must work through it. True when one did.
pub fn pick_by_key(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let Some(open) = &s.popup else { return false };
    let picked = open.request.menu().entries().iter().find_map(|entry| match entry {
        rune::PopupEntry::Item(item) if item.is_enabled() => {
            let chord = rune::Chord::parse(&item.key_equivalent_shortcut()?.to_string()).ok()?;
            chord.matches_tx(ev, tx).then(|| item.id().to_string())
        }
        _ => None,
    });
    let Some(id) = picked else { return false };
    s.popup = None;
    tx.resolve_popup_menu(Some(&id));
    true
}

/// Takes the drawn menu down without a pick. Rune's own menus (Copy, links, text fields) have
/// no callback of ours, so leaving the window comes here too.
pub fn dismiss(s: &mut App, tx: &mut Tx) {
    if s.popup.take().is_some() {
        tx.resolve_popup_menu(None);
    }
}

/// A menu belongs to the review it opened over, and the same button shows for the next one:
/// takes it down when the review under it changes. True when it did.
pub fn follow(s: &mut App, tx: &mut Tx) -> bool {
    let stale = s.popup.as_ref().is_some_and(|open| open.over != review(s));
    if stale {
        dismiss(s, tx);
    }
    stale
}

/// What a screen reader calls a menu hanging from a button; a context menu keeps Rune's name.
fn name(s: &App, anchor: &PopupAnchor) -> Option<String> {
    let PopupAnchor::Key(key) = anchor else { return None };
    let name = match key.as_str() {
        "account" => "Account",
        "author" => "Filter by Author",
        "more" => "More",
        "ask-agent" => "Agent",
        "ask-model" => "Model",
        "refresh-every" => "Refresh every",
        "sort-order" => "Sort",
        key if key.starts_with("default-reviewer-") => "Default reviewer",
        crate::ui::manage::MORE_BUTTON => return Some(format!("More for this {}", s.store.selected()?.kind().noun())),
        _ => return None,
    };
    Some(name.to_string())
}

/// The open menu's layers over the window. Rune's kit does the arrows, Return, Escape,
/// type-to-select, submenus, a press outside and handing focus back to the button.
pub fn layers(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    let mut layers = Vec::new();
    if let Some(open) = &s.popup {
        let mut menu = Menu::from_popup_menu("popup-menu", &open.request, |s: &mut App, picked, tx: &mut Tx| {
            s.popup = None;
            tx.resolve_popup_menu(picked);
        });
        if let Some(name) = name(s, open.request.anchor()) {
            menu = menu.label(name);
        }
        menu.surface_fill(p.elevated).build_overlay(k, &mut layers);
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

    /// The Default reviewer button of the fictional GitLab host, which has a favourite starred.
    const DEFAULT_REVIEWER: &str = "default-reviewer-gitlab:gitlab.example.com";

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
        let _serial = crate::test_support::serial();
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
        let _serial = crate::test_support::serial();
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
        let _serial = crate::test_support::serial();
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
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        // A word in the description's first paragraph, under the review card.
        for _ in 0..2 {
            rt.pointer_down(600.0, 410.0);
            rt.pointer_up(600.0, 410.0);
            rt.frame(1.0 / 60.0);
        }
        rt.secondary_down(600.0, 410.0);
        rt.secondary_up(600.0, 410.0);
        frames(&mut rt);
        click(&mut rt, "popup-menu-item-copy");
        assert!(closed(&rt));
        assert!(clipboard.text().is_some_and(|t| !t.trim().is_empty()));
    }

    fn secondary(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        frames(rt);
    }

    fn drawn(rt: &Runtime<App>) -> bool {
        rt.state.popup.is_some() && rt.find("popup-menu-menu").is_some()
    }

    fn selected(rt: &Runtime<App>) -> String {
        rt.state.store.selected_id.clone().expect("a selected request")
    }

    #[test]
    fn every_menu_mrow_builds_opens() {
        let _serial = crate::test_support::serial();
        let check = |rt: &mut Runtime<App>, what: &str, named: bool| {
            assert!(drawn(rt), "{what} opens");
            let anchor = rt.state.popup.as_ref().unwrap().request.anchor().clone();
            assert_eq!(name(&rt.state, &anchor).is_some(), named, "{what}'s name");
            press(rt, Key::Escape);
            assert!(closed(rt), "{what} closes");
        };

        let mut rt = window(crate::scene_to_review);
        for key in ["account", "author", "more"] {
            click(&mut rt, key);
            check(&mut rt, key, true);
        }
        let id = selected(&rt);
        secondary(&mut rt, &id);
        check(&mut rt, "a queue row's menu", false);

        let mut rt = window(crate::scene_tabs);
        let id = selected(&rt);
        secondary(&mut rt, &format!("tab-{id}"));
        check(&mut rt, "a tab's menu", false);

        let mut rt = window(crate::scene_changes);
        secondary(&mut rt, "file-0");
        check(&mut rt, "a file's menu", false);

        let mut rt = window(crate::scene_mine);
        click(&mut rt, "manage-more");
        check(&mut rt, "the bar's More", true);
        let id = selected(&rt);
        secondary(&mut rt, &id);
        check(&mut rt, "the menu on a request of mine", false);

        let mut rt = window(crate::scene_ask);
        for key in ["ask-agent", "ask-model"] {
            click(&mut rt, key);
            check(&mut rt, key, true);
        }

        let mut rt = window(crate::scene_settings_queue);
        for key in ["refresh-every", "sort-order", DEFAULT_REVIEWER] {
            click(&mut rt, key);
            check(&mut rt, key, true);
        }
    }

    #[test]
    fn the_author_menu_filters_and_goes_back_to_everyone() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        let who = rt.state.store.authors()[0].0.username.clone();
        click(&mut rt, "author");
        click(&mut rt, &format!("popup-menu-item-author:{who}"));
        assert_eq!(rt.state.store.author_filter.as_deref(), Some(who.as_str()));
        click(&mut rt, "author");
        click(&mut rt, "popup-menu-item--everyone");
        assert!(closed(&rt));
        assert_eq!(rt.state.store.author_filter, None);
    }

    #[test]
    fn a_relative_links_menu_copies_the_whole_address() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        let id = selected(&rt);
        rt.update(|s, _| {
            let open = &mut s.store.accounts.get_mut(&s.store.forge).expect("the account").open;
            open.iter_mut().find(|m| m.id == id).expect("the selected request").description = "[Notes](docs/notes.md)".into();
        });
        frames(&mut rt);
        let item = rt.state.store.selected().expect("a request");
        let whole = crate::ui::markdown::resolve_link("docs/notes.md", item.project_url().as_deref());
        assert!(whole.starts_with("https://"), "{whole}");
        secondary(&mut rt, &whole);
        click(&mut rt, "popup-menu-item-copy-link");
        assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(whole.as_str()));
    }

    #[test]
    fn the_account_menu_shows_the_keys_that_switch() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        click(&mut rt, "account");
        let menu = rt.state.popup.as_ref().expect("the menu").request.menu();
        let first = rt.state.store.forges()[0].raw();
        let keys = menu.find(first).and_then(|item| item.key_equivalent_shortcut()).expect("a hint");
        assert_eq!(keys.menu_keycaps().join("+"), "Alt+1");
    }

    #[test]
    fn a_key_the_menu_shows_picks_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        let forges = rt.state.store.forges();
        assert!(forges.len() > 1, "the scene has two accounts");
        let other = forges.iter().copied().find(|f| *f != rt.state.store.forge).unwrap();
        let index = forges.iter().position(|f| *f == other).unwrap();
        click(&mut rt, "account");
        let digit = char::from(b'1' + index as u8);
        rt.key(KeyEvent { key: Key::Text(digit.to_string()), mods: rune::Mods { alt: true, ..Default::default() } });
        frames(&mut rt);
        assert!(closed(&rt), "the pick takes the menu down");
        assert_eq!(rt.state.store.forge, other);
    }

    #[test]
    fn a_menu_goes_when_its_button_does() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_settings_queue);
        click(&mut rt, "sort-order");
        assert!(drawn(&rt));
        rt.update(|s, _| s.settings_open = false);
        frames(&mut rt);
        assert!(closed(&rt), "no menu is left over a window without its button");
    }

    #[test]
    fn a_menu_goes_when_the_review_under_it_changes() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_mine);
        click(&mut rt, "manage-more");
        assert!(drawn(&rt));
        let first = selected(&rt);
        let other = rt.state.store.visible_items().into_iter().map(|m| m.id).find(|id| *id != first).expect("another of mine");
        rt.update(|s, _| s.store.select(Some(other.clone())));
        frames(&mut rt);
        assert!(closed(&rt));
        click(&mut rt, "manage-more");
        assert!(drawn(&rt), "and the next review's menu opens");
    }

    #[test]
    fn reopening_takes_down_a_menu_left_over() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        // Rune's own menu, which no callback of ours hears the end of.
        secondary(&mut rt, "filter");
        assert!(drawn(&rt));
        let mut handled = true;
        rt.update(|s, tx| handled = crate::reopen(s, false, tx));
        frames(&mut rt);
        assert!(closed(&rt));
        assert!(!handled, "Rune's own reopening, which shows a window that was closed or minimized, still runs");
        click(&mut rt, "more");
        assert!(drawn(&rt));
    }

    #[test]
    fn the_settings_pickers_work_from_the_keyboard() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_settings_queue);
        let focused = |rt: &Runtime<App>, key: &str| rt.presented_focus_key().is_some_and(|at| at.ends_with(key));
        for key in ["refresh-every", "sort-order"] {
            for _ in 0..40 {
                if focused(&rt, key) {
                    break;
                }
                press(&mut rt, Key::Tab);
            }
            assert!(focused(&rt, key), "Tab reaches {key}");
            for open in [Key::Enter, Key::Text(" ".into())] {
                press(&mut rt, open);
                assert!(drawn(&rt), "{key} opens");
                press(&mut rt, Key::Escape);
                assert!(closed(&rt));
                assert!(focused(&rt, key), "and focus goes back to it");
                assert!(rt.state.settings_open);
            }
        }
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        assert!(prefs::get().oldest_first);
        assert!(focused(&rt, "sort-order"), "focus stays on the picker after a pick");

        // The Default reviewer button is the same button, and picks the same way.
        for _ in 0..40 {
            if focused(&rt, DEFAULT_REVIEWER) {
                break;
            }
            press(&mut rt, Key::Tab);
        }
        assert!(focused(&rt, DEFAULT_REVIEWER), "Tab reaches the Default reviewer button");
        press(&mut rt, Key::Enter);
        assert!(drawn(&rt));
        press(&mut rt, Key::Escape);
        assert!(closed(&rt));
        assert!(focused(&rt, DEFAULT_REVIEWER), "and focus goes back to it");
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Up);
        press(&mut rt, Key::Enter);
        assert!(closed(&rt));
        assert!(focused(&rt, DEFAULT_REVIEWER), "focus stays on it after a pick");
        let scope = "gitlab:gitlab.example.com";
        assert_ne!(prefs::get().favourite_reviewers[scope].default_person().map(|c| c.username.clone()).as_deref(), Some("maya.lind"));
    }
}
