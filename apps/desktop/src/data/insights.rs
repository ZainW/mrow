//! The queue counted four ways: how long requests have waited on me, who is waiting, where my own
//! stand, and how many I reviewed each day. Everything is worked out from requests the queue has
//! already loaded, against a clock the caller hands in, and each reading writes its own finding
//! as one sentence. Nothing here asks a forge or estimates what wasn't loaded.

use chrono::{DateTime, Duration, NaiveDate, TimeZone};

use super::forge::Forge;
use super::mine::Standing;
use super::models::{Date, MergeRequest, Person};

/// A request waiting on my review, and since when: the last ask, or when it came back.
pub struct Asked<'a> {
    pub item: &'a MergeRequest,
    pub since: Date,
}

/// "one" to "nine" in words, digits from ten: how a sentence writes a count.
fn words(n: usize) -> String {
    const SMALL: [&str; 10] = ["no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];
    SMALL.get(n).map_or_else(|| n.to_string(), |w| w.to_string())
}

/// A part of `whole`, written the way the whole is: "four" of nine, "4" of 12. Two counts set
/// against each other in one sentence read as one kind of number.
fn part(n: usize, whole: usize) -> String {
    if whole > 9 { n.to_string() } else { words(n) }
}

fn capitalized(text: String) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// "merge request" or "merge requests".
fn plural(n: usize, noun: &str) -> String {
    if n == 1 { noun.to_string() } else { format!("{noun}s") }
}

/// "three merge requests".
fn counted(n: usize, noun: &str) -> String {
    format!("{} {}", words(n), plural(n, noun))
}

/// The top of a count axis that reaches `most`: at least three, and a whole number of the steps
/// the chart then draws, so every tick is a whole request.
pub fn axis_top(most: usize) -> usize {
    let top = most.max(3);
    // The chart steps by 1, 2 or 5 times a power of ten, the first at or past a quarter of the span.
    let quarter = top.div_ceil(4);
    let mut power = 1;
    while power * 10 <= quarter {
        power *= 10;
    }
    let step = [1, 2, 5, 10].into_iter().map(|m| m * power).find(|s| *s >= quarter).unwrap_or(quarter);
    top.div_ceil(step) * step
}

// MARK: How long

/// How long a request has waited, in calendar days as the list's own sections count them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Age {
    Today,
    /// Yesterday or the day before.
    Recent,
    /// Three to six days.
    Days,
    /// Seven to thirteen days.
    Week,
    /// Fourteen days or more.
    Older,
}

impl Age {
    pub const ALL: [Age; 5] = [Age::Today, Age::Recent, Age::Days, Age::Week, Age::Older];

    /// The bucket for a wait of `days` calendar days. A date ahead of the clock counts as today.
    pub fn of(days: i64) -> Age {
        match days {
            ..=0 => Age::Today,
            1..=2 => Age::Recent,
            3..=6 => Age::Days,
            7..=13 => Age::Week,
            _ => Age::Older,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Age::Today => "Today",
            Age::Recent => "1–2 days",
            Age::Days => "3–6 days",
            Age::Week => "7–13 days",
            Age::Older => "14+ days",
        }
    }

    /// Three days or more: long enough that the headline counts it.
    pub fn stale(self) -> bool {
        !matches!(self, Age::Today | Age::Recent)
    }
}

/// The requests waiting on me, by how long.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ages {
    /// One count per `Age::ALL`.
    pub counts: [usize; 5],
    /// How many have no request date, so their wait counts from when they were opened.
    pub guessed: usize,
}

/// Whole calendar days from `since` to `now`, in `now`'s time zone.
fn days_between<Tz: TimeZone>(since: Date, now: &DateTime<Tz>) -> i64 {
    (now.date_naive() - since.with_timezone(&now.timezone()).date_naive()).num_days()
}

pub fn ages<Tz: TimeZone>(asked: &[Asked], now: &DateTime<Tz>) -> Ages {
    let mut ages = Ages::default();
    for a in asked {
        let age = Age::of(days_between(a.since, now));
        ages.counts[Age::ALL.iter().position(|x| *x == age).unwrap_or(0)] += 1;
        // A request that came back waits from then, which is known whatever the first ask was.
        if a.item.requested_at_is_guess && a.since == a.item.requested_at {
            ages.guessed += 1;
        }
    }
    ages
}

impl Ages {
    pub fn total(&self) -> usize {
        self.counts.iter().sum()
    }

