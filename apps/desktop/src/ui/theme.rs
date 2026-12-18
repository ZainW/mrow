//! Mrow's colours, type and measurements: warm paper in light mode, neutral ink in dark mode,
//! with one clay accent. Started from the Swift app's `Palette` and `Theme`; tertiary text is
//! lighter (dark) and darker (light) than there, to read at 12 points.

use rune::color::hex;
use rune::tok::{Family, TextStyle};
use rune::{Color, Shadow};
use rune_kit::{DialogMetrics, Kit, PaletteSeed, PopoverMetrics};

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

#[derive(Clone, Copy, Debug)]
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
            selected: if dark { glow(0.085) } else { ink(0.085) },
            accent: pick("#A64B26", "#E08A66"),
            accent_soft: if dark { c("#E08A66").alpha(0.16) } else { c("#B95A33").alpha(0.12) },
            green: pick("#3F7D4E", "#7BC48D"),
            red: pick("#B34157", "#E4828F"),
            amber: pick("#9A6B12", "#D9AE5C"),
            blue: pick("#3C6A9E", "#86AEDB"),
            added_line: if dark { c("#5FBF77").alpha(0.11) } else { c("#3F9A55").alpha(0.11) },
            removed: pick("#B4443A", "#E5847A"),
            removed_line: if dark { c("#E5655A").alpha(0.11) } else { c("#C9483C").alpha(0.09) },
            added_word: if dark { c("#5FBF77").alpha(0.22) } else { c("#3F9A55").alpha(0.22) },
            removed_word: if dark { c("#E5655A").alpha(0.22) } else { c("#C9483C").alpha(0.2) },
        }
    }

    /// rune-kit's components (menus, inputs, switches) in Mrow's colours.
    pub fn kit(&self) -> Kit {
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
        k.c.success.fg = self.green;
        k.c.danger.fg = self.red;
        k.c.warning.fg = self.amber;
        k.c.info.fg = self.blue;
        k.c.border_focus = self.accent.alpha(0.55);
        // What floats over the window (`ui::overlay`): a sheet's surface, scrim and shadow, and
        // those of a panel hanging from a button.
        let drop = |y: f32, blur: f32, a: f32| vec![Shadow { y, blur, color: shade(a), ..Shadow::default() }];
        k.c.scrim = shade(0.25);
        k.c.surface_raised = self.elevated;
        // No shadow under a sheet: its scrim sets it apart.
        k.elevation.overlay = Vec::new();
        k.elevation.md = drop(8.0, 28.0, if self.dark { 0.45 } else { 0.14 });
        k.metrics.dialog = Some(DialogMetrics { radius: SHEET_RADIUS, fill: Some(self.elevated), border_width: 1.0, ..DialogMetrics::kit(&k) });
        k.metrics.popover = Some(PopoverMetrics { border_color: Some(self.line), ..PopoverMetrics::kit(&k) });
        k.ty.ui = ui(13.0, 400.0);
        k.ty.ui_medium = ui(13.0, 500.0);
        k.ty.body = ui(13.0, 400.0);
        k.ty.mono = mono(12.0, 400.0);
        k
    }

    /// Text colour for a label background ("#RRGGBB").
    pub fn label_colors(&self, bg: &str, fg: &str) -> (Color, Color) {
        (hex(bg).unwrap_or(self.hover), hex(fg).unwrap_or(self.secondary))
    }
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
    fn unknown_or_wrong_appearance_theme_is_mrow() {
        let m = Pal::new(true);
        assert_eq!(pal_for(true, "nope").chrome, m.chrome);
        let light = rex_themes::THEMES.iter().find(|t| !t.dark).unwrap();
        assert_eq!(pal_for(true, light.id).chrome, m.chrome);
    }
}
