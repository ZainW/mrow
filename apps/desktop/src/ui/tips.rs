//! Tips: what a control does, said in a small card under it, with the keys that do the same
//! drawn after the words as keycaps. A tip is Rune's own `El::help`, so the waiting is Rune's;
//! how it looks and how long it waits is rune-kit's compact tooltip, set once for the window
//! ([`look`]): 600 ms for the first, at once for the next within 300 ms of one hiding (a sweep
//! along a row of buttons), at once when the keyboard lands on the control. A press, a key, a
//! scroll or anything that opens over the control hides it until the pointer leaves, and Reduce
//! Motion takes its fade and its scale away.
//!
//! A tip says what the control's face doesn't: a button that is written out has none unless the
//! tip adds its keys.
//!
//! The keyboard landing on a control opens its tip, which suits a button Tab stops on. What the
//! arrow keys move through (a tab, a list's row, a fold's head) would open one at every step, so
//! there the tip is the pointer's alone: [`Tip::for_pointer`] lays it over the control, on a
//! layer that never takes focus.

use rune::{El, HelpLook, KeyPlatform, Shadow, Shortcut, el};
use rune_kit::{Keybind, KeybindMetrics, Kit, TooltipAppearance, TooltipStyle};

use crate::ui::theme::{MEDIUM, ui};

/// The widest a tip grows before its words wrap.
const MAX_WIDTH: f32 = 300.0;

/// How every tip in the window looks and waits: the kit's compact tooltip on the surface and
/// hairline of what else floats (`ui::overlay`), in the 12 points captions are set in, with the
/// command palette's keycaps.
pub fn look(k: &Kit) -> HelpLook {
    let caps = k.metrics.keybind.unwrap_or_else(|| KeybindMetrics::kit(k));
    // The kit's floating shadow rings the card too; the hairline here is the popovers' own.
    let drops: Vec<Shadow> = k.elevation.floating.iter().copied().filter(|s| s.blur > 0.0).collect();
    TooltipStyle::from_kit(k, TooltipAppearance::Compact)
        .fill(k.c.surface_raised)
        .border(1.0, k.c.border_base)
        .font(ui(12.0, MEDIUM).lh(16.0).features("'tnum' 1"))
        .padding(8.0, 5.0)
        .max_width(MAX_WIDTH)
        .shadows(drops)
        .help_look()
        .keycaps(caps.fill.unwrap_or(k.c.layer_03), caps.text_color.unwrap_or(k.c.text_muted), caps.label, false)
        .keycap_shape(caps.height, caps.padding_x, caps.radius, 2.0, 6.0)
}

/// Keys that belong to no command (↩ in a composer, ⌫ on a row), from their accelerator:
/// "enter", "alt+enter", "mod+c". `mod` is ⌘ on macOS and Ctrl elsewhere.
pub fn keys(accelerator: &str) -> Option<Shortcut> {
    Shortcut::parse_on(accelerator, KeyPlatform::current()).ok()
}

/// A shortcut's keycaps as a menu has them, one a key: glyphs on macOS, names elsewhere. They
/// are Rune's menu keycaps, which are this platform's. A scene drawn as a Mac writes keys
/// (`platform::keys_as_mac`) off macOS gets the Mac's instead: the keys a Mac has there
/// (`actions::on_a_mac`), in a Mac's glyphs.
pub fn menu_caps(keys: &Shortcut) -> Vec<String> {
    if cfg!(not(target_os = "macos")) && crate::platform::keys_as_mac() {
        return mac_caps(&crate::ui::actions::on_a_mac(keys));
    }
    keys.menu_keycaps()
}

/// The keys in a line, as a menu writes them ("⇧⌘A", "Ctrl+Shift+A"): what Rune's
/// `Shortcut::menu_display` says, through [`menu_caps`].
pub fn menu_written(keys: &Shortcut) -> String {
    menu_caps(keys).join(if crate::platform::keys_as_mac() { "" } else { "+" })
}

/// A Mac's keycaps for `keys`, which are a Mac's own (⌘ is its `super`): the modifiers in
/// Apple's order, then the key as Rune labels it on macOS. Rune's own labels are the platform's
/// it was built for, so this is how a Mac's are written anywhere else.
fn mac_caps(keys: &Shortcut) -> Vec<String> {
    let said = keys.to_string();
    let mut names: Vec<&str> = said.split('+').collect();
    let key = names.pop().unwrap_or_default();
    let mods = names.into_iter().map(|name| match name {
        "ctrl" => "⌃",
        "alt" => "⌥",
        "shift" => "⇧",
        _ => "⌘",
    });
    let key = match key {
        "enter" => "↩",
        "tab" => "⇥",
        "escape" => "⎋",
        "backspace" => "⌫",
        "delete" => "⌦",
        "home" => "↖",
        "end" => "↘",
        "pageup" => "⇞",
        "pagedown" => "⇟",
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        "space" => "Space",
        "insert" => "Insert",
        "printscreen" => "Print Screen",
        "minus" => "-",
        "equal" => "=",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "semicolon" => ";",
        "quote" => "'",
        "bracketleft" => "[",
        "bracketright" => "]",
        "backslash" => "\\",
        "backquote" => "`",
        // A letter, a digit or a function key.
        key => return mods.map(str::to_string).chain([key.to_uppercase()]).collect(),
    };
    mods.chain([key]).map(str::to_string).collect()
}

