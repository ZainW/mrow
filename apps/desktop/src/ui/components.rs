//! Small pieces used across the window: the header's chrome buttons, action buttons, chips,
//! avatars and the short relative times. Measurements match the Swift app's `Components`.

use chrono::{Datelike, Utc};
use rune::{Color, El, Icon, Tx, col, el, icon, row, text};
use rune_kit::{Badge, Button, ButtonSkin, ControlSize, CopyButton, IconButton, Progress, TextArea};

use crate::app::App;
use crate::data::forge::Forge;
use crate::data::models::Date;
use crate::data::models::{Person, PipelineStatus, ReviewState};
use crate::ui::icons as I;
use crate::ui::theme::{ACTION_HEIGHT, BAR_HEIGHT, BOLD, CHROME_HEIGHT, MEDIUM, Pal, SEMIBOLD, glow, mono, shade, ui};
use crate::ui::tips::Tipped;

/// How a chrome button is drawn: a bare icon, a text label, or a field-like box.
#[derive(Clone, Copy, PartialEq)]
pub enum Chrome {
    Icon,
    Text,
    Field,
}

/// A borderless button for the window's chrome, with a fill on hover.
pub struct ChromeButton {
    key: String,
    icon: Option<&'static Icon>,
    icon_size: f32,
    title: String,
    shown: Option<String>,
    says: Option<String>,
    style: Chrome,
    keys: Option<rune::Shortcut>,
    on: bool,
    enabled: bool,
    spinning: bool,
    width: Option<f32>,
    pad: f32,
    count: Option<usize>,
    badge: Option<usize>,
    dot: bool,
    strong: bool,
}

impl ChromeButton {
    pub fn new(key: impl Into<String>, title: impl Into<String>) -> ChromeButton {
        ChromeButton {
            key: key.into(),
            icon: None,
            icon_size: 14.0,
            title: title.into(),
            shown: None,
            says: None,
            style: Chrome::Icon,
            keys: None,
            on: false,
            enabled: true,
            spinning: false,
            width: None,
            pad: 10.0,
            count: None,
            badge: None,
            dot: false,
            strong: false,
        }
    }
    pub fn icon(mut self, i: &'static Icon, size: f32) -> Self {
        self.icon = Some(i);
        self.icon_size = size;
        self
    }
    pub fn style(mut self, style: Chrome) -> Self {
        self.style = style;
        self
    }
    /// The keys that do what the button does (`actions::keys_for`): keycaps in an icon button's
    /// tip, and written at the end of a text button or a field.
    pub fn keys(mut self, keys: Option<rune::Shortcut>) -> Self {
        self.keys = keys;
        self
    }
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn spinning(mut self, spinning: bool) -> Self {
        self.spinning = spinning;
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }
    /// A number after a text button's title, dimmer than it: how many things it shows.
    pub fn count(mut self, n: usize) -> Self {
        self.count = Some(n);
        self
    }
    /// A count in an accent pill beside an icon button's glyph: how many new things wait behind
    /// it. The button widens to hold it rather than laying it over the glyph.
    pub fn badge(mut self, n: usize) -> Self {
        self.badge = Some(n).filter(|n| *n > 0);
        self
    }
    /// An accent dot at a text button's end: something new behind it.
    pub fn dot(mut self, on: bool) -> Self {
        self.dot = on;
        self
    }
    /// For a tab: while it's on, a stronger neutral surface and a 600 weight, so the open one
    /// reads at a glance (no accent: that stays for unread and action).
    pub fn strong(mut self, strong: bool) -> Self {
        self.strong = strong;
        self
    }
    /// The space either side of a text button's title; 10 unless several sit in a tight row.
    pub fn pad(mut self, pad: f32) -> Self {
        self.pad = pad;
        self
    }
    /// The words drawn on the button when they differ from its title, which stays its label.
    pub fn shown(mut self, words: impl Into<String>) -> Self {
        self.shown = Some(words.into());
        self
    }

    /// What the tip says when that's more than the title: what a press finds or leads to. A
    /// button written out, which otherwise has no tip, gets one for these words.
    pub fn says(mut self, words: impl Into<String>) -> Self {
        self.says = Some(words.into());
        self
    }

