pub mod demo;

use std::cell::Cell;

use rune::{Anim, Curve, Easing, El, LiveRegion, Tx, col, el, icon, rich, row, text};
use rune_kit::{Dialog, Kit};

use crate::app::App;
use crate::data::forge::Forge;
use crate::data::releases::{self, Chapter, Demo, Feature, RELEASES, Release, Visual};
use crate::ui::components::{action_button, filled_mark, forge_mark, keys};
use crate::ui::icons as I;
use crate::ui::overlay;
use crate::ui::theme::{self, LineHeight as _, MEDIUM, Pal, SEMIBOLD, mono, serif, ui};

const WIDTH: f32 = 760.0;
const PAD: f32 = 28.0;
const PILL_WIDTH: f32 = 84.0;

pub struct Tour {
    pub release: &'static Release,
    chapter: usize,
    beat: usize,
    start: f64,
    held: Option<f64>,
    hovered: bool,
    away: bool,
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

    fn jump(&mut self, chapter: usize, clock: f64) {
        let Some(demo) = self.demo() else { return };
        self.chapter = chapter;
        self.beat = demo::entry(demo);
        self.start = clock - demo::beats(demo, chapter)[self.beat];
        if self.held.is_some() {
            self.held = Some(clock);
        }
    }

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

    fn moves(&self) -> bool {
        self.demo().is_some_and(|demo| demo::moves(demo, self.beat))
    }

    fn progress(&self, now: f64) -> f32 {
        let Some(demo) = self.demo() else { return 0.0 };
        (self.elapsed(now) / demo::length(demo, self.chapter)).clamp(0.0, 1.0) as f32
    }
}

pub fn timing(release: &Release) -> Option<String> {
    let timing = demo::timing(release.hero.as_ref()?.demo);
    let hundredths = |seconds: f64| (seconds * 100.0).round() / 100.0;
    Some(serde_json::json!({ "version": release.version, "seconds": hundredths(timing.seconds), "poster": hundredths(timing.poster) }).to_string())
}

pub fn open_at_launch(s: &mut App, clock: f64) -> bool {
    match releases::at_launch() {
        Some(release) => {
            s.whats_new = Some(Tour::new(release, clock));
            true
        }
        None => false,
    }
}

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

fn open_changelog(s: &mut App, tx: &mut Tx) {
    if let Some(tour) = &s.whats_new {
        let _ = tx.open_url(&releases::changelog_url(&tour.release.version));
    }
}

pub fn tick(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let Some(tour) = &mut s.whats_new else { return false };
    let (changed, wake) = tour.tick(clock);
    if let Some(at) = wake {
        tx.wake_at(at);
    }
    if changed && tour.moves() {
        tx.animated();
    }
    changed
}

pub fn on_key(s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let Some(tour) = &mut s.whats_new else { return false };
    let by: isize = match ev.key {
        rune::Key::Left => -1,
        rune::Key::Right => 1,
        _ => return false,
    };
    tx.instant();
    let n = tour.chapters().len();
    if let Some(at) = tx.focused().and_then(|key| key.strip_prefix("chapter-")).and_then(|i| i.parse::<usize>().ok()).filter(|&i| i < n) {
        let next = (at as isize + by).rem_euclid(n as isize) as usize;
        tour.jump(next, tx.clock());
        tx.focus(format!("chapter-{next}"), true);
    } else {
        tour.step(by, tx.clock());
    }
    true
}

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

pub fn sheet(s: &App, p: &Pal, k: &Kit, tour: &Tour, reduced: bool) -> Vec<El> {
    tour.reduced.set(reduced);
    let release = tour.release;
    let mut content = col().w_full().gap(20.0).px(PAD).pt(PAD).pb(8.0).child(head(p, release));
    if let Some(hero) = &release.hero {
        content = content.child(stage_block(s, p, k, tour, hero.demo, &hero.title, reduced));
    }
    if !release.features.is_empty() {
        let across = match release.features.len() {
            4 => 2,
            n => n.min(3),
        };
        let mut cards = col().w_full().gap(12.0);
        for features in release.features.chunks(across) {
            let mut line = row().w_full().gap(12.0).items_stretch();
            for f in features {
                line = line.child(card(p, f));
            }
            cards = cards.child(line);
        }
        content = content.child(cards);
    }
    let dialog = Dialog::new("whats-new", format!("What’s new in Mrow {}", release.version))
        .content_key("whats-new")
        .width(WIDTH)
        .fit()
        .body_scrollable(true)
        .child(content)
        .footer(footer(p, k, release))
        .on_close_tx(close);
    overlay::sheet(k, dialog)
}

