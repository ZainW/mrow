//! The settings sheet: tabs for accounts, the queue, notifications, Ask, the appearance, updates and
//! experiments. Changes apply as they're made;
//! the queue refreshes when the sheet closes if an account changed.

use rune::{El, Orientation, PopupMenu, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::headless::{RadioGroup, RadioItem, TabItem, Tabs};
use rune_kit::{Checkbox, CheckboxColors, Dialog, Kit, NumberField, SegmentedControl, TextInput};

use crate::app::App;
use crate::data::diff::DiffMode;
use crate::data::forge::Forge;
use crate::data::inbox::{self, Kind, Level};
use crate::data::prefs::{self, Appearance, Prefs};
use crate::data::reviewers::{self, Favourites};
use crate::data::update::{self, Phase};
use crate::ui::actions;
use crate::ui::components::{Chrome, ChromeButton, action_button, reach};
use crate::ui::icons as I;
use crate::ui::overlay;
use crate::ui::theme::{self, Pal, SEMIBOLD, SHEET_RADIUS, mono, serif, ui};

pub mod shortcuts;

/// The sheet's tabs, down its left edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Accounts,
    Queue,
    Notifications,
    Ask,
    Appearance,
    /// My own keys for commands: there only while Experimental → Custom shortcuts is on.
    Shortcuts,
    Updates,
    /// Features still being tried: each is off until switched on here.
    Experimental,
}

impl Tab {
    pub const ALL: [Tab; 8] = [Tab::Accounts, Tab::Queue, Tab::Notifications, Tab::Ask, Tab::Appearance, Tab::Shortcuts, Tab::Updates, Tab::Experimental];

    /// Whether the sheet offers the tab with these settings.
    fn offered(self, prefs: &Prefs) -> bool {
        self != Tab::Shortcuts || prefs.experimental_shortcuts
    }

    fn name(self) -> &'static str {
        match self {
            Tab::Accounts => "Accounts",
            Tab::Queue => "Queue",
            Tab::Notifications => "Notifications",
            Tab::Ask => "Ask",
            Tab::Appearance => "Appearance",
            Tab::Shortcuts => "Shortcuts",
            Tab::Updates => "Updates",
            Tab::Experimental => "Experimental",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Tab::Accounts => "settings-tab-accounts",
            Tab::Queue => "settings-tab-queue",
            Tab::Notifications => "settings-tab-notifications",
            Tab::Ask => "settings-tab-ask",
            Tab::Appearance => "settings-tab-appearance",
            Tab::Shortcuts => "settings-tab-shortcuts",
            Tab::Updates => "settings-tab-updates",
            Tab::Experimental => "settings-tab-experimental",
        }
    }

    fn icon(self) -> &'static rune::Icon {
        match self {
            Tab::Accounts => &I::PERSON,
            Tab::Queue => &I::TRAY,
            Tab::Notifications => &I::BELL,
            Tab::Ask => &I::BRAIN,
            Tab::Appearance => &I::APPEARANCE,
            Tab::Shortcuts => &I::KEYBOARD,
            Tab::Updates => &I::ARROW_UP,
            Tab::Experimental => &I::FLASK,
        }
    }
}

const SIDEBAR_WIDTH: f32 = 168.0;
const PANE_PADDING: f32 = 28.0;
const ROW_GAP: f32 = 12.0;
const GROUP_GAP: f32 = 24.0;
const LABEL_WIDTH: f32 = 156.0;
/// The padding each side of the Updates pane's Release Notes button.
const NOTES_PAD: f32 = 8.0;
/// How much of a pane's cut edge fades while there's more of it to scroll to.
const EDGE_FADE: f32 = 16.0;

/// The scrim and the sheet, as layers over the window.
pub fn sheet(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    let prefs = prefs::get();
    // A tab that's no longer offered (its experiment was switched off) shows the first one.
    let tab = if s.settings_tab.offered(&prefs) { s.settings_tab } else { Tab::default() };
    let nav = nav(p, tab, &prefs);
    // The sidebar fills the sheet's left side over its hairline, so it has the sheet's corners
    // and a hairline of its own, whose right edge is the rule between it and the pane.
    let sidebar = col()
        .w(SIDEBAR_WIDTH + 1.0)
        .h_full()
        .fill(p.chrome)
        .corners([SHEET_RADIUS, 0.0, 0.0, SHEET_RADIUS])
        .border(1.0, p.line)
        .pl(12.0)
        .pr(13.0)
        .py(20.0)
        .gap(16.0)
        .child(text("Settings").font(serif(20.0, SEMIBOLD)).color(p.text).px(8.0))
        .child(nav);
    let (title, groups) = match tab {
        Tab::Accounts => ("Accounts", Forge::ALL.iter().map(|f| account(s, p, k, &prefs, *f)).collect()),
        Tab::Queue => ("Queue", queue(s, p, k, &prefs)),
        Tab::Notifications => ("Notifications", notifications(p, k, &prefs)),
        Tab::Ask => ("Ask", ask(p, k, &prefs)),
        Tab::Appearance => ("Appearance", appearance(p, k, &prefs)),
        Tab::Shortcuts => ("Shortcuts", shortcuts::pane(s, p, k)),
        Tab::Updates => ("Updates", updates(s, p, k, &prefs)),
        Tab::Experimental => ("Experimental", experimental(p, k, &prefs)),
    };
    let mut content = col()
        .key(format!("settings-pane-{}", tab.name()))
        .w_full()
        .shrink()
        .min_h(0.0)
        .gap(GROUP_GAP)
        .px(PANE_PADDING)
        .pb(PANE_PADDING)
        .scroll(ScrollSpec { stick_bottom: false })
        // A long pane fades out at the sheet's edge instead of ending in half a line, and only
        // on the side with more to scroll to.
        .scroll_edge_fade(EDGE_FADE)
        .scroll_margin(EDGE_FADE);
    for g in groups {
        content = content.child(g);
    }
    let pane = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(
            row()
                .w_full()
                .px(PANE_PADDING)
                .pt(18.0)
                .pb(16.0)
                .center_y()
                .child(text(title).font(ui(16.0, SEMIBOLD)).color(p.text))
                .child(el().grow(1.0))
                .child(ChromeButton::new("close-settings", "Close").icon(&I::CLOSE, 13.0).build(p).on_press(close)),
        )
        .child(content);
    let body = row().w_full().grow(1.0).min_h(0.0).child(sidebar).child(pane);
    // Shrinks to fit the window; the pane scrolls inside.
    overlay::sheet(k, Dialog::new("settings", "Settings").content_key("settings").width(720.0).height(560.0).child(body).on_close_tx(close))
}