    pub fn build(self, p: &Pal) -> El {
        let k = p.kit();
        let field = self.style == Chrome::Field;
        let rest = if !self.enabled {
            p.tertiary
        } else if field || !self.on {
            p.secondary
        } else {
            p.text
        };
        let hovered = if self.enabled && !field { p.text } else { rest };
        let on = self.on && self.enabled;
        let fill = if on && self.strong {
            p.selected
        } else if field || on {
            p.hover
        } else {
            Color::TRANSPARENT
        };
        let weight = if on && self.strong { SEMIBOLD } else { MEDIUM };
        let skin = skin(fill, if field { p.selected } else { p.hover }, p.hover, rest);
        // An icon alone needs its title said, with its keys; a button written out has said it.
        let (title, keys) = (self.says.clone().unwrap_or_else(|| self.title.clone()), self.keys);
        let glyph = self.icon.map(|i| {
            let glyph = icon(i, self.icon_size).color(rest).group_color(hovered);
            if self.spinning { glyph.key("spin").looping(rune::LoopSpec::rotation(1.0)) } else { glyph }
        });
        let b = match (self.style, self.badge) {
            (Chrome::Icon, None) => IconButton::from_el(glyph.unwrap_or_else(el))
                .side(CHROME_HEIGHT)
                .label(self.title)
                .skin(skin)
                .disabled(!self.enabled)
                .press_on_return(true)
                .build(&k)
                .tip(title, keys),
            // The glyph keeps the inset it has in a bare 28 pt button; the pill sits a little
            // closer to it than to the button's edge, so the two read as one.
            (Chrome::Icon, Some(n)) => {
                let shown = if n > 99 { "99+".to_string() } else { n.to_string() };
                let mut face = row().gap(4.0).center_y();
                if let Some(glyph) = glyph {
                    face = face.child(glyph);
                }
                face = face.child(count_pill(p, &shown, 16.0).px(4.5).key("count").inert());
                Button::new(self.title)
                    .label_with(move |_, _| face)
                    .skin(skin)
                    .disabled(!self.enabled)
                    .press_on_return(true)
                    .build(&k)
                    .tip(title, keys)
                    .pl(((CHROME_HEIGHT - self.icon_size) / 2.0).max(0.0))
                    .pr(6.0)
            }
            (Chrome::Text | Chrome::Field, _) => {
                let shown = self.shown.clone().unwrap_or_else(|| self.title.clone());
                // The dot hangs off the top right of the last thing written, out of the flow: a row
                // that runs short of room cuts into the words before it loses the dot.
                let dotted = |words: El| {
                    if self.dot {
                        el().child(words).child(el().pin(None, Some(0.0), Some(-8.0), None).size(5.0, 5.0).radius(2.5).fill(p.accent).inert())
                    } else {
                        words
                    }
                };
                let words = text(shown).font(ui(13.0, if field { 400.0 } else { weight }).features("'tnum' 1")).color(rest).group_color(hovered).single_line();
                let mut face = row().gap(7.0).center_y();
                face = match self.count {
                    // On the open tab the count sits on the stronger surface, where the tertiary ink is too faint.
                    Some(n) => {
                        let ink = if on { p.secondary } else { p.tertiary };
                        face.child(words).child(dotted(text(n.to_string()).font(ui(13.0, MEDIUM).features("'tnum' 1")).color(ink).single_line()))
                    }
                    None => face.child(dotted(words)),
                };
                let hint = keys.as_ref().map(crate::ui::tips::menu_written);
                // Its keys at its end, as keycaps: the one way keys are shown to the eye.
                if let Some(keys) = &keys {
                    let caps = if field { field_caps(p) } else { (*k).clone() };
                    face = face.grow(1.0).child(el().grow(1.0).min_w(14.0)).child(crate::ui::tips::keycaps(&caps, keys));
                }
                let mut b = Button::new(self.title).label_with(move |_, _| face).skin(skin).disabled(!self.enabled).press_on_return(true);
                if let Some(glyph) = glyph {
                    b = b.leading(glyph);
                }
                let b = b.build(&k).gap(7.0).px(self.pad);
                // Its keys are on its face, so no tip repeats them; a screen reader still hears them.
                let b = match hint {
                    Some(h) => b.shortcut_hint(h),
                    None => b,
                };
                match self.says {
                    Some(words) => b.tip(words.clone(), None).description(words),
                    None => b,
                }
            }
        };
        let b = match self.width.filter(|_| self.badge.is_none()) {
            Some(w) => b.w(w),
            None => b,
        };
        // The kit's sizes are its own bars'; the chrome's row is a little taller and rounder.
        reach(p, b.key(self.key).h(CHROME_HEIGHT).radius(7.0).hover_group())
    }
}