fn head(p: &Pal, release: &Release) -> El {
    let title = col()
        .w(300.0)
        .gap(8.0)
        .child(text(format!("Mrow {}", release.version)).font(mono(12.0, MEDIUM)).color(p.tertiary).single_line())
        .child(text(keys(&release.headline)).font(serif(27.0, SEMIBOLD).lines(1.15).tracking(-0.2)).color(p.text).wrap());
    let mut r = row().w_full().gap(32.0).items_start().child(title);
    if let Some(hero) = &release.hero {
        r =
            r.child(col().grow(1.0).min_w(0.0).gap(6.0).pt(1.0).child(text(keys(&hero.title)).font(ui(14.0, SEMIBOLD)).color(p.text).wrap()).child(
                text(keys(&hero.body)).font(ui(13.0, 400.0).lines(1.5)).color(p.secondary).wrap().selectable(true).selection_style(p.quiet_selection()),
            ));
    }
    r
}

fn stage_block(s: &App, p: &Pal, k: &Kit, tour: &Tour, demo: Demo, title: &str, reduced: bool) -> El {
    let chapters = demo.chapters();
    let pose = demo::pose(demo, tour.chapter, if reduced { demo::still(demo, tour.chapter) } else { tour.beat });
    let caption = chapters.get(tour.chapter).map_or("", |c| c.caption);
    let stage = demo::stage(s, p, k, &pose).key("whats-new-stage").role("img").label(format!("{title}: {caption}"));
    let mut pills = row().key("whats-new-chapters").role("tablist").label(title.to_string()).gap(4.0);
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

fn pill(s: &App, p: &Pal, tour: &Tour, i: usize, chapter: &Chapter, reduced: bool) -> El {
    let current = i == tour.chapter;
    let (offset, motion) = if !current {
        (-PILL_WIDTH, Anim::INSTANT)
    } else if reduced {
        (0.0, Anim::INSTANT)
    } else if tour.held.is_some() {
        (-(1.0 - tour.progress(s.now)) * PILL_WIDTH, Anim::INSTANT)
    } else {
        let left = (1.0 - tour.progress(s.now)) as f64 * tour.demo().map_or(0.0, |d| demo::length(d, tour.chapter));
        (0.0, Anim::new(Curve::tween(left as f32, Easing::LINEAR)))
    };
    let fill = el().w(PILL_WIDTH).h_full().fill(p.accent_soft).absolute(0.0, 0.0).offset(offset, 0.0).offset_motion(motion).inert().a11y_hidden();
    row()
        .key(format!("chapter-{i}"))
        .role("tab")
        .label(chapter.name)
        .focusable(true)
        .press_on_return()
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

fn card(p: &Pal, feature: &Feature) -> El {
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
            col().w_full().px(10.0).pb(10.0).gap(4.0).child(text(keys(&feature.title)).font(ui(13.0, SEMIBOLD)).color(p.text).wrap()).child(
                text(keys(&feature.body)).font(ui(13.0, 400.0).lines(1.45)).color(p.secondary).wrap().selectable(true).selection_style(p.quiet_selection()),
            ),
        )
}

fn visual(p: &Pal, v: Visual) -> El {
    match v {
        Visual::AgentEdits => agent_steps(p),
        Visual::Themes => theme_row(p),
        Visual::Reviewers => reviewer_picks(p),
        Visual::Shape => shape_rows(p),
        Visual::Panes => panes(p),
        Visual::HunkKeys => hunk_keys(p),
        Visual::HunkAsk => hunk_ask(p),
        Visual::Inbox => inbox_rows(p),
        Visual::KeptComment => kept_comment(p),
        Visual::Search => search(p),
        Visual::DiffLayouts => diff_layouts(p),
        Visual::HideFiles => hide_files(p),
    }
}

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
            line = line.child(el().grow(1.0)).child(
                row().h(15.0).px(5.0).radius(4.0).center_y().fill(p.accent_soft).child(text("Default").font(ui(10.0, MEDIUM)).color(p.text).single_line()),
            );
        }
        list = list.child(line);
    }
    list
}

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