    /// How many have waited three days or more.
    pub fn stale(&self) -> usize {
        Age::ALL.iter().zip(self.counts).filter(|(age, _)| age.stale()).map(|(_, n)| n).sum()
    }

    /// The bars the headline counts, for the chart to set apart from the rest: the waits of
    /// three days or more, by their place in `Age::ALL`. None when nothing has waited that long.
    pub fn marks(&self) -> Vec<usize> {
        Age::ALL.iter().zip(self.counts).enumerate().filter(|(_, (age, n))| age.stale() && *n > 0).map(|(i, _)| i).collect()
    }

    /// The finding, or None when nothing waits (the view says that its own way).
    pub fn headline(&self, noun: &str) -> Option<String> {
        let (total, stale) = (self.total(), self.stale());
        let long = "three days or more";
        Some(match (total, stale) {
            (0, _) => return None,
            (1, 0) if self.counts[0] == 1 => format!("The one {noun} waiting on you came in today."),
            (1, 0) => format!("The one {noun} waiting on you came in within the last two days."),
            (1, _) => format!("The one {noun} waiting on you has waited {long}."),
            (_, 0) if self.counts[0] == total => format!("All {} waiting on you came in today.", counted(total, noun)),
            (_, 0) => format!("All {} waiting on you came in within the last two days.", counted(total, noun)),
            (_, s) if s == total => format!("All {} waiting on you have waited {long}.", counted(total, noun)),
            (_, 1) => format!("One of the {} waiting on you has waited {long}.", counted(total, noun)),
            (_, s) => format!("{} of the {} waiting on you have waited {long}.", capitalized(part(s, total)), counted(total, noun)),
        })
    }
}

// MARK: Who

/// One person and how many of their requests wait on me.
#[derive(Clone, Debug, PartialEq)]
pub struct Author {
    pub person: Person,
    /// Two forges can hand out the same username to different people.
    pub forge: Forge,
    pub count: usize,
}

impl Author {
    /// "Maya", for a button that has no room for the rest.
    pub fn first_name(&self) -> &str {
        self.person.name.split(' ').next().unwrap_or(&self.person.name)
    }
}

/// The people with requests waiting on me, most first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Authors {
    /// The `most` people with the most waiting. Ties go by name, so the cut is the same each time.
    pub top: Vec<Author>,
    /// Everyone with something waiting, shown or not.
    pub people: usize,
    pub requests: usize,
    /// How many the second person has, shown or not: what the first is ahead of.
    pub runner_up: usize,
}

pub fn authors(asked: &[Asked], most: usize) -> Authors {
    let mut all: Vec<Author> = Vec::new();
    for a in asked {
        let (person, forge) = (&a.item.author, a.item.forge);
        match all.iter_mut().find(|x| x.forge == forge && x.person.username == person.username) {
            Some(x) => x.count += 1,
            None => all.push(Author { person: person.clone(), forge, count: 1 }),
        }
    }
    let name = |a: &Author| (a.person.name.to_lowercase(), a.person.username.clone(), a.forge.raw());
    all.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| name(a).cmp(&name(b))));
    let (people, requests) = (all.len(), asked.len());
    let runner_up = all.get(1).map_or(0, |a| a.count);
    all.truncate(most);
    Authors { top: all, people, requests, runner_up }
}

impl Authors {
    /// The people left off the chart and how many requests they have between them.
    pub fn rest(&self) -> (usize, usize) {
        (self.people - self.top.len(), self.requests - self.top.iter().map(|a| a.count).sum::<usize>())
    }

    /// The one person with more waiting than anyone else, when others are waiting too.
    pub fn leader(&self) -> Option<&Author> {
        let first = self.top.first()?;
        (self.people > 1 && first.count > self.runner_up).then_some(first)
    }

    /// Who the chart leaves out, in a line: "Two more people have three between them."
    pub fn rest_line(&self) -> Option<String> {
        match self.rest() {
            (0, _) => None,
            (1, n) => Some(format!("One more person has {}.", words(n))),
            (people, n) => Some(format!("{} more people have {} between them.", capitalized(words(people)), words(n))),
        }
    }

    /// The bar the headline names, for the chart to set apart: the first person's, when they
    /// are the only one or out in front. A tie names nobody, so it marks nothing.
    pub fn marks(&self) -> Vec<usize> {
        match self.top.first() {
            Some(first) if self.people == 1 || first.count > self.runner_up => vec![0],
            _ => Vec::new(),
        }
    }

