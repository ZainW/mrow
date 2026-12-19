//! The demos the sheet plays, each a pose per beat drawn with the app's own views. Review commit
//! by commit is a small Changes tab over a made-up change to a cat feeder: the hunk in each diff
//! view, then the same work commit by commit. Coming back to a review is `returning`'s.

mod returning;

use std::sync::LazyLock;

use rune::{El, Spring, SpringPair, Transition, col, el, icon, row, text};
use rune_kit::{Kit, SegmentedControl};

use crate::data::diff::{DiffMode, Item, LineKind};
use crate::data::models::FileDiff;
use crate::data::releases::Demo;
use crate::ui::components::{chip, filled_mark, keys};
use crate::ui::diff;
use crate::ui::icons as I;
use crate::ui::theme::{CARD_RADIUS, GUTTER, MEDIUM, Pal, SEMIBOLD, mono, ui};

/// The beat a chapter picked by hand starts on, where its view has arrived. Review commit by
/// commit flips a switch first, so its chapters start on the beat after; a return visit's
/// chapters each open on a view of their own.
pub fn entry(demo: Demo) -> usize {
    match demo {
        Demo::CommitByCommit => 1,
        Demo::ReturnVisit => 0,
    }
}

/// When each beat of a chapter starts, in seconds from the chapter's start.
pub fn beats(demo: Demo, chapter: usize) -> &'static [f64] {
    match demo {
        Demo::CommitByCommit => match chapter {
            // The switch flips, then the commits come; the first is read, folds, and ] opens the next.
            3 => &[0.0, 0.45, 1.6, 2.3, 3.7],
            // The switch flips, then the rows follow it.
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

/// The beat that stands for a chapter when it doesn't play (Reduce Motion).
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

/// Whether the pose at `beat` arrives with motion. Review commit by commit moves at every beat.
/// On a return visit only a chapter's arrival does: what its keys do (a file marked viewed, a
/// thread folding, a list filling) lands at once, as it does in the app.
pub fn moves(demo: Demo, beat: usize) -> bool {
    match demo {
        Demo::CommitByCommit => true,
        Demo::ReturnVisit => beat == 0,
    }
}

/// The moment that stands for a demo where it can't play (the site's poster): the end of a
/// beat, as a chapter and a beat of it.
fn poster(demo: Demo) -> (usize, usize) {
    match demo {
        // Inline, just before Split takes over.
        Demo::CommitByCommit => (1, 1),
        // The files to read again, before V marks the first.
        Demo::ReturnVisit => (0, 0),
    }
}

/// One loop of a demo as a recording of the sheet runs: how long it is, and when the poster's
/// moment comes, in seconds from the recording's start.
pub struct Timing {
    pub seconds: f64,
    pub poster: f64,
}

pub fn timing(demo: Demo) -> Timing {
    let lengths = |chapters: std::ops::Range<usize>| chapters.map(|c| length(demo, c)).sum::<f64>();
    // The sheet opens on its first chapter's entry beat, so a recording runs that far ahead of
    // the chapters' clock.
    let lead = beats(demo, 0)[entry(demo)];
    let (chapter, beat) = poster(demo);
    let ends = beats(demo, chapter).get(beat + 1).copied().unwrap_or_else(|| length(demo, chapter));
    // A frame short of the beat's end, so the poster never shows the next one.
    Timing { seconds: lengths(0..demo.chapters().len()), poster: lengths(0..chapter) + ends - lead - 0.05 }
}

/// What the stage shows at one beat.
pub enum Pose {
    Diffs(Diffs),
    Returning(returning::Pose),
}

/// A pose of review commit by commit.
pub struct Diffs {
    /// The Files | Commits switch.
    commits: bool,
    /// The diff view switch.
    mode: DiffMode,
    view: View,
    /// The ] keycap, as it's pressed.
    key: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    File(DiffMode),
    /// The commits, `open` showing its diff and the first `viewed` marked viewed.
    Commits {
        open: usize,
        viewed: usize,
    },
}

/// Where the demo was at the end of the chapter before, which a chapter's first beat still
/// shows while its switch flips.
const LAST: View = View::Commits { open: 1, viewed: 1 };

pub fn pose(demo: Demo, chapter: usize, beat: usize) -> Pose {
    match demo {
        Demo::CommitByCommit => {
            let arrived = beat >= entry(demo);
            let file = |mode, before| Diffs { commits: false, mode, view: if arrived { View::File(mode) } else { before }, key: false };
            Pose::Diffs(match chapter {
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
                    Diffs { commits: true, mode: DiffMode::Split, view, key: beat == 3 }
                }
            })
        }
        Demo::ReturnVisit => Pose::Returning(returning::pose(chapter, beat)),
    }
}

// MARK: The change

const PATH: &str = "src/feeder.rs";

/// The whole change, as the Files view shows it.
const CHANGE: &str = "@@ -9,3 +9,4 @@ pub fn serve(cat: &Cat) -> Portion {
-    let grams = bowl.size / 2;
+    let grams = cat.kg * PER_KG;
+    cat.fed_at.set(now());
     log::info!(\"{} ate\", cat);
-    Portion::dry(grams)
+    Portion::wet(grams)
";

/// The same change as its three commits, oldest first: sha, title, diff.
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

/// A made-up changed file, its lines parsed as a loaded one's are.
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

// MARK: Stage

/// Folds and rows coming and going: a quick fade, the space they took closing behind them.
const ROWS: SpringPair = SpringPair::new(Spring::new(0.3, 0.0), Spring::new(0.2, 0.0));

/// A row's content changing shape: the old gone quickly, so the two are barely seen together.
const SWAP: SpringPair = SpringPair::new(Spring::new(0.25, 0.0), Spring::new(0.1, 0.0));

/// The stage: a window's worth of chrome around the app in the pose's state. It's a picture:
/// nothing on it takes the pointer.
pub fn stage(p: &Pal, k: &Kit, pose: &Pose) -> El {
    match pose {
        Pose::Diffs(pose) => diffs(p, k, pose),
        Pose::Returning(pose) => returning::stage(p, k, pose),
    }
}

/// The window's gutter around what a stage shows: 8 points of chrome, the corners 12 + 8.
fn frame(p: &Pal, height: f32, inside: El) -> El {
    col().w_full().h(height).padding(GUTTER).radius(CARD_RADIUS + GUTTER).fill(p.chrome).child(inside.inert().a11y_hidden())
}

/// The card a review sits on, as the window draws it.
fn card(p: &Pal) -> El {
    col().w_full().h_full().padding(14.0).radius(CARD_RADIUS).clip_rounded(CARD_RADIUS).fill(p.paper).border(1.0, p.line)
}

/// The Changes tab on a card, in the pose's state.
fn diffs(p: &Pal, k: &Kit, pose: &Diffs) -> El {
    let bar = row()
        .w_full()
        .h(28.0)
        .center_y()
        .child(switch(k, &["Files", "Commits"], pose.commits as usize, "Review by"))
        .child(el().grow(1.0))
        .child(switch(k, &DiffMode::ALL.map(DiffMode::name), DiffMode::ALL.iter().position(|m| *m == pose.mode).unwrap_or(0), "Diff view"));
    let view = match pose.view {
        View::File(mode) => file_view(p, k, mode).key("files"),
        View::Commits { open, viewed } => commits_view(p, k, pose.mode, open, viewed).key("commits"),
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

/// The app's segmented switch, drawn at a pose rather than picked from.
fn switch(k: &Kit, labels: &[&str], at: usize, label: &str) -> El {
    SegmentedControl::new(labels, Some(at)).label(label).fit().build(k)
}

/// The file's header and its rows in `mode`, each row keyed by the line it's anchored on, so a
/// line that stays from one view to the next moves rather than being redrawn.
fn file_view(p: &Pal, k: &Kit, mode: DiffMode) -> El {
    let f = &*CHANGE_FILE;
    let digits = diff::file_digits(f);
    let mut rows = col().w_full();
    for item in diff::items(f, mode).iter() {
        rows = rows
            .child(row_view(p, k, f, *item, mode, digits).key(format!("line-{}", item.anchor())).transition(Transition::opacity().hold_layout().springs(ROWS)));
    }
    col()
        .w_full()
        .radius(10.0)
        .clip_rounded(10.0)
        .border(1.0, p.strong_line)
        .fill(p.paper)
        .child(file_header(p, f))
        .child(el().w_full().h(1.0).fill(p.strong_line))
        .child(rows)
}

/// One row of a diff, as the Changes tab draws it in `mode`. Its content is keyed by the mode,
/// so a row that changes shape fades from one to the other while its height moves.
fn row_view(p: &Pal, k: &Kit, f: &FileDiff, item: Item, mode: DiffMode, digits: usize) -> El {
    let line = |l: usize| diff::line_view(p, &f.lines[l], diff::line_spans(p, k, f, l), digits, None);
    let content = match item {
        Item::Line(l) if mode == DiffMode::Split && f.lines[l].kind == LineKind::Context => {
            diff::split_context(p, &f.lines[l], diff::line_spans(p, k, f, l), digits, None, None)
        }
        Item::Line(l) => line(l),
        Item::Merged { old, new } => diff::merged_view(p, k, f, old, new, digits, None),
        Item::Pair(old, new) => diff::split_view(p, k, f, old.map(|l| (l, None)), new.map(|l| (l, None)), digits, None),
    };
    el().w_full().child(content.key(format!("{mode:?}")).transition(Transition::opacity().springs(SWAP)))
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

/// The commits, oldest first: each a header card, the open one with its diff under it. A
/// commit marked viewed folds, as it does in the app.
fn commits_view(p: &Pal, k: &Kit, mode: DiffMode, open: usize, viewed: usize) -> El {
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
            let f = &COMMIT_FILES[c];
            let digits = diff::file_digits(f);
            let mut rows = col().w_full().child(el().w_full().h(1.0).fill(p.strong_line));
            for item in diff::items(f, mode).iter().filter(|i| f.lines[i.anchor()].kind != LineKind::Hunk) {
                rows = rows.child(row_view(p, k, f, *item, mode, digits).key(format!("line-{}", item.anchor())));
            }
            card = card.child(rows.key("diff").transition(Transition::opacity().hold_layout().springs(ROWS)));
        }
        list = list.child(card);
    }
    list
}

fn commit_header(p: &Pal, sha: &str, title: &str, read: bool) -> El {
    let mark = if read { filled_mark(&I::DISC, &I::SMALL_CHECK, p.green, p.paper, 12.0) } else { icon(&I::PLAIN_CIRCLE, 12.0).color(p.tertiary) };
    let check = if read { filled_mark(&I::ROUNDED_FILL, &I::SMALL_CHECK, p.accent, p.paper, 13.0) } else { icon(&I::SQUARE, 13.0).color(p.tertiary) };
    let mut viewed =
        row().h(22.0).px(6.0).gap(5.0).center_y().radius(6.0).child(check).child(text("Viewed").font(ui(12.0, MEDIUM)).color(p.secondary).single_line());
    if read {
        viewed = viewed.fill(p.accent_soft);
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

/// The key a beat pressed, held up in the corner of the card as it's pressed: its caps, then
/// what it did. `caps` is none for a command whose keys were taken off it.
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

    /// What `scripts/whats-new-demo.sh` had written into it before it asked: three chapters of
    /// 3.4 s and Commits at 4.8 s, and a poster 0.4 s before Split takes over.
    #[test]
    fn a_recording_of_commit_by_commit_is_timed_as_it_was() {
        let timing = timing(Demo::CommitByCommit);
        assert!((timing.seconds - 15.0).abs() < 1e-9 && (timing.poster - 6.4).abs() < 1e-9, "{} {}", timing.seconds, timing.poster);
    }

    /// A recording loops cleanly only when it's as long as the loop, and it's made in whole
    /// seconds. The poster is the list of files to read again, before V marks the first.
    #[test]
    fn a_return_visit_loops_in_whole_seconds_with_its_poster_in_the_first_chapter() {
        let timing = timing(Demo::ReturnVisit);
        assert!((timing.seconds - timing.seconds.round()).abs() < 1e-9, "{}", timing.seconds);
        assert!(timing.poster > 0.0 && timing.poster < beats(Demo::ReturnVisit, 0)[1], "{}", timing.poster);
    }
}
