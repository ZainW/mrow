//! The settings sheet: tabs for accounts, the queue, notifications, Ask, the appearance, updates and
//! experiments. Changes apply as they're made;
//! the queue refreshes when the sheet closes if an account changed.

use rune::{El, PopupMenu, ScrollSpec, Transition, Tx, col, el, icon, row, text};
use rune_kit::{Checkbox, Kit, SegmentedControl, TextInput};

use crate::app::App;
use crate::data::diff::DiffMode;
use crate::data::forge::Forge;
use crate::data::inbox::{self, Kind, Level};
use crate::data::prefs::{self, Appearance, Prefs};
use crate::data::reviewers::{self, Favourites};
use crate::data::update::{self, Phase};
use crate::ui::actions;
use crate::ui::components::{Chrome, ChromeButton, action_button};
use crate::ui::icons as I;
use crate::ui::motion::PRESENCE;
use crate::ui::theme::{self, Pal, SEMIBOLD, mono, serif, ui};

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

/// The scrim and the sheet, as layers over the window.
pub fn sheet(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    let prefs = prefs::get();
    // A tab that's no longer offered (its experiment was switched off) shows the first one.
    let tab = if s.settings_tab.offered(&prefs) { s.settings_tab } else { Tab::default() };
    let mut nav = col().key("settings-nav").w_full().gap(2.0);
    for t in Tab::ALL.into_iter().filter(|t| t.offered(&prefs)) {
        nav = nav.child(nav_item(p, t, t == tab));
    }
    let sidebar = col()
        .w(SIDEBAR_WIDTH)
        .h_full()
        .fill(p.chrome)
        .px(12.0)
        .py(20.0)
        .gap(16.0)
        .child(text("Settings").font(serif(20.0, SEMIBOLD)).color(p.text).px(8.0))
        .child(nav);
    let (title, groups) = match tab {
        Tab::Accounts => ("Accounts", Forge::ALL.iter().map(|f| account(s, p, k, &prefs, *f)).collect()),
        Tab::Queue => ("Queue", queue(p, k, &prefs)),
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
        .scroll(ScrollSpec { stick_bottom: false });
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
    let body = row()
        .key("settings")
        .role("dialog")
        .label("Settings")
        .w(720.0)
        .h(560.0)
        // Shrinks to fit the window; the pane scrolls inside.
        .shrink()
        .min_h(0.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(12.0, 40.0, crate::ui::theme::shade(if p.dark { 0.5 } else { 0.18 }))
        .child(sidebar)
        .child(el().w(1.0).h_full().fill(p.line))
        .child(pane)
        .child(el().absolute(0.0, 0.0).w_full().h_full().radius(12.0).border(1.0, p.line).inert().a11y_hidden())
        .modal_tx(true, close);
    vec![
        el().key("settings-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(theme::shade(0.25))
            .a11y_hidden()
            .transition(Transition::opacity().springs(PRESENCE)),
        col()
            .key("settings-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(16.0)
            .center()
            .transition(Transition::scale(0.96).springs(PRESENCE))
            .child(body),
    ]
}

fn nav_item(p: &Pal, tab: Tab, active: bool) -> El {
    let tint = if active { p.text } else { p.secondary };
    let item = row()
        .key(tab.key())
        .role("button")
        .label(tab.name())
        .checked(active)
        .w_full()
        .h(28.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(6.0)
        .child(icon(tab.icon(), 14.0).color(tint))
        .child(text(tab.name()).font(ui(13.0, 500.0)).color(tint).single_line());
    if active {
        item.fill(p.selected)
    } else {
        item.hover(p.hover).on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.settings_tab = tab;
        })
    }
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

/// A checkbox that spans the row, its help under the label.
fn check(p: &Pal, k: &Kit, label: &str, help: Option<&str>, on: bool, f: impl Fn(&mut Prefs) + 'static, dirties: bool) -> El {
    let c = Checkbox::new(on)
        .label(label.to_string())
        .on_toggle(move |s: &mut App| {
            prefs::update(&f);
            if dirties {
                s.settings_dirty = true;
            }
        })
        .build(k);
    let mut out = col().w_full().gap(2.0).child(c);
    if let Some(help) = help {
        out = out.child(text(help.to_string()).font(ui(12.0, 400.0)).color(p.secondary.mix(p.text, 0.08)).wrap().pl(26.0));
    }
    out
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
        rows.push(line(p, "Signed in as", None, text(signed).font(ui(13.0, 400.0)).color(if failed { p.red } else { p.secondary }).wrap().max_lines(2)));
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

fn field(p: &Pal, k: &Kit, forge: Forge, host: bool, edit: &rune::TextEdit, placeholder: String) -> El {
    let input = TextInput::new(edit)
        .plain()
        .width(None)
        .height(28.0)
        .text_style(mono(12.0, 400.0))
        .placeholder(placeholder)
        .label(if host { format!("{} host", forge.name()) } else { format!("{} path", forge.cli().name) })
        .on_edit(move |s: &mut App| match (forge, host) {
            (Forge::Gitlab, true) => &mut s.settings.hostname,
            (Forge::Gitlab, false) => &mut s.settings.glab_path,
            (Forge::Github, true) => &mut s.settings.github_host,
            (Forge::Github, false) => &mut s.settings.gh_path,
        })
        .on_change(move |s: &mut App, _: &mut Tx| {
            let value = match (forge, host) {
                (Forge::Gitlab, true) => s.settings.hostname.text.clone(),
                (Forge::Gitlab, false) => s.settings.glab_path.text.clone(),
                (Forge::Github, true) => s.settings.github_host.text.clone(),
                (Forge::Github, false) => s.settings.gh_path.text.clone(),
            };
            prefs::update(|p| match (forge, host) {
                (Forge::Gitlab, true) => p.hostname = value,
                (Forge::Gitlab, false) => p.glab_path = value,
                (Forge::Github, true) => p.github_host = value,
                (Forge::Github, false) => p.gh_path = value,
            });
            s.settings_dirty = true;
        })
        .build(k);
    row().grow(1.0).h(28.0).px(9.0).radius(7.0).fill(p.hover).center_y().child(input.grow(1.0))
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
    row()
        .key(key.into())
        .role("button")
        .label(label)
        .h(26.0)
        .pl(10.0)
        .pr(8.0)
        .gap(6.0)
        .center_y()
        .radius(6.0)
        .fill(p.paper)
        .border(1.0, p.strong_line)
        .hover(p.hover)
        .press(p.selected)
        // In the Tab order on every system, without taking focus from a click.
        .focusable(true)
        .keyboard_focus_only()
        .tab_always(true)
        .press_on_return()
        // Opaque: at 60% the ring lands at 2.3:1 on paper, under the 3:1 a focus ring needs.
        .focus_ring(2.0, 1.0, p.accent)
        .child(text(title).font(ui(13.0, 400.0)).color(p.text).single_line())
        .child(icon(&I::CHEVRON_UP_DOWN, 10.0).color(p.secondary))
}

const REFRESH: &[(&str, &str)] = &[("0", "Never"), ("1", "Minute"), ("5", "5 minutes"), ("15", "15 minutes"), ("30", "30 minutes")];
const SORT: &[(&str, &str)] = &[("newest", "Newest request first"), ("oldest", "Waiting longest first")];

fn queue(p: &Pal, k: &Kit, prefs: &Prefs) -> Vec<El> {
    let days = prefs.done_days;
    let stepper = row()
        .gap(8.0)
        .center_y()
        .child(text(format!("{days} days")).font(ui(13.0, 400.0).features("'tnum' 1")).color(p.text))
        .child(step(p, "done-less", "−", days > 1, -1))
        .child(step(p, "done-more", "+", days < 90, 1));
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
        "Star someone in a request's reviewer picker, then choose them here."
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
                "It works in a checkout of the request's branch, signed out of gh and glab. It commits only when you ask, and leaves pushing to you. Claude, Cursor and pi can; opencode only reads. Turning this off starts those chats afresh.",
            ),
            prefs.ask_can_edit,
            |p| p.ask_can_edit = !p.ask_can_edit,
            false,
        )],
    )]
}

