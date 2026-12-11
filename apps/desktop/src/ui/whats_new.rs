//! The "What's new" sheet, shown once after an update: the release's headline, its lead feature
//! played as a live demo on a small stage, the other features as cards, and Continue.
//!
//! The demo runs on a timeline kept here: a chapter and a beat within it, stamped with the frame
//! clock and stepped from the poll hook. Each beat is a pose the stage draws; Rune's layout and
//! presence motion carry it from one pose to the next. It holds still while the pointer is on
//! the stage or the window is in the background, and under Reduce Motion it moves only when a
//! chapter is picked.

mod demo;

use std::cell::Cell;

use rune::{Anim, Curve, Easing, El, LiveRegion, Transition, Tx, col, el, icon, rich, row, text};
use rune_kit::Kit;

use crate::app::App;
use crate::data::releases::{self, Chapter, Demo, Feature, RELEASES, Release, Visual};
use crate::ui::components::{action_button, filled_mark};
use crate::ui::icons as I;
use crate::ui::motion::PRESENCE;
use crate::ui::theme::{self, LineHeight as _, MEDIUM, Pal, SEMIBOLD, mono, serif, shade, ui};

const WIDTH: f32 = 760.0;
const PAD: f32 = 28.0;
const RADIUS: f32 = 14.0;
const PILL_WIDTH: f32 = 84.0;

/// The sheet while it's open: which release, and where its demo is.
pub struct Tour {
    pub release: &'static Release,
    chapter: usize,
    beat: usize,
    /// The clock when the chapter started, moved on by the time it spent paused.
    start: f64,
    /// While paused, the clock when it paused.
    held: Option<f64>,
    hovered: bool,
    /// The window is in the background.
    away: bool,
    /// The view's Reduce Motion, for the poll, which has no `Cx`.
    reduced: Cell<bool>,
}

impl Tour {
    pub fn new(release: &'static Release, clock: f64) -> Tour {
        let mut tour = Tour { release, chapter: 0, beat: 0, start: clock, held: None, hovered: false, away: false, reduced: Cell::new(false) };
        tour.jump(0, clock);
        tour
    }

    fn demo(&self) -> Option<Demo> {
        self.release.hero.as_ref().map(|h| h.demo)
    }

    fn chapters(&self) -> &'static [Chapter] {
        self.demo().map_or(&[], Demo::chapters)
    }

    fn paused(&self) -> bool {
        self.hovered || self.away || self.reduced.get()
    }

    /// Starts or ends a pause to match why it should be paused.
    fn repause(&mut self, clock: f64) {
        match (self.paused(), self.held) {
            (true, None) => self.held = Some(clock),
            (false, Some(at)) => {
                self.start += clock - at;
                self.held = None;
            }
            _ => {}
        }
    }

    fn elapsed(&self, now: f64) -> f64 {
        self.held.unwrap_or(now) - self.start
    }

    /// Goes to `chapter` as a pick does: its first change already made, the clock running from
    /// there (or held there, while paused).
    fn jump(&mut self, chapter: usize, clock: f64) {
        let Some(demo) = self.demo() else { return };
        self.chapter = chapter;
        self.beat = demo::ENTRY;
        self.start = clock - demo::beats(demo, chapter)[demo::ENTRY];
        if self.held.is_some() {
            self.held = Some(clock);
        }
    }

    /// Holds the demo on `chapter`'s still pose, as the pointer resting on the stage would.
    /// For scenes, which draw one moment.
    pub fn hold_at(&mut self, chapter: usize) {
        let Some(demo) = self.demo() else { return };
        self.chapter = chapter;
        self.beat = demo::still(demo, chapter);
        self.start = -demo::beats(demo, chapter)[self.beat];
        self.hovered = true;
        self.held = Some(0.0);
    }

    fn step(&mut self, by: isize, clock: f64) {
        let n = self.chapters().len() as isize;
        if n > 0 {
            self.jump((self.chapter as isize + by).rem_euclid(n) as usize, clock);
        }
    }

    /// Moves the timeline to `clock`: whether the pose changed, and when it next will.
    fn tick(&mut self, clock: f64) -> (bool, Option<f64>) {
        const SLACK: f64 = 1e-6;
        self.repause(clock);
        let Some(demo) = self.demo() else { return (false, None) };
        if self.held.is_some() {
            return (false, None);
        }
        let n = self.chapters().len();
        let mut changed = false;
        loop {
            let length = demo::length(demo, self.chapter);
            // A wake lands on `start + length` exactly; rounding mustn't leave it just short.
            if clock - self.start < length - SLACK {
                break;
            }
            self.start += length;
            self.chapter = (self.chapter + 1) % n;
            changed = true;
        }
        let beats = demo::beats(demo, self.chapter);
        let elapsed = clock - self.start + SLACK;
        let beat = beats.iter().rposition(|&at| at <= elapsed).unwrap_or(0);
        changed |= beat != self.beat;
        self.beat = beat;
        let next = beats.get(beat + 1).copied().unwrap_or_else(|| demo::length(demo, self.chapter));
        (changed, Some(self.start + next))
    }

    /// How far through its chapter the demo is, 0 to 1.
    fn progress(&self, now: f64) -> f32 {
        let Some(demo) = self.demo() else { return 0.0 };
        (self.elapsed(now) / demo::length(demo, self.chapter)).clamp(0.0, 1.0) as f32
    }
}

