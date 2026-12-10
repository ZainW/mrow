//! Favourite reviewers, and the one of them asked by default. They're kept per forge and host,
//! so a username on one never stands for someone on another.

use serde::{Deserialize, Serialize};

use super::models::{MergeRequest, Person, Reviewer, ReviewerKind};
use super::prefs;
use super::store::PEOPLE_PAGE;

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

/// Where `item`'s favourites are kept: its forge and the host calls about it go to. The CLI's
/// default host is the blank scope, so typing it out in Settings doesn't lose the stars.
pub fn scope(item: &MergeRequest) -> String {
    let host = item.cli().host();
    let host = if host.eq_ignore_ascii_case(item.forge.default_host()) { String::new() } else { host };
    format!("{}:{host}", item.forge.raw())
}

/// Whether anyone could be asked on `item`: it's open with nobody asked.
pub fn could_ask(item: &MergeRequest) -> bool {
    item.is_open() && item.reviewers.is_empty()
}

/// Whether an answer to a blank search holds everyone who can review in the project.
pub fn complete(pool: &[Person]) -> bool {
    pool.len() < PEOPLE_PAGE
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

    /// Takes on another list's people, keeping this list's default where it has one.
    pub fn merge(&mut self, other: Favourites) {
        for person in other.people {
            if !self.has(&person.username) {
                self.people.push(person);
            }
        }
        if self.default.is_none() {
            self.default = other.default.filter(|d| self.people.iter().any(|p| same(&p.username, d)));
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

    /// Whether to show a star beside someone already asked, and whether it's filled. None for a
    /// team, which is never a favourite, and for what may be one.
    pub fn star(&self, reviewer: &Reviewer) -> Option<bool> {
        (reviewer.kind == ReviewerKind::Person).then(|| self.has(&reviewer.person.username))
    }

    /// The default reviewer, if `item` is one to ask them on: open, with nobody asked, and not
    /// theirs. Whether they can review in its project is `default_for`'s question.
    pub fn wanted_for(&self, item: &MergeRequest) -> Option<&Person> {
        self.default_person().filter(|p| could_ask(item) && !same(&p.username, &item.author.username))
    }

    /// Who to offer to ask on `item`: the default reviewer, once they turn up by username among
    /// the people who can review in its project, in `listed` (the first page of them) or in
    /// `searched` (a search for that username). Favourites are per host, so the default needn't
    /// be in every project there.
    pub fn default_for(&self, item: &MergeRequest, listed: Option<&[Person]>, searched: Option<&[Person]>) -> Option<Person> {
        let default = self.wanted_for(item)?;
        listed.into_iter().chain(searched).flatten().find(|p| same(&p.username, &default.username)).cloned()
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

/// Makes a favourite of `scope`'s host its default reviewer, or None for nobody, and saves it.
pub fn set_default(scope: &str, username: Option<&str>) {
    prefs::update(|p| {
        if let Some(favourites) = p.favourite_reviewers.get_mut(scope) {
            favourites.set_default(username);
        }
    });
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
