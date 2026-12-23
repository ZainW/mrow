use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::forge::Forge;
use super::models::{Date, MergeRequest, ReviewState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Mine,
    CameBack,
    Waiting,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedBack {
    pub forge: Forge,
    pub at: Date,
    pub review: Option<i64>,
}

impl MovedBack {
    pub fn new(item: &MergeRequest, now: Date) -> MovedBack {
        MovedBack { forge: item.forge, at: now, review: item.my_review_at.map(|d| d.timestamp()) }
    }

    fn holds_for(&self, item: &MergeRequest) -> bool {
        self.review == item.my_review_at.map(|d| d.timestamp())
    }
}

impl Turn {
    pub fn of(item: &MergeRequest, moved: Option<&MovedBack>) -> Turn {
        match item.my_state {
            s if s.needs_review() => Turn::Mine,
            ReviewState::RequestedChanges if item.pushed_since_review.is_some() || moved.is_some_and(|m| m.holds_for(item)) => Turn::CameBack,
            ReviewState::RequestedChanges => Turn::Waiting,
            _ => Turn::Done,
        }
    }

    pub fn to_review(self) -> bool {
        matches!(self, Turn::Mine | Turn::CameBack)
    }
}

pub fn came_back(item: &MergeRequest, moved: Option<&MovedBack>) -> Option<(Date, bool)> {
    match Turn::of(item, moved) {
        Turn::CameBack => match item.pushed_since_review {
            Some(at) => Some((at, false)),
            None => moved.map(|m| (m.at, true)),
        },
        _ => None,
    }
}

pub fn prune(moved: &mut BTreeMap<String, MovedBack>, open: &[&MergeRequest], loaded: &[Forge]) {
    moved.retain(|id, m| !loaded.contains(&m.forge) || open.iter().any(|o| o.id == *id && m.holds_for(o)));
}