/// The kit that draws the keycaps on a field's face (the header's Search, the queue's filter).
/// On light's field a cap's own fill is the field's, a shade apart: there a hairline gives the
/// caps their edge. Dark's stand out as they are.
pub fn field_caps(p: &Pal) -> rune_kit::Kit {
    let mut caps = (*p.kit()).clone();
    if !p.dark {
        let metrics = caps.metrics.keybind.unwrap_or_else(|| rune_kit::KeybindMetrics::kit(&caps));
        caps.metrics.keybind = Some(rune_kit::KeybindMetrics { border_width: 1.0, border_color: p.strong_line, ..metrics });
    }
    caps
}

/// A button's colours as rune-kit paints them: its fill, what lies over that under the pointer
/// and while held, and its ink. Rune lays a press over the hover where the kit swaps one for the
/// other, so the kit is given the two as one.
fn skin(fill: Color, hover: Color, press: Color, ink: Color) -> ButtonSkin {
    ButtonSkin {
        fill,
        sheen: None,
        shadows: Vec::new(),
        ring: None,
        hover,
        pressed: press.alpha(1.0 - (1.0 - hover.a) * (1.0 - press.a)),
        ink,
        icon: ink,
        // A disabled button has an ink of its own; it isn't a dimmed layer.
        disabled_opacity: 1.0,
    }
}

/// Every control's keyboard, rune-kit's buttons and the ones drawn by hand alike: in the Tab order
/// wherever the system has buttons in it, pressed by Return as by Space, without taking focus
/// from a click, which stays with the list or field that had it. The ring is opaque: at the kit's
/// 55% it lands under the 3:1 a focus ring needs on paper. A disabled one stays out of reach.
pub fn reach(p: &Pal, b: El) -> El {
    b.focusable(true).keyboard_focus_only().press_on_return().focus_ring(2.0, 1.0, p.accent)
}

/// [`reach`] for a control that fills its row of a card (a file's fold head, a thread's Reply):
/// the ring sits inside its edge, where the card's rounded clip can't cut it.
pub fn reach_within(p: &Pal, b: El) -> El {
    reach(p, b).focus_ring(2.0, -2.0, p.accent).focus_ring_radius(8.0)
}

/// A count in an accent pill `size` tall: what waits behind a button.
pub fn count_pill(p: &Pal, count: &str, size: f32) -> El {
    pill(p, count, size, p.accent, p.paper)
}

/// [`count_pill`] turned over for a button the accent fills: paper pill, accent figures.
pub fn count_pill_on_accent(p: &Pal, count: &str, size: f32) -> El {
    pill(p, count, size, p.paper, p.accent)
}

fn pill(p: &Pal, count: &str, size: f32, fill: Color, ink: Color) -> El {
    Badge::new(count).non_live().font(ui(11.0, SEMIBOLD).features("'tnum' 1")).colors(fill, ink, None).build(&p.kit()).h(size).min_w(size).radius(size / 2.0)
}

/// A shortcut hint written with the Mac's glyphs ("⇧⌘A", "⌘↩ to post"), as this platform labels
/// it: unchanged on macOS, "Ctrl+Shift+A" and "Ctrl+Enter to post" elsewhere, where Ctrl stands
/// in for both ⌘ and ⌃ (see `actions::COMMANDS`). A scene drawn as a Mac writes keys
/// (`platform::keys_as_mac`) keeps the glyphs anywhere.
pub fn keys(mac: &str) -> String {
    if crate::platform::keys_as_mac() { mac.to_string() } else { off_mac(mac) }
}

fn off_mac(mac: &str) -> String {
    let mut out = String::new();
    let mut chars = mac.chars().peekable();
    while let Some(c) = chars.next() {
        if !matches!(c, '⌃' | '⌥' | '⇧' | '⌘') {
            out.push_str(if c == '↩' { "Enter" } else { "" });
            if c != '↩' {
                out.push(c);
            }
            continue;
        }
        let (mut ctrl, mut alt, mut shift) = (false, false, false);
        let mut m = Some(c);
        while let Some(g) = m {
            match g {
                '⌃' | '⌘' => ctrl = true,
                '⌥' => alt = true,
                _ => shift = true,
            }
            m = chars.next_if(|n| matches!(n, '⌃' | '⌥' | '⇧' | '⌘'));
        }
        for (on, name) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
            if on {
                out.push_str(name);
            }
        }
        match chars.next() {
            Some('↩') => out.push_str("Enter"),
            Some(',') => out.push_str(","),
            Some(k) => out.extend(k.to_uppercase()),
            None => {}
        }
    }
    out
}

