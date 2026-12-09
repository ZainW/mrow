//! Favourite reviewers, and the one of them asked by default. They're kept per forge and host,
//! so a username on one never stands for someone on another.

use serde::{Deserialize, Serialize};

use super::models::{MergeRequest, Person};
use super::prefs;

/// The most people the picker lists.
const SHOWN: usize = 50;

/// One host's favourites, in the order they were starred.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Favourites {
    pub people: Vec<Person>,
    /// The username of the default reviewer, always one of `people`.
    default: Option<String>,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Where `item`'s favourites are kept: its forge and the host its page is on.
pub fn scope(item: &MergeRequest) -> String {
    let address = item.web_url.split_once("://").map_or(item.web_url.as_str(), |(_, rest)| rest);
    let host = address.split('/').next().unwrap_or_default();
    format!("{}:{}", item.forge.raw(), host.to_ascii_lowercase())
}

impl Favourites {
    pub fn has(&self, username: &str) -> bool {
        self.people.iter().any(|p| same(&p.username, username))
    }

    /// Stars or unstars someone. Unstarring the default leaves no default.
    pub fn toggle(&mut self, person: &Person) {
        if !self.has(&person.username) {
            self.people.push(person.clone());
            return;
        }
        self.people.retain(|p| !same(&p.username, &person.username));
        if self.default.as_deref().is_some_and(|d| same(d, &person.username)) {
            self.default = None;
        }
    }

    /// Makes a favourite the default reviewer; anyone else, or None, clears it.
    pub fn set_default(&mut self, username: Option<&str>) {
        self.default = username.and_then(|u| self.people.iter().find(|p| same(&p.username, u))).map(|p| p.username.clone());
    }

    pub fn default_person(&self) -> Option<&Person> {
        let default = self.default.as_deref()?;
        self.people.iter().find(|p| same(&p.username, default))
    }

    /// Who to offer to ask on `item`: the default reviewer, while nobody has been asked.
    pub fn default_for(&self, item: &MergeRequest) -> Option<&Person> {
        self.default_person().filter(|p| item.is_open() && item.reviewers.is_empty() && !same(&p.username, &item.author.username))
    }

    /// The picker's list: favourites first, then everyone else in `pool`, keeping those whose
    /// name or username has every word of `query` and who aren't `taken`. A favourite missing
    /// from a `complete` pool can't review in this project, so is left out.
    pub fn offer(&self, pool: &[Person], complete: bool, query: &str, taken: impl Fn(&Person) -> bool) -> Vec<Person> {
        let query = query.to_lowercase();
        let wanted = |p: &Person| {
            let hay = format!("{} {}", p.name.to_lowercase(), p.username.to_lowercase());
            !taken(p) && query.split_whitespace().all(|w| hay.contains(w))
        };
        let pinned = self.people.iter().filter_map(|f| pool.iter().find(|p| same(&p.username, &f.username)).or((!complete).then_some(f)));
        let rest = pool.iter().filter(|p| !self.has(&p.username));
        pinned.chain(rest).filter(|p| wanted(p)).take(SHOWN).cloned().collect()
    }
}

/// The favourites for `item`'s host, as saved.
pub fn of(item: &MergeRequest) -> Favourites {
    prefs::read(|p| p.favourite_reviewers.get(&scope(item)).cloned().unwrap_or_default())
}

/// Stars or unstars `person` on `item`'s host, and saves it.
pub fn toggle(item: &MergeRequest, person: &Person) {
    let scope = scope(item);
    prefs::update(|p| {
        let favourites = p.favourite_reviewers.entry(scope.clone()).or_default();
        favourites.toggle(person);
        if favourites.people.is_empty() {
            p.favourite_reviewers.remove(&scope);
        }
    });
}
