use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Timelike, Weekday};
use serde::{Deserialize, Serialize};

use super::forge::Forge;
use super::inbox::Event;
use super::models::{Date, MergeRequest, PipelineStatus, ReviewState};

pub const MORNING_HOUR: u32 = 9;
const NIGHT_ENDS_HOUR: u32 = 5;
const GONE_DAYS: i64 = 2;
const SAME_ASK_SECONDS: i64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "until", content = "at")]
pub enum Hold {
    Time(Date),
    Change,
    Mute,
}

impl Hold {
    pub fn muted(self) -> bool {
        self == Hold::Mute
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Mark {
    pub asked: Option<i64>,
    pub comments: i64,
    pub size: (i64, i64, i64),
    pub approved_by: BTreeSet<String>,
    pub reviews: BTreeMap<String, ReviewState>,
    pub failed: bool,
    pub threads: Option<i64>,
}

impl Mark {
    pub fn of(item: &MergeRequest) -> Mark {
        Mark {
            asked: (!item.requested_at_is_guess).then(|| item.requested_at.timestamp()),
            comments: item.comment_count,
            size: (item.additions, item.deletions, item.file_count),
            approved_by: item.approved_by.iter().cloned().collect(),
            reviews: item.reviewers.iter().map(|r| (r.person.username.clone(), r.state)).collect(),
            failed: item.pipeline == Some(PipelineStatus::Failed),
            threads: item.unresolved_threads,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snooze {
    pub forge: Forge,
    pub hold: Hold,
    pub since: Date,
    pub mine: bool,
    pub mark: Mark,
    #[serde(default)]
    pub missing_since: Option<Date>,
}

impl Snooze {
    pub fn new(item: &MergeRequest, hold: Hold, mine: bool, now: Date) -> Snooze {
        Snooze { forge: item.forge, hold, since: now, mine, mark: Mark::of(item), missing_since: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    Time,
    Changed,
}

pub fn morning_after<Tz: TimeZone>(now: &DateTime<Tz>) -> Date {
    let mut day = now.date_naive();
    if now.hour() >= NIGHT_ENDS_HOUR {
        day = day.succ_opt().unwrap_or(day);
    }
    while matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
        day = day.succ_opt().unwrap_or(day);
    }
    morning_on(day, &now.timezone()).unwrap_or_else(|| now.to_utc() + Duration::days(1))
}

pub fn morning_on<Tz: TimeZone>(day: NaiveDate, zone: &Tz) -> Option<Date> {
    let at = day.and_time(NaiveTime::from_hms_opt(MORNING_HOUR, 0, 0).expect("a time"));
    let local = zone.from_local_datetime(&at).earliest().or_else(|| zone.from_local_datetime(&(at + Duration::hours(1))).earliest());
    local.map(|t| t.to_utc())
}

pub fn first_day<Tz: TimeZone>(now: &DateTime<Tz>) -> NaiveDate {
    let today = now.date_naive();
    if until_day(today, now).is_some() { today } else { today.succ_opt().unwrap_or(today) }
}

pub fn until_day<Tz: TimeZone>(day: NaiveDate, now: &DateTime<Tz>) -> Option<Hold> {
    morning_on(day, &now.timezone()).filter(|at| *at > now.to_utc()).map(Hold::Time)
}

pub fn morning_word<Tz: TimeZone>(now: &DateTime<Tz>) -> &'static str {
    let at = morning_after(now).with_timezone(&now.timezone());
    let days = (at.date_naive() - now.date_naive()).num_days();
    if days > 1 { "Monday" } else { "Tomorrow" }
}

pub fn back_label<Tz: TimeZone>(hold: Hold, now: &DateTime<Tz>) -> String {
    match hold {
        Hold::Mute => "Muted".into(),
        Hold::Change => "Back when it changes".into(),
        Hold::Time(at) => match day(at, now) {
            Day::Today => format!("Back at {}", until(at, now)),
            Day::Date(_) => format!("Back on {}", until(at, now)),
            _ => format!("Back {}", until(at, now)),
        },
    }
}

pub fn until<Tz: TimeZone>(at: Date, now: &DateTime<Tz>) -> String {
    let local = at.with_timezone(&now.timezone());
    let time = format!("{}:{:02}", local.hour(), local.minute());
    match day(at, now) {
        Day::Today => time,
        Day::Tomorrow => format!("tomorrow at {time}"),
        Day::Weekday(name) | Day::Date(name) => format!("{name} at {time}"),
    }
}

const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

enum Day {
    Today,
    Tomorrow,
    Weekday(String),
    Date(String),
}

fn day<Tz: TimeZone>(at: Date, now: &DateTime<Tz>) -> Day {
    let local = at.with_timezone(&now.timezone());
    match (local.date_naive() - now.date_naive()).num_days() {
        ..=0 => Day::Today,
        1 => Day::Tomorrow,
        2..=6 => Day::Weekday(WEEKDAYS[local.weekday().num_days_from_monday() as usize].into()),
        _ if local.year() == now.year() => Day::Date(format!("{} {}", MONTHS[local.month0() as usize], local.day())),
        _ => Day::Date(format!("{} {}, {}", MONTHS[local.month0() as usize], local.day(), local.year())),
    }
}

pub fn changed(snooze: &Snooze, item: &MergeRequest) -> bool {
    let was = &snooze.mark;
    let now = Mark::of(item);
    if now.comments > was.comments {
        return true;
    }
    if snooze.mine {
        let said = |state: &ReviewState| matches!(state, ReviewState::Reviewed | ReviewState::RequestedChanges | ReviewState::Approved);
        let reviewed = now.reviews.iter().any(|(who, state)| said(state) && was.reviews.get(who) != Some(state));
        let more_threads = matches!((was.threads, now.threads), (Some(a), Some(b)) if b > a);
        reviewed || !now.approved_by.is_subset(&was.approved_by) || (now.failed && !was.failed) || more_threads
    } else {
        let size_known = |mark: &Mark| mark.size != (0, 0, 0);
        let pushed = size_known(was) && size_known(&now) && now.size != was.size;
        asked_again(was, &now) || pushed
    }
}

fn asked_again(was: &Mark, now: &Mark) -> bool {
    matches!((was.asked, now.asked), (Some(a), Some(b)) if b > a + SAME_ASK_SECONDS) || (was.asked.is_none() && now.asked.is_some())
}

pub fn wakes(snooze: &Snooze, item: Option<&MergeRequest>, now: Date) -> Option<Wake> {
    match snooze.hold {
        Hold::Mute => None,
        Hold::Time(at) if now >= at => Some(Wake::Time),
        Hold::Time(_) => item.filter(|m| !snooze.mine && asked_again(&snooze.mark, &Mark::of(m))).map(|_| Wake::Changed),
        Hold::Change => item.filter(|m| changed(snooze, m)).map(|_| Wake::Changed),
    }
}

pub fn wake<'a>(holds: &mut BTreeMap<String, Snooze>, item: impl Fn(&str) -> Option<&'a MergeRequest>, now: Date) -> Vec<(String, Wake)> {
    let woken: Vec<(String, Wake)> = holds.iter().filter_map(|(id, s)| wakes(s, item(id), now).map(|w| (id.clone(), w))).collect();
    for (id, _) in &woken {
        holds.remove(id);
    }
    woken
}

pub fn next_wake(holds: &BTreeMap<String, Snooze>) -> Option<Date> {
    holds
        .values()
        .filter_map(|s| match s.hold {
            Hold::Time(at) => Some(at),
            _ => None,
        })
        .min()
}

pub fn prune(holds: &mut BTreeMap<String, Snooze>, forge: Forge, open: &HashSet<&str>, ended: &HashSet<&str>, now: Date) {
    holds.retain(|id, s| {
        if s.forge != forge {
            return true;
        }
        if ended.contains(id.as_str()) {
            return false;
        }
        if open.contains(id.as_str()) {
            s.missing_since = None;
            return true;
        }
        let since = *s.missing_since.get_or_insert(now);
        now - since < Duration::days(GONE_DAYS)
    });
}

pub fn quiet(found: &mut Vec<Event>, holds: &BTreeMap<String, Snooze>) {
    found.retain(|e| !holds.get(&e.request).is_some_and(|s| s.hold.muted()));
    for e in found.iter_mut().filter(|e| holds.contains_key(&e.request)) {
        e.done = true;
    }
}

pub fn fold_label(snoozed: usize, muted: usize) -> String {
    match (snoozed, muted) {
        (s, 0) => format!("{s} snoozed"),
        (0, m) => format!("{m} muted"),
        (s, m) => format!("{s} snoozed, {m} muted"),
    }
}
