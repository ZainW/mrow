//! Settings → Shortcuts (experimental; Settings → Experimental → Custom shortcuts): every
//! command with the keys it answers to, each in a recorder that takes new ones. A change is
//! kept in settings and works at once: `actions::rebind` hands the menu bar its new keys, and
//! `on_key` reads them on the next press.

use std::collections::HashMap;

use rune::{El, Shortcut, Tx, col, el, row, text};
use rune_kit::{Keybind, Kit, ShortcutRecorder, ShortcutRecorderState, ShortcutRejection, shortcut_error_message, shortcut_rejection_message};

use crate::app::App;
use crate::ui::actions::{self, Binding};
use crate::ui::components::{ChromeButton, action_button};
use crate::ui::icons as I;
use crate::ui::theme::{LineHeight, MEDIUM, Pal, SEMIBOLD, ui};
use crate::ui::tips;

/// The recorder's field, wide enough for four keys' caps.
const RECORDER_WIDTH: f32 = 190.0;
/// A row's Reset button, and the room kept for it on rows with nothing to reset.
const RESET_WIDTH: f32 = 28.0;
const ROW_HEIGHT: f32 = 32.0;
/// The room a recorder's focus ring has above and below the field, inside the box that clips it.
const RING_ROOM: f32 = 3.0;
/// The room under every command's row, and a line of what its recorder refused.
const NOTE_HEIGHT: f32 = 16.0;
/// Between a recorder and what it refused.
const NOTE_GAP: f32 = 4.0;

/// The recorders that have been pressed, by command, and whether Reset All waits on a second
/// press.
#[derive(Default)]
pub struct State {
    recorders: HashMap<&'static str, ShortcutRecorderState>,
    pub resetting: bool,
}

impl State {
    /// Whether what `recorder` holds is out of date: its command's keys changed some other
    /// way (Reset, Reset All) while it wasn't recording.
    fn stale(recorder: &ShortcutRecorderState, keys: Option<&Shortcut>) -> bool {
        !recorder.is_recording() && recorder.shortcut() != keys
    }

    /// The recorder for the command `id` as the view draws it: the one a press started, or a
    /// still one showing `keys`.
    fn shown(&self, id: &str, keys: Option<&Shortcut>) -> ShortcutRecorderState {
        match self.recorders.get(id) {
            Some(recorder) if !Self::stale(recorder, keys) => recorder.clone(),
            _ => ShortcutRecorderState::new(keys.cloned()),
        }
    }

    /// The recorder a press or a key goes to.
    fn recorder(&mut self, id: &'static str) -> &mut ShortcutRecorderState {
        let keys = actions::keys_for(id);
        let recorder = self.recorders.entry(id).or_insert_with(|| ShortcutRecorderState::new(keys.clone()));
        if Self::stale(recorder, keys.as_ref()) {
            *recorder = ShortcutRecorderState::new(keys);
        }
        recorder
    }

    /// The recorder for `id` showing `keys` as refused, as recording keys something else
    /// answers to leaves it: for scenes.
    pub fn refuse(&mut self, id: &'static str, keys: Shortcut) {
        let recorder = self.recorder(id);
        recorder.begin();
        recorder.finish_change(Some(keys), Err(rune::ShortcutError::Conflict));
    }
}

fn recorder_key(id: &str) -> String {
    format!("shortcut-{id}")
}

/// Under a recorder that refused keys: what already answers to them, in a sentence.
fn refusal(holder: Option<&str>, error: &rune::ShortcutError, keys: Option<&Shortcut>) -> String {
    match (holder, keys) {
        (Some(holder), Some(keys)) => format!("{} already runs {holder}.", tips::menu_written(keys)),
        _ => shortcut_error_message(error, keys),
    }
}

