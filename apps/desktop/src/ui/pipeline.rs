//! A request's pipeline on its overview (GitHub's checks on a pull request): the jobs by stage,
//! each with its status, how long it ran, Retry where it failed, and its log under it when its
//! name is pressed. The jobs load when the overview first shows and again while one runs (see
//! `Store::tick_jobs`).
//!
//! A log is drawn by rune-kit's log viewer, from lines the data layer read once as the log
//! arrived (`JobLog`): only the rows on screen are built, in the colours the job wrote them in.
//! With Settings → Experimental → Find in job logs on, an open log has a find bar (`Find`).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

use chrono::Utc;
use rune::{El, TextEdit, TextHighlight, Tx, col, el, icon, row, text};
use rune_kit::{
    AnsiLog, AnsiMatch, AnsiPalette, Button, ButtonVariant, Callout, Collapsible, ControlSize, FindBar, FindBarAppearance, FindHighlightColors, Kit, Link,
    LinkVariant, LogView, Spinner,
};

use crate::app::App;
use crate::data::models::{Job, JobLog, LOG_LINES, MergeRequest, PipelineStatus, duration_label};
use crate::data::prefs;
use crate::data::store::{Loadable, Store};
use crate::ui::components::{action_button, filled_mark, reach, rule};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, READING_WIDTH, SEMIBOLD, mono, serif, ui};

/// How tall an open log gets before it scrolls.
const LOG_HEIGHT: f32 = 320.0;
/// The room at a job's end for Retry or Run.
const ACTION_SLOT: f32 = 84.0;
/// How tall a job's line is.
const ROW: f32 = 34.0;

/// Whether the overview has a pipeline to show.
pub fn shows(s: &App, item: &MergeRequest) -> bool {
    item.pipeline.is_some() || s.store.jobs.contains_key(&item.id)
}

/// "Pipeline", "Checks".
fn title(item: &MergeRequest) -> String {
    let noun = item.kind().jobs_noun();
    format!("{}{}", noun[..1].to_uppercase(), &noun[1..])
}

