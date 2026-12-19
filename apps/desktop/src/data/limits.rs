//! A forge asking Mrow to slow down. The CLIs print a rate limit as text; `recognize` finds one
//! in it, `message` says it in plain words (the one error that isn't the CLI's own), and
//! `Slowdowns` keeps each forge's automatic refreshes waiting until it's over.
//!
//! What the CLIs print, which is all there is to read (neither passes a response's headers on):
//! - `gh api`: `gh: API rate limit exceeded for user ID 1. … (HTTP 403)`, or `HTTP 403: …` from
//!   the commands that wrap it (cli/cli#10426); a GraphQL call says `API rate limit already
//!   exceeded`; a secondary limit is `You have exceeded a secondary rate limit. Please wait a few
//!   minutes before you try again. (HTTP 403)` or `HTTP 429` (cli/cli#4443, #10240). GitHub
//!   documents both limits as a 403 or 429, and the reset only in headers `gh` doesn't print without
//!   `--include`: https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api
//! - `glab api`: `glab: HTTP 429`, or the GitLab message with `(HTTP 429)` (`Retry later` by
//!   default), and from glab 1.131 a second line `glab: rate limited by search_rate_limit, retry
//!   after 1m0s` taken from `Retry-After` or `RateLimit-Reset`
//!   (gitlab.com/gitlab-org/cli, `internal/api/ratelimit.go`, `internal/commands/api/api.go`).
//!
//! A time is given only by glab's second line, so for GitHub, and for older glab, the wait is the
//! backoff.

use std::collections::BTreeMap;
use std::fmt::Display;

use chrono::{DateTime, Duration, NaiveTime, TimeZone, Utc};

use super::forge::Forge;

/// What the CLI said about how long to wait, when it said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub wait: Option<Duration>,
}

/// The first wait with no time given; each one after it without a success in between doubles.
const FIRST_BACKOFF: Duration = Duration::minutes(1);
const LONGEST_BACKOFF: Duration = Duration::minutes(30);
/// A wait a CLI asks for is believed up to this: an hour is the longest a primary limit lasts,
/// and the time is shown as a clock time, which can't say tomorrow.
const LONGEST_WAIT: Duration = Duration::hours(24);

const PHRASE: &str = "asked Mrow to slow down";
const TRY_AGAIN: &str = "Try again after ";

/// Whether a CLI's output is a rate limit: a 429, or the words GitHub and GitLab put in one
/// (a 403 alone is a permission, never a limit).
pub fn recognize(output: &str) -> Option<Hit> {
    let lower = output.to_lowercase();
    let limited = lower.contains("http 429")
        || lower.contains("429 too many requests")
        || lower.contains("secondary rate limit")
        || lower.contains("rate limit exceeded")
        || lower.contains("rate limit already exceeded")
        || lower.contains("rate limited");
    limited.then(|| Hit { wait: wait_in(&lower) })
}