/// A shortcut's keycaps, one a key: glyphs on macOS, names elsewhere. They are the menu's
/// ([`menu_caps`]), but for the Return key off macOS, which the rest of Mrow calls Enter
/// ("Ctrl+Enter to post", the palette's own keys).
fn caps(keys: &Shortcut) -> Vec<String> {
    menu_caps(keys).into_iter().map(|cap| if cap == "Return" { "Enter".to_string() } else { cap }).collect()
}

/// A shortcut drawn as keycaps, for a hint on a control's own face (a field's keys at its end, a
/// palette row's, a footer button's): the one way keys are shown to the eye. A screen reader
/// passes them by, so say the keys on the control with `shortcut_hint` or its label.
pub fn keycaps(k: &Kit, keys: &Shortcut) -> El {
    Keybind::new(&caps(keys)).build(k).a11y_hidden()
}

/// Keycaps for keys that are no `Shortcut` (the arrows as a pair, "Esc"), each cap as given.
pub fn keycaps_of(k: &Kit, caps: &[&str]) -> El {
    Keybind::new(caps).build(k).a11y_hidden()
}

/// How wide [`keycaps`] draws `keys`, for a face that shows them only where there's room: each
/// cap its label and the kit's padding, no narrower than it is tall, two points apart.
pub fn keycaps_width(k: &Kit, keys: &Shortcut) -> f32 {
    let m = k.metrics.keybind.unwrap_or_else(|| KeybindMetrics::kit(k));
    let caps = caps(keys);
    let wide: f32 = caps.iter().map(|cap| (rune::text::measure(cap, &[], m.label, None).0 + 2.0 * m.padding_x).max(m.height)).sum();
    wide + 2.0 * caps.len().saturating_sub(1) as f32
}

/// The same keys in a line, as a menu writes them ("⇧⌘A", "Ctrl+Shift+A"), for a screen reader.
pub fn written(keys: &Shortcut) -> String {
    caps(keys).join(if crate::platform::keys_as_mac() { "" } else { "+" })
}

/// One line of a tip: its words, then the keys that do it.
#[derive(Clone)]
struct Row {
    text: String,
    keys: Option<Shortcut>,
}

/// A tip to hang from a control. Its first row is what the control does, with its own keys;
/// further rows say what else is in reach from it ("New line ⌥↩" under a Send button).
#[derive(Clone)]
pub struct Tip {
    rows: Vec<Row>,
}

impl Tip {
    pub fn new(text: impl Into<String>) -> Tip {
        Tip { rows: vec![Row { text: text.into(), keys: None }] }
    }

    /// The keys of the row just written, drawn after its words as this platform's keycaps:
    /// glyphs on macOS, names elsewhere. None draws none.
    pub fn keys(mut self, keys: Option<Shortcut>) -> Tip {
        if let Some(row) = self.rows.last_mut() {
            row.keys = keys;
        }
        self
    }

    /// The keys the command `id` answers to now, which may be my own (Settings → Shortcuts).
    pub fn command(self, id: &str) -> Tip {
        self.keys(crate::ui::actions::keys_for(id))
    }

    /// Another row under the last.
    pub fn row(mut self, text: impl Into<String>) -> Tip {
        self.rows.push(Row { text: text.into(), keys: None });
        self
    }

    /// Hangs the tip from `e`, which already has its label. With keys in it, a screen reader
    /// hears them once: the control's own as its shortcut, and the rest of the tip as its
    /// description, less what its name already says.
    pub fn on(self, e: El) -> El {
        let e = self.said_on(e);
        self.drawn_on(e)
    }

    /// Hangs the tip from `control` for the pointer alone, for a control the arrow keys move
    /// through: the keyboard passing over it opens nothing. What a screen reader is told still
    /// goes on the control. The tip's layer is its last child, so give it after any part of the
    /// control with a tip of its own (use [`Tip::said_on`] and [`Tip::cover`] to place it yourself).
    pub fn for_pointer(self, control: El) -> El {
        let control = self.said_on(control);
        control.child(self.cover())
    }

    /// The tip on a clear layer as large as the control it's made a child of. It takes no focus
    /// and no press, and a screen reader passes it by.
    pub fn cover(self) -> El {
        self.drawn_on(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).a11y_hidden())
    }

    /// What a screen reader is told of the tip, on the control `e` itself: nothing is drawn.
    pub fn said_on(&self, e: El) -> El {
        if self.rows.iter().any(|r| r.keys.is_some()) { self.said(e) } else { e }
    }

    fn drawn_on(self, mut e: El) -> El {
        for (at, row) in self.rows.into_iter().enumerate() {
            e = if at == 0 { e.help(row.text) } else { e.help_row(row.text) };
            if let Some(keys) = row.keys {
                e = e.help_keys(caps(&keys));
            }
        }
        e
    }

    /// What assistive technology is told in place of the tip's words and keycaps run together.
    fn said(&self, e: El) -> El {
        let name = e.label_ref().unwrap_or_default().trim().to_string();
        let mut parts = Vec::new();
        for (at, row) in self.rows.iter().enumerate() {
            let text = if at == 0 { beyond(&row.text, &name) } else { row.text.trim() };
            match &row.keys {
                // Only the first row's keys are the control's own, which its shortcut says.
                Some(keys) if at > 0 => parts.push(format!("{text} {}", written(keys))),
                _ if !text.is_empty() => parts.push(text.to_string()),
                _ => {}
            }
        }
        let e = e.description(parts.join(". "));
        match &self.rows[0].keys {
            Some(keys) => e.shortcut_hint(written(keys)),
            None => e,
        }
    }
}

