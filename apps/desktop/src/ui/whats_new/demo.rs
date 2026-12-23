pub mod returning;

use rune::{El, Spring, SpringPair, Transition, col, row, text};
use rune_kit::Kit;

use crate::app::App;
use crate::data::models::FileDiff;
use crate::data::releases::Demo;
use crate::ui::theme::{CARD_RADIUS, GUTTER, MEDIUM, Pal, ui};

pub fn entry(demo: Demo) -> usize {
    match demo {
        Demo::ReturnVisit => 0,
    }
}

pub fn beats(demo: Demo, chapter: usize) -> &'static [f64] {
    match demo {
        Demo::ReturnVisit => returning::beats(chapter),
    }
}

pub fn length(demo: Demo, chapter: usize) -> f64 {
    match demo {
        Demo::ReturnVisit => returning::length(chapter),
    }
}

pub fn still(demo: Demo, chapter: usize) -> usize {
    match demo {
        Demo::ReturnVisit => returning::still(chapter),
    }
}

pub fn moves(demo: Demo, beat: usize) -> bool {
    match demo {
        Demo::ReturnVisit => beat == 0,
    }
}

fn poster(demo: Demo) -> (usize, usize) {
    match demo {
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

pub fn pose(demo: Demo, chapter: usize, beat: usize) -> returning::Pose {
    match demo {
        Demo::ReturnVisit => returning::pose(chapter, beat),
    }
}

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

const ROWS: SpringPair = SpringPair::new(Spring::new(0.3, 0.0), Spring::new(0.2, 0.0));

pub fn stage(s: &App, p: &Pal, k: &Kit, pose: &returning::Pose) -> El {
    returning::stage(s, p, k, pose)
}

fn frame(p: &Pal, height: f32, inside: El) -> El {
    col().w_full().h(height).padding(GUTTER).radius(CARD_RADIUS + GUTTER).fill(p.chrome).child(inside.inert().a11y_hidden())
}

fn card(p: &Pal) -> El {
    col().w_full().h_full().padding(14.0).radius(CARD_RADIUS).clip_rounded(CARD_RADIUS).fill(p.paper).border(1.0, p.line)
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
    fn a_return_visit_loops_in_whole_seconds_with_its_poster_in_the_first_chapter() {
        let timing = timing(Demo::ReturnVisit);
        assert!((timing.seconds - timing.seconds.round()).abs() < 1e-9, "{}", timing.seconds);
        assert!(timing.poster > 0.0 && timing.poster < beats(Demo::ReturnVisit, 0)[1], "{}", timing.poster);
    }
}
