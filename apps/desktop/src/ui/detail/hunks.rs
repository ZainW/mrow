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

pub(super) fn header_mark(p: &Pal, picked: bool) -> Option<El> {
    picked.then(|| el().key("current-hunk").w(2.0).h_full().absolute(0.0, 0.0).fill(p.accent))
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

    fn hunk(&self) -> Result<Place, &'static str> {
        self.spy
            .and_then(|s| s.hunks.current())
            .filter(|&(f, l)| self.files.get(f).and_then(|file| file.lines.get(l)).is_some_and(|line| line.kind == LineKind::Hunk))
            .ok_or("Move to a hunk first.")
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
        Ok(if guide::enabled(s, self.item) { guide::order(s, self.item, self.files, &filtered) } else { filtered.shown() })
    }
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
}

impl Command {
    pub(crate) fn unavailable(self, s: &App) -> Option<String> {
        let Self::Step(forward) = self;
        next(s, forward).err().map(Into::into)
    }

    pub(crate) fn run(self, s: &mut App, tx: &mut Tx) {
        let Self::Step(forward) = self;
        match next(s, forward) {
            Ok((f, l)) => go(s, tx, Jump::Hunk(f, l)),
            Err(reason) => s.store.show(reason),
        }
    }
}