fn step(p: &Pal, key: &'static str, label: &'static str, enabled: bool, by: i64) -> El {
    let b = el()
        .key(key)
        .role("button")
        .label(if by < 0 { "Fewer days" } else { "More days" })
        .size(22.0, 22.0)
        .radius(6.0)
        .center()
        .fill(p.paper)
        .border(1.0, p.strong_line)
        .child(text(label).font(ui(13.0, 500.0)).color(if enabled { p.text } else { p.tertiary }));
    if !enabled {
        return b.disabled(true);
    }
    b.hover(p.hover).on_press(move |s: &mut App| {
        prefs::update(|p| p.done_days = (p.done_days + by).clamp(1, 90));
        s.settings_dirty = true;
    })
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

fn theme_group(p: &Pal, prefs: &Prefs, dark: bool, in_use: bool) -> El {
    let chosen = if dark { &prefs.dark_theme } else { &prefs.light_theme };
    let options = theme::theme_options(dark);
    let chosen = if options.iter().any(|(id, _)| id == chosen) { chosen.as_str() } else { theme::MROW_THEME };
    let mut grid = col().w_full();
    let mut cards = row().w_full().flex_wrap().gaps(8.0, 8.0);
    for (id, name) in options {
        cards = cards.child(swatch(p, dark, id, name, id == chosen));
    }
    grid = grid.child(cards);
    let mut head = row().w_full().gap(8.0).center_y().child(text(if dark { "Dark themes" } else { "Light themes" }).font(ui(13.0, SEMIBOLD)).color(p.text));
    if in_use {
        head = head.child(text("In use").font(ui(12.0, 400.0)).color(p.tertiary));
    }
    col().key(if dark { "themes-dark" } else { "themes-light" }).w_full().gap(ROW_GAP).child(head).child(grid)
}

/// One theme, drawn in its own colours: the window, a card on it, text bars and the accent
/// with the status colours. Selecting it rings it in the current accent.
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
    let mut label = row()
        .w_full()
        .gap(4.0)
        .center_y()
        .px(2.0)
        .child(text(name).font(ui(12.0, 400.0)).color(if selected { p.text } else { p.secondary }).truncate().shrink().min_w(0.0).help(name));
    if selected {
        label = label.child(el().grow(1.0)).child(icon(&I::SMALL_CHECK, 12.0).color(p.accent));
    }
    let card = col()
        .key(format!("theme-{}-{id}", if dark { "dark" } else { "light" }))
        .role("button")
        .label(name)
        .checked(selected)
        .w(SWATCH_WIDTH + 8.0)
        .padding(4.0)
        .gap(6.0)
        .radius(12.0)
        .child(preview)
        .child(label);
    let card = if selected { card.outline(2.0, 0.0, p.accent) } else { card.hover(p.hover) };
    // A selected card still answers a click: with the other appearance forced, it switches to this one.
    card.on_press(move |_: &mut App, tx: &mut Tx| {
        tx.instant();
        pick_theme(dark, id)
    })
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
                "Hide tests, stories and generated files",
                Some("Adds chips to a review\u{2019}s Changes tab that hide those files from its list and its diffs."),
                prefs.experimental_quick_filter,
                |p| p.experimental_quick_filter = !p.experimental_quick_filter,
                false,
            ),
            check(
                p,
                k,
                "Guided review",
                Some("Review changed files first, follow the author’s reading order and compare checkpoints in Changes. Local comparisons use your clone."),
                prefs.experimental_guided_review,
                |p| p.experimental_guided_review = !p.experimental_guided_review,
                false,
            ),
            check(
                p,
                k,
                "Shape",
                Some("Explore files, imports and exports in a fourth tab using the request’s diff."),
                prefs.experimental_shape,
                |p| p.experimental_shape = !p.experimental_shape,
                false,
            ),
            check(
                p,
                k,
                "Snooze until a date",
                Some("Adds Pick a Date… to the snooze menus: a calendar to pick the morning a request comes back."),
                prefs.experimental_snooze_date,
                |p| p.experimental_snooze_date = !p.experimental_snooze_date,
                false,
            ),
            check(
                p,
                k,
                "Search in job logs",
                Some("Adds a search to a job’s open log that marks each match and steps between them."),
                prefs.experimental_log_search,
                |p| p.experimental_log_search = !p.experimental_log_search,
                false,
            ),
            check(
                p,
                k,
                "Custom shortcuts",
                Some("Choose your own keys for commands in a Shortcuts tab here. Off, every command answers to its own keys again."),
                prefs.experimental_shortcuts,
                |p| {
                    p.experimental_shortcuts = !p.experimental_shortcuts;
                    crate::platform::rebuild_menu();
                },
                false,
            ),
            check(
                p,
                k,
                "Insights",
                Some(
                    "Adds an Insights command that charts how long reviews have waited, who is waiting and where your own stand, from the queue already loaded.",
                ),
                prefs.experimental_insights,
                |p| p.experimental_insights = !p.experimental_insights,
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
        version = version.child(text(status.clone()).font(ui(13.0, 400.0)).color(tint).truncate().shrink().min_w(0.0).help(status));
    }
    let button = if u.ready().is_some() {
        action_button(p, "restart-update", None, "Restart to Update", true, true).on_press(actions::restart_to_update)
    } else {
        action_button(p, "check-updates", None, "Check Now", false, update::ENABLED && !u.busy()).on_press(actions::check_for_updates)
    };
    let notes = ChromeButton::new("release-notes", "Release Notes").style(Chrome::Text).build(p).on_press(actions::release_notes);
    let mut more = row().w_full().gap(16.0).center_y();
    if update::ENABLED {
        more = more.child(check(p, k, "Download updates automatically", None, prefs.auto_update, |p| p.auto_update = !p.auto_update, false));
    }
    let rows = vec![line(p, "Version", None, row().grow(1.0).gap(8.0).center_y().child(version).child(button)), more.child(notes)];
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
}
