//! What the card says before Mrow has a queue to show: for each forge, whether its command-line
//! tool is installed and signed in, and the next step. It stands where "Pick a review" would,
//! and goes the moment one account works (`data::first_run::rows`).

use rune::{El, ScrollSpec, Tx, col, icon, row, text};

use crate::app::App;
use crate::data::first_run::Setup;
use crate::data::forge::Forge;
use crate::data::paths;
use crate::ui::actions;
use crate::ui::components::{action_button, copy_button, rule};
use crate::ui::icons as I;
use crate::ui::settings;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{Pal, READING_WIDTH, SEMIBOLD, mono, serif, ui};

/// The column's padding each side, and its width: the measure a review's Overview reads at, on
/// the same left edge, so the first screen and the one after it line up.
const PAD: f32 = 32.0;
const WIDTH: f32 = READING_WIDTH + 2.0 * PAD;

pub fn card(s: &App, p: &Pal, rows: &[(Forge, Setup)]) -> El {
    let tools = |f: fn(&Forge) -> String| Forge::ALL.iter().map(f).collect::<Vec<_>>().join(" and ");
    let intro = format!(
        "Mrow reads your reviews through the command-line tools for {} ({}). Set one up and your queue shows here.",
        tools(|f| f.name().to_string()),
        tools(|f| f.cli().name.to_string()),
    );
    let privacy = format!("Your sign-ins stay in {}. Mrow never sees a token.", tools(|f| f.cli().name.to_string()));
    let mut body = col()
        .w_full()
        .max_w(WIDTH)
        .px(PAD)
        .pt(72.0)
        .pb(48.0)
        .gap(16.0)
        .child(text("Connect a forge to start reviewing").font(serif(27.0, SEMIBOLD).lines(1.15).tracking(-0.2)).color(p.text).wrap().role("heading"))
        .child(text(intro).font(serif(16.0, 400.0).lines(1.6)).color(p.text).wrap());
    for (forge, setup) in rows {
        body = body.child(rule(p)).child(account(s, p, *forge, setup));
    }
    let loading = s.store.is_loading;
    // The one button on the screen, with what it never touches on a line of its own under it.
    body = body.child(rule(p)).child(
        col()
            .gap(12.0)
            .pt(4.0)
            .child(
                row().child(
                    action_button(p, "check-again", Some(&I::REFRESH), if loading { "Checking…" } else { "Check Again" }, true, !loading)
                        .on_press(actions::refresh),
                ),
            )
            .child(text(privacy).font(ui(12.0, 400.0)).color(p.tertiary).wrap()),
    );
    col().key("first-run").w_full().h_full().items_center().scroll(ScrollSpec { stick_bottom: false }).child(body)
}

/// One forge: its name, where it stands in plain words, and the next step.
fn account(s: &App, p: &Pal, forge: Forge, setup: &Setup) -> El {
    let cli = forge.cli();
    let name = forge.name();
    let key = forge.raw();
    let said = |line: String| text(line).font(ui(13.0, 400.0)).color(p.secondary).wrap();
    let mut c = col().key(format!("first-run-{key}")).w_full().gap(8.0).child(text(name).font(ui(14.0, SEMIBOLD)).color(p.text).single_line());
    match setup {
        Setup::Off => {
            c = c.child(said(format!("{name} is switched off in Settings."))).child(open_accounts(p, key));
        }
        Setup::WrongPath => {
            c = c.child(said(format!("{} isn’t at the path Settings gives it.", cli.name))).child(open_accounts(p, key));
        }
        Setup::NotInstalled => {
            let install = paths::install(cli.name);
            c = c.child(said(format!("{} isn’t installed. {}", cli.name, install.how)));
            match install.command {
                Some(command) => c = c.child(command_line(s, p, format!("install-{key}"), command, format!("Copy the {name} install command"))),
                None => {
                    c = c
                        .child(command_line(s, p, format!("install-{key}"), install.page.to_string(), format!("Copy the link to {}’s install page", cli.name)))
                        .child(row().child(action_button(p, format!("install-page-{key}"), None, "Open Install Page", false, true).on_press(
                            move |_: &mut App, tx: &mut Tx| {
                                let _ = tx.open_url(install.page);
                            },
                        )));
                }
            }
        }
        Setup::SignedOut => {
            // The button's name is kept whole with the word before it, so a narrow card never
            // leaves "Again." alone on a last line.
            c = c
                .child(said(format!("{} is installed, but not signed in. Run this in a terminal, then\u{a0}Check\u{a0}Again.", cli.name)))
                .child(command_line(s, p, format!("sign-in-{key}"), cli.sign_in_command(), format!("Copy the {name} sign-in command")));
        }
        Setup::SignedIn { username, host } => {
            c = c.child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(icon(&I::CHECK, 12.0).color(p.tertiary))
                    .child(said(format!("Signed in as @{username} on {host}.")).shrink().min_w(0.0)),
            );
        }
    }
    c.pt(4.0).pb(4.0)
}