/// What `text` says that the control's `name` hasn't: nothing when one starts with the other
/// ("Review" on "Review, 2 pending comments"), the rest when it goes on from the name.
fn beyond<'a>(text: &'a str, name: &str) -> &'a str {
    let text = text.trim();
    if name.is_empty() {
        text
    } else if name.starts_with(text) {
        ""
    } else {
        text.strip_prefix(name).map_or(text, |rest| rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ':' | ';')))
    }
}

/// Tips straight onto an element, for the one-row kind.
pub trait Tipped {
    /// `text` in a tip, then `keys` as keycaps.
    fn tip(self, text: impl Into<String>, keys: Option<Shortcut>) -> El;
    /// `text` in a tip, then the keys the command `id` answers to now.
    fn tip_for(self, text: impl Into<String>, id: &str) -> El;
    /// [`Tipped::tip_for`] on a control whose face already says `text`: its tip is there for
    /// the keys, so a command without any leaves the control as it was.
    fn tip_if_keys(self, text: impl Into<String>, id: &str) -> El;
}

impl Tipped for El {
    fn tip(self, text: impl Into<String>, keys: Option<Shortcut>) -> El {
        Tip::new(text).keys(keys).on(self)
    }

    fn tip_for(self, text: impl Into<String>, id: &str) -> El {
        Tip::new(text).command(id).on(self)
    }