    /// The finding, or None when nothing waits.
    pub fn headline(&self, noun: &str) -> Option<String> {
        let first = self.top.first()?;
        let leaders: Vec<&Author> = self.top.iter().filter(|a| a.count == first.count).collect();
        // Past the cut the counts only fall, so a tie the chart shows whole is the whole tie.
        let tie_runs_on = leaders.len() == self.top.len() && self.people > self.top.len();
        Some(if self.people == 1 {
            format!("Everything waiting on you is from {}.", first.person.name)
        } else if first.count == 1 {
            format!("Each of the {} waiting on you is from a different person.", counted(self.requests, noun))
        } else if first.count > self.runner_up {
            format!("{} has the most waiting on you: {}.", first.person.name, counted(first.count, noun))
        } else if leaders.len() == 2 && !tie_runs_on {
            format!("{} and {} each have {} waiting on you.", leaders[0].person.name, leaders[1].person.name, counted(first.count, noun))
        } else if tie_runs_on {
            format!("Nobody has more than {} waiting on you.", counted(first.count, noun))
        } else {
            format!("{} people each have {} waiting on you.", capitalized(words(leaders.len())), counted(first.count, noun))
        })
    }
}

// MARK: Mine

/// My open requests by where each stands, in the Mine list's order, standings with none left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Standings {
    pub counts: Vec<(Standing, usize)>,
}

const STANDING_ORDER: [Standing; 6] = [Standing::Ready, Standing::NeedsYou, Standing::Quiet, Standing::Waiting, Standing::Held, Standing::Draft];

pub fn standings(all: &[Standing]) -> Standings {
    let counts = STANDING_ORDER.iter().map(|s| (*s, all.iter().filter(|x| *x == s).count())).filter(|(_, n)| *n > 0).collect();
    Standings { counts }
}

impl Standings {
    pub fn total(&self) -> usize {
        self.counts.iter().map(|(_, n)| n).sum()
    }

    /// How many are my move: ready to merge, or needing work.
    pub fn on_me(&self) -> usize {
        self.counts.iter().filter(|(s, _)| s.on_me()).map(|(_, n)| n).sum()
    }

    /// The bars the headline counts, for the chart to set apart: the standings that are my move.
    pub fn marks(&self) -> Vec<usize> {
        self.counts.iter().enumerate().filter(|(_, (standing, _))| standing.on_me()).map(|(i, _)| i).collect()
    }

    /// The finding, or None when I have nothing open.
    pub fn headline(&self, noun: &str) -> Option<String> {
        let (total, mine) = (self.total(), self.on_me());
        Some(match (total, mine) {
            (0, _) => return None,
            (1, 0) => format!("Your one open {noun} is waiting on someone else."),
            (1, _) => format!("Your one open {noun} is your move."),
            (_, 0) => format!("None of your {} is your move.", counted(total, &format!("open {noun}"))),
            (_, m) if m == total => format!("All {} of your open {noun}s are your move.", words(total)),
            (_, 1) => format!("One of your {} is your move.", counted(total, &format!("open {noun}"))),
            (_, m) => format!("{} of your {} are your move.", capitalized(part(m, total)), counted(total, &format!("open {noun}"))),
        })
    }
}

// MARK: Pace

/// The fewest days of history a pace is drawn from. Under a week, a line says nothing a list doesn't.
pub const PACE_MIN_DAYS: i64 = 7;

/// Requests by the day of my latest review, one entry per calendar day, oldest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pace {
    pub days: Vec<(NaiveDate, usize)>,
}

/// The pace over the `window` calendar days ending on `as_of`'s, from the times of my latest
/// review of each loaded request. `window` is how far back finished requests were loaded and
/// `as_of` is when: days outside that aren't known, so they aren't drawn. None under a week.
pub fn pace<Tz: TimeZone>(reviews: impl IntoIterator<Item = Date>, window: i64, as_of: &DateTime<Tz>) -> Option<Pace> {
    if window < PACE_MIN_DAYS {
        return None;
    }
    let last = as_of.date_naive();
    let mut days: Vec<(NaiveDate, usize)> = (0..window).rev().map(|back| (last - Duration::days(back), 0)).collect();
    for at in reviews {
        let day = at.with_timezone(&as_of.timezone()).date_naive();
        if let Some(slot) = days.iter_mut().find(|(d, _)| *d == day) {
            slot.1 += 1;
        }
    }
    Some(Pace { days })
}

