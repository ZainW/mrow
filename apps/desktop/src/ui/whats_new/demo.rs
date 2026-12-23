mod returning;

use std::cell::OnceCell;
use std::sync::LazyLock;

use rune::{El, Spring, SpringPair, Transition, col, el, icon, row, text};
use rune_kit::diff::{DiffRowKind, DiffState, DiffView};
use rune_kit::{Kit, SegmentedControl};

use crate::app::App;
use crate::data::diff::DiffMode;
use crate::data::models::FileDiff;
use crate::data::patch::{self, Lines};
use crate::data::releases::Demo;
use crate::ui::components::{chip, filled_mark, keys};
use crate::ui::detail::{diff_view, line_rows};
use crate::ui::icons as I;
use crate::ui::theme::{CARD_RADIUS, GUTTER, MEDIUM, Pal, SEMIBOLD, mono, ui};

pub fn entry(demo: Demo) -> usize {
    match demo {
        Demo::CommitByCommit => 1,
        Demo::ReturnVisit => 0,
    }
}

pub fn beats(demo: Demo, chapter: usize) -> &'static [f64] {
    match demo {
        Demo::CommitByCommit => match chapter {
            3 => &[0.0, 0.45, 1.6, 2.3, 3.7],
            _ => &[0.0, 0.35],
        },
        Demo::ReturnVisit => returning::beats(chapter),
    }
}

pub fn length(demo: Demo, chapter: usize) -> f64 {
    match demo {
        Demo::CommitByCommit => {
            if chapter == 3 {
                4.8
            } else {
                3.4
            }
        }
        Demo::ReturnVisit => returning::length(chapter),
    }
}

pub fn still(demo: Demo, chapter: usize) -> usize {
    match demo {
        Demo::CommitByCommit => {
            if chapter == 3 {
                3
            } else {
                entry(demo)
            }
        }
        Demo::ReturnVisit => returning::still(chapter),
    }
}

pub fn moves(demo: Demo, beat: usize) -> bool {
    match demo {
        Demo::CommitByCommit => true,
        Demo::ReturnVisit => beat == 0,
    }
}

fn poster(demo: Demo) -> (usize, usize) {
    match demo {
        Demo::CommitByCommit => (1, 1),
        Demo::ReturnVisit => (0, 0),
    }
}

pub struct Timing {
    pub seconds: f64,
    pub poster: f64,
}

const JUST_BEFORE: f64 = 0.05;

pub fn timing(demo: Demo) -> Timing {
    let lengths = |chapters: std::ops::Range<usize>| chapters.map(|c| length(demo, c)).sum::<f64>();
    let lead = beats(demo, 0)[entry(demo)];
    let (chapter, beat) = poster(demo);
    let ends = beats(demo, chapter).get(beat + 1).copied().unwrap_or_else(|| length(demo, chapter));
    Timing { seconds: lengths(0..demo.chapters().len()), poster: lengths(0..chapter) + ends - lead - JUST_BEFORE }
}

pub enum Pose {
    Change(Change),
    Returning(returning::Pose),
}

pub struct Change {
    commits: bool,
    mode: DiffMode,
    view: View,
    key: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    File(DiffMode),
    Commits { open: usize, viewed: usize },
}

const LAST: View = View::Commits { open: 1, viewed: 1 };

pub fn pose(demo: Demo, chapter: usize, beat: usize) -> Pose {
    match demo {
        Demo::CommitByCommit => {
            let arrived = beat >= entry(demo);
            let file = |mode, before| Change { commits: false, mode, view: if arrived { View::File(mode) } else { before }, key: false };
            Pose::Change(match chapter {
                0 => file(DiffMode::Unified, LAST),
                1 => file(DiffMode::Inline, View::File(DiffMode::Unified)),
                2 => file(DiffMode::Split, View::File(DiffMode::Inline)),
                _ => {
                    let view = match beat {
                        0 => View::File(DiffMode::Split),
                        1 => View::Commits { open: 0, viewed: 0 },
                        2 => View::Commits { open: 0, viewed: 1 },
                        _ => LAST,
                    };
                    Change { commits: true, mode: DiffMode::Split, view, key: beat == 3 }
                }
            })
        }
        Demo::ReturnVisit => Pose::Returning(returning::pose(chapter, beat)),
    }
}

const PATH: &str = "src/feeder.rs";