/// A command to copy, set in a well with its copy button.
fn command_line(s: &App, p: &Pal, key: String, command: String, label: String) -> El {
    let copy = copy_button(s, p, &key, command.clone(), "Copy").label(label);
    row()
        .key(format!("command-{key}"))
        .w_full()
        .gap(8.0)
        .center_y()
        .pl(12.0)
        .pr(4.0)
        .py(4.0)
        .radius(8.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .child(text(command).font(mono(12.0, 400.0)).color(p.text).selectable(true).selection_color(p.selection()).wrap().grow(1.0).shrink().min_w(0.0))
        .child(copy)
}

fn open_accounts(p: &Pal, key: &str) -> El {
    row().child(action_button(p, format!("open-accounts-{key}"), None, "Open Accounts Settings", false, true).on_press(|s: &mut App, tx: &mut Tx| {
        s.settings_tab = settings::Tab::Accounts;
        actions::show_settings(s, tx);
    }))
}

#[cfg(test)]
mod tests {
    use rune::{Key, KeyEvent, Runtime};

    use super::*;
    use crate::data::prefs::{self, Prefs};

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

    fn window(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt);
        rt
    }

    fn said(rt: &Runtime<App>, needle: &str) -> bool {
        rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains(needle)))
    }

    #[test]
    fn each_forge_says_where_it_stands_and_what_to_type() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_first_run);
        assert!(rt.find_by_role("heading", "Connect a forge to start reviewing").is_ok(), "the view has a heading");
        // Signed out: the command, with the host Settings names for GitLab and none for GitHub.
        assert!(said(&rt, "glab is installed, but not signed in"));
        assert!(said(&rt, "glab auth login --hostname git.fieldnotes.example"));
        assert!(said(&rt, "gh is installed, but not signed in"));
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("gh auth login")));
        assert!(said(&rt, "Mrow never sees a token"));
        assert!(!said(&rt, "Pick a"), "in place of the empty card");

        // One tool missing: the install step, not a sign-in.
        let rt = window(crate::scene_first_run_one);
        assert!(said(&rt, "gh isn’t installed."));
        assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some("gh auth login")));
        assert!(said(&rt, "glab auth login"));
        let command = if cfg!(target_os = "macos") { "brew install gh" } else { "https://github.com/cli/cli#installation" };
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some(command)), "the one line to copy: {command}");
    }

    #[test]
    fn a_forge_switched_off_says_so_and_opens_its_settings() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_first_run);
        rt.update(|_, _| prefs::update(|p| p.github_enabled = false));
        frames(&mut rt);
        assert!(said(&rt, "GitHub is switched off in Settings."));
        assert!(rt.find("first-run-gitlab").is_some() && rt.find("command-sign-in-gitlab").is_some());
        assert!(rt.find("command-sign-in-github").is_none(), "nothing to sign in to");
        rt.update(|s, _| s.settings_tab = crate::ui::settings::Tab::Queue);
        click(&mut rt, "open-accounts-github");
        assert!(rt.state.settings_open);
        assert_eq!(rt.state.settings_tab, crate::ui::settings::Tab::Accounts);
    }

    #[test]
    fn every_control_is_a_tab_stop_with_a_name() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_first_run_one);
        let mut stops: Vec<String> = Vec::new();
        for _ in 0..40 {
            rt.key(KeyEvent::from(Key::Tab));
            frames(&mut rt);
            if let Some(e) = rt.elements().into_iter().find(|e| e.focused) {
                let name = e.label.clone().unwrap_or_default();
                if stops.contains(&name) {
                    break;
                }
                stops.push(name);
            }
        }
        for wanted in ["Copy the GitLab sign-in command", "Copy the GitHub install command", "Check Again"] {
            assert!(
                stops.iter().any(|s| s == wanted || (wanted.contains("GitHub install") && s.starts_with("Copy the link"))),
                "{wanted} is reached by Tab: {stops:?}"
            );
        }
    }

    #[test]
    fn copying_puts_the_command_on_the_clipboard() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_first_run);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        click(&mut rt, "copy-sign-in-gitlab");
        assert_eq!(clipboard.text().map(|t| t.to_string()).as_deref(), Some("glab auth login --hostname git.fieldnotes.example"));
        click(&mut rt, "copy-sign-in-github");
        assert_eq!(clipboard.text().map(|t| t.to_string()).as_deref(), Some("gh auth login"));
    }

    /// There's no list to filter yet, but the palette still runs commands, Settings among them:
    /// the header's Search stays within reach.
    #[test]
    fn the_headers_search_still_opens_the_palette_with_no_account() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_first_run);
        assert!(rt.find("first-run").is_some());
        assert!(rt.find_by_role("button", "Search").is_ok_and(|search| !search.disabled), "Search is there to press");
        click(&mut rt, "search");
        assert!(rt.state.palette.open);
        let offered: Vec<String> = crate::ui::actions::listed(&rt.state).into_iter().map(|c| c.title).collect();
        assert!(offered.iter().any(|title| title.starts_with("Settings")), "Settings can be run from it: {offered:?}");
        assert!(!offered.iter().any(|title| title == "Filter the List"), "and what needs a list is left out: {offered:?}");
    }

    #[test]
    fn the_view_goes_as_soon_as_one_account_works() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_first_run);
        assert!(rt.find("first-run").is_some());
        // GitLab answers; GitHub still fails the way it did. That's the sidebar's business.
        rt.update(|s, _| {
            let gitlab = s.store.accounts.entry(crate::data::forge::Forge::Gitlab).or_default();
            gitlab.error = None;
            gitlab.me = Some(crate::data::models::Person::new("robin", "Robin"));
        });
        frames(&mut rt);
        assert!(rt.find("first-run").is_none());
        // A refresh that's still on its way (the first look) shows no view either.
        let mut rt = window(crate::scene_first_run);
        rt.update(|s, _| {
            s.store.accounts.clear();
            s.store.is_loading = true;
        });
        frames(&mut rt);
        assert!(rt.find("first-run").is_none());
    }
}