// MARK: Opening and closing

/// At launch, in a real window: opens the notes for this version if they haven't been seen.
pub fn open_at_launch(s: &mut App, clock: f64) -> bool {
    match releases::at_launch() {
        Some(release) => {
            s.whats_new = Some(Tour::new(release, clock));
            true
        }
        None => false,
    }
}

/// "What's New…": the newest notes, whatever this version is.
pub fn show(s: &mut App, tx: &mut Tx) {
    let Some(release) = RELEASES.first() else { return };
    crate::ui::settings::close(s, tx);
    s.whats_new = Some(Tour::new(release, tx.clock()));
    tx.focus_when_shown("whats-new-continue", false);
}

fn close(s: &mut App, _: &mut Tx) {
    if s.whats_new.take().is_some() {
        releases::mark_seen();
    }
}

/// Every change in this release, on the site. The sheet stays open behind the browser.
fn open_changelog(s: &mut App, tx: &mut Tx) {
    if let Some(tour) = &s.whats_new {
        let _ = tx.open_url(&releases::changelog_url(&tour.release.version));
    }
}

/// The demo's next pose, from the poll hook. Returns whether it changed.
pub fn tick(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let Some(tour) = &mut s.whats_new else { return false };
    let (changed, wake) = tour.tick(clock);
    if let Some(at) = wake {
        tx.wake_at(at);
    }
    if changed {
        // A beat is the demo moving on its own: animate it as an input would.
        tx.animated();
    }
    changed
}

/// The keys while the sheet is open: ← and → through the chapters. Return and Escape close it
/// through its default button and its modal.
pub fn on_key(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let Some(tour) = &mut s.whats_new else { return false };
    let by = match ev.key {
        rune::Key::Left => -1,
        rune::Key::Right => 1,
        _ => return false,
    };
    tx.instant();
    tour.step(by, tx.clock());
    true
}

/// The window came to the front or went to the back.
pub fn window_focus(s: &mut App, focused: bool, tx: &mut Tx) {
    if let Some(tour) = &mut s.whats_new {
        tour.away = !focused;
        tour.repause(tx.clock());
    }
}

fn hover_stage(s: &mut App, inside: bool, tx: &mut Tx) {
    if let Some(tour) = &mut s.whats_new {
        tour.hovered = inside;
        tour.repause(tx.clock());
    }
}

fn pick(s: &mut App, tx: &mut Tx, chapter: usize) {
    let Some(tour) = &mut s.whats_new else { return };
    if tour.chapter == chapter {
        return;
    }
    if tour.reduced.get() {
        tx.instant();
    }
    tour.jump(chapter, tx.clock());
}

// MARK: Sheet