/// The overview's pipeline section: a heading with the tally, then each stage's jobs.
pub fn section(s: &App, p: &Pal, k: &Kit, item: &MergeRequest) -> El {
    let noun = item.kind().jobs_noun();
    let jobs = s.store.jobs.get(&item.id);
    let mut head = row()
        .w_full()
        .pt(22.0)
        .gap(12.0)
        .center_y()
        .child(text(title(item)).font(serif(22.0, SEMIBOLD).lines(1.25)).color(p.text).selectable(true).selection_color(p.selection()));
    if let Some(jobs) = jobs.and_then(Loadable::value).filter(|j| !j.is_empty()) {
        head = head.child(el().grow(1.0)).child(text(tally(jobs)).font(ui(13.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line());
    }
    let body = match jobs {
        None | Some(Loadable::Idle | Loadable::Loading) => {
            row().gap(8.0).center_y().child(Spinner::new().size(14.0).build(k)).child(quiet(p, format!("Loading the {noun}…")))
        }
        Some(Loadable::Failed(message)) => failure(k, format!("Couldn’t load the {noun}: {message}")),
        Some(Loadable::Loaded(jobs)) if jobs.is_empty() => quiet(
            p,
            match item.kind().jobs_noun() {
                "checks" => "No checks ran on the latest commit.".to_string(),
                _ => "The latest pipeline has no jobs.".to_string(),
            },
        ),
        Some(Loadable::Loaded(jobs)) => stages(s, p, k, item, jobs),
    };
    col().key("pipeline").w_full().max_w(READING_WIDTH).pt(44.0).child(rule(p)).child(head).child(body.mt(14.0))
}

fn quiet(p: &Pal, line: String) -> El {
    text(line).font(ui(13.0, 400.0)).color(p.secondary).wrap()
}

/// Something that didn't load, said where it would have shown. It's read out when it comes,
/// without interrupting.
fn failure(k: &Kit, line: String) -> El {
    Callout::danger().description(line).wrap_anywhere().role("status").build(k)
}

/// "1 failed · 2 running · 9 passed": what needs a look first.
fn tally(jobs: &[Job]) -> String {
    let count = |f: &dyn Fn(&Job) -> bool| jobs.iter().filter(|j| f(j)).count();
    let parts = [
        (count(&|j| j.failed_hard()), "failed"),
        (count(&|j| j.status == PipelineStatus::Running), "running"),
        (count(&|j| j.status == PipelineStatus::Pending), "pending"),
        (count(&|j| j.status == PipelineStatus::Manual), "manual"),
        (count(&|j| j.status == PipelineStatus::Success), "passed"),
    ];
    parts.iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}")).collect::<Vec<_>>().join(" · ")
}

/// Each stage's name over its jobs, in the order they run.
fn stages(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, jobs: &[Job]) -> El {
    let mut c = col().w_full().gap(18.0);
    let slot = jobs.iter().any(|j| j.offers_retry() || j.offers_run());
    let mut at = 0;
    while at < jobs.len() {
        let stage = &jobs[at].stage;
        let end = jobs[at..].iter().position(|j| &j.stage != stage).map_or(jobs.len(), |n| at + n);
        let mut list = col().key(format!("stage-{stage}")).w_full().padding(3.0).radius(10.0).border(1.0, p.line);
        for job in &jobs[at..end] {
            list = list.child(job_row(s, p, k, item, job, slot));
        }
        let mut group = col().w_full().gap(8.0);
        if !stage.is_empty() {
            group = group.child(text(stage.clone()).font(ui(12.0, MEDIUM)).color(p.tertiary).single_line());
        }
        c = c.child(group.child(list));
        at = end;
    }
    c
}

/// A job's mark: the pipeline's colours, each status its own shape so colour isn't all it says.
fn mark(p: &Pal, k: &Kit, job: &Job) -> El {
    const SIZE: f32 = 14.0;
    let glyph = match job.status {
        PipelineStatus::Success => filled_mark(&I::DISC, &I::SMALL_CHECK, p.green, p.paper, SIZE),
        PipelineStatus::Failed if job.allow_failure => icon(&I::WARNING, SIZE).color(p.amber),
        PipelineStatus::Failed => icon(&I::EXCLAIM_CIRCLE, SIZE).color(p.red),
        PipelineStatus::Running => Spinner::new().size(SIZE - 1.0).build(k),
        PipelineStatus::Pending => icon(&I::CLOCK, SIZE).color(p.tertiary),
        PipelineStatus::Canceled => icon(&I::CLOSED_CIRCLE, SIZE).color(p.tertiary),
        PipelineStatus::Skipped => icon(&I::DASHED_CIRCLE, SIZE).color(p.tertiary),
        PipelineStatus::Manual => icon(&I::HELD, SIZE).color(p.tertiary),
    };
    el().size(SIZE, SIZE).center().child(glyph).help(status_word(job))
}

fn status_word(job: &Job) -> &'static str {
    match job.status {
        PipelineStatus::Failed if job.allow_failure => "Failed, allowed to fail",
        PipelineStatus::Manual => "Manual: waits for someone to run it",
        status => status.label(),
    }
}

/// What goes at the end of a job's line: how long it ran, and a word where the mark needs one.
fn detail(job: &Job) -> String {
    let time = job.seconds(Utc::now()).map(duration_label);
    let word = match job.status {
        PipelineStatus::Failed if job.allow_failure => Some("allowed to fail"),
        PipelineStatus::Pending => Some("pending"),
        PipelineStatus::Manual => Some("manual"),
        PipelineStatus::Skipped => Some("skipped"),
        PipelineStatus::Canceled => Some("canceled"),
        _ => None,
    };
    match (word, time) {
        (Some(w), Some(t)) => format!("{w} · {t}"),
        (Some(w), None) => w.to_string(),
        (None, Some(t)) => t,
        (None, None) => String::new(),
    }
}

