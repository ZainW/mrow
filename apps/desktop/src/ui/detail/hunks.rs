use rune_kit::diff::Expand;

use super::*;

const SMALL_GAP: u32 = 20;

pub(super) type Place = (usize, usize);

#[derive(Clone, Debug, Default)]
pub(super) struct Cursor {
    top: Option<Place>,
    aim: Option<(Place, u64)>,
}

impl Cursor {
    fn marked(&self) -> Option<Place> {
        self.aim.map(|(place, _)| place).or(self.top)
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn follow(&mut self, to: impl Fn(Place) -> Option<Place>) {
        self.top = self.top.and_then(&to);
        self.aim = self.aim.and_then(|(place, user_turn)| Some((to(place)?, user_turn)));
    }

    pub(super) fn restore(&mut self, place: Option<Place>, user_turn: u64) {
        self.clear();
        self.aim = place.map(|place| (place, user_turn));
    }

    pub(super) fn observe(&mut self, top: Option<Place>, user_turn: u64) -> bool {
        let before = self.marked();
        self.top = top;
        if self.aim.is_some_and(|(place, aimed_at)| top == Some(place) || aimed_at != user_turn) {
            self.aim = None;
        }
        before != self.marked()
    }
}

pub(super) fn aim_at_line(s: &mut App, id: &str, files: &[FileDiff], f: usize, l: usize) {
    let user_turn = s.review_history.user_turn(id);
    let cursor = &mut s.spies.entry(id.to_owned()).or_default().hunks;
    let place = files[f].lines.get(..=l).and_then(|lines| lines.iter().rposition(|line| line.kind == LineKind::Hunk)).map(|header| (f, header));
    cursor.restore(place, user_turn);
}

/// The hunk jumped to, until the reader scrolls it off screen. Rune reports the rows on screen before the
/// scroll that moved them, so `observe` can miss a scroll that ends there.
pub(super) fn aimed(s: &App, id: &str) -> Option<Place> {
    let (place, aimed_at) = s.spies.get(id)?.hunks.aim?;
    (aimed_at == s.review_history.user_turn(id) || diff_view::hunk_on_screen(s, id, place)).then_some(place)
}

fn at(s: &App, id: &str) -> Option<Place> {
    aimed(s, id).or_else(|| s.spies.get(id)?.hunks.top)
}

pub(super) fn is_current(s: &App, id: &str, f: usize, l: usize) -> bool {
    at(s, id) == Some((f, l))
}

pub(super) fn header_mark(p: &Pal, picked: bool) -> Option<El> {
    picked.then(|| el().key("current-hunk").w(3.0).h(diff_view::HUNK_HEIGHT - 10.0).absolute(3.0, 5.0).radius(1.5).fill(p.accent).inert())
}

struct Changes<'a> {
    item: &'a MergeRequest,
    files: &'a Rc<Vec<FileDiff>>,
    commits: Option<&'a CommitSet>,
    spy: Option<&'a Spy>,
    aimed: Option<Place>,
    at: Option<Place>,
}

impl<'a> Changes<'a> {
    fn read(s: &'a App) -> Result<Self, &'static str> {
        let item = s.store.selected().ok_or("Open a review first.")?;
        if s.tab(&item.id) != Tab::Changes {
            return Err("Open the Changes tab first.");
        }
        let commits = if commits::on() {
            Some(s.store.commits.get(&item.id).and_then(Loadable::value).ok_or("The commits haven’t loaded yet.")?.as_ref())
        } else {
            None
        };
        let files = match commits {
            Some(set) => &set.files,
            None => s.store.review_files(&item.id).and_then(Loadable::value).ok_or("The changes haven’t loaded yet.")?,
        };
        Ok(Self { item, files, commits, spy: s.spies.get(&item.id), aimed: aimed(s, &item.id), at: at(s, &item.id) })
    }

    fn file_index(&self) -> Option<usize> {
        let spy = self.spy?;
        self.at
            .map(|(f, _)| f)
            .or_else(|| if self.commits.is_some() { spy.top } else { spy.file.as_ref().map(|p| p.what).or(spy.aimed).or(spy.top) })
            .filter(|&f| f < self.files.len())
    }

    fn file(&self) -> Result<(usize, &FileDiff), &'static str> {
        let f = self.file_index().ok_or("Move to a changed file first.")?;
        Ok((f, &self.files[f]))
    }