/// What [`action_button`] and [`action_icon_button`] share: the colours, filled with the accent
/// when `prominent`.
fn action_skin(p: &Pal, prominent: bool, enabled: bool) -> ButtonSkin {
    // A disabled primary button goes neutral rather than a dimmed accent, which reads as muddy.
    if prominent && enabled {
        let over = if p.dark { glow(0.10) } else { shade(0.08) };
        skin(p.accent, over, over, p.paper)
    } else {
        skin(p.elevated, p.hover, p.hover, if enabled { p.text } else { p.tertiary })
    }
}

/// And what rune-kit's button leaves to us: Mrow's height, the hairline round a button that
/// isn't filled, and the give under a press.
fn action_finish(p: &Pal, b: El, key: String, filled: bool, enabled: bool) -> El {
    let b = if filled { b } else { b.border(1.0, p.line) };
    let b = if enabled { b.press_scale(0.98) } else { b };
    reach(p, b.key(key).h(ACTION_HEIGHT))
}

/// A box to write several lines in, as wide as what holds it. Return is a new line there: the kit
/// takes it for the box's submit unless told so, which none of these has, and it did nothing.
pub fn writing_area(edit: &rune::TextEdit) -> TextArea {
    TextArea::new(edit).width(None).return_inserts_newline(true)
}

/// A rounded button with an icon and title; `prominent` fills it with the accent.
pub fn action_button(p: &Pal, key: impl Into<String>, glyph: Option<&'static Icon>, title: &str, prominent: bool, enabled: bool) -> El {
    let face = title.to_string();
    let mut b = Button::new(title)
        .label_with(move |_, ink| text(face).font(ui(13.0, SEMIBOLD)).color(ink).single_line())
        .skin(action_skin(p, prominent, enabled))
        .disabled(!enabled)
        .press_on_return(true);
    if let Some(i) = glyph {
        b = b.leading_with(move |ink| icon(i, 13.0).color(ink));
    }
    action_finish(p, b.build(&p.kit()), key.into(), prominent && enabled, enabled)
}

/// [`action_button`] with its icon alone, for a tight row: its title is its label and its tip.
pub fn action_icon_button(p: &Pal, key: impl Into<String>, glyph: &'static Icon, title: &str, prominent: bool, enabled: bool) -> El {
    let b = IconButton::from_el_with(move |ink| icon(glyph, 13.0).color(ink))
        .side(ACTION_HEIGHT)
        .help(title)
        .skin(action_skin(p, prominent, enabled))
        .disabled(!enabled)
        .press_on_return(true)
        .build(&p.kit());
    action_finish(p, b, key.into(), prominent && enabled, enabled)
}

/// [`action_button`] switched off for a reason. It's dimmed and a press does nothing, but it
/// stays a Tab stop, so its tip says `why` to the keyboard as it does to the pointer.
pub fn action_button_waiting(p: &Pal, key: impl Into<String>, glyph: Option<&'static Icon>, title: &str, why: &str) -> El {
    let face = title.to_string();
    let mut b = Button::new(title)
        .label_with(move |_, ink| text(face).font(ui(13.0, SEMIBOLD)).color(ink).single_line())
        .skin(action_skin(p, false, false))
        .aria_disabled(true);
    if let Some(i) = glyph {
        b = b.leading_with(move |ink| icon(i, 13.0).color(ink));
    }
    action_finish(p, b.build(&p.kit()), key.into(), false, false).tip(why, None)
}

/// [`action_button_waiting`] with its icon alone: its title is its label, and its tip is `why`.
pub fn action_icon_button_waiting(p: &Pal, key: impl Into<String>, glyph: &'static Icon, title: &str, why: &str) -> El {
    let b = IconButton::from_el_with(move |ink| icon(glyph, 13.0).color(ink))
        .side(ACTION_HEIGHT)
        .skin(action_skin(p, false, false))
        .aria_disabled(true)
        .build(&p.kit());
    action_finish(p, b.label(title), key.into(), false, false).tip(why, None)
}

/// A small rounded tag: branches, labels, states.
pub fn chip(p: &Pal, glyph: Option<&'static Icon>, label: &str, tint: rune::Color, fill: Option<rune::Color>, is_mono: bool) -> El {
    let font = if is_mono { mono(12.0, 400.0) } else { ui(12.0, MEDIUM) };
    let mut c = Badge::new(label).non_live().font(font).colors(fill.unwrap_or(p.hover), tint, None);
    if let Some(i) = glyph {
        c = c.leading(icon(i, 11.0).color(tint));
    }
    c.build(&p.kit()).h(22.0).px(8.0).gap(5.0).radius(6.0)
}