/// One job: its name opens its log (or its page, where there's no log to read here), and a
/// failed one has Retry, a manual one Run.
fn job_row(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, job: &Job, slot: bool) -> El {
    let name_ink = if job.failed_hard() { p.red } else { p.text };
    let title = text(job.name.clone()).font(ui(13.0, MEDIUM)).color(name_ink).single_line().truncate().shrink().min_w(0.0);
    let ends = ends(p, item, job, slot);
    if job.has_log {
        return log_row(s, p, k, item, job, title, ends);
    }
    let mut name = row().key("name").h(ROW).pl(9.0).pr(6.0).gap(9.0).center_y().grow(1.0).shrink().min_w(0.0).radius(7.0).child(mark(p, k, job)).child(title);
    if !job.web_url.is_empty() {
        let url = job.web_url.clone();
        let forge = item.kind().name();
        name = reach(
            p,
            name.role("button")
                .label(format!("Open {} on {forge}", job.name))
                .help(format!("Open on {forge}"))
                .hover_group()
                .hover(p.hover)
                .press(p.hover)
                .child(icon(&I::ARROW_UP_RIGHT, 11.0).color(p.tertiary).group_color(p.text)),
        )
        .on_press(move |_: &mut App, tx: &mut Tx| {
            let _ = tx.open_url(&url);
        });
    }
    col().key(format!("job-{}", job.id)).w_full().child(row().key("line").w_full().gap(8.0).center_y().child(name).children(ends))
}

/// What goes after a job's name: how it ended and how long it took, then Retry or Run.
fn ends(p: &Pal, item: &MergeRequest, job: &Job, slot: bool) -> Vec<El> {
    let mut ends = Vec::new();
    let detail = detail(job);
    if !detail.is_empty() {
        let ink = if job.status == PipelineStatus::Failed && job.allow_failure { p.amber } else { p.tertiary };
        ends.push(text(detail).font(mono(12.0, 400.0).features("'tnum' 1")).color(ink).single_line());
    }
    let action = if job.offers_retry() {
        Some(("retry", &I::REFRESH, "Retry"))
    } else if job.offers_run() {
        Some(("run", &I::PLAY, "Run"))
    } else {
        None
    };
    ends.push(match action {
        Some((verb, glyph, label)) => {
            let (it, j) = (item.clone(), job.clone());
            let b = action_button(p, verb, Some(glyph), label, false, true).label(format!("{label} {}", job.name)).on_press(move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.store.retry_job(&it, &j);
            });
            row().w(ACTION_SLOT).justify_end().child(b.mr(2.0))
        }
        // The times line up in a column: where some line has a button, the others keep its room.
        None if slot => el().w(ACTION_SLOT),
        None => el().w(4.0),
    });
    ends
}

/// A job whose log reads here: its line is the disclosure, and the log opens under it.
fn log_row(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, job: &Job, title: El, ends: Vec<El>) -> El {
    let key = Store::log_key(&item.id, job.id);
    let open = s.store.open_logs.contains(&key);
    let (it, j) = (item.clone(), job.clone());
    let mut line = Collapsible::new(job.name.clone(), open)
        .key(format!("job-{}", job.id))
        // The mark is drawn, not read: its word goes in the name.
        .a11y_label(format!("Log of {} ({})", job.name, status_word(job)))
        .control_size(ControlSize::Small)
        .grow_header()
        .arrow_always()
        .arrow_glyph(&I::CHEVRON_RIGHT)
        .arrow_size(10.0)
        .arrow_color(p.tertiary)
        .radius(7.0)
        .hover_fill(p.hover)
        // The lines sit a hair apart in their card: a ring outside one would run under the next.
        .focus_ring_inset()
        .leading(el().pl(9.0).pr(3.0).child(mark(p, k, job)))
        .title_with(move |_, _| row().h(ROW).center_y().shrink().min_w(0.0).child(title))
        .trailing(row().pl(2.0).gap(8.0).center_y().children(ends))
        .on_toggle_tx(move |s: &mut App, tx: &mut Tx| {
            // Opened and closed often while reading a failure: no motion.
            tx.instant();
            s.store.toggle_log(&it, &j);
        });
    if open {
        line = line.child(log_view(s, p, k, job, &key));
    }
    line.build(k)
}

/// The key of the element a job's open log is in: what a find scrolls and focuses inside.
fn log_scope(job: i64) -> String {
    format!("job-log-{job}")
}

/// In a log's scope: the button that opens its search, the search's field.
const SEARCH: &str = "log-search";
const QUERY: &str = "log-query";
/// And the search's bar.
const FIND: &str = "log-find";
/// And its lines.
const LINES: &str = "log-lines";