/// glab's `retry after 1m0s`, a Go duration.
fn wait_in(lower: &str) -> Option<Duration> {
    let at = lower.find("retry after ")? + "retry after ".len();
    let word: String = lower[at..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
    let mut seconds = 0.0_f64;
    let mut number = String::new();
    let mut unit = String::new();
    let mut parts = 0;
    let mut finish = |number: &mut String, unit: &mut String| -> Option<()> {
        let n: f64 = number.parse().ok()?;
        seconds += n * match unit.as_str() {
            "h" => 3600.0,
            "m" => 60.0,
            "s" => 1.0,
            "ms" => 0.001,
            _ => return None,
        };
        number.clear();
        unit.clear();
        parts += 1;
        Some(())
    };
    for c in word.chars() {
        if c.is_ascii_digit() || c == '.' {
            if !unit.is_empty() {
                finish(&mut number, &mut unit)?;
            }
            number.push(c);
        } else {
            unit.push(c);
        }
    }
    finish(&mut number, &mut unit)?;
    (parts > 0).then(|| Duration::milliseconds((seconds * 1000.0) as i64).min(LONGEST_WAIT))
}

/// What a person is told, and what an action that hit a limit shows in place of the CLI's own
/// text. The clock time is rounded up to the minute, so reading it back (`resume_at`) never
/// lands before the limit is over.
pub fn message<Tz: TimeZone>(service: &str, resume: Option<DateTime<Tz>>) -> String
where
    Tz::Offset: Display,
{
    match resume {
        Some(at) => format!("{service} {PHRASE}. {TRY_AGAIN}{}.", clock(&at)),
        None => format!("{service} {PHRASE}. Try again in a few minutes."),
    }
}

/// Whether an error is the plain message above: the one thing the store matches on.
pub fn is_slow_down(error: &str) -> bool {
    error.contains(PHRASE)
}

/// The next time on the clock the message names (it says no date), counted from `now`.
pub fn resume_at<Tz: TimeZone>(error: &str, now: DateTime<Tz>) -> Option<DateTime<Utc>> {
    if !is_slow_down(error) {
        return None;
    }
    let at = error.find(TRY_AGAIN)? + TRY_AGAIN.len();
    let time = NaiveTime::parse_from_str(error.get(at..at + 5)?, "%H:%M").ok()?;
    let tz = now.timezone();
    let on = |date| tz.from_local_datetime(&date).earliest();
    let today = on(now.date_naive().and_time(time))?;
    let at = if today > now { today } else { on((now.date_naive() + Duration::days(1)).and_time(time))? };
    Some(at.with_timezone(&Utc))
}

fn clock<Tz: TimeZone>(at: &DateTime<Tz>) -> String
where
    Tz::Offset: Display,
{
    let up = at.clone() + Duration::seconds(59);
    up.format("%H:%M").to_string()
}

/// How long to wait after the `streak`th hit in a row with no time given.
fn backoff(streak: u32) -> Duration {
    (FIRST_BACKOFF * 2_i32.saturating_pow(streak.min(8))).min(LONGEST_BACKOFF)
}

#[derive(Clone, Copy, Debug)]
struct Held {
    until: DateTime<Utc>,
    /// Hits since the last success that gave no time, so what the next one waits.
    streak: u32,
}

/// Each forge's pause: automatic refreshes leave it alone until `until`. Every call is given the
/// time, so a test holds the clock.
#[derive(Clone, Debug, Default)]
pub struct Slowdowns {
    held: BTreeMap<Forge, Held>,
}

impl Slowdowns {
    /// A refresh hit a limit. `said` is when the forge said it would be over, if it did.
    pub fn hit(&mut self, forge: Forge, said: Option<DateTime<Utc>>, now: DateTime<Utc>) {
        let streak = self.held.get(&forge).map_or(0, |h| h.streak);
        let held = match said.filter(|at| *at > now) {
            Some(at) => Held { until: at, streak },
            None => Held { until: now + backoff(streak), streak: streak + 1 },
        };
        self.held.insert(forge, held);
    }

    /// A refresh worked: the next limit starts over at the first wait.
    pub fn succeeded(&mut self, forge: Forge) {
        self.held.remove(&forge);
    }

    /// When `forge`'s automatic refreshes may go on, while they're waiting.
    pub fn until(&self, forge: Forge, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.held.get(&forge).map(|h| h.until).filter(|at| *at > now)
    }

    pub fn is_waiting(&self, forge: Forge, now: DateTime<Utc>) -> bool {
        self.until(forge, now).is_some()
    }

    /// The forge to tell about and when it's over: `first` if it's waiting, else any that is.
    pub fn waiting(&self, first: Forge, now: DateTime<Utc>) -> Option<(Forge, DateTime<Utc>)> {
        let order = std::iter::once(first).chain(Forge::ALL.into_iter().filter(|f| *f != first));
        order.into_iter().find_map(|f| self.until(f, now).map(|at| (f, at)))
    }

    /// The soonest a pause ends, to wake for.
    pub fn next_end(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        Forge::ALL.into_iter().filter_map(|f| self.until(f, now)).min()
    }
}

/// "14:32", the way the footer and the message give a time of day.
pub fn time_of_day(at: DateTime<Utc>) -> String {
    clock(&at.with_timezone(&chrono::Local))
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;

    fn at(h: u32, m: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 18, h, m, s).unwrap()
    }

    #[test]
    fn github_limits_are_recognized_from_what_gh_prints() {
        // A primary limit on a REST call, as `gh api` prints it, and as a wrapping command does.
        for said in [
            "gh: API rate limit exceeded for user ID 134870110. If you reach out to GitHub Support for help, please include the request ID 88C6. (HTTP 403)",
            "HTTP 403: API rate limit exceeded for user ID 134870110. (https://api.github.com/search/code?q=apples)",
            // GraphQL's own wording.
            "gh: API rate limit already exceeded for user ID 134870110.",
            // A secondary limit: 403 or 429, no time.
            "gh: You have exceeded a secondary rate limit. Please wait a few minutes before you try again. (HTTP 403)",
            "failed to set variable: HTTP 429: 429 Too Many Requests (https://api.github.com/x)",
        ] {
            assert_eq!(recognize(said), Some(Hit { wait: None }), "{said}");
        }
    }

    #[test]
    fn gitlab_limits_are_recognized_and_their_time_read() {
        assert_eq!(recognize("glab: HTTP 429"), Some(Hit { wait: None }));
        assert_eq!(recognize("glab: Retry later (HTTP 429)"), Some(Hit { wait: None }));
        let said =
            "glab: This endpoint has been requested too many times. Try again later. (HTTP 429)\nglab: rate limited by search_rate_limit, retry after 1m0s\n";
        assert_eq!(recognize(said), Some(Hit { wait: Some(Duration::minutes(1)) }));
        let said = "glab: HTTP 429\nglab: rate limited by throttle_authenticated_api, retry after 17s";
        assert_eq!(recognize(said), Some(Hit { wait: Some(Duration::seconds(17)) }));
        assert_eq!(recognize("glab: HTTP 429\nglab: rate limited, retry after 1h2m3s"), Some(Hit { wait: Some(Duration::seconds(3723)) }));
        // A wait that no clock time can say is held to a day.
        assert_eq!(recognize("glab: HTTP 429\nglab: rate limited, retry after 9999h"), Some(Hit { wait: Some(LONGEST_WAIT) }));
    }

    #[test]
    fn other_errors_are_not_limits() {
        for said in [
            "gh: Resource not accessible by integration (HTTP 403)",
            "gh: Must have admin rights to Repository. (HTTP 403)",
            "GitHub rejected gh's token. Run `gh auth login` in a terminal, then refresh.",
            "glab: 404 Not Found (HTTP 404)",
            // A request number that happens to read 429.
            "glab: could not find merge request !429 in group/project",
            "gh: Could not resolve to a PullRequest with the number of 4290. (HTTP 200)",
            "gh didn't answer within a minute, so Mrow stopped it.",
        ] {
            assert_eq!(recognize(said), None, "{said}");
        }
    }

    #[test]
    fn the_message_is_plain_and_reads_back_as_a_time() {
        let zone = FixedOffset::west_opt(5 * 3600).unwrap();
        let now = at(19, 30, 0).with_timezone(&zone);
        // 14:30 where the clock is -05:00. Rounded up to the minute: a reset at 14:31:20 says 14:32.
        let said = message("GitHub", Some(at(19, 31, 20).with_timezone(&zone)));
        assert_eq!(said, "GitHub asked Mrow to slow down. Try again after 14:32.");
        assert!(is_slow_down(&said));
        assert_eq!(resume_at(&said, now), Some(at(19, 32, 0)));
        assert_eq!(message::<Utc>("GitLab", None), "GitLab asked Mrow to slow down. Try again in a few minutes.");
        assert_eq!(resume_at(&message::<Utc>("GitLab", None), now), None);
        assert!(!is_slow_down("glab: HTTP 429"));
        assert_eq!(resume_at("glab: HTTP 429", now), None);
    }

    #[test]
    fn a_time_that_has_passed_on_the_clock_is_tomorrows() {
        let said = message("GitHub", Some(at(0, 10, 0)));
        // Late the night before: 00:10 is ahead; a minute after it, 00:10 is a day away.
        assert_eq!(resume_at(&said, at(23, 50, 0) - Duration::days(1)), Some(at(0, 10, 0)));
        assert_eq!(resume_at(&said, at(0, 11, 0)), Some(at(0, 10, 0) + Duration::days(1)));
    }

    #[test]
    fn with_no_time_given_the_wait_doubles_from_a_minute_to_half_an_hour() {
        let mut held = Slowdowns::default();
        let mut now = at(12, 0, 0);
        let mut waits = Vec::new();
        for _ in 0..8 {
            held.hit(Forge::Github, None, now);
            let until = held.until(Forge::Github, now).expect("it waits");
            waits.push((until - now).num_minutes());
            // The next refresh that tries is the one after it's over.
            now = until;
            assert!(!held.is_waiting(Forge::Github, now));
        }
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30]);
    }

    #[test]
    fn a_success_starts_the_wait_over() {
        let mut held = Slowdowns::default();
        let now = at(12, 0, 0);
        for _ in 0..4 {
            held.hit(Forge::Gitlab, None, now);
        }
        assert_eq!(held.until(Forge::Gitlab, now), Some(now + Duration::minutes(8)));
        held.succeeded(Forge::Gitlab);
        assert_eq!(held.until(Forge::Gitlab, now), None);
        held.hit(Forge::Gitlab, None, now);
        assert_eq!(held.until(Forge::Gitlab, now), Some(now + Duration::minutes(1)));
    }

    #[test]
    fn a_time_the_forge_gave_is_kept_to_and_leaves_the_backoff_alone() {
        let mut held = Slowdowns::default();
        let now = at(12, 0, 0);
        held.hit(Forge::Gitlab, Some(at(12, 17, 0)), now);
        assert_eq!(held.until(Forge::Gitlab, now), Some(at(12, 17, 0)));
        // A time already gone says nothing: the backoff is what's left.
        held.hit(Forge::Gitlab, Some(at(11, 0, 0)), now);
        assert_eq!(held.until(Forge::Gitlab, now), Some(now + Duration::minutes(1)));
    }

    #[test]
    fn each_forge_waits_on_its_own() {
        let mut held = Slowdowns::default();
        let now = at(12, 0, 0);
        held.hit(Forge::Github, None, now);
        assert!(held.is_waiting(Forge::Github, now));
        assert!(!held.is_waiting(Forge::Gitlab, now));
        assert_eq!(held.waiting(Forge::Gitlab, now).map(|(f, _)| f), Some(Forge::Github));
        held.hit(Forge::Gitlab, Some(at(12, 20, 0)), now);
        assert_eq!(held.waiting(Forge::Gitlab, now).map(|(f, _)| f), Some(Forge::Gitlab));
        assert_eq!(held.next_end(now), Some(now + Duration::minutes(1)));
        assert_eq!(held.next_end(now + Duration::minutes(2)), Some(at(12, 20, 0)));
        assert_eq!(held.next_end(at(13, 0, 0)), None);
    }
}
