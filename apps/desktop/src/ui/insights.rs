use chrono::{DateTime, Local};
use rune::{Color, El, ScrollSpec, TextStyle, Tx, col, el, row, text};
use rune_kit::{BarChart, Dialog, Kit, LineChart};

use crate::app::App;
use crate::data::insights::{self, Age, Ages, Asked, Authors, Pace, Standings};
use crate::data::mine::Standing;
use crate::data::models::Date;
use crate::data::prefs;
use crate::data::store::{self, QueueMode, Store};
use crate::ui::components::{ChromeButton, action_button};
use crate::ui::icons as I;
use crate::ui::overlay;
use crate::ui::theme::{LineHeight, MEDIUM, Pal, SEMIBOLD, serif, ui};

const WIDTH: f32 = 800.0;
const PAD: f32 = 28.0;
const CLAIM_WIDTH: f32 = 264.0;
const PLOT_HEIGHT: f32 = 104.0;
const MOST_AUTHORS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chart {
    Ages,
    Authors,
    Mine,
    Pace,
}

impl Chart {
    fn key(self) -> &'static str {
        match self {
            Chart::Ages => "insights-ages",
            Chart::Authors => "insights-authors",
            Chart::Mine => "insights-mine",
            Chart::Pace => "insights-pace",
        }
    }
}

#[derive(Default)]
pub struct Sheet {
    pub hover: Option<(Chart, usize)>,
}

fn enabled() -> bool {
    prefs::read(|p| p.experimental_insights)
}

pub fn is_open(s: &App) -> bool {
    s.insights.is_some() && enabled()
}

pub fn show(s: &mut App, tx: &mut Tx) {
    if !enabled() {
        s.store.show("Turn on Insights in Settings → Experimental.");
        return;
    }
    crate::ui::settings::close(s, tx);
    tx.animated();
    s.insights = Some(Sheet::default());
    tx.focus_when_shown("close-insights", false);
}

fn close(s: &mut App, _: &mut Tx) {
    s.insights = None;
}

struct Reading {
    noun: &'static str,
    account: &'static str,
    updated: Option<Date>,
    ages: Ages,
    who: Authors,
    snoozed: usize,
    mine: Standings,
    mine_error: Option<String>,
    unloaded: Option<String>,
    window: i64,
    pace: Option<Pace>,
}

fn read(store: &Store, now: &DateTime<Local>) -> Reading {
    let waiting = store.items(QueueMode::ToReview);
    let asked: Vec<Asked> = waiting.iter().map(|item| Asked { item, since: store.came_back_at(item).map_or(item.requested_at, |(at, _)| at) }).collect();
    let standings: Vec<Standing> = store.items(QueueMode::Mine).iter().map(|m| store.status_of(m).standing).collect();
    let window = prefs::read(|p| p.done_days);
    let as_of = store.last_refreshed().map_or(*now, |at| at.with_timezone(&Local));
    let reviews = store.open().iter().chain(store.done()).filter_map(|m| m.my_review_at);
    let empty = store.open().is_empty() && store.done().is_empty() && store.items(QueueMode::Mine).is_empty();
    let unloaded = (store.last_refreshed().is_none() && empty).then(|| match store.error() {
        Some(error) => format!("The {} queue couldn’t be loaded: {}.", store.forge.name(), error.trim_end_matches('.')),
        None => format!("The {} queue hasn’t loaded yet, so there is nothing to count.", store.forge.name()),
    });
    Reading {
        noun: store.forge.noun(),
        account: store.forge.name(),
        updated: store.last_refreshed(),
        ages: insights::ages(&asked, now),
        who: insights::authors(&asked, MOST_AUTHORS),
        snoozed: store.open().iter().filter(|m| store.is_held(m) && store.turn_of(m).to_review()).count(),
        mine: insights::standings(&standings),
        mine_error: store.mine_error().map(str::to_string),
        unloaded,
        window,
        pace: insights::pace(reviews, window, &as_of),
    }
}

fn updated(at: Date) -> String {
    match store::relative(at).as_str() {
        "now" => "updated just now".into(),
        ago => format!("updated {ago}"),
    }
}

fn included(r: &Reading) -> String {
    let noun = r.noun;
    let mut out = match r.updated {
        Some(at) => format!("Counted from the {} queue Mrow already holds, {}. Nothing more is fetched and nothing is estimated.", r.account, updated(at)),
        None => format!("Counted from the {} queue Mrow already holds. Nothing more is fetched and nothing is estimated.", r.account),
    };
    if r.ages.total() > 0 {
        out.push_str(&format!(" A wait runs in calendar days from the last time you were asked, or from when the {noun} came back after your review."));
    }
    match r.ages.guessed {
        0 => {}
        1 => out.push_str(" One has no request date, so its wait runs from when it was opened."),
        n => out.push_str(&format!(" {n} have no request date, so their wait runs from when they were opened.")),
    }
    match r.snoozed {
        0 => {}
        1 => out.push_str(&format!(" One snoozed {noun} is left out.")),
        n => out.push_str(&format!(" {n} snoozed {noun}s are left out.")),
    }
    if r.pace.as_ref().is_some_and(|p| p.total() > 0) {
        out.push_str(&format!(
            " Each {noun} sits on the day of your latest review of it, so a second round moves it instead of adding one. Finished {noun}s are loaded {} days back (Settings → Queue), which is as far as the days go.",
            r.window
        ));
    }
    out
}

fn now() -> DateTime<Local> {
    #[cfg(test)]
    if let Some(at) = tests::NOW.get() {
        return at.with_timezone(&Local);
    }
    Local::now()
}