/// A job's log under it: the last lines, scrolled to the end, where a failure says why.
fn log_view(s: &App, p: &Pal, k: &Kit, job: &Job, key: &str) -> El {
    let frame = el().key(log_scope(job.id)).w_full().pt(2.0).pb(4.0).px(6.0);
    let body = match s.store.job_logs.get(key) {
        None | Some(Loadable::Idle | Loadable::Loading) => {
            row().padding(12.0).gap(8.0).center_y().child(Spinner::new().size(13.0).build(k)).child(quiet(p, "Loading the log…".into()))
        }
        Some(Loadable::Failed(message)) => return frame.child(failure(k, format!("Couldn’t load the log: {message}"))),
        Some(Loadable::Loaded(log)) => log_card(s, p, k, job, key, log),
    };
    // Clipped, so the find bar and the foot end on the card's corners.
    frame.child(col().w_full().radius(7.0).clip_rounded(7.0).fill(p.well).border(1.0, p.line).child(body))
}

/// What a log's viewer reads where the log has gone: nothing.
static NO_LINES: LazyLock<AnsiLog> = LazyLock::new(AnsiLog::new);

/// The sixteen colours a job writes in, as the theme has them, on the well the log sits in.
fn palette(p: &Pal, k: &Kit) -> AnsiPalette {
    AnsiPalette::from_kit(k).with_default_fg(p.text).with_default_bg(p.well)
}

/// A loaded log: the find bar when it's being searched, its lines, and a foot that says how much
/// of it this is and where the rest reads.
fn log_card(s: &App, p: &Pal, k: &Kit, job: &Job, key: &str, log: &JobLog) -> El {
    let searchable = search_on() && !log.lines.is_empty();
    let find = s.log_finds.get(key).filter(|_| searchable);
    // Each part keyed: the bar comes and goes above the lines, which keep their place.
    let mut c = col().w_full();
    if let Some(find) = find {
        c = c.child(find_bar(k, find, key, job.id));
    }
    let lines = if log.lines.is_empty() { quiet(p, "The log is empty.".into()).px(12.0).py(10.0) } else { log_lines(s, p, k, job, key, log, find) };
    c = c.child(lines.key(LINES));
    if !log.cut && job.web_url.is_empty() && !searchable {
        return c;
    }
    let mut foot = row().key("foot").w_full().h(30.0).px(12.0).gap(12.0).center_y().border_sides([1.0, 0.0, 0.0, 0.0], p.line);
    if log.cut {
        foot = foot.child(text(format!("The last {LOG_LINES} lines")).font(ui(12.0, 400.0)).color(p.tertiary).single_line());
    }
    foot = foot.child(el().grow(1.0));
    if searchable {
        let (at, id) = (key.to_string(), job.id);
        foot = foot.child(
            Button::new("Find")
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .icon(&I::SEARCH)
                .pressed(find.is_some())
                // Escape hands the keyboard back here: Return opens the search again.
                .press_on_return(true)
                .help(if find.is_some() { "Close Find" } else { "Find in this log" })
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    if s.log_finds.remove(&at).is_none() {
                        open_find(s, &at, "");
                        tx.focus_when_shown_in(log_scope(id), QUERY, false);
                    }
                })
                .build(k)
                .key(SEARCH),
        );
    }
    if !job.web_url.is_empty() {
        foot = foot.child(
            Link::new("Open the full log")
                .variant(LinkVariant::Muted)
                .font(ui(12.0, MEDIUM))
                .control_size(ControlSize::Small)
                .trailing_icon(&I::ARROW_UP_RIGHT)
                .href(job.web_url.clone())
                .build(k)
                .key("full-log"),
        );
    }
    c.child(foot)
}

/// The lines themselves: selectable, wrapped to the card, kept at their end as a running job
/// writes more. Only the rows in view are built, each once until it changes.
fn log_lines(s: &App, p: &Pal, k: &Kit, job: &Job, key: &str, log: &JobLog, find: Option<&Find>) -> El {
    let (at, marks, colors) = (key.to_string(), key.to_string(), crate::ui::theme::find_colors(k));
    LogView::new(move |s: &App| s.store.job_logs.get(&at).and_then(Loadable::value).map_or(&*NO_LINES, |log| &log.lines))
        .style(mono(12.0, 400.0).lines(1.5))
        .palette(palette(p, k))
        .wrap(true)
        .stick_bottom(true)
        .max_height(LOG_HEIGHT)
        .pad_x(12.0)
        .pad_y(10.0)
        .plain()
        .label(format!("Log of {}", job.name))
        .active_match_at(find.and_then(Find::active).map(|m| (m.line, m.range.start)))
        // A row is drawn once for this reading of the log and this state of its search. Without
        // the reading, a line of another log with the same number would pass for this one's.
        .highlights_version((log.reading, find.map(|find| find.version)))
        .line_highlights(move |s: &App, line| s.log_finds.get(&marks).map_or_else(Vec::new, |find| find.highlights(line, &colors)))
        .build(s, k)
}