/// A person's initials on a soft accent disc.
/// A person's avatar from the forge, or their initials while it loads (or without one).
pub fn avatar(s: &App, p: &Pal, person: &Person, size: f32) -> El {
    let base = el()
        .size(size, size)
        .radius(size / 2.0)
        .fill(p.accent_soft)
        .center()
        .help(person.name.clone())
        .child(text(person.initials()).font(ui((size * 0.42).round(), SEMIBOLD)).color(p.accent).single_line());
    let picture = avatar_url(person).and_then(|url| crate::ui::images::lookup(s)(&url, None)).filter(|i| i.error().is_none());
    let base = match picture {
        Some(image) => base.child(el().absolute(0.0, 0.0).size(size, size).radius(size / 2.0).pixels(image.pixels()).a11y_hidden()),
        None => base,
    };
    // The ring over the picture, as the Swift app's stroked circle.
    base.child(el().absolute(0.0, 0.0).size(size, size).radius(size / 2.0).border(1.0, p.line).inert())
}

/// An avatar's address: as given, or on the GitLab host when it's a path.
fn avatar_url(person: &Person) -> Option<String> {
    let raw = person.avatar_url.as_deref().filter(|r| !r.is_empty())?;
    if raw.starts_with("http") {
        return Some(raw.to_string());
    }
    let host = crate::data::prefs::read(|p| p.hostname.trim().to_string());
    Some(format!("https://{}{raw}", if host.is_empty() { "gitlab.com" } else { &host }))
}

/// The forge's monogram on its colour: GitLab's orange, GitHub's ink. On a dark ground GitHub's
/// ink would be a white tile, the brightest thing on every row, so there it's a raised tile with
/// a hairline and the monogram in the page's ink.
pub fn forge_mark(p: &Pal, forge: Forge, size: f32) -> El {
    let (fill, ink, edge) = match forge {
        Forge::Gitlab => (rune::color::hex("#E24329").unwrap(), rune::color::hex("#FFFFFF").unwrap(), None),
        Forge::Github if p.dark => (p.elevated, p.text, Some(p.strong_line)),
        Forge::Github => (p.text, p.paper, None),
    };
    let tile = el().size(size, size).radius(size * 0.28).fill(fill).center().a11y_hidden();
    let tile = match edge {
        Some(edge) => tile.border(1.0, edge),
        None => tile,
    };
    tile.child(text(forge.monogram()).font(ui((size * 0.42).round(), BOLD).tracking(-0.2)).color(ink).single_line())
}

/// The forge's monogram on a row of a list that mixes accounts: an outlined tile in the
/// tertiary ink for either forge. A coloured tile on every row was the loudest thing in the
/// list, beside an unread dot of nearly its hue; which account a row is from is a quiet fact.
pub fn forge_mark_quiet(p: &Pal, forge: Forge, size: f32) -> El {
    let monogram = text(forge.monogram()).font(ui((size * 0.5).round(), BOLD).tracking(-0.2)).color(p.tertiary).single_line();
    el().size(size, size).radius(size * 0.28).border(1.0, p.tertiary.alpha(0.55)).center().a11y_hidden().child(monogram)
}

pub fn pipeline_color(p: &Pal, status: PipelineStatus) -> rune::Color {
    match status {
        PipelineStatus::Success => p.green,
        PipelineStatus::Failed => p.red,
        PipelineStatus::Running | PipelineStatus::Pending => p.amber,
        PipelineStatus::Canceled | PipelineStatus::Skipped | PipelineStatus::Manual => p.tertiary,
    }
}

pub fn pipeline_dot(p: &Pal, status: PipelineStatus) -> El {
    el().size(7.0, 7.0).radius(3.5).fill(pipeline_color(p, status)).help(format!("Pipeline: {}", status.label()))
}

pub fn state_color(p: &Pal, state: ReviewState) -> rune::Color {
    match state {
        ReviewState::Approved => p.green,
        ReviewState::RequestedChanges => p.red,
        ReviewState::Unapproved => p.amber,
        ReviewState::Reviewed | ReviewState::ReviewStarted => p.blue,
        ReviewState::Unreviewed | ReviewState::Unknown => p.tertiary,
    }
}

/// The review state's mark, as the Swift app's SF Symbols drew it.
pub fn state_icon(p: &Pal, state: ReviewState, size: f32) -> El {
    let c = state_color(p, state);
    match state {
        ReviewState::Approved => filled_mark(&I::DISC, &I::SMALL_CHECK, c, p.paper, size),
        ReviewState::Unreviewed => icon(&I::DASHED_CIRCLE, size).color(c),
        ReviewState::ReviewStarted => icon(&I::LEFT_HALF_CIRCLE, size).color(c),
        ReviewState::Reviewed => icon(&I::BUBBLE_TEXT, size).color(c),
        ReviewState::RequestedChanges => icon(&I::EXCLAIM_CIRCLE, size).color(c),
        ReviewState::Unapproved => icon(&I::UNDO_CIRCLE, size).color(c),
        ReviewState::Unknown => icon(&I::PLAIN_CIRCLE, size).color(c),
    }
}

