//! Mrow's colours, type and measurements: warm paper in light mode, neutral ink in dark mode,
//! with one clay accent. Started from the Swift app's `Palette` and `Theme`; tertiary text is
//! lighter (dark) and darker (light) than there, to read at 12 points.

use std::cell::RefCell;
use std::rc::Rc;

use rune::color::hex;
use rune::tok::{Family, TextStyle};
use rune::{Color, Shadow};
use rune_kit::{BadgeMetrics, DialogMetrics, FindHighlightColors, Kit, PaletteSeed, PopoverMetrics, ProgressMetrics, Radius, SegmentedLook, StateColors};

use super::rex_themes::{self, RexTheme, Rgba};

/// The strip across the top of the window with the window buttons and actions.
pub const HEADER_HEIGHT: f32 = 40.0;
/// The margin between the card and the window's edges.
pub const GUTTER: f32 = 8.0;
pub const CARD_RADIUS: f32 = 12.0;
/// A sheet's corners, which what it holds along its edges follows.
pub const SHEET_RADIUS: f32 = 12.0;
/// Room for the close, minimise and zoom buttons at the left of the header. Elsewhere the
/// system draws its own title bar, so the header starts at the gutter.
pub const TRAFFIC_LIGHTS_WIDTH: f32 = if cfg!(target_os = "macos") { 76.0 } else { 8.0 };
/// The widest the merge request's text column gets.
pub const READING_WIDTH: f32 = 640.0;
/// An action button: Approve, Post, Merge.
pub const ACTION_HEIGHT: f32 = 30.0;
/// A borderless button in the window's chrome.
pub const CHROME_HEIGHT: f32 = 28.0;
/// A progress bar's track.
pub const BAR_HEIGHT: f32 = 4.0;

/// How many palettes keep their kit: light and dark, before and after a change of theme.
const KITS_KEPT: usize = 4;