const CHANGE: &str = "@@ -9,3 +9,4 @@ pub fn serve(cat: &Cat) -> Portion {
-    let grams = bowl.size / 2;
+    let grams = cat.kg * PER_KG;
+    cat.fed_at.set(now());
     log::info!(\"{} ate\", cat);
-    Portion::dry(grams)
+    Portion::wet(grams)
";

const COMMITS: [(&str, &str, &str); 3] = [
    (
        "a41c09e",
        "Weigh each portion by the cat",
        "@@ -9,2 +9,2 @@\n-    let grams = bowl.size / 2;\n+    let grams = cat.kg * PER_KG;\n     log::info!(\"{} ate\", cat);\n",
    ),
    ("7d2f6b1", "Serve wet food", "@@ -11,2 +11,2 @@\n-    Portion::dry(grams)\n+    Portion::wet(grams)\n }\n"),
    (
        "e90b3c4",
        "Remember when each cat ate",
        "@@ -9,2 +9,3 @@\n     let grams = cat.kg * PER_KG;\n+    cat.fed_at.set(now());\n     log::info!(\"{} ate\", cat);\n",
    ),
];

fn file(path: &str, diff: &str, new_file: bool) -> FileDiff {
    FileDiff {
        old_path: path.into(),
        new_path: path.into(),
        diff: diff.into(),
        new_file,
        renamed_file: false,
        deleted_file: false,
        too_large: false,
        collapsed: false,
        generated_file: false,
        lines: vec![],
        added: 0,
        removed: 0,
        digest: 0,
    }
    .prepared()
}

static CHANGE_FILE: LazyLock<FileDiff> = LazyLock::new(|| file(PATH, CHANGE, false));
static COMMIT_FILES: LazyLock<Vec<FileDiff>> = LazyLock::new(|| COMMITS.iter().map(|(_, _, d)| file(PATH, d, false)).collect());

const ROWS: SpringPair = SpringPair::new(Spring::new(0.3, 0.0), Spring::new(0.2, 0.0));

const SWAP: SpringPair = SpringPair::new(Spring::new(0.25, 0.0), Spring::new(0.1, 0.0));

pub fn stage(s: &App, p: &Pal, k: &Kit, pose: &Pose) -> El {
    match pose {
        Pose::Change(pose) => tour(s, p, k, pose),
        Pose::Returning(pose) => returning::stage(s, p, k, pose),
    }
}

fn frame(p: &Pal, height: f32, inside: El) -> El {
    col().w_full().h(height).padding(GUTTER).radius(CARD_RADIUS + GUTTER).fill(p.chrome).child(inside.inert().a11y_hidden())
}

fn card(p: &Pal) -> El {
    col().w_full().h_full().padding(14.0).radius(CARD_RADIUS).clip_rounded(CARD_RADIUS).fill(p.paper).border(1.0, p.line)
}

fn tour(s: &App, p: &Pal, k: &Kit, pose: &Change) -> El {
    let bar = row()
        .w_full()
        .h(28.0)
        .center_y()
        .child(switch(k, &["Files", "Commits"], pose.commits as usize, "Review by"))
        .child(el().grow(1.0))
        .child(switch(k, &DiffMode::ALL.map(DiffMode::name), DiffMode::ALL.iter().position(|m| *m == pose.mode).unwrap_or(0), "Diff view"));
    let view = match pose.view {
        View::File(mode) => file_view(s, p, k, mode).key("files"),
        View::Commits { open, viewed } => commits_view(s, p, k, open, viewed).key("commits"),
    };
    let mut card = card(p).gap(12.0).child(bar).child(el().w_full().grow(1.0).min_h(0.0).child(view.transition(Transition::opacity().springs(ROWS))));
    if pose.key {
        let cap = el()
            .min_w(22.0)
            .h(22.0)
            .px(6.0)
            .center()
            .radius(5.0)
            .fill(p.elevated)
            .border_sides([1.0, 1.0, 2.0, 1.0], p.strong_line)
            .child(text(keys("]")).font(mono(12.0, MEDIUM)).color(p.text).single_line());
        card = card.child(key_tag(p, "keycap".to_string(), Some(cap), "Next commit"));
    }
    frame(p, 284.0, card)
}

fn switch(k: &Kit, labels: &[&str], at: usize, label: &str) -> El {
    SegmentedControl::new(labels, Some(at)).label(label).fit().build(k)
}

/// A diff of the demos' made-up files. They're built once, the first time a demo is on screen.
struct Drawn {
    file: FileDiff,
    lines: Lines,
    diff: DiffState,
}

impl Drawn {
    fn new(file: &FileDiff, mode: DiffMode) -> Drawn {
        let drawn = patch::file(file);
        let mut diff = DiffState::new(vec![if mode == DiffMode::Inline { patch::inline(&drawn) } else { drawn }]);
        diff.set_mode(diff_view::kit_mode(mode));
        Drawn { file: file.clone(), lines: Lines::of(file), diff }
    }
}

#[derive(Default)]
pub struct Diffs(OnceCell<Vec<Drawn>>);

const COMMIT: usize = DiffMode::ALL.len();
const RETURNING: usize = COMMIT + COMMITS.len();

impl Diffs {
    fn drawn(&self) -> &Vec<Drawn> {
        self.0.get_or_init(|| {
            let mut drawn: Vec<Drawn> = DiffMode::ALL.iter().map(|&mode| Drawn::new(&CHANGE_FILE, mode)).collect();
            drawn.extend(COMMIT_FILES.iter().map(|file| Drawn::new(file, DiffMode::Split)));
            drawn.extend(returning::diffs());
            drawn
        })
    }
}

type Header = Box<dyn Fn(&FileDiff) -> El>;

/// With no `header` it's the lines alone.
fn code(s: &App, p: &Pal, k: &Kit, at: usize, header: Option<Header>, under: fn(&Pal) -> El) -> El {
    let (pal, bare) = (*p, header.is_none());
    let view = DiffView::new(
        move |s: &App| &s.demo_diffs.drawn()[at].diff,
        move |s: &mut App| {
            s.demo_diffs.drawn();
            &mut s.demo_diffs.0.get_mut().expect("built just above")[at].diff
        },
    );
    view.key(format!("demo-diff-{at}"))
        .look(diff_view::look(p, k))
        .code_font(diff_view::code_font())
        .header_height(diff_view::HEADER)
        .whole(true)
        .file_header(move |s: &App, _, _| header.as_ref().map_or_else(el, |header| header(&s.demo_diffs.drawn()[at].file)))
        .annotation(move |_: &App, _| under(&pal))
        .decorate_row(move |s: &App, meta, row| {
            if bare && meta.kind != DiffRowKind::Line {
                return el();
            }
            let drawn = &s.demo_diffs.drawn()[at];
            line_rows::dress(&pal, &drawn.file, &drawn.lines, &drawn.diff, meta, None, |_| Vec::new(), row)
        })
        .build(s, k)
}

fn file_view(s: &App, p: &Pal, k: &Kit, mode: DiffMode) -> El {
    let at = DiffMode::ALL.iter().position(|m| *m == mode).unwrap_or(0);
    let pal = *p;
    let code = code(s, p, k, at, Some(Box::new(move |file| diff_view::headed(&pal, file_header(&pal, file)))), |_| el());
    col().w_full().radius(10.0).clip_rounded(10.0).border(1.0, p.strong_line).fill(p.paper).child(code.transition(Transition::opacity().springs(SWAP)))
}

fn file_header(p: &Pal, f: &FileDiff) -> El {
    row()
        .w_full()
        .h(34.0)
        .pl(12.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .child(icon(&I::CHEVRON_DOWN, 11.0).color(p.tertiary))
        .child(text(f.new_path.clone()).font(mono(12.0, MEDIUM)).color(p.text).single_line())
        .child(el().grow(1.0))
        .child(counts(p, f.added, f.removed))
        .child(
            row()
                .h(22.0)
                .px(6.0)
                .gap(5.0)
                .center_y()
                .child(icon(&I::SQUARE, 13.0).color(p.tertiary))
                .child(text("Viewed").font(ui(12.0, MEDIUM)).color(p.secondary).single_line()),
        )
}

fn counts(p: &Pal, added: usize, removed: usize) -> El {
    let mut r = row().gap(6.0);
    if added > 0 {
        r = r.child(text(format!("+{added}")).font(mono(12.0, MEDIUM)).color(p.green).single_line());
    }
    if removed > 0 {
        r = r.child(text(format!("−{removed}")).font(mono(12.0, MEDIUM)).color(p.removed).single_line());
    }
    r
}

fn commits_view(s: &App, p: &Pal, k: &Kit, open: usize, viewed: usize) -> El {
    let mut list = col().w_full().gap(6.0);
    for (c, (sha, title, _)) in COMMITS.iter().enumerate() {
        let read = c < viewed;
        let mut card = col()
            .key(format!("commit-{c}"))
            .w_full()
            .radius(10.0)
            .clip_rounded(10.0)
            .border(1.0, p.strong_line)
            .fill(p.paper)
            .child(commit_header(p, sha, title, read));
        if c == open {
            let rows = col().w_full().child(el().w_full().h(1.0).fill(p.strong_line)).child(code(s, p, k, COMMIT + c, None, |_| el()));
            card = card.child(rows.key("diff").transition(Transition::opacity().hold_layout().springs(ROWS)));
        }
        list = list.child(card);
    }
    list
}

fn commit_header(p: &Pal, sha: &str, title: &str, read: bool) -> El {
    let mark = if read { filled_mark(&I::DISC, &I::SMALL_CHECK, p.green, p.paper, 12.0) } else { icon(&I::PLAIN_CIRCLE, 12.0).color(p.tertiary) };
    let check = if read { filled_mark(&I::ROUNDED_FILL, &I::SMALL_CHECK, p.green, p.paper, 13.0) } else { icon(&I::SQUARE, 13.0).color(p.tertiary) };
    let mut viewed =
        row().h(22.0).px(6.0).gap(5.0).center_y().radius(6.0).child(check).child(text("Viewed").font(ui(12.0, MEDIUM)).color(p.secondary).single_line());
    if read {
        viewed = viewed.fill(p.hover);
    }
    row()
        .w_full()
        .h(36.0)
        .pl(12.0)
        .pr(7.0)
        .gap(8.0)
        .center_y()
        .child(mark)
        .child(chip(p, None, sha, p.secondary, None, true))
        .child(
            text(title.to_string())
                .font(ui(13.0, SEMIBOLD))
                .color(if read { p.tertiary } else { p.text })
                .single_line()
                .truncate()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(viewed)
}

fn key_tag(p: &Pal, key: String, caps: Option<El>, says: &str) -> El {
    let tag = row()
        .h(32.0)
        .pl(if caps.is_some() { 6.0 } else { 10.0 })
        .pr(10.0)
        .gap(8.0)
        .center_y()
        .radius(9.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(4.0, 14.0, crate::ui::theme::shade(if p.dark { 0.4 } else { 0.1 }))
        .children(caps)
        .child(text(says.to_string()).font(ui(12.0, MEDIUM)).color(p.secondary).single_line());
    col()
        .key(key)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .padding(14.0)
        .items_end()
        .justify_end()
        .transition(Transition::scale(0.96).springs(SpringPair::new(Spring::new(0.2, 0.0), Spring::new(0.15, 0.0))))
        .child(tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chapter_has_its_beats_in_order_inside_its_length() {
        for demo in Demo::ALL {
            for chapter in 0..demo.chapters().len() {
                let beats = beats(demo, chapter);
                assert_eq!(beats[0], 0.0, "{demo:?} {chapter} starts on its first beat");
                assert!(beats.windows(2).all(|pair| pair[0] < pair[1]), "{demo:?} {chapter}");
                assert!(*beats.last().unwrap() < length(demo, chapter), "{demo:?} {chapter} ends after its last beat starts");
                assert!(entry(demo) < beats.len() && still(demo, chapter) < beats.len(), "{demo:?} {chapter}");
            }
        }
    }

    #[test]
    fn a_recording_of_commit_by_commit_is_timed_as_it_was() {
        let timing = timing(Demo::CommitByCommit);
        assert!((timing.seconds - 15.0).abs() < 1e-9 && (timing.poster - 6.4).abs() < 1e-9, "{} {}", timing.seconds, timing.poster);
    }

    #[test]
    fn a_return_visit_loops_in_whole_seconds_with_its_poster_in_the_first_chapter() {
        let timing = timing(Demo::ReturnVisit);
        assert!((timing.seconds - timing.seconds.round()).abs() < 1e-9, "{}", timing.seconds);
        assert!(timing.poster > 0.0 && timing.poster < beats(Demo::ReturnVisit, 0)[1], "{}", timing.poster);
    }
}