// MARK: Find (experimental)

/// Whether an open log can be searched: Settings → Experimental → Find in job logs.
fn search_on() -> bool {
    prefs::read(|p| p.experimental_log_search)
}

/// A search in one open log: what's typed, and where the log has it. There is one while the
/// log's find bar shows.
pub struct Find {
    pub query: TextEdit,
    /// Where the query is in the log's lines, in reading order.
    matches: Vec<AnsiMatch>,
    /// The match the reader is on.
    at: Option<usize>,
    /// The log the matches were found in: a running job's log is searched again as it grows.
    log: Option<Rc<JobLog>>,
    /// Goes up when the matches or the one the reader is on change: the rows redraw by it.
    version: u64,
}

impl Find {
    fn new(query: &str) -> Find {
        Find { query: TextEdit::new(query), matches: Vec::new(), at: None, log: None, version: 0 }
    }

    /// Finds the query in `log`, without regard to case or accents. The reader stays on the
    /// match they were on when `stay`, as far as there still is one; otherwise goes to the first.
    fn search(&mut self, log: Option<Rc<JobLog>>, stay: bool) {
        self.matches = log.as_ref().map_or_else(Vec::new, |log| log.lines.find_matches(&self.query.text, false));
        let last = self.matches.len().checked_sub(1);
        self.at = last.map(|last| if stay { self.at.unwrap_or(0).min(last) } else { 0 });
        self.log = log;
        self.version += 1;
    }

    /// To the next match, or the one before: around the ends.
    fn step(&mut self, forward: bool) {
        let count = self.matches.len();
        if count == 0 {
            return;
        }
        self.at = Some(match (self.at, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
        });
        self.version += 1;
    }

    fn active(&self) -> Option<&AnsiMatch> {
        self.matches.get(self.at?)
    }

    /// The row of the log's viewer the reader's match is on.
    fn active_row(&self) -> Option<String> {
        self.log.as_ref()?.lines.row_key(self.active()?.line)
    }

    /// The matches on one line of the log, the reader's own marked apart.
    fn highlights(&self, line: usize, colors: &FindHighlightColors) -> Vec<TextHighlight> {
        let from = self.matches.partition_point(|m| m.line < line);
        let on_line = self.matches[from..].iter().take_while(|m| m.line == line);
        on_line.enumerate().map(|(n, m)| colors.highlight(m.range.clone(), self.at == Some(from + n))).collect()
    }
}

/// The searches open in logs, by `Store::log_key`.
pub type Finds = HashMap<String, Find>;

/// Starts a search in the log `key` with `query` typed.
pub fn open_find(s: &mut App, key: &str, query: &str) {
    let mut find = Find::new(query);
    find.search(s.store.job_logs.get(key).and_then(Loadable::value).cloned(), false);
    s.log_finds.insert(key.to_string(), find);
}

/// Moves the search in the log `key` to its next match, or to the one before.
pub fn step_find(s: &mut App, key: &str, forward: bool) {
    if let Some(find) = s.log_finds.get_mut(key) {
        find.step(forward);
    }
}

/// Keeps the searches with their logs: one goes with its log when that closes (or the setting
/// is switched off), and looks again when its log was loaded anew. True when one changed.
pub fn follow(s: &mut App) -> bool {
    if s.log_finds.is_empty() {
        return false;
    }
    let (on, store, count) = (search_on(), &s.store, s.log_finds.len());
    s.log_finds.retain(|key, _| on && store.open_logs.contains(key));
    let mut changed = s.log_finds.len() != count;
    for (key, find) in &mut s.log_finds {
        let log = store.job_logs.get(key).and_then(Loadable::value);
        let same = match (&find.log, log) {
            (Some(was), Some(now)) => Rc::ptr_eq(was, now),
            (None, None) => true,
            _ => false,
        };
        if !same {
            find.search(log.cloned(), true);
            changed = true;
        }
    }
    changed
}

