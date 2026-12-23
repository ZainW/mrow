use serde::{Deserialize, Serialize};

use super::models::{MergeRequest, Person, Reviewer, ReviewerKind};
use super::prefs;
use super::store::PEOPLE_PAGE;

const SHOWN: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Favourites {
    pub people: Vec<Person>,
    default: Option<String>,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

pub fn scope(item: &MergeRequest) -> String {
    let host = item.cli().host();
    let host = if host.eq_ignore_ascii_case(item.forge.default_host()) { String::new() } else { host };
    format!("{}:{host}", item.forge.raw())
}

pub fn could_ask(item: &MergeRequest) -> bool {
    item.is_open() && item.reviewers.is_empty()
}

pub fn complete(pool: &[Person]) -> bool {
    pool.len() < PEOPLE_PAGE
}

impl Favourites {
    pub fn has(&self, username: &str) -> bool {
        self.people.iter().any(|p| same(&p.username, username))
    }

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

    pub fn set_default(&mut self, username: Option<&str>) {
        self.default = username.and_then(|u| self.people.iter().find(|p| same(&p.username, u))).map(|p| p.username.clone());
    }

    pub fn default_person(&self) -> Option<&Person> {
        let default = self.default.as_deref()?;
        self.people.iter().find(|p| same(&p.username, default))
    }

    pub fn star(&self, reviewer: &Reviewer) -> Option<bool> {
        (reviewer.kind == ReviewerKind::Person).then(|| self.has(&reviewer.person.username))
    }

    pub fn wanted_for(&self, item: &MergeRequest) -> Option<&Person> {
        self.default_person().filter(|p| could_ask(item) && !same(&p.username, &item.author.username))
    }

    pub fn default_for(&self, item: &MergeRequest, listed: Option<&[Person]>, searched: Option<&[Person]>) -> Option<Person> {
        let default = self.wanted_for(item)?;
        listed.into_iter().chain(searched).flatten().find(|p| same(&p.username, &default.username)).cloned()
    }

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

pub fn of(item: &MergeRequest) -> Favourites {
    prefs::read(|p| p.favourite_reviewers.get(&scope(item)).cloned().unwrap_or_default())
}

pub fn set_default(scope: &str, username: Option<&str>) {
    prefs::update(|p| {
        if let Some(favourites) = p.favourite_reviewers.get_mut(scope) {
            favourites.set_default(username);
        }
    });
}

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