/// One command: its title, the recorder for its keys, and Reset once they aren't its own.
fn binding_row(s: &App, p: &Pal, b: &Binding) -> El {
    let id = b.id;
    let title = el()
        .h(ROW_HEIGHT)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .center_y()
        .child(text(b.title.clone()).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().shrink().min_w(0.0).help_when_truncated(b.title.clone()));
    let state = s.shortcuts.shown(id, b.keys.as_ref());
    let holder = state.refused().and_then(|keys| actions::holder(s, id, keys));
    let said = state.rejection().map(|rejection| match rejection {
        ShortcutRejection::Error(error) => refusal(holder.as_deref(), error, state.refused()),
        ShortcutRejection::Message(_) => shortcut_rejection_message(rejection, state.refused()),
    });
    let recorder = ShortcutRecorder::new(recorder_key(id), &state, move |s: &mut App| s.shortcuts.recorder(id))
        .label(b.title.clone())
        .width(RECORDER_WIDTH)
        .on_change(move |s: &mut App, keys: Option<&Shortcut>, _: &mut Tx| {
            s.shortcuts.resetting = false;
            actions::rebind(s, id, keys)
        })
        .error_message(move |error, keys| refusal(holder.as_deref(), error, keys))
        // Edged as the sheet's other fields are (`settings::edged`), and in the red of the
        // words under it once it refuses keys: the kit's own tint is a shade off a field's edge.
        .build(&refusing(p));
    let recorder = kept(id, recorder);
    let reset = if b.changed() {
        let to = b.own.as_ref().map_or_else(|| "no shortcut".to_string(), tips::menu_written);
        ChromeButton::new(format!("shortcut-reset-{id}"), format!("Reset {} to {to}", b.title))
            .icon(&I::UNDO, 13.0)
            .build(p)
            // In the Tab order on every system, as the sheet's other controls are.
            .tab_always(true)
            .on_press(move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.shortcuts.resetting = false;
                let own = actions::bindings(s).into_iter().find(|b| b.id == id).and_then(|b| b.own);
                // Its own keys, unless I've since given them to another command: then it has none.
                if actions::rebind(s, id, own.as_ref()).is_err() {
                    s.store.show("Those keys run another command now. Reset that one first.");
                }
            })
    } else {
        el().w(RESET_WIDTH).h(RESET_WIDTH).a11y_hidden()
    };
    let controls = row().w_full().gap(8.0).items_start().child(title).child(recorder).child(el().h(ROW_HEIGHT).center_y().child(reset));
    col().key(format!("shortcut-row-{id}")).w_full().child(controls).child(note(p, id, said))
}

/// The sheet's kit with a refusal's edge in the palette's red at full strength.
fn refusing(p: &Pal) -> Kit {
    let mut k = (*crate::ui::look(p.dark).sheet).clone();
    k.c.danger.border = p.red;
    k
}

/// Under a command's row: the room between it and the next, and over that what its recorder
/// refused, starting where the field does with `NOTE_GAP` between them. A refusal is the one
/// thing that makes a row taller: it's the answer to the keys just pressed, in the row they
/// were pressed in, and it had no room of its own between two fields.
fn note(p: &Pal, id: &str, said: Option<String>) -> El {
    let room = el().w_full().h(NOTE_HEIGHT);
    let Some(said) = said else { return room };
    let words = text(said).font(ui(12.0, MEDIUM).lines(NOTE_HEIGHT / 12.0)).color(p.red).wrap().w_full();
    // The kit's own line, clipped out of sight in the recorder, is the one a screen reader hears.
    let line = el().w(RECORDER_WIDTH + 8.0 + RESET_WIDTH).child(words.key(format!("shortcut-note-{id}")).a11y_hidden());
    col().w_full().items_end().pt(NOTE_GAP).child(line).child(room)
}

/// A recorder in a box as tall as its row whatever it says. The kit writes a refusal as a line
/// under the field, which made the recorder taller and pushed every row below down while keys
/// were still being tried. That line is still there for a screen reader, which hears it as the
/// alert it is; the eye gets `note`, in the line the row keeps for it.
fn kept(id: &str, recorder: El) -> El {
    // A little taller than the field each way, for its focus ring.
    let kept = el().w(RECORDER_WIDTH).h(ROW_HEIGHT + 2.0 * RING_ROOM).my(-RING_ROOM).py(RING_ROOM).clip_y().child(recorder);
    el().key(format!("shortcut-cell-{id}")).w(RECORDER_WIDTH).h(ROW_HEIGHT).child(kept)
}