/// The scrim and the sheet, as layers over the window.
pub fn sheet(s: &App, p: &Pal, k: &Kit, tour: &Tour, reduced: bool) -> Vec<El> {
    tour.reduced.set(reduced);
    let release = tour.release;
    let mut content = col().w_full().gap(20.0).px(PAD).pt(PAD).pb(8.0).child(head(p, release));
    if let Some(hero) = &release.hero {
        content = content.child(stage_block(s, p, k, tour, hero.demo, &hero.title, reduced));
    }
    if !release.features.is_empty() {
        let mut cards = row().w_full().gap(12.0).items_stretch();
        for f in &release.features {
            cards = cards.child(card(p, f));
        }
        content = content.child(cards);
    }
    let body = col()
        .key("whats-new")
        .role("dialog")
        .label(format!("What’s new in Mrow {}", release.version))
        .w(WIDTH)
        // Shrinks to fit the window; everything above the footer scrolls inside.
        .shrink()
        .min_h(0.0)
        .radius(RADIUS)
        .clip_rounded(RADIUS)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(12.0, 40.0, shade(if p.dark { 0.5 } else { 0.18 }))
        .child(content.shrink().min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false }))
        .child(footer(p, release))
        .modal_tx(true, close);
    vec![
        el().key("whats-new-scrim").absolute(0.0, 0.0).w_full().h_full().fill(shade(0.25)).a11y_hidden().transition(Transition::opacity().springs(PRESENCE)),
        col()
            .key("whats-new-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(16.0)
            .center()
            // A modal with no trigger to grow from: it scales about the window's centre, where it sits.
            .transition(Transition::scale(0.96).springs(PRESENCE))
            .child(body),
    ]
}

/// The version over the headline on the left; the lead feature, said plainly, on the right.
fn head(p: &Pal, release: &Release) -> El {
    let title = col()
        .w(300.0)
        .gap(8.0)
        .child(text(format!("Mrow {}", release.version)).font(mono(12.0, MEDIUM)).color(p.tertiary).single_line())
        .child(text(release.headline.as_str()).font(serif(27.0, SEMIBOLD).lines(1.15).tracking(-0.2)).color(p.text).wrap());
    let mut r = row().w_full().gap(32.0).items_start().child(title);
    if let Some(hero) = &release.hero {
        r = r.child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .pt(1.0)
                .child(text(hero.title.as_str()).font(ui(14.0, SEMIBOLD)).color(p.text).wrap())
                .child(text(hero.body.as_str()).font(ui(13.0, 400.0).lines(1.5)).color(p.secondary).wrap().selectable(true)),
        );
    }
    r
}

/// The stage, its chapters under it and the current one's caption. The pointer anywhere on it
/// holds the demo still.
fn stage_block(s: &App, p: &Pal, k: &Kit, tour: &Tour, demo: Demo, title: &str, reduced: bool) -> El {
    let chapters = demo.chapters();
    let pose = demo::pose(demo, tour.chapter, if reduced { demo::still(demo, tour.chapter) } else { tour.beat });
    let caption = chapters.get(tour.chapter).map_or("", |c| c.caption);
    let stage = demo::stage(p, k, demo, &pose).key("whats-new-stage").role("img").label(format!("{title}: {caption}"));
    let mut pills = row().key("whats-new-chapters").role("tablist").label(title.to_string()).focus_group().gap(4.0);
    for (i, chapter) in chapters.iter().enumerate() {
        pills = pills.child(pill(s, p, tour, i, chapter, reduced));
    }
    let said = el()
        .key("whats-new-caption")
        .grow(1.0)
        .min_w(0.0)
        .h(20.0)
        .center_y()
        .live_region(LiveRegion::Polite)
        .child(text(caption).key(format!("caption-{}", tour.chapter)).font(ui(13.0, 400.0)).color(p.secondary).single_line().truncate());
    col().w_full().gap(12.0).child(stage).child(row().w_full().gap(16.0).center_y().child(pills).child(said)).on_hover_change(hover_stage)
}

