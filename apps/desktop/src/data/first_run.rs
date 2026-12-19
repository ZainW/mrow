//! Where each forge stands before Mrow has a queue to show: whether its command-line tool is
//! there, and whether it's signed in. Read from what the store already knows (what the last
//! fetch said), so nothing here runs a tool.

use super::forge::Forge;
use super::store::{Account, Store};

/// One forge's setup, as far as a person can act on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Setup {
    /// Switched off in Settings.
    Off,
    /// The tool isn't installed.
    NotInstalled,
    /// Settings gives the tool a path with nothing at it.
    WrongPath,
    /// The tool runs but has no sign-in it can use.
    SignedOut,
    SignedIn {
        username: String,
        /// The host it's signed in on.
        host: String,
    },
}

/// What a forge's last answer says about it. None while it hasn't answered, and for a failure
/// that isn't about setup (the network, a limit): those are the queue's own business.
pub fn setup_of(forge: Forge, enabled: bool, account: Option<&Account>) -> Option<Setup> {
    if !enabled {
        return Some(Setup::Off);
    }
    let account = account?;
    if let Some(me) = &account.me {
        let host = if account.setting.is_empty() { forge.default_host().to_string() } else { account.setting.clone() };
        return Some(Setup::SignedIn { username: me.username.clone(), host });
    }
    let error = account.error.as_deref()?;
    let cli = forge.cli();
    if cli.is_missing(error) {
        Some(Setup::NotInstalled)
    } else if cli.is_off_path(error) {
        Some(Setup::WrongPath)
    } else if cli.is_signed_out(error) {
        Some(Setup::SignedOut)
    } else {
        None
    }
}

/// Every forge's setup, when it's the first-run view's to show: nothing is working yet, and
/// each forge that's on is missing its tool or its sign-in. None once an account works, and
/// while one hasn't answered or failed some other way.
pub fn rows(store: &Store) -> Option<Vec<(Forge, Setup)>> {
    let enabled = store.forges();
    let rows: Vec<(Forge, Setup)> =
        Forge::ALL.iter().map(|f| setup_of(*f, enabled.contains(f), store.accounts.get(f)).map(|setup| (*f, setup))).collect::<Option<_>>()?;
    rows.iter().all(|(_, setup)| !matches!(setup, Setup::SignedIn { .. })).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::cli::Cli;
    use crate::data::models::Person;

    fn failed(error: &str) -> Account {
        Account { error: Some(error.to_string()), ..Account::default() }
    }

    #[test]
    fn a_missing_tool_and_a_signed_out_one_are_told_apart_by_what_the_fetch_said() {
        // What `Cli::executable` says when it finds nothing, and when Settings points nowhere.
        let missing = "Couldn’t find gh. Install it (brew install gh) or set its path in Settings.";
        assert_eq!(setup_of(Forge::Github, true, Some(&failed(missing))), Some(Setup::NotInstalled));
        let wrong_path = "glab isn’t at /opt/nowhere/glab. Fix the path in Settings.";
        assert_eq!(setup_of(Forge::Gitlab, true, Some(&failed(wrong_path))), Some(Setup::WrongPath));
        // The CLI answered, saying it has no token: what `gh` prints with none, through `tidy`.
        let signed_out =
            Cli::gh().tidy("To get started with GitHub CLI, please run:  gh auth login\nAlternatively, populate the GH_TOKEN environment variable.", 4);
        assert_eq!(setup_of(Forge::Github, true, Some(&failed(&signed_out))), Some(Setup::SignedOut));
        // One tool's words aren't the other's.
        assert_eq!(setup_of(Forge::Gitlab, true, Some(&failed(&signed_out))), None);
    }

    #[test]
    fn a_failure_that_isnt_about_setup_is_left_to_the_queue() {
        for said in [
            "gh didn't answer within a minute, so Mrow stopped it.",
            "GitHub asked Mrow to slow down. Try again in a few minutes.",
            "dial tcp: lookup api.github.com: no such host",
        ] {
            assert_eq!(setup_of(Forge::Github, true, Some(&failed(said))), None, "{said}");
        }
        assert_eq!(setup_of(Forge::Github, true, None), None, "not asked yet");
    }

    #[test]
    fn a_forge_that_works_names_who_and_where() {
        let account = Account { me: Some(Person::new("robin", "Robin")), setting: "git.example.com".into(), ..Account::default() };
        assert_eq!(setup_of(Forge::Gitlab, true, Some(&account)), Some(Setup::SignedIn { username: "robin".into(), host: "git.example.com".into() }));
        let account = Account { me: Some(Person::new("robin", "Robin")), ..Account::default() };
        assert_eq!(setup_of(Forge::Gitlab, true, Some(&account)), Some(Setup::SignedIn { username: "robin".into(), host: "gitlab.com".into() }));
        assert_eq!(setup_of(Forge::Gitlab, false, Some(&account)), Some(Setup::Off), "off wins");
    }
}