pub fn sheet(s: &App, p: &Pal, k: &Kit, sheet: &Sheet) -> Vec<El> {
    let r = read(&s.store, &now());
    let subtitle = match r.updated {
        Some(at) => format!("{} · {}", r.account, updated(at)),
        None => r.account.to_string(),
    };
    let head = row()
        .w_full()
        .px(PAD)
        .pt(20.0)
        .pb(16.0)
        .items_start()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .child(text("Insights").font(serif(20.0, SEMIBOLD)).color(p.text).single_line())
                .child(text(subtitle).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line()),
        )
        .child(ChromeButton::new("close-insights", "Close").icon(&I::CLOSE, 13.0).build(p).on_press(close));

    let hovered = |chart: Chart| sheet.hover.filter(|(c, _)| *c == chart).map(|(_, i)| i);
    let names = names_width(k, &r);
    let mut page = col().key("insights-page").w_full().shrink().min_h(0.0).px(PAD).scroll(ScrollSpec { stick_bottom: false });
    if let Some(why) = &r.unloaded {
        page = page.child(rune::rule(1.0, p.line)).child(waiting_for_queue(p, why));
        return overlay::sheet(k, Dialog::new("insights", "Insights").content_key("insights").width(WIDTH).fit().child(head).child(page).on_close_tx(close));
    }
    for part in
        [waiting(p, k, &r), who(p, k, &r, hovered(Chart::Authors), names), mine(p, k, &r, hovered(Chart::Mine), names), pace(p, k, &r, hovered(Chart::Pace))]
            .into_iter()
            .flatten()
    {
        page = page.child(rune::rule(1.0, p.line)).child(part);
    }
    page = page.child(colophon(p, &r));

    overlay::sheet(k, Dialog::new("insights", "Insights").content_key("insights").width(WIDTH).fit().child(head).child(page).on_close_tx(close))
}

fn waiting_for_queue(p: &Pal, why: &str) -> El {
    row()
        .key("insights-unloaded")
        .role("status")
        .w_full()
        .pt(18.0)
        .pb(PAD)
        .child(text(why.to_string()).font(serif(16.0, 400.0).lines(1.4)).color(p.text).wrap().max_w(560.0))
}

fn section(p: &Pal, key: &str, about: &str, finding: String, note: Option<String>, follow: Option<El>, evidence: Option<El>) -> El {
    let mut claim = col()
        .gap(6.0)
        .child(text(about.to_string()).font(ui(12.0, MEDIUM)).color(p.tertiary).single_line())
        .child(text(finding).font(serif(16.0, 400.0).lines(1.4)).color(p.text).wrap().selectable(true).selection_color(p.selection()));
    if let Some(note) = note {
        claim = claim.child(text(note).font(ui(12.0, 400.0).lines(1.45)).color(p.secondary).wrap().pt(2.0));
    }
    if let Some(follow) = follow {
        claim = claim.child(row().pt(6.0).child(follow));
    }
    let line = row().key(key.to_string()).w_full().gap(32.0).items_start().pt(18.0).pb(22.0);
    match evidence {
        Some(chart) => line.child(claim.w(CLAIM_WIDTH)).child(col().grow(1.0).min_w(0.0).child(chart)),
        None => line.child(claim.max_w(560.0)),
    }
}

fn whole(v: f32) -> String {
    format!("{v:.0}")
}

fn spoken(about: &str, finding: &str) -> String {
    format!("{about}. {finding}")
}

fn figures<N: std::fmt::Display>(pairs: impl IntoIterator<Item = (N, usize)>) -> String {
    pairs.into_iter().map(|(name, n)| format!("{name} {n}")).collect::<Vec<_>>().join(", ")
}

fn chart_font(k: &Kit) -> TextStyle {
    let font = k.ty.small.lh(k.text_size(16.0));
    if font.features.is_empty() { font.features("'tnum' 1") } else { font }
}

fn width_of(k: &Kit, words: &str) -> f32 {
    rune::text::measure(words, &[], chart_font(k), None).0
}

fn names_width(k: &Kit, r: &Reading) -> f32 {
    let people = r.who.top.iter().map(|a| a.person.name.as_str());
    let standings = r.mine.counts.iter().map(|(standing, _)| standing.label());
    people.chain(standings).map(|name| width_of(k, name)).fold(0.0, f32::max)
}

/// `names` with the widest padded out to `width`. The kit sizes a chart's name column to its
/// widest name and takes no width, so two charts one over the other start their bars at two
/// different places; spaces that don't break, then hair spaces, bring the narrower column to
/// within a point of the other. A screen reader reads the name as it was.
fn padded(k: &Kit, mut names: Vec<String>, width: f32) -> Vec<String> {
    let widest = names.iter().enumerate().map(|(i, name)| (i, width_of(k, name))).max_by(|a, b| a.1.total_cmp(&b.1));
    let Some((at, mut now)) = widest else { return names };
    for space in ['\u{a0}', '\u{200a}'] {
        loop {
            let longer = format!("{}{space}", names[at]);
            let then = width_of(k, &longer);
            if then > width + 0.25 || then <= now {
                break;
            }
            (names[at], now) = (longer, then);
        }
    }
    names
}

const COUNT_GAP: f32 = 2.0;