/// A review letter: its title and its key, which isn't mine to change.
fn fixed_row(p: &Pal, k: &Kit, b: &Binding) -> El {
    let caps = b.keys.as_ref().map(tips::menu_caps).unwrap_or_default();
    row()
        .key(format!("shortcut-row-{}", b.id))
        .w_full()
        .h(26.0)
        .gap(8.0)
        .center_y()
        .child(text(b.title.clone()).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(el().w(RECORDER_WIDTH + 8.0 + RESET_WIDTH).child(Keybind::new(&caps).build(k)))
}

/// From a section's heading to its first row, whatever the gap between its rows.
const HEAD_GAP: f32 = 8.0;

fn section(p: &Pal, heading: &str, note: Option<&str>, gap: f32, rows: Vec<El>) -> El {
    let mut c =
        col().key(format!("shortcuts-{heading}")).w_full().gap(gap).child(text(heading.to_string()).font(ui(13.0, SEMIBOLD)).color(p.text).pb(HEAD_GAP - gap));
    if let Some(note) = note {
        c = c.child(text(note.to_string()).font(ui(12.0, 400.0)).color(p.secondary.mix(p.text, 0.08)).wrap().w_full().pb(2.0));
    }
    for r in rows {
        c = c.child(r);
    }
    c
}

/// Reset All, which takes a second press: every key I chose goes at once.
fn reset_all(p: &Pal, armed: bool, any: bool) -> El {
    if !armed {
        return action_button(p, "shortcuts-reset-all", None, "Reset All", false, any).on_press(|s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.shortcuts.resetting = true;
            tx.focus("shortcuts-reset-all-confirm", false);
        });
    }
    row()
        .key("shortcuts-reset-all-confirm")
        .role("button")
        .label("Reset every shortcut")
        .help("Press again to give every command back its own keys")
        .h(28.0)
        .px(12.0)
        .radius(7.0)
        .center_y()
        .border(1.0, p.strong_line)
        .hover(p.hover)
        .press(p.selected)
        .focusable(true)
        .press_on_return()
        .focus_ring(2.0, 1.0, p.accent)
        .child(text("Reset All?").font(ui(13.0, MEDIUM)).color(p.red).single_line())
        .on_focus_lost(|s: &mut App, _: &mut Tx| s.shortcuts.resetting = false)
        .on_press(|s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.shortcuts.resetting = false;
            actions::reset_shortcuts();
        })
}

/// The pane: how it works and Reset All, then the commands as the menu bar groups them, then
/// the review letters.
pub(super) fn pane(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    let bindings = actions::bindings(s);
    let any = bindings.iter().any(Binding::changed);
    let how = if crate::platform::keys_as_mac() {
        "Click a shortcut, then press the new keys. Delete takes its keys away; Esc leaves them as they were."
    } else {
        "Click a shortcut, then press the new keys. Backspace takes its keys away; Esc leaves them as they were."
    };
    let head = row()
        .key("shortcuts-head")
        .w_full()
        .gap(16.0)
        .center_y()
        .child(text(how).font(ui(12.0, 400.0)).color(p.secondary.mix(p.text, 0.08)).wrap().grow(1.0).shrink().min_w(0.0))
        .child(reset_all(p, s.shortcuts.resetting, any))
        // Leaving the pane takes back a Reset All that was waiting on its second press.
        .on_unmount(|s: &mut App, _: &mut Tx| s.shortcuts.resetting = false);
    let mut out = vec![head];
    for (menu, heading) in [(None, "Mrow"), (Some("File"), "File"), (Some("View"), "View"), (Some("Review"), "Review"), (Some("Window"), "Window")] {
        let rows: Vec<El> = bindings.iter().filter(|b| b.menu == menu && !b.fixed).map(|b| binding_row(s, p, b)).collect();
        // A command's row ends in the line kept for its refusal, which is the room between rows.
        out.push(section(p, heading, None, 0.0, rows));
    }
    let letters: Vec<El> = bindings.iter().filter(|b| b.fixed).map(|b| fixed_row(p, k, b)).collect();
    out.push(section(p, "Through a review", Some("Keys that work while no text field has the keyboard. They stay as they are."), 6.0, letters));
    out
}