    fn hunk(&self) -> Result<Place, &'static str> {
        self.at
            .filter(|&(f, l)| self.files.get(f).and_then(|file| file.lines.get(l)).is_some_and(|line| line.kind == LineKind::Hunk))
            .ok_or("Move to a hunk first.")
    }

    fn fold_key(&self, s: &App, f: usize) -> FoldKey {
        s.fold_key(&self.item.id, &self.files[f].id())
    }

    fn order(&self, s: &App) -> Result<Vec<usize>, &'static str> {
        if let Some(set) = self.commits {
            let commit = self
                .spy
                .and_then(|spy| self.aimed.and_then(|(f, _)| set.owner.get(f).copied()).or(spy.commit_aimed).or(spy.commit))
                .or_else(|| (!set.commits.is_empty()).then_some(0))
                .ok_or("There are no commits to review.")?;
            if set.commits.get(commit).is_some_and(|c| matches!(c.files_read, crate::data::models::FilesRead::Waiting)) {
                return Err(commits::STILL_LOADING);
            }
            return Ok(set.spans.get(commit).cloned().unwrap_or_default().collect());
        }
        let filtered = filter::current(s, self.item, self.files);
        Ok(if guide::applies(s, self.item, self.files) { guide::order(s, self.item, self.files, &filtered) } else { filtered.shown() })
    }
}

pub(super) fn current(s: &App) -> Result<Place, &'static str> {
    Changes::read(s)?.hunk()
}

fn next(s: &App, forward: bool) -> Result<Place, &'static str> {
    let changes = Changes::read(s)?;
    let mut order = changes.order(s)?;
    if !forward {
        order.reverse();
    }
    let from = changes.file_index();
    let hunk = changes.hunk().ok();
    let start = from.and_then(|f| order.iter().position(|&x| x == f)).unwrap_or(if forward { 0 } else { order.len() });
    for &f in &order[start..] {
        let file = &changes.files[f];
        if unshown(changes.item, file).is_some() {
            continue;
        }
        let on = hunk.filter(|&(at, _)| at == f).map(|(_, l)| l);
        let mut lines = file.lines.iter().enumerate();
        let target = if forward {
            lines.find(|&(l, line)| line.kind == LineKind::Hunk && on.is_none_or(|at| l > at))
        } else {
            lines.rfind(|&(l, line)| line.kind == LineKind::Hunk && (from != Some(f) || on.is_some_and(|at| l < at)))
        };
        if let Some((l, _)) = target {
            return Ok((f, l));
        }
    }
    Err(if forward { "No hunks further down." } else { "No hunks further up." })
}

pub(super) fn land_hunk(s: &mut App, tx: &mut Tx, id: &str, f: usize, l: usize) {
    let Ok(changes) = Changes::read(s) else { return };
    let files = changes.files.clone();
    if f >= files.len() {
        return;
    }
    open_file(s, id, &files, f);
    let spy = s.spies.entry(id.to_owned()).or_default();
    spy.aimed = None;
    spy.file = None;
    spy.hunks.restore(Some((f, l)), s.review_history.user_turn(id));
    diff_view::to_hunk(s, tx, id, f, l);
}

#[derive(Clone, Copy)]
pub(crate) enum Command {
    Step(bool),
    Fold(bool),
    ContextAbove,
    ContextBelow,
    ContextAll,
    Comment,
    CopyPath,
}

enum Action {
    Step(Place),
    Fold { id: String, f: usize, key: FoldKey, folded: bool },
    Context { id: String, f: usize, gaps: Vec<(usize, Expand)> },
    Comment(usize, usize),
    CopyPath(String),
}