/// The kit's upright bars with each count printed over its bar, as its bars on their side print
/// theirs: a count nobody has to hover for. The kit draws no such label, so they're laid over
/// its plot, found where the last layout put it (so they follow whatever width its axis takes).
/// They draw and nothing more: the pointer goes through them to the chart.
fn counted(p: &Pal, k: &Kit, key: &str, chart: El, counts: &[usize], top: usize, marks: &[usize]) -> El {
    let font = chart_font(k);
    let room = font.line_height + COUNT_GAP;
    let outer = format!("{key}-counted");
    let mut wrap = el().key(outer.clone()).w_full().pt(room).child(chart);
    if let (Some(wrap_at), Some(plot)) = (rune::memo::layout(&outer), rune::memo::layout(&format!("{key}-plot"))) {
        // The kit's bars stand in the middle 70% of their bands, from the plot's foot.
        let band = plot[2] / counts.len().max(1) as f32;
        for &i in marks.iter().filter(|&&i| i < counts.len()) {
            let tall = counts[i] as f32 / top.max(1) as f32 * plot[3];
            let (x, y) = (plot[0] - wrap_at[0] + (i as f32 + 0.15) * band, plot[1] - wrap_at[1] + plot[3] - tall);
            let at = [x - MARK_EDGE, y - MARK_EDGE, 0.7 * band + 2.0 * MARK_EDGE, tall + MARK_EDGE];
            wrap = wrap.child(mark(format!("{key}-mark-{i}"), at, p.accent));
        }
        let mut labels =
            row().key(format!("{key}-counts")).absolute(plot[0] - wrap_at[0], plot[1] - wrap_at[1] - room).w(plot[2]).h(plot[3] + room).inert().a11y_hidden();
        for (i, &count) in counts.iter().enumerate() {
            let clear = (1.0 - count as f32 / top.max(1) as f32) * plot[3];
            let label = text(count.to_string()).key(format!("{key}-count-{i}")).font(font).color(k.c.text_base).single_line();
            labels = labels.child(col().w_frac(1.0 / counts.len().max(1) as f32).h_full().items_center().child(el().h(clear)).child(label));
        }
        wrap = wrap.child(labels);
    }
    wrap
}

/// The colour the charts draw their numbers in: a neutral ink. Clay means unread, pending and
/// action, so a chart keeps it for the part its sentence is about (`insights`' `marks`), laid
/// over the ink where the last layout put the bar or the point. The kit's charts take one
/// colour for a whole series, which is why the mark is Mrow's own.
fn ink(p: &Pal) -> Color {
    p.secondary
}

const MARK_EDGE: f32 = 0.5;

fn mark(key: String, at: [f32; 4], color: Color) -> El {
    el().key(key).absolute(at[0], at[1]).w(at[2]).h(at[3]).fill(color).inert().a11y_hidden()
}

/// The room between a bar on its side and the count at its row's end, as the kit sets it.
const VALUE_GAP: f32 = 6.0;

/// The kit's bars on their side with the rows in `marks` drawn in clay. A row is its bar, then
/// its count at the row's end: the bar's room is the row less the count, and the bar itself
/// the middle 70% of the row's height. With another row under the pointer the kit thins every
/// other bar to 45%, and so does a mark, mixed with the sheet's surface so that the thinned
/// ink under it doesn't show through.
fn marked(p: &Pal, k: &Kit, key: &str, chart: El, counts: &[usize], most: usize, marks: &[usize], hovered: Option<usize>) -> El {
    let outer = format!("{key}-marked");
    let mut wrap = el().key(outer.clone()).w_full().child(chart);
    let Some(wrap_at) = rune::memo::layout(&outer) else { return wrap };
    for &i in marks.iter().filter(|&&i| i < counts.len()) {
        let Some(line) = rune::memo::layout(&format!("{key}-band-{i}")) else { continue };
        let room = line[2] - VALUE_GAP - width_of(k, &counts[i].to_string());
        let long = counts[i] as f32 / most.max(1) as f32 * room.max(0.0);
        let at = [line[0] - wrap_at[0], line[1] - wrap_at[1] + 0.15 * line[3] - MARK_EDGE, long + MARK_EDGE, 0.7 * line[3] + 2.0 * MARK_EDGE];
        let thinned = hovered.is_some_and(|h| h != i && h < counts.len());
        wrap = wrap.child(mark(format!("{key}-mark-{i}"), at, if thinned { mixed(p.elevated, p.accent, 0.45) } else { p.accent }));
    }
    wrap
}

fn mixed(under: Color, over: Color, share: f32) -> Color {
    let encoded = |v: f32| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let mix = |a: f32, b: f32| linear(encoded(a) + (encoded(b) - encoded(a)) * share);
    Color { r: mix(under.r, over.r), g: mix(under.g, over.g), b: mix(under.b, over.b), a: 1.0 }
}

const POINT: f32 = 9.0;

fn pointed(p: &Pal, key: &str, chart: El, days: &[usize], top: usize, marks: &[usize]) -> El {
    let outer = format!("{key}-pointed");
    let mut wrap = el().key(outer.clone()).w_full().child(chart);
    if let (Some(wrap_at), Some(plot)) = (rune::memo::layout(&outer), rune::memo::layout(&format!("{key}-plot"))) {
        for &i in marks.iter().filter(|&&i| i < days.len()) {
            let x = plot[0] - wrap_at[0] + (i as f32 + 0.5) / days.len() as f32 * plot[2];
            let y = plot[1] - wrap_at[1] + (1.0 - days[i] as f32 / top.max(1) as f32) * plot[3];
            let dot = el().key(format!("{key}-mark-{i}")).absolute(x - POINT / 2.0, y - POINT / 2.0).size(POINT, POINT).radius(POINT / 2.0);
            wrap = wrap.child(dot.fill(p.accent).border(1.5, p.elevated).inert().a11y_hidden());
        }
    }
    wrap
}

fn hover(chart: Chart) -> impl Fn(&mut App, Option<usize>) + 'static {
    move |s: &mut App, at: Option<usize>| {
        let Some(sheet) = &mut s.insights else { return };
        match at {
            Some(i) => sheet.hover = Some((chart, i)),
            None if sheet.hover.is_some_and(|(c, _)| c == chart) => sheet.hover = None,
            None => {}
        }
    }
}

