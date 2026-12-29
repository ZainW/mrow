//! A range keeps to the side and the hunk it began in, since GitHub takes a comment only on lines
//! of one hunk: one dragged past that ends at the last line it could reach.

use rune::{El, el, text};

use crate::app::{App, DraftKey};
use crate::data::diff::{DiffLine, LineKind};
use crate::data::models::{CommentRange, Discussion, FileDiff, Position};
use crate::data::prefs;
use crate::ui::theme::{MEDIUM, Pal, ui};

pub fn enabled() -> bool {
    prefs::read(|p| p.experimental_line_ranges)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub old: bool,
    pub from: i64,
    pub to: i64,
}

fn label(Span { old, from, to }: Span) -> String {
    format!("{} {from}–{to}", if old { "Old lines" } else { "Lines" })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub key: DraftKey,
    first: DraftKey,
    pub span: Span,
}

#[derive(Default)]
pub struct State {
    pub written: Option<Written>,
}

impl State {
    pub fn forget(&mut self, key: &DraftKey) {
        if self.written(key).is_some() {
            self.written = None;
        }
    }

    pub fn pick(&mut self, item: &str, file: &FileDiff, old: bool, start: usize, end: usize) -> Option<DraftKey> {
        let number = |l: usize| if old { file.lines[l].old_number } else { file.lines[l].new_number };
        let header = |line: &DiffLine| line.kind == LineKind::Hunk;
        let top = file.lines[..start].iter().rposition(header).map_or(0, |l| l + 1);
        let bottom = file.lines[start..].iter().position(header).map_or(file.lines.len(), |l| start + l);
        let reach = (start.min(end).max(top)..(start.max(end) + 1).min(bottom)).filter(|&l| number(l).is_some());
        let (first, last) = (reach.clone().next()?, reach.last()?);
        let key = |l: usize| DraftKey::Line(item.into(), file.id(), l);
        let written = Written { key: key(last), first: key(first), span: Span { old, from: number(first)?, to: number(last)? } };
        (first < last).then(|| self.written.insert(written).key.clone())
    }

    pub fn written(&self, key: &DraftKey) -> Option<&Written> {
        self.written.as_ref().filter(|w| &w.key == key)
    }

    pub fn range(&self, key: &DraftKey, file: &FileDiff) -> Result<Option<CommentRange>, ()> {
        let Some(written) = self.written(key) else { return Ok(None) };
        let (DraftKey::Line(_, in_file, first), DraftKey::Line(_, _, last)) = (&written.first, &written.key) else { return Err(()) };
        let number = |l: &usize| file.lines.get(*l).and_then(|line| if written.span.old { line.old_number } else { line.new_number });
        if in_file != &file.id()
            || first >= last
            || number(first) != Some(written.span.from)
            || number(last) != Some(written.span.to)
            || !one_hunk(file, *first, *last)
        {
            return Err(());
        }
        Ok(Some(CommentRange { first: file.lines[*first].clone(), old_side: written.span.old }))
    }
}

fn one_hunk(file: &FileDiff, a: usize, b: usize) -> bool {
    file.lines.get(a.min(b)..=a.max(b)).is_some_and(|run| run.iter().all(|l| l.kind != LineKind::Hunk))
}

pub fn posting(s: &App, key: &DraftKey, file: &FileDiff) -> Result<Option<CommentRange>, ()> {
    if !enabled() {
        return Ok(None);
    }
    s.line_range.range(key, file)
}

fn caption_text(p: &Pal, words: String) -> El {
    text(words).font(ui(11.0, MEDIUM).features("'tnum' 1")).color(p.secondary).single_line()
}

pub fn caption(s: &App, p: &Pal, key: &DraftKey) -> Option<El> {
    let written = s.line_range.written(key).filter(|_| enabled())?;
    Some(caption_text(p, label(written.span)).key("line-range").pb(6.0))
}

pub fn placeholder(s: &App, key: &DraftKey, number: i64) -> String {
    match s.line_range.written(key).filter(|_| enabled()) {
        Some(written) => format!("Comment on lines {}–{}. Markdown works.", written.span.from, written.span.to),
        None => format!("Comment on line {number}. Markdown works."),
    }
}

pub fn place(position: &Position) -> Option<String> {
    let (_, from, to) = position.lines().filter(|_| enabled())?;
    Some(format!(":{from}–{to}"))
}

pub fn span(thread: &Discussion) -> Option<Span> {
    let (old, from, to) = thread.position()?.lines().filter(|_| enabled())?;
    Some(Span { old, from, to })
}