/// A chapter's pill, which fills from the left as its chapter plays and goes to it when pressed.
fn pill(s: &App, p: &Pal, tour: &Tour, i: usize, chapter: &Chapter, reduced: bool) -> El {
    let current = i == tour.chapter;
    let (offset, motion) = if !current {
        (-PILL_WIDTH, Anim::INSTANT)
    } else if reduced {
        (0.0, Anim::INSTANT)
    } else if tour.held.is_some() {
        (-(1.0 - tour.progress(s.now)) * PILL_WIDTH, Anim::INSTANT)
    } else {
        // The fill runs out the chapter's time at one speed, from wherever it is.
        let left = (1.0 - tour.progress(s.now)) as f64 * tour.demo().map_or(0.0, |d| demo::length(d, tour.chapter));
        (0.0, Anim::new(Curve::tween(left as f32, Easing::LINEAR)))
    };
    let fill = el().w(PILL_WIDTH).h_full().fill(p.accent_soft).absolute(0.0, 0.0).offset(offset, 0.0).offset_motion(motion).inert().a11y_hidden();
    row()
        .key(format!("chapter-{i}"))
        .role("tab")
        .label(chapter.name)
        .focus_selected(current)
        .w(PILL_WIDTH)
        .h(28.0)
        .radius(14.0)
        .clip_rounded(14.0)
        .justify_center()
        .center_y()
        .fill(p.hover)
        .hover(p.selected)
        .press_scale(0.97)
        .child(fill)
        .child(text(chapter.name).font(ui(12.0, MEDIUM)).color(if current { p.text } else { p.secondary }).single_line())
        .on_press(move |s: &mut App, tx: &mut Tx| pick(s, tx, i))
}

// MARK: Features

fn card(p: &Pal, feature: &Feature) -> El {
    // The picture's well sits 6 points in, so its corners follow the card's: 12 − 6.
    col()
        .grow(1.0)
        .min_w(0.0)
        .padding(6.0)
        .gap(12.0)
        .radius(12.0)
        .fill(p.paper)
        .border(1.0, p.line)
        .child(el().w_full().h(72.0).radius(6.0).fill(p.well).clip_rounded(6.0).a11y_hidden().child(visual(p, feature.visual)))
        .child(
            col()
                .w_full()
                .px(10.0)
                .pb(10.0)
                .gap(4.0)
                .child(text(feature.title.as_str()).font(ui(13.0, SEMIBOLD)).color(p.text).wrap())
                .child(text(feature.body.as_str()).font(ui(13.0, 400.0).lines(1.45)).color(p.secondary).wrap().selectable(true)),
        )
}

fn visual(p: &Pal, v: Visual) -> El {
    match v {
        Visual::AgentEdits => agent_steps(p),
        Visual::Themes => theme_row(p),
        Visual::Reviewers => reviewer_picks(p),
        Visual::Shape => shape_rows(p),
        Visual::Panes => panes(p),
    }
}