fn waiting(p: &Pal, k: &Kit, r: &Reading) -> Option<El> {
    let about = "Waiting on you";
    let Some(finding) = r.ages.headline(r.noun) else {
        return Some(section(p, "insights-waiting", about, "Nothing is waiting on your review.".into(), None, None, None));
    };
    let top = insights::axis_top(r.ages.counts.iter().copied().max().unwrap_or(0));
    let chart = BarChart::new(Chart::Ages.key())
        .label(spoken(about, &finding))
        .bars(Age::ALL.iter().zip(r.ages.counts).map(|(age, n)| (age.label(), n as f32)))
        .range(0.0, top as f32)
        .height(PLOT_HEIGHT)
        .color(ink(p))
        .format(whole)
        .build(k)
        .description(figures(Age::ALL.iter().map(|age| age.label()).zip(r.ages.counts)));
    let chart = counted(p, k, Chart::Ages.key(), chart.instant_changes(), &r.ages.counts, top, &r.ages.marks());
    Some(section(p, "insights-waiting", about, finding, None, None, Some(chart)))
}

fn who(p: &Pal, k: &Kit, r: &Reading, hovered: Option<usize>, names: f32) -> Option<El> {
    let about = "Who is waiting";
    let finding = r.who.headline(r.noun)?;
    let most = r.who.top.first().map_or(0, |a| a.count);
    let people = padded(k, r.who.top.iter().map(|a| a.person.name.clone()).collect(), names);
    let chart = BarChart::new(Chart::Authors.key())
        .label(spoken(about, &finding))
        .bars(people.into_iter().zip(r.who.top.iter().map(|a| a.count as f32)))
        .horizontal()
        .range(0.0, most as f32)
        .color(ink(p))
        .format(whole)
        .hovered(hovered)
        .on_hover(hover(Chart::Authors))
        .build(k)
        .description(figures(r.who.top.iter().map(|a| (a.person.name.as_str(), a.count))));
    let counts: Vec<usize> = r.who.top.iter().map(|a| a.count).collect();
    let chart = marked(p, k, Chart::Authors.key(), chart.instant_changes(), &counts, most, &r.who.marks(), hovered);
    let follow = r.who.leader().map(|leader| {
        let username = leader.person.username.clone();
        action_button(p, "insights-show-leader", None, &format!("Show {}’s in To review", leader.first_name()), false, true).on_press(
            move |s: &mut App, tx: &mut Tx| {
                tx.animated();
                s.insights = None;
                s.store.author_filter = Some(username.clone());
                s.store.set_mode(QueueMode::ToReview);
            },
        )
    });
    Some(section(p, "insights-who", about, finding, r.who.rest_line(), follow, Some(chart)))
}

fn mine(p: &Pal, k: &Kit, r: &Reading, hovered: Option<usize>, names: f32) -> Option<El> {
    let about = "Your own";
    let Some(finding) = r.mine.headline(r.noun) else {
        let missing = match &r.mine_error {
            Some(error) => format!("Your own {}s couldn’t be loaded: {}.", r.noun, error.trim_end_matches('.')),
            None => format!("You have no open {}s.", r.noun),
        };
        return Some(section(p, "insights-mine-row", about, missing, None, None, None));
    };
    let most = r.mine.counts.iter().map(|(_, n)| *n).max().unwrap_or(0);
    let standings = padded(k, r.mine.counts.iter().map(|(standing, _)| standing.label().to_string()).collect(), names);
    let chart = BarChart::new(Chart::Mine.key())
        .label(spoken(about, &finding))
        .bars(standings.into_iter().zip(r.mine.counts.iter().map(|(_, n)| *n as f32)))
        .horizontal()
        .range(0.0, most as f32)
        .color(ink(p))
        .format(whole)
        .hovered(hovered)
        .on_hover(hover(Chart::Mine))
        .build(k)
        .description(figures(r.mine.counts.iter().map(|(standing, n)| (standing.label(), *n))));
    let counts: Vec<usize> = r.mine.counts.iter().map(|(_, n)| *n).collect();
    let chart = marked(p, k, Chart::Mine.key(), chart.instant_changes(), &counts, most, &r.mine.marks(), hovered);
    Some(section(p, "insights-mine-row", about, finding, None, None, Some(chart)))
}