/// The tabs as a tab list: one Tab stop, with the arrows, Home and End moving among them. The
/// tab they land on shows at once, as a click's does.
fn nav(p: &Pal, tab: Tab, prefs: &Prefs) -> El {
    // Only the tabs on offer: an experiment's tab comes and goes with its switch.
    let offered: Vec<Tab> = Tab::ALL.into_iter().filter(|t| t.offered(prefs)).collect();
    Tabs::new("settings-nav")
        .label("Settings sections")
        .orientation(Orientation::Vertical)
        .selected(offered.iter().position(|t| *t == tab).unwrap_or(0))
        .tablist(col().key("settings-nav").w_full().gap(2.0))
        .tabs(offered.iter().map(|&t| TabItem::new(t.key(), t.name()).trigger(nav_item(p, t, t == tab))))
        .on_select_tx(move |s: &mut App, index: usize, _: &str, tx: &mut Tx| {
            tx.instant();
            if let Some(&t) = offered.get(index) {
                s.settings_tab = t;
            }
        })
        .build_tablist()
}

/// A tab's face. `nav` gives it its role, name and press.
fn nav_item(p: &Pal, tab: Tab, active: bool) -> El {
    let tint = if active { p.text } else { p.secondary };
    let item = row()
        .key(tab.key())
        .w_full()
        .h(28.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .child(icon(tab.icon(), 14.0).color(tint))
        .child(text(tab.name()).font(ui(13.0, 500.0)).color(tint).single_line());
    if active { item.fill(p.selected) } else { item.hover(p.hover) }
}

/// Closes the sheet, every way it can close: a changed account refreshes the queue.
pub fn close(s: &mut App, _: &mut Tx) {
    s.settings_open = false;
    if s.settings_dirty {
        s.settings_dirty = false;
        s.store.refresh();
    }
}

/// A group of rows under an optional subheading.
fn group(p: &Pal, heading: Option<&str>, rows: Vec<El>) -> El {
    let mut c = col().w_full().gap(ROW_GAP);
    if let Some(h) = heading {
        c = c.child(text(h.to_string()).font(ui(13.0, SEMIBOLD)).color(p.text).pb(2.0));
    }
    for r in rows {
        c = c.child(r);
    }
    c
}

/// A label on the left (with its one-line help under it) and the control on the right.
fn line(p: &Pal, label: &str, help: Option<&str>, content: El) -> El {
    let mut name = col().w(LABEL_WIDTH).gap(2.0).child(text(label.to_string()).font(ui(13.0, 400.0)).color(p.text).single_line());
    if let Some(help) = help {
        name = name.child(text(help.to_string()).font(ui(12.0, 400.0)).color(p.secondary.mix(p.text, 0.08)).wrap());
    }
    row().w_full().gap(ROW_GAP).center_y().child(name).child(content.shrink().min_w(0.0))
}

/// A checkbox that spans the row, its help under the label. Every on/off setting in the sheet is
/// one of these: the labels are sentences with help that wraps under them, which a checkbox
/// carries and a switch's short trailing track doesn't.
fn check(p: &Pal, k: &Kit, label: &str, help: Option<&str>, on: bool, f: impl Fn(&mut Prefs) + 'static, dirties: bool) -> El {
    check_then(p, k, label, help, on, f, move |s: &mut App| {
        if dirties {
            s.settings_dirty = true;
        }
    })
}

/// A `check` for a setting the menu bar shows: an experiment whose commands come and go from it,
/// or the keys commands answer to. The menu is built again once the change is saved.
fn check_menu(p: &Pal, k: &Kit, label: &str, help: Option<&str>, on: bool, f: impl Fn(&mut Prefs) + 'static) -> El {
    check_then(p, k, label, help, on, f, |_: &mut App| crate::platform::rebuild_menu())
}

/// A `check` that does `then` once its change is saved. What follows a change goes here and
/// never inside `f`: `f` runs while `prefs::update` holds the settings, and anything there that
/// reads them (as building the menu does) would wait on itself.
fn check_then(p: &Pal, k: &Kit, label: &str, help: Option<&str>, on: bool, f: impl Fn(&mut Prefs) + 'static, then: impl Fn(&mut App) + 'static) -> El {
    let mut c = Checkbox::new(on).label(label.to_string()).on_toggle(move |s: &mut App| {
        prefs::update(&f);
        then(s);
    });
    // The help is the checkbox's description to a screen reader; the line under it is for the eye.
    if let Some(help) = help {
        c = c.description(help.to_string()).hide_description();
    }
    let mut out = col().w_full().gap(2.0).child(c.build(&check_kit(p, k)));
    if let Some(help) = help {
        out = out.child(text(help.to_string()).font(ui(12.0, 400.0)).color(p.secondary.mix(p.text, 0.08)).wrap().pl(HELP_INDENT).a11y_hidden());
    }
    out
}

/// Where a checkbox's label starts, and so its help under it: the kit's 16-point box and the 12
/// between it and its words.
const HELP_INDENT: f32 = 28.0;

/// The kit as a checkbox on a sheet reads it. Ticked is the louder of the two: the box filled
/// with the accent and its check in `on_accent`, where the kit's own is a pale fill under a thin
/// grey check. Unticked is an empty box edged in the secondary ink, which the sheet's paper
/// doesn't lose as it does the kit's weak line.
pub fn check_kit(p: &Pal, k: &Kit) -> Kit {
    let mut k = k.clone();
    k.metrics.checkbox =
        Some(CheckboxColors { fill: p.accent, border: p.accent, mark: on_accent(p), unchecked_border: Some(p.secondary), ..CheckboxColors::kit(&k) });
    k
}

/// How far apart two colours are, as WCAG counts it: 1 for none, 21 for black on white.
fn contrast(a: rune::Color, b: rune::Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The ink of a mark drawn on the accent: the paper's colour, unless a theme's accent is so near
/// its paper that its text reads better there.
pub fn on_accent(p: &Pal) -> rune::Color {
    if contrast(p.paper, p.accent) >= contrast(p.text, p.accent) { p.paper } else { p.text }
}

fn account(s: &App, p: &Pal, k: &Kit, prefs: &Prefs, forge: Forge) -> El {
    let enabled = prefs.is_enabled(forge);
    let mut rows = vec![check(
        p,
        k,
        &format!("Show {} reviews", forge.name()),
        None,
        enabled,
        move |p| match forge {
            Forge::Gitlab => p.gitlab_enabled = !p.gitlab_enabled,
            Forge::Github => p.github_enabled = !p.github_enabled,
        },
        true,
    )];
    if enabled {
        let account = s.store.accounts.get(&forge);
        let (signed, failed) = match account {
            Some(a) if a.me.is_some() => {
                let me = a.me.as_ref().unwrap();
                (format!("{} (@{})", me.name, me.username), false)
            }
            Some(a) if a.error.is_some() => (a.error.clone().unwrap(), true),
            _ => (format!("Not yet. Run “{}” in a terminal.", forge.cli().login_command), false),
        };
        // A CLI's error can run long and ends in what to do about it: three lines, and the whole
        // of it in a tip when even those cut it short.
        let said = text(signed.clone()).font(ui(13.0, 400.0)).color(if failed { p.red } else { p.secondary }).wrap().max_lines(3).help_when_truncated(signed);
        rows.push(line(p, "Signed in as", None, said));
        let (host, path) = match forge {
            Forge::Gitlab => (&s.settings.hostname, &s.settings.glab_path),
            Forge::Github => (&s.settings.github_host, &s.settings.gh_path),
        };
        rows.push(line(p, "Host", None, field(p, k, forge, true, host, forge.default_host().to_string())));
        // Headless scenes show a made-up path, never the machine's own.
        let detected = if crate::HEADLESS.load(std::sync::atomic::Ordering::Relaxed) {
            format!("/usr/local/bin/{}", forge.cli().name)
        } else {
            forge.cli().executable().unwrap_or_else(|_| crate::data::paths::tool_dirs()[0].join(forge.cli().name).to_string_lossy().into_owned())
        };
        rows.push(line(p, &format!("{} path", forge.cli().name), None, field(p, k, forge, false, path, detected)));
    }
    group(p, Some(forge.name()), rows)
}

/// The draft behind an account's host or path field.
fn draft(s: &mut App, forge: Forge, host: bool) -> &mut TextEdit {
    match (forge, host) {
        (Forge::Gitlab, true) => &mut s.settings.hostname,
        (Forge::Gitlab, false) => &mut s.settings.glab_path,
        (Forge::Github, true) => &mut s.settings.github_host,
        (Forge::Github, false) => &mut s.settings.gh_path,
    }
}

/// The setting that field writes.
fn saved(p: &mut Prefs, forge: Forge, host: bool) -> &mut String {
    match (forge, host) {
        (Forge::Gitlab, true) => &mut p.hostname,
        (Forge::Gitlab, false) => &mut p.glab_path,
        (Forge::Github, true) => &mut p.github_host,
        (Forge::Github, false) => &mut p.gh_path,
    }
}

/// The edge of a field on the sheet. One rule for every field in the app: on a sheet's paper a
/// field is a well with an edge, a point of the strong line, as the pop-up buttons beside it
/// are; on the chrome (the sidebar's filter, the header's, the palette's) it's a well with no
/// edge. The chrome is darker than a well, so the fill alone sets a field off there; a sheet is
/// nearly a well's colour, and the kit's own half point of `line` is lost on it. A field the
/// kit edges itself and colours by its state (a shortcut's recorder) takes the same edge from
/// `sheet_kit`.
fn edged(p: &Pal, field: El) -> El {
    field.border(1.0, p.strong_line)
}

/// The kit as a field on a sheet reads it where the field draws its own edge: that edge is the
/// strong line `edged` gives the others.
pub fn sheet_kit(p: &Pal, k: &Kit) -> Kit {
    let mut k = k.clone();
    k.c.border_base = p.strong_line;
    k
}

fn field(p: &Pal, k: &Kit, forge: Forge, host: bool, edit: &TextEdit, placeholder: String) -> El {
    let input = TextInput::new(edit)
        .width(None)
        .height(28.0)
        .text_style(mono(12.0, 400.0))
        .placeholder(placeholder)
        .label(if host { format!("{} host", forge.name()) } else { format!("{} path", forge.cli().name) })
        .on_edit(move |s: &mut App| draft(s, forge, host))
        .on_change(move |s: &mut App, _: &mut Tx| {
            let value = draft(s, forge, host).text.clone();
            prefs::update(|p| *saved(p, forge, host) = value);
            s.settings_dirty = true;
        })
        .build(k);
    edged(p, input).grow(1.0)
}

/// A pop-up button: the current choice and a chevron, opening a native menu.
fn picker(p: &Pal, key: &'static str, name: &str, options: &[(&'static str, &'static str)], current: &str, pick: fn(&mut Prefs, &str)) -> El {
    let title = options.iter().find(|(id, _)| *id == current).map_or(current, |(_, t)| t).to_string();
    let selected = current.to_string();
    let options = options.to_vec();
    popup_button(p, key, format!("{name}: {title}"), title).on_press(move |_: &mut App, tx: &mut Tx| {
        let menu = PopupMenu::picker(options.iter().copied(), &selected);
        crate::ui::popup::menu(tx, menu, key, move |_: &mut App, picked, _| {
            if let Some(id) = picked {
                prefs::update(|p| pick(p, id));
            }
        });
    })
}

/// A pop-up button's face; the caller opens its menu.
fn popup_button(p: &Pal, key: impl Into<String>, label: String, title: String) -> El {
    let face = row()
        .key(key.into())
        .role("button")
        .label(label)
        // As tall as the text fields it shares the sheet with.
        .h(28.0)
        .pl(10.0)
        .pr(8.0)
        .gap(6.0)
        .center_y()
        .radius(6.0)
        .fill(p.paper)
        .border(1.0, p.strong_line)
        .hover(p.hover)
        .press(p.selected)
        .child(text(title).font(ui(13.0, 400.0)).color(p.text).single_line())
        .child(icon(&I::CHEVRON_UP_DOWN, 10.0).color(p.secondary));
    // In the Tab order on every system: a sheet of settings has little else to stop at.
    reach(p, face).tab_always(true)
}

const REFRESH: &[(&str, &str)] = &[("0", "Never"), ("1", "Minute"), ("5", "5 minutes"), ("15", "15 minutes"), ("30", "30 minutes")];
const SORT: &[(&str, &str)] = &[("newest", "Newest request first"), ("oldest", "Waiting longest first")];

/// The fewest and the most days Done looks back.
const DONE_DAYS: std::ops::RangeInclusive<i64> = 1..=90;

/// How far back Done looks, as a number to type or step: the arrows and the − and + buttons
/// move it a day, Page Up and Down ten, and Return or leaving the field settles what was typed
/// inside the range. The setting is the value shown; the field's own state is only the draft.
fn done_days(s: &App, p: &Pal, k: &Kit, prefs: &Prefs) -> El {
    let field = NumberField::new(&s.settings.done_days)
        .controlled_value(Some(prefs.done_days as f64))
        .label("Days Done looks back")
        .range(*DONE_DAYS.start() as f64..=*DONE_DAYS.end() as f64)
        .integer()
        .allow_empty(false)
        .select_all_on_focus(true)
        .suffix(if prefs.done_days == 1 { "day" } else { "days" })
        .stepper(true)
        .text_style(ui(13.0, 400.0).features("'tnum' 1"))
        // The kit sizes − and + from the field's height: at 30 each is 22 points square, the
        // least a pointer should have to hit.
        .height(30.0)
        .width(Some(128.0))
        .on_edit(|s: &mut App| &mut s.settings.done_days)
        .on_commit(|s: &mut App, days: Option<f64>| {
            let Some(days) = days else { return };
            prefs::update(|p| p.done_days = (days.round() as i64).clamp(*DONE_DAYS.start(), *DONE_DAYS.end()));
            s.settings_dirty = true;
        })
        .build(k);
    edged(p, stepper_buttons(p, field)).key("done-days")
}

/// The kit's − and + with a face at rest. It draws them as bare glyphs that only show a button
/// under the pointer, which in a field reads as more of its text; here each is a chip a step
/// darker than the field, a step more under the pointer and another while held. Everything else
/// about them (their size, what they do, when they dim) stays the kit's.
fn stepper_buttons(p: &Pal, mut field: El) -> El {
    field.children = std::mem::take(&mut field.children).into_iter().map(|child| stepper_buttons(p, child)).collect();
    match field.key_ref() {
        Some("decrement" | "increment") => field.fill(p.hover).hover(p.selected).press(p.strong_line),
        _ => field,
    }
}

fn queue(s: &App, p: &Pal, k: &Kit, prefs: &Prefs) -> Vec<El> {
    let stepper = done_days(s, p, k, prefs);
    vec![
        group(
            p,
            None,
            vec![
                line(
                    p,
                    "Refresh every",
                    Some("How often to check."),
                    picker(p, "refresh-every", "Refresh every", REFRESH, &prefs.refresh_minutes.to_string(), |p, id| {
                        p.refresh_minutes = id.parse().unwrap_or(5)
                    }),
                ),
                line(p, "Done looks back", Some("How far back Done goes."), stepper),
                line(
                    p,
                    "Sort",
                    None,
                    picker(p, "sort-order", "Sort", SORT, if prefs.oldest_first { "oldest" } else { "newest" }, |p, id| p.oldest_first = id == "oldest"),
                ),
                check(p, k, "Show drafts in To review", None, prefs.show_drafts, |p| p.show_drafts = !p.show_drafts, false),
            ],
        ),
        default_reviewers(p, prefs),
    ]
}

/// The default reviewer for each host with favourites, chosen among them.
fn default_reviewers(p: &Pal, prefs: &Prefs) -> El {
    let mut rows: Vec<El> = prefs.favourite_reviewers.iter().map(|(scope, favourites)| default_reviewer(p, scope, favourites)).collect();
    let help = if rows.is_empty() {
        "Star someone in a request’s reviewer picker, then choose them here."
    } else {
        "Offered on your requests with nobody asked. Mrow asks them only when you say so."
    };
    rows.push(text(help).font(ui(12.0, 400.0)).color(p.secondary.mix(p.text, 0.08)).wrap().w_full());
    group(p, Some("Default reviewer"), rows)
}

/// The menu's id for no default reviewer. Menu items need an id, and no username on either
/// forge starts with a hyphen.
const NOBODY: &str = "-none";

/// None, then each favourite, with the current default checked.
fn default_menu(favourites: &Favourites) -> PopupMenu {
    let people = favourites.people.iter().map(|f| (f.username.as_str(), f.name.as_str()));
    let selected = favourites.default_person().map_or(NOBODY, |c| c.username.as_str());
    PopupMenu::picker(std::iter::once((NOBODY, "None")).chain(people), selected)
}

/// The default a pick in that menu stands for.
fn picked_default(id: &str) -> Option<&str> {
    (id != NOBODY).then_some(id)
}

/// What a favourites scope is called: the forge for its own host, saying so when Settings
/// names none, else the host.
fn scope_label(scope: &str) -> String {
    let (forge, host) = scope.split_once(':').unwrap_or((scope, ""));
    match Forge::from_raw(forge) {
        Some(f) if host.is_empty() => format!("{} (CLI default)", f.name()),
        Some(f) if f.default_host() == host => f.name().to_string(),
        _ => host.to_string(),
    }
}

fn default_reviewer(p: &Pal, scope: &str, favourites: &Favourites) -> El {
    let label = scope_label(scope);
    let current = favourites.default_person();
    let title = current.map_or_else(|| "None".to_string(), |c| c.name.clone());
    let menu = default_menu(favourites);
    let (key, scope) = (format!("default-reviewer-{scope}"), scope.to_string());
    let anchor = key.clone();
    let button = popup_button(p, key, format!("Default reviewer on {label}: {title}"), title).on_press(move |_: &mut App, tx: &mut Tx| {
        let scope = scope.clone();
        crate::ui::popup::menu(tx, menu.clone(), anchor.clone(), move |_: &mut App, picked, _| {
            if let Some(id) = picked {
                reviewers::set_default(&scope, picked_default(id));
            }
        });
    });
    line(p, &label, None, button)
}

/// The master switch for banners, then each kind of event: a banner and the inbox, the inbox
/// only, or nothing.
fn notifications(p: &Pal, k: &Kit, prefs: &Prefs) -> Vec<El> {
    let master = group(
        p,
        None,
        vec![check(
            p,
            k,
            "Show banners",
            Some("When off, nothing pops up. Events still reach the inbox as set below."),
            prefs.notify,
            |p| p.notify = !p.notify,
            false,
        )],
    );
    let labels: Vec<&str> = Level::ALL.iter().map(|l| l.name()).collect();
    let mut rows = Vec::new();
    for kind in Kind::ALL {
        let current = Level::ALL.iter().position(|l| *l == inbox::level(&prefs.inbox_levels, kind));
        let control = SegmentedControl::new(&labels, current)
            .label(kind.label())
            .fit()
            .on_pick(move |_: &mut App, index: usize, _: &mut Tx| {
                prefs::update(|p| {
                    p.inbox_levels.insert(kind, Level::ALL[index]);
                });
            })
            .build(k);
        rows.push(line(p, kind.label(), None, el().key(format!("level-{kind:?}")).child(control)));
    }
    vec![master, group(p, Some("Events"), rows)]
}

/// Whether the agent in Ask may change my own requests' branches.
fn ask(p: &Pal, k: &Kit, prefs: &Prefs) -> Vec<El> {
    vec![group(
        p,
        Some("My own requests"),
        vec![check(
            p,
            k,
            "Let the agent edit and run commands",
            Some(
                "It works in a checkout of the request’s branch, signed out of gh and glab. It commits only when you ask, and leaves pushing to you. Claude, Cursor and pi can; opencode only reads. Turning this off starts those chats afresh.",
            ),
            prefs.ask_can_edit,
            |p| p.ask_can_edit = !p.ask_can_edit,
            false,
        )],
    )]
}

fn appearance(p: &Pal, k: &Kit, prefs: &Prefs) -> Vec<El> {
    let choices = [Appearance::System, Appearance::Light, Appearance::Dark];
    let labels: Vec<&str> = choices.iter().map(|a| a.name()).collect();
    let current = choices.iter().position(|a| *a == prefs.appearance);
    let control = SegmentedControl::new(&labels, current)
        .label("Mode")
        .fit()
        .on_pick(move |_: &mut App, index: usize, tx: &mut Tx| {
            tx.instant();
            prefs::update(|p| p.appearance = choices[index]);
            crate::platform::apply_appearance();
        })
        .build(k);
    let modes: Vec<&str> = DiffMode::ALL.iter().map(|m| m.name()).collect();
    let diff = SegmentedControl::new(&modes, DiffMode::ALL.iter().position(|m| *m == prefs.diff_mode))
        .label("Diff view")
        .fit()
        .on_pick(|_: &mut App, index: usize, tx: &mut Tx| {
            tx.instant();
            prefs::update(|p| p.diff_mode = DiffMode::ALL[index]);
        })
        .build(k);
    let mut out = vec![group(p, None, vec![line(p, "Mode", None, control), line(p, "Diff view", Some("Inline marks changed words in place."), diff)])];
    // The set in use comes first.
    let order = if p.dark { [true, false] } else { [false, true] };
    for dark in order {
        out.push(theme_group(p, prefs, dark, dark == p.dark));
    }
    out
}

const SWATCH_WIDTH: f32 = 108.0;
/// Around a swatch's picture and name, inside the card that takes its hover and its ring.
const SWATCH_PAD: f32 = 4.0;

fn theme_group(p: &Pal, prefs: &Prefs, dark: bool, in_use: bool) -> El {
    let chosen = if dark { &prefs.dark_theme } else { &prefs.light_theme };
    let options = theme::theme_options(dark);
    let chosen = if options.iter().any(|(id, _)| id == chosen) { chosen.as_str() } else { theme::MROW_THEME };
    let title = if dark { "Dark themes" } else { "Light themes" };
    // A radio group: one Tab stop, and the arrows walk the swatches in reading order, choosing
    // the one they land on, so the window shows each theme as it's passed.
    let grid = RadioGroup::new(if dark { "theme-grid-dark" } else { "theme-grid-light" })
        .label(title)
        .container(row().w_full().flex_wrap().gaps(8.0, 8.0))
        .items(options.into_iter().map(|(id, name)| RadioItem::new(id, name).checked(id == chosen).visual(swatch(p, dark, id, name, id == chosen))))
        // A selected card still answers a click: with the other appearance forced, it switches to this one.
        .on_select_tx(move |_: &mut App, _: usize, id: &str, tx: &mut Tx| {
            tx.instant();
            pick_theme(dark, id)
        })
        .build();
    let mut head = row().w_full().gap(8.0).center_y().child(text(title).font(ui(13.0, SEMIBOLD)).color(p.text));
    if in_use {
        head = head.child(text("In use").font(ui(12.0, 400.0)).color(p.tertiary));
    }
    // A swatch's picture sits its card's padding in from the card's edge: the grid starts that
    // much to the left, so the pictures line up under the heading.
    col().key(if dark { "themes-dark" } else { "themes-light" }).w_full().gap(ROW_GAP).child(head).child(grid.ml(-SWATCH_PAD))
}

/// One theme, drawn in its own colours: the window, a card on it, text bars and the accent
/// with the status colours. Selecting it rings it in the current accent. `theme_group` makes it
/// a radio.
fn swatch(p: &Pal, dark: bool, id: &'static str, name: &'static str, selected: bool) -> El {
    let t = theme::pal_for(dark, id);
    let bar = |w: f32, color| el().w(w).h(4.0).radius(2.0).fill(color);
    let dot = |color| el().size(6.0, 6.0).radius(3.0).fill(color);
    let card = col()
        .w_full()
        .padding(8.0)
        .gap(5.0)
        .radius(5.0)
        .fill(t.paper)
        .border(1.0, t.line)
        .child(bar(46.0, t.text))
        .child(bar(66.0, t.secondary))
        .child(row().gap(4.0).center_y().pt(3.0).child(el().w(18.0).h(6.0).radius(3.0).fill(t.accent)).child(dot(t.green)).child(dot(t.red)));
    let preview = col().w_full().h(64.0).padding(8.0).radius(8.0).fill(t.chrome).border(1.0, p.line).child(card);
    let mut label =
        row().w_full().gap(4.0).center_y().px(2.0).child(
            text(name).font(ui(12.0, 400.0)).color(if selected { p.text } else { p.secondary }).truncate().shrink().min_w(0.0).help_when_truncated(name),
        );
    if selected {
        label = label.child(el().grow(1.0)).child(icon(&I::SMALL_CHECK, 12.0).color(p.accent));
    }
    let card = col()
        .key(format!("theme-{}-{id}", if dark { "dark" } else { "light" }))
        .w(SWATCH_WIDTH + 2.0 * SWATCH_PAD)
        .padding(SWATCH_PAD)
        .gap(6.0)
        .radius(12.0)
        .child(preview)
        .child(label);
    if selected { card.outline(2.0, 0.0, p.accent) } else { card.hover(p.hover) }
}

/// Sets the theme for its appearance. If the other appearance is forced, switches to this one,
/// so the click shows.
fn pick_theme(dark: bool, id: &str) {
    let forced_other = match prefs::read(|p| p.appearance) {
        Appearance::Light => dark,
        Appearance::Dark => !dark,
        Appearance::System => false,
    };
    prefs::update(|p| {
        if dark {
            p.dark_theme = id.to_string();
        } else {
            p.light_theme = id.to_string();
        }
        if forced_other {
            p.appearance = if dark { Appearance::Dark } else { Appearance::Light };
        }
    });
    if forced_other {
        crate::platform::apply_appearance();
    }
}

/// Features still being tried, each off until switched on here.
fn experimental(p: &Pal, k: &Kit, prefs: &Prefs) -> Vec<El> {
    vec![group(
        p,
        None,
        vec![
            check(
                p,
                k,
                "Checkpoints and function analysis",
                Some(
                    "Save a review checkpoint, compare two revisions and analyse changed functions, all read from your local clone. Start Reading and Continue Reading, the reading order and the author’s walkthrough are on for everyone.",
                ),
                prefs.experimental_guided_review,
                |p| p.experimental_guided_review = !p.experimental_guided_review,
                false,
            ),
            check(
                p,
                k,
                "Reorder tabs by dragging",
                Some(&crate::ui::components::keys(
                    "Drag a tab in the header to move it, or focus it and press \u{2325}\u{2190} or \u{2325}\u{2192}; the order is kept. The tabs are drawn by Rune\u{2019}s tab strip while this is on, so their widths differ a little.",
                )),
                prefs.experimental_tab_reorder,
                |p| p.experimental_tab_reorder = !p.experimental_tab_reorder,
                false,
            ),
            check_menu(
                p,
                k,
                "Snooze until a date",
                Some("Adds Pick a Date… to the snooze menus: a calendar to pick the morning a request comes back."),
                prefs.experimental_snooze_date,
                |p| p.experimental_snooze_date = !p.experimental_snooze_date,
            ),
            check_menu(
                p,
                k,
                "Find in job logs",
                Some("Puts a Find bar on a job’s open log that marks each match and steps between them."),
                prefs.experimental_log_search,
                // Find Next and Find Previous step through a log's find too.
                |p| p.experimental_log_search = !p.experimental_log_search,
            ),
            check_menu(
                p,
                k,
                "Custom shortcuts",
                Some("Choose your own keys for commands in a Shortcuts tab here. Off, every command answers to its own keys again."),
                prefs.experimental_shortcuts,
                |p| p.experimental_shortcuts = !p.experimental_shortcuts,
            ),
            check_menu(
                p,
                k,
                "Insights",
                Some(
                    "Adds an Insights command that charts how long reviews have waited, who is waiting and where your own stand, from the queue already loaded.",
                ),
                prefs.experimental_insights,
                |p| p.experimental_insights = !p.experimental_insights,
            ),
            check(
                p,
                k,
                "Check spelling in comments",
                Some(
                    "Marks misspelled words in the comments, review summaries, titles and descriptions you write, and leaves code alone. Questions to an agent aren’t checked. On Linux it needs Hunspell dictionaries installed.",
                ),
                prefs.experimental_spellcheck,
                |p| p.experimental_spellcheck = !p.experimental_spellcheck,
                false,
            ),
            check_menu(
                p,
                k,
                "Find in a review",
                Some("With a review open, Find searches its changes, comments or description instead of filtering the list."),
                prefs.experimental_find,
                |p| p.experimental_find = !p.experimental_find,
            ),
            check(
                p,
                k,
                "Previews on hover",
                Some("Rest the pointer on a request’s reference or someone’s picture in a review for a card of what Mrow already knows."),
                prefs.experimental_hover_cards,
                |p| p.experimental_hover_cards = !p.experimental_hover_cards,
                false,
            ),
            check(
                p,
                k,
                "Filter changed files",
                Some("Adds a field to a review\u{2019}s Changes tab that narrows its file list to the paths you type. The diffs stay whole."),
                prefs.experimental_file_filter,
                |p| p.experimental_file_filter = !p.experimental_file_filter,
                false,
            ),
            check(
                p,
                k,
                "Review windows",
                Some(&crate::ui::windows::about()),
                prefs.experimental_windows,
                |p| p.experimental_windows = !p.experimental_windows,
                false,
            ),
            check(
                p,
                k,
                "Comment on several lines",
                Some("Drag down the line numbers in Changes, or Shift-click one, to leave one comment on the lines between."),
                prefs.experimental_line_ranges,
                |p| p.experimental_line_ranges = !p.experimental_line_ranges,
                false,
            ),
            check(
                p,
                k,
                "Compare changed pictures",
                Some(
                    "Shows a changed picture\u{2019}s old and new versions in Changes: side by side, under a divider you drag, or one over the other. Both are fetched when the file scrolls into view.",
                ),
                prefs.experimental_image_diff,
                |p| p.experimental_image_diff = !p.experimental_image_diff,
                false,
            ),
            check(
                p,
                k,
                "Rune’s diff view",
                Some(
                    "Draws the Changes tab’s diffs with Rune’s own diff view, under the file list, to compare with Mrow’s. Unified and Split only: Inline, Commits, a comparison between checkpoints, the reading order and the quick filter keep Mrow’s.",
                ),
                prefs.experimental_kit_diff,
                |p| p.experimental_kit_diff = !p.experimental_kit_diff,
                false,
            ),
        ],
    )]
}

fn updates(s: &App, p: &Pal, k: &Kit, prefs: &Prefs) -> Vec<El> {
    let u = &s.updater;
    let (status, failed) = match &u.phase {
        _ if !update::ENABLED => ("built from source".to_string(), false),
        Phase::Idle => (String::new(), false),
        Phase::Checking => ("checking…".into(), false),
        Phase::Current => ("up to date".into(), false),
        Phase::Downloading(v) => (format!("downloading {v}…"), false),
        Phase::Ready(r) => (format!("{} is ready", r.version), false),
        Phase::Failed(e) => (e.clone(), true),
    };
    let mut version = row()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .child(text(update::VERSION).font(ui(13.0, 400.0).features("'tnum' 1")).color(p.text).single_line());
    if !status.is_empty() {
        let tint = if failed { p.red } else { p.tertiary };
        version = version.child(text(status.clone()).font(ui(13.0, 400.0)).color(tint).truncate().shrink().min_w(0.0).help_when_truncated(status));
    }
    let button = if u.ready().is_some() {
        action_button(p, "restart-update", None, "Restart to Update", true, true).on_press(actions::restart_to_update)
    } else {
        action_button(p, "check-updates", None, "Check Now", false, update::ENABLED && !u.busy()).on_press(actions::check_for_updates)
    };
    // A text button's words sit its padding in from its edge: pulled back by that much, they
    // start where the labels over them do, and its hover fill reaches a little past them.
    let notes = ChromeButton::new("release-notes", "Release Notes")
        .icon(&I::ARROW_UP_RIGHT, 12.0)
        .style(Chrome::Text)
        .pad(NOTES_PAD)
        .build(p)
        .on_press(actions::release_notes);
    let mut rows = vec![line(p, "Version", None, row().grow(1.0).gap(8.0).center_y().child(version).child(button))];
    if update::ENABLED {
        rows.push(check(p, k, "Download updates automatically", None, prefs.auto_update, |p| p.auto_update = !p.auto_update, false));
    }
    rows.push(row().w_full().child(notes.ml(-NOTES_PAD)));
    vec![group(p, None, rows)]
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, el};

    use super::*;
    use crate::data::models::Person;

    /// Opens the default reviewer's menu on a press and keeps what was picked.
    #[derive(Default)]
    struct Chooser(Favourites);

    static PICKED: std::sync::Mutex<Vec<Option<String>>> = std::sync::Mutex::new(Vec::new());

    fn chooser() -> Chooser {
        let mut favourites = Favourites::default();
        favourites.toggle(&Person::new("maya", "Maya Lindqvist"));
        Chooser(favourites)
    }

    fn chooser_view(_: &Chooser, _: &mut Cx<Chooser>) -> El {
        el().key("choose").size(100.0, 40.0).on_press(|s: &mut Chooser, tx: &mut Tx| {
            tx.popup_menu(default_menu(&s.0), "choose", |s: &mut Chooser, picked, _| {
                if let Some(id) = picked {
                    s.0.set_default(picked_default(id));
                }
                PICKED.lock().unwrap().push(s.0.default_person().map(|p| p.username.clone()));
            });
        })
    }

    #[test]
    fn the_clis_default_is_never_mistaken_for_a_named_host() {
        assert_eq!(scope_label("github:"), "GitHub (CLI default)");
        assert_eq!(scope_label("github:github.com"), "GitHub");
        assert_eq!(scope_label("gitlab:"), "GitLab (CLI default)");
        assert_eq!(scope_label("gitlab:gitlab.example.com:8443"), "gitlab.example.com:8443");
    }

    /// Rune checks a menu only as it opens one, so this goes through its headless runner. A
    /// menu it refuses can't be picked from, which ends the run with an error. Needs a GPU, or
    /// a software one such as lavapipe, like the scenes.
    #[test]
    fn the_default_reviewer_menu_opens_and_can_set_and_clear_it() {
        let dir = std::env::temp_dir().join(format!("mrow-menu-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (script, tree) = (dir.join("script.json"), dir.join("tree.json"));
        let events = serde_json::json!([
            {"t": 0.1, "type": "tap", "key": "choose"},
            {"t": 0.4, "type": "menu-pick", "id": "maya"},
            {"t": 0.6, "type": "tap", "key": "choose"},
            {"t": 0.9, "type": "menu-pick", "id": NOBODY},
            {"t": 1.2, "type": "mark", "name": "end"},
        ]);
        std::fs::write(&script, events.to_string()).unwrap();
        let args = ["mrow", "--script", script.to_str().unwrap(), "--tree", tree.to_str().unwrap()];
        let app = rune::App::new(rune::AppSpec::new("Chooser", (200.0, 100.0), chooser, chooser_view));
        rune::tooling::headless(app, rune::tooling::Args::parse_from(args.map(String::from).to_vec()));
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!(*PICKED.lock().unwrap(), [Some("maya".to_string()), None]);
    }

    fn frames(rt: &mut rune::Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn click(rt: &mut rune::Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    fn press(rt: &mut rune::Runtime<App>, key: rune::Key) {
        rt.key(rune::KeyEvent::from(key));
        frames(rt);
    }

    /// Replaces what the focused field holds, as Select All and typing do.
    fn retype(rt: &mut rune::Runtime<App>, text: &str) {
        rt.key(rune::KeyEvent { key: rune::Key::Command('a'), mods: rune::Mods { cmd: true, ..Default::default() } });
        press(rt, rune::Key::Text(text.into()));
    }

    /// The window as `main` builds it, on a made-up scene and settings that are never saved.
    fn window(scene: fn(&mut App)) -> rune::Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt);
        rt
    }

    fn focused(rt: &rune::Runtime<App>, role: &str, name: &str) -> bool {
        rt.find_by_role(role, name).unwrap_or_else(|e| panic!("no {role} named {name}: {e:?}")).focused
    }

    #[test]
    fn the_arrows_move_between_the_settings_tabs() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_settings);
        assert!(rt.find_by_role("tablist", "Settings sections").is_ok(), "the tabs are a tab list");
        click(&mut rt, Tab::Accounts.key());
        assert!(focused(&rt, "tab", "Accounts"));

        // The tab the arrows land on shows, with no Return needed.
        press(&mut rt, rune::Key::Down);
        assert_eq!(rt.state.settings_tab, Tab::Queue);
        assert!(focused(&rt, "tab", "Queue"), "and focus goes with it");
        assert!(rt.find("refresh-every").is_some(), "the Queue pane is drawn");
        press(&mut rt, rune::Key::Down);
        assert_eq!(rt.state.settings_tab, Tab::Notifications);
        press(&mut rt, rune::Key::Up);
        assert_eq!(rt.state.settings_tab, Tab::Queue);

        // Home and End reach the ends, and the arrows wrap there.
        press(&mut rt, rune::Key::End);
        assert_eq!(rt.state.settings_tab, Tab::Experimental);
        press(&mut rt, rune::Key::Down);
        assert_eq!(rt.state.settings_tab, Tab::Accounts);
        press(&mut rt, rune::Key::Up);
        assert_eq!(rt.state.settings_tab, Tab::Experimental);
        press(&mut rt, rune::Key::Home);
        assert_eq!(rt.state.settings_tab, Tab::Accounts);

        // A click still picks one.
        click(&mut rt, Tab::Updates.key());
        assert_eq!(rt.state.settings_tab, Tab::Updates);
        assert!(rt.state.settings_open);
    }

    #[test]
    fn done_days_can_be_typed_and_stepped_and_stay_in_range() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_settings_queue);
        assert_eq!(prefs::get().done_days, 14);
        assert!(rt.find_by_role("spinbutton", "Days Done looks back").is_ok());
        click(&mut rt, "done-days");
        assert!(focused(&rt, "spinbutton", "Days Done looks back"));

        // The arrows step a day and the page keys ten.
        press(&mut rt, rune::Key::Up);
        assert_eq!(prefs::get().done_days, 15);
        press(&mut rt, rune::Key::Down);
        press(&mut rt, rune::Key::Down);
        assert_eq!(prefs::get().done_days, 13);
        press(&mut rt, rune::Key::PageUp);
        assert_eq!(prefs::get().done_days, 23);
        assert!(rt.state.settings_dirty, "the queue refreshes when the sheet closes");

        // Typing waits for Return.
        retype(&mut rt, "30");
        assert_eq!(prefs::get().done_days, 23);
        press(&mut rt, rune::Key::Enter);
        assert_eq!(prefs::get().done_days, 30);

        // What's typed outside the range settles on its nearest end.
        retype(&mut rt, "500");
        press(&mut rt, rune::Key::Enter);
        assert_eq!(prefs::get().done_days, 90);
        press(&mut rt, rune::Key::Up);
        assert_eq!(prefs::get().done_days, 90, "and the arrows stop there");
        retype(&mut rt, "0");
        press(&mut rt, rune::Key::Enter);
        assert_eq!(prefs::get().done_days, 1);
        press(&mut rt, rune::Key::Down);
        assert_eq!(prefs::get().done_days, 1);

        // Nothing typed, or no number, leaves the setting as it was.
        retype(&mut rt, "x");
        press(&mut rt, rune::Key::Enter);
        assert_eq!(prefs::get().done_days, 1);
        rt.key(rune::KeyEvent { key: rune::Key::Command('a'), mods: rune::Mods { cmd: true, ..Default::default() } });
        press(&mut rt, rune::Key::Backspace);
        press(&mut rt, rune::Key::Enter);
        assert_eq!(prefs::get().done_days, 1);

        // Leaving the field settles what was typed, as Return does.
        retype(&mut rt, "45");
        assert_eq!(prefs::get().done_days, 1);
        click(&mut rt, Tab::Queue.key());
        assert_eq!(prefs::get().done_days, 45);

        // The − and + buttons step it too, each big enough to hit and clear of the other.
        let button =
            |rt: &rune::Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).rect;
        let (less, more) = (button(&rt, "decrement"), button(&rt, "increment"));
        assert!(less[2] >= 22.0 && less[3] >= 22.0 && more[2] >= 22.0 && more[3] >= 22.0, "{less:?} {more:?}");
        assert!(less[0] + less[2] <= more[0], "side by side");
        let field = button(&rt, "done-days");
        assert!(more[0] + more[2] <= field[0] + field[2] && less[1] >= field[1] && less[1] + less[3] <= field[1] + field[3], "inside the field");
        click(&mut rt, "increment");
        assert_eq!(prefs::get().done_days, 46);
        click(&mut rt, "decrement");
        click(&mut rt, "decrement");
        assert_eq!(prefs::get().done_days, 44);

        // Escape drops a number half typed as it closes the sheet, and the field shows the
        // setting again when the sheet comes back.
        let shown = |rt: &rune::Runtime<App>| rt.find_by_role("spinbutton", "Days Done looks back").ok().and_then(|field| field.text);
        click(&mut rt, "done-days");
        retype(&mut rt, "7");
        assert_eq!(shown(&rt).as_deref(), Some("7"));
        press(&mut rt, rune::Key::Escape);
        assert!(!rt.state.settings_open);
        assert_eq!(prefs::get().done_days, 44);
        rt.update(|s, _| s.settings_open = true);
        frames(&mut rt);
        assert_eq!(shown(&rt).as_deref(), Some("44"));

        // The Close button takes focus from the field, which settles it first.
        click(&mut rt, "done-days");
        retype(&mut rt, "21");
        click(&mut rt, "close-settings");
        assert!(!rt.state.settings_open);
        assert_eq!(prefs::get().done_days, 21);
    }

    /// Ticks or unticks the checkbox named `label`, scrolling the pane to it first.
    fn tick(rt: &mut rune::Runtime<App>, label: &str) {
        for _ in 0..60 {
            let at = rt.find_by_role("checkbox", label).unwrap_or_else(|_| panic!("no checkbox {label}")).rect;
            let (top, bottom) = (at[1], at[1] + at[3]);
            if (210.0..=670.0).contains(&top) && bottom <= 670.0 {
                let (x, y) = (at[0] + 9.0, at[1] + at[3] / 2.0);
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                for _ in 0..12 {
                    rt.frame(1.0 / 60.0);
                }
                return;
            }
            rt.wheel(760.0, 440.0, if top < 210.0 { 60.0 } else { -60.0 });
            for _ in 0..12 {
                rt.frame(1.0 / 60.0);
            }
        }
        panic!("{label} never came into the pane");
    }

    #[test]
    fn a_field_that_edges_itself_takes_the_edge_the_sheets_other_fields_have() {
        for p in crate::ui::rex_themes::THEMES.iter().map(Pal::from_rex).chain([Pal::new(false), Pal::new(true)]) {
            let k = p.kit();
            let sheet = sheet_kit(&p, &k);
            assert_eq!(sheet.c.border_base, p.strong_line, "the line `edged` draws");
            assert_eq!(
                (sheet.c.bg_base, sheet.c.danger.border, sheet.c.border_focus),
                (k.c.bg_base, k.c.danger.border, k.c.border_focus),
                "and nothing else of the field changes"
            );
        }
    }

    #[test]
    fn a_ticked_box_is_the_accent_with_a_check_that_reads_on_it_in_every_theme() {
        for p in crate::ui::rex_themes::THEMES.iter().map(Pal::from_rex).chain([Pal::new(false), Pal::new(true)]) {
            let boxes = check_kit(&p, &p.kit()).metrics.checkbox.expect("its own colours");
            assert_eq!((boxes.fill, boxes.border), (p.accent, p.accent), "ticked is filled with the accent");
            assert_eq!(boxes.unchecked_border, Some(p.secondary), "and unticked is an empty box with an edge that shows");
            // The check is the better of the theme's two inks on its accent: never under the 3:1
            // a glyph needs, in any theme.
            assert!(contrast(boxes.mark, p.accent) >= 3.0, "{:?} on {:?}", boxes.mark, p.accent);
        }
        // In Mrow's own two themes it's the paper's colour, past the 4.5:1 of small text.
        for p in [Pal::new(false), Pal::new(true)] {
            assert_eq!(on_accent(&p), p.paper);
            assert!(contrast(p.paper, p.accent) >= 4.5, "{}", contrast(p.paper, p.accent));
        }
    }

    #[test]
    fn a_light_themes_scrim_is_its_own_ink_and_a_dark_ones_is_black() {
        for p in crate::ui::rex_themes::THEMES.iter().map(Pal::from_rex).chain([Pal::new(false), Pal::new(true)]) {
            let scrim = p.kit().c.scrim;
            assert_eq!(scrim, p.scrim());
            if p.dark {
                assert_eq!(scrim, theme::shade(0.25), "dark dims with black, as it did");
            } else {
                assert_eq!(scrim, p.text.alpha(0.3), "light dims with the theme's ink");
            }
        }
    }

    #[test]
    fn an_experiments_commands_are_in_the_menu_bar_as_soon_as_it_is_switched_on() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_settings_experimental);
        let in_menu = |id: &str| crate::ui::actions::menu_items().iter().any(|item| item.item_id() == id);
        // Each box saves its setting and then asks for the menu: what's built from the settings
        // then has the change in it, and the switch never waits on the settings it just wrote.
        for (label, id) in [
            ("Insights", "insights"),
            ("Snooze until a date", crate::ui::snooze_date::PICK),
            ("Find in a review", "find-next"),
            ("Find in job logs", "find-previous"),
        ] {
            assert!(!in_menu(id), "{id} is out of the menu bar while {label} is off");
            tick(&mut rt, label);
            assert!(in_menu(id), "{label} on puts {id} in it");
            tick(&mut rt, label);
            assert!(!in_menu(id), "and off takes it out");
        }
    }

    #[test]
    fn the_arrows_choose_among_the_theme_swatches() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_settings_appearance);
        let themes = theme::theme_options(true);
        assert!(rt.find_by_role("radiogroup", "Dark themes").is_ok(), "the swatches are a radio group");
        click(&mut rt, "theme-dark-mrow");
        assert_eq!(prefs::get().dark_theme, theme::MROW_THEME);
        let chosen = |rt: &rune::Runtime<App>, name: &str| rt.find_by_role_in("theme-grid-dark", "radio", name).is_ok_and(|swatch| swatch.focused);
        assert!(chosen(&rt, "Mrow"));

        press(&mut rt, rune::Key::Right);
        assert_eq!(prefs::get().dark_theme, themes[1].0);
        assert!(chosen(&rt, themes[1].1), "focus goes with the choice");
        press(&mut rt, rune::Key::Down);
        assert_eq!(prefs::get().dark_theme, themes[2].0);
        press(&mut rt, rune::Key::Left);
        press(&mut rt, rune::Key::Up);
        assert_eq!(prefs::get().dark_theme, theme::MROW_THEME);
        // The ends wrap.
        press(&mut rt, rune::Key::Left);
        assert_eq!(prefs::get().dark_theme, themes.last().unwrap().0);
        assert_eq!(prefs::get().light_theme, Prefs::default().light_theme, "the other appearance's theme stays");
    }
}