/// The log whose search has the keyboard: its key and its job. The window's own Find commands
/// (find in a review, when that experiment is on) defer to it.
fn focused_find(s: &App, tx: &Tx) -> Option<(String, i64)> {
    let path = tx.focused_path()?;
    if !path.split('/').any(|part| part == FIND) {
        return None;
    }
    s.log_finds.keys().find_map(|key| {
        let job: i64 = key.rsplit('|').next()?.parse().ok()?;
        path.split('/').any(|part| part == log_scope(job)).then(|| (key.clone(), job))
    })
}

/// Find Next and Find Previous with the caret in a log's search: steps that search. False
/// when no log's search has the keyboard.
pub fn step_focused_find(s: &mut App, tx: &mut Tx, forward: bool) -> bool {
    let Some((key, job)) = focused_find(s, tx) else { return false };
    tx.instant();
    step_find(s, &key, forward);
    reveal(s, &key, job, tx);
    true
}

/// Find with the caret in a log's search: selects its query, ready to type over. False when
/// no log's search has the keyboard.
pub fn refocus_find(s: &mut App, tx: &mut Tx) -> bool {
    let Some((key, job)) = focused_find(s, tx) else { return false };
    if let Some(find) = s.log_finds.get_mut(&key) {
        let end = find.query.text.len();
        find.query.set_selection(0, end);
    }
    tx.focus_in(log_scope(job), QUERY, false);
    true
}

/// Scrolls the log to the match the reader is on.
fn reveal(s: &App, key: &str, job: i64, tx: &mut Tx) {
    if let Some(row) = s.log_finds.get(key).and_then(Find::active_row) {
        tx.scroll_into_view_in(log_scope(job), row);
    }
}