fn pace(p: &Pal, k: &Kit, r: &Reading, hovered: Option<usize>) -> Option<El> {
    let about = "Your reviews, day by day";
    let Some(pace) = &r.pace else {
        let days = if r.window == 1 { "one day".to_string() } else { format!("{} days", r.window) };
        let short = format!("Finished {}s are loaded {days} back, too few to draw a pace from. Settings → Queue sets how far Done looks.", r.noun);
        return Some(section(p, "insights-pace-row", about, short, None, None, None));
    };
    let Some(finding) = pace.headline(r.noun) else {
        let none = format!("None of the loaded {}s has a review of yours in the last {} days.", r.noun, pace.days.len());
        return Some(section(p, "insights-pace-row", about, none, None, None, None));
    };
    let most = pace.days.iter().map(|(_, n)| *n).max().unwrap_or(0);
    let chart = LineChart::new(Chart::Pace.key())
        .label(spoken(about, &finding))
        .labels(pace.days.iter().map(|(day, _)| day.format("%a %-d %b").to_string()))
        // Few enough to sit apart before the plot has been measured; every day is in the readout.
        .max_x_labels(5)
        .series_colored("Reviewed", pace.days.iter().map(|(_, n)| *n as f32).collect::<Vec<f32>>(), ink(p))
        .range(0.0, insights::axis_top(most) as f32)
        .height(PLOT_HEIGHT)
        .format(whole)
        .hovered(hovered)
        .on_hover(hover(Chart::Pace))
        .build(k);
    // The line gives a day's number only under the pointer, so the ones worth knowing are
    // printed under it: the most and the fewest in a day, and the last day's.
    let fewest = pace.days.iter().map(|(_, n)| *n).min().unwrap_or(0);
    let last = pace.days.last().map(|(day, n)| (day.format("%a %-d %b").to_string(), *n));
    let said: Vec<(String, usize)> = [("Most in a day".to_string(), most), ("Fewest".to_string(), fewest)].into_iter().chain(last).collect();
    let font = chart_font(k);
    let mut printed = row().key("insights-pace-figures").w_full().gap(16.0).center_y().a11y_hidden();
    for (name, n) in &said {
        let pair = row()
            .gap(5.0)
            .child(text(name.clone()).font(font).color(k.c.text_weak).single_line())
            .child(text(n.to_string()).font(font).color(k.c.text_base).single_line());
        printed = printed.child(pair);
    }
    let chart = chart.instant_changes().description(figures(said));
    let days: Vec<usize> = pace.days.iter().map(|(_, n)| *n).collect();
    let chart = pointed(p, Chart::Pace.key(), chart, &days, insights::axis_top(most), &pace.marks());
    Some(section(p, "insights-pace-row", about, finding, None, None, Some(col().w_full().gap(8.0).child(chart).child(printed))))
}