pub fn thread_caption(p: &Pal, thread: &Discussion) -> Option<El> {
    Some(el().w_full().px(14.0).pt(10.0).child(caption_text(p, label(span(thread)?))))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use rune::{Env, Key, KeyEvent, Mods, PhysicalInput, Runtime};

    use super::*;
    use crate::data::models::{LineRange, MergeRequest, RangeEnd};
    use crate::data::store::Loadable;
    use crate::ui::detail::{Tab, diff_view, find, step_thread};

    const ITEM: &str = "mr";

    fn two_hunks() -> FileDiff {
        let diff = "@@ -1,4 +1,5 @@\n one\n two\n-three\n+THREE\n+three and a half\n four\n@@ -20,2 +21,2 @@\n twenty\n-twenty-one\n+TWENTY-ONE\n";
        let mut file = crate::fixtures::big_diff(1, 8).remove(0);
        file.diff = diff.into();
        file.lines = DiffLine::parse(diff);
        file
    }

    fn key(file: &FileDiff, l: usize) -> DraftKey {
        DraftKey::Line(ITEM.into(), file.id(), l)
    }

    #[test]
    fn a_range_keeps_to_its_side_and_the_hunk_it_began_in_and_ends_under_the_bottom_line() {
        let file = two_hunks();
        let picked = |old: bool, start: usize, end: usize| {
            let mut s = State::default();
            let key = s.pick(ITEM, &file, old, start, end)?;
            Some((key, s.written?.span))
        };
        let new = Span { old: false, from: 2, to: 5 };
        assert_eq!(picked(false, 2, 6), Some((key(&file, 6), new)));
        assert_eq!(picked(false, 6, 2), Some((key(&file, 6), new)), "dragged up");
        assert_eq!(picked(false, 2, 10), Some((key(&file, 6), new)), "past the hunk's end");
        assert_eq!(picked(false, 10, 1), Some((key(&file, 10), Span { old: false, from: 21, to: 22 })), "and past its head");
        assert_eq!(picked(true, 2, 5), Some((key(&file, 3), Span { old: true, from: 2, to: 3 })), "the old side has no line past the removed one");
        assert_eq!(picked(true, 3, 5), None, "one line of that side is a comment on a line");
        assert_eq!(picked(false, 4, 4), None);
    }

    #[test]
    fn posting_says_the_first_line_or_that_the_diff_moved() {
        let file = two_hunks();
        let mut s = State::default();
        assert_eq!(s.range(&key(&file, 6), &file), Ok(None), "a comment on one line has no range");
        let last = s.pick(ITEM, &file, true, 2, 3).expect("two lines");
        assert_eq!(last, key(&file, 3));
        let range = s.range(&last, &file).expect("the lines are where they were").expect("a range");
        assert_eq!((range.first.clone(), range.old_side), (file.lines[2].clone(), true));
        assert_eq!(s.range(&key(&file, 6), &file), Ok(None), "another line's box isn't this range's");
        let mut moved = file.clone();
        moved.lines.insert(1, file.lines[1].clone());
        assert_eq!(s.range(&last, &moved), Err(()));
        s.forget(&key(&file, 6));
        assert!(s.written.is_some(), "another box closing leaves it");
        s.forget(&last);
        assert!(s.written.is_none());
    }

    #[test]
    fn a_thread_on_several_lines_names_them_where_the_experiment_is_on() {
        let _serial = crate::test_support::serial();
        let end = |line: i64| RangeEnd { line_code: None, kind: Some("new".into()), old_line: None, new_line: Some(line) };
        let position = Position {
            new_path: Some("a.rs".into()),
            old_path: Some("a.rs".into()),
            new_line: Some(18),
            old_line: None,
            head_sha: None,
            line_range: Some(LineRange { start: end(12), end: end(18) }),
        };
        for on in [true, false] {
            prefs::set_ephemeral(Some(prefs::Prefs { experimental_line_ranges: on, ..prefs::Prefs::default() }));
            assert_eq!(place(&position), on.then(|| ":12–18".to_string()), "experiment {on}");
        }
    }

    fn window(on: bool, scene: impl FnOnce(&mut App) + 'static) -> Runtime<App> {
        prefs::set_ephemeral(Some(prefs::Prefs { experimental_line_ranges: on, ..prefs::Prefs::default() }));
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|app, _| scene(app));
        frames(&mut rt, 30);
        rt
    }

    fn changes(on: bool) -> (Runtime<App>, MergeRequest, FileDiff) {
        changes_to(on, crate::fixtures::big_diff(1, 600).remove(0))
    }

    fn changes_to(on: bool, file: FileDiff) -> (Runtime<App>, MergeRequest, FileDiff) {
        let shown = vec![file.clone()];
        let rt = window(on, move |app| {
            let (accounts, diffs, threads) = crate::fixtures::load();
            app.store.load_fixture(accounts, diffs, threads);
            let id = app.store.visible_items().first().map(|m| m.id.clone()).expect("a review");
            app.store.select(Some(id.clone()));
            app.store.diffs.insert(id.clone(), Loadable::Loaded(Arc::new(shown)));
            app.store.discussions.insert(id.clone(), Loadable::Loaded(Rc::new(Vec::new())));
            app.detail_tabs.insert(id, Tab::Changes);
        });
        let item = rt.state.store.selected().cloned().expect("the review");
        (rt, item, file)
    }

    fn frames(rt: &mut Runtime<App>, n: usize) {
        for _ in 0..n {
            rt.frame(1.0 / 60.0);
        }
    }

    fn code(rt: &Runtime<App>, file: &FileDiff, l: usize) -> Vec<[f32; 4]> {
        let wanted = file.lines[l].text.as_str();
        let says = |text: &str| text.replace('\u{200b}', "") == wanted;
        let room = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(diff_view::CARD)).expect("the diff").rect;
        let inside = |rect: &[f32; 4]| rect[1] > room[1] + 40.0 && rect[1] + rect[3] < room[1] + room[3];
        let mut at: Vec<[f32; 4]> = rt.elements().into_iter().filter(|e| e.text.as_deref().is_some_and(says) && inside(&e.rect)).map(|e| e.rect).collect();
        at.sort_by(|a, b| a[0].total_cmp(&b[0]));
        at
    }

    fn number(rt: &Runtime<App>, file: &FileDiff, l: usize) -> (f32, f32) {
        let rect = *code(rt, file, l).last().unwrap_or_else(|| panic!("line {l} is on screen"));
        (rect[0] - 24.0, rect[1] + rect[3] / 2.0)
    }

    fn context(file: &FileDiff) -> Vec<usize> {
        (0..file.lines.len()).filter(|&l| file.lines[l].kind == LineKind::Context).collect()
    }

    fn drag(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) {
        rt.pointer_move(from.0, from.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(from.0, from.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(to.0, to.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(to.0, to.1);
        frames(rt, 3);
    }

    fn said(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some("line-range")).and_then(|e| e.text)
    }

    fn lit(rt: &Runtime<App>) -> Option<(bool, i64, i64)> {
        let range = rt.state.diff_view.of(rt.state.store.selected_id.as_ref()?)?.selection()?;
        Some((range.start.side == rune_kit::diff::Side::Old, range.start.line.min(range.end.line).into(), range.start.line.max(range.end.line).into()))
    }

    fn escape(rt: &mut Runtime<App>) {
        rt.key(KeyEvent::from(Key::Escape));
        frames(rt, 2);
    }

    #[test]
    fn dragging_down_the_numbers_opens_one_box_under_the_last_line() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        let lines = context(&file);
        let (first, last) = (lines[1], lines[3]);
        let (from, to) = (number(&rt, &file, first), number(&rt, &file, last));
        drag(&mut rt, from, to);
        let key = DraftKey::Line(item.id.clone(), file.id(), last);
        assert_eq!(rt.state.line_comment, Some(key.clone()), "the box is under the last line");
        let numbered = |l: usize| file.lines[l].new_number.unwrap();
        assert_eq!(rt.state.line_range.written(&key).map(|w| (w.span.from, w.span.to)), Some((numbered(first), numbered(last))));
        assert_eq!(said(&rt), Some(format!("Lines {}–{}", numbered(first), numbered(last))));
        assert_eq!(lit(&rt), Some((false, numbered(first), numbered(last))), "its lines stay lit while it's written");
        escape(&mut rt);
        assert!(rt.state.line_comment.is_none() && lit(&rt).is_none() && said(&rt).is_none());
    }

    #[test]
    fn a_drag_past_the_hunk_lights_only_the_lines_the_comment_is_on() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes_to(true, two_hunks());
        let (from, to) = (number(&rt, &file, 2), number(&rt, &file, 10));
        drag(&mut rt, from, to);
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(item.id.clone(), file.id(), 6)));
        assert_eq!(lit(&rt), Some((false, 2, 5)));
    }

    #[test]
    fn shift_click_picks_through_to_another_number_and_escape_lets_go() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        let lines = context(&file);
        let numbered = |l: usize| file.lines[l].new_number.unwrap();
        let at = number(&rt, &file, lines[1]);
        drag(&mut rt, at, at);
        assert!(rt.state.line_comment.is_none(), "a click on a number opens nothing");
        assert_eq!(lit(&rt), Some((false, numbered(lines[1]), numbered(lines[1]))));
        escape(&mut rt);
        assert_eq!(lit(&rt), None, "Escape lets go of the line");
        drag(&mut rt, at, at);
        rt.physical_input(PhysicalInput::Modifiers(Mods { shift: true, ..Default::default() }));
        let to = number(&rt, &file, lines[3]);
        drag(&mut rt, to, to);
        rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
        let key = DraftKey::Line(item.id.clone(), file.id(), lines[3]);
        assert_eq!(rt.state.line_range.written(&key).map(|w| w.span.from), Some(numbered(lines[1])));
        assert_eq!(rt.state.line_comment, Some(key));
    }

    #[test]
    fn shift_click_reaches_a_line_that_was_scrolled_to() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        let first = context(&file)[1];
        let from = number(&rt, &file, first);
        drag(&mut rt, from, from);
        for _ in 0..40 {
            rt.wheel(800.0, 600.0, -300.0);
            rt.frame(1.0 / 60.0);
        }
        frames(&mut rt, 20);
        assert!(code(&rt, &file, first).is_empty());
        let last = *context(&file).iter().find(|&&l| code(&rt, &file, l).first().is_some_and(|at| at[1] > 600.0)).expect("a line on screen");
        let to = number(&rt, &file, last);
        rt.physical_input(PhysicalInput::Modifiers(Mods { shift: true, ..Default::default() }));
        drag(&mut rt, to, to);
        rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
        let numbered = |l: usize| file.lines[l].new_number.unwrap();
        let written = rt.state.line_range.written(&DraftKey::Line(item.id.clone(), file.id(), last)).map(|w| (w.span.from, w.span.to));
        assert_eq!(written, Some((numbered(first), numbered(last))));
    }

    #[test]
    fn in_a_split_diff_each_column_picks_its_own_side() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes_to(true, two_hunks());
        rt.update(|_, _| prefs::update(|p| p.diff_mode = crate::data::diff::DiffMode::Split));
        frames(&mut rt, 10);
        let (first, last) = (1, 2);
        for old in [true, false] {
            let column = |rt: &Runtime<App>, l: usize| {
                let both = code(rt, &file, l);
                assert_eq!(both.len(), 2, "line {l} on both sides");
                let rect = both[usize::from(!old)];
                (rect[0] - 24.0, rect[1] + rect[3] / 2.0)
            };
            let (from, to) = (column(&rt, first), column(&rt, last));
            drag(&mut rt, from, to);
            let key = DraftKey::Line(item.id.clone(), file.id(), last);
            let numbered = |l: usize| if old { file.lines[l].old_number } else { file.lines[l].new_number }.unwrap();
            assert_eq!(rt.state.line_range.written(&key).map(|w| w.span), Some(Span { old, from: numbered(first), to: numbered(last) }));
            assert_eq!(said(&rt), Some(format!("{} {}–{}", if old { "Old lines" } else { "Lines" }, numbered(first), numbered(last))));
            assert_eq!(rt.state.line_range.range(&key, &file).map(|r| r.map(|r| r.old_side)), Ok(Some(old)));
            escape(&mut rt);
        }
    }

    #[test]
    fn a_comment_that_lands_lets_go_of_its_lines() {
        let _serial = crate::test_support::serial();
        let (mut rt, item, file) = changes(true);
        let lines = context(&file);
        let (from, to) = (number(&rt, &file, lines[1]), number(&rt, &file, lines[2]));
        drag(&mut rt, from, to);
        let key = DraftKey::Line(item.id.clone(), file.id(), lines[2]);
        assert!(rt.state.line_range.written(&key).is_some() && lit(&rt).is_some());
        rt.update(move |s, _| {
            s.posting.insert(7, key);
            s.store.finished.insert(7, true);
            s.settle_posts();
        });
        frames(&mut rt, 2);
        assert!(rt.state.line_comment.is_none() && rt.state.line_range.written.is_none() && lit(&rt).is_none() && said(&rt).is_none());
    }

    #[test]
    fn the_lines_of_the_thread_the_keys_are_on_are_lit_until_they_move_on() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, crate::scene_line_range_thread);
        assert_eq!(lit(&rt), Some((false, 24, 28)));
        rt.update(|s, tx| assert!(step_thread(s, tx, true, false)));
        frames(&mut rt, 10);
        assert_eq!(lit(&rt), None);
    }

    #[test]
    fn escape_lets_go_of_the_line_picked_before_it_closes_find() {
        let _serial = crate::test_support::serial();
        let (mut rt, _, file) = changes(true);
        rt.update(|s, _| find::scene(s, Tab::Changes, "entry_", 0));
        rt.update(|_, _| prefs::update(|p| p.experimental_line_ranges = true));
        frames(&mut rt, 20);
        let line = *context(&file).iter().find(|&&l| !code(&rt, &file, l).is_empty()).expect("a line on screen");
        let at = number(&rt, &file, line);
        drag(&mut rt, at, at);
        assert!(lit(&rt).is_some() && find::is_open(&rt.state), "picking a line leaves find open");
        escape(&mut rt);
        assert!(lit(&rt).is_none() && find::is_open(&rt.state));
        escape(&mut rt);
        assert!(!find::is_open(&rt.state));
    }

    #[test]
    fn with_the_experiment_off_a_drag_down_the_numbers_opens_no_box() {
        let _serial = crate::test_support::serial();
        let (mut rt, _, file) = changes(false);
        let lines = context(&file);
        let (from, to) = (number(&rt, &file, lines[1]), number(&rt, &file, lines[3]));
        drag(&mut rt, from, to);
        assert!(rt.state.line_comment.is_none() && rt.state.line_range.written.is_none());
    }

    #[test]
    fn the_code_still_selects_as_text_with_the_experiment_on() {
        let _serial = crate::test_support::serial();
        let (mut rt, _, file) = changes(true);
        let lines = context(&file);
        let (a, b) = (code(&rt, &file, lines[1])[0], code(&rt, &file, lines[1] + 1)[0]);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        drag(&mut rt, (a[0] + 0.5, a[1] + 8.0), (b[0] + b[2] - 0.5, b[1] + 8.0));
        rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Default::default() } });
        rt.frame(1.0 / 60.0);
        let copied = clipboard.text().expect("the code was copied").to_string();
        assert!(copied.contains(file.lines[lines[1]].text.trim()), "{copied}");
        assert!(rt.state.line_comment.is_none() && rt.state.line_range.written.is_none());

        let pasted = Rc::new(std::cell::RefCell::new(None));
        let kept = pasted.clone();
        rt.update(move |_, tx| tx.read_primary_selection(move |_: &mut App, text, _| *kept.borrow_mut() = text));
        frames(&mut rt, 2);
        assert_eq!(pasted.borrow_mut().take(), Some(copied), "a middle click pastes what a copy takes");
    }

    #[test]
    fn a_press_on_a_number_takes_a_hover_card_down_and_none_opens_while_it_is_held() {
        let _serial = crate::test_support::serial();
        let mut rt = window(true, |app| {
            crate::scene_line_range_thread(app);
            prefs::update(|p| p.experimental_hover_cards = true);
        });
        frames(&mut rt, 10);
        let card = |rt: &Runtime<App>| rt.elements().into_iter().any(|e| e.key.as_deref() == Some(crate::ui::hover::SURFACE) && !e.exiting);
        let face =
            rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("hover-person-note-t1-"))).expect("a picture in the thread").rect;
        let face = (face[0] + face[2] / 2.0, face[1] + face[3] / 2.0);
        rt.pointer_move(face.0, face.1);
        frames(&mut rt, 60);
        assert!(card(&rt), "resting on a picture opens its card");
        let code = rt
            .elements()
            .into_iter()
            .find(|e| e.text.as_deref().is_some_and(|t| t.replace('\u{200b}', "").trim() == "out.write_rows(&rows)?;"))
            .expect("a line on screen")
            .rect;
        rt.pointer_move(code[0] - 24.0, code[1] + 8.0);
        rt.pointer_down(code[0] - 24.0, code[1] + 8.0);
        frames(&mut rt, 3);
        assert!(!card(&rt), "the press takes the card down");
        rt.pointer_move(face.0, face.1);
        frames(&mut rt, 60);
        assert!(!card(&rt), "and none opens while the lines are being picked");
        rt.pointer_up(face.0, face.1);
    }
}