/// The bar over a log being searched: the query, how many matches and which one, the steps
/// between them (Return and Shift-Return too), and Close (Escape), which hands the keyboard
/// back to the button that opened it.
fn find_bar(k: &Kit, find: &Find, key: &str, job: i64) -> El {
    let (edit, change, step, close) = (key.to_string(), key.to_string(), key.to_string(), key.to_string());
    FindBar::new(&find.query)
        .appearance(FindBarAppearance::Inline)
        .key(FIND)
        .input_key(QUERY)
        .autofocus()
        .label("Find in this log")
        .placeholder("Find in this log")
        .matches(find.at, find.matches.len())
        .next_shortcut("enter")
        .previous_shortcut("shift+enter")
        .close_shortcut("escape")
        .on_edit_opt(move |s: &mut App| s.log_finds.get_mut(&edit).map(|find| &mut find.query))
        // Typed into and stepped through a key at a time: the log jumps to each match.
        .on_change(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            let log = s.store.job_logs.get(&change).and_then(Loadable::value).cloned();
            if let Some(find) = s.log_finds.get_mut(&change) {
                find.search(log, false);
            }
            reveal(s, &change, job, tx);
        })
        .on_step(move |s: &mut App, forward, tx: &mut Tx| {
            tx.instant();
            step_find(s, &step, forward);
            reveal(s, &step, job, tx);
        })
        .on_close(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.log_finds.remove(&close);
            tx.focus_in(log_scope(job), SEARCH, true);
        })
        .build(k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::prefs::Prefs;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};
    use std::sync::atomic::Ordering;

    fn log() -> Rc<JobLog> {
        Rc::new(JobLog::tail(crate::fixtures::JOB_LOG.as_bytes(), LOG_LINES))
    }

    fn found(find: &Find) -> Vec<&str> {
        let log = find.log.as_ref().expect("a log searched");
        find.matches.iter().map(|m| &log.lines.line(m.line).expect("the match's line").text()[m.range.clone()]).collect()
    }

    #[test]
    fn a_search_finds_every_match_whatever_its_case_and_steps_around_them() {
        let mut find = Find::new("failed");
        find.search(Some(log()), false);
        assert_eq!(found(&find), ["FAILED", "failed", "FAILED", "failed", "failed", "failed"], "in the text, not the codes around it");
        assert_eq!(find.at, Some(0));
        find.step(false);
        assert_eq!(find.at, Some(5), "back from the first is the last");
        find.step(true);
        find.step(true);
        assert_eq!(find.at, Some(1));
        // The reader's match is marked apart from the others on its line.
        let colors = Kit::neutral(true).find_highlight_colors();
        let line = find.matches[1].line;
        let marks = find.highlights(line, &colors);
        assert_eq!(marks, [colors.highlight(find.matches[1].range.clone(), true)]);
        let other = find.highlights(find.matches[0].line, &colors);
        assert_eq!(other, [colors.highlight(find.matches[0].range.clone(), false)]);
        assert!(find.highlights(0, &colors).is_empty(), "a line without the query has no marks");
        // Typing on starts from the first match again; nothing found is nowhere to be.
        find.query = TextEdit::new("no such words");
        find.search(Some(log()), false);
        assert_eq!((find.matches.len(), find.at), (0, None));
        find.step(true);
        assert_eq!(find.at, None);
    }

    #[test]
    fn a_log_read_again_keeps_the_reader_near_their_match() {
        let mut find = Find::new("ok");
        find.search(Some(log()), false);
        let count = find.matches.len();
        assert!(count >= 5, "{count}");
        find.at = Some(count - 1);
        find.search(Some(Rc::new(JobLog::tail(b"ok\nok", LOG_LINES))), true);
        assert_eq!((find.matches.len(), find.at), (2, Some(1)), "held to the matches there are");
    }

    fn settle(rt: &mut Runtime<App>) {
        for _ in 0..20 {
            if !rt.frame(1.0 / 60.0) {
                break;
            }
        }
    }

    /// The window on the fictional pipeline with the failed job's log open, the search setting
    /// `on` or not.
    fn pipeline(on: bool) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs { experimental_log_search: on, ..Default::default() }));
        // Tall enough for the jobs, which sit under the overview, to be in the window.
        let mut rt = crate::window_app().headless_runtime((1240.0, 2300.0), Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_pipeline(s));
        settle(&mut rt);
        rt
    }

    fn press(rt: &mut Runtime<App>, key: &str) {
        let at = rt.find(key).map(|(x, y)| (x + 4.0, y + 4.0)).unwrap_or_else(|| panic!("{key} is on screen"));
        rt.pointer_move(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        settle(rt);
    }

    fn type_in(rt: &mut Runtime<App>, word: &str) {
        for c in word.chars() {
            rt.key(KeyEvent::from(Key::Text(c.to_string())));
        }
        settle(rt);
    }

    fn shown(rt: &Runtime<App>, words: &str) -> bool {
        rt.elements().iter().any(|e| e.text.as_deref() == Some(words))
    }

    /// The log's lines come out of the viewer as the job wrote them, coloured and without codes.
    #[test]
    fn an_open_log_draws_its_lines_in_colour_and_copies_as_plain_text() {
        let _serial = crate::test_support::serial();
        let mut rt = pipeline(false);
        assert!(rt.find(SEARCH).is_none() && rt.find(QUERY).is_none(), "no search without the setting");
        let line = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with("test result: FAILED"))).expect("the log's end shows");
        assert!(!rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains('\u{1b}') || t.contains("section_end"))));
        let (x, y) = (line.rect[0] + 2.0, line.rect[1] + 8.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        for c in ['a', 'c'] {
            rt.key(KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ..Default::default() } });
            rt.frame(1.0 / 60.0);
        }
        let copied = clipboard.text().expect("copying wrote the clipboard").to_string();
        assert!(copied.contains("test settings::caches_per_request ... FAILED\n"), "{copied}");
        assert!(copied.contains("12:01:44.611 ERROR hooks::settings"), "{copied}");
        assert!(!copied.contains('\u{1b}'), "{copied}");
    }

    #[test]
    fn the_search_opens_in_a_log_counts_steps_and_closes_back_to_its_button() {
        let _serial = crate::test_support::serial();
        let mut rt = pipeline(true);
        assert!(rt.find(SEARCH).is_some() && rt.find(QUERY).is_none(), "closed until asked for");
        // One word for it everywhere: the button, its tip and the field say Find, as the commands do.
        let said = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.label);
        assert_eq!(said(&rt, SEARCH).as_deref(), Some("Find"));
        press(&mut rt, SEARCH);
        assert!(rt.find_by_role("textbox", "Find in this log").is_ok());
        assert_eq!(rt.state.log_finds.len(), 1);
        type_in(&mut rt, "failed");
        let key = rt.state.store.open_logs.iter().next().cloned().expect("the open log");
        let find = &rt.state.log_finds[&key];
        assert_eq!((find.query.text.as_str(), find.matches.len(), find.at), ("failed", 6, Some(0)), "the bar takes the typing as it opens");
        assert!(shown(&rt, "1 of 6"), "{:?}", rt.elements().iter().filter_map(|e| e.text.clone()).collect::<Vec<_>>());
        rt.key(KeyEvent::from(Key::Enter));
        settle(&mut rt);
        assert_eq!(rt.state.log_finds[&key].at, Some(1));
        rt.key(KeyEvent { key: Key::Enter, mods: Mods { shift: true, ..Default::default() } });
        rt.key(KeyEvent { key: Key::Enter, mods: Mods { shift: true, ..Default::default() } });
        settle(&mut rt);
        assert_eq!(rt.state.log_finds[&key].at, Some(5), "Shift-Return goes back, around the start");
        assert!(shown(&rt, "6 of 6"));
        // The first match is above what the log shows of its end: stepping to it brings its line in.
        let in_view = |rt: &Runtime<App>| {
            let elements = rt.elements();
            let lines = elements.iter().find(|e| e.key.as_deref() == Some(LINES)).expect("the log's lines").rect;
            let first = elements.iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with("test settings::caches_per_request")));
            first.is_some_and(|e| e.rect[1] >= lines[1] && e.rect[1] + e.rect[3] <= lines[1] + lines[3])
        };
        assert!(!in_view(&rt), "the log is at its end");
        rt.key(KeyEvent::from(Key::Enter));
        settle(&mut rt);
        assert_eq!(rt.state.log_finds[&key].at, Some(0), "on from the last is the first");
        assert!(in_view(&rt));
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);
        assert!(rt.state.log_finds.is_empty() && rt.find(QUERY).is_none(), "Escape closes it");
        assert!(rt.presented_focus_key().is_some_and(|k| k.ends_with(SEARCH)), "{:?}", rt.presented_focus_key());
        assert!(rt.state.store.open_logs.contains(&key), "and leaves the log open");
    }

    /// Off macOS, where `on_key` answers to a command's keys; on macOS the menu bar carries them.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn find_next_and_previous_step_a_logs_search_whatever_find_in_a_review_is_set_to() {
        let _serial = crate::test_support::serial();
        let mut rt = pipeline(true);
        assert!(!crate::ui::detail::find::enabled(), "only the log's search is switched on");
        press(&mut rt, SEARCH);
        type_in(&mut rt, "failed");
        let key = rt.state.store.open_logs.iter().next().cloned().expect("the open log");
        assert_eq!(rt.state.log_finds[&key].at, Some(0));
        let g = |shift: bool| KeyEvent { key: Key::Text(if shift { "G" } else { "g" }.into()), mods: Mods { ctrl: true, shift, ..Default::default() } };
        rt.key(g(false));
        settle(&mut rt);
        assert_eq!(rt.state.log_finds[&key].at, Some(1), "Ctrl+G goes to the next match");
        rt.key(g(true));
        rt.key(g(true));
        settle(&mut rt);
        assert_eq!(rt.state.log_finds[&key].at, Some(5), "and Ctrl+Shift+G back, around the start");
    }

    #[test]
    fn a_search_goes_with_its_log_and_with_the_setting() {
        let _serial = crate::test_support::serial();
        let mut rt = pipeline(true);
        let key = rt.state.store.open_logs.iter().next().cloned().expect("the open log");
        rt.update(|s, _| open_find(s, &key, "error"));
        settle(&mut rt);
        assert!(rt.find(QUERY).is_some());
        // A running job's log arrives again, longer: the search is made in the new one.
        let longer = format!("{}one more error\n", crate::fixtures::JOB_LOG);
        let was = rt.state.log_finds[&key].matches.len();
        rt.update(|s, _| {
            s.store.job_logs.insert(key.clone(), Loadable::Loaded(Rc::new(JobLog::tail(longer.as_bytes(), LOG_LINES))));
            assert!(follow(s));
            assert!(!follow(s), "once per log");
        });
        assert_eq!(rt.state.log_finds[&key].matches.len(), was + 1);
        prefs::set_ephemeral(Some(Prefs::default()));
        rt.update(|s, _| {
            assert!(follow(s));
        });
        settle(&mut rt);
        assert!(rt.state.log_finds.is_empty() && rt.find(QUERY).is_none() && rt.find(SEARCH).is_none(), "off, it is as it was");
    }
}