fn colophon(p: &Pal, r: &Reading) -> El {
    col()
        .key("insights-colophon")
        .w_full()
        .pb(PAD)
        .gap(3.0)
        .child(rune::rule(1.0, p.line))
        .child(text("What’s included").font(ui(12.0, MEDIUM)).color(p.text).single_line().pt(10.0))
        .child(text(included(r)).font(ui(12.5, 400.0).lines(1.45)).color(p.secondary).wrap().max_w(540.0).selectable(true).selection_style(p.quiet_selection()))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Key, KeyEvent, Runtime};

    use super::*;
    use crate::data::forge::Forge;
    use crate::data::prefs::Prefs;

    thread_local! {
        pub(super) static NOW: std::cell::Cell<Option<Date>> = const { std::cell::Cell::new(None) };
    }

    struct Clock;

    impl Drop for Clock {
        fn drop(&mut self) {
            NOW.set(None);
        }
    }

    fn at(instant: Date) -> Clock {
        NOW.set(Some(instant));
        Clock
    }

    fn noon() -> Date {
        chrono::TimeZone::with_ymd_and_hms(&chrono::Utc, 2026, 12, 16, 12, 0, 0).unwrap()
    }

    fn scene_fixed(s: &mut App) {
        use chrono::Duration;
        crate::scene_insights(s);
        let (hour, day) = (Duration::hours(1), Duration::days(1));
        let waits = [
            ("226", hour),
            ("221", hour),
            ("223", day + hour * 12),
            ("205", day * 4 + hour * 12),
            ("199", day * 5 + hour * 12),
            ("162", day * 10),
            ("118", day * 20),
        ];
        let reviews = [("207", day * 2), ("203", day * 2), ("201", day * 2), ("198", day * 5), ("196", day * 8)];
        let account = s.store.accounts.get_mut(&Forge::Gitlab).expect("the fixture's GitLab");
        account.last_refreshed = Some(noon());
        account.open.retain(|m| waits.iter().any(|(iid, _)| m.iid == *iid));
        account.done.retain(|m| reviews.iter().any(|(iid, _)| m.iid == *iid));
        assert_eq!((account.open.len(), account.done.len()), (waits.len(), reviews.len()), "the fixture still has these requests");
        for m in &mut account.open {
            let asked = noon() - waits.iter().find(|(iid, _)| m.iid == *iid).unwrap().1;
            (m.requested_at, m.first_requested_at, m.created_at, m.updated_at) = (asked, asked, asked, asked);
            (m.my_review_at, m.pushed_since_review) = (None, None);
        }
        for m in &mut account.done {
            m.my_review_at = Some(noon() - reviews.iter().find(|(iid, _)| m.iid == *iid).unwrap().1);
        }
    }

    fn settle(rt: &mut Runtime<App>) {
        for _ in 0..40 {
            if !rt.frame(1.0 / 60.0) {
                break;
            }
        }
    }

    fn window(scene: fn(&mut App)) -> Runtime<App> {
        window_sized(scene, (1240.0, 820.0))
    }

    fn window_sized(scene: fn(&mut App), size: (f32, f32)) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime(size, Env::new(true, 1.0));
        rt.update(move |s, _| scene(s));
        settle(&mut rt);
        rt
    }

    fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is on screen")).rect
    }

    fn labels(rt: &Runtime<App>, key: &str) -> Vec<String> {
        rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with(key))).filter_map(|e| e.label.clone()).collect()
    }

    fn middle(rt: &Runtime<App>, key: &str) -> (f32, f32) {
        let rect = rect(rt, key);
        (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
    }

    #[test]
    fn the_command_does_nothing_until_the_experiment_is_on() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        rt.update(|s, tx| show(s, tx));
        settle(&mut rt);
        assert!(rt.state.insights.is_none());
        assert!(rt.find("insights").is_none());
        let said: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
        assert!(said.iter().any(|t| t == "Turn on Insights in Settings → Experimental."), "{said:?}");
        assert!(!crate::ui::actions::listed(&rt.state).iter().any(|c| c.id == "insights"), "the palette leaves it out");

        prefs::update(|p| p.experimental_insights = true);
        assert!(crate::ui::actions::listed(&rt.state).iter().any(|c| c.id == "insights"));
        rt.update(|s, tx| show(s, tx));
        settle(&mut rt);
        assert!(rt.find("insights").is_some());
        prefs::update(|p| p.experimental_insights = false);
        rt.update(|_, _| {});
        settle(&mut rt);
        assert!(rt.find("insights").is_none());
        assert!(!is_open(&rt.state));
    }

    #[test]
    fn a_chart_is_ink_but_for_what_its_sentence_is_about() {
        let _serial = crate::test_support::serial();
        let _clock = at(noon());
        let rt = window_sized(scene_fixed, (1240.0, 1100.0));
        let p = Pal::new(true);
        let r = read(&rt.state.store, &now());
        let near = |a: Color, b: Color| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() + (a.a - b.a).abs() < 0.004;
        assert!(!near(ink(&p), p.accent));
        let marks = |chart: Chart| -> Vec<(usize, rune::ElementInfo)> {
            let lead = format!("{}-mark-", chart.key());
            let found = rt.elements().into_iter().filter_map(|e| Some((e.key.as_deref()?.strip_prefix(&lead)?.parse().ok()?, e)));
            found.collect()
        };
        let places = |chart: Chart| marks(chart).iter().map(|(i, _)| *i).collect::<Vec<usize>>();
        assert_eq!((r.ages.total(), r.ages.stale(), r.who.top[0].count, r.who.runner_up), (7, 4, 2, 1));
        let pace = r.pace.as_ref().expect("a pace");
        let busiest = (noon() - chrono::Duration::days(2)).with_timezone(&Local).date_naive();
        assert_eq!((pace.total(), pace.busiest()), (5, Some((busiest, 3))), "three of five reviews on one day, wherever midnight falls");
        assert_eq!(places(Chart::Ages), [2, 3, 4]);
        assert_eq!(places(Chart::Authors), [0]);
        assert_eq!(places(Chart::Mine), r.mine.marks());
        assert_eq!(places(Chart::Pace), [pace.days.iter().position(|(day, _)| *day == busiest).expect("the day is in the window")]);
        assert_eq!((places(Chart::Ages), places(Chart::Authors), places(Chart::Pace)), (r.ages.marks(), r.who.marks(), pace.marks()));
        assert!(!marks(Chart::Mine).is_empty(), "the fixture's own requests have some that are my move, at any hour");
        for chart in [Chart::Ages, Chart::Authors, Chart::Mine, Chart::Pace] {
            for (i, mark) in marks(chart) {
                assert!(near(mark.fill, p.accent) && mark.inert, "{chart:?} {i}: clay, and nothing to press: {:?}", mark.fill);
            }
        }

        let plot = rect(&rt, "insights-ages-plot");
        let top = insights::axis_top(r.ages.counts.iter().copied().max().unwrap_or(0));
        for (i, mark) in marks(Chart::Ages) {
            let band = rect(&rt, &format!("insights-ages-band-{i}"));
            let at = mark.rect;
            assert!(at[0] > band[0] && at[0] + at[2] < band[0] + band[2], "{i}: inside its band: {at:?} in {band:?}");
            assert!((at[1] + at[3] - (plot[1] + plot[3])).abs() < 0.01, "{i}: it stops at the axis: {at:?}");
            let tall = r.ages.counts[i] as f32 / top as f32 * plot[3];
            assert!((at[3] - tall - MARK_EDGE).abs() < 0.01, "{i}: {} of {top} is {tall} tall, drawn {}", r.ages.counts[i], at[3]);
        }
        let (_, leader) = marks(Chart::Authors).remove(0);
        let row = rect(&rt, "insights-authors-band-0");
        assert!((leader.rect[0] - row[0]).abs() < 0.01 && leader.rect[1] > row[1] && leader.rect[1] + leader.rect[3] < row[1] + row[3]);
        let k = p.kit();
        let ends = row[0] + row[2] - VALUE_GAP - width_of(&k, &r.who.top[0].count.to_string());
        assert!((leader.rect[0] + leader.rect[2] - ends - MARK_EDGE).abs() < 0.01, "{:?} ends at {ends}", leader.rect);
        let (day, dot) = marks(Chart::Pace).remove(0);
        let band = rect(&rt, &format!("insights-pace-band-{day}"));
        let centre = dot.rect[0] + dot.rect[2] / 2.0;
        assert!((centre - (band[0] + band[2] / 2.0)).abs() < 0.01, "{:?} over {band:?}", dot.rect);

        let rt = window_sized(crate::scene_insights_quiet, (1240.0, 1100.0));
        assert!(!rt.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.contains("-mark-"))));
    }

    #[test]
    fn a_mark_thins_with_the_bars_around_it_when_another_is_pointed_at() {
        let _serial = crate::test_support::serial();
        let _clock = at(noon());
        let mut rt = window_sized(scene_fixed, (1240.0, 1100.0));
        let p = Pal::new(true);
        let fill = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).fill;
        let clay = fill(&rt, "insights-mine-mark-0");
        rt.update(|s, _| s.insights = Some(Sheet { hover: Some((Chart::Mine, 3)) }));
        settle(&mut rt);
        let thinned = fill(&rt, "insights-mine-mark-0");
        assert!(thinned != clay && thinned.a == 1.0, "thinner, and still covering the ink under it: {thinned:?}");
        assert_eq!(thinned, mixed(p.elevated, p.accent, 0.45));
        rt.update(|s, _| s.insights = Some(Sheet { hover: Some((Chart::Mine, 0)) }));
        settle(&mut rt);
        assert_eq!(fill(&rt, "insights-mine-mark-0"), clay);
        assert_ne!(fill(&rt, "insights-mine-mark-1"), clay);
        assert_eq!(fill(&rt, "insights-authors-mark-0"), clay);
    }

    #[test]
    fn each_chart_reads_out_its_finding_and_every_bar() {
        let _serial = crate::test_support::serial();
        let _clock = at(chrono::Utc::now());
        let rt = window(crate::scene_insights);
        let r = read(&rt.state.store, &now());
        assert_eq!(r.ages.total(), 10);
        let finding = r.ages.headline("merge request").unwrap();
        assert_eq!(labels(&rt, "insights-ages")[0], format!("Waiting on you. {finding}"));
        let bars = labels(&rt, "insights-ages-band-");
        let expected: Vec<String> = Age::ALL.iter().zip(r.ages.counts).map(|(age, n)| format!("{}: {n}", age.label())).collect();
        assert_eq!(bars, expected);
        let plot = rect(&rt, "insights-ages-plot");
        let top = insights::axis_top(r.ages.counts.iter().copied().max().unwrap()) as f32;
        for (i, n) in r.ages.counts.iter().enumerate() {
            let count = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(&format!("insights-ages-count-{i}")))
                .unwrap_or_else(|| panic!("bar {i} has its count"));
            assert_eq!(count.text.as_deref(), Some(n.to_string().as_str()));
            let band = rect(&rt, &format!("insights-ages-band-{i}"));
            let middle = count.rect[0] + count.rect[2] / 2.0;
            assert!((middle - (band[0] + band[2] / 2.0)).abs() < 1.0, "count {i} is over its bar");
            let bar_top = plot[1] + (1.0 - *n as f32 / top) * plot[3];
            let foot = count.rect[1] + count.rect[3];
            assert!((bar_top - foot - COUNT_GAP).abs() < 1.0, "count {i} sits on its bar: {foot} over {bar_top}");
        }

        assert_eq!(labels(&rt, "insights-authors")[0], "Who is waiting. Maya Lindqvist has the most waiting on you: three merge requests.");
        assert_eq!(labels(&rt, "insights-authors-band-")[0], "Maya Lindqvist: 3");
        assert_eq!(r.who.rest(), (1, 1));

        let own = labels(&rt, "insights-mine-band-");
        assert_eq!(own.len(), r.mine.counts.len());
        assert!(own[0].starts_with("Ready to merge") && own[0].trim_start_matches("Ready to merge").trim_start().starts_with(": "), "{own:?}");

        let days = labels(&rt, "insights-pace-band-");
        assert_eq!(days.len(), 14);
        assert!(days[13].ends_with(&format!("Reviewed {}", r.pace.as_ref().unwrap().days[13].1)), "{days:?}");
    }

    #[test]
    fn nothing_a_chart_shows_needs_the_pointer() {
        let _serial = crate::test_support::serial();
        let _clock = at(chrono::Utc::now());
        let rt = window(crate::scene_insights);
        let r = read(&rt.state.store, &now());
        let said: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
        let pace = r.pace.as_ref().unwrap();
        let most = pace.days.iter().map(|(_, n)| *n).max().unwrap();
        let fewest = pace.days.iter().map(|(_, n)| *n).min().unwrap();
        let printed: Vec<String> = {
            let at = said.iter().position(|t| t == "Most in a day").expect("the line's figures are printed");
            said[at..at + 6].to_vec()
        };
        let last = pace.days[13].0.format("%a %-d %b").to_string();
        assert_eq!(printed, ["Most in a day", &most.to_string(), "Fewest", &fewest.to_string(), &last, &pace.days[13].1.to_string()]);
        let tree = rt.a11y_json();
        let ages = figures(Age::ALL.iter().map(|age| age.label()).zip(r.ages.counts));
        assert!(ages.starts_with("Today "), "{ages}");
        for figures in [ages, "Maya Lindqvist 3, ".to_string(), "Ready to merge ".to_string(), format!("Most in a day {most}, Fewest {fewest}, {last} ")] {
            assert!(tree.contains(&figures), "{figures:?} isn't told");
        }
    }

    #[test]
    fn the_two_charts_of_names_start_their_bars_at_the_same_place() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_insights);
        let (people, standings) = (rect(&rt, "insights-authors-band-0"), rect(&rt, "insights-mine-band-0"));
        assert!((people[0] - standings[0]).abs() <= 1.0, "bars start at {} and {}", people[0], standings[0]);
        assert!((people[2] - standings[2]).abs() <= 1.0, "and run as far");
        let k = crate::ui::look(true).k.clone();
        assert!(width_of(&k, "Samuel Achterberg") - width_of(&k, "Ready to merge") > 4.0);
    }

    #[test]
    fn hovering_a_bar_is_kept_for_its_chart_and_dropped_on_leaving_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_insights);
        let (x, y) = middle(&rt, "insights-authors-band-1");
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.insights.as_ref().unwrap().hover, Some((Chart::Authors, 1)));
        let (x, y) = middle(&rt, "insights-mine-band-2");
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.insights.as_ref().unwrap().hover, Some((Chart::Mine, 2)));
        let (x, y) = middle(&rt, "insights-ages-band-2");
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.insights.as_ref().unwrap().hover, None);
        let before = middle(&rt, "insights-authors-band-0");
        let (x, y) = middle(&rt, "close-insights");
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.insights.as_ref().unwrap().hover, None);
        assert_eq!(middle(&rt, "insights-authors-band-0"), before);
    }

    #[test]
    fn the_leaders_button_closes_the_sheet_onto_their_requests() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_insights);
        let button = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("insights-show-leader")).expect("one person leads");
        assert!(button.focusable, "reachable with Tab");
        assert_eq!(button.label.as_deref(), Some("Show Maya’s in To review"));
        let (x, y) = middle(&rt, "insights-show-leader");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(&mut rt);
        assert!(rt.state.insights.is_none(), "the sheet closes onto the list");
        assert_eq!(rt.state.store.mode, QueueMode::ToReview);
        assert_eq!(rt.state.store.author_filter.as_deref(), Some("maya.lind"));
        let listed = rt.state.store.visible_items();
        assert_eq!(listed.len(), 3);
        assert!(listed.iter().all(|m| m.author.username == "maya.lind"));
    }

    #[test]
    fn the_leaders_button_takes_return_from_the_keyboard() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_insights);
        rt.update(|_, tx| tx.focus_when_shown("insights-show-leader", false));
        settle(&mut rt);
        rt.key(KeyEvent::from(Key::Enter));
        settle(&mut rt);
        assert!(rt.state.insights.is_none());
        assert_eq!(rt.state.store.author_filter.as_deref(), Some("maya.lind"));
    }

    #[test]
    fn the_sheet_stays_inside_the_smallest_window() {
        let _serial = crate::test_support::serial();
        let rt = window_sized(crate::scene_insights, (760.0, 460.0));
        let [x, y, w, h] = rect(&rt, "insights");
        assert!(x >= 16.0 && x + w <= 744.0, "sheet spans {x} to {}", x + w);
        assert!(y >= 16.0 && y + h <= 444.0, "sheet spans {y} to {} down", y + h);
        assert!(rect(&rt, "insights-ages")[2] > 300.0);
    }

    #[test]
    fn escape_closes_the_sheet_and_the_review_keys_wait_behind_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_insights);
        let selected = rt.state.store.selected_id.clone();
        rt.key(KeyEvent::from(Key::Text("j".into())));
        settle(&mut rt);
        assert!(rt.state.insights.is_some());
        assert_eq!(rt.state.store.selected_id, selected);
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);
        assert!(rt.state.insights.is_none());
    }

    #[test]
    fn a_queue_that_has_not_loaded_says_so_and_claims_nothing_of_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_insights_empty);
        let said = |rt: &Runtime<App>| -> Vec<String> { rt.elements().into_iter().filter_map(|e| e.text).collect() };
        let line = "The GitLab queue hasn’t loaded yet, so there is nothing to count.";
        assert!(said(&rt).iter().any(|t| t == line), "{:?}", said(&rt));
        assert_eq!(rt.elements().into_iter().find(|e| e.key.as_deref() == Some("insights-unloaded")).map(|e| e.role), Some("status"));
        for key in ["insights-waiting", "insights-who", "insights-mine-row", "insights-pace-row", "insights-colophon"] {
            assert!(rt.find(key).is_none(), "{key} drew before the queue loaded");
        }
        assert!(!said(&rt).iter().any(|t| t == "Nothing is waiting on your review."));
        rt.update(|s, _| s.store.accounts.entry(Forge::Gitlab).or_default().error = Some("glab isn’t signed in.".into()));
        settle(&mut rt);
        assert!(said(&rt).iter().any(|t| t == "The GitLab queue couldn’t be loaded: glab isn’t signed in."), "{:?}", said(&rt));
    }

    #[test]
    fn an_empty_queue_says_what_is_missing_and_draws_no_chart() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_insights_quiet);
        let said: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
        for line in [
            "GitLab · updated just now",
            "Nothing is waiting on your review.",
            "You have no open merge requests.",
            "None of the loaded merge requests has a review of yours in the last 14 days.",
        ] {
            assert!(said.iter().any(|t| t == line), "missing {line:?} in {said:?}");
        }
        assert!(rt.find("insights-who").is_none(), "nobody to name");
        for chart in [Chart::Ages, Chart::Authors, Chart::Mine, Chart::Pace] {
            assert!(rt.find(chart.key()).is_none(), "{chart:?} drew with nothing to show");
        }
    }

    #[test]
    fn the_colophon_says_what_was_left_out_and_where_a_date_is_a_guess() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_insights);
        rt.update(|s, _| {
            let account = s.store.accounts.get_mut(&Forge::Gitlab).unwrap();
            account.last_refreshed = None;
            let first = account.open.iter_mut().find(|m| m.iid == "214").unwrap();
            first.requested_at_is_guess = true;
            let held = account.open.iter().find(|m| m.iid == "88").cloned().unwrap();
            s.store.holds = crate::fixtures::holds(&[held], &[("88", crate::fixtures::tomorrow())], false);
        });
        let r = read(&rt.state.store, &Local::now());
        assert_eq!((r.ages.total(), r.ages.guessed, r.snoozed), (9, 1, 1));
        let text = included(&r);
        assert!(text.starts_with("Counted from the GitLab queue Mrow already holds. Nothing more is fetched and nothing is estimated."), "{text}");
        assert!(text.contains(" One has no request date, so its wait runs from when it was opened."), "{text}");
        assert!(text.contains(" One snoozed merge request is left out."), "{text}");
        assert!(text.contains("Finished merge requests are loaded 14 days back (Settings → Queue)"), "{text}");
    }

    #[test]
    fn a_short_done_window_says_so_instead_of_drawing_a_pace() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_insights);
        prefs::update(|p| p.done_days = 3);
        rt.update(|_, _| {});
        settle(&mut rt);
        assert!(rt.find(Chart::Pace.key()).is_none());
        let said: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
        let line = "Finished merge requests are loaded 3 days back, too few to draw a pace from. Settings → Queue sets how far Done looks.";
        assert!(said.iter().any(|t| t == line), "{said:?}");
    }
}