// The keys below are the ones a command has off macOS, where `on_key` answers to them; on
// macOS the menu bar does, which no headless run has.
#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode as Code, Runtime};

    use super::*;
    use crate::data::prefs::{self, Prefs};
    use crate::ui::settings::Tab;

    const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false, cmd: false, logo: false };
    const CTRL_ALT: Mods = Mods { alt: true, ..CTRL };

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    /// A key as a keyboard sends it: the physical key first, then, if nothing took that, what
    /// it types.
    fn key(rt: &mut Runtime<App>, code: Code, typed: char, mods: Mods, repeat: bool) {
        let event = PhysicalInput::Key { key: code, mods, pressed: true, repeat, text: None, consumed_mods: Default::default() };
        let typed_key = if mods == Mods::default() { Key::Text(typed.to_string()) } else { Key::Command(typed) };
        rt.physical_key_input(event, KeyEvent { key: typed_key, mods }, Some(typed));
        frames(rt);
    }

    fn release(rt: &mut Runtime<App>, code: Code) {
        rt.physical_input(PhysicalInput::Key {
            key: code,
            mods: Mods::default(),
            pressed: false,
            repeat: false,
            text: None,
            consumed_mods: Default::default(),
        });
        frames(rt);
    }

    fn escape(rt: &mut Runtime<App>) {
        let event =
            PhysicalInput::Key { key: Code::Escape, mods: Mods::default(), pressed: true, repeat: false, text: None, consumed_mods: Default::default() };
        rt.physical_key_input(event, KeyEvent::from(Key::Escape), None);
        frames(rt);
        release(rt, Code::Escape);
    }

    fn shows(rt: &Runtime<App>, line: &str) -> bool {
        rt.elements().iter().any(|e| e.text.as_deref() == Some(line))
    }

    /// The window as `main` builds it, on the Shortcuts pane, with settings that are never saved.
    fn window(prefs: Prefs) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_settings_tab(s, Tab::Shortcuts));
        frames(&mut rt);
        rt
    }

    fn on() -> Prefs {
        Prefs { experimental_shortcuts: true, ..Default::default() }
    }

    fn keys(text: &str) -> Shortcut {
        text.parse().expect("a shortcut")
    }

    #[test]
    fn new_keys_run_the_command_at_once_and_the_old_ones_stop() {
        let _serial = crate::test_support::serial();
        let mut rt = window(on());
        assert_eq!(actions::keys_for("settings"), Some(keys("ctrl+comma")));

        click(&mut rt, &recorder_key("settings"));
        assert!(rt.state.shortcuts.shown("settings", None).is_recording(), "a click starts recording");
        key(&mut rt, Code::KeyG, 'g', CTRL_ALT, false);
        assert_eq!(actions::keys_for("settings"), Some(keys("ctrl+alt+g")));
        assert_eq!(prefs::read(|p| p.shortcuts.get("settings").cloned()).as_deref(), Some("ctrl+alt+g"), "kept in settings");
        assert!(!rt.state.shortcuts.shown("settings", Some(&keys("ctrl+alt+g"))).is_recording());
        assert!(rt.find("shortcut-reset-settings").is_some(), "keys of mine can be reset");

        // Still held down, the keys just recorded don't run their command: it would put the
        // keyboard on the sheet's tab.
        key(&mut rt, Code::KeyG, 'g', CTRL_ALT, true);
        assert!(rt.presented_focus_key().is_some_and(|at| at.ends_with(&recorder_key("settings"))), "{:?}", rt.presented_focus_key());
        release(&mut rt, Code::KeyG);

        rt.update(|s, _| s.settings_open = false);
        frames(&mut rt);
        key(&mut rt, Code::Comma, ',', CTRL, false);
        assert!(!rt.state.settings_open, "its old keys do nothing now");
        key(&mut rt, Code::KeyG, 'g', CTRL_ALT, false);
        assert!(rt.state.settings_open, "its new keys run it");
    }

    #[test]
    fn keys_another_command_has_are_refused_by_name_and_change_nothing() {
        let _serial = crate::test_support::serial();
        let mut rt = window(on());
        let rows = |rt: &Runtime<App>| -> Vec<[f32; 4]> {
            rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("shortcut-row-"))).map(|e| e.rect).collect()
        };
        let before = rows(&rt);
        click(&mut rt, &recorder_key("find"));
        key(&mut rt, Code::KeyK, 'k', CTRL, false);
        assert!(shows(&rt, "Ctrl+K already runs Filter the List."));
        // The refusal makes its own row taller by its line and the gap over it, and no other:
        // it starts where the field does, clear of it and of the next row's field.
        let after = rows(&rt);
        let grown: Vec<usize> = (0..before.len()).filter(|&i| (after[i][3] - before[i][3]).abs() > 0.5).collect();
        assert_eq!(grown.len(), 1, "one row is taller: {grown:?}");
        assert!((after[grown[0]][3] - before[grown[0]][3] - (NOTE_GAP + NOTE_HEIGHT)).abs() < 0.5, "by a line and its gap");
        let rect = |key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).rect;
        let (note, field, own, next) = (rect("shortcut-note-find"), rect("shortcut-cell-find"), rect("shortcut-row-find"), rect("shortcut-cell-find-next"));
        assert!(
            (note[1] - (field[1] + field[3] + NOTE_GAP)).abs() < 0.5 && (note[0] - field[0]).abs() < 0.5,
            "under the field, from its left edge: {note:?} {field:?}"
        );
        assert!(note[1] + note[3] <= own[1] + own[3] + 0.5, "inside its own row: {note:?} in {own:?}");
        assert!(note[1] + note[3] + NOTE_HEIGHT <= next[1] + 0.5, "and the rows' own gap clear of the next: {note:?} {next:?}");
        assert!(rt.a11y_json().contains("Ctrl+K already runs Filter the List."), "and a screen reader is told");
        assert_eq!(actions::keys_for("find"), Some(keys("ctrl+f")));
        assert!(prefs::read(|p| p.shortcuts.is_empty()));
        release(&mut rt, Code::KeyK);

        // Keys Mrow keeps for the clipboard, a review letter, and any key with no modifier
        // are refused too.
        key(&mut rt, Code::KeyC, 'c', CTRL, false);
        assert!(shows(&rt, "Ctrl+C already runs Copy."));
        release(&mut rt, Code::KeyC);
        key(&mut rt, Code::KeyJ, 'j', Mods::default(), false);
        assert!(shows(&rt, "J already runs Next File."));
        release(&mut rt, Code::KeyJ);
        key(&mut rt, Code::KeyX, 'x', Mods::default(), false);
        assert!(shows(&rt, "Add Ctrl, Alt or Super."));
        release(&mut rt, Code::KeyX);
        assert!(prefs::read(|p| p.shortcuts.is_empty()));

        // Escape ends the recording and leaves the sheet open.
        escape(&mut rt);
        assert!(!rt.state.shortcuts.shown("find", Some(&keys("ctrl+f"))).is_recording());
        assert!(rt.state.settings_open);
        assert!(!shows(&rt, "Add Ctrl, Alt or Super."));
    }

    #[test]
    fn backspace_takes_a_commands_keys_away_and_reset_gives_them_back() {
        let _serial = crate::test_support::serial();
        let mut rt = window(on());
        click(&mut rt, &recorder_key("settings"));
        key(&mut rt, Code::Backspace, '\u{8}', Mods::default(), false);
        release(&mut rt, Code::Backspace);
        assert_eq!(actions::keys_for("settings"), None);
        assert_eq!(prefs::read(|p| p.shortcuts.get("settings").cloned()).as_deref(), Some(""));
        rt.update(|s, _| s.settings_open = false);
        frames(&mut rt);
        key(&mut rt, Code::Comma, ',', CTRL, false);
        assert!(!rt.state.settings_open, "a command without keys answers to none");

        rt.update(|s, _| s.settings_open = true);
        frames(&mut rt);
        click(&mut rt, "shortcut-reset-settings");
        assert_eq!(actions::keys_for("settings"), Some(keys("ctrl+comma")));
        assert!(prefs::read(|p| p.shortcuts.is_empty()), "nothing of mine is left behind");
        assert!(rt.find("shortcut-reset-settings").is_none());
    }

    #[test]
    fn reset_all_takes_a_second_press() {
        let _serial = crate::test_support::serial();
        let mine = [("settings", "ctrl+alt+g"), ("find", "")].map(|(id, keys)| (id.to_string(), keys.to_string()));
        let mut rt = window(Prefs { shortcuts: mine.into(), ..on() });
        click(&mut rt, "shortcuts-reset-all");
        assert!(rt.state.shortcuts.resetting);
        assert_eq!(prefs::read(|p| p.shortcuts.len()), 2, "the first press only asks");
        // Leaving the pane takes the question back.
        rt.update(|s, _| s.settings_tab = Tab::Experimental);
        frames(&mut rt);
        assert!(!rt.state.shortcuts.resetting);
        rt.update(|s, _| s.settings_tab = Tab::Shortcuts);
        frames(&mut rt);

        click(&mut rt, "shortcuts-reset-all");
        click(&mut rt, "shortcuts-reset-all-confirm");
        assert!(prefs::read(|p| p.shortcuts.is_empty()));
        assert!(!rt.state.shortcuts.resetting);
        assert_eq!(actions::keys_for("settings"), Some(keys("ctrl+comma")));
        assert_eq!(actions::keys_for("find"), Some(keys("ctrl+f")));
    }

    #[test]
    fn the_tab_is_there_only_while_custom_shortcuts_is_on() {
        let _serial = crate::test_support::serial();
        let mine: std::collections::BTreeMap<String, String> = [("settings".to_string(), "ctrl+alt+g".to_string())].into();
        // Off: no tab, no pane (the sheet falls back to its first), and my keys count for nothing.
        let mut rt = window(Prefs { shortcuts: mine.clone(), ..Default::default() });
        assert!(rt.find(Tab::Shortcuts.key()).is_none());
        assert!(rt.find(&recorder_key("settings")).is_none());
        rt.update(|s, _| s.settings_open = false);
        frames(&mut rt);
        key(&mut rt, Code::KeyG, 'g', CTRL_ALT, false);
        assert!(!rt.state.settings_open);
        key(&mut rt, Code::Comma, ',', CTRL, false);
        assert!(rt.state.settings_open, "the command's own keys still run it");

        // On: the tab, and the keys kept from before.
        let rt = window(Prefs { shortcuts: mine, ..on() });
        assert!(rt.find(Tab::Shortcuts.key()).is_some());
        assert!(rt.find(&recorder_key("settings")).is_some());
        assert_eq!(actions::keys_for("settings"), Some(keys("ctrl+alt+g")));
    }

    /// What Rune said to the menu bar built again, in the test below.
    static REBUILT: std::sync::Mutex<Option<Result<(), String>>> = std::sync::Mutex::new(None);

    /// Rune takes a new menu bar only from an app that's running, so this goes through its
    /// headless runner, as `platform::rebuild_menu` goes through the window's handle: the menu
    /// with my keys in it replaces the one the app started with. What AppKit then does with it
    /// is beyond a run without a menu bar. Needs a GPU, or a software one, like the scenes.
    #[test]
    fn the_menu_bar_is_built_again_with_my_keys_while_the_app_runs() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs { shortcuts: [("approve".to_string(), "ctrl+shift+y".to_string())].into(), ..on() }));
        let dir = std::env::temp_dir().join(format!("mrow-shortcuts-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (script, tree) = (dir.join("script.json"), dir.join("tree.json"));
        std::fs::write(&script, serde_json::json!([{"t": 0.5, "type": "mark", "name": "end"}]).to_string()).unwrap();
        let args = ["mrow", "--script", script.to_str().unwrap(), "--tree", tree.to_str().unwrap()];
        let app = crate::window_app();
        let (handle, menus) = (app.handle(), app.handle());
        handle.update(move |_, _| {
            let said = menus.set_menu(actions::menu_items()).map_err(|e| format!("{e:?}"));
            let errors = menus.take_menu_errors();
            *REBUILT.lock().unwrap() = Some(if errors.is_empty() { said } else { Err(format!("{errors:?}")) });
        });
        rune::tooling::headless(app, rune::tooling::Args::parse_from(args.map(String::from).to_vec()));
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!(*REBUILT.lock().unwrap(), Some(Ok(())));
    }
}