/// An Ask chat's steps on a branch of mine, as its activity draws them: a glyph on a rule, the
/// verb, then what it acted on.
fn agent_steps(p: &Pal) -> El {
    let steps: [(&'static rune::Icon, &str, &str); 3] =
        [(&I::PENCIL_SQUARE, "Edit", "src/feeder.rs"), (&I::PENCIL_SQUARE, "Edit", "tests/feeder.rs"), (&I::TERMINAL, "Run", "cargo test")];
    let mut c = col().w_full().h_full().px(14.0).py(12.0).justify_center();
    for (i, (glyph, verb, rest)) in steps.into_iter().enumerate() {
        let last = i + 1 == steps.len();
        let mut gutter = col().w(16.0).self_stretch().items_center().child(el().h(16.0).center().child(icon(glyph, 11.0).color(p.tertiary)));
        if !last {
            gutter = gutter.child(el().w(1.0).grow(1.0).mt(2.0).fill(p.line));
        }
        let line = format!("{verb}  {rest}");
        let spans = vec![
            rune::text::Span::new(0, verb.len()).weight(MEDIUM).color(p.secondary),
            rune::text::Span::new(verb.len(), line.len()).mono().size(12.0).color(p.tertiary),
        ];
        let mut said = row().gap(6.0).h(16.0).center_y().child(rich(line, spans).font(ui(12.0, 400.0)).single_line());
        if last {
            said = said.child(filled_mark(&I::DISC, &I::SMALL_CHECK, p.green, p.well, 11.0));
        }
        c = c.child(row().w_full().gap(8.0).child(gutter).child(said.pb(if last { 0.0 } else { 4.0 })));
    }
    c
}

/// A few of the themes, each a window in its own colours with a card of text on it.
fn theme_row(p: &Pal) -> El {
    const SHOWN: [&str; 5] = ["porcelain-morning", "abyssal-trench", "terracotta-noon", "velvet-dusk", "glacier-mint"];
    let mut r = row().w_full().h_full().px(12.0).py(12.0).gap(6.0);
    for id in SHOWN {
        let dark = super::rex_themes::THEMES.iter().find(|t| t.id == id).is_some_and(|t| t.dark);
        let t = theme::pal_for(dark, id);
        let bar = |w: f32, color| el().w(w).h(3.0).radius(1.5).fill(color);
        let card = col()
            .w_full()
            .grow(1.0)
            .padding(6.0)
            .gap(4.0)
            .radius(4.0)
            .fill(t.paper)
            .border(1.0, t.line)
            .child(bar(22.0, t.text))
            .child(bar(30.0, t.secondary))
            .child(el().w(12.0).h(5.0).mt(2.0).radius(2.5).fill(t.accent));
        r = r.child(col().grow(1.0).min_w(0.0).h_full().padding(5.0).radius(6.0).fill(t.chrome).border(1.0, p.line).child(card));
    }
    r
}

/// A reviewer picker with two favourites starred above the rest, one of them the default.
fn reviewer_picks(p: &Pal) -> El {
    let people: [(&str, bool); 3] = [("Maya Lindqvist", true), ("Robin Okafor", true), ("Devika Rao", false)];
    let mut list = col().w_full().h_full().px(14.0).py(9.0).justify_center().gap(5.0);
    for (i, (name, starred)) in people.into_iter().enumerate() {
        let mut line = row()
            .w_full()
            .h(15.0)
            .gap(7.0)
            .center_y()
            .child(icon(if starred { &I::STAR_FILL } else { &I::STAR }, 10.0).color(if starred { p.accent } else { p.tertiary }))
            .child(text(name).font(ui(12.0, if i == 0 { MEDIUM } else { 400.0 })).color(if starred { p.text } else { p.secondary }).single_line());
        if i == 0 {
            // The default sits at the end of its row, away from the names.
            line = line.child(el().grow(1.0)).child(
                row().h(15.0).px(5.0).radius(4.0).center_y().fill(p.accent_soft).child(text("Default").font(ui(10.0, MEDIUM)).color(p.text).single_line()),
            );
        }
        list = list.child(line);
    }
    list
}

/// The Shape tab's ledger: a projection open on one file, another below it.
fn shape_rows(p: &Pal) -> El {
    let line = |glyph: &'static rune::Icon, name: &'static str, added: &'static str, removed: &'static str| {
        row()
            .w_full()
            .h(16.0)
            .gap(6.0)
            .center_y()
            .child(icon(glyph, 9.0).color(p.tertiary))
            .child(text(name).font(ui(12.0, MEDIUM)).color(p.text).single_line())
            .child(el().grow(1.0))
            .child(text(added).font(mono(11.0, 600.0)).color(p.green).single_line())
            .child(text(removed).font(mono(11.0, 600.0)).color(p.removed).single_line())
    };
    let file = row()
        .w_full()
        .h(14.0)
        .gap(6.0)
        .center_y()
        .pl(15.0)
        .child(text("src/feeder.rs").font(mono(11.0, 400.0)).color(p.secondary).single_line())
        .child(el().grow(1.0))
        .child(text("+18").font(mono(11.0, 400.0)).color(p.green).single_line())
        .child(text("−4").font(mono(11.0, 400.0)).color(p.removed).single_line());
    col().w_full().h_full().px(14.0).py(8.0).justify_center().gap(4.0).child(line(&I::CHEVRON_DOWN, "Repository map", "+12", "−3")).child(file).child(line(
        &I::CHEVRON_RIGHT,
        "Imports",
        "+6",
        "−2",
    ))
}

/// The window in small: the sidebar, the card, and the Ask panel caught halfway in from the
/// right, its slot narrower than the panel so its far side is still out of view.
fn panes(p: &Pal) -> El {
    let bar = |w: f32, color| el().w(w).h(3.0).radius(1.5).fill(color);
    let sidebar = col().w(34.0).h_full().gap(5.0).pt(4.0).child(bar(26.0, p.secondary)).child(bar(20.0, p.tertiary)).child(bar(24.0, p.tertiary));
    let card = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .padding(7.0)
        .gap(5.0)
        .radius(4.0)
        .fill(p.paper)
        .border(1.0, p.line)
        .child(bar(40.0, p.text))
        .child(bar(64.0, p.secondary))
        .child(bar(52.0, p.secondary));
    let ask = col()
        .w(64.0)
        .h_full()
        .padding(6.0)
        .gap(5.0)
        .radius(4.0)
        .fill(p.paper)
        .border(1.0, p.line)
        .child(el().w(6.0).h(6.0).radius(3.0).fill(p.accent))
        .child(bar(40.0, p.secondary))
        .child(el().grow(1.0))
        .child(el().w_full().h(8.0).radius(3.0).border(1.0, p.line));
    let slot = el().w(40.0).h_full().clip_rounded(0.0).child(ask);
    row().w_full().h_full().padding(10.0).gap(6.0).fill(p.chrome).child(sidebar).child(card).child(slot)
}

// MARK: Footer

fn footer(p: &Pal, release: &Release) -> El {
    let mut also = col().grow(1.0).min_w(0.0).gap(3.0);
    for line in &release.also {
        also = also.child(text(line.as_str()).font(ui(12.0, 400.0)).color(p.tertiary).wrap());
    }
    row().w_full().px(PAD).pt(14.0).pb(20.0).gap(24.0).center_y().child(also).child(
        row()
            .gap(8.0)
            .child(action_button(p, "whats-new-changelog", Some(&I::ARROW_UP_RIGHT), "Full Changelog", false, true).on_press(open_changelog))
            .child(action_button(p, "whats-new-continue", None, "Continue", true, true).default_button().on_press(close)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tour() -> Tour {
        Tour::new(RELEASES.iter().find(|r| r.hero.is_some()).unwrap(), 10.0)
    }

    #[test]
    fn the_demo_plays_through_its_chapters_and_loops() {
        let mut t = tour();
        let demo = t.demo().unwrap();
        assert_eq!(t.chapter, 0);
        let mut clock = 10.0;
        let mut seen = vec![0];
        for _ in 0..200 {
            let (_, wake) = t.tick(clock);
            clock = wake.unwrap();
            if seen.last() != Some(&t.chapter) {
                seen.push(t.chapter);
            }
        }
        let n = demo.chapters().len();
        assert_eq!(&seen[..n + 1], &(0..n).chain([0]).collect::<Vec<_>>()[..]);
    }

    #[test]
    fn a_pause_holds_the_chapter_and_its_progress() {
        let mut t = tour();
        t.tick(11.0);
        let before = t.progress(11.0);
        t.hovered = true;
        t.repause(11.0);
        assert_eq!(t.tick(30.0), (false, None));
        assert_eq!(t.chapter, 0);
        assert_eq!(t.progress(30.0), before);
        t.hovered = false;
        t.repause(30.0);
        t.tick(30.0);
        assert_eq!(t.progress(30.0), before);
    }

    #[test]
    fn arrows_wrap_around_the_chapters() {
        let mut t = tour();
        let n = t.chapters().len();
        t.step(-1, 12.0);
        assert_eq!(t.chapter, n - 1);
        t.step(1, 12.0);
        assert_eq!(t.chapter, 0);
    }
}