/// A filled shape with a mark knocked out of it in `ink`, like `checkmark.circle.fill`.
pub fn filled_mark(fill: &'static Icon, mark: &'static Icon, color: rune::Color, ink: rune::Color, size: f32) -> El {
    el().size(size, size).child(icon(fill, size).color(color).absolute(0.0, 0.0)).child(icon(mark, size).color(ink).absolute(0.0, 0.0))
}

/// Every count of comment threads: a bubble and the number, nothing for none. A reply you
/// haven't seen fills the bubble and turns both clay, so the state isn't carried by colour alone.
pub fn comment_count(p: &Pal, n: usize, fresh: bool) -> Option<El> {
    if n == 0 {
        return None;
    }
    let (glyph, tint) = if fresh { (&I::BUBBLE_12, p.accent) } else { (&I::BUBBLE_LINE_12, p.secondary) };
    let threads = if n == 1 { "1 thread".to_string() } else { format!("{n} threads") };
    let tip = if fresh { format!("{threads}, with a reply you haven’t seen") } else { threads };
    Some(
        row()
            .gap(3.0)
            .center_y()
            .help(tip)
            .child(icon(glyph, 12.0).color(tint))
            .child(text(n.to_string()).font(mono(12.0, MEDIUM).features("'tnum' 1")).color(tint).single_line()),
    )
}

/// A 1-point rule, snapped to whole device pixels as a CSS border is.
pub fn rule(p: &Pal) -> El {
    rune::rule(1.0, p.line).w_full()
}

/// A thin rounded bar filled to `fraction`; green when full.
pub fn progress_bar(p: &Pal, fraction: f32, width: f32) -> El {
    let f = fraction.clamp(0.0, 1.0);
    let bar = Progress::new(Some(f)).color(if f >= 1.0 { p.green } else { p.accent }).track_color(p.strong_line).build(&p.kit());
    // As wide as asked and as tall as its track, wherever it is put.
    bar.w(width).h(BAR_HEIGHT)
}

/// A small copy button: copies `value`, then shows a green check for a moment.
pub fn copy_button(s: &App, p: &Pal, key: &str, value: String, label: &'static str) -> El {
    let what = key.to_string();
    let b = CopyButton::new(value)
        .label(label)
        .help(label)
        .copied_help("Copied")
        .icon(&I::COPY)
        .copied_icon(&I::CHECK)
        .copied_color(p.green)
        .control_size(ControlSize::Mini)
        .copied(s.copied(key))
        .on_copy(move |s: &mut App, tx: &mut Tx| {
            s.copied = Some((what.clone(), tx.clock() + 1.5));
            tx.wake_after(std::time::Duration::from_millis(1550));
        })
        .build(&p.kit());
    reach(p, b.key(format!("copy-{key}")).size(22.0, 22.0))
}

/// "now", "4m", "3h", "2d", then "Oct 3": short enough for a sidebar row.
pub fn short_time(date: Date) -> String {
    let seconds = (Utc::now() - date).num_seconds().max(0);
    if seconds < 60 {
        "now".into()
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h", seconds / 3600)
    } else if seconds < 86_400 * 14 {
        format!("{}d", seconds / 86_400)
    } else {
        month_day(date)
    }
}

pub fn month_day(date: Date) -> String {
    let local = date.with_timezone(&chrono::Local);
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{} {}", MONTHS[local.month0() as usize], local.day())
}

/// "Oct 3, 2025 at 14:05", for tooltips.
pub fn long_date(date: Date) -> String {
    let local = date.with_timezone(&chrono::Local);
    format!("{}, {} at {}", month_day(date), local.year(), local.format("%H:%M"))
}