fn tab(p: &Pal, says: &str, filled: bool) -> El {
    let (fill, ink, edge) = if filled { (p.accent, p.paper, p.accent) } else { (p.paper, p.secondary, p.line) };
    row()
        .min_w(15.0)
        .h(15.0)
        .px(5.0)
        .radius(4.0)
        .center()
        .fill(fill)
        .border(1.0, edge)
        .child(text(says.to_string()).font(ui(10.0, MEDIUM)).color(ink).single_line())
}

fn code_line(p: &Pal, number: &str, sign: &str, code: &str) -> El {
    let (fill, ink) = if sign == "+" { (p.added_line, p.green) } else { (p.removed_line, p.removed) };
    row()
        .w_full()
        .h(15.0)
        .px(4.0)
        .gap(5.0)
        .center_y()
        .radius(3.0)
        .fill(fill)
        .child(text(number.to_string()).font(mono(10.0, 400.0)).color(p.secondary).single_line())
        .child(text(sign.to_string()).font(mono(10.0, 400.0)).color(ink).single_line())
        .child(text(code.to_string()).font(mono(11.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
}

fn diff_layouts(p: &Pal) -> El {
    let modes = row().gap(4.0).child(tab(p, "Unified", true)).child(tab(p, "Inline", false)).child(tab(p, "Split", false));
    col().w_full().h_full().px(14.0).justify_center().gap(4.0).child(modes).child(code_line(p, "28", "−", "flush(row)")).child(code_line(
        p,
        "28",
        "+",
        "flush(rows)",
    ))
}

fn hide_files(p: &Pal) -> El {
    let head = row().w_full().center_y().child(text("1 of 2 viewed").font(ui(11.0, MEDIUM)).color(p.secondary).grow(1.0)).child(tab(p, "Hide Files", false));
    let file = |name: &'static str, viewed, added: &'static str, removed: &'static str| {
        row()
            .w_full()
            .h(15.0)
            .gap(6.0)
            .center_y()
            .child(if viewed {
                filled_mark(&I::DISC, &I::SMALL_CHECK, p.green, p.well, 11.0)
            } else {
                el().size(11.0, 11.0).radius(5.5).border(1.0, p.tertiary)
            })
            .child(text(name).font(mono(11.0, 400.0)).color(p.text).grow(1.0).single_line())
            .child(text(added).font(mono(11.0, MEDIUM)).color(p.green))
            .child(text(removed).font(mono(11.0, MEDIUM)).color(p.removed))
    };
    col().w_full().h_full().px(14.0).justify_center().gap(4.0).child(head).child(file("export.rs", true, "+8", "−2")).child(file("job.rs", false, "+1", "−1"))
}

fn hunk_keys(p: &Pal) -> El {
    let hunk = |range: &'static str, inside: &'static str, on: bool, key: &'static str| {
        row()
            .w_full()
            .h(15.0)
            .gap(6.0)
            .center_y()
            .child(el().w(3.0).h(11.0).radius(1.5).fill(if on { p.accent } else { p.accent.alpha(0.0) }))
            .child(text(range).font(mono(11.0, 400.0)).color(if on { p.text } else { p.tertiary }).single_line())
            .child(text(inside).font(mono(11.0, 400.0)).color(if on { p.secondary } else { p.tertiary }).single_line().truncate().grow(1.0).shrink().min_w(0.0))
            .child(tab(p, key, false))
    };
    let back =
        row().w_full().h(15.0).pl(9.0).gap(6.0).center_y().child(text("Go Back").font(ui(11.0, 400.0)).color(p.secondary).single_line().grow(1.0)).child(tab(
            p,
            &keys("⌘["),
            false,
        ));
    col()
        .w_full()
        .h_full()
        .pl(8.0)
        .pr(14.0)
        .py(9.0)
        .justify_center()
        .gap(5.0)
        .child(hunk("@@ −12,8 +12,9 @@", "struct ExportJob", false, "H"))
        .child(hunk("@@ −27,6 +28,9 @@", "async fn run", true, "L"))
        .child(back)
}

fn hunk_ask(p: &Pal) -> El {
    let act = |glyph: &'static rune::Icon, name: &'static str, ink| {
        row().gap(4.0).center_y().child(icon(glyph, 11.0).color(ink)).child(text(name).font(ui(11.0, MEDIUM)).color(ink).single_line())
    };
    let head = row()
        .w_full()
        .h(15.0)
        .gap(10.0)
        .center_y()
        .child(text("@@ −27,6 +28,9 @@").font(mono(11.0, 400.0)).color(p.tertiary).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(act(&I::SPARK, "Ask", p.secondary))
        .child(act(&I::LIGHTBULB, "Explain", p.secondary));
    let check = row()
        .w_full()
        .h(15.0)
        .gap(8.0)
        .center_y()
        .child(act(&I::SPARK, "Check My Review", p.text))
        .child(el().grow(1.0))
        .child(text("2 pending").font(ui(11.0, 400.0)).color(p.tertiary).single_line());
    col()
        .w_full()
        .h_full()
        .px(14.0)
        .py(9.0)
        .justify_center()
        .gap(5.0)
        .child(head)
        .child(code_line(p, "28", "+", "while let Some(rows) = self.next_batch()"))
        .child(check)
}

fn inbox_rows(p: &Pal) -> El {
    let rows: [(El, &str, &str); 3] = [
        (filled_mark(&I::DISC, &I::SMALL_CHECK, p.green, p.well, 11.0), "Ready to merge", "ledger!231"),
        (filled_mark(&I::DISC, &I::CLOSE, p.red, p.well, 11.0), "Pipeline failed · test:integration", "hooks!92"),
        (icon(&I::UNDO, 11.0).color(p.accent), "Ines replied to you", "cli#42"),
    ];
    let mut list = col().w_full().h_full().px(14.0).py(9.0).justify_center().gap(5.0);
    for (glyph, what, reference) in rows {
        list = list.child(
            row()
                .w_full()
                .h(15.0)
                .gap(7.0)
                .center_y()
                .child(el().size(5.0, 5.0).radius(2.5).fill(p.accent))
                .child(glyph)
                .child(text(what).font(ui(12.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
                .child(text(reference).font(mono(11.0, 400.0)).color(p.tertiary).single_line()),
        );
    }
    list
}

fn kept_comment(p: &Pal) -> El {
    let words = row()
        .w_full()
        .h(19.0)
        .px(6.0)
        .gap(1.0)
        .center_y()
        .radius(4.0)
        .fill(p.paper)
        .border(1.0, p.accent.alpha(0.55))
        .child(text("Should the flush be optional, or").font(ui(11.0, 400.0)).color(p.text).single_line().truncate().shrink().min_w(0.0))
        .child(el().w(1.0).h(12.0).fill(p.accent));
    let buttons = row()
        .w_full()
        .h(15.0)
        .gap(5.0)
        .center_y()
        .child(text("job.rs:28").font(mono(11.0, 400.0)).color(p.tertiary).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(tab(p, "Start a Review", false))
        .child(tab(p, "Comment", true));
    col()
        .w_full()
        .h_full()
        .px(14.0)
        .py(7.0)
        .justify_center()
        .gap(4.0)
        .child(code_line(p, "28", "+", "while let Some(rows) = self.next_batch()"))
        .child(words)
        .child(buttons)
}

fn search(p: &Pal) -> El {
    let written = keys("⇧⌘P");
    let caps: Vec<String> = if crate::platform::keys_as_mac() { written.chars().map(String::from).collect() } else { vec![written] };
    let mut field = row()
        .w_full()
        .h(19.0)
        .pl(7.0)
        .pr(3.0)
        .gap(2.0)
        .center_y()
        .radius(5.0)
        .fill(p.hover)
        .child(icon(&I::SEARCH, 10.0).color(p.secondary))
        .child(text("Search").font(ui(11.0, 400.0)).color(p.secondary).single_line().ml(3.0).grow(1.0));
    for cap in &caps {
        field = field.child(tab(p, cap, false));
    }
    let found: [(Forge, &str, &str, &str); 2] =
        [(Forge::Gitlab, "!214", "Stream ledger exports in batches", "To review"), (Forge::Github, "#39", "Export the config as JSON", "Done")];
    let mut list = col().w_full().padding(2.0).radius(5.0).fill(p.paper).border(1.0, p.line);
    for (i, (forge, reference, title, list_name)) in found.into_iter().enumerate() {
        list = list.child(
            row()
                .w_full()
                .h(16.0)
                .px(4.0)
                .gap(5.0)
                .center_y()
                .radius(3.0)
                .fill(if i == 0 { p.selected } else { p.selected.alpha(0.0) })
                .child(forge_mark(p, forge, 11.0))
                .child(text(reference).font(mono(10.0, MEDIUM)).color(p.secondary).single_line().w(26.0))
                .child(text(title).font(ui(11.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
                .child(text(list_name).font(ui(10.0, 400.0)).color(p.tertiary).single_line()),
        );
    }
    col().w_full().h_full().px(14.0).items_center().justify_center().child(col().w_full().max_w(320.0).gap(4.0).child(field).child(list))
}

fn footer(p: &Pal, k: &Kit, release: &Release) -> El {
    let mut also = col().grow(1.0).min_w(0.0).gap(3.0);
    for line in &release.also {
        also = also.child(text(keys(line)).font(ui(12.0, 400.0)).color(p.tertiary).wrap());
    }
    row().w_full().px(PAD - overlay::footer_padding(k)).gap(24.0).center_y().child(also).child(
        row()
            .gap(8.0)
            .child(action_button(p, "whats-new-changelog", Some(&I::ARROW_UP_RIGHT), "Full Changelog", false, true).on_press(open_changelog))
            .child(action_button(p, "whats-new-continue", None, "Continue", true, true).default_button().autofocus().on_press(close)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tours() -> Vec<Tour> {
        RELEASES.iter().filter(|r| r.hero.is_some()).map(|r| Tour::new(r, 10.0)).collect()
    }

    #[test]
    fn the_demo_plays_through_its_chapters_and_loops() {
        for mut t in tours() {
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
            assert_eq!(&seen[..n + 1], &(0..n).chain([0]).collect::<Vec<_>>()[..], "{demo:?}");
        }
    }

    #[test]
    fn a_pause_holds_the_chapter_and_its_progress() {
        for mut t in tours() {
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
    }

    #[test]
    fn arrows_wrap_around_the_chapters() {
        for mut t in tours() {
            let n = t.chapters().len();
            t.step(-1, 12.0);
            assert_eq!(t.chapter, n - 1);
            t.step(1, 12.0);
            assert_eq!(t.chapter, 0);
        }
    }

    fn window(scene: fn(&mut App)) -> rune::Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn key(rt: &mut rune::Runtime<App>, key: rune::Key) {
        rt.key(rune::KeyEvent::from(key));
        rt.frame(1.0 / 60.0);
    }

    fn chapter(rt: &rune::Runtime<App>) -> Option<usize> {
        rt.state.whats_new.as_ref().map(|t| t.chapter)
    }

    #[test]
    fn the_chapter_tabs_are_in_the_tab_order_and_activate_on_return() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_whats_new);
        rt.update(|s, _| {
            if let Some(tour) = &mut s.whats_new {
                tour.hold_at(0);
            }
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.presented_focus_key().as_deref(), Some("whats-new-continue"));
        for expected in ["chapter-0", "chapter-1"] {
            key(&mut rt, rune::Key::Tab);
            assert_eq!(rt.presented_focus_key().as_deref(), Some(expected));
        }
        key(&mut rt, rune::Key::Enter);
        assert_eq!(chapter(&rt), Some(1), "Return activates the focused chapter");
        assert!(rt.state.whats_new.is_some(), "and keeps the dialog open");
    }

    #[test]
    fn right_from_a_focused_chapter_moves_focus_and_selection_together() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_whats_new_inline);
        assert_eq!(chapter(&rt), Some(1), "Inline opens selected");
        key(&mut rt, rune::Key::Tab);
        assert_eq!(rt.presented_focus_key().as_deref(), Some("chapter-0"));
        key(&mut rt, rune::Key::Tab);
        assert_eq!(rt.presented_focus_key().as_deref(), Some("chapter-1"));
        key(&mut rt, rune::Key::Right);
        assert_eq!(rt.presented_focus_key().as_deref(), Some("chapter-2"));
        assert_eq!(chapter(&rt), Some(2), "Split is selected with the focus");
        assert!(rt.find_by_role("tab", "Split").expect("the Split tab").focused);
    }

    #[test]
    fn return_activates_the_focused_chapter_after_arrowing() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_whats_new_inline);
        assert_eq!(chapter(&rt), Some(1), "Inline opens selected");
        key(&mut rt, rune::Key::Tab);
        assert_eq!(rt.presented_focus_key().as_deref(), Some("chapter-0"));
        key(&mut rt, rune::Key::Right);
        assert_eq!(rt.presented_focus_key().as_deref(), Some("chapter-1"));
        assert_eq!(chapter(&rt), Some(1));
        key(&mut rt, rune::Key::Enter);
        assert_eq!(chapter(&rt), Some(1), "Return keeps the focused Inline tab selected");
        assert_eq!(rt.presented_focus_key().as_deref(), Some("chapter-1"));
        assert!(rt.state.whats_new.is_some(), "and activates the tab instead of closing the dialog");
    }

    #[test]
    fn the_recorder_is_told_how_long_a_demo_is() {
        let timed = |version: &str| timing(releases::entry(version).unwrap());
        assert_eq!(timed("0.4.0").as_deref(), Some(r#"{"poster":6.4,"seconds":15.0,"version":"0.4.0"}"#));
        assert_eq!(timed("0.6.0"), None, "an entry with no demo has nothing to record");
    }

    #[test]
    fn each_entry_is_drawn_with_a_card_for_every_feature() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        for release in RELEASES.iter() {
            for dark in [false, true] {
                let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(dark, 1.0));
                rt.update(|s, _| {
                    crate::fixture(s);
                    s.whats_new = Some(Tour::new(release, 0.0));
                });
                rt.frame(1.0 / 60.0);
                let said: Vec<String> = rt.elements().iter().filter_map(|e| e.text.clone()).collect();
                for feature in &release.features {
                    assert!(said.contains(&keys(&feature.title)), "{}: “{}” has its card", release.version, feature.title);
                }
                assert!(rt.find_by_role("button", "Continue").is_ok(), "{}", release.version);
            }
        }
    }

    #[test]
    fn each_demo_is_drawn_at_every_beat() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        for release in RELEASES.iter().filter(|r| r.hero.is_some()) {
            let hero = release.hero.as_ref().unwrap();
            let demo = hero.demo;
            let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
            rt.update(|s, _| {
                crate::fixture(s);
                s.whats_new = Some(Tour::new(release, 0.0));
            });
            rt.frame(1.0 / 60.0);
            let mut clock = 1.0 / 60.0;
            let mut start = -demo::beats(demo, 0)[demo::entry(demo)];
            for (chapter, said) in demo.chapters().iter().enumerate() {
                for (beat, at) in demo::beats(demo, chapter).iter().enumerate() {
                    let to = start + at + 0.05;
                    if to < clock {
                        continue;
                    }
                    rt.frame(to - clock);
                    clock = to;
                    let tour = rt.state.whats_new.as_ref().unwrap();
                    assert_eq!((tour.chapter, tour.beat), (chapter, beat), "{demo:?} at {to:.2} s");
                    let all = rt.elements();
                    let stage =
                        all.iter().find(|e| e.key.as_deref() == Some("whats-new-stage")).unwrap_or_else(|| panic!("{demo:?} has no stage at {to:.2} s"));
                    assert_eq!(stage.accessible_name, Some(format!("{}: {}", hero.title, said.caption)), "{demo:?} at {to:.2} s");
                }
                start += demo::length(demo, chapter);
            }
        }
    }
}