    fn tip_if_keys(self, text: impl Into<String>, id: &str) -> El {
        match crate::ui::actions::keys_for(id) {
            Some(keys) => self.tip(text, Some(keys)),
            None => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Key, KeyEvent, Runtime, el, row};

    use super::*;
    use crate::app::App;
    use crate::data::prefs::{self, Prefs};
    use crate::ui::actions;
    use crate::ui::theme::{self, Pal};

    const FRAME: f64 = 1.0 / 60.0;

    /// The window as `main` builds it, on a made-up scene, with `settings` that are never saved.
    /// What Approve's tip says while comments are pending in the review.
    const APPROVE_OPENS: &str = "Opens your review, to send your pending comments with the approval";

    fn window_with(scene: fn(&mut App), settings: Prefs) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(settings));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        wait(&mut rt, 0.5);
        rt
    }

    fn window(scene: fn(&mut App)) -> Runtime<App> {
        window_with(scene, Prefs::default())
    }

    /// Settings with my own keys for commands: "" takes a command's keys away.
    fn my_keys(keys: &[(&str, &str)]) -> Prefs {
        Prefs { experimental_shortcuts: true, shortcuts: keys.iter().map(|(id, keys)| (id.to_string(), keys.to_string())).collect(), ..Prefs::default() }
    }

    fn wait(rt: &mut Runtime<App>, seconds: f64) {
        for _ in 0..(seconds / FRAME).round() as usize {
            rt.frame(FRAME);
        }
    }

    /// Rests the pointer on the element keyed `key`, without waiting.
    fn point_at(rt: &mut Runtime<App>, key: &str) -> (f32, f32) {
        let at = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_move(at.0, at.1);
        rt.frame(FRAME);
        at
    }

    /// The pointer over nothing that has a tip: the card's margin.
    fn point_away(rt: &mut Runtime<App>) {
        rt.pointer_move(700.0, 816.0);
        rt.frame(FRAME);
    }

    /// The words of the tip on screen, its keycaps after them a space apart.
    fn showing(rt: &Runtime<App>) -> Option<String> {
        rt.help_tooltip().map(|(words, _)| words.to_string())
    }

    /// A command's tip as it reads: its title, then each keycap of the keys it answers to now.
    fn reads(title: &str, id: &str) -> String {
        let caps = actions::keys_for(id).map(|keys| keys.menu_keycaps()).unwrap_or_default();
        std::iter::once(title.to_string()).chain(caps).collect::<Vec<_>>().join(" ")
    }

    fn element(rt: &Runtime<App>, key: &str) -> rune::ElementInfo {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).unwrap_or_else(|| panic!("no element {key}"))
    }

    /// What a screen reader is given for the element keyed `key`: its description and shortcut.
    fn heard(rt: &Runtime<App>, key: &str) -> (Option<String>, Option<String>) {
        let tree = rt.accessibility_tree();
        let node = tree.nodes.iter().map(|(_, n)| n).find(|n| n.author_id() == Some(key)).unwrap_or_else(|| panic!("no node {key}"));
        (node.description().map(str::to_string), node.keyboard_shortcut().map(str::to_string))
    }

    #[test]
    fn the_look_is_the_kits_timing_on_mrows_floating_surface_in_every_theme() {
        let themes = theme::theme_options(true).into_iter().map(|t| (true, t.0)).chain(theme::theme_options(false).into_iter().map(|t| (false, t.0)));
        for (dark, id) in themes {
            let p = theme::pal_for(dark, id);
            let l = look(&p.kit());
            assert_eq!((l.fill, l.ink, l.ring), (p.elevated, p.text, Some((1.0, p.line))), "{id}");
            assert_eq!(l.key.ink, p.secondary, "{id}: a keycap is quieter than the words");
            // rune-kit's compact tooltip: 600 ms, at once within 300 ms of the last one hiding
            // and on keyboard focus, in over 120 ms from 96% and out over 80 ms.
            assert_eq!((l.delay, l.skip, l.on_focus), (Some(0.6), 0.3, true), "{id}");
            assert_eq!((l.fade, l.fade_scale), ([0.12, 0.08], 0.96), "{id}");
            assert_eq!((l.font.size, l.max_w, l.radius), (12.0, Some(MAX_WIDTH), 6.0), "{id}");
            assert!(!l.key.upper, "{id}: keycaps read as the palette's do");
        }
        assert_ne!(look(&Pal::new(true).kit()).fill, look(&Pal::new(false).kit()).fill);
    }

    #[test]
    fn a_tip_opens_after_its_delay_and_not_before() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        point_at(&mut rt, "refresh");
        wait(&mut rt, 0.55);
        assert_eq!(showing(&rt), None, "550 ms in, the pointer may only be passing");
        wait(&mut rt, 0.1);
        assert_eq!(showing(&rt), Some(reads("Refresh", "refresh")));
        // It hangs under its button, inside the window.
        let (_, tip) = rt.help_tooltip().unwrap();
        let button = element(&rt, "refresh").rect;
        assert!(tip[1] >= button[1] + button[3] && tip[0] >= 8.0, "{tip:?} under {button:?}");
        point_away(&mut rt);
        assert_eq!(showing(&rt), None, "leaving closes it at once");
    }

    #[test]
    fn the_next_button_along_shows_its_tip_at_once_and_a_pause_brings_the_wait_back() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        point_at(&mut rt, "refresh");
        wait(&mut rt, 0.7);
        assert!(showing(&rt).is_some());
        point_at(&mut rt, "toggle-sidebar");
        assert_eq!(showing(&rt), Some(reads("Toggle Sidebar", "sidebar")), "its neighbour, with no wait");
        // Across the gap to the far end of the header, inside 300 ms of the last one hiding.
        point_away(&mut rt);
        wait(&mut rt, 0.2);
        point_at(&mut rt, "more");
        assert_eq!(showing(&rt).as_deref(), Some("More"), "still warm");
        // Past it, a tip waits again.
        point_away(&mut rt);
        wait(&mut rt, 0.4);
        point_at(&mut rt, "refresh");
        wait(&mut rt, 0.3);
        assert_eq!(showing(&rt), None, "cold again: the full wait");
        wait(&mut rt, 0.4);
        assert!(showing(&rt).is_some());
    }

    #[test]
    fn keycaps_are_the_keys_the_command_answers_to_now() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        assert_eq!(element(&rt, "refresh").help.as_deref(), Some(if cfg!(target_os = "macos") { "Refresh ⌘ R" } else { "Refresh Ctrl R" }));

        // Keys of my own show in place of the command's.
        rt = window_with(crate::scene_to_review, my_keys(&[("refresh", "ctrl+alt+g")]));
        let mine = actions::keys_for("refresh").expect("my keys");
        assert_eq!(mine.to_string(), "ctrl+alt+g");
        point_at(&mut rt, "refresh");
        wait(&mut rt, 0.7);
        assert_eq!(showing(&rt), Some(format!("Refresh {}", mine.menu_keycaps().join(" "))));
        assert_eq!(heard(&rt, "refresh"), (None, Some(mine.menu_display())), "said once, as its shortcut");

        // With its keys taken away, an icon keeps its title and a button written out has no tip.
        rt = window_with(crate::scene_to_review, my_keys(&[("refresh", ""), ("mode-1", ""), ("approve", "")]));
        assert_eq!(element(&rt, "refresh").help.as_deref(), Some("Refresh"));
        assert_eq!(heard(&rt, "refresh").1, None);
        assert_eq!(element(&rt, "mode-0").help, Some(reads("To review", "mode-0")), "its face says To review; its tip adds the keys");
        assert_eq!(element(&rt, "mode-1").help, None, "Reviewed is written on it, and there are no keys to add");
        // The fixture's review has comments pending, so Approve opens it: its tip says that, keys or none.
        assert_eq!(element(&rt, "approve").help.as_deref(), Some(APPROVE_OPENS));
        point_at(&mut rt, "refresh");
        wait(&mut rt, 0.7);
        assert_eq!(showing(&rt).as_deref(), Some("Refresh"));
    }

    #[test]
    fn no_tip_opens_under_a_menu_a_panel_or_a_sheet() {
        let _serial = crate::test_support::serial();
        // The More menu, from its own button: the press hides the tip, and the menu keeps it hidden.
        let mut rt = window(crate::scene_to_review);
        let at = point_at(&mut rt, "more");
        wait(&mut rt, 0.7);
        assert_eq!(showing(&rt).as_deref(), Some("More"));
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        wait(&mut rt, 1.0);
        assert!(rt.state.popup.is_some(), "the menu is open");
        assert_eq!(showing(&rt), None, "the button under its own menu says nothing");
        point_at(&mut rt, "refresh");
        wait(&mut rt, 1.0);
        assert_eq!(showing(&rt), None, "nor does anything else behind the menu");

        for (scene, what) in
            [(crate::scene_inbox as fn(&mut App), "the inbox panel"), (crate::scene_settings, "the settings sheet"), (crate::scene_palette, "the palette")]
        {
            rt = window(scene);
            point_at(&mut rt, "refresh");
            wait(&mut rt, 1.0);
            assert_eq!(showing(&rt), None, "behind {what}");
        }

        // A reviewer's hover card says what their picture's tip would: the tip never joins it.
        rt = window(crate::scene_hover_person);
        let anchor = crate::ui::hover::person_key("reviewer-tomas.v");
        assert_eq!(element(&rt, &anchor).help, None);
        point_at(&mut rt, &anchor);
        wait(&mut rt, 1.0);
        assert_eq!(showing(&rt), None, "under the hover card");
    }

    #[test]
    fn a_press_hides_the_tip_until_the_pointer_has_left() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        let at = point_at(&mut rt, "toggle-sidebar");
        wait(&mut rt, 0.7);
        assert!(showing(&rt).is_some());
        rt.pointer_down(at.0, at.1);
        rt.frame(FRAME);
        assert_eq!(showing(&rt), None, "gone on the way down, before the release acts");
        rt.pointer_up(at.0, at.1);
        wait(&mut rt, 1.0);
        assert_eq!(showing(&rt), None, "and it stays away while the pointer rests there");
        point_away(&mut rt);
        wait(&mut rt, 0.5);
        point_at(&mut rt, "refresh");
        wait(&mut rt, 0.7);
        assert!(showing(&rt).is_some(), "back after leaving");
        // A key hides it too.
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(FRAME);
        assert_eq!(showing(&rt), None);
    }

    #[test]
    fn the_keyboard_landing_on_a_button_shows_its_tip_at_once() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        rt.key(KeyEvent::from(Key::Tab));
        rt.frame(FRAME);
        rt.frame(FRAME);
        assert_eq!(rt.presented_focus_key(), Some("toggle-sidebar"));
        assert_eq!(showing(&rt), Some(reads("Toggle Sidebar", "sidebar")), "no wait for the keyboard");
        rt.key(KeyEvent::from(Key::Tab));
        rt.frame(FRAME);
        rt.frame(FRAME);
        assert_eq!(showing(&rt), Some(reads("Refresh", "refresh")), "and it follows the focus");
    }

    #[test]
    fn the_keyboard_moving_down_a_list_opens_no_tip_under_each_row() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes_tree_cursor);
        let on_a_row = |rt: &Runtime<App>| rt.presented_focus_key().is_some_and(|key| key.starts_with("file-entry-") || key.starts_with("folder-"));
        assert!(on_a_row(&rt), "{:?}", rt.presented_focus_key());
        wait(&mut rt, 0.2);
        assert_eq!(showing(&rt), None);
        for _ in 0..3 {
            rt.key(KeyEvent::from(Key::Down));
            wait(&mut rt, 0.1);
            assert!(on_a_row(&rt));
            assert_eq!(showing(&rt), None, "on {:?}", rt.presented_focus_key());
        }
        // The pointer resting on a name in a folder still says where the file is; a name that
        // is the whole path has nothing to add.
        let named = |rt: &Runtime<App>, path: &str| {
            rt.elements().into_iter().find(|e| e.role == "treeitem" && e.accessible_name.as_deref() == Some(path)).unwrap_or_else(|| panic!("no row {path}"))
        };
        for (row, tip) in [(named(&rt, "src/export/cursor.rs"), true), (named(&rt, "Cargo.toml"), false)] {
            let path = row.accessible_name.clone().expect("its path");
            rt.pointer_move(700.0, 816.0);
            wait(&mut rt, 0.5);
            rt.pointer_move(row.rect[0] + row.rect[2] / 2.0, row.rect[1] + row.rect[3] / 2.0);
            wait(&mut rt, 0.7);
            assert_eq!(showing(&rt), tip.then_some(path.clone()), "{path}");
        }
    }

    /// Takes the pointer away long enough for the next tip to wait in full, then rests it at a
    /// point until a tip there would be up.
    fn rest_at(rt: &mut Runtime<App>, x: f32, y: f32) {
        point_away(rt);
        wait(rt, 0.5);
        rt.pointer_move(x, y);
        wait(rt, 0.7);
    }

    fn press(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent::from(key));
        wait(rt, 0.2);
    }

    /// The key of the element the keyboard is on, when it shows where it is.
    fn keyboard_on(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.focused && e.focus_visible).and_then(|e| e.key)
    }

    /// Two kept tabs and a third request previewed after them.
    fn two_tabs_and_a_preview(s: &mut App) {
        crate::scene_tabs(s);
        let third = s.store.visible_items()[2].id.clone();
        s.store.select(Some(third));
    }

    #[test]
    fn the_arrows_among_the_headers_tabs_open_no_tip_and_the_pointer_still_does() {
        let _serial = crate::test_support::serial();
        // The strip Mrow draws, then Rune's, which the experiment that reorders tabs draws.
        for reorder in [false, true] {
            let mut rt = window_with(two_tabs_and_a_preview, Prefs { experimental_tab_reorder: reorder, ..Prefs::default() });
            let tab = |id: &str| if reorder { format!("t-{id}") } else { format!("tab-{id}") };
            let kept = rt.state.store.tabs.clone();
            let preview = rt.state.store.selected_id.clone().expect("a preview");
            let reference = |rt: &Runtime<App>, id: &str| rt.state.store.item(id).expect("the request").full_reference();
            assert_eq!(kept.len(), 2);

            let first = tab(&kept[0]);
            rt.update(move |_, tx| tx.focus(first.clone(), true));
            wait(&mut rt, 0.3);
            assert_eq!(keyboard_on(&rt), Some(tab(&kept[0])), "reorder: {reorder}");
            assert_eq!(showing(&rt), None, "the keyboard on a tab opens nothing");
            for id in [&kept[1], &preview] {
                press(&mut rt, Key::Right);
                assert_eq!(keyboard_on(&rt), Some(tab(id)));
                assert_eq!(showing(&rt), None, "nor does an arrow to the next, reorder: {reorder}");
            }

            // The pointer on a tab's words: where the request lives, and under a preview how to keep it.
            let at = element(&rt, &tab(&kept[1])).rect;
            rest_at(&mut rt, at[0] + at[2] - 24.0, at[1] + at[3] / 2.0);
            assert_eq!(showing(&rt), Some(reference(&rt, &kept[1])), "reorder: {reorder}");
            let at = element(&rt, &tab(&preview)).rect;
            rest_at(&mut rt, at[0] + at[2] - 24.0, at[1] + at[3] / 2.0);
            assert_eq!(showing(&rt), Some(format!("{}\nDouble-click to keep it open {}", reference(&rt, &preview), reads("", "keep").trim())));
            assert_eq!(heard(&rt, &tab(&preview)).0, Some(format!("Double-click to keep it open {}", written(&actions::keys_for("keep").unwrap()))));
            // On the close button, its own tip is the one on top.
            rest_at(&mut rt, at[0] + 14.0, at[1] + 14.0);
            assert_eq!(showing(&rt).as_deref(), Some("Close Preview"));
            let at = element(&rt, &tab(&kept[0])).rect;
            rest_at(&mut rt, at[0] + 14.0, at[1] + 14.0);
            assert_eq!(showing(&rt), Some(reads("Close Tab", "close-tab")), "reorder: {reorder}");
        }
    }

    #[test]
    fn the_arrows_among_a_reviews_tabs_open_no_tip_and_the_pointer_shows_their_keys() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        rt.update(|_, tx| tx.focus("tab-0", true));
        wait(&mut rt, 0.3);
        assert_eq!(keyboard_on(&rt).as_deref(), Some("tab-0"));
        assert_eq!(showing(&rt), None);
        press(&mut rt, Key::Right);
        assert_eq!(keyboard_on(&rt).as_deref(), Some("tab-1"));
        assert_eq!(showing(&rt), None, "the arrow switched the tab and opened no tip over it");
        let at = element(&rt, "tab-2").rect;
        rest_at(&mut rt, at[0] + at[2] / 2.0, at[1] + at[3] / 2.0);
        assert_eq!(showing(&rt), Some(reads("Conversation", "go-conversation")));
        assert_eq!(heard(&rt, "tab-2").1, actions::keys_for("go-conversation").map(|keys| written(&keys)), "and a reader has the keys from the tab");
    }

    #[test]
    fn the_arrows_down_the_queue_open_no_tip_on_a_folds_head() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_waiting);
        rt.update(|_, tx| tx.focus("queue", true));
        wait(&mut rt, 0.3);
        let mut heads = 0;
        for _ in 0..12 {
            press(&mut rt, Key::Down);
            heads += usize::from(keyboard_on(&rt).as_deref() == Some(crate::ui::sidebar::HEAD));
            assert_eq!(showing(&rt), None, "on {:?}", keyboard_on(&rt));
        }
        assert!(heads >= 2, "the arrows stood on both folds' heads: {heads}");
        // Left and Right on a head are what its tip names: the pointer is shown them.
        for (row, open) in [("waiting", rt.state.store.waiting_open), ("snoozed", rt.state.store.snoozed_open)] {
            let (x, y) = rt.find(&format!("{row}/{}", crate::ui::sidebar::HEAD)).unwrap_or_else(|| panic!("{row} has a head"));
            rest_at(&mut rt, x, y);
            let said = if open { format!("Hide them {}", caps_of("left")) } else { format!("Show them {}", caps_of("right")) };
            assert_eq!(showing(&rt), Some(said), "{row}");
        }
    }

    #[test]
    fn a_stacks_head_under_the_keyboard_opens_no_tip() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_mine_stack);
        rt.update(|_, tx| tx.focus("queue", true));
        wait(&mut rt, 0.3);
        let mut heads = 0;
        for _ in 0..12 {
            press(&mut rt, Key::Down);
            heads += usize::from(keyboard_on(&rt).as_deref() == Some(crate::ui::sidebar::HEAD));
            assert_eq!(showing(&rt), None, "on {:?}", keyboard_on(&rt));
        }
        assert!(heads >= 1, "the arrows stood on a stack's head");
        let head = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(crate::ui::sidebar::HEAD) && e.visible[3] > 0.0).expect("a head");
        rest_at(&mut rt, head.rect[0] + head.rect[2] / 2.0, head.rect[1] + head.rect[3] / 2.0);
        assert!(showing(&rt).is_some_and(|tip| tip.starts_with("Show") || tip.starts_with("Fold")), "{:?}", showing(&rt));
    }

    #[test]
    fn a_panes_divider_tells_the_keyboard_its_keys_and_the_pointer_its_gestures() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask);
        for key in ["sidebar-resize", "ask-resize"] {
            point_away(&mut rt);
            rt.update(move |_, tx| tx.focus(key, true));
            wait(&mut rt, 0.3);
            assert_eq!(keyboard_on(&rt).as_deref(), Some(key));
            assert_eq!(showing(&rt), Some(format!("Resize with the arrow keys\nDefault width {}", caps_of("enter"))), "{key}");
            let inside = |rt: &Runtime<App>| {
                let (_, tip) = rt.help_tooltip().expect("a tip");
                tip[0] >= 0.0 && tip[1] >= 0.0 && tip[0] + tip[2] <= 1240.0 && tip[1] + tip[3] <= 820.0
            };
            assert!(inside(&rt), "{key}: {:?}", rt.help_tooltip());
            assert_eq!(heard(&rt, key), (Some(format!("Resize with the arrow keys. Default width {}", keys_said("enter").unwrap())), None));
            // The keyboard elsewhere, the pointer resting on it.
            rt.update(|_, tx| tx.focus("queue", true));
            let at = element(&rt, key).rect;
            rest_at(&mut rt, at[0] + at[2] / 2.0, at[1] + at[3] / 2.0);
            assert_eq!(showing(&rt).as_deref(), Some("Drag to resize\nDouble-click for the default width"), "{key}");
            assert!(inside(&rt), "{key}: {:?}", rt.help_tooltip());
        }
    }

    #[test]
    fn reduce_motion_shows_a_tip_whole_in_its_first_frame() {
        let _serial = crate::test_support::serial();
        for reduced in [false, true] {
            let mut rt = window(crate::scene_to_review);
            rt.set_system_reduced_motion(reduced);
            rt.frame(FRAME);
            point_at(&mut rt, "refresh");
            wait(&mut rt, 0.6);
            // The frame it opens in, and the one after: growing from 96% unless motion is reduced.
            rt.frame(FRAME);
            assert!(showing(&rt).is_some());
            assert_eq!(rt.core().tooltip_fading(), !reduced, "reduced: {reduced}");
        }
    }

    #[test]
    fn a_screen_reader_hears_a_tips_keys_once() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        let keys = |id: &str| actions::keys_for(id).map(|keys| keys.menu_display());
        // An icon button's tip is its name over again: only its keys are added.
        assert_eq!(heard(&rt, "refresh"), (None, keys("refresh")));
        assert_eq!(heard(&rt, "toggle-sidebar"), (None, keys("sidebar")));
        // Written out, with their keys on their face or in their tip.
        assert_eq!(heard(&rt, "search"), (Some("Find a merge request or run a command".into()), keys("palette")));
        assert_eq!(heard(&rt, "mode-0"), (None, keys("mode-0")));
        assert_eq!(heard(&rt, "review-button"), (None, keys("review")));
        assert_eq!(heard(&rt, "tab-1"), (None, keys("go-changes")));
        // With comments pending, Approve's tip says more than its name: that stays its description.
        assert_eq!(heard(&rt, "approve"), (Some(APPROVE_OPENS.to_string()), keys("approve")));
        // No keys: nothing claims any.
        assert_eq!(heard(&rt, "more").1, None);

        // A tip that says more than the name stays the description, without its keys in it.
        rt = window(crate::scene_ask);
        assert_eq!(heard(&rt, "ask-model"), (Some("Choose the model and effort".into()), keys("choose-model")));
        // The composer's own keys: Send's are its shortcut, and the row under it is described.
        let (described, shortcut) = heard(&rt, "ask-send");
        assert_eq!(shortcut, keys_said("enter"));
        assert_eq!(described, Some(format!("New line {}", keys_said("alt+enter").unwrap())));
        assert_eq!(element(&rt, "ask-send").help, Some(format!("Send {}\nNew line {}", caps_of("enter"), caps_of("alt+enter"))));
    }

    fn keys_said(accelerator: &str) -> Option<String> {
        keys(accelerator).map(|keys| written(&keys))
    }

    /// The keycaps of `accelerator` as a tip's words carry them, a space apart.
    fn caps_of(accelerator: &str) -> String {
        caps(&keys(accelerator).expect("keys")).join(" ")
    }

    #[test]
    fn keycaps_are_glyphs_on_the_mac_and_mrows_names_elsewhere() {
        let of = |accelerator: &str| caps(&keys(accelerator).expect("keys"));
        if cfg!(target_os = "macos") {
            assert_eq!(of("mod+shift+a"), ["⇧", "⌘", "A"]);
            assert_eq!(of("alt+enter"), ["⌥", "↩"]);
            assert_eq!(keys_said("mod+shift+a").as_deref(), Some("⇧⌘A"));
        } else {
            assert_eq!(of("mod+shift+a"), ["Ctrl", "Shift", "A"]);
            assert_eq!(of("alt+enter"), ["Alt", "Enter"], "Enter, as the hints beside the comment boxes say it");
            assert_eq!(of("escape"), ["Esc"]);
            assert_eq!(of("backspace"), ["Backspace"]);
            assert_eq!(keys_said("mod+shift+a").as_deref(), Some("Ctrl+Shift+A"));
            assert_eq!(keys_said("alt+enter").as_deref(), Some("Alt+Enter"));
        }
        assert_eq!(keys("not a key"), None);
    }

    /// A scene as a recording asks for it with `MROW_SCENE_KEYS`, until this is dropped: a test
    /// run on one thread leaves the next test's keys as the platform's.
    #[cfg(not(target_os = "macos"))]
    struct SceneKeys;

    #[cfg(not(target_os = "macos"))]
    impl SceneKeys {
        fn asked(headless: bool, value: &str) -> SceneKeys {
            crate::platform::scene_keys(headless, Some(value));
            SceneKeys
        }
    }

    #[cfg(not(target_os = "macos"))]
    impl Drop for SceneKeys {
        fn drop(&mut self) {
            crate::platform::scene_keys(false, None);
        }
    }

    /// Release media is recorded wherever the release is made, and is always for the public,
    /// who know the keys as a Mac writes them.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_headless_scene_asked_to_writes_keys_as_a_mac_does_and_answers_to_the_same_ones() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_to_review);
        assert_eq!(heard(&rt, "review-button").1.as_deref(), Some("Ctrl+Shift+R"), "as this platform writes them, unasked");
        assert_eq!(element(&rt, "refresh").help.as_deref(), Some("Refresh Ctrl R"));
        let answers = actions::keys_for("review");

        let _keys = SceneKeys::asked(true, "mac");
        let mut rt = window(crate::scene_to_review);
        assert_eq!(heard(&rt, "review-button").1.as_deref(), Some("⇧⌘R"));
        assert_eq!(element(&rt, "refresh").help.as_deref(), Some("Refresh ⌘ R"), "a tip's keycaps");
        assert_eq!(actions::keys_label("approve"), "⇧⌘A");
        assert_eq!(crate::ui::components::keys("⌘↩ to post"), "⌘↩ to post", "a hint written by hand");
        // The keys a Mac has, which aren't always this platform's with ⌘ for Ctrl.
        assert_eq!(actions::keys_label("account-all"), "⌃0", "Alt+0 here");
        assert_eq!(actions::keys_label("mode-0"), "⌘1", "Ctrl+1 here, which is an account's on a Mac");
        let of = |accelerator: &str| caps(&keys(accelerator).expect("keys"));
        assert_eq!(of("mod+shift+enter"), ["⇧", "⌘", "↩"], "Approve, in a review");
        assert_eq!(of("alt+enter"), ["⌥", "↩"]);
        assert_eq!(of("ctrl+tab"), ["⌃", "⇥"], "Mrow keeps ⌃Tab on a Mac too");
        assert_eq!(of("ctrl+alt+comma"), ["⌥", "⌘", ","], "keys of my own trade Ctrl for ⌘");
        assert_eq!(
            (of("escape"), of("backspace"), of("shift+n"), of("v")),
            (vec!["⎋".to_string()], vec!["⌫".to_string()], vec!["⇧".to_string(), "N".to_string()], vec!["V".to_string()])
        );

        // Only the writing: the command answers to the keys it did, and Ctrl+S still runs it.
        assert_eq!(actions::keys_for("review"), answers);
        let shown = rt.state.sidebar_visible;
        rt.key(KeyEvent { key: Key::Text("s".into()), mods: rune::Mods { ctrl: true, cmd: true, ..Default::default() } });
        wait(&mut rt, 0.5);
        assert_eq!(rt.state.sidebar_visible, !shown, "Ctrl+S, whatever the picture says");
    }

    /// A window a person works in must show the keys it answers to, whatever its environment.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn only_a_headless_run_asking_for_a_macs_keys_gets_them() {
        let _serial = crate::test_support::serial();
        for (headless, value) in [(false, "mac"), (true, "linux"), (true, "")] {
            let _keys = SceneKeys::asked(headless, value);
            assert!(!crate::platform::keys_as_mac(), "{headless} {value:?}");
            let rt = window(crate::scene_to_review);
            assert_eq!(heard(&rt, "review-button").1.as_deref(), Some("Ctrl+Shift+R"), "{headless} {value:?}");
            assert_eq!(element(&rt, "refresh").help.as_deref(), Some("Refresh Ctrl R"), "{headless} {value:?}");
            assert_eq!(actions::keys_label("account-all"), "Alt+0", "{headless} {value:?}");
        }
        crate::platform::scene_keys(false, None);
        assert!(!crate::platform::keys_as_mac(), "nor a run that asked for nothing");
    }

    /// A tip on each kind of name, for what the reader is told.
    fn tipped(_: &(), _: &mut rune::Cx<()>) -> El {
        let key = |accelerator| keys(accelerator);
        row()
            .child(el().key("same").role("button").label("Approve").tip("Approve", key("mod+shift+a")))
            .child(el().key("longer-name").role("button").label("Review, 2 pending comments").tip("Review", key("mod+shift+r")))
            .child(el().key("goes-on").role("button").label("!214").tip("!214. Double-click to keep it open", key("mod+t")))
            .child(el().key("says-more").role("button").label("Viewed").tip("Mark as viewed and fold the file", key("v")))
            .child(el().key("no-keys").role("button").label("Viewed").tip("Mark as viewed", None))
            .child(Tip::new("Switch account").row("GitLab").keys(key("alt+1")).row("GitHub").on(el().key("rows").role("button").label("Account: GitLab")))
    }

    #[test]
    fn a_tips_words_describe_its_control_less_what_its_name_says() {
        let mut rt = Runtime::new((), tipped, (640.0, 120.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let tree = rt.accessibility_tree();
        let heard = |key: &str| {
            let node = tree.nodes.iter().map(|(_, n)| n).find(|n| n.author_id() == Some(key)).unwrap_or_else(|| panic!("no node {key}"));
            (node.description().map(str::to_string), node.keyboard_shortcut().map(str::to_string))
        };
        assert_eq!(heard("same"), (None, keys_said("mod+shift+a")));
        assert_eq!(heard("longer-name"), (None, keys_said("mod+shift+r")));
        assert_eq!(heard("goes-on"), (Some("Double-click to keep it open".into()), keys_said("mod+t")));
        assert_eq!(heard("says-more"), (Some("Mark as viewed and fold the file".into()), keys_said("v")));
        // Without keys a tip is Rune's own, which describes its element.
        assert_eq!(heard("no-keys"), (Some("Mark as viewed".into()), None));
        // Keys on a later row are another control's: written out, and never this one's shortcut.
        assert_eq!(heard("rows"), (Some(format!("Switch account. GitLab {}. GitHub", keys_said("alt+1").unwrap())), None));
        let help = |key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.help);
        assert_eq!(help("rows"), Some(format!("Switch account\nGitLab {}\nGitHub", caps_of("alt+1"))));
        assert_eq!(help("same"), Some(format!("Approve {}", caps_of("mod+shift+a"))));
    }

    #[test]
    fn beyond_is_what_a_tip_adds_to_a_name() {
        assert_eq!(beyond("Refresh", "Refresh"), "");
        assert_eq!(beyond("Review", "Review, 2 pending comments"), "");
        assert_eq!(beyond("!214\nDouble-click to keep it open", "!214"), "Double-click to keep it open");
        assert_eq!(beyond("Choose the model and effort", "Model"), "Choose the model and effort");
        assert_eq!(beyond(" Stop ", ""), "Stop");
    }
}