thread_local! {
    /// The kits built so far, newest first.
    static KITS: RefCell<Vec<(Pal, Rc<Kit>)>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pal {
    pub dark: bool,
    /// The window itself: sidebar, header and the margin around the card.
    pub chrome: Color,
    /// The card the merge request sits on.
    pub paper: Color,
    /// Things that float: the active tab, menus, sheets.
    pub elevated: Color,
    /// Recessed areas inside the paper, like code and diffs.
    pub well: Color,
    pub text: Color,
    pub secondary: Color,
    pub tertiary: Color,
    /// Hairlines between surfaces.
    pub line: Color,
    /// Lines that need to read as structure, like table rules.
    pub strong_line: Color,
    pub hover: Color,
    pub selected: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub green: Color,
    pub red: Color,
    pub amber: Color,
    pub blue: Color,
    pub added_line: Color,
    /// Removed lines' counts and glyphs: the diff's own orange-red, apart from `red`'s failures.
    pub removed: Color,
    pub removed_line: Color,
    pub added_word: Color,
    pub removed_word: Color,
}

fn c(s: &str) -> Color {
    hex(s).expect("palette colour")
}

/// The light theme's warm near-black at an opacity.
fn ink(a: f32) -> Color {
    c("#3C2D1E").alpha(a)
}

/// White at an opacity, for lifting a dark surface.
pub fn glow(a: f32) -> Color {
    c("#FFFFFF").alpha(a)
}

impl Pal {
    /// The row of a line changed in place (Inline): the removed and added colours as one.
    pub fn merged_line(&self) -> Color {
        let m = self.removed_line.mix(self.added_line, 0.5);
        m.alpha((m.a * 1.3).min(1.0))
    }

    pub fn new(dark: bool) -> Pal {
        let pick = |l: &str, d: &str| if dark { c(d) } else { c(l) };
        Pal {
            dark,
            chrome: pick("#F3F1EB", "#131313"),
            paper: pick("#FDFCF9", "#1B1B1B"),
            elevated: pick("#FFFFFF", "#242424"),
            well: pick("#F5F3ED", "#161616"),
            text: pick("#1E1C19", "#ECECEC"),
            secondary: pick("#5E5951", "#A3A3A3"),
            tertiary: pick("#716B62", "#8E8E8E"),
            line: if dark { glow(0.08) } else { ink(0.1) },
            strong_line: if dark { glow(0.14) } else { ink(0.16) },
            hover: if dark { glow(0.05) } else { ink(0.05) },
            selected: if dark { glow(0.12) } else { ink(0.12) },
            accent: pick("#A64B26", "#E08A66"),
            accent_soft: if dark { c("#E08A66").alpha(0.16) } else { c("#B95A33").alpha(0.12) },
            green: pick("#3F7D4E", "#7BC48D"),
            red: pick("#B34157", "#F16F87"),
            amber: pick("#9A6B12", "#D9AE5C"),
            blue: pick("#3C6A9E", "#86AEDB"),
            added_line: if dark { c("#5FBF77").alpha(0.11) } else { c("#3F9A55").alpha(0.11) },
            removed: pick("#B4443A", "#E5847A"),
            removed_line: if dark { c("#E5655A").alpha(0.11) } else { c("#C9483C").alpha(0.09) },
            added_word: if dark { c("#5FBF77").alpha(0.22) } else { c("#3F9A55").alpha(0.22) },
            removed_word: if dark { c("#E5655A").alpha(0.22) } else { c("#C9483C").alpha(0.2) },
        }
    }

    /// rune-kit's components (buttons, menus, inputs, switches) in Mrow's colours and
    /// measurements. Built once per palette and shared: a view asks for it as often as it likes.
    pub fn kit(&self) -> Rc<Kit> {
        KITS.with(|kits| {
            let mut kits = kits.borrow_mut();
            if let Some((_, k)) = kits.iter().find(|(p, _)| p == self) {
                return k.clone();
            }
            let k = Rc::new(self.build_kit());
            // Light and dark of the theme in use, and the ones before a change of theme.
            kits.truncate(KITS_KEPT - 1);
            kits.insert(0, (*self, k.clone()));
            k
        })
    }

    /// Behind selected text, as rune-kit's Markdown draws it: Rune's own is a white wash, which
    /// can't be seen on a light theme. Every `selectable` text here sets it.
    pub fn selection(&self) -> Color {
        self.accent.alpha(0.3)
    }

    /// [`Self::selection`] for text in a quieter ink than `text`, which has no contrast to spare
    /// for a highlight under it: while it's selected, it takes the ink of ordinary text.
    pub fn quiet_selection(&self) -> rune::SelectionStyle {
        rune::SelectionStyle::new(self.selection()).ink(self.text).inactive(self.selection(), Some(self.text))
    }

    /// What dims the window behind a sheet. On a dark theme it's black, as a shadow is. On a light
    /// one it's the theme's own ink: black takes a warm paper to a green-grey, and the ink, which
    /// is the paper's hue at its darkest, dims it to a deeper shade of itself.
    pub fn scrim(&self) -> Color {
        if self.dark { shade(0.25) } else { self.text.alpha(0.3) }
    }

    fn build_kit(&self) -> Kit {
        let mut k = Kit::from_palette(PaletteSeed { bg: self.paper, fg: self.text, accent: self.accent });
        k.c.page = self.chrome;
        k.c.bg_base = self.paper;
        k.c.surface_float = self.elevated;
        k.c.text_base = self.text;
        k.c.text_muted = self.secondary;
        k.c.text_faint = self.tertiary;
        k.c.icon_base = self.secondary;
        k.c.icon_muted = self.tertiary;
        k.c.border_base = self.line;
        k.c.border_strong = self.strong_line;
        k.c.hover = self.hover;
        k.c.text_accent = self.accent;
        k.c.icon_accent = self.accent;
        k.c.bg_accent = self.accent;
        // A held control and a selected row are the same step up from hover.
        k.c.pressed = self.selected;
        k.c.bg_deep = self.well;
        k.c.bg_button_neutral = self.elevated;
        // A status colour's ink, and its quiet wash and edge on the paper. Its `icon` stays the
        // kit's own: the syntax colours are drawn from it.
        for (role, ink) in [(&mut k.c.success, self.green), (&mut k.c.danger, self.red), (&mut k.c.warning, self.amber), (&mut k.c.info, self.blue)] {
            *role = StateColors { fg: ink, bg: self.paper.mix(ink, 0.12), border: self.paper.mix(ink, 0.35), ..*role };
        }
        // On dark paper that wash of red is a saturated slab, the heaviest thing on the screen
        // where light's is a whisper: an error card there is the paper barely warmed, inside the
        // same red line.
        if self.dark {
            k.c.danger.bg = self.paper.mix(self.red, 0.02);
        }
        k.c.border_focus = self.accent.alpha(0.55);
        // What floats over the window (`ui::overlay`): a sheet's surface, scrim and shadow, and
        // those of a panel hanging from a button.
        let drop = |y: f32, blur: f32, a: f32| vec![Shadow { y, blur, color: shade(a), ..Shadow::default() }];
        k.c.scrim = self.scrim();
        k.c.surface_raised = self.elevated;
        k.elevation.overlay = drop(12.0, 40.0, if self.dark { 0.5 } else { 0.18 });
        k.elevation.md = drop(8.0, 28.0, if self.dark { 0.45 } else { 0.14 });
        k.metrics.dialog = Some(DialogMetrics { radius: SHEET_RADIUS, fill: Some(self.elevated), border_width: 1.0, ..DialogMetrics::kit(&k) });
        k.metrics.popover = Some(PopoverMetrics { border_color: Some(self.line), ..PopoverMetrics::kit(&k) });
        // The kit's chosen segment is the paper, which on a dark theme is darker than its
        // track: a hole where light's is a raised tile. There the track is the well and the
        // chosen segment the raised surface.
        if self.dark {
            k.metrics.segmented_look = Some(SegmentedLook { track_fill: self.well, indicator_fill: self.elevated, ..SegmentedLook::kit(&k) });
        }
        k.ty.ui = ui(13.0, 400.0);
        k.ty.ui_medium = ui(13.0, 500.0);
        k.ty.body = ui(13.0, 400.0);
        k.ty.mono = mono(12.0, 400.0);
        // Mrow's corners: 4 for marks, 6 for chips, 8 for buttons, 12 for cards. Sizes stay the
        // kit's, which its own bars and fields are laid out around; a button here sets its own.
        k.radius = Radius { xs: 4.0, sm: 6.0, md: 8.0, lg: 10.0, xl: 12.0 };
        k.motion.disclosure = super::motion::DISCLOSURE;
        // A count's pill; a chip sets its own, taller box.
        k.metrics.badge = Some(BadgeMetrics { height: 16.0, padding_x: 4.0, radius: 8.0, border_width: 0.0 });
        k.metrics.progress = Some(ProgressMetrics { height: BAR_HEIGHT, border_width: 0.0, track_radius: 999.0, fill_radius: 999.0 });
        k
    }

    /// A label chip's fill and text for a forge colour ("#RRGGBB"): the colour as a quiet wash
    /// over the paper, and its words in the label's colour moved toward the theme's ink until
    /// they read at 4.5:1 on that wash. None when the forge gave no colour.
    pub fn label_colors(&self, color: &str) -> Option<(Color, Color)> {
        let label = hex(color)?;
        let fill = self.paper.mix(label, 0.12);
        let contrast = |a: Color, b: Color| {
            let (a, b) = (a.luminance(), b.luminance());
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        if contrast(label, fill) >= 4.5 {
            return Some((fill, label));
        }
        let toward = |t: f32| label.mix(self.text, t);
        let (mut low, mut high) = (0.0_f32, 1.0_f32);
        for _ in 0..24 {
            let mid = (low + high) * 0.5;
            if contrast(toward(mid), fill) >= 4.5 { high = mid } else { low = mid }
        }
        Some((fill, toward(high)))
    }
}

/// What a find bar paints on its matches, in a review and in a job's log: the kit's colours, but
/// in a dark theme the match the reader is on is the theme's amber, solid, under ink that reads
/// on it. The kit marks that one with the others' wash a little stronger and a hairline round
/// it, which is hard to tell from them over a dark diff's added and removed lines; a solid fill
/// looks the same over either. Everything that marks a match asks here, so the diff, a comment
/// and a log mark it alike.
pub fn find_colors(k: &Kit) -> FindHighlightColors {
    let stock = k.find_highlight_colors();
    if !k.dark {
        return stock;
    }
    let fill = Color { a: 1.0, ..k.c.warning.fg };
    FindHighlightColors { current_bg: fill, current_fg: Some(rune_kit::legible(Color::BLACK, fill, 4.5)), current_ring: None, ..stock }
}

/// The id of Mrow's own theme, the default for both appearances.
pub const MROW_THEME: &str = "mrow";

/// The themes offered for an appearance as (id, name): Mrow's own, then Rex's.
pub fn theme_options(dark: bool) -> Vec<(&'static str, &'static str)> {
    let rex = rex_themes::THEMES.iter().filter(|t| t.dark == dark).map(|t| (t.id, t.name));
    std::iter::once((MROW_THEME, "Mrow")).chain(rex).collect()
}

/// The palette for an appearance and theme id; an id that isn't offered for it is Mrow's.
pub fn pal_for(dark: bool, id: &str) -> Pal {
    match rex_themes::THEMES.iter().find(|t| t.id == id && t.dark == dark) {
        Some(t) => Pal::from_rex(t),
        None => Pal::new(dark),
    }
}

fn rgba((h, a): Rgba) -> Color {
    let color = c(h);
    if a < 1.0 { color.alpha(a) } else { color }
}

impl Pal {
    /// A Rex theme's colours in Mrow's roles. Dark themes put the chrome on `bg`; light ones
    /// put it on the sidebar tone, with cards on the raised one.
    pub fn from_rex(t: &RexTheme) -> Pal {
        let dark = t.dark;
        let (bg, sidebar, raised, pane) = (rgba(t.bg), rgba(t.sidebar), rgba(t.raised), rgba(t.pane));
        let (chrome, paper, elevated, well) =
            if dark { (bg, sidebar, raised, pane) } else { (sidebar, raised, raised.mix(c("#FFFFFF"), 0.5), sidebar.mix(raised, 0.5)) };
        let (success, danger) = (rgba(t.success), rgba(t.danger));
        Pal {
            dark,
            chrome,
            paper,
            elevated,
            well,
            text: rgba(t.text),
            secondary: rgba(t.text_secondary),
            tertiary: rgba(t.text_tertiary),
            line: rgba(t.border),
            strong_line: rgba(t.border_strong),
            hover: rgba(t.hover),
            selected: rgba(t.selected),
            accent: rgba(t.accent),
            accent_soft: rgba(t.accent_dim),
            green: success,
            red: danger,
            amber: rgba(t.warning),
            blue: rgba(t.info),
            added_line: success.alpha(0.11),
            removed: danger,
            removed_line: danger.alpha(if dark { 0.11 } else { 0.09 }),
            added_word: success.alpha(0.22),
            removed_word: danger.alpha(if dark { 0.22 } else { 0.2 }),
        }
    }
}

/// Inter, the interface face.
///
/// Sizes are whole points on a short scale, so glyphs sit on the pixel grid of a 1x screen:
/// 12 for captions, counts and labels, 13 for the interface, 14 for comments; 12 for code and
/// paths; 16 for reading, with titles at 22 and 27. Only diff line numbers and the smallest
/// badges go down to 11.
pub const fn ui(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

/// Geist Mono, for paths, branches, key hints and diffs.
pub const fn mono(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).mono()
}

/// Charis SIL, the reading face, for titles and descriptions. It comes in regular and bold, so
/// a semibold title draws bold. Bundled: Linux has no Charter, and a family list that ends in
/// the generic `serif` lands on the interface face there.
pub const fn serif(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).family(Family::Named("Charis SIL"))
}

pub const MEDIUM: f32 = 500.0;
pub const SEMIBOLD: f32 = 600.0;
pub const BOLD: f32 = 700.0;

/// Fonts bundled into the binary: Inter for the interface, Geist Mono for code, Charis SIL for
/// reading (all OFL; each licence sits beside its font).
pub const FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/InterVariable.ttf"),
    include_bytes!("../../assets/fonts/GeistMono-Variable.ttf"),
    include_bytes!("../../assets/fonts/CharisSIL-Regular.ttf"),
    include_bytes!("../../assets/fonts/CharisSIL-Bold.ttf"),
    include_bytes!("../../assets/fonts/CharisSIL-Italic.ttf"),
    include_bytes!("../../assets/fonts/CharisSIL-BoldItalic.ttf"),
];