impl Command {
    fn action(self, s: &App) -> Result<Action, &'static str> {
        let changes = Changes::read(s)?;
        let item = changes.item;
        match self {
            Self::Step(forward) => Ok(Action::Step(next(s, forward)?)),
            Self::Fold(folded) => {
                if changes.commits.is_some() {
                    return Err("Switch the Changes tab to Files to fold individual files.");
                }
                let (f, file) = changes.file()?;
                let key = changes.fold_key(s, f);
                let closed = s.collapsed.contains(&key);
                if folded && closed {
                    return Err("This file is already folded.");
                }
                if !folded && !closed && (!waits_for_click(file) || s.expanded_large.contains(&key)) {
                    return Err("This file is already unfolded.");
                }
                Ok(Action::Fold { id: item.id.clone(), f, key, folded })
            }
            Self::CopyPath => Ok(Action::CopyPath(changes.file()?.1.path().to_owned())),
            Self::Comment => {
                if !item.is_open() {
                    return Err("This review is closed.");
                }
                if changes.commits.is_some() || s.store.scoped(&item.id) {
                    return Err("Show All Changes in Files to comment on a line.");
                }
                let (f, l) = changes.hunk()?;
                let changed = changes.files[f].lines[l + 1..]
                    .iter()
                    .take_while(|line| line.kind != LineKind::Hunk)
                    .position(|line| matches!(line.kind, LineKind::Added | LineKind::Removed))
                    .ok_or("This hunk has no changed lines.")?;
                Ok(Action::Comment(f, l + 1 + changed))
            }
            Self::ContextAbove | Self::ContextBelow | Self::ContextAll => self.context(s, changes),
        }
    }

    fn context(self, s: &App, changes: Changes<'_>) -> Result<Action, &'static str> {
        let item = changes.item;
        if changes.commits.is_some() || s.store.scoped(&item.id) {
            return Err("Show All Changes in Files to reveal unchanged lines.");
        }
        let (f, file) = changes.file()?;
        if !s.store.expandable(item, file) {
            return Err("Unchanged lines aren’t available for this file.");
        }
        let hunk = |(_, l): Place| file.lines[..l].iter().filter(|line| line.kind == LineKind::Hunk).count();
        let gaps = match self {
            Self::ContextAbove => std::iter::once(hunk(changes.hunk()?)).collect::<Vec<_>>(),
            Self::ContextBelow => vec![hunk(changes.hunk()?) + 1],
            _ => (0..=hunk((f, file.lines.len()))).collect(),
        };
        let source = s.store.file_text(item, file);
        if matches!(source, Some(Loadable::Loading)) {
            return Err("The file’s unchanged lines are loading.");
        }
        if s.store.offline && source.and_then(Loadable::value).is_none() {
            return Err("The file’s unchanged lines aren’t available offline.");
        }
        let planned: Vec<_> = gaps
            .into_iter()
            .filter_map(|gap| {
                let hidden = diff_view::hidden(s, &item.id, f, gap);
                let how = match (self, hidden) {
                    (_, Some(0)) => return None,
                    (_, Some(n)) if n <= SMALL_GAP => Expand::All,
                    (Self::ContextAbove, _) => Expand::Up,
                    (Self::ContextBelow, _) => Expand::Down,
                    _ => Expand::All,
                };
                Some((gap, how))
            })
            .collect();
        if planned.is_empty() {
            return Err(match self {
                Self::ContextAbove => "No hidden context above this hunk.",
                Self::ContextBelow => "No hidden context below this hunk.",
                _ => "No hidden context in this file.",
            });
        }
        Ok(Action::Context { id: item.id.clone(), f, gaps: planned })
    }

    pub(crate) fn unavailable(self, s: &App) -> Option<String> {
        self.action(s).err().map(Into::into)
    }

    pub(crate) fn run(self, s: &mut App, tx: &mut Tx) {
        let action = match self.action(s) {
            Ok(action) => action,
            Err(reason) => return s.store.show(reason),
        };
        tx.instant();
        match action {
            Action::Step((f, l)) => go(s, tx, Jump::Hunk(f, l)),
            Action::Fold { id, f, key, folded: true } => {
                s.collapsed.insert(key);
                let spy = s.spies.entry(id.clone()).or_default();
                spy.hunks.clear();
                spy.file = Some(Picked::new(f));
                diff_view::to_entry(s, tx, &id, Entry::File(f));
            }
            Action::Fold { key, .. } => {
                s.collapsed.remove(&key);
                s.expanded_large.insert(key);
            }
            Action::Context { id, f, gaps } => {
                let current = current(s).ok();
                diff_view::reveal_context(s, tx, &id, f, &gaps);
                let user_turn = s.review_history.user_turn(&id);
                s.spies.entry(id).or_default().hunks.restore(current, user_turn);
            }
            Action::Comment(f, l) => {
                let id = s.store.selected_id.clone().unwrap();
                let files = s.store.review_files(&id).and_then(Loadable::value).unwrap().clone();
                open_diff_line(s, tx, &id, &files, f, l);
                comment_on_line(s, tx, DraftKey::Line(id, files[f].id(), l));
            }
            Action::CopyPath(path) => actions::copy(s, tx, path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Runtime};

    fn window(setup: impl FnOnce(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(move |s, _| {
            crate::scene_changes(s);
            setup(s);
        });
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut Runtime<App>) {
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn press(rt: &mut Runtime<App>, key: &str) {
        rt.key(KeyEvent::from(Key::Text(key.to_owned())));
        settle(rt);
    }

    fn run(rt: &mut Runtime<App>, command: Command) {
        rt.update(move |s, tx| command.run(s, tx));
        settle(rt);
    }

    fn multi(s: &mut App) {
        let id = s.store.selected_id.clone().unwrap();
        let diff = "@@ -5 +5 @@ One\n-old\n+first\n@@ -51 +51 @@ Two\n-old\n+second\n";
        let mut files = crate::fixtures::big_diff(2, 900);
        files[0].diff = diff.into();
        files[0] = files[0].clone().prepared();
        s.toggle_collapsed(&id, &files[1].id());
        s.store.diffs.insert(id, Loadable::Loaded(Rc::new(files)));
    }

    #[test]
    fn keys_cross_hunks_and_files_opening_folded_and_long_diffs_and_stop_at_the_ends() {
        let _serial = crate::test_support::serial();
        let mut rt = window(multi);
        assert_eq!(Command::Step(false).unavailable(&rt.state).as_deref(), Some("No hunks further up."));
        press(&mut rt, "l");
        assert_eq!(current(&rt.state), Ok((0, 0)), "first hunk");
        assert!(rt.find("current-hunk").is_some(), "the hunk header is marked");
        assert_eq!(Command::Step(false).unavailable(&rt.state).as_deref(), Some("No hunks further up."));
        press(&mut rt, "l");
        assert_eq!(current(&rt.state), Ok((0, 3)));
        press(&mut rt, "l");
        assert_eq!(current(&rt.state), Ok((1, 0)));
        assert_eq!(Command::Step(true).unavailable(&rt.state).as_deref(), Some("No hunks further down."));
        let item = rt.state.store.selected().unwrap();
        let file = &rt.state.store.review_files(&item.id).unwrap().value().unwrap()[1];
        let key = rt.state.fold_key(&item.id, &file.id());
        assert!(rt.state.expanded_large.contains(&key) && !rt.state.collapsed.contains(&key));
        press(&mut rt, "h");
        assert_eq!(current(&rt.state), Ok((0, 3)));
    }

    #[test]
    fn the_wheel_moves_the_hunk_cursor_and_ask_uses_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            multi(s);
            let id = s.store.selected_id.clone().unwrap();
            let file = s.store.diffs[&id].value().unwrap()[1].id();
            s.toggle_collapsed(&id, &file);
            s.expanded_large.insert(s.fold_key(&id, &file));
        });
        press(&mut rt, "l");
        assert_eq!(current(&rt.state), Ok((0, 0)));
        for _ in 0..8 {
            rt.wheel(800.0, 450.0, -40.0);
            settle(&mut rt);
            if current(&rt.state) == Ok((0, 3)) {
                break;
            }
        }
        assert_eq!(current(&rt.state), Ok((0, 3)));
        rt.update(|s, tx| guide::ask_hunk(s, tx, false));
        let id = rt.state.store.selected_id.as_deref().unwrap();
        assert!(rt.state.ask.chat(id).unwrap().attachment.as_ref().unwrap().excerpt.contains("+second"));
    }

    /// Four files: two long enough to scroll a hunk off the screen, and one too short for its hunk to reach the top.
    fn long(s: &mut App) {
        prefs::update(|p| {
            p.reading_order = false;
            p.quick_filter_hidden.clear();
        });
        let mut files = crate::fixtures::filter_files(&["a.rs", "b.rs", "d.rs", "e.rs"]);
        for file in &mut files[1..3] {
            file.diff.push_str("@@ -50,1 +50,80 @@\n");
            (0..80).for_each(|i| file.diff.push_str(&format!("+extra line {i}\n")));
            *file = file.clone().prepared();
        }
        let id = s.store.selected_id.clone().unwrap();
        s.store.diffs.insert(id, Loadable::Loaded(Rc::new(files)));
    }

    /// Jumps to the first hunk of file `to`, leaves it by `away`, and says which files `v` then marks.
    fn viewed_after(to: usize, away: impl FnOnce(&mut Runtime<App>), drawn: bool) -> Vec<String> {
        let mut rt = window(long);
        rt.update(move |s, tx| go(s, tx, Jump::Hunk(to, 0)));
        settle(&mut rt);
        assert_eq!(current(&rt.state), Ok((to, 0)));
        away(&mut rt);
        (0..60).for_each(|_| _ = rt.frame(1.0 / 60.0));
        let id = rt.state.store.selected_id.clone().unwrap();
        assert_ne!(rt.state.spies[&id].top, Some(to), "another file is at the top");
        // Rows just outside the view are drawn too.
        let [_, top, _, height] = diff_view::tests::viewport_rect(&rt, &id);
        let mark = rt.find("current-hunk").filter(|&(_, y)| (top..top + height).contains(&y));
        assert_eq!(mark.is_some() && is_current(&rt.state, &id, to, 0), drawn, "the mark on the hunk jumped to");
        press(&mut rt, "v");
        let item = rt.state.store.selected().unwrap();
        let files = rt.state.store.review_files(&id).unwrap().value().unwrap();
        files.iter().filter(|file| guide::viewed(&rt.state, file, item) == Viewed::Yes).map(|file| file.path().to_owned()).collect()
    }

    fn scroll_up(by: f32, precise: bool) -> impl FnOnce(&mut Runtime<App>) {
        move |rt| rt.wheel_event(rune::WheelEvent::new(0.0, by).at(800.0, 500.0).precise(precise).notch(!precise))
    }

    fn keys<const N: usize>(keys: [Key; N]) -> impl FnOnce(&mut Runtime<App>) {
        move |rt| {
            for key in keys {
                rt.key(KeyEvent::from(key));
                settle(rt);
            }
        }
    }

    #[test]
    fn v_marks_the_file_on_screen_once_the_hunk_jumped_to_is_scrolled_away() {
        let _serial = crate::test_support::serial();
        assert_eq!(viewed_after(2, scroll_up(600.0, true), false), ["b.rs"], "a trackpad");
        assert_eq!(viewed_after(2, scroll_up(600.0, false), false), ["b.rs"], "a wheel");
        assert_eq!(viewed_after(2, keys([Key::Home]), false), ["a.rs"], "Home");
        assert_eq!(viewed_after(2, keys([Key::PageUp, Key::PageUp, Key::PageUp]), false), ["b.rs"], "Page Up");
        assert_eq!(viewed_after(2, keys([Key::Up, Key::Up, Key::Up, Key::Up]), false), ["b.rs"], "the arrows, into b.rs");
        assert_eq!(viewed_after(0, keys([Key::End]), false), ["d.rs"], "End");
        assert_eq!(viewed_after(0, keys([Key::PageDown, Key::PageDown, Key::PageDown]), false), ["b.rs"], "Page Down");
    }

    #[test]
    fn v_marks_the_file_of_the_hunk_jumped_to_while_its_mark_is_on_screen() {
        let _serial = crate::test_support::serial();
        assert_eq!(viewed_after(2, scroll_up(120.0, true), true), ["d.rs"], "a trackpad");
        assert_eq!(viewed_after(3, keys([Key::Down, Key::Down]), true), ["e.rs"], "the arrows, with nothing to scroll");
    }

    /// Opens a comment box on the cursor's line and closes it, which lays the rows out again.
    fn comment_and_cancel(rt: &mut Runtime<App>) {
        for key in [Key::Enter, Key::Escape] {
            rt.key(KeyEvent::from(key));
            settle(rt);
        }
        assert!(rt.state.line_comment.is_none());
    }

    #[test]
    fn a_key_that_scrolls_nothing_keeps_the_hunk_jumped_to_when_the_rows_are_laid_out_again() {
        let _serial = crate::test_support::serial();
        let short = viewed_after(
            3,
            |rt| {
                keys([Key::Down])(rt);
                comment_and_cancel(rt);
            },
            true,
        );
        assert_eq!(short, ["e.rs"], "v");
        let mut rt = window(long);
        rt.update(|s, tx| go(s, tx, Jump::Hunk(1, 0)));
        settle(&mut rt);
        press(&mut rt, "l");
        let second = current(&rt.state).unwrap();
        assert!(second.0 == 1 && second.1 > 0, "the second hunk of b.rs");
        keys([Key::Down, Key::Down])(&mut rt);
        comment_and_cancel(&mut rt);
        assert_eq!(current(&rt.state), Ok(second), "what Ask, Comment and l go by");
    }

    #[test]
    fn hunks_stay_within_a_commit_even_when_its_section_started_folded() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_commits);
        rt.update(|s, tx| go(s, tx, Jump::Commit(Some(0))));
        settle(&mut rt);
        press(&mut rt, "l");
        let f = current(&rt.state).unwrap().0;
        let id = rt.state.store.selected_id.as_deref().unwrap();
        let set = rt.state.store.commits[id].value().unwrap().clone();
        assert_eq!(set.owner[f], 0);
        for _ in 0..10 {
            if Command::Step(true).unavailable(&rt.state).is_some() {
                break;
            }
            press(&mut rt, "l");
            assert_eq!(set.owner[current(&rt.state).unwrap().0], 0);
        }
        assert_eq!(Command::Step(true).unavailable(&rt.state).as_deref(), Some("No hunks further down."));
        assert_eq!(Command::Fold(true).unavailable(&rt.state).as_deref(), Some("Switch the Changes tab to Files to fold individual files."));
        assert_eq!(Command::ContextAll.unavailable(&rt.state).as_deref(), Some("Show All Changes in Files to reveal unchanged lines."));
        assert_eq!(Command::Comment.unavailable(&rt.state).as_deref(), Some("Show All Changes in Files to comment on a line."));
    }

    #[test]
    fn file_hunk_and_context_commands_act_and_explain_why_they_cannot() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            multi(s);
            let id = s.store.selected_id.clone().unwrap();
            let file = &s.store.diffs[&id].value().unwrap()[0];
            let path = file.path().to_owned();
            let head = "hunk-context";
            s.store.diff_refs.insert(id, crate::data::models::DiffRefs { base_sha: "base".into(), start_sha: "base".into(), head_sha: head.into() });
            s.store.insert_file_text(head, &path, &"unchanged\n".repeat(100));
        });
        assert_eq!(Command::Comment.unavailable(&rt.state).as_deref(), Some("Move to a hunk first."));
        rt.update(|s, tx| go(s, tx, Jump::Tab(Tab::Overview)));
        assert_eq!(Command::CopyPath.unavailable(&rt.state).as_deref(), Some("Open the Changes tab first."));
        rt.update(|s, tx| go(s, tx, Jump::Tab(Tab::Changes)));
        settle(&mut rt);
        press(&mut rt, "l");
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        run(&mut rt, Command::CopyPath);
        let id = rt.state.store.selected_id.clone().unwrap();
        let file = rt.state.store.review_files(&id).unwrap().value().unwrap()[0].clone();
        assert_eq!(clipboard.text().map(|text| text.to_string()).as_deref(), Some(file.path()));
        assert_eq!(Command::Fold(false).unavailable(&rt.state).as_deref(), Some("This file is already unfolded."));
        assert_eq!(Command::ContextAbove.unavailable(&rt.state), None);
        run(&mut rt, Command::ContextAbove);
        assert_eq!(Command::ContextAbove.unavailable(&rt.state).as_deref(), Some("No hidden context above this hunk."));
        assert_eq!(Command::ContextBelow.unavailable(&rt.state), None);
        run(&mut rt, Command::ContextBelow);
        run(&mut rt, Command::ContextAll);
        assert_eq!(Command::ContextAll.unavailable(&rt.state).as_deref(), Some("No hidden context in this file."));
        run(&mut rt, Command::Comment);
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(id.clone(), file.id(), 1)));
        assert!(rt.elements().iter().any(|e| e.focused && e.path.ends_with("/input")));
        run(&mut rt, Command::Fold(true));
        assert_eq!(Command::Fold(true).unavailable(&rt.state).as_deref(), Some("This file is already folded."));
        assert_eq!(Command::Comment.unavailable(&rt.state).as_deref(), Some("Move to a hunk first."));
        run(&mut rt, Command::Fold(false));
        assert_eq!(Command::Fold(false).unavailable(&rt.state).as_deref(), Some("This file is already unfolded."));
    }

    #[test]
    fn copy_path_after_quick_filter_targets_visible_file_in_each_window() {
        let _serial = crate::test_support::serial();
        for peer_review in [false, true] {
            let mut rt = window(|s| {
                prefs::update(|p| p.experimental_windows = true);
                let id = s.store.selected_id.clone().expect("a request");
                let mut files = crate::fixtures::filter_files(&["src/export.rs"]);
                files.push(crate::fixtures::new_test_file());
                s.store.diffs.insert(id, Loadable::Loaded(Rc::new(files)));
            });
            let id = rt.state.store.selected_id.clone().expect("a request");
            let open = id.clone();
            rt.update(move |s, tx| crate::ui::windows::open(s, tx, &open));
            let key = crate::ui::windows::key_of(&id);
            let settle_both = |rt: &mut Runtime<App>| {
                for _ in 0..12 {
                    rt.frame(1.0 / 60.0);
                    rt.with_window(&key, |w| w.frame(1.0 / 60.0)).expect("review window");
                }
            };
            settle_both(&mut rt);
            let (peer, other) = if peer_review { (Some(key.as_str()), None) } else { (None, Some(key.as_str())) };
            let jump = |rt: &mut Runtime<App>, win: Option<&str>| match win {
                None => rt.update(|s, tx| go(s, tx, Jump::Hunk(1, 0))),
                Some(k) => rt.with_window(k, |w| w.update(|s, tx| go(s, tx, Jump::Hunk(1, 0)))).expect("review window"),
            };
            jump(&mut rt, peer);
            settle_both(&mut rt);
            let copy = |rt: &mut Runtime<App>, win: Option<&str>| {
                let board = rune::clipboard::memory();
                match win {
                    None => {
                        rt.use_clipboard(&board);
                        rt.update(|s, tx| Command::CopyPath.run(s, tx));
                        settle(rt);
                    }
                    Some(k) => rt
                        .with_window(k, |w| {
                            w.use_clipboard(&board);
                            w.update(|s, tx| Command::CopyPath.run(s, tx));
                            settle(w);
                        })
                        .expect("review window"),
                }
                board.text().map(|text| text.to_string())
            };
            assert_eq!(copy(&mut rt, peer).as_deref(), Some("tests/export_cursor.rs"));
            let (x, y) = match other {
                None => rt.find("quick-filter-tests").expect("Tests chip in main"),
                Some(k) => rt.with_window(k, |w| w.find("quick-filter-tests")).flatten().expect("Tests chip in review"),
            };
            match other {
                None => {
                    rt.pointer_move(x, y);
                    rt.pointer_down(x, y);
                    rt.pointer_up(x, y);
                }
                Some(k) => rt
                    .with_window(k, |w| {
                        w.pointer_move(x, y);
                        w.pointer_down(x, y);
                        w.pointer_up(x, y);
                    })
                    .expect("review window"),
            }
            settle_both(&mut rt);
            for win in [peer, other] {
                assert_eq!(copy(&mut rt, win).as_deref(), Some("src/export.rs"), "Copy File Path targets the visible file in both windows");
            }
        }
    }
}