impl Pace {
    pub fn total(&self) -> usize {
        self.days.iter().map(|(_, n)| n).sum()
    }

    /// The day with the most, when one day stands alone with two or more.
    pub fn busiest(&self) -> Option<(NaiveDate, usize)> {
        let most = self.days.iter().map(|(_, n)| *n).max().filter(|n| *n >= 2)?;
        let mut at = self.days.iter().filter(|(_, n)| *n == most);
        match (at.next(), at.next()) {
            (Some(day), None) => Some(*day),
            _ => None,
        }
    }

    /// The day the headline names, for the chart to set apart, by its place in `days`: the
    /// busiest, when it holds only some of the reviews.
    pub fn marks(&self) -> Vec<usize> {
        let named = self.busiest().filter(|(_, n)| *n < self.total());
        named.and_then(|(day, _)| self.days.iter().position(|(at, _)| *at == day)).into_iter().collect()
    }

    /// The finding, or None when no review of mine falls in the window.
    pub fn headline(&self, noun: &str) -> Option<String> {
        let total = self.total();
        if total == 0 {
            return None;
        }
        let span = format!("the last {} days", self.days.len());
        Some(match self.busiest() {
            Some((day, n)) if n < total => {
                format!("You reviewed {} in {span}, {} of them on {}.", counted(total, noun), part(n, total), day.format("%-d %B"))
            }
            _ => format!("You reviewed {} in {span}.", counted(total, noun)),
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, Utc};

    use super::*;
    use crate::data::models::ReviewState;

    /// Wednesday 16 December 2026, 10:00 in UTC+1.
    fn now() -> DateTime<FixedOffset> {
        FixedOffset::east_opt(3600).unwrap().with_ymd_and_hms(2026, 12, 16, 10, 0, 0).unwrap()
    }

    fn hours_ago(hours: i64) -> Date {
        (now() - Duration::hours(hours)).with_timezone(&Utc)
    }

    fn request(forge: Forge, iid: &str, author: (&str, &str)) -> MergeRequest {
        let at = hours_ago(0);
        MergeRequest {
            id: format!("{}:app!{iid}", forge.raw()),
            iid: iid.into(),
            title: format!("Request {iid}"),
            web_url: String::new(),
            project_path: "team/app".into(),
            project_name: "app".into(),
            author: Person::new(author.0, author.1),
            created_at: at,
            updated_at: at,
            merged_at: None,
            closed_at: None,
            state: "opened".into(),
            draft: false,
            source_branch: "topic".into(),
            target_branch: "main".into(),
            merge_status: None,
            comment_count: 0,
            description: String::new(),
            reviewers: vec![],
            approved_by: vec![],
            additions: 0,
            deletions: 0,
            file_count: 0,
            pipeline: None,
            labels: vec![],
            requested_at: at,
            first_requested_at: at,
            requested_by: None,
            requested_at_is_guess: false,
            my_state: ReviewState::Unreviewed,
            forge,
            unresolved_threads: None,
            failed_job: None,
            auto_merge: false,
            merge_method: None,
            my_review_at: None,
            pushed_since_review: None,
            head_sha: None,
            source_project: None,
            default_branch: None,
            host: None,
        }
    }

    const MAYA: (&str, &str) = ("maya.lind", "Maya Lindqvist");
    const DEV: (&str, &str) = ("dev.k", "Devika Rao");
    const SAM: (&str, &str) = ("sam", "Samuel Achterberg");

    /// Requests on GitLab by `authors`, one each, all asked now.
    fn queue(authors: &[(&'static str, &'static str)]) -> Vec<MergeRequest> {
        authors.iter().enumerate().map(|(i, a)| request(Forge::Gitlab, &i.to_string(), *a)).collect()
    }

    fn asked(items: &[MergeRequest]) -> Vec<Asked<'_>> {
        items.iter().map(|item| Asked { item, since: item.requested_at }).collect()
    }

    /// One request per wait, each `hours` old.
    fn waits(items: &[MergeRequest], hours: &[i64]) -> Ages {
        let asked: Vec<Asked> = items.iter().zip(hours).map(|(item, h)| Asked { item, since: hours_ago(*h) }).collect();
        ages(&asked, &now())
    }

    #[test]
    fn a_wait_is_bucketed_by_calendar_days_at_each_edge() {
        for (days, age) in [
            (-1, Age::Today),
            (0, Age::Today),
            (1, Age::Recent),
            (2, Age::Recent),
            (3, Age::Days),
            (6, Age::Days),
            (7, Age::Week),
            (13, Age::Week),
            (14, Age::Older),
            (400, Age::Older),
        ] {
            assert_eq!(Age::of(days), age, "{days} days");
        }
        assert_eq!(Age::ALL.map(Age::stale), [false, false, true, true, true]);
    }

    #[test]
    fn days_turn_over_at_local_midnight_not_after_24_hours() {
        let items = queue(&[MAYA; 6]);
        // It's 10:00. Nine hours ago was 01:00 today; eleven hours ago was 23:00 yesterday.
        let read = waits(&items, &[9, 11, 34, 58, 59, 14 * 24]);
        // 34 h back is yesterday 00:00, 58 h the day before at 00:00, 59 h the day before that.
        assert_eq!(read.counts, [1, 3, 1, 0, 1]);
        assert_eq!(read.total(), 6);
        assert_eq!(read.stale(), 2);
    }

    #[test]
    fn the_time_zone_of_the_clock_decides_the_day() {
        let items = queue(&[MAYA]);
        // 23:30 UTC on the 15th is already the 16th in UTC+1.
        let since = Utc.with_ymd_and_hms(2026, 12, 15, 23, 30, 0).unwrap();
        let asked = [Asked { item: &items[0], since }];
        assert_eq!(ages(&asked, &now()).counts, [1, 0, 0, 0, 0]);
        assert_eq!(ages(&asked, &now().with_timezone(&Utc)).counts, [0, 1, 0, 0, 0]);
    }

    #[test]
    fn a_request_dated_ahead_of_the_clock_counts_as_today() {
        let items = queue(&[MAYA]);
        assert_eq!(waits(&items, &[-30]).counts, [1, 0, 0, 0, 0]);
    }

    #[test]
    fn an_empty_queue_reads_as_nothing_and_has_no_headline() {
        let read = ages(&[], &now());
        assert_eq!((read.total(), read.stale(), read.guessed), (0, 0, 0));
        assert_eq!(read.headline("merge request"), None);
        let who = authors(&[], 6);
        assert_eq!((who.top.len(), who.people, who.requests, who.rest(), who.leader()), (0, 0, 0, (0, 0), None));
        assert_eq!(who.headline("merge request"), None);
        let mine = standings(&[]);
        assert_eq!((mine.total(), mine.on_me()), (0, 0));
        assert_eq!(mine.headline("merge request"), None);
        let pace = pace([], 14, &now()).unwrap();
        assert_eq!((pace.days.len(), pace.total(), pace.busiest()), (14, 0, None));
        assert_eq!(pace.headline("merge request"), None);
    }

    #[test]
    fn the_age_headline_says_how_many_have_waited_three_days() {
        let items = queue(&[MAYA; 9]);
        let day = 24;
        let said = |hours: &[i64]| waits(&items, hours).headline("merge request").unwrap();
        assert_eq!(said(&[1]), "The one merge request waiting on you came in today.");
        assert_eq!(said(&[day]), "The one merge request waiting on you came in within the last two days.");
        assert_eq!(said(&[5 * day]), "The one merge request waiting on you has waited three days or more.");
        assert_eq!(said(&[1, 2]), "All two merge requests waiting on you came in today.");
        assert_eq!(said(&[1, day, 2 * day]), "All three merge requests waiting on you came in within the last two days.");
        assert_eq!(said(&[4 * day, 9 * day]), "All two merge requests waiting on you have waited three days or more.");
        assert_eq!(said(&[1, day, 4 * day]), "One of the three merge requests waiting on you has waited three days or more.");
        assert_eq!(
            said(&[1, 1, day, day, 2 * day, 3 * day, 5 * day, 8 * day, 20 * day]),
            "Four of the nine merge requests waiting on you have waited three days or more."
        );
        // Past nine a count is written in digits, and the forge's own noun is used as given.
        let many = queue(&[MAYA; 12]);
        let hours: Vec<i64> = (0..12).map(|i| if i < 10 { 4 * day } else { 1 }).collect();
        assert_eq!(waits(&many, &hours).headline("pull request").unwrap(), "10 of the 12 pull requests waiting on you have waited three days or more.");
        // A part of a count in digits is in digits too.
        let hours: Vec<i64> = (0..12).map(|i| if i < 5 { 4 * day } else { 1 }).collect();
        assert_eq!(waits(&many, &hours).headline("pull request").unwrap(), "5 of the 12 pull requests waiting on you have waited three days or more.");
    }

    #[test]
    fn a_wait_with_no_request_date_is_counted_as_a_guess_unless_it_came_back() {
        let mut items = queue(&[MAYA, DEV, SAM]);
        items[0].requested_at_is_guess = true;
        items[1].requested_at_is_guess = true;
        let mut asked = asked(&items);
        // The second came back after my review: that date is known.
        asked[1].since = hours_ago(-1);
        assert_eq!(ages(&asked, &now()).guessed, 1);
    }

    #[test]
    fn authors_are_counted_most_first_and_ties_go_by_name() {
        let items = queue(&[SAM, MAYA, DEV, MAYA, SAM, ("zed", "adam Young")]);
        let who = authors(&asked(&items), 6);
        let listed: Vec<(&str, usize)> = who.top.iter().map(|a| (a.person.name.as_str(), a.count)).collect();
        // Maya and Samuel tie on two; "adam" sorts before "Devika" whatever its case.
        assert_eq!(listed, [("Maya Lindqvist", 2), ("Samuel Achterberg", 2), ("adam Young", 1), ("Devika Rao", 1)]);
        assert_eq!((who.people, who.requests, who.rest()), (4, 6, (0, 0)));
        assert_eq!(who.leader(), None, "two share the lead");
        // Alone in the queue, there is nobody to be ahead of.
        let only = queue(&[MAYA, MAYA]);
        assert_eq!(authors(&asked(&only), 6).leader(), None);
        // Cut to one row, the lead is still read against the next person, who isn't shown.
        let cut = authors(&asked(&items), 1);
        assert_eq!((cut.top.len(), cut.runner_up, cut.leader()), (1, 2, None));
        assert_eq!(cut.headline("merge request").unwrap(), "Nobody has more than two merge requests waiting on you.");
    }

    #[test]
    fn the_cut_keeps_the_most_and_says_what_it_left_out() {
        let items = queue(&[SAM, MAYA, DEV, MAYA, SAM, ("zed", "Zed Young"), MAYA]);
        let who = authors(&asked(&items), 2);
        let listed: Vec<(&str, usize)> = who.top.iter().map(|a| (a.person.username.as_str(), a.count)).collect();
        assert_eq!(listed, [("maya.lind", 3), ("sam", 2)]);
        assert_eq!((who.people, who.requests), (4, 7));
        assert_eq!(who.leader().map(Author::first_name), Some("Maya"));
        assert_eq!(who.rest(), (2, 2));
        assert_eq!(who.rest_line().unwrap(), "Two more people have two between them.");
        assert_eq!(authors(&asked(&items), 3).rest_line().unwrap(), "One more person has one.");
        assert_eq!(authors(&asked(&items), 4).rest_line(), None);
    }

    #[test]
    fn the_same_username_on_two_forges_is_two_people() {
        let items = vec![
            request(Forge::Gitlab, "1", ("robin", "Robin Okafor")),
            request(Forge::Github, "1", ("robin", "Robin O.")),
            request(Forge::Github, "2", ("robin", "Robin O.")),
            request(Forge::Gitlab, "2", MAYA),
        ];
        let who = authors(&asked(&items), 6);
        let listed: Vec<(Forge, &str, usize)> = who.top.iter().map(|a| (a.forge, a.person.name.as_str(), a.count)).collect();
        assert_eq!(listed, [(Forge::Github, "Robin O.", 2), (Forge::Gitlab, "Maya Lindqvist", 1), (Forge::Gitlab, "Robin Okafor", 1)]);
        assert_eq!(who.people, 3);
        // The ages don't care which forge a request is on.
        assert_eq!(ages(&asked(&items), &now()).counts, [4, 0, 0, 0, 0]);
    }

    #[test]
    fn the_author_headline_names_a_leader_a_pair_or_a_crowd() {
        let said = |people: &[(&'static str, &'static str)], most| {
            let items = queue(people);
            authors(&asked(&items), most).headline("merge request").unwrap()
        };
        let zed = ("zed", "Zed Young");
        assert_eq!(said(&[MAYA, MAYA], 6), "Everything waiting on you is from Maya Lindqvist.");
        assert_eq!(said(&[MAYA, DEV, SAM], 6), "Each of the three merge requests waiting on you is from a different person.");
        assert_eq!(said(&[MAYA, DEV, MAYA, MAYA], 6), "Maya Lindqvist has the most waiting on you: three merge requests.");
        assert_eq!(said(&[MAYA, DEV, MAYA, DEV, SAM], 6), "Devika Rao and Maya Lindqvist each have two merge requests waiting on you.");
        assert_eq!(said(&[MAYA, DEV, MAYA, DEV, SAM, SAM, zed], 6), "Three people each have two merge requests waiting on you.");
        // A tie that runs past the cut can't be counted from what's shown, so nobody is named.
        assert_eq!(said(&[MAYA, DEV, MAYA, DEV, SAM, SAM, zed], 2), "Nobody has more than two merge requests waiting on you.");
    }

    #[test]
    fn standings_keep_the_lists_order_and_leave_out_empty_ones() {
        use Standing::*;
        let mine = standings(&[Waiting, Draft, Ready, Waiting, NeedsYou, Quiet, Waiting]);
        assert_eq!(mine.counts, [(Ready, 1), (NeedsYou, 1), (Quiet, 1), (Waiting, 3), (Draft, 1)]);
        assert_eq!((mine.total(), mine.on_me()), (7, 2));
        assert_eq!(mine.headline("merge request").unwrap(), "Two of your seven open merge requests are your move.");
    }

    #[test]
    fn the_standing_headline_agrees_in_number() {
        use Standing::*;
        let said = |all: &[Standing]| standings(all).headline("pull request").unwrap();
        assert_eq!(said(&[Held]), "Your one open pull request is waiting on someone else.");
        assert_eq!(said(&[Ready]), "Your one open pull request is your move.");
        assert_eq!(said(&[Waiting, Draft]), "None of your two open pull requests is your move.");
        assert_eq!(said(&[Ready, NeedsYou, Ready]), "All three of your open pull requests are your move.");
        assert_eq!(said(&[Ready, Waiting, Draft]), "One of your three open pull requests is your move.");
        let mut many = vec![Waiting; 9];
        many.extend([Ready, NeedsYou, Ready, Ready]);
        assert_eq!(said(&many), "4 of your 13 open pull requests are your move.");
    }

    #[test]
    fn the_pace_covers_the_window_ending_on_the_day_it_was_loaded() {
        // Reviews on the 16th (two), the 15th, the 3rd (the window's first day) and the 2nd (before it).
        let reviews = [hours_ago(1), hours_ago(9), hours_ago(20), hours_ago(13 * 24), hours_ago(14 * 24)];
        let pace = pace(reviews, 14, &now()).unwrap();
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        assert_eq!(pace.days.len(), 14);
        assert_eq!((pace.days[0], pace.days[12], pace.days[13]), ((day(3), 1), (day(15), 1), (day(16), 2)));
        assert_eq!(pace.total(), 4);
        assert_eq!(pace.busiest(), Some((day(16), 2)));
        assert_eq!(pace.headline("merge request").unwrap(), "You reviewed four merge requests in the last 14 days, two of them on 16 December.");
    }

    #[test]
    fn a_review_after_the_load_or_in_another_zones_day_is_placed_by_the_clock_given() {
        // 23:30 UTC on the 15th: the 16th in UTC+1, the 15th in UTC.
        let late = Utc.with_ymd_and_hms(2026, 12, 15, 23, 30, 0).unwrap();
        let ahead = hours_ago(-48);
        let local = pace([late, ahead], 7, &now()).unwrap();
        assert_eq!(local.days.last().unwrap().1, 1);
        assert_eq!(local.total(), 1);
        let utc = pace([late, ahead], 7, &now().with_timezone(&Utc)).unwrap();
        assert_eq!((utc.days[5].1, utc.days[6].1), (1, 0));
    }

    #[test]
    fn a_window_under_a_week_draws_no_pace() {
        assert!(pace([hours_ago(1)], 6, &now()).is_none());
        assert!(pace([hours_ago(1)], 0, &now()).is_none());
        assert_eq!(pace([hours_ago(1)], 7, &now()).unwrap().days.len(), 7);
    }

    #[test]
    fn the_pace_headline_names_a_day_only_when_one_stands_out() {
        let said = |hours: &[i64]| pace(hours.iter().map(|h| hours_ago(*h)), 14, &now()).unwrap().headline("merge request").unwrap();
        assert_eq!(said(&[1]), "You reviewed one merge request in the last 14 days.");
        // One a day: no day stands out.
        assert_eq!(said(&[1, 30, 60]), "You reviewed three merge requests in the last 14 days.");
        // Two days tie on two.
        assert_eq!(said(&[1, 2, 30, 31]), "You reviewed four merge requests in the last 14 days.");
        // Every review on one day: "all of them" would say no more than the count.
        assert_eq!(said(&[1, 2, 3]), "You reviewed three merge requests in the last 14 days.");
        assert_eq!(said(&[1, 30, 31, 32]), "You reviewed four merge requests in the last 14 days, three of them on 15 December.");
        let spread: Vec<i64> = (0..10).map(|i| 1 + 24 * (i % 8)).chain([2]).collect();
        assert_eq!(said(&spread), "You reviewed 11 merge requests in the last 14 days, 3 of them on 16 December.");
    }

    /// A chart draws in the accent only what its sentence is about, so the two can't disagree:
    /// the marks add up to the number the sentence gives, or name the one it names.
    #[test]
    fn what_a_chart_sets_apart_is_what_its_headline_counts() {
        let day = 24;
        let items = queue(&[MAYA; 9]);
        // Waits: the three days or more, however many bars they fall in.
        let read = waits(&items, &[1, 1, day, day, 2 * day, 3 * day, 5 * day, 8 * day, 20 * day]);
        assert_eq!(read.headline("merge request").unwrap(), "Four of the nine merge requests waiting on you have waited three days or more.");
        assert_eq!(read.marks(), [2, 3, 4]);
        assert_eq!(read.marks().iter().map(|&i| read.counts[i]).sum::<usize>(), 4);
        assert_eq!(waits(&items, &[1, day, 4 * day]).marks(), [2], "an empty bar is not marked");
        assert!(waits(&items, &[1, day, 2 * day]).marks().is_empty(), "nothing has waited long, so nothing is set apart");

        // Who: the one person named, and nobody in a tie.
        let who = |people: &[(&'static str, &'static str)], most| authors(&asked(&queue(people)), most).marks();
        assert_eq!(who(&[MAYA, MAYA], 6), [0], "everything is from one person");
        assert_eq!(who(&[MAYA, DEV, MAYA, MAYA], 6), [0], "one out in front");
        assert!(who(&[MAYA, DEV, SAM], 6).is_empty());
        assert!(who(&[MAYA, DEV, MAYA, DEV, SAM], 6).is_empty());
        assert!(who(&[MAYA, DEV, MAYA, DEV, SAM, SAM], 2).is_empty());
        assert!(who(&[], 6).is_empty());

        // My own: the standings that are my move.
        use Standing::*;
        let mine = standings(&[Waiting, Draft, Ready, Waiting, NeedsYou, Quiet, Ready]);
        assert_eq!(mine.headline("merge request").unwrap(), "Three of your seven open merge requests are your move.");
        assert_eq!(mine.marks(), [0, 1]);
        assert_eq!(mine.marks().iter().map(|&i| mine.counts[i].1).sum::<usize>(), 3);
        assert!(standings(&[Waiting, Draft]).marks().is_empty());

        // The pace: the day the sentence names, and none when it names none.
        let days = |hours: &[i64]| pace(hours.iter().map(|h| hours_ago(*h)), 14, &now()).unwrap();
        let named = days(&[1, 30, 31, 32]);
        assert!(named.headline("merge request").unwrap().ends_with("three of them on 15 December."));
        assert_eq!(named.marks().iter().map(|&i| named.days[i]).collect::<Vec<_>>(), [(now().date_naive().pred_opt().unwrap(), 3)]);
        for none in [&[1][..], &[1, 30, 60], &[1, 2, 30, 31], &[1, 2, 3]] {
            assert!(days(none).marks().is_empty(), "{none:?}");
        }
    }

    #[test]
    fn a_count_axis_ends_on_a_whole_step() {
        // (most, top): the chart then steps by 1, 2, 5, 10… and lands on the top.
        for (most, top) in [(0, 3), (1, 3), (3, 3), (4, 4), (5, 6), (7, 8), (8, 8), (9, 10), (17, 20), (21, 30), (40, 40), (41, 60), (99, 100), (400, 400)] {
            assert_eq!(axis_top(most), top, "most {most}");
        }
    }
}