/// A column of lines of text, centred, for empty states. It's as wide as what holds it, and its
/// lines wrap inside that: a sidebar dragged narrow cuts none of them.
pub fn message(p: &Pal, glyph: Option<&'static Icon>, lines: &[&str]) -> El {
    let mut c = col().w_full().gap(10.0).items_center().padding(24.0);
    if let Some(i) = glyph {
        c = c.child(icon(i, 20.0).color(p.secondary));
    }
    for line in lines {
        c = c.child(
            text(line.to_string())
                .font(crate::ui::theme::LineHeight::lines(ui(13.0, 400.0), 1.4))
                .color(p.secondary)
                .wrap()
                .align(rune::Align::Center)
                .max_w(280.0)
                .shrink()
                .min_w(0.0),
        );
    }
    c
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Key, KeyEvent, Runtime, row};

    use super::{Chrome, ChromeButton, action_button, action_icon_button, progress_bar};
    use crate::ui::icons as I;
    use crate::ui::theme::Pal;

    /// How often each button of the row below was pressed.
    #[derive(Default)]
    struct Presses {
        go: usize,
        icon: usize,
        chrome: usize,
        tab: usize,
        off: usize,
    }

    /// One of each kind of button, then the same kinds disabled, each with a press attached
    /// after it is built, as every caller does.
    fn buttons(_: &Presses, _: &mut Cx<Presses>) -> El {
        let p = &Pal::new(true);
        let off = |s: &mut Presses| s.off += 1;
        row()
            .padding(20.0)
            .gap(8.0)
            .child(action_button(p, "go", Some(&I::CHECK), "Go", true, true).on_press(|s: &mut Presses| s.go += 1))
            .child(action_icon_button(p, "icon", &I::CHECK, "Go", false, true).on_press(|s: &mut Presses| s.icon += 1))
            .child(ChromeButton::new("chrome", "Refresh").icon(&I::REFRESH, 14.0).build(p).on_press(|s: &mut Presses| s.chrome += 1))
            .child(ChromeButton::new("tab", "Changes").style(Chrome::Text).count(3).build(p).on_press(|s: &mut Presses| s.tab += 1))
            .child(action_button(p, "go-off", None, "Go", true, false).on_press(off))
            .child(action_icon_button(p, "icon-off", &I::CHECK, "Go", false, false).on_press(off))
            .child(ChromeButton::new("chrome-off", "Refresh").icon(&I::REFRESH, 14.0).enabled(false).build(p).on_press(off))
            .child(progress_bar(p, 0.25, 90.0).key("progress"))
    }

    fn window() -> Runtime<Presses> {
        let mut rt = Runtime::new(Presses::default(), buttons, (640.0, 120.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt
    }

    fn key(rt: &mut Runtime<Presses>, key: Key) {
        rt.key(KeyEvent::from(key));
        rt.frame(1.0 / 60.0);
    }

    fn click(rt: &mut Runtime<Presses>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn tab_walks_the_buttons_in_order_and_return_and_space_press_them() {
        let mut rt = window();
        for (at, name) in ["go", "icon", "chrome", "tab"].into_iter().enumerate() {
            key(&mut rt, Key::Tab);
            assert_eq!(rt.presented_focus_key(), Some(name), "stop {at}");
            key(&mut rt, Key::Enter);
            key(&mut rt, Key::Text(" ".into()));
        }
        let s = &rt.state;
        assert_eq!([s.go, s.icon, s.chrome, s.tab], [2; 4], "each took Return and Space");
        key(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some("go"), "the disabled ones are no stop: Tab wraps");
        assert_eq!(rt.state.off, 0);
    }

    #[test]
    fn a_click_presses_a_button_without_taking_the_keyboard() {
        let mut rt = window();
        for name in ["go", "icon", "chrome", "tab"] {
            click(&mut rt, name);
            assert_eq!(rt.presented_focus_key(), None, "{name} leaves focus where it was");
        }
        let s = &rt.state;
        assert_eq!([s.go, s.icon, s.chrome, s.tab], [1; 4]);
    }

    #[test]
    fn a_disabled_button_takes_no_press_though_its_caller_attached_one() {
        let mut rt = window();
        for name in ["go-off", "icon-off", "chrome-off"] {
            click(&mut rt, name);
            rt.update(|_, tx| tx.focus(name, true));
            rt.frame(1.0 / 60.0);
            key(&mut rt, Key::Enter);
            key(&mut rt, Key::Text(" ".into()));
            let e = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(name)).expect(name);
            assert!(e.disabled && !e.focused, "{name} reads as disabled and holds no focus");
        }
        assert_eq!(rt.state.off, 0);
    }

    #[test]
    fn buttons_and_the_progress_bar_say_what_they_are() {
        let rt = window();
        let all = rt.elements();
        let named = |key: &str| all.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no element {key}"));
        for (key, name) in [("go", "Go"), ("icon", "Go"), ("chrome", "Refresh"), ("tab", "Changes")] {
            let e = named(key);
            assert_eq!((e.role, e.accessible_name.as_deref()), ("button", Some(name)), "{key}");
            assert!(e.focusable, "{key}");
        }
        assert_eq!(named("go").rect[3], 30.0);
        assert_eq!(named("icon").rect[2..], [30.0, 30.0]);
        assert_eq!(named("chrome").rect[2..], [28.0, 28.0]);
        let bar = named("progress");
        assert_eq!((bar.role, bar.rect[2], bar.rect[3]), ("progressbar", 90.0, 4.0));
    }

    /// The whole window on a made-up scene, with settings that are never saved.
    fn app(scene: fn(&mut crate::app::App)) -> Runtime<crate::app::App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    #[test]
    fn return_still_continues_past_whats_new() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_whats_new);
        assert!(rt.state.whats_new.is_some());
        assert_eq!(rt.presented_focus_key(), Some("whats-new-continue"), "the sheet opens on its default button, not the first one");
        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(1.0 / 60.0);
        assert!(rt.state.whats_new.is_none());
    }

    #[test]
    fn the_copy_button_says_copied_and_is_reached_by_the_keyboard() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_ask_chat);
        let button = |rt: &Runtime<crate::app::App>| {
            rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("copy-answer-"))).expect("a copy button")
        };
        let at = button(&rt);
        let name = at.key.clone().unwrap();
        assert_eq!((at.role, at.accessible_name.as_deref(), at.rect[2], at.rect[3]), ("button", Some("Copy Answer"), 22.0, 22.0));
        rt.update(|_, tx| tx.focus(&name, true));
        rt.frame(1.0 / 60.0);
        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(1.0 / 60.0);
        assert!(rt.state.copied(name.trim_start_matches("copy-")), "Return copies");
        assert_eq!(button(&rt).accessible_name.as_deref(), Some("Copied"));
    }

    #[test]
    fn tab_goes_through_the_window_in_reading_order() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_to_review);
        let mut stops = Vec::new();
        for _ in 0..40 {
            rt.key(KeyEvent::from(Key::Tab));
            rt.frame(1.0 / 60.0);
            let stop = rt.presented_focus_key().unwrap_or_default().to_string();
            if stops.first() == Some(&stop) {
                break;
            }
            // Every stop says what it is and has a name. (A review's own tabs walk theirs in
            // `detail::walk`.)
            let at = rt.elements().into_iter().find(|e| e.focused && !e.exiting).expect("Tab lands on something");
            assert!(!at.role.is_empty() && at.role != "group", "{stop} has no role");
            assert!(at.accessible_name.as_deref().is_some_and(|name| !name.trim().is_empty()), "{stop} has no name");
            stops.push(stop);
        }
        let at = |key: &str| stops.iter().position(|s| s == key).unwrap_or_else(|| panic!("Tab never reaches {key}: {stops:?}"));
        // The header, then the sidebar down to its foot, then the card's bar from its tabs to Approve.
        // Then the page under it: the overview's branch chip and the way into the changes.
        let path = [
            "toggle-sidebar",
            "refresh",
            "more",
            "inbox-bell",
            "mode-0",
            "queue",
            "settings",
            "tab-0",
            "open-forge",
            "review-button",
            "approve",
            "branch",
            "start-changes",
        ];
        assert!(path.windows(2).all(|w| at(w[0]) < at(w[1])), "{stops:?}");
        // The header's tabs are keyed by their request; the card's by their place.
        let (header, card): (Vec<&String>, Vec<&String>) = stops.iter().filter(|s| s.starts_with("tab-")).partition(|s| s.len() > "tab-0".len());
        assert_eq!(card.len(), 1, "the card's tabs are one stop; arrows move among them");
        assert_eq!(header.len(), 1, "and so are the header's");
        assert!(at("refresh") < at(header[0]) && at(header[0]) < at("more"), "{stops:?}");
    }

    #[test]
    fn mac_key_glyphs_read_as_words_off_mac() {
        assert_eq!(super::off_mac("Approve  ⇧⌘A"), "Approve  Ctrl+Shift+A");
        assert_eq!(super::off_mac("⌘↩ to post"), "Ctrl+Enter to post");
        assert_eq!(super::off_mac("Close Tab (⌘W)"), "Close Tab (Ctrl+W)");
        assert_eq!(super::off_mac("⌃⌘S"), "Ctrl+S");
        assert_eq!(super::off_mac("Overview  ⌥⌘1"), "Overview  Ctrl+Alt+1");
        assert_eq!(super::off_mac("⌘,"), "Ctrl+,");
        assert_eq!(super::off_mac("Send  ↩    New line  ⌥↩"), "Send  Enter    New line  Alt+Enter");
    }
}
