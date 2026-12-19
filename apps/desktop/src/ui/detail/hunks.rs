//! The hunk at the top of Changes, or the one a jump put the reader on.

use super::*;

/// A file and the index of its hunk header in the parsed diff.
pub(super) type Place = (usize, usize);

#[derive(Clone, Debug, Default)]
pub(super) struct Cursor {
    top: Option<Place>,
    aim: Option<(Place, u64)>,
}

impl Cursor {
    fn current(&self) -> Option<Place> {
        self.aimed().or(self.top)
    }

    pub(super) fn aimed(&self) -> Option<Place> {
        self.aim.map(|(place, _)| place)
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn restore(&mut self, place: Option<Place>, user_turn: u64) {
        self.clear();
        self.aim = place.map(|place| (place, user_turn));
    }

    pub(super) fn observe(&mut self, top: Option<Place>, user_turn: u64) -> bool {
        let before = self.current();
        self.top = top;
        if self.aim.is_some_and(|(place, aimed_at)| top == Some(place) || aimed_at != user_turn) {
            self.aim = None;
        }
        before != self.current()
    }
}

/// Lookup by virtual row position. Rows above a file's first hunk still stand on the file.
pub(super) fn at_row(hunks: &[(usize, Place)], row: usize, file: Option<usize>) -> Option<Place> {
    let before = hunks.partition_point(|(at, _)| *at <= row);
    let &(_, place) = hunks.get(before.checked_sub(1)?)?;
    (file == Some(place.0)).then_some(place)
}

pub(super) fn aim_at_line(s: &mut App, id: &str, files: &[FileDiff], f: usize, l: usize) {
    let kit = s.store.item(id).is_some_and(|item| kit_diff::shows(s, item));
    let user_turn = s.review_history.user_turn(id, kit);
    let cursor = &mut s.spies.entry(id.to_owned()).or_default().hunks;
    let place = files[f].lines.get(..=l).and_then(|lines| lines.iter().rposition(|line| line.kind == LineKind::Hunk)).map(|header| (f, header));
    cursor.restore(place, user_turn);
}

pub(super) fn is_current(s: &App, id: &str, f: usize, l: usize) -> bool {
    s.spies.get(id).and_then(|spy| spy.hunks.current()) == Some((f, l))
}

/// The mark of the hunk the keys are on: a short clay bar standing clear of the edge and of the
/// header's rules, so it can't be read as the stripe of the removed lines under it.
pub(super) fn header_mark(p: &Pal, picked: bool) -> Option<El> {
    picked.then(|| el().key("current-hunk").w(3.0).h(diff::HUNK_HEIGHT - 10.0).absolute(3.0, 5.0).radius(1.5).fill(p.accent).inert())
}

struct Changes<'a> {
    item: &'a MergeRequest,
    files: &'a Rc<Vec<FileDiff>>,
    commits: Option<&'a CommitSet>,
    spy: Option<&'a Spy>,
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
        Ok(Self { item, files, commits, spy: s.spies.get(&item.id) })
    }

    fn file_index(&self) -> Option<usize> {
        let spy = self.spy?;
        spy.hunks
            .current()
            .map(|(f, _)| f)
            .or_else(|| if self.commits.is_some() { spy.top } else { spy.file.as_ref().map(|p| p.what).or(spy.aimed).or(spy.top) })
            .filter(|&f| f < self.files.len())
    }

    fn file(&self) -> Result<(usize, &FileDiff), &'static str> {
        let f = self.file_index().ok_or("Move to a changed file first.")?;
        Ok((f, &self.files[f]))
    }

    fn hunk(&self) -> Result<Place, &'static str> {
        self.spy
            .and_then(|s| s.hunks.current())
            .filter(|&(f, l)| self.files.get(f).and_then(|file| file.lines.get(l)).is_some_and(|line| line.kind == LineKind::Hunk))
            .ok_or("Move to a hunk first.")
    }

    fn fold_key(&self, s: &App, f: usize) -> String {
        s.fold_key(&self.item.id, &self.files[f].id())
    }

    fn order(&self, s: &App) -> Result<Vec<usize>, &'static str> {
        if let Some(set) = self.commits {
            let commit = self
                .spy
                .and_then(|spy| spy.hunks.aimed().and_then(|(f, _)| set.owner.get(f).copied()).or(spy.commit_aimed).or(spy.commit))
                .or_else(|| (!set.commits.is_empty()).then_some(0))
                .ok_or("There are no commits to review.")?;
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
    let Some(file) = changes.files.get(f) else { return };
    let commit = changes.commits.map(|set| (commits::expand_key(changes.item, set, f), commits::key_for_file(changes.item, set, f)));
    let waits = waits_for_click(file);
    let file_id = file.id();
    let files = changes.files.clone();
    let key = if let Some((expand, open)) = &commit {
        s.commits_open.insert(open.clone());
        expand.clone()
    } else {
        filter::reveal(s, id, &files, f);
        s.fold_key(id, &file_id)
    };
    s.collapsed.remove(&key);
    if waits {
        s.expanded_large.insert(key);
    }
    let kit = s.store.item(id).is_some_and(|item| kit_diff::shows(s, item));
    let spy = s.spies.entry(id.to_owned()).or_default();
    spy.aimed = None;
    spy.file = None;
    spy.hunks.restore(Some((f, l)), s.review_history.user_turn(id, kit));
    if !kit_diff::to_hunk(s, tx, id, f, l) {
        let suffix = if commit.is_some() { format!("@{f}") } else { String::new() };
        land(tx, Tab::Changes, format!("line:{f}:{l}{suffix}"), 0.0);
    }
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
    Fold { id: String, f: usize, file: String, key: String, folded: bool },
    Context { item: MergeRequest, files: Rc<Vec<FileDiff>>, f: usize, gaps: Vec<(usize, Gap, Reveal)> },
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
                let waits = kit_diff::shows(s, item) && waits_for_click(file) && !s.expanded_large.contains(&key);
                if (s.collapsed.contains(&key) || waits) == folded {
                    return Err(if folded { "This file is already folded." } else { "This file is already unfolded." });
                }
                Ok(Action::Fold { id: item.id.clone(), f, file: file.id(), key, folded })
            }
            Self::CopyPath => Ok(Action::CopyPath(changes.file()?.1.path().to_owned())),
            Self::Comment => {
                if !item.is_open() {
                    return Err("This review is closed.");
                }
                if changes.commits.is_some() || s.store.scoped(&item.id) {
                    return Err("Show All changes in Files to comment on a line.");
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
            return Err("Show All changes in Files to reveal unchanged lines.");
        }
        let (f, file) = changes.file()?;
        if !s.store.expandable(item, file) {
            return Err("Unchanged lines aren’t available for this file.");
        }
        let gap_at = match self {
            Self::ContextAbove => Some(changes.hunk()?.1),
            Self::ContextBelow => {
                let (_, l) = changes.hunk()?;
                Some(file.lines[l + 1..].iter().position(|line| line.kind == LineKind::Hunk).map_or(file.lines.len(), |next| l + 1 + next))
            }
            Self::ContextAll => None,
            _ => unreachable!(),
        };
        let source = s.store.file_text(item, file);
        if matches!(source, Some(Loadable::Loading)) {
            return Err("The file’s unchanged lines are loading.");
        }
        if s.store.offline && source.and_then(Loadable::value).is_none() {
            return Err("The file’s unchanged lines aren’t available offline.");
        }
        let headers: Vec<_> = file.lines.iter().enumerate().filter_map(|(l, line)| (line.kind == LineKind::Hunk).then_some(l)).collect();
        let kit = kit_diff::shows(s, item);
        let mut planned = Vec::new();
        for gap in s.store.gaps(item, file) {
            let index = headers.partition_point(|&l| l < gap.at);
            if gap_at.is_some_and(|at| gap.at != at) {
                continue;
            }
            let hidden = if kit { kit_diff::hidden(s, &item.id, f, index) } else { s.store.shown(item, file, &gap).split(&gap).1 };
            if hidden == Some(0) {
                continue;
            }
            let how = match (self, hidden) {
                (_, Some(n)) if n <= SMALL_GAP => Reveal::All,
                (Self::ContextAbove, _) => Reveal::Up,
                (Self::ContextBelow, _) => Reveal::Down,
                _ => Reveal::All,
            };
            planned.push((index, gap, how));
        }
        if planned.is_empty() {
            return Err(match self {
                Self::ContextAbove => "No hidden context above this hunk.",
                Self::ContextBelow => "No hidden context below this hunk.",
                _ => "No hidden context in this file.",
            });
        }
        Ok(Action::Context { item: item.clone(), files: changes.files.clone(), f, gaps: planned })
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
            Action::Fold { id, f, file, key, folded } => {
                if folded {
                    walk::fold_takes_focus(s, tx, &id, f);
                    s.collapsed.insert(key);
                    let spy = s.spies.entry(id.clone()).or_default();
                    spy.hunks.clear();
                    spy.file = Some(Picked::new(f, Row::FileHeader(f)));
                    if !kit_diff::to_file(s, tx, &id, f) {
                        land(tx, Tab::Changes, format!("file:{file}"), 0.0);
                    }
                } else {
                    s.collapsed.remove(&key);
                    s.expanded_large.insert(key);
                }
            }
            Action::Context { item, files, f, gaps } => {
                let current = current(s).ok();
                if !kit_diff::reveal_context(s, tx, &item.id, f, &gaps) {
                    for (_, gap, how) in gaps {
                        s.store.reveal(&item, &files[f], &gap, how);
                    }
                }
                let kit = kit_diff::shows(s, &item);
                let user_turn = s.review_history.user_turn(&item.id, kit);
                s.spies.entry(item.id).or_default().hunks.restore(current, user_turn);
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

    fn window(kit: bool, setup: impl FnOnce(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs { experimental_kit_diff: kit, ..Default::default() }));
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
        for kit in [false, true] {
            let mut rt = window(kit, multi);
            assert_eq!(Command::Step(false).unavailable(&rt.state).as_deref(), Some("No hunks further up."));
            press(&mut rt, "l");
            assert_eq!(current(&rt.state), Ok((0, 0)), "first hunk (kit={kit})");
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
    }

    #[test]
    fn the_wheel_moves_the_hunk_cursor_and_ask_uses_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(false, |s| {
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

    #[test]
    fn hunks_stay_within_a_commit_even_when_its_section_started_folded() {
        let _serial = crate::test_support::serial();
        let mut rt = window(false, crate::scene_commits);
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
        assert_eq!(Command::ContextAll.unavailable(&rt.state).as_deref(), Some("Show All changes in Files to reveal unchanged lines."));
        assert_eq!(Command::Comment.unavailable(&rt.state).as_deref(), Some("Show All changes in Files to comment on a line."));
    }

    #[test]
    fn file_hunk_and_context_commands_act_and_explain_why_they_cannot() {
        let _serial = crate::test_support::serial();
        for kit in [false, true] {
            let mut rt = window(kit, |s| {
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
    }
}