pub const FAMILIES: (&str, &str) = ("Inter", "Geist Mono");

/// Black at an opacity, for shadows and scrims.
pub fn shade(a: f32) -> Color {
    c("#000000").alpha(a)
}

/// Line height as a multiple of the size; Rune's `lh` takes points.
pub trait LineHeight {
    fn lines(self, multiple: f32) -> Self;
}

impl LineHeight for TextStyle {
    fn lines(self, multiple: f32) -> Self {
        let size = self.size;
        self.lh((size * multiple * 2.0).round() / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rex_themes_are_well_formed() {
        let mut ids = std::collections::HashSet::new();
        for t in rex_themes::THEMES {
            assert!(ids.insert(t.id), "duplicate id {}", t.id);
            assert_ne!(t.id, MROW_THEME);
            for (h, a) in [
                t.bg,
                t.sidebar,
                t.raised,
                t.pane,
                t.border,
                t.border_strong,
                t.hover,
                t.selected,
                t.text,
                t.text_secondary,
                t.text_tertiary,
                t.accent,
                t.accent_dim,
                t.danger,
                t.success,
                t.warning,
                t.info,
            ] {
                assert!(hex(h).is_some(), "{} has bad colour {h}", t.id);
                assert!((0.0..=1.0).contains(&a));
            }
            assert_eq!(pal_for(t.dark, t.id).dark, t.dark);
        }
        for dark in [false, true] {
            assert_eq!(theme_options(dark)[0].0, MROW_THEME);
        }
    }

    #[test]
    fn a_palette_builds_its_kit_once_and_in_its_own_colours() {
        for t in rex_themes::THEMES.iter().map(Pal::from_rex).chain([Pal::new(false), Pal::new(true)]) {
            let k = t.kit();
            assert!(Rc::ptr_eq(&k, &t.kit()), "asked for again, it is the same kit");
            assert_eq!(k.dark, t.dark);
            assert_eq!((k.c.pressed, k.c.bg_deep, k.c.bg_button_neutral), (t.selected, t.well, t.elevated));
            for (role, ink) in [(k.c.success, t.green), (k.c.danger, t.red), (k.c.warning, t.amber), (k.c.info, t.blue)] {
                assert_eq!(role.fg, ink);
                assert!(role.bg.a == 1.0 && role.bg != t.paper && role.border != role.bg, "a wash of its own on the paper");
            }
        }
        assert!(!Rc::ptr_eq(&Pal::new(true).kit(), &Pal::new(false).kit()));
    }

    #[test]
    fn selected_text_shows_and_still_reads_in_every_theme() {
        let contrast = |a: Color, b: Color| {
            let (a, b) = (a.luminance(), b.luminance());
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for t in rex_themes::THEMES.iter().map(Pal::from_rex).chain([Pal::new(false), Pal::new(true)]) {
            let wash = t.selection();
            for active in [true, false] {
                assert_eq!(t.quiet_selection().pick(active), (wash, Some(t.text)), "quieter words read as these do");
            }
            let encode = rune::theme::srgb_encode;
            // As the window blends it: in sRGB.
            let mix = |w: f32, u: f32| rune::theme::srgb_decode(encode(w) * wash.a + encode(u) * (1.0 - wash.a));
            for under in [t.paper, t.well] {
                let lit = Color { r: mix(wash.r, under.r), g: mix(wash.g, under.g), b: mix(wash.b, under.b), a: 1.0 };
                let step = |a: f32, b: f32| (encode(a) - encode(b)).abs();
                let step = step(lit.r, under.r).max(step(lit.g, under.g)).max(step(lit.b, under.b));
                assert!(step >= 0.08, "dark={}: it stands off what's under it: {step}", t.dark);
                assert!(contrast(t.text, lit) >= 4.5, "dark={}: the words on it read: {}", t.dark, contrast(t.text, lit));
            }
        }
    }

    #[test]
    fn label_chips_read_on_their_wash_in_every_theme() {
        let contrast = |a: Color, b: Color| {
            let (a, b) = (a.luminance(), b.luminance());
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for t in rex_themes::THEMES.iter().map(Pal::from_rex).chain([Pal::new(false), Pal::new(true)]) {
            for color in ["#3C6A9E", "#E9D8A6"] {
                let (fill, ink) = t.label_colors(color).expect("a forge colour");
                assert_eq!(fill.a, 1.0, "the wash lies opaque on the paper");
                let got = contrast(ink, fill);
                assert!(got >= 4.5, "{color} in dark={}: {got}", t.dark);
            }
            assert!(t.label_colors("not-a-colour").is_none(), "a label with no colour stays neutral");
        }
    }

    #[test]
    fn the_match_the_reader_is_on_stands_out_in_every_dark_theme() {
        let contrast = |a: Color, b: Color| {
            let (a, b) = (a.luminance(), b.luminance());
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for t in rex_themes::THEMES.iter().map(Pal::from_rex).chain([Pal::new(false), Pal::new(true)]) {
            let k = t.kit();
            let found = find_colors(&k);
            if !t.dark {
                assert_eq!(found, k.find_highlight_colors(), "a light theme keeps the kit's");
                continue;
            }
            // Solid, so it looks the same over an added line, a removed one and the paper.
            assert_eq!(found.current_bg.a, 1.0);
            assert!(found.bg.a < 0.5, "the others stay a wash");
            let ink = found.current_fg.expect("its own ink");
            assert!(contrast(ink, found.current_bg) >= 4.5, "the words on it read: {}", contrast(ink, found.current_bg));
            for under in [t.paper, t.well] {
                assert!(contrast(found.current_bg, under) >= 3.0, "and it stands off the page: {}", contrast(found.current_bg, under));
            }
        }
    }

    /// "Pending" and "New" on a thread folded to its row are the accent at 12 points on the
    /// paper, and on the paper under the pointer.
    #[test]
    fn the_accent_reads_as_small_text_on_the_paper_in_both_of_mrows_themes() {
        let contrast = |a: Color, b: Color| {
            let (a, b) = (a.luminance(), b.luminance());
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        // A wash over a surface, as the window lays it: mixed in sRGB.
        let washed = |wash: Color, under: Color| {
            let mix = |w: f32, u: f32| rune::theme::srgb_decode(rune::theme::srgb_encode(w) * wash.a + rune::theme::srgb_encode(u) * (1.0 - wash.a));
            Color { r: mix(wash.r, under.r), g: mix(wash.g, under.g), b: mix(wash.b, under.b), a: 1.0 }
        };
        for t in [Pal::new(false), Pal::new(true)] {
            for under in [t.paper, washed(t.hover, t.paper)] {
                assert!(contrast(t.accent, under) >= 4.5, "dark {}: {}", t.dark, contrast(t.accent, under));
            }
        }
    }

    #[test]
    fn unknown_or_wrong_appearance_theme_is_mrow() {
        let m = Pal::new(true);
        assert_eq!(pal_for(true, "nope").chrome, m.chrome);
        let light = rex_themes::THEMES.iter().find(|t| !t.dark).unwrap();
        assert_eq!(pal_for(true, light.id).chrome, m.chrome);
    }
}
