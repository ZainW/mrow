use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use rune::{Color, El, GrowthSpec, Key, KeyEvent, ScrollAnchor, ScrollSpec, Span, TextStyle, Tx, col, el, icon, rich, row, rule, text};
use rune_kit::Kit;
use rune_kit::diff::{self as kit, Annotation, DiffAction, DiffLook, DiffRowKind, DiffRowMeta, DiffState, DiffView, LineRange, LineRef, PreparedDiff, Side};

use super::copying::{self, Code};
use super::{
    CHANGES_INSET, CHANGES_TOP, Head, PAGE_WIDTH, Page, PageRows, Row, Tab, changed_files, commits, composer, exports, file_bar, find, guide, history, hunks,
    image_diff, is_here, line_rows, list_hidden, page_rows, ranges, row_content, show_diff, slot, takes_replies, thread_card, threads, unshown,
    waits_for_click, walk,
};
use crate::app::{App, DraftKey, FoldKey};
use crate::data::diff::{DiffMode, LineKind};
use crate::data::models::{CommitSet, Discussion, FileDiff, MergeRequest, fnv1a};
use crate::data::patch::{self, Lines};
use crate::data::prefs;
use crate::data::store::Loadable;
use crate::data::styler;
use crate::ui::components::reach_within;
use crate::ui::icons as I;
use crate::ui::theme::{MEDIUM, Pal, mono, ui};

const FILES_ROOM: f32 = 234.0;
const DIFF_ROOM: f32 = 220.0;
pub(crate) const HEADER: f32 = 37.0;
pub(super) const LINE: f32 = 20.0;
const LEAD: usize = 4;
const THREAD_INSET: f32 = 30.0;
pub(super) const FILES: &str = "diff-files";
pub(super) const HUNK_HEIGHT: f32 = 28.0;
pub(super) const CARD: &str = "diff";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Entry {
    Section(usize),
    File(usize),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Entries(Vec<Entry>);

impl Entries {
    pub(super) fn files(order: &[usize]) -> Entries {
        Entries(order.iter().map(|&f| Entry::File(f)).collect())
    }

    pub(super) fn commits(set: &CommitSet, folded: &[bool]) -> Entries {
        let under = |c: usize| if folded[c] { 0..0 } else { set.spans[c].clone() };
        Entries((0..set.stands()).flat_map(|c| std::iter::once(Entry::Section(c)).chain(under(c).map(Entry::File))).collect())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn at(&self, e: usize) -> Option<Entry> {
        self.0.get(e).copied()
    }

    pub(super) fn file(&self, e: usize) -> Option<usize> {
        match self.at(e)? {
            Entry::File(f) => Some(f),
            Entry::Section(_) => None,
        }
    }

    pub(super) fn of(&self, entry: Entry) -> Option<usize> {
        self.0.iter().position(|&e| e == entry)
    }

    fn matcher<'a>(&self, old: &'a Entries, old_files: &'a [FileDiff], files: &[FileDiff], fresh: bool) -> impl Fn(usize) -> Option<usize> + 'a {
        let mut by_entry: HashMap<Entry, usize> = HashMap::new();
        let mut by_id: HashMap<String, usize> = HashMap::new();
        if !old.0.is_empty() {
            for (e, entry) in self.0.iter().enumerate() {
                by_entry.entry(*entry).or_insert(e);
            }
            if fresh {
                for (f, file) in files.iter().enumerate() {
                    by_id.entry(file.id()).or_insert(f);
                }
            }
        }
        move |e: usize| match old.at(e)? {
            Entry::File(f) if fresh => {
                let id = old_files[f].id();
                let f = *by_id.get(&id)?;
                by_entry.get(&Entry::File(f)).copied()
            }
            Entry::Section(_) if fresh => None,
            entry => by_entry.get(&entry).copied(),
        }
    }
}

#[derive(Clone)]
struct Revision(u64, Weak<Vec<FileDiff>>);

impl Revision {
    fn same(&self, other: &Self) -> bool {
        self.0 == other.0 && Weak::ptr_eq(&self.1, &other.1)
    }
}

#[derive(Default)]
struct Reader {
    rows: Option<std::ops::Range<usize>>,
    drawn: Option<Revision>,
    wait: u64,
}

impl Reader {
    fn clear(&mut self) {
        self.drawn = None;
        self.wait = self.wait.wrapping_add(1);
    }

    fn current(&self, rev: &Revision) -> bool {
        self.drawn.as_ref().is_some_and(|d| d.same(rev))
    }
}

#[derive(Default)]
pub struct State {
    shown: HashMap<String, Shown>,
    none: DiffState,
}

#[derive(Default)]
struct Shown {
    files: Rc<Vec<FileDiff>>,
    entries: Rc<Entries>,
    lines: Rc<Vec<Lines>>,
    /// Each file's fold, by its place among `files`.
    keys: Vec<FoldKey>,
    mode: DiffMode,
    head: Option<String>,
    diff: DiffState,
    parsed: HashMap<usize, kit::FileDiff>,
    threads: Option<Rc<Vec<Discussion>>>,
    composing: Option<DraftKey>,
    marked: HashSet<(usize, Side, u32)>,
    lit: Option<LineRange>,
    asked: HashSet<usize>,
    code: RefCell<Option<(u64, Rc<Code>)>>,
    picked: Side,
    /// The revision right after a growth and the one to keep giving while it's still that, so Rune keeps the text selection.
    kept: Option<(u64, u64)>,
    /// Each window's visible rows and the layout it last drew; Commits v reads these, and whether a hunk is still on screen.
    readers: [Reader; 2],
}

impl State {
    fn diff(&self, id: &str) -> &DiffState {
        self.shown.get(id).map_or(&self.none, |shown| &shown.diff)
    }

    fn diff_mut(&mut self, id: &str) -> &mut DiffState {
        match self.shown.get_mut(id) {
            Some(shown) => &mut shown.diff,
            None => &mut self.none,
        }
    }

    #[cfg(test)]
    pub fn of(&self, id: &str) -> Option<&DiffState> {
        self.shown.get(id).map(|shown| &shown.diff)
    }
}

fn reader_slot(s: &App) -> usize {
    usize::from(s.windows.here().is_some())
}

pub(crate) fn strict(s: &mut App, id: &str) -> bool {
    let both = s.windows.both(id, s.store.selected_id.as_deref());
    let Some(spy) = s.spies.get_mut(id) else { return both };
    spy.strict |= both;
    spy.strict
}

pub(super) fn current_commit(s: &App, id: &str) -> Option<usize> {
    let shown = s.diff_view.shown.get(id)?;
    let reader = &shown.readers[reader_slot(s)];
    if !reader.current(&shown.revision()) {
        return None;
    }
    if !Rc::ptr_eq(&shown.files, changed_files(s, id)?) {
        return None;
    }
    let set = s.store.commits.get(id).and_then(Loadable::value).filter(|_| commits::on())?;
    let c = shown.owner(set, reader.rows.as_ref()?.start)?;
    set.commits.get(c)?;
    Some(c)
}

pub(super) fn invalidate(s: &mut App, id: &str) {
    let slot = reader_slot(s);
    if let Some(shown) = s.diff_view.shown.get_mut(id) {
        shown.readers[slot].clear();
    }
}

pub(super) fn invalidate_all(s: &mut App, id: &str) {
    if let Some(shown) = s.diff_view.shown.get_mut(id) {
        shown.readers.iter_mut().for_each(Reader::clear);
    }
}

fn leave(s: &mut App, id: &str, slot: usize) {
    if s.spies.get(id).is_some_and(|spy| spy.strict)
        && let Some(shown) = s.diff_view.shown.get_mut(id)
    {
        let reader = &mut shown.readers[slot];
        reader.rows = None;
        reader.clear();
    }
}

pub(crate) fn reopen_review(s: &mut App, id: &str) {
    if let Some(shown) = s.diff_view.shown.get_mut(id) {
        let reader = &mut shown.readers[1];
        reader.rows = None;
        reader.clear();
    }
}

fn acknowledge(s: &mut App, id: &str, rev: &Revision, slot: usize, wait: u64) {
    let Some(shown) = s.diff_view.shown.get_mut(id) else { return };
    if !shown.revision().same(rev) {
        return;
    }
    let reader = &mut shown.readers[slot];
    if reader.wait == wait {
        reader.drawn = Some(rev.clone());
    }
}

/// Sets the column of Split a selection takes, and says whether it was the other.
pub(super) fn pick(s: &mut App, side: Side) -> bool {
    let shown = s.store.selected_id.as_ref().and_then(|id| s.diff_view.shown.get_mut(id));
    shown.is_some_and(|shown| std::mem::replace(&mut shown.picked, side) != side)
}

struct Focus {
    entry: usize,
    note: Option<String>,
    header: bool,
    key: String,
    ring: bool,
}

fn focus(tx: &Tx, id: &str) -> Option<Focus> {
    let path = tx.focused_path()?;
    let (_, inside) = path.split_once(&format!("/{}/", view_key(id)))?;
    let (_, at) = inside.split_once("/rows/df")?;
    let (row, within) = at.split_once('/')?;
    Some(Focus {
        entry: row.split(['.', '#']).next()?.parse().ok()?,
        note: within.split_once("notes/").map(|(_, note)| note.split('/').next().unwrap_or_default().to_string()),
        header: within.contains("/file-") || within.contains("commit-"),
        key: within.rsplit('/').next()?.to_string(),
        ring: tx.focus_visible(),
    })
}

impl Shown {
    fn revision(&self) -> Revision {
        Revision(self.diff.keys_rev(), Rc::downgrade(&self.files))
    }

    fn owner(&self, set: &CommitSet, row: usize) -> Option<usize> {
        match self.entries.at(self.diff.row_meta(row)?.file)? {
            Entry::Section(c) => Some(c),
            Entry::File(f) => set.owner.get(f).copied(),
        }
    }

    fn line(&self, e: usize, l: usize) -> Option<LineRef> {
        patch::at(self.files.get(self.entries.file(e)?)?.lines.get(l)?)
    }

    fn lines(&self, e: usize) -> Option<&Lines> {
        self.lines.get(self.entries.file(e)?)
    }

    fn raw_laid_out(&self) -> u64 {
        (Rc::as_ptr(&self.files) as u64).rotate_left(32) ^ self.diff.keys_rev()
    }

    /// The revision Rune sees for the copy handler: the raw layout revision, or the one kept across a growth.
    fn laid_out(&self) -> u64 {
        let now = self.raw_laid_out();
        match self.kept {
            Some((then, kept)) if then == now => kept,
            _ => now,
        }
    }

    /// The rows laid out now, read again only after they were laid out again.
    fn code(&self) -> Rc<Code> {
        let mut code = self.code.borrow_mut();
        let rev = self.diff.rev();
        if code.as_ref().is_none_or(|(was, _)| *was != rev) {
            *code = Some((rev, Rc::new(Code::of(&self.diff, &self.files, &self.entries, &self.lines, self.mode))));
        }
        code.as_ref().expect("just read").1.clone()
    }

    fn last_row(&self, e: usize) -> usize {
        self.first_row(e + 1) - 1
    }

    fn first_row(&self, e: usize) -> usize {
        let (mut from, mut to) = (0, self.diff.row_count());
        while from < to {
            let mid = from + (to - from) / 2;
            if self.diff.row_meta(mid).is_some_and(|m| m.file < e) { from = mid + 1 } else { to = mid }
        }
        from
    }

    /// The steps that open the unchanged lines before hunk `gap` as far as they're open now.
    fn steps(&self, e: usize, gap: usize) -> Vec<kit::Expand> {
        match self.diff.hidden(e, gap) {
            None => return Vec::new(),
            Some(0) => return vec![kit::Expand::All],
            Some(_) => {}
        }
        let hunks = &self.diff.files()[e].hunks;
        let end = |line: Option<&kit::Line>| line.and_then(|l| l.new.map(|n| (Side::New, n)).or(l.old.map(|n| (Side::Old, n))));
        let above = end(gap.checked_sub(1).and_then(|h| hunks[h].lines.last()));
        let below = end(hunks.get(gap).and_then(|h| h.lines.first()));
        let open = |line: Option<(Side, u32)>, step: usize, at: fn(u32, u32) -> Option<u32>| {
            let line = line.and_then(|(side, n)| Some((side, at(n, step as u32 * kit::EXPAND_STEP + 1)?)));
            line.is_some_and(|(side, n)| self.diff.row_of_line(e, side, n).is_some())
        };
        let down = (0..).take_while(|&step| open(above, step, u32::checked_add)).map(|_| kit::Expand::Down);
        down.chain((0..).take_while(|&step| open(below, step, u32::checked_sub)).map(|_| kit::Expand::Up)).collect()
    }

    fn opened(&self, e: usize) -> Steps {
        (0..=self.diff.files()[e].hunks.len()).flat_map(|gap| self.steps(e, gap).into_iter().map(move |how| (gap, how))).collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn lay_out(&mut self, files: &Rc<Vec<FileDiff>>, entries: &Rc<Entries>, mode: DiffMode, folded: &[bool], same_head: bool, tx: &mut Tx, id: &str) {
        let fresh = !Rc::ptr_eq(&self.files, files);
        let (old_files, old) = (self.files.clone(), self.entries.clone());
        let was_folded: Vec<bool> = (0..old.0.len()).map(|e| self.diff.collapsed(e)).collect();
        let now = entries.matcher(&old, old_files.as_slice(), files.as_slice(), fresh);
        let turned = |e: usize| now(e).is_some_and(|now| folded[now] && !was_folded[e]);
        let top = self.diff.visible_rows().start;
        let under_header = top + (HEADER / LINE).ceil() as usize;
        let place = (top > 0)
            .then(|| {
                (under_header..under_header + LEAD).filter_map(|r| self.diff.row_meta(r)).find(|m| m.kind == DiffRowKind::Line).or(self.diff.row_meta(top))
            })
            .flatten();
        let focus = focus(tx, id);

        let mut texts: Vec<(usize, Arc<str>)> = Vec::new();
        let mut opened = Vec::new();
        for e in 0..old.0.len() {
            let digest = |files: &[FileDiff], entries: &Entries, e| entries.file(e).map(|f| files[f].digest);
            let same = |now: &usize| (!fresh || same_head) && digest(&old_files, &old, e) == digest(files, entries, *now);
            let (Some(now), Some(text)) = (now(e).filter(same), self.diff.attached_text(e).cloned()) else { continue };
            texts.push((now, text));
            // A folded file has no rows to read how far its gaps are open from.
            self.diff.set_collapsed(e, false);
            opened.extend(self.opened(e).into_iter().map(|(gap, how)| (now, gap, how)));
        }
        let taken = self.diff.take_files();
        if fresh {
            self.lines = Rc::new(files.iter().map(Lines::of).collect());
            self.asked.clear();
        }
        if fresh {
            self.parsed.clear();
        } else if self.mode != DiffMode::Inline {
            self.parsed.extend(old.0.iter().zip(taken).filter_map(|(entry, file)| match entry {
                Entry::File(f) => Some((*f, file)),
                Entry::Section(_) => None,
            }));
        }
        let next: Vec<kit::FileDiff> = entries
            .0
            .iter()
            .map(|entry| match entry {
                Entry::Section(_) => patch::blank(),
                Entry::File(f) if mode == DiffMode::Inline => patch::inline(self.parsed.entry(*f).or_insert_with(|| patch::file(&files[*f]))),
                Entry::File(f) => self.parsed.remove(f).unwrap_or_else(|| patch::file(&files[*f])),
            })
            .collect();
        // The kit lays every row out again at each fold, and only one file's while it shows one:
        // the folds are set over the shortest file, and everything is laid out once after them.
        let shortest = (0..next.len()).min_by_key(|&e| next[e].hunks.iter().map(|h| h.lines.len()).sum::<usize>());
        self.diff.adopt_prepared(PreparedDiff::with_options(next, kit_mode(mode), true, shortest).with_attached_texts(texts));
        for (e, _) in folded.iter().enumerate().filter(|(_, folded)| **folded) {
            self.diff.set_collapsed(e, true);
        }
        for (e, gap, how) in opened {
            self.diff.expand(e, gap, how);
        }
        self.diff.show_only(None);
        (self.files, self.entries, self.mode) = (files.clone(), entries.clone(), mode);
        self.kept = None;

        if let Some(meta) = place {
            tx.instant();
            match (meta.file..old.0.len()).filter(|&e| !turned(e)).find_map(|e| Some((e, now(e)?))) {
                Some((e, now)) if e == meta.file && !folded[now] => {
                    let line = meta.new_line.map(|n| LineRef::new(Side::New, n)).or(meta.old_line.map(|n| LineRef::new(Side::Old, n)));
                    match line.filter(|&at| self.diff.row_of_line(now, at.side, at.line).is_some()) {
                        Some(at) => self.diff.scroll_to_line(now, at, tx),
                        None => self.diff.scroll_to_file(now, tx),
                    }
                }
                Some((_, now)) => self.diff.scroll_to_file(now, tx),
                None => self.diff.scroll_to_file(0, tx),
            }
        }
        let Some(focus) = focus else { return };
        if let Some(note) = focus.note.filter(|_| !turned(focus.entry)) {
            tx.focus_when_shown_in(note, focus.key, focus.ring);
            return;
        }
        let gone = turned(focus.entry) && now(focus.entry) != Some(focus.entry);
        let on = if gone { Some(focus.entry.min(entries.0.len().saturating_sub(1))) } else { now(focus.entry) };
        match on.and_then(|e| entries.at(e)) {
            Some(Entry::File(_)) if focus.key.starts_with(MORE) => tx.focus(CARD, focus.ring),
            Some(Entry::File(f)) => {
                tx.focus_when_shown_in(format!("file-{f}"), if focus.header { focus.key } else { "fold".into() }, focus.ring);
            }
            Some(Entry::Section(c)) if focus.header => tx.focus_when_shown_in(format!("commit-{c}"), focus.key, focus.ring),
            _ => {}
        }
    }

    /// Files after those shown are laid out under them; nothing above moves, so it neither scrolls nor touches the focus.
    fn grow(&mut self, entries: &Rc<Entries>, folded: &[bool], was: u64) {
        let old_len = self.entries.0.len();
        // Rune's reset clears the cursor and selection.
        let (cursor, selection) = (self.diff.cursor(), self.diff.selection());
        let mut next = self.diff.take_files();
        for entry in &entries.0[old_len..] {
            next.push(match entry {
                Entry::Section(_) => patch::blank(),
                Entry::File(f) if self.mode == DiffMode::Inline => patch::inline(self.parsed.entry(*f).or_insert_with(|| patch::file(&self.files[*f]))),
                Entry::File(f) => self.parsed.remove(f).unwrap_or_else(|| patch::file(&self.files[*f])),
            });
        }
        let shortest = (0..next.len()).min_by_key(|&e| next[e].hunks.iter().map(|h| h.lines.len()).sum::<usize>());
        self.diff.adopt_prepared(PreparedDiff::with_options(next, kit_mode(self.mode), true, shortest));
        for (e, _) in folded.iter().enumerate().filter(|(_, folded)| **folded) {
            self.diff.set_collapsed(e, true);
        }
        self.diff.show_only(None);
        self.diff.set_selection(selection);
        self.diff.set_cursor(cursor);
        self.entries = entries.clone();
        let now = self.raw_laid_out();
        self.kept = Some((now, was));
    }

    fn fold(&mut self, e: usize, folded: bool, tx: &mut Tx, id: &str) {
        let Some(f) = self.entries.file(e) else { return };
        let stuck = folded && self.diff.sticky_file() == Some(e);
        let focus = focus(tx, id).filter(|focus| focus.entry == e && !focus.header);
        if let Some(focus) = &focus {
            tx.focus_when_shown_in(format!("file-{f}"), "fold", focus.ring);
        }
        self.diff.set_collapsed(e, folded);
        if stuck || (folded && focus.is_some()) {
            tx.instant();
            self.diff.scroll_to_file(e, tx);
        }
    }
}

/// Inline is the kit's unified view of `patch::inline`'s lines, an edited one written once.
pub(crate) fn kit_mode(mode: DiffMode) -> kit::DiffMode {
    if mode == DiffMode::Split { kit::DiffMode::Split } else { kit::DiffMode::Unified }
}

fn rewrites(was: DiffMode, now: DiffMode) -> bool {
    was != now && (was == DiffMode::Inline || now == DiffMode::Inline)
}

pub fn follow(s: &mut App, tx: &mut Tx) -> bool {
    let ids: Vec<String> = crate::ui::windows::on_screen(s).into_iter().map(str::to_string).collect();
    s.diff_view.shown.retain(|id, _| ids.contains(id));
    for (id, spy) in &mut s.spies {
        let on = [s.store.selected_id.as_ref() == Some(id), s.store.windowed.contains(id)];
        spy.tops = [0, 1].map(|w| spy.tops[w].filter(|_| on[w]));
    }
    let mut changed = false;
    for id in &ids {
        if s.tab(id) == Tab::Changes || s.diff_view.shown.contains_key(id) {
            changed |= sync(s, tx, id);
        }
    }
    changed
}

fn commentable(s: &App, item: &MergeRequest) -> bool {
    item.is_open() && !commits::on() && !s.store.scoped(&item.id)
}

fn outside(s: &App, item: &MergeRequest) -> bool {
    commentable(s, item) && item.kind().comments_outside_diff()
}

pub(crate) fn sync(s: &mut App, tx: &mut Tx, id: &str) -> bool {
    let shows = s.store.item(id).and_then(|item| {
        let files = changed_files(s, id)?.clone();
        let entries = page_rows(s, item).entries;
        (!entries.is_empty()).then(|| (item.clone(), files, entries))
    });
    let Some((item, files, entries)) = shows else {
        return s.diff_view.shown.remove(id).is_some();
    };
    let outside = outside(s, &item);
    let threaded = !commits::on() && !s.store.scoped(id);
    let mode = prefs::read(|p| p.diff_mode);
    let mut said = None;
    let turn = s.review_history.user_turn(id);
    let App { store, diff_view, collapsed, expanded_large, line_comment, line_range, spies, .. } = s;
    let head = store.diff_refs.get(id).map(|refs| refs.head_sha.as_str());
    if !diff_view.shown.contains_key(id) {
        diff_view.shown.insert(id.to_string(), Shown::default());
    }
    let Some(shown) = diff_view.shown.get_mut(id) else { return false };
    let mut changed = false;
    let files_new = !Rc::ptr_eq(&shown.files, &files);
    let moved = files_new || !(Rc::ptr_eq(&shown.entries, &entries) || shown.entries == entries);
    let was_laid_out = shown.laid_out();
    let set = store.commits.get(id).and_then(Loadable::value).filter(|_| commits::on());
    let landed = files_new && set.is_some_and(|set| set.early);
    if files_new && let Some(spy) = spies.get_mut(id) {
        spy.tops = [None; 2];
    }
    let grows = {
        let keys: Option<Vec<FoldKey>> = moved.then(|| {
            let key = |f: usize| set.map_or_else(|| FoldKey::shown(store, id, &files[f].id()), |set| commits::fold_key(&item, set, f));
            (0..files.len()).map(key).collect()
        });
        let grows = landed
            && !shown.entries.is_empty()
            && keys.as_ref().is_some_and(|keys| keys.starts_with(&shown.keys))
            && shown.files.iter().enumerate().all(|(f, old)| files.get(f).is_some_and(|new| new.digest == old.digest));
        if grows {
            shown.keys = keys.unwrap_or_default();
            shown.files = files.clone();
            let lines = Rc::make_mut(&mut shown.lines);
            let have = lines.len();
            for file in &files[have..] {
                lines.push(Lines::of(file));
            }
        } else {
            if files_new && let Some(spy) = spies.get_mut(id) {
                spy.follow(&shown.files, &files);
            }
            if let Some(keys) = keys {
                shown.keys = keys;
            }
        }
        grows
    };
    let folded: Vec<bool> = entries
        .0
        .iter()
        .map(|entry| match entry {
            Entry::Section(_) => true,
            Entry::File(f) => collapsed.contains(&shown.keys[*f]) || (waits_for_click(&files[*f]) && !expanded_large.contains(&shown.keys[*f])),
        })
        .collect();
    let turned: Vec<usize> = (0..folded.len()).filter(|&e| shown.diff.collapsed(e) != folded[e]).collect();
    let grow =
        grows && entries.0.starts_with(&shown.entries.0) && shown.mode == mode && (0..shown.entries.0.len()).all(|e| shown.diff.collapsed(e) == folded[e]);
    if moved || turned.len() > 1 || rewrites(shown.mode, mode) {
        if grow {
            shown.grow(&entries, &folded, was_laid_out);
        } else {
            shown.lay_out(&files, &entries, mode, &folded, shown.head.as_deref() == head, tx, id);
        }
        // Even when it's laid out afresh, as after a change of layout in the same frame.
        if landed && let Some(spy) = spies.get_mut(id) {
            spy.forget_changes(turn);
        }
        shown.threads = None;
        shown.composing = None;
        shown.marked.clear();
        shown.lit = None;
        shown.diff.set_annotations(Vec::new());
        changed = true;
    } else if let [e] = turned[..] {
        shown.fold(e, folded[e], tx, id);
        changed = true;
    }
    if shown.mode != mode {
        shown.mode = mode;
        shown.diff.set_mode(kit_mode(mode));
        changed = true;
    }
    if shown.head.as_deref() != head {
        shown.head = head.map(str::to_string);
        shown.threads = None;
    }
    let threads = store.discussions.get(id).and_then(Loadable::value).filter(|_| threaded);
    let composing = line_comment.as_ref().filter(|key| key.item() == id && threaded);
    let same_threads = match (&shown.threads, threads) {
        (Some(was), Some(now)) => Rc::ptr_eq(was, now),
        (None, None) => true,
        _ => false,
    };
    if !same_threads || shown.composing.as_ref() != composing {
        if shown.composing.is_some() && composing.is_none() {
            shown.diff.set_selection(None);
        }
        let (notes, marked) = annotations(&files, &entries, threads.map_or(&[], |t| t.as_slice()), head, composing, outside);
        shown.diff.set_annotations(notes);
        shown.marked = marked;
        shown.threads = threads.cloned();
        shown.composing = composing.cloned();
        changed = true;
    }
    let span = match composing {
        Some(key) => line_range.written(key).map(|written| (COMPOSER.to_string(), written.span)),
        None => spies.get(id).and_then(|spy| spy.thread[slot(Tab::Changes)].as_ref()).and_then(|here| {
            let thread = threads?.iter().find(|thread| thread.id == here.what)?;
            Some((note_id(thread), ranges::span(thread)?))
        }),
    };
    let lit = span.and_then(|(note, span)| {
        let at = |number: i64| Some(LineRef::new(if span.old { Side::Old } else { Side::New }, u32::try_from(number).ok()?));
        Some(LineRange { file: shown.diff.annotations().iter().find(|a| a.id == note)?.file, start: at(span.from)?, end: at(span.to)? })
    });
    if shown.lit != lit {
        if lit.is_some() || shown.diff.selection() == shown.lit {
            shown.diff.set_selection(lit);
        }
        shown.lit = lit;
        changed = true;
    }
    for f in shown.asked.iter().copied().collect::<Vec<_>>() {
        let Some(e) = entries.of(Entry::File(f)) else { continue };
        match head.and_then(|sha| store.file_texts.get(&format!("{sha}|{}", files[f].new_path))) {
            Some(Loadable::Loaded(lines)) => {
                shown.diff.attach_file_text(e, lines.join("\n"));
                if let Some(focus) = focus(tx, id).filter(|focus| focus.key == more_key(f)) {
                    tx.focus(CARD, focus.ring);
                }
            }
            Some(Loadable::Loading) => continue,
            Some(Loadable::Failed(why)) => {
                shown.diff.fail_file_text(e);
                said = Some(format!("Couldn’t load the file: {why}"));
            }
            _ => shown.diff.fail_file_text(e),
        }
        shown.asked.remove(&f);
        changed = true;
    }
    if let Some(said) = said {
        s.store.show(&said);
    }
    changed
}

fn note_id(thread: &Discussion) -> String {
    format!("t{}", thread.id)
}

const COMPOSER: &str = "c";

fn annotations(
    files: &[FileDiff],
    entries: &Entries,
    threads: &[Discussion],
    head: Option<&str>,
    composing: Option<&DraftKey>,
    outside: bool,
) -> (Vec<Annotation>, HashSet<(usize, Side, u32)>) {
    let mut notes = Vec::new();
    let mut marked = HashSet::new();
    let on = |f: usize, l: usize| Some((entries.of(Entry::File(f))?, patch::at(files[f].lines.get(l)?)?));
    for thread in threads {
        let Some((e, at)) = super::line_of(thread, head, files).and_then(|(f, l)| on(f, l)) else { continue };
        marked.insert((e, at.side, at.line));
        notes.push(Annotation::new(e, at, note_id(thread)));
    }
    let named = |id: &str| files.iter().position(|file| file.id() == id);
    let writing = match composing {
        Some(DraftKey::Line(_, file, l)) => named(file).and_then(|f| on(f, *l)),
        Some(DraftKey::Context(_, file, new)) if outside => {
            let at = u32::try_from(*new).ok().map(|line| LineRef::new(Side::New, line));
            named(file).and_then(|f| entries.of(Entry::File(f))).zip(at)
        }
        _ => None,
    };
    notes.extend(writing.map(|(e, at)| Annotation::new(e, at, COMPOSER)));
    (notes, marked)
}

pub fn rest(s: &App) {
    for shown in s.diff_view.shown.values() {
        shown.diff.rest();
    }
}

/// What unfolds a file's unchanged lines: the gap, and which way.
type Steps = Vec<(usize, kit::Expand)>;

/// A row by what it shows, so another layout, or the same diff read again, has it too.
pub(super) struct Spot {
    file: FoldKey,
    named: String,
    line: Option<LineRef>,
    /// What the key of a row with no line on it ends in, after its file.
    rest: String,
    head: Option<String>,
    /// How far unchanged lines were unfolded, by file and its digest.
    opened: Vec<(String, i64, Steps)>,
}

/// Unfolds what was unfolded, and says whether that is done: a file's text may have to be read again.
pub(super) fn unfold(s: &mut App, tx: &mut Tx, id: &str, spot: &Spot) -> bool {
    let Some(shown) = s.diff_view.shown.get(id) else { return false };
    if commits::on()
        && let Some(set) = s.store.commits.get(id).and_then(Loadable::value)
        && set.loading()
        && !shown.keys.contains(&spot.file)
    {
        return false;
    }
    let now = |(file, digest, steps): &(String, i64, Steps)| {
        let f = shown.files.iter().position(|now| now.id() == *file && now.digest == *digest)?;
        let e = shown.entries.of(Entry::File(f)).filter(|&e| !shown.diff.collapsed(e) && shown.opened(e) != *steps)?;
        Some((f, e, steps.clone()))
    };
    let folded: Vec<_> = spot.opened.iter().filter(|_| shown.head == spot.head).filter_map(now).collect();
    for &(f, e, _) in &folded {
        let shown = &s.diff_view.shown[id];
        let text = s.store.item(id).and_then(|item| s.store.file_text(item, &shown.files[f]));
        if !shown.diff.can_expand(e) && !matches!(text, Some(Loadable::Failed(_))) {
            fetch(s, id, f);
        }
    }
    let Some(shown) = ready(s, tx, id) else { return false };
    if folded.iter().any(|(f, ..)| shown.asked.contains(f)) {
        return false;
    }
    for (e, (gap, how)) in folded.into_iter().flat_map(|(_, e, steps)| steps.into_iter().map(move |step| (e, step))) {
        shown.diff.expand(e, gap, how);
    }
    true
}

/// Hands `kept` the row to come back to and how far under the view's top it is.
pub(super) fn read_spot(s: &mut App, tx: &mut Tx, id: &str, kept: fn(&mut App, String, Spot, f64)) {
    // Off screen from here on: the answer needs its rows, and nothing else does.
    let leaves = !crate::ui::windows::on_screen(s).contains(&id);
    let gone = if leaves { s.diff_view.shown.remove(id) } else { None };
    let id = id.to_string();
    tx.read_anchors(format!("{}/rows", scroll_key(&id)), history::ANCHORS, move |s: &mut App, rows, tx| {
        tx.live_only();
        let found = gone.as_ref().or(s.diff_view.shown.get(&id)).and_then(|shown| shown.spot(&rows));
        if let Some((spot, top)) = found {
            kept(s, id, spot, top);
        }
    });
}

pub(super) fn to_spot(s: &App, tx: &mut Tx, id: &str, spot: &Spot, top: f32) {
    let Some(shown) = s.diff_view.shown.get(id) else { return };
    let (key, top) = match shown.row_key(spot) {
        Some(key) if key.contains('.') || spot.line.is_none() => (key, top),
        header => (header.unwrap_or_else(|| "df0".into()), 0.0),
    };
    tx.scroll_key_to(format!("{}/rows/{key}", scroll_key(id)), top);
}

impl Shown {
    /// The first line under the pinned header, or what covers the view when no line starts in it.
    fn spot(&self, rows: &[ScrollAnchor]) -> Option<(Spot, f64)> {
        let read = |row: &ScrollAnchor| {
            let (e, rest) = row.key.strip_prefix("df")?.split_at(row.key[2..].find('.').unwrap_or(row.key.len() - 2));
            let f = self.entries.file(e.parse().ok()?)?;
            let number = rest.get(2..).and_then(|n| n.split('#').next()?.parse().ok());
            let line = match rest.get(1..2) {
                Some("n") => number.map(|n| LineRef::new(Side::New, n)),
                Some("o" | "c") => number.map(|n| LineRef::new(Side::Old, n)),
                _ => None,
            };
            let line = line.and_then(|at| line_at(self.diff.row_meta(self.diff.row_of_line(e.parse().ok()?, at.side, at.line)?)?));
            let with_text = (0..self.entries.0.len()).filter(|&e| self.diff.attached_text(e).is_some());
            let opened = with_text.filter_map(|e| Some((&self.files[self.entries.file(e)?], self.opened(e))));
            let opened = opened.map(|(file, steps)| (file.id(), file.digest, steps)).collect();
            let spot = Spot { file: self.keys.get(f)?.clone(), named: self.files[f].id(), line, rest: rest.to_string(), head: self.head.clone(), opened };
            Some((spot, row.viewport_relative_start()))
        };
        if rows.first().is_some_and(|row| row.key == "df0" && row.viewport_relative_start() >= 0.0) {
            return None;
        }
        let under = rows.iter().filter(|row| row.viewport_relative_start() >= f64::from(HEADER) - 0.5).filter_map(read);
        under.into_iter().find(|(spot, _)| spot.line.is_some() || spot.rest.is_empty()).or_else(|| rows.iter().find_map(read))
    }

    fn row_key(&self, spot: &Spot) -> Option<String> {
        let f = self.keys.iter().position(|key| *key == spot.file).or_else(|| self.files.iter().position(|file| file.id() == spot.named))?;
        let e = self.entries.of(Entry::File(f))?;
        let same = self.head == spot.head;
        let row = spot.line.filter(|_| !self.diff.collapsed(e)).and_then(|at| {
            let over = || {
                let rows = (self.first_row(e)..=self.last_row(e)).rev().filter_map(|r| self.diff.row_meta(r));
                let number = |m: &DiffRowMeta| if at.side == Side::New { m.new_line } else { m.old_line };
                rows.into_iter().find(|m| m.kind == DiffRowKind::Line && number(m).is_some_and(|n| n <= at.line)).map(|m| m.index)
            };
            self.diff.row_of_line(e, at.side, at.line).or_else(|| over().filter(|_| same))
        });
        let rest = match row.and_then(|r| self.diff.row_meta(r)) {
            Some(meta) => self.line_key(f, meta),
            None if spot.line.is_none() && same && !self.diff.collapsed(e) => spot.rest.clone(),
            None => String::new(),
        };
        Some(format!("df{e}{rest}"))
    }

    /// What the kit ends a line's key in: a row of Split with an old line beside another new one goes by the old.
    fn line_key(&self, f: usize, meta: DiffRowMeta) -> String {
        let index = |side, line| self.lines[f].index(LineRef::new(side, line));
        match (meta.old_line, meta.new_line) {
            (Some(old), Some(new)) if self.mode != DiffMode::Split || index(Side::Old, old) == index(Side::New, new) => format!(".c{old}"),
            (Some(old), _) => format!(".o{old}"),
            (None, new) => format!(".n{}", new.unwrap_or_default()),
        }
    }
}

fn ready<'a>(s: &'a mut App, tx: &mut Tx, id: &str) -> Option<&'a mut Shown> {
    sync(s, tx, id);
    if strict(s, id) {
        invalidate(s, id);
    }
    s.diff_view.shown.get_mut(id)
}

pub(super) fn to_entry(s: &mut App, tx: &mut Tx, id: &str, entry: Entry) {
    let Some(shown) = ready(s, tx, id) else { return };
    if let Some(e) = shown.entries.of(entry) {
        shown.diff.scroll_to_file(e, tx);
    }
}

pub(super) fn to_top(s: &mut App, tx: &mut Tx, id: &str) {
    if let Some(shown) = ready(s, tx, id) {
        shown.diff.scroll_to_file(0, tx);
        tx.scroll_to_instant(FILES, 0.0, 0.0);
    }
}

pub(super) fn to_line(s: &mut App, tx: &mut Tx, id: &str, f: usize, l: usize) {
    let Some(shown) = ready(s, tx, id) else { return };
    let Some(e) = shown.entries.of(Entry::File(f)) else { return };
    let Some(at) = shown.line(e, l) else { return shown.diff.scroll_to_file(e, tx) };
    let diff = &mut shown.diff;
    diff.scroll_to_line(e, at, tx);
    let over = diff.row_of_line(e, at.side, at.line).and_then(|r| {
        let rows = (r.saturating_sub(LEAD)..r).filter_map(|r| diff.row_meta(r));
        let mut lines = rows.skip_while(|m| m.file != e || m.kind != DiffRowKind::Line);
        lines.next().and_then(line_at)
    });
    if let Some(over) = over {
        diff.scroll_to_line(e, over, tx);
    }
}

fn line_at(meta: DiffRowMeta) -> Option<LineRef> {
    meta.new_line.map(|n| LineRef::new(Side::New, n)).or(meta.old_line.map(|n| LineRef::new(Side::Old, n)))
}

pub(super) fn to_hunk(s: &mut App, tx: &mut Tx, id: &str, f: usize, l: usize) {
    let Some(shown) = ready(s, tx, id) else { return };
    let Some(e) = shown.entries.of(Entry::File(f)) else { return };
    if let Some((ordinal, at)) = shown.lines[f].headers.binary_search(&l).ok().and_then(|h| Some((h, first_line(shown, e, h)?))) {
        shown.diff.scroll_to_line(e, at, tx);
        if shown.diff.hidden(e, ordinal).is_some_and(|n| n > 0) {
            // A kit hunk header is part of its gap row, above the first line. The gap has
            // no public scroll target; address the same virtual row the kit gives its gap.
            let root = view_key(id);
            let gap = format!("df{e}.g{ordinal}");
            tx.scroll_into_view_in(root.clone(), gap.clone());
            tx.scroll_key_to(format!("{root}/scroll-scroll-area/scroll/rows/{gap}"), HEADER);
        }
    }
}

fn first_line(shown: &Shown, e: usize, h: usize) -> Option<LineRef> {
    let line = shown.diff.files().get(e)?.hunks.get(h)?.lines.first()?;
    line.new.map(|n| LineRef::new(Side::New, n)).or(line.old.map(|n| LineRef::new(Side::Old, n)))
}

pub(super) fn hidden(s: &App, id: &str, f: usize, gap: usize) -> Option<u32> {
    let shown = s.diff_view.shown.get(id)?;
    shown.diff.hidden(shown.entries.of(Entry::File(f))?, gap)
}

pub(super) fn folded(s: &App, id: &str, f: usize) -> bool {
    s.diff_view.shown.get(id).and_then(|shown| Some(shown.diff.collapsed(shown.entries.of(Entry::File(f))?))).unwrap_or(true)
}

pub(super) fn reveal_context(s: &mut App, tx: &mut Tx, id: &str, f: usize, gaps: &[(usize, kit::Expand)]) {
    let Some(shown) = ready(s, tx, id) else { return };
    let Some(e) = shown.entries.of(Entry::File(f)) else { return };
    let mut needs_text = false;
    for &(gap, how) in gaps {
        needs_text |= shown.diff.request_expand(e, gap, how);
    }
    if needs_text {
        fetch(s, id, f);
    }
}

pub(super) fn to_found(s: &mut App, tx: &mut Tx, id: &str, f: usize, site: find::Site) {
    let Some(shown) = ready(s, tx, id) else { return };
    let Some(e) = shown.entries.of(Entry::File(f)) else { return };
    let at = match site {
        find::Site::Line(l) | find::Site::Struck(l) => shown.line(e, l),
        find::Site::Shown(new) => Some(LineRef::new(Side::New, new)),
    };
    let Some(at) = at else { return };
    let on_screen = shown.diff.row_of_line(e, at.side, at.line).is_some_and(|r| {
        let rows = shown.diff.visible_rows();
        r > rows.start + 2 && r + 2 < rows.end
    });
    if !on_screen {
        shown.diff.scroll_to_line(e, at, tx);
    }
}

pub(super) fn revision(s: &App, id: &str) -> u64 {
    s.diff_view.shown.get(id).map_or(0, |shown| shown.diff.rev())
}

/// The row line `l` of file `f` of `files` is on under its file's header, or would be while something
/// else is shown.
pub(super) fn row_in_file(s: &App, id: &str, files: &Rc<Vec<FileDiff>>, f: usize, l: usize) -> usize {
    let row = s.diff_view.shown.get(id).filter(|shown| Rc::ptr_eq(&shown.files, files)).and_then(|shown| {
        let e = shown.entries.of(Entry::File(f))?;
        let at = shown.line(e, l)?;
        Some(shown.diff.row_of_line(e, at.side, at.line)? - shown.first_row(e))
    });
    row.unwrap_or(l + 1)
}

pub(super) struct Cell {
    pub(super) row: usize,
    pub(super) site: find::Site,
    pub(super) shown: Option<String>,
}

pub(super) fn cells(s: &App, id: &str, f: usize) -> Option<Vec<Cell>> {
    let shown = s.diff_view.shown.get(id)?;
    let e = shown.entries.of(Entry::File(f)).filter(|&e| !shown.diff.collapsed(e))?;
    let first = shown.first_row(e);
    let rows = (first..shown.diff.row_count()).map_while(|r| shown.diff.row_meta(r).filter(|m| m.file == e).map(|m| (r - first, m)));
    let mut cells = Vec::new();
    for (row, meta) in rows.filter(|(_, m)| m.kind == DiffRowKind::Line) {
        let old = meta.old_line.and_then(|n| shown.lines[f].index(LineRef::new(Side::Old, n)));
        let new = meta.new_line.and_then(|n| shown.lines[f].index(LineRef::new(Side::New, n)));
        if let (Some(was), Some(now), DiffMode::Inline) = (old, new, shown.mode)
            && was != now
        {
            let lines = &shown.files[f].lines;
            let struck = styler::edit(&lines[was].text, &lines[now].text).map(|edit| edit.struck(&lines[was].text).join(find::BETWEEN));
            cells.push(Cell { row, site: find::Site::Struck(was), shown: struck });
            cells.push(Cell { row, site: find::Site::Line(now), shown: None });
            continue;
        }
        cells.extend(old.into_iter().chain(new.filter(|_| new != old)).map(|l| Cell { row, site: find::Site::Line(l), shown: None }));
        if let (None, None, Some(n)) = (old, new, meta.new_line) {
            let text = shown.diff.line_text(e, LineRef::new(Side::New, n)).map(str::to_string);
            cells.push(Cell { row, site: find::Site::Shown(n), shown: text });
        }
    }
    Some(cells)
}

fn comment(s: &mut App, tx: &mut Tx, id: &str, range: LineRange) {
    let Some(shown) = s.diff_view.shown.get(id) else { return };
    let Some(item) = s.store.item(id).filter(|item| commentable(s, item)) else { return };
    let (files, lines, outside) = (shown.files.clone(), shown.lines.clone(), outside(s, item));
    let Some(f) = shown.entries.file(range.file) else { return };
    let (file, lines) = (&files[f], &lines[f]);
    tx.instant();
    if ranges::enabled()
        && let Some((start, end)) = lines.index(range.start).zip(lines.index(range.end))
        && let Some(key) = s.line_range.pick(id, file, range.start.side == Side::Old, start, end)
    {
        super::focus_draft(s, tx, &key);
        s.line_comment = Some(key);
        return;
    }
    let last = if range.start.side == range.end.side && range.start.line > range.end.line { range.start } else { range.end };
    let key = match lines.index(last) {
        Some(l) => DraftKey::Line(id.to_string(), file.id(), l),
        None if outside && last.side == Side::New => DraftKey::Context(id.to_string(), file.id(), i64::from(last.line)),
        None => return,
    };
    super::comment_on_line(s, tx, key);
}

pub fn lets_go(s: &mut App) -> bool {
    let Some(shown) = s.store.selected_id.as_ref().and_then(|id| s.diff_view.shown.get_mut(id)) else { return false };
    if shown.composing.is_some() || shown.diff.selection() == shown.lit {
        return false;
    }
    shown.diff.set_selection(None);
    true
}

pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let elsewhere = match &ev.key {
        Key::Text(t) => matches!(t.as_str(), "j" | "k" | "[" | "]"),
        Key::Escape => true,
        _ => false,
    };
    if elsewhere {
        return false;
    }
    let Some(id) = s.store.selected_id.clone().filter(|id| s.tab(id) == Tab::Changes) else { return false };
    let Some(shown) = s.diff_view.shown.get_mut(&id) else { return false };
    match shown.diff.handle_key(ev, tx) {
        DiffAction::Ignored => return false,
        DiffAction::Comment(range) => comment(s, tx, &id, range),
        _ => tx.instant(),
    }
    if matches!(ev.key, Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End) {
        s.review_history.moved_by_key(&id);
    }
    true
}

fn view_key(id: &str) -> String {
    format!("diff-{:x}", fnv1a(id))
}

pub(crate) fn scroll_key(id: &str) -> String {
    format!("{}/scroll-scroll-area/scroll", view_key(id))
}

/// A translucent `tint` over `under`, as the renderer blends one: in sRGB's own encoding. The
/// kit flattens a tint itself, but in linear light, which comes out brighter than the same tint
/// painted anywhere else in the app.
pub(super) fn flat(tint: Color, under: Color) -> Color {
    let encode = |c: f32| if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    let decode = |c: f32| if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let mix = |over: f32, under: f32| decode(encode(under) + (encode(over) - encode(under)) * tint.a);
    Color { r: mix(tint.r, under.r), g: mix(tint.g, under.g), b: mix(tint.b, under.b), a: 1.0 }
}

pub(super) const WORD_WASH: f32 = 0.30;

pub(crate) fn look(p: &Pal, k: &Kit) -> DiffLook {
    let (added, removed) = (flat(p.added_line, p.paper), flat(p.removed_line, p.paper));
    let picked = flat(p.amber.alpha(if p.dark { 0.16 } else { 0.14 }), p.paper);
    DiffLook::from_kit(k)
        .bg(p.paper)
        .text(p.text)
        .muted(p.secondary)
        .faint(p.tertiary)
        .border(p.line)
        .header(p.paper)
        .hover(p.hover)
        .added(added, added, flat(p.added_word.alpha(WORD_WASH), added))
        .added_bar(p.green)
        .added_number(p.secondary)
        .added_count(p.green)
        .removed(removed, removed, flat(p.removed_word.alpha(WORD_WASH), removed))
        .removed_bar(p.red)
        .removed_number(p.secondary)
        .removed_count(p.removed)
        .gap(p.well)
        .separator(p.well)
        .empty(p.well)
        .selected(picked, picked)
        .selection(k.selection())
        .accent(p.accent, p.paper)
}

pub(crate) fn code_font() -> TextStyle {
    TextStyle { line_height: LINE, ..mono(12.0, 400.0) }
}

pub(super) fn page(s: &App, page: &Rc<Page>, lists: &PageRows, open: Tab) -> Option<El> {
    let id = page.item.id.clone();
    let shown = s.diff_view.shown.get(&id)?;
    if !Rc::ptr_eq(&shown.files, &page.files) || shown.entries != page.entries {
        return None;
    }
    let panel = col().key(super::scroll_key(&id, Tab::Changes)).w_full().min_h(0.0);
    let win_slot = reader_slot(s);
    let reset = id.clone();
    let panel = panel.on_unmount(move |s: &mut App, _: &mut Tx| leave(s, &reset, win_slot));
    let rows = lists.rows.clone();
    let list = list_rows(&rows)?;
    let end = list.end;
    let files = {
        let (page, rows, keys) = (page.clone(), rows.clone(), lists.keys.clone());
        let start = list.start;
        let rows = col().key(Tab::Changes.list_key()).w_full().growth(GrowthSpec::default()).virtual_rows_version(&(id.as_str(), lists.version)).virtual_rows(
            list.len(),
            26.0,
            move |_: &App, i| std::borrow::Cow::Owned(keys[i + start].clone()),
            move |s: &App, i| row_content(s, &page, Tab::Changes, &rows, i + start),
        );
        let files = col().key(FILES).w_full().max_h(FILES_ROOM).min_h(0.0).shrink().child(rows).scroll(ScrollSpec { stick_bottom: false });
        walk::watch(files, &id, Tab::Changes)
    };
    let row_at = |i: usize| el().key(lists.keys[i].clone()).w_full().child(row_content(s, page, Tab::Changes, &rows, i));
    let body = col()
        .w_full()
        .max_w(PAGE_WIDTH)
        .grow(1.0)
        .min_h(0.0)
        .children((0..list.start).map(row_at))
        .children((!list_hidden(page)).then_some(files))
        .child(row_at(end))
        .child(card(s, page, shown));
    let body = row().w_full().grow(1.0).min_h(0.0).px(CHANGES_INSET).pt(CHANGES_TOP).pb(CHANGES_TOP).justify_center().child(body);
    if open != Tab::Changes {
        return Some(panel.hidden(true).child(body));
    }
    let rev = shown.revision();
    let wait = shown.readers[win_slot].wait;
    let strict = s.spies.get(&id).is_some_and(|spy| spy.strict) || s.windows.both(&id, s.store.selected_id.as_deref());
    let draw = (strict && !shown.readers[win_slot].current(&rev)).then(|| {
        let (id, rev) = (id.clone(), rev.clone());
        el().key(format!("pending-draw-{win_slot}-{:x}-{:p}-{wait}", rev.0, rev.1.as_ptr())).absolute(0.0, 0.0).size(0.0, 0.0).inert().on_mount(
            move |s: &mut App, tx: &mut Tx| {
                tx.live_only();
                acknowledge(s, &id, &rev, win_slot, wait);
            },
        )
    });
    Some(panel.child(body).children(draw).grow(1.0).role("tabpanel").label(Tab::Changes.title()))
}

pub(super) fn list_rows(rows: &[Row]) -> Option<std::ops::Range<usize>> {
    let head = rows.iter().position(|row| matches!(row, Row::ListHead | Row::CommitHead))?;
    let end = rows.iter().position(|row| *row == Row::ListEnd)?;
    Some(head + 1..end)
}

fn card(s: &App, page: &Rc<Page>, shown: &Shown) -> El {
    let p = &page.look.p;
    let k = &*page.look.k;
    let item = &page.item;
    let picked = shown.picked;
    let id = item.id.clone();
    let (get, get_mut) = (id.clone(), id.clone());
    let mut view = DiffView::new(move |s: &App| s.diff_view.diff(&get), move |s: &mut App| s.diff_view.diff_mut(&get_mut))
        .key(view_key(&id))
        .look(look(p, k))
        .code_font(code_font())
        .header_height(HEADER)
        .scroll_bar(true)
        .labels({
            let files = Rc::downgrade(&shown.diff.shared_files());
            let page = page.clone();
            move |label| {
                let kit::DiffLabel::FileSummary { path, renamed_from, additions: 0, deletions: 0 } = label else { return None };
                // `path` borrows from the kit's file; identity finds that commit's entry even when paths repeat.
                let e = files.upgrade()?.iter().position(|file| std::ptr::eq(file.path(), path))?;
                let f = page.entries.file(e)?;
                page.files.get(f)?.missing.then(|| match renamed_from {
                    Some(old) => format!("{path}, renamed from {old}, changes missing"),
                    None => format!("{path}, changes missing"),
                })
            }
        })
        .on_scroll_offset({
            let (watch, benched) = (s.review_history.watch(&id, Tab::Changes), s.bench.is_some());
            move |at| {
                watch(at);
                if benched {
                    crate::bench::note_scroll(at);
                }
            }
        })
        .file_header({
            let page = page.clone();
            move |s: &App, e, _| match page.entries.file(e) {
                Some(f) => header(s, &page, f),
                None => el(),
            }
        })
        .file_note({
            let page = page.clone();
            move |s: &App, e| page.entries.file(e).map_or_else(el, |f| note(s, &page, f))
        })
        .annotation({
            let page = page.clone();
            move |s: &App, a: &Annotation| under_line(s, &page, a)
        })
        .marked_line({
            let id = id.clone();
            move |s: &App, e, side, line| s.diff_view.shown.get(&id).is_some_and(|shown| shown.marked.contains(&(e, side, line)))
        })
        .decorate_row({
            let (page, lines) = (page.clone(), shown.lines.clone());
            move |s, meta, row| {
                let over = (meta.file > 0).then(|| rule(1.0, page.look.p.strong_line).w_full());
                match page.entries.at(meta.file) {
                    Some(Entry::Section(c)) => col().w_full().children(over).child(commits::section(s, &page.look.p, &page, c)),
                    Some(Entry::File(f)) => {
                        let diff = s.diff_view.diff(&page.item.id);
                        let beside = |r: Option<usize>| r.and_then(|r| diff.row_meta(r)).filter(|m| m.file == meta.file);
                        if meta.kind == DiffRowKind::FileHeader {
                            let alone = beside(meta.index.checked_add(1)).is_none();
                            let under = if alone { under_header(s, &page, f) } else { Vec::new() };
                            return col().w_full().children(over).child(row).children(under);
                        }
                        let struck = |l| find::on_line(s, &page, f, find::Site::Struck(l));
                        let row = line_rows::dress(&page.look.p, &page.files[f], &lines[f], diff, meta, Some(picked), struck, row);
                        let row = hunk_header(s, &page, f, meta, row);
                        // The kit pins a file's header once the header's row has scrolled away whole,
                        // so what stands under it is on the row after.
                        let row = match beside(meta.index.checked_sub(1)) {
                            Some(above) if above.kind == DiffRowKind::FileHeader => {
                                col().w_full().child(col().key("under-header").w_full().children(under_header(s, &page, f))).child(row)
                            }
                            _ => row,
                        };
                        if beside(meta.index.checked_add(1)).is_none() && goes_on(s, &page.item.id, meta.file) {
                            return col().w_full().child(row).child(more(s, &page, meta.file, f));
                        }
                        row
                    }
                    None => row,
                }
            }
        })
        // Not `on_visible_file`: the kit rebuilds the whole view each time that reports, and the
        // file at the top is read from the rows here, which rebuilds only when a mark goes.
        .on_visible_rows({
            let id = id.clone();
            move |s: &mut App, rows| spied(s, &id, rows)
        });
    if page.commits.is_none() && !s.store.scoped(&id) {
        let (id, entries) = (id.clone(), page.entries.clone());
        view = view.on_fetch_text(move |s: &mut App, e, _: &mut Tx| {
            if let Some(f) = entries.file(e) {
                fetch(s, &id, f);
            }
        });
    }
    if commentable(s, item) {
        let on = id.clone();
        let outside = outside(s, item);
        let (entries, lines) = (page.entries.clone(), shown.lines.clone());
        if ranges::enabled() {
            let on = id.clone();
            view = view.on_select(move |s: &mut App, picked, tx: &mut Tx| {
                if let Some(range) = picked.filter(|range| range.start != range.end) {
                    comment(s, tx, &on, range);
                }
            });
        }
        view = view.on_comment(move |s: &mut App, range, tx: &mut Tx| comment(s, tx, &on, range)).comment_filter(move |e, at| {
            let known = entries.file(e).is_some_and(|f| lines[f].index(at).is_some());
            known || (outside && at.side == Side::New)
        });
    }
    if find::open_on(s, &id) {
        let (id, page) = (id.clone(), page.clone());
        view = view.text_highlights(move |s: &App, e, at| {
            let Some((f, lines)) = page.entries.file(e).zip(s.diff_view.shown.get(&id).and_then(|shown| shown.lines(e))) else { return Vec::new() };
            let site = match lines.index(at) {
                Some(l) => find::Site::Line(l),
                None => find::Site::Shown(at.line),
            };
            find::on_line(s, &page, f, site)
        });
    }
    let code = shown.code();
    let laid_out = shown.laid_out();
    let rows = col().w_full().grow(1.0).min_h(0.0).child(view.build(s, k)).virtual_document_copy(laid_out, {
        let code = code.clone();
        move |range| code.copied(range, picked)
    });
    let rows = if shown.mode == DiffMode::Split { copying::picks_a_column(rows, code) } else { rows };
    // The card is the diff's Tab stop: the kit's own would take j and k for its hunks.
    col()
        .key(CARD)
        .role("group")
        .label("Changed lines")
        .w_full()
        .grow(1.0)
        .min_h(DIFF_ROOM)
        .radius(10.0)
        .border(1.0, p.strong_line)
        .clip_rounded(10.0)
        .fill(p.paper)
        .focusable(true)
        .keyboard_focus_only()
        .focus_ring(2.0, 1.0, p.accent)
        .on_key(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| tx.key_on_focused() && on_key(s, ev, tx))
        // The kit fades a line's tint and its comment button out behind the pointer, which leaves a
        // trail down the diff.
        .hover_motion_within(rune::Anim::INSTANT, rune::Anim::INSTANT)
        // The watch is inside the card: ⇧Tab from the diff's first control goes to the card itself.
        .child(walk::watch_diff(rows, &id))
}

fn under_header(s: &App, page: &Page, f: usize) -> Vec<El> {
    let (p, item, file) = (&page.look.p, &page.item, &page.files[f]);
    let key = page.fold_key(s, f);
    let mut under = Vec::new();
    if s.collapsed.contains(&key) {
        return under;
    }
    if page.commits.is_none() {
        let lines = &crate::data::exports::by_file(&page.files)[f];
        let annotated = if lines.is_empty() { guide::annotations(s, p, page, f) } else { None };
        under.extend(guide::authors_note(s, p, page, f, !lines.is_empty() || annotated.is_some()));
        under.extend(annotated);
        if !lines.is_empty() {
            under.push(exports::disclosure(s, p, page, f));
            if s.expanded_exports.contains(&key) {
                under.extend(lines.iter().map(|&l| exports::item(p, page, f, l)));
            }
        }
        if image_diff::enabled() && image_diff::compares(file) && !file.lines.is_empty() {
            under.extend(image_diff::compare(s, p, &page.look.k, page, f));
        }
    }
    if unshown(item, file).is_none() && waits_for_click(file) && !s.expanded_large.contains(&key) {
        under.push(show_diff(p, page, s, f));
    }
    under
}

const MORE: &str = "more-";
/// As tall as the kit draws a gap.
const MORE_HEIGHT: f32 = 32.0;

fn more_key(f: usize) -> String {
    format!("{MORE}{f}")
}

/// Whether the file may go on under its last hunk, by lines the kit can't count and so draws
/// nothing for. A diff has three unchanged lines under a change wherever the file does.
fn goes_on(s: &App, id: &str, e: usize) -> bool {
    let Some((item, shown)) = s.store.item(id).zip(s.diff_view.shown.get(id)) else { return false };
    let Some(file) = shown.entries.file(e).map(|f| &shown.files[f]) else { return false };
    if commits::on() || s.store.scoped(id) || !s.store.expandable(item, file) || shown.diff.collapsed(e) {
        return false;
    }
    let read = s.store.file_text(item, file).and_then(Loadable::value);
    let ends = read.is_some_and(|lines| file.lines.last().and_then(|line| line.new_number) >= i64::try_from(lines.len()).ok());
    let cut = file.lines.iter().rev().take(3).all(|line| line.kind == LineKind::Context);
    cut && !ends && shown.diff.hidden(e, shown.diff.files()[e].hunks.len()).is_none()
}

/// What stands for the lines under a file's last hunk until its text is read and the kit's own row
/// can count them. It's drawn as that row is.
fn more(s: &App, page: &Page, e: usize, f: usize) -> El {
    let p = &page.look.p;
    let diff = s.diff_view.diff(&page.item.id);
    let gap = diff.files()[e].hunks.len();
    let gutter = DiffView::new(|s: &App| &s.diff_view.none, |s: &mut App| &mut s.diff_view.none).code_font(code_font()).annotation_gutter_w(diff, e);
    let loading = "Loading the file…";
    let (says, label) = if diff.gap_pending(e, gap) { (loading, loading) } else { ("Show more", "Show more: the lines under the last change") };
    let face = row()
        .key(more_key(f))
        .role("button")
        .label(label)
        .w_full()
        .h(MORE_HEIGHT)
        .center_y()
        .gap(12.0)
        .fill(p.well)
        .hover(p.hover)
        .child(row().w(gutter).center().child(icon(&I::CHEVRON_DOWN, 16.0).color(p.secondary)))
        .child(text(says).font(mono(12.0, 400.0)).color(p.secondary).px(6.0));
    let id = page.item.id.clone();
    reach_within(p, face).on_press(move |s: &mut App, tx: &mut Tx| reveal_context(s, tx, &id, f, &[(gap, kit::Expand::Down)]))
}

fn ordinal(shown: &Shown, meta: DiffRowMeta) -> Option<usize> {
    let hunks = &shown.diff.files().get(meta.file)?.hunks;
    if let DiffRowKind::Gap(gap) = meta.kind {
        return (!hunks.is_empty()).then(|| gap.min(hunks.len() - 1));
    }
    let at = line_at(meta)?;
    hunks.partition_point(|h| h.first(at.side) <= at.line).checked_sub(1)
}

fn header_on(shown: &Shown, meta: DiffRowMeta) -> Option<usize> {
    let h = ordinal(shown, meta)?;
    let stands = match meta.kind {
        DiffRowKind::Gap(g) => g == h,
        DiffRowKind::Line if shown.diff.hidden(meta.file, h) == Some(0) => {
            let first = first_line(shown, meta.file, h)?;
            let here = if first.side == Side::New { meta.new_line } else { meta.old_line };
            here == Some(first.line)
        }
        _ => false,
    };
    shown.lines(meta.file)?.headers.get(h).copied().filter(|_| stands)
}

pub(super) fn hunk_on_screen(s: &App, id: &str, (f, l): hunks::Place) -> bool {
    let Some(shown) = s.diff_view.shown.get(id) else { return false };
    let Some(rows) = shown.readers[reader_slot(s)].rows.clone() else { return false };
    rows.filter_map(|r| shown.diff.row_meta(r)).any(|m| shown.entries.file(m.file) == Some(f) && header_on(shown, m) == Some(l))
}

fn hunk_header(s: &App, page: &Page, f: usize, meta: DiffRowMeta, body: El) -> El {
    let id = &page.item.id;
    let Some(l) = s.diff_view.shown.get(id).and_then(|shown| header_on(shown, meta)) else { return body };
    let p = &page.look.p;
    let mark = hunks::header_mark(p, hunks::is_current(s, id, f, l));
    let asks = (page.commits.is_none() && guide::asks(&page.item)).then(|| {
        let over = row().center_y().pl(8.0).pr(6.0).fill(p.well).child(guide::ask(s, p, page, f, l));
        over.pin(None, Some(0.0), Some(0.0), Some(0.0))
    });
    if matches!(meta.kind, DiffRowKind::Gap(_)) {
        return el().w_full().hover_group_pointer().child(body).children(mark).children(asks);
    }
    let title = el().w_full().fill(p.well).hover_group_pointer().child(hunk_text(p, &page.files[f].lines[l].text)).children(mark).children(asks);
    col().w_full().child(title).child(body)
}

fn hunk_text(p: &Pal, header: &str) -> El {
    let context = header.strip_prefix("@@").and_then(|rest| rest.find("@@")).map_or(header.len(), |close| 2 + close + 2);
    let spans = vec![Span::new(context, header.len()).color(p.secondary).weight(MEDIUM)];
    let words = rich(header.to_owned(), spans).font(code_font()).color(p.tertiary);
    row().w_full().h(HUNK_HEIGHT).px(12.0).center_y().child(words.single_line().help_when_truncated(header))
}

fn header(s: &App, page: &Page, f: usize) -> El {
    let p = &page.look.p;
    let bar = match page.commits {
        Some(_) => commits::file_header(p, page, f),
        None => {
            let file = &page.files[f];
            let (id, fid) = (page.item.id.clone(), file.id());
            file_bar(s, p, page, f, !s.is_collapsed(&page.item, &fid), move |s: &mut App| s.toggle_collapsed(&id, &fid))
        }
    };
    walk::watch_pinned(headed(p, bar), &page.item.id)
}

pub(crate) fn headed(p: &Pal, bar: El) -> El {
    col().w_full().h_full().fill(p.paper).child(bar.h(HEADER - 1.0)).child(el().w_full().h(1.0).fill(p.line))
}

fn note(s: &App, page: &Page, f: usize) -> El {
    let p = &page.look.p;
    let file = &page.files[f];
    let said = unshown(&page.item, file);
    if page.commits.is_none()
        && image_diff::enabled()
        && image_diff::compares(file)
        && let Some(pictures) = image_diff::compare(s, p, &page.look.k, page, f)
    {
        let missing = file.missing.then_some(said).flatten();
        return col().w_full().children(missing.map(|said| note_row(p, said))).child(pictures);
    }
    note_row(p, said.unwrap_or_else(|| "No changes to show.".into()))
}

fn note_row(p: &Pal, said: String) -> El {
    row().w_full().py(14.0).center().fill(p.paper).role("note").label(said.clone()).child(text(said).font(ui(12.0, 400.0)).color(p.secondary))
}

fn under_line(s: &App, page: &Page, a: &Annotation) -> El {
    let p = &page.look.p;
    let k = &*page.look.k;
    let item = &page.item;
    let band = |body: El| el().w_full().pl(THREAD_INSET).pr(14.0).fill(p.well).child(body.max_w(760.0));
    if let Some(thread) = page.threads.iter().find(|thread| note_id(thread) == a.id) {
        let here = is_here(s, item, Tab::Changes, thread);
        if !threads::shows_open(s, item, thread) {
            return band(threads::folded(s, p, item, thread, here)).py(4.0);
        }
        return band(thread_card(s, p, k, item, thread, Head::Bare, here)).py(8.0).child(threads::fold_mark(p, item, thread).absolute(6.0, 14.0));
    }
    let Some(key) = s.line_comment.clone().filter(|key| key.item() == item.id) else { return el() };
    let line = match &key {
        DraftKey::Line(_, _, l) => page.entries.file(a.file).and_then(|f| page.files[f].lines.get(*l)),
        _ => None,
    };
    let number = line.and_then(|line| line.new_number.or(line.old_number)).unwrap_or(i64::from(a.at.line));
    let says = ranges::placeholder(s, &key, number);
    col()
        .w_full()
        .pl(THREAD_INSET)
        .pr(14.0)
        .py(10.0)
        .fill(p.well)
        .children(ranges::caption(s, p, &key))
        .child(composer(s, p, k, key, &says, "Comment", true).max_w(760.0))
}

fn fetch(s: &mut App, id: &str, f: usize) {
    let Some(file) = s.diff_view.shown.get(id).and_then(|shown| shown.files.get(f)).cloned() else { return };
    let Some(item) = s.store.item(id).cloned() else { return };
    if s.store.expandable(&item, &file) {
        s.store.load_file_text(&item, &file);
    }
    if let Some(shown) = s.diff_view.shown.get_mut(id) {
        shown.asked.insert(f);
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Stop {
    Header(Entry),
    Thread(String),
    Composer,
    More(usize),
}

pub(super) fn next_stop(s: &App, id: &str, from: &str, back: bool) -> Option<Stop> {
    let shown = s.diff_view.shown.get(id)?;
    let item = s.store.item(id)?;
    let (_, at) = from.split_once("/rows/df")?;
    let (row, within) = at.split_once('/')?;
    let e = row.split(['.', '#']).next()?.parse().ok()?;
    let mut stops: Vec<((usize, usize), Stop)> = Vec::new();
    for (e, entry) in shown.entries.0.iter().enumerate() {
        let waits = |f: usize| waits_for_click(&shown.files[f]) && !s.expanded_large.contains(&shown.keys[f]);
        if matches!(*entry, Entry::File(f) if commits::on() && !waits(f)) {
            continue;
        }
        stops.push(((shown.first_row(e), 0), Stop::Header(*entry)));
        if let Entry::File(f) = *entry
            && goes_on(s, id, e)
        {
            stops.push(((shown.last_row(e), usize::MAX), Stop::More(f)));
        }
    }
    let threads = shown.threads.as_ref().map_or(&[][..], |t| t.as_slice());
    let mut here = within.rsplit('/').next().filter(|key| key.starts_with(MORE)).map(|_| (shown.last_row(e), usize::MAX));
    for (i, note) in shown.diff.annotations().iter().enumerate() {
        let Some(row) = shown.diff.row_of_line(note.file, note.at.side, note.at.line) else { continue };
        let place = (row, i + 1);
        if within.contains(&format!("notes/{}/", walk::in_path(&format!("a.{}", note.id)))) {
            here = Some(place);
        }
        if note.id == COMPOSER {
            stops.push((place, Stop::Composer));
        } else if let Some(thread) = threads.iter().find(|t| note_id(t) == note.id)
            && (takes_replies(thread) || !threads::shows_open(s, item, thread))
        {
            stops.push((place, Stop::Thread(thread.id.clone())));
        }
    }
    let here = here.unwrap_or((shown.first_row(e), usize::from(row.contains('.'))));
    stops.sort_by_key(|(place, _)| *place);
    let mut stops = stops.into_iter();
    let next = if back { stops.rfind(|(place, _)| *place < here) } else { stops.find(|(place, _)| *place > here) };
    next.map(|(_, stop)| stop)
}

pub(super) fn land_on(s: &mut App, tx: &mut Tx, id: &str, stop: Stop, back: bool) {
    let Some(shown) = s.diff_view.shown.get_mut(id) else { return };
    match stop {
        Stop::Header(entry) => {
            let Some(e) = shown.entries.of(entry) else { return };
            shown.diff.scroll_to_file(e, tx);
            let (within, key) = match entry {
                Entry::Section(c) if back => (format!("commit-{c}"), "skip".to_string()),
                Entry::Section(c) => (CARD.to_string(), format!("commit-{c}")),
                Entry::File(_) if commits::on() => (format!("df{e}"), "show-diff".to_string()),
                Entry::File(f) if back => last_under_header(s, id, e, f),
                Entry::File(f) => (format!("file-{f}"), "fold".to_string()),
            };
            tx.focus_when_shown_in(within, key, true);
        }
        Stop::Thread(thread) => {
            let on = shown.diff.annotations().iter().find(|a| a.id == format!("t{thread}")).map(|a| (a.file, a.at));
            if let Some((e, at)) = on {
                shown.diff.scroll_to_line(e, at, tx);
            }
            match last_in_thread(s, id, &thread).filter(|_| back) {
                Some(key) => tx.focus_when_shown_in(format!("thread-{thread}"), key, true),
                None => tx.focus_when_shown_in(CARD, format!("thread-{thread}"), true),
            }
        }
        Stop::Composer => {
            let on = shown.diff.annotations().iter().find(|a| a.id == COMPOSER).map(|a| (a.file, a.at));
            if let Some((e, at)) = on {
                shown.diff.scroll_to_line(e, at, tx);
            }
            tx.focus_when_shown_in(CARD, format!("a.{COMPOSER}"), true);
        }
        Stop::More(f) => {
            let Some(e) = shown.entries.of(Entry::File(f)) else { return };
            if let Some(last) = shown.files[f].lines.len().checked_sub(1).and_then(|l| shown.line(e, l)) {
                shown.diff.scroll_to_line(e, last, tx);
            }
            tx.focus_when_shown_in(CARD, more_key(f), true);
        }
    }
}

fn last_under_header(s: &App, id: &str, e: usize, f: usize) -> (String, String) {
    let header = (format!("file-{f}"), "viewed".to_string());
    let Some(shown) = s.diff_view.shown.get(id) else { return header };
    let key = &shown.keys[f];
    if s.collapsed.contains(key) {
        return header;
    }
    let file = &shown.files[f];
    if waits_for_click(file) && !file.lines.is_empty() && !s.expanded_large.contains(key) {
        return (format!("df{e}"), "show-diff".to_string());
    }
    match crate::data::exports::by_file(&shown.files)[f].last() {
        Some(l) if s.expanded_exports.contains(key) => (CARD.to_string(), format!("export-jump-{f}-{l}")),
        Some(_) => (CARD.to_string(), format!("exports-{f}-trigger")),
        None => header,
    }
}

fn last_in_thread(s: &App, id: &str, thread: &str) -> Option<&'static str> {
    let item = s.store.item(id)?;
    let thread = s.diff_view.shown.get(id)?.threads.as_ref()?.iter().find(|t| t.id == thread)?;
    if !threads::shows_open(s, item, thread) {
        return Some("fold");
    }
    walk::last_in_thread(s, item, thread)
}

fn spied(s: &mut App, id: &str, rows: std::ops::Range<usize>) -> bool {
    let set = s.store.commits.get(id).and_then(Loadable::value).filter(|_| commits::on());
    let Some(shown) = s.diff_view.shown.get(id) else { return false };
    let win_slot = reader_slot(s);
    let both = s.windows.both(id, s.store.selected_id.as_deref());
    let (diff, entries) = (&shown.diff, &shown.entries);
    let spy = s.spies.entry(id.to_string()).or_default();
    let first = diff.row_meta(rows.start);
    let on = first.and_then(|m| Some((m, entries.at(m.file)?)));
    spy.top = on.and_then(|(m, _)| entries.file(m.file));
    let top_hunk = first.and_then(|m| Some((entries.file(m.file)?, *shown.lines(m.file)?.headers.get(ordinal(shown, m)?)?)));
    let turn = s.review_history.user_turn(id);
    let mut unmarked = spy.hunks.observe(top_hunk, turn);
    spy.row = on.map_or(0, |(m, _)| rows.start - shown.first_row(m.file));
    let header = |entry: Entry| {
        entries.of(entry).is_some_and(|e| rows.clone().filter_map(|r| diff.row_meta(r)).any(|m| m.file == e && m.kind == DiffRowKind::FileHeader))
    };
    let bottom = rows.end >= diff.row_count();
    if let Some(set) = set {
        spy.commit = on.map(|(_, entry)| match entry {
            Entry::Section(c) => c,
            Entry::File(f) => set.owner[f],
        });
        spy.landed = spy.landed.filter(|&landed| landed == turn);
        spy.tops[usize::from(s.windows.here().is_some())] = spy.commit;
        spy.commit_aimed = spy.commit_aimed.filter(|&c| bottom && header(Entry::Section(c)));
    }
    spy.aimed = spy.aimed.filter(|&f| bottom && header(Entry::File(f)));
    if let Some(picked) = &mut spy.file {
        let here = spy.top == Some(picked.what) || header(Entry::File(picked.what));
        if !picked.stays(here) {
            spy.file = None;
            unmarked = true;
        }
    }
    if let Some(picked) = &mut spy.thread[slot(Tab::Changes)] {
        let note = diff.annotations().iter().find(|a| a.id.strip_prefix('t') == Some(&picked.what));
        let here = note.and_then(|a| diff.row_of_line(a.file, a.at.side, a.at.line)).is_some_and(|r| rows.contains(&r));
        if !picked.stays(here) {
            spy.thread[slot(Tab::Changes)] = None;
            unmarked = true;
        }
    }
    spy.strict |= both;
    if let Some(shown) = s.diff_view.shown.get_mut(id) {
        shown.readers[win_slot].rows = (!rows.is_empty()).then(|| rows.clone());
    }
    unmarked
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::Ordering;

    use rune::{Env, Mods, Runtime};

    use super::super::copying::tests::copy_over;
    use super::*;

    pub fn window_at(width: f32, scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((width, 820.0), Env::new(true, 1.0));
        rt.update(move |s, _| scene(s));
        frames(&mut rt);
        rt
    }

    pub fn window(scene: fn(&mut App)) -> Runtime<App> {
        window_at(1240.0, scene)
    }

    pub fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    pub fn id(rt: &Runtime<App>) -> String {
        rt.state.store.selected_id.clone().expect("a request is open")
    }

    pub fn diff(rt: &Runtime<App>) -> &DiffState {
        rt.state.diff_view.of(&id(rt)).expect("the kit's view shows the request")
    }

    pub fn files(rt: &Runtime<App>) -> Rc<Vec<FileDiff>> {
        rt.state.store.diffs.get(&id(rt)).and_then(Loadable::value).cloned().expect("its changes")
    }

    fn find_status(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.role == "status" && e.path.contains("find-bar")).and_then(|e| e.label.or(e.accessible_name))
    }

    /// Has the request know its head commit, which a file's whole text is read at.
    pub fn at_head(s: &mut App, id: &str) {
        let refs = crate::data::models::DiffRefs { base_sha: "a07c3e".into(), start_sha: "a07c3e".into(), head_sha: crate::fixtures::HEAD.into() };
        s.store.diff_refs.insert(id.into(), refs);
    }

    /// Whether an element's text starts with `start`. The kit's wrapped code has zero-width
    /// spaces where a long line may break, which aren't the line's.
    fn starts(text: Option<&str>, start: &str) -> bool {
        text.is_some_and(|t| t.replace('\u{200b}', "").starts_with(start))
    }

    pub fn text_at(rt: &Runtime<App>, start: &str) -> Option<[f32; 4]> {
        rt.elements().into_iter().find(|e| starts(e.text.as_deref(), start)).map(|e| e.rect)
    }

    fn has_key(rt: &Runtime<App>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    pub fn press(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent::from(key));
        frames(rt);
    }

    pub fn letter(rt: &mut Runtime<App>, c: &str) {
        press(rt, Key::Text(c.into()));
    }

    #[test]
    fn the_exported_changes_disclosure_is_under_the_file_header() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            crate::scene_changes(s);
            let id = s.store.selected_id.clone().unwrap();
            s.store.diffs.insert(id, Loadable::Loaded(Rc::new(crate::fixtures::exported_changes())));
        });
        assert!(has_key(&rt, CARD) && has_key(&rt, "exports-0-trigger"));
        rt.update(|_, tx| tx.focus("exports-0-trigger", true));
        press(&mut rt, Key::Enter);
        assert!(has_key(&rt, "export-jump-0-1"));
        rt.update(|_, tx| tx.focus("export-jump-0-1", true));
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.spies[&id(&rt)].file.as_ref().unwrap().what, 0);
        assert_eq!(hunks::current(&rt.state), Ok((0, 0)));
    }

    #[test]
    fn folded_missing_file_heading_says_changes_missing() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            crate::scene_changes(s);
            let id = s.store.selected_id.clone().expect("a request");
            let mut files = crate::fixtures::filter_files(&["src/parser.rs", "src/next.rs"]);
            files[0].missing = true;
            files[0].diff.clear();
            files[0] = files[0].clone().prepared();
            s.store.diffs.insert(id, Loadable::Loaded(Rc::new(files)));
        });
        let all = files(&rt);
        let index = all.iter().position(|f| f.missing).expect("the missing file");
        let (file, path) = (all[index].id(), all[index].path().to_string());
        let request = id(&rt);
        rt.update(move |s, _| s.toggle_collapsed(&request, &file));
        frames(&mut rt);
        let open = id(&rt);
        let e = rt.state.diff_view.shown[&open].entries.of(Entry::File(index)).expect("the missing file's place");
        assert!(diff(&rt).collapsed(e), "the missing file is folded");
        let heading = rt
            .elements()
            .into_iter()
            .find(|e| e.role == "heading" && e.label.as_deref().is_some_and(|label| label.starts_with(&path)))
            .expect("the missing file's heading");
        let label = heading.label.as_deref().unwrap_or_default();
        assert!(!label.contains("0 added, 0 removed"), "a folded missing file must not announce zero counts: {label:?}");
        assert!(label.contains("changes missing"), "a folded missing file's heading says its changes are missing: {label:?}");
    }

    #[test]
    fn one_view_draws_every_file_under_the_file_list() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_changes);
        assert!(has_key(&rt, CARD) && has_key(&rt, FILES));
        let all = files(&rt);
        let st = diff(&rt);
        assert_eq!(st.files().len(), all.len());
        for (kit, ours) in st.files().iter().zip(all.iter()) {
            assert_eq!(kit.path(), ours.path());
        }
        let list = text_at(&rt, "0 of 3 viewed").expect("the list's head");
        let code = text_at(&rt, "pub struct ExportJob").expect("the first file's code");
        assert!(list[1] < code[1]);
        assert!(rt.elements().iter().any(|e| e.role == "checkbox" && e.label.as_deref() == Some("Viewed")));
    }

    #[test]
    fn a_files_header_is_pinned_once_its_own_height_has_scrolled_away() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        let header = |rt: &Runtime<App>| {
            let card = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(CARD)).expect("the diff").rect;
            let tops = rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("file-0")).map(|e| e.rect[1] - card[1]);
            tops.fold(f32::MIN, f32::max)
        };
        assert!(header(&rt) < 3.0 && header(&rt) >= 0.0, "{}", header(&rt));
        for _ in 0..10 {
            rt.wheel(800.0, 600.0, -(HEADER / 10.0 + 0.1));
            frames(&mut rt);
        }
        for _ in 0..20 {
            assert!((0.0..3.0).contains(&header(&rt)), "its exports are still scrolling by under it: {}", header(&rt));
            rt.wheel(800.0, 600.0, -4.0);
            frames(&mut rt);
        }
    }

    #[test]
    fn the_list_folds_to_its_toolbar_and_the_diff_takes_its_room() {
        let _serial = crate::test_support::serial();
        for (scene, hide, show) in [(crate::scene_changes as fn(&mut App), "Hide Files", "Show Files"), (crate::scene_commits, "Hide Commits", "Show Commits")]
        {
            for width in [1240.0, 760.0] {
                let mut rt = window_at(width, scene);
                let toggle = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("list-toggle")).expect("the button");
                let card = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(CARD)).expect("the diff").rect;
                let was = (toggle(&rt), card(&rt));
                assert_eq!((was.0.role, was.0.accessible_name.as_deref(), was.0.focusable), ("button", Some(hide), true));
                rt.update(|_, tx| tx.focus("list-toggle", true));
                press(&mut rt, Key::Enter);
                assert!(prefs::read(|p| p.files_hidden) && !has_key(&rt, FILES));
                let now = (toggle(&rt), card(&rt));
                assert_eq!((now.0.accessible_name.as_deref(), now.0.focused), (Some(show), true), "the keyboard stays on it");
                assert_eq!(now.0.rect[1], was.0.rect[1], "the toolbar is where it was");
                assert!(now.1[3] > was.1[3] + 50.0, "{:?} {:?}", was.1, now.1);
                press(&mut rt, Key::Enter);
                assert!(!prefs::read(|p| p.files_hidden) && has_key(&rt, FILES));
                assert_eq!(card(&rt), was.1);
            }
        }
    }

    #[test]
    fn indexed_matching_agrees_with_scanning_for_every_case() {
        let file = |old: &str, new: &str| FileDiff {
            old_path: old.into(),
            new_path: new.into(),
            diff: String::new(),
            new_file: false,
            renamed_file: false,
            deleted_file: false,
            too_large: false,
            missing: false,
            collapsed: false,
            generated_file: false,
            lines: vec![],
            added: 0,
            removed: 0,
            digest: 0,
        };
        let check = |old_files: &[FileDiff], old: &Entries, new_files: &[FileDiff], new: &Entries, fresh: bool, label: &str| {
            let was = |e: usize| match old.at(e)? {
                Entry::File(f) if fresh => new.of(Entry::File(new_files.iter().position(|file| file.id() == old_files[f].id())?)),
                Entry::Section(_) if fresh => None,
                entry => new.of(entry),
            };
            let now = new.matcher(old, old_files, new_files, fresh);
            for e in 0..old.0.len() + 3 {
                assert_eq!(now(e), was(e), "{label}: fresh {fresh}, old entry {e}, old {:?}, new {:?}", old.0, new.0);
            }
        };

        let old_files = vec![
            file("src/a.rs", "src/a.rs"),
            file("src/old.rs", "src/old.rs"),
            file("x", "y→z"),
            file("src/dup.rs", "src/dup.rs"),
            file("src/dup.rs", "src/dup.rs"),
            file("src/visible_dup.rs", "src/visible_dup.rs"),
        ];
        let new_files = vec![
            file("src/a.rs", "src/a.rs"),
            file("src/old.rs", "src/renamed.rs"),
            file("x→y", "z"),
            file("src/dup.rs", "src/dup.rs"),
            file("src/dup.rs", "src/dup.rs"),
            file("src/visible_dup.rs", "src/visible_dup.rs"),
            file("src/visible_dup.rs", "src/visible_dup.rs"),
        ];
        let old_entries = Entries(vec![
            Entry::Section(0),
            Entry::File(0),
            Entry::File(1),
            Entry::File(2),
            Entry::File(3),
            Entry::File(3),
            Entry::File(4),
            Entry::File(5),
            Entry::Section(1),
        ]);
        let new_entries =
            Entries(vec![Entry::Section(0), Entry::File(0), Entry::File(1), Entry::File(2), Entry::File(2), Entry::File(4), Entry::File(5), Entry::Section(1)]);
        for fresh in [false, true] {
            check(&old_files, &old_entries, &new_files, &new_entries, fresh, "edge cases");
            check(&old_files, &Entries(vec![]), &new_files, &new_entries, fresh, "empty old");
            check(&old_files, &old_entries, &new_files, &Entries(vec![]), fresh, "empty new");
        }
        // The first new file with `src/dup.rs`'s id is hidden from new_entries, so even the visible duplicate must not be used.
        assert_eq!(new_entries.matcher(&old_entries, &old_files, &new_files, true)(4), None);
        assert_eq!(new_entries.matcher(&old_entries, &old_files, &new_files, true)(7), Some(6));
        assert_eq!(new_entries.matcher(&old_entries, &old_files, &new_files, false)(7), new_entries.of(Entry::File(5)));

        fn rnd(seed: &mut u64, n: usize) -> usize {
            *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((*seed >> 33) as usize) % n
        }
        fn make_entries(seed: &mut u64, count: usize, files: usize) -> Entries {
            let mut out = Vec::with_capacity(count);
            for _ in 0..count {
                out.push(if files == 0 || rnd(seed, 4) == 0 { Entry::Section(rnd(seed, 3)) } else { Entry::File(rnd(seed, files)) });
            }
            Entries(out)
        }
        let names = ["a", "b", "a→b", "a→b→c", "old", "new", ""];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for round in 0..200 {
            let old_files: Vec<FileDiff> =
                (0..rnd(&mut seed, 7)).map(|_| file(names[rnd(&mut seed, names.len())], names[rnd(&mut seed, names.len())])).collect();
            let new_files: Vec<FileDiff> =
                (0..rnd(&mut seed, 8)).map(|_| file(names[rnd(&mut seed, names.len())], names[rnd(&mut seed, names.len())])).collect();
            let old_count = rnd(&mut seed, 9);
            let old_entries = make_entries(&mut seed, old_count, old_files.len());
            let new_count = rnd(&mut seed, 10);
            let new_entries = make_entries(&mut seed, new_count, new_files.len());
            for fresh in [false, true] {
                check(&old_files, &old_entries, &new_files, &new_entries, fresh, &format!("round {round}"));
            }
        }
    }

    #[test]
    fn a_commits_section_stands_over_its_files_unless_it_is_folded() {
        let commits = crate::fixtures::commits().into_iter().take(2).collect();
        let set = CommitSet { commits, spans: vec![0..2, 2..3], owner: vec![0, 0, 1], ..CommitSet::default() };
        let all = Entries::commits(&set, &[false, false]);
        assert_eq!(all.0, [Entry::Section(0), Entry::File(0), Entry::File(1), Entry::Section(1), Entry::File(2)]);
        assert_eq!((all.file(0), all.file(2), all.file(9)), (None, Some(1), None));
        assert_eq!((all.of(Entry::File(2)), all.of(Entry::Section(1))), (Some(4), Some(3)));
        let folded = Entries::commits(&set, &[true, false]);
        assert_eq!(folded.0, [Entry::Section(0), Entry::Section(1), Entry::File(2)]);
        assert_eq!(folded.of(Entry::File(1)), None);
    }

    pub fn notes(rt: &Runtime<App>) -> Vec<(usize, Side, u32, String)> {
        let mut notes: Vec<_> = diff(rt).annotations().iter().map(|a| (a.file, a.at.side, a.at.line, a.id.clone())).collect();
        notes.sort();
        notes
    }

    #[test]
    fn threads_and_a_pending_draft_sit_under_their_lines_in_both_modes() {
        let _serial = crate::test_support::serial();
        for scene in [crate::scene_thread_line as fn(&mut App), crate::scene_thread_line_split] {
            let rt = window(scene);
            let all = files(&rt);
            let threads = rt.state.store.discussions.get(&id(&rt)).and_then(Loadable::value).cloned().unwrap();
            let on = |thread: &str| threads.iter().find(|t| t.id == thread).map(note_id).unwrap();
            let notes = notes(&rt);
            assert!(notes.contains(&(0, Side::New, 28, on("t1"))), "{notes:?}");
            assert!(notes.iter().any(|(f, side, line, _)| (*f, *side, *line) == (0, Side::New, 31)), "{notes:?}");
            assert!(notes.iter().all(|(f, side, line, _)| Lines::of(&all[*f]).index(LineRef::new(*side, *line)).is_some()));
            let line = text_at(&rt, "        while let Some(rows)").expect("the thread's line is on screen");
            let thread = text_at(&rt, "Should the flush be optional?").expect("the thread is on screen");
            assert!(thread[1] > line[1] && thread[1] - line[1] < 90.0, "{line:?} {thread:?}");
            if std::ptr::fn_addr_eq(scene, crate::scene_thread_line as fn(&mut App)) {
                let pending = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.text.as_deref().is_some_and(|t| t.contains("comment there would settle")))
                    .expect("the pending reply")
                    .rect;
                assert!(pending[1] > thread[1]);
                assert!(text_at(&rt, "Pending").is_some());
            }
            let shown = &rt.state.diff_view.shown[&id(&rt)];
            assert!(shown.marked.contains(&(0, Side::New, 28)) && !shown.marked.contains(&(0, Side::New, 27)));
        }
    }

    pub fn press_plus(rt: &mut Runtime<App>, start: &str, right: bool) {
        let line = rt
            .elements()
            .into_iter()
            .filter(|e| starts(e.text.as_deref(), start))
            .map(|e| e.rect)
            .reduce(|a, b| if (b[0] > a[0]) == right { b } else { a })
            .expect("the line is on screen");
        let plus = rt
            .elements()
            .into_iter()
            .filter(|e| e.key.as_deref() == Some("plus"))
            .filter(|e| (e.rect[1] - line[1]).abs() < 6.0 && e.rect[0] < line[0])
            .map(|e| e.rect)
            .reduce(|a, b| if b[0] > a[0] { b } else { a })
            .expect("the line has a comment button");
        let (x, y) = (plus[0] + plus[2] / 2.0, plus[1] + plus[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    #[test]
    fn the_plus_opens_a_box_on_the_line_it_is_on() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        let all = files(&rt);
        press_plus(&mut rt, "    cursor: Option<RowId>,", false);
        let l = all[0].lines.iter().position(|l| l.kind == LineKind::Removed && l.old_number == Some(15)).unwrap();
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(id(&rt), all[0].id(), l)));
        assert!(notes(&rt).contains(&(0, Side::Old, 15, "c".into())));
        let line = text_at(&rt, "    cursor: Option<RowId>,").unwrap();
        let hint = rt.elements().into_iter().find(|e| e.role == "button" && e.label.as_deref() == Some("Cancel")).expect("the box's Cancel").rect;
        assert!(hint[1] > line[1]);
        assert!(rt.elements().iter().any(|e| e.path.contains("/a.c/") && e.path.ends_with("/input")));
        let caret = focused(&rt).expect("the box has the keyboard");
        assert!(caret.contains("/diff/") && caret.contains("/a.c/"), "{caret}");
        rt.update(|s, _| {
            let key = s.line_comment.clone().unwrap();
            super::super::cancel(s, &key);
        });
        frames(&mut rt);
        assert_eq!(rt.state.line_comment, None);
        assert!(!notes(&rt).iter().any(|n| n.3 == "c"));
    }

    fn focused(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.focused && !e.exiting).map(|e| e.path)
    }

    pub fn pick(rt: &mut Runtime<App>, thread: &'static str) {
        rt.update(move |s, tx| {
            let jump = super::super::pick_thread(s, Tab::Changes, thread).expect("the thread is on a line");
            super::super::go(s, tx, jump);
        });
        frames(rt);
    }

    #[test]
    fn e_and_r_act_on_the_thread_the_keys_are_on_under_its_line() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        pick(&mut rt, "t1");
        assert!(text_at(&rt, "Should the flush be optional?").is_some());
        letter(&mut rt, "e");
        assert_eq!(rt.state.store.asked_resolved, [("t1".to_string(), true)]);
        letter(&mut rt, "r");
        let caret = focused(&rt).expect("the reply box has the keyboard");
        assert!(caret.contains("/diff/") && caret.contains("reply-"), "{caret}");
        assert!(text_at(&rt, "Add to Review").is_some());
        assert!(text_at(&rt, "Reply Now").is_some());
        let key = DraftKey::Reply(id(&rt), "t1".into());
        rt.update(move |s, _| {
            s.draft_mut(&key).text = "I'll take another look.".into();
            s.store.answer = Some(Ok(()));
            s.store.bg.inert = true;
        });
        rt.key(KeyEvent { key: Key::Enter, mods: Mods { cmd: true, ..Default::default() } });
        frames(&mut rt);
        assert_eq!(rt.state.store.busy.as_deref(), Some("Adding to your review…"));
    }

    #[test]
    fn tab_reaches_a_files_head_and_a_fold_hands_the_keyboard_back_to_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_thread_line);
        let stops = |rt: &Runtime<App>, key: &str| rt.elements().iter().any(|e| e.focusable && e.key.as_deref() == Some(key) && e.path.contains("/diff/"));
        assert!(stops(&rt, "fold") && stops(&rt, "viewed") && stops(&rt, "reply"));
        rt.update(|_, tx| tx.focus_in("thread-t1", "reply", true));
        frames(&mut rt);
        assert!(focused(&rt).is_some_and(|path| path.contains("/notes/") && path.ends_with("/reply")), "{:?}", focused(&rt));
        let (item, all) = (rt.state.store.selected().cloned().unwrap(), files(&rt));
        rt.update(move |s, _| s.toggle_collapsed(&item.id, &all[0].id()));
        frames(&mut rt);
        assert!(diff(&rt).collapsed(0));
        assert!(focused(&rt).is_some_and(|path| path.contains("file-0") && path.ends_with("/fold")), "{:?}", focused(&rt));
        let rows = diff(&rt).visible_rows();
        for _ in 0..40 {
            rt.key(KeyEvent::from(Key::Tab));
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(diff(&rt).visible_rows(), rows);
        assert!(focused(&rt).is_some());
    }

    #[test]
    fn undo_and_a_bare_escape_are_left_to_the_window() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        rt.update(|s, tx| {
            let undo = KeyEvent { key: Key::Command('z'), mods: Mods { cmd: true, ..Default::default() } };
            assert!(!on_key(s, &undo, tx), "⌘Z is the window's: a snooze's Undo");
            assert!(!on_key(s, &KeyEvent::from(Key::Escape), tx), "with no lines picked, Escape is nothing of the kit's");
            assert!(!on_key(s, &KeyEvent::from(Key::Tab), tx));
        });
    }

    #[test]
    fn a_changed_picture_is_compared_under_its_file_header() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_image_diff);
        assert!(has_key(&rt, CARD));
        let inside = |start: &str| rt.elements().iter().any(|e| e.path.contains("/diff/") && starts(e.text.as_deref(), start));
        assert!(inside("Side by Side") && inside("Before") && inside("After"));
        let drawn =
            |start: &str| rt.elements().into_iter().find(|e| e.rect[3] > 0.0 && e.path.contains("/diff/") && starts(e.text.as_deref(), start)).map(|e| e.rect);
        let (control, caption) = (drawn("Side by Side").unwrap(), drawn("Before").unwrap());
        assert!(caption[1] > control[1] + 100.0, "{control:?} {caption:?}");
        assert_eq!(rt.state.diff_view.of(&id(&rt)).map(|st| st.files().len()), Some(5));
    }

    #[test]
    fn in_split_the_plus_of_each_side_comments_on_that_side() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_diff_split);
        let all = files(&rt);
        press_plus(&mut rt, "    cursor: Option<RowId>,", false);
        let old = all[0].lines.iter().position(|l| l.kind == LineKind::Removed && l.old_number == Some(15)).unwrap();
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(id(&rt), all[0].id(), old)));
        press_plus(&mut rt, "    cursor: Cursor,", true);
        let new = all[0].lines.iter().position(|l| l.kind == LineKind::Added && l.new_number == Some(15)).unwrap();
        assert_eq!(rt.state.line_comment, Some(DraftKey::Line(id(&rt), all[0].id(), new)));
        assert!(notes(&rt).contains(&(0, Side::New, 15, "c".into())));
    }

    #[test]
    fn several_lines_get_one_comment_while_the_experiment_is_on() {
        let _serial = crate::test_support::serial();
        // In Inline line 15 is an edited line, with line 15 of the old side in its row.
        for (scene, from, to) in [(crate::scene_changes as fn(&mut App), 24, 27), (crate::scene_diff_inline, 14, 16)] {
            let mut rt = window(scene);
            let (id, all) = (id(&rt), files(&rt));
            let range = LineRange { file: 0, start: LineRef::new(Side::New, from), end: LineRef::new(Side::New, to) };
            let last = all[0].lines.iter().position(|l| l.new_number == Some(to.into()) && l.kind == LineKind::Added).unwrap();
            let key = DraftKey::Line(id.clone(), all[0].id(), last);
            for on in [false, true] {
                let id = id.clone();
                rt.update(move |s, tx| {
                    prefs::update(|p| p.experimental_line_ranges = on);
                    comment(s, tx, &id, range)
                });
                frames(&mut rt);
                assert_eq!(rt.state.line_comment, Some(key.clone()));
                assert_eq!(rt.state.line_range.written.is_some(), on);
            }
            let written = rt.state.line_range.written(&key).expect("the lines are the comment's");
            assert_eq!((written.span.from, written.span.to), (from.into(), to.into()));
            let posted = ranges::posting(&rt.state, &key, &all[0]).expect("the range still stands").expect("a range");
            assert_eq!(posted.first.new_number, Some(from.into()));
            assert!(text_at(&rt, &format!("Lines {from}–{to}")).is_some());
        }
    }

    #[test]
    fn a_new_thread_is_one_annotation_more_and_the_diff_is_not_built_again() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        let id = id(&rt);
        let (built, before) = (diff(&rt).files_ptr(), notes(&rt).len());
        rt.update({
            let id = id.clone();
            move |s, _| {
                let mut threads = s.store.discussions.get(&id).and_then(Loadable::value).map(|t| t.as_ref().clone()).unwrap();
                let mut thread = threads[0].clone();
                thread.id = "t-new".into();
                for note in &mut thread.notes {
                    note.id += 9_000;
                    if let Some(position) = &mut note.position {
                        position.new_line = Some(20);
                    }
                }
                threads.push(thread);
                s.store.discussions.insert(id, Loadable::Loaded(Rc::new(threads)));
            }
        });
        frames(&mut rt);
        assert_eq!(notes(&rt).len(), before + 1);
        assert!(notes(&rt).iter().any(|(f, side, line, _)| (*f, *side, *line) == (0, Side::New, 20)));
        assert_eq!(diff(&rt).files_ptr(), built, "the kit's files are the ones it was built with");
    }

    #[test]
    fn j_and_k_go_by_file_and_the_arrows_move_the_cursor() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        let top = |rt: &Runtime<App>| rt.state.spies[&id(rt)].top;
        assert_eq!((diff(&rt).cursor(), top(&rt)), (None, Some(0)));
        letter(&mut rt, "j");
        assert_eq!(rt.state.spies[&id(&rt)].aimed, Some(1));
        assert!(diff(&rt).visible_rows().start > 20);
        assert_eq!(diff(&rt).cursor(), None, "j is not the kit's next hunk");
        letter(&mut rt, "k");
        assert_eq!((top(&rt), diff(&rt).visible_rows().start), (Some(0), 0));
        press(&mut rt, Key::Down);
        let at = diff(&rt).cursor().expect("a line has the cursor");
        assert_eq!(at.file, 0);
        rt.key(KeyEvent { key: Key::Down, mods: Mods { shift: true, ..Default::default() } });
        frames(&mut rt);
        let picked = diff(&rt).selection().expect("two lines are picked");
        assert_eq!(picked.start, at.at);
        assert_ne!(picked.end, at.at);
        press(&mut rt, Key::Escape);
        assert_eq!(diff(&rt).selection(), None);
    }

    #[test]
    fn v_folds_the_file_and_goes_on() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        let rows = diff(&rt).row_count();
        assert!(!diff(&rt).collapsed(0));
        letter(&mut rt, "v");
        assert!(diff(&rt).collapsed(0), "viewed, the file is folded");
        assert!(diff(&rt).row_count() < rows);
        let (item, all) = (rt.state.store.selected().cloned().unwrap(), files(&rt));
        assert_eq!(rt.state.store.viewed(&all[0], &item), crate::data::store::Viewed::Yes);
        rt.update(move |s, _| s.toggle_collapsed(&item.id, &all[0].id()));
        frames(&mut rt);
        assert!(!diff(&rt).collapsed(0));
        assert_eq!(diff(&rt).row_count(), rows);
    }

    pub fn press_key(rt: &mut Runtime<App>, within: &'static str, key: &'static str) {
        rt.update(move |_, tx| tx.focus_in(within, key, true));
        frames(rt);
        press(rt, Key::Enter);
    }

    #[test]
    fn a_comparisons_files_fold_and_open_apart_from_the_whole_diffs() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            crate::scene_comparison(s);
            let mut files = s.store.scoped_files.as_ref().and_then(Loadable::value).unwrap().as_ref().clone();
            files[1].generated_file = true;
            s.store.scoped_files = Some(Loadable::Loaded(Rc::new(files)));
        });
        let id = id(&rt);
        assert!(rt.state.store.scoped(&id));
        assert_eq!((0..3).map(|e| diff(&rt).collapsed(e)).collect::<Vec<_>>(), [false, true, false]);
        press_key(&mut rt, "file-0", "fold");
        assert!(diff(&rt).collapsed(0), "folded from its head");
        press_key(&mut rt, CARD, "show-diff");
        assert!(!diff(&rt).collapsed(1), "Show the diff shows it");
        press_key(&mut rt, "file-0", "fold");
        assert!(!diff(&rt).collapsed(0));

        for _ in 0..3 {
            letter(&mut rt, "v");
        }
        assert!((0..3).all(|e| diff(&rt).collapsed(e)), "each is viewed");
        rt.update(|s, _| s.store.scope = None);
        frames(&mut rt);
        assert!(!rt.state.store.scoped(&id) && diff(&rt).files().len() == 5);
        let open: Vec<bool> = (0..5).map(|e| !diff(&rt).collapsed(e)).collect();
        assert_eq!(open, [true; 5], "none of it folds the whole diff's files, which hold more to read");
    }

    #[test]
    fn a_fold_of_unchanged_lines_opens_from_the_file_the_store_has() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            crate::scene_diff_context(s);
            s.pending_jump = Some(super::super::Jump::File(Some(0)));
        });
        let rows = diff(&rt).row_count();
        assert!(!diff(&rt).can_expand(0), "the kit has only the patch");
        let hidden = diff(&rt).hidden(0, 0).expect("the lines over the first hunk are counted");
        assert!(hidden > 0);
        let show = rt
            .elements()
            .into_iter()
            .find(|e| e.role == "button" && e.label.as_deref().is_some_and(|l| l.starts_with("Show ") && l.contains("hidden line")))
            .expect("the fold's button")
            .rect;
        let (x, y) = (show[0] + show[2] / 2.0, show[1] + show[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(&mut rt);
        assert!(diff(&rt).can_expand(0));
        assert_eq!(diff(&rt).hidden(0, 0), Some(0));
        assert!(diff(&rt).row_count() >= rows + hidden as usize - 1, "the fold's lines are rows now");
        assert!(text_at(&rt, "//! The ledger export").is_some(), "the file's first line is drawn");
    }

    /// Files with an edit at line 200 and `under` unchanged lines after it.
    fn edited(s: &mut App, under: &[usize]) {
        crate::scene_changes(s);
        let id = s.store.selected_id.clone().unwrap();
        at_head(s, &id);
        let names: Vec<String> = (0..under.len()).map(|f| format!("src/part_{f}.rs")).collect();
        let mut files = crate::fixtures::filter_files(&names.iter().map(String::as_str).collect::<Vec<_>>());
        for (file, under) in files.iter_mut().zip(under) {
            let added: String = (0..50).map(|n| format!("+added {n}\n")).collect();
            let after: String = (0..*under).map(|n| format!(" after {n}\n")).collect();
            file.diff = format!("@@ -200,{} +200,{} @@\n before\n{added}{after}", 1 + under, 51 + under);
            file.lines = crate::data::diff::DiffLine::parse(&file.diff);
        }
        s.store.discussions.insert(id.clone(), Loadable::Loaded(Rc::new(Vec::new())));
        s.store.diffs.insert(id, Loadable::Loaded(Rc::new(files)));
    }

    fn tab(rt: &mut Runtime<App>, back: bool) -> String {
        rt.key(KeyEvent { key: Key::Tab, mods: Mods { shift: back, ..Default::default() } });
        frames(rt);
        focused(rt).expect("the keyboard is on something")
    }

    #[test]
    fn the_lines_under_a_files_last_change_open_from_the_keyboard_in_every_layout() {
        let _serial = crate::test_support::serial();
        for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
            let mut rt = window(|s| edited(s, &[3, 3]));
            rt.update(move |s, tx| {
                prefs::update(|p| p.diff_mode = mode);
                let text = format!("{}|src/part_0.rs", crate::fixtures::HEAD);
                s.store.file_texts.insert(text, Loadable::Loading);
                tx.focus_in("file-0", "viewed", true);
            });
            frames(&mut rt);
            assert!(!has_key(&rt, "more-0"), "it's further down than the screen");
            assert!(tab(&mut rt, false).ends_with("/more-0"), "{mode:?}");
            assert!(tab(&mut rt, false).ends_with("/file-1/fold"), "{mode:?}");
            assert!(tab(&mut rt, true).ends_with("/more-0"), "{mode:?}");
            let more = rt.elements().into_iter().find(|e| e.focused).unwrap();
            assert_eq!((more.role, more.accessible_name.as_deref()), ("button", Some("Show more: the lines under the last change")));
            let last = text_at(&rt, "after 2").unwrap();
            assert!(more.rect[1] >= last[1] + last[3] && more.rect[1] < last[1] + 2.0 * LINE, "{mode:?}: right under the last line");

            press(&mut rt, Key::Enter);
            assert!(diff(&rt).gap_pending(0, 1), "{mode:?}");
            let more = rt.elements().into_iter().find(|e| e.focused).unwrap();
            assert_eq!((more.key.as_deref(), more.accessible_name.as_deref()), (Some("more-0"), Some("Loading the file…")));

            let text: String = (1..=300).map(|n| format!("line {n}\n")).collect();
            rt.update(move |s, _| s.store.insert_file_text(crate::fixtures::HEAD, "src/part_0.rs", &text));
            frames(&mut rt);
            assert_eq!(diff(&rt).hidden(0, 1), Some(300 - 253 - kit::EXPAND_STEP), "{mode:?}");
            assert!(text_at(&rt, "line 254").is_some(), "{mode:?}: the line under the diff's last");
            assert!(!has_key(&rt, "more-0"), "the kit counts what is left");
            rt.update(|s, tx| {
                let id = s.store.selected_id.clone().unwrap();
                s.diff_view.shown.get_mut(&id).unwrap().diff.scroll_to_line(0, LineRef::new(Side::New, 273), tx);
            });
            frames(&mut rt);
            let counted = rt.elements().into_iter().find(|e| e.label.as_deref() == Some("27 unchanged lines")).expect("the kit's row").rect;
            assert_eq!(counted[3], more.rect[3], "one is as tall as the other");
            assert!(focused(&rt).unwrap().ends_with("/diff"), "{mode:?}: the keyboard stays in the diff");
        }
    }

    #[test]
    fn nothing_offers_more_lines_where_a_file_ends_or_its_text_cannot_be_read() {
        let _serial = crate::test_support::serial();
        let offers = |rt: &mut Runtime<App>, f: usize| {
            let id = id(rt);
            let e = rt.state.diff_view.shown[&id].entries.of(Entry::File(f)).unwrap();
            rt.update(move |s, tx| {
                let shown = s.diff_view.shown.get_mut(&id).unwrap();
                let last = LineRef::new(Side::New, 250 + f as u32);
                shown.diff.scroll_to_line(e, last, tx);
            });
            frames(rt);
            has_key(rt, &format!("more-{f}"))
        };
        let mut rt = window(|s| edited(s, &[0, 1, 2, 3, 4]));
        assert_eq!([0, 1, 2, 3, 4].map(|f| offers(&mut rt, f)), [false, false, false, true, true], "a diff has three lines under a change that has them");

        let text: String = (1..=253).map(|n| format!("line {n}\n")).collect();
        rt.update(move |s, _| s.store.insert_file_text(crate::fixtures::HEAD, "src/part_3.rs", &text));
        frames(&mut rt);
        assert!(!offers(&mut rt, 3), "the file is known to end there");

        let id = id(&rt);
        rt.update(move |s, _| {
            s.store.diff_refs.remove(&id);
        });
        frames(&mut rt);
        assert!(!offers(&mut rt, 4), "there's no commit to read it at");

        let mut rt = window(crate::scene_comparison);
        assert!(rt.state.store.scoped(&super::tests::id(&rt)));
        assert!((0..3).all(|f| !offers(&mut rt, f)), "a comparison has only its patch");
    }

    #[test]
    fn a_fold_opened_part_of_the_way_stays_as_it_is_when_the_diff_is_laid_out_again() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_diff_context);
        let (id, all) = (id(&rt), files(&rt));
        let made = |digest: i64| {
            let lines = |from: u32| format!("@@ -{from},3 +{from},3 @@\n line\n-old {from}\n+new {from}\n line\n");
            let (diff, mut file) = ([lines(200), lines(400)].concat(), all[0].clone());
            (file.lines, file.diff, file.digest) = (crate::data::diff::DiffLine::parse(&diff), diff, digest);
            Rc::new(vec![file])
        };
        let show = |rt: &mut Runtime<App>, digest: i64| {
            let (id, files) = (id.clone(), made(digest));
            rt.update(move |s, _| {
                s.store.diffs.insert(id, Loadable::Loaded(files));
            });
            frames(rt);
        };
        show(&mut rt, 1);
        rt.update({
            let id = id.clone();
            move |s, tx| {
                let head = s.store.diff_refs[&id].head_sha.clone();
                let path = changed_files(s, &id).unwrap()[0].new_path.clone();
                s.store.insert_file_text(&head, &path, &"line\n".repeat(600));
                let gaps = [(0, kit::Expand::Up), (1, kit::Expand::Up), (1, kit::Expand::Up), (1, kit::Expand::Down), (2, kit::Expand::Up)];
                reveal_context(s, tx, &id, 0, &gaps[..1]);
                sync(s, tx, &id);
                reveal_context(s, tx, &id, 0, &gaps[1..]);
            }
        });
        frames(&mut rt);
        let opened = |rt: &Runtime<App>| -> Vec<(u32, u32)> {
            let ends = [180..=199, 203..=222, 360..=399, 403..=422];
            ends.into_iter().map(|run| (run.clone().filter(|&n| diff(rt).row_of_line(0, Side::New, n).is_some()).count() as u32, *run.start())).collect()
        };
        let hidden = |rt: &Runtime<App>| (0..3).map(|gap| diff(rt).hidden(0, gap).unwrap()).collect::<Vec<_>>();
        let was = (opened(&rt), hidden(&rt));
        assert_eq!(was.0, [(20, 180), (20, 203), (40, 360), (20, 403)], "{was:?}");
        for mode in [DiffMode::Inline, DiffMode::Split, DiffMode::Unified] {
            rt.update(move |_, _| prefs::update(|p| p.diff_mode = mode));
            frames(&mut rt);
            assert_eq!((opened(&rt), hidden(&rt)), was, "{mode:?}");
        }
        let file = all[0].id();
        let fold = |rt: &mut Runtime<App>| {
            let (id, file) = (id.clone(), file.clone());
            rt.update(move |s, _| s.toggle_collapsed(&id, &file));
            frames(rt);
        };
        fold(&mut rt);
        show(&mut rt, 1);
        fold(&mut rt);
        assert_eq!((opened(&rt), hidden(&rt)), was, "a refresh that finds the same lines, the file folded meanwhile");
        show(&mut rt, 2);
        assert_eq!(opened(&rt).iter().map(|(n, _)| n).sum::<u32>(), 0, "the file has changed");
    }

    #[test]
    fn a_file_whose_text_cannot_be_had_folds_back_instead_of_waiting() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        let id = id(&rt);
        rt.update({
            let id = id.clone();
            move |s, _| {
                s.diff_view.diff_mut(&id).request_expand(0, 0, kit::Expand::All);
                fetch(s, &id, 0);
            }
        });
        assert!(diff(&rt).gap_pending(0, 0));
        frames(&mut rt);
        assert!(!diff(&rt).gap_pending(0, 0));
        assert!(rt.state.diff_view.shown[&id].asked.is_empty());
    }

    #[test]
    fn stepping_through_find_scrolls_the_diff() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        rt.update(|s, tx| {
            prefs::update(|p| p.experimental_find = true);
            find::open(s, tx);
        });
        frames(&mut rt);
        for c in "exportStatus".chars() {
            rt.key(KeyEvent::from(Key::Text(c.to_string())));
        }
        frames(&mut rt);
        let (id, all) = (id(&rt), files(&rt));
        let l = all[1].lines.iter().position(|l| l.text.contains("exportStatus")).expect("the fixture has the word");
        let at = patch::at(&all[1].lines[l]).unwrap();
        rt.update(|s, tx| {
            find::step(s, tx, true);
        });
        frames(&mut rt);
        let row = diff(&rt).row_of_line(1, at.side, at.line).expect("the line has a row");
        assert!(diff(&rt).visible_rows().contains(&row), "{row} in {:?}", diff(&rt).visible_rows());
        assert!(rt.state.find.is_some() && id == rt.state.store.selected_id.clone().unwrap());
    }

    #[test]
    fn split_draws_an_added_file_as_one_column_and_a_changed_one_as_two() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_diff_split);
        let all = files(&rt);
        let added = all.iter().position(|f| f.new_file).expect("the fixture adds a file");
        assert_eq!(diff(&rt).single_column(added), Some(Side::New));
        assert_eq!(diff(&rt).single_column(0), None);
    }

    #[test]
    #[ignore = "a measurement: run it on an optimized build"]
    fn opening_a_request_whose_files_are_all_viewed_lays_out_once() {
        let ms = |since: std::time::Instant| since.elapsed().as_secs_f64() * 1e3;
        for (count, lines) in [(40, 300), (1000, 20)] {
            let files = Rc::new(crate::fixtures::big_diff(count, lines));
            let entries = Rc::new(Entries((0..count).map(Entry::File).collect()));
            let mut shown = Shown::default();
            let mut timed = |folded: bool| {
                let started = std::time::Instant::now();
                shown.lay_out(&files, &entries, DiffMode::Unified, &vec![folded; count], true, &mut Tx::default(), "mr");
                (ms(started), shown.diff.row_count())
            };
            let (open, rows) = timed(false);
            let (folded, heads) = timed(true);
            assert_eq!(heads, count);
            let mut st = PreparedDiff::with_options(files.iter().map(|file| patch::file(file)).collect(), kit::DiffMode::Unified, true, None).into_state();
            let started = std::time::Instant::now();
            (0..count).for_each(|f| st.set_collapsed(f, true));
            eprintln!(
                "{count} files, {rows} rows: built open in {open:.2} ms, folded all at once in {folded:.2} ms, one after another in {:.2} ms",
                ms(started)
            );
        }
    }

    #[test]
    fn select_all_and_copy_takes_both_sides_code_without_numbers() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        let line = text_at(&rt, "pub struct ExportJob").expect("a line of code");
        let (x, y) = (line[0] + 2.0, line[1] + 8.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        for c in ['a', 'c'] {
            rt.key(KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ..Default::default() } });
            rt.frame(1.0 / 60.0);
        }
        let copied = clipboard.text().expect("copying wrote the clipboard").to_string();
        assert!(copied.contains("pub struct ExportJob {"), "{copied}");
        assert!(copied.contains("    cursor: Cursor,"), "the new side's line: {copied}");
        assert!(copied.contains("    cursor: Option<RowId>,"), "and the old side's: {copied}");
        assert!(!copied.lines().any(|l| l.trim().parse::<u32>().is_ok()), "no line numbers: {copied}");
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let at = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is on screen")).rect;
        let (x, y) = (at[0] + at[2] / 2.0, at[1] + at[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    fn reading_window(mode: DiffMode) -> Runtime<App> {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs { diff_mode: mode, ..prefs::Prefs::default() }));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            crate::scene_commits_reading(s);
            let id = s.store.selected_id.clone().unwrap();
            if let Some(Loadable::Loaded(set)) = s.store.commits.get_mut(&id) {
                Rc::make_mut(set).early = true;
            }
        });
        frames(&mut rt);
        rt
    }

    fn reading_scrolled(mode: DiffMode) -> Runtime<App> {
        let mut rt = reading_window(mode);
        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(1))));
        frames(&mut rt);
        rt.wheel_event(rune::WheelEvent::new(0.0, -1237.0).at(800.0, 500.0).precise(true));
        frames(&mut rt);
        rt
    }

    fn top_line(rt: &Runtime<App>) -> (String, Option<u32>, Option<u32>) {
        let id = id(rt);
        let shown = &rt.state.diff_view.shown[&id];
        let rows = shown.diff.visible_rows();
        let meta = (rows.start..rows.end).filter_map(|r| shown.diff.row_meta(r)).find(|m| m.kind == DiffRowKind::Line).expect("a line at the top");
        let f = shown.entries.file(meta.file).expect("the line is in a file");
        (shown.files[f].id(), meta.old_line, meta.new_line)
    }

    pub fn viewport_rect(rt: &Runtime<App>, id: &str) -> [f32; 4] {
        let key = scroll_key(id);
        rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("scroll") && e.path.contains(&key)).expect("the list's scroll viewport").rect
    }

    fn strip_height(rt: &Runtime<App>) -> f32 {
        rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("marks-wait")).map_or(0.0, |e| e.rect[3])
    }

    #[derive(Clone, Debug, PartialEq)]
    struct ViewPlace {
        rows: Vec<(String, Option<String>, Option<String>, [f32; 4])>,
        pinned: Vec<(Option<String>, Option<String>, [f32; 4])>,
        start: usize,
        end: usize,
        file: Option<usize>,
        sticky: Option<usize>,
        focus: Option<String>,
        spy: String,
    }

    fn reading_view(rt: &Runtime<App>) -> ViewPlace {
        let id = id(rt);
        let vp = viewport_rect(rt, &id);
        let top = vp[1];
        let bottom = vp[1] + vp[3];
        let visible = |r: &[f32; 4]| r[1] + r[3] > top + 0.5 && r[1] < bottom - 0.5;
        let mut rows: Vec<(String, Option<String>, Option<String>, [f32; 4])> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.path.contains(&scroll_key(&id)) && e.path.contains("/rows/") && visible(&e.rect))
            .map(|e| (e.path, e.key, e.text, [e.rect[0], e.rect[1] - top, e.rect[2], e.rect[3]]))
            .collect();
        rows.sort_by(|a, b| a.3[1].total_cmp(&b.3[1]).then(a.3[0].total_cmp(&b.3[0])).then(a.0.cmp(&b.0)));
        let mut pinned: Vec<(Option<String>, Option<String>, [f32; 4])> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && !e.path.contains("/rows/") && e.key.as_deref().is_some_and(|k| k.starts_with("file-") || k.starts_with("commit-file-")))
            .map(|e| (e.key, e.text, [e.rect[0], e.rect[1] - top, e.rect[2], e.rect[3]]))
            .collect();
        pinned.sort_by(|a, b| a.2[1].total_cmp(&b.2[1]).then(a.2[0].total_cmp(&b.2[0])));
        let d = diff(rt);
        let spy = &rt.state.spies[&id];
        ViewPlace {
            rows,
            pinned,
            start: d.visible_rows().start,
            end: d.visible_rows().end,
            file: Some(d.visible_file()),
            sticky: d.sticky_file(),
            focus: focused(rt),
            spy: format!("{:?}", spy),
        }
    }

    fn assert_last_landing_kept_the_view(before: &ViewPlace, after: &ViewPlace, top_before: f32, top_after: f32, strip: f32, mode: &str) {
        assert!(strip > 0.0, "{mode}: the strip was measured before the last landing");
        assert_eq!(top_before - top_after, strip, "{mode}: the viewport top moved by the strip's height alone");
        assert_eq!(after.start, before.start, "{mode}: visible_rows().start");
        assert!(after.end >= before.end, "{mode}: visible_rows().end may only grow");
        assert_eq!(after.file, before.file, "{mode}: visible file");
        assert_eq!(after.sticky, before.sticky, "{mode}: sticky file");
        assert_eq!(after.pinned, before.pinned, "{mode}: pinned header");
        assert_eq!(after.focus, before.focus, "{mode}: focus");
        assert_eq!(after.spy, before.spy, "{mode}: spy");
        assert!(after.rows.len() >= before.rows.len(), "{mode}: visible rows may only gain rows below");
        assert_eq!(&after.rows[..before.rows.len()], &before.rows[..], "{mode}: same visible rows, keys, text and y from the viewport top");
    }

    #[test]
    fn marking_a_commit_viewed_as_files_land_keeps_the_reader_place() {
        let _serial = crate::test_support::serial();
        let mut rt = reading_scrolled(DiffMode::Unified);
        let id = id(&rt);
        let item = rt.state.store.selected().cloned().unwrap();
        let set = rt.state.store.commits[&id].value().unwrap().clone();
        let first = set.commits[0].sha.clone();
        let before_line = top_line(&rt);
        let before_spy = (rt.state.spies[&id].commit, rt.state.spies[&id].top);
        rt.update(move |s, _| {
            crate::land_commits_reading(s, 3);
            s.store.set_commit_mark(&item, &first, Some(crate::data::models::CommitMark::Viewed));
        });
        frames(&mut rt);
        let set = rt.state.store.commits[&id].value().unwrap().clone();
        assert!(set.commits.iter().all(|c| !matches!(c.files_read, crate::data::models::FilesRead::Waiting)));
        assert_eq!(top_line(&rt), before_line, "the same line stays at the top");
        assert_eq!((rt.state.spies[&id].commit, rt.state.spies[&id].top), before_spy, "and the reader is still on the same file");
    }

    fn reading_place(rt: &Runtime<App>) -> (Vec<(String, Option<String>, [f32; 4])>, f64, Option<String>, (Option<usize>, Option<usize>, Option<usize>)) {
        let id = id(rt);
        let mut rows: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| {
                let Some((_, row)) = e.path.split_once("/rows/") else { return false };
                !row.contains('/') && e.key.as_deref().is_some_and(|k| k.starts_with("df"))
            })
            .map(|e| (e.path, e.key, e.rect))
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        let offset = rt.scroll_offset_f64(&scroll_key(&id)).unwrap_or_default().1;
        let focus = focused(rt);
        let spy = &rt.state.spies[&id];
        (rows, offset, focus, (spy.commit, spy.top, spy.file.as_ref().map(|p| p.what)))
    }

    #[test]
    fn commits_landing_below_what_is_read_leave_every_visible_row_the_same() {
        let _serial = crate::test_support::serial();
        for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
            let mut rt = reading_scrolled(mode);
            rt.update(|_, tx| tx.focus(CARD, true));
            frames(&mut rt);
            let id = id(&rt);
            let before = reading_place(&rt);
            assert!(before.1 > 0.0, "{mode:?}: scrolled into the second commit");
            let spy = &rt.state.spies[&id];
            assert_eq!(spy.commit, Some(1), "{mode:?}: reading the second commit");
            assert!(spy.top.is_some_and(|f| rt.state.store.commits[&id].value().unwrap().owner[f] == 1), "{mode:?}: its files are at the top");
            rt.update(|s, _| crate::land_commits_reading(s, 1));
            frames(&mut rt);
            assert_eq!(reading_place(&rt), before, "{mode:?}: nothing moved when the first landing did not finish the list");
            let before_last = reading_view(&rt);
            let strip = strip_height(&rt);
            let top = viewport_rect(&rt, &id)[1];
            rt.update(|s, _| crate::land_commits_reading(s, 2));
            frames(&mut rt);
            let after_last = reading_view(&rt);
            assert_eq!(strip_height(&rt), 0.0, "{mode:?}: the last landing took the strip away");
            assert_last_landing_kept_the_view(&before_last, &after_last, top, viewport_rect(&rt, &id)[1], strip, &format!("{mode:?}"));
        }
    }

    #[test]
    fn landing_files_below_commits_that_share_a_path_keeps_the_marks_on_the_right_commit() {
        let _serial = crate::test_support::serial();
        let mut rt = reading_window(DiffMode::Unified);
        rt.update(|s, _| crate::land_commits_reading(s, 2));
        frames(&mut rt);
        let id = id(&rt);
        let set = rt.state.store.commits[&id].value().unwrap().clone();
        let f = set.spans[3].start;
        assert_eq!(set.owner[f], 3);
        assert_eq!(set.files[f].id(), "src/export/job.rs→src/export/job.rs");
        rt.update(move |s, tx| super::super::go(s, tx, super::super::Jump::Hunk(f, 0)));
        frames(&mut rt);
        assert_eq!(hunks::aimed(&rt.state, &id), Some((f, 0)), "the hunk mark is on commit 3's copy");
        rt.update(|s, _| crate::land_commits_reading(s, 1));
        frames(&mut rt);
        let set = rt.state.store.commits[&id].value().unwrap().clone();
        assert_eq!(set.owner[f], 3, "the shared path stays on commit 3's copy");
        assert_eq!(set.files[f].id(), "src/export/job.rs→src/export/job.rs");
    }

    fn pinned_headers(rt: &Runtime<App>) -> Vec<[f32; 4]> {
        let mut at: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.path.contains("/rows/") && e.key.as_deref().is_some_and(|k| k.starts_with("file-") || k.starts_with("commit-file-")))
            .map(|e| e.rect)
            .collect();
        at.sort_by(|a, b| a[1].total_cmp(&b[1]));
        at
    }

    #[test]
    fn visible_rows_and_the_pinned_header_survive_files_landing_in_every_layout() {
        let _serial = crate::test_support::serial();
        for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
            let mut rt = reading_scrolled(mode);
            let place = |rt: &Runtime<App>| {
                let d = diff(rt);
                (d.visible_rows(), d.visible_file(), d.sticky_file(), pinned_headers(rt))
            };
            let before = place(&rt);
            assert!(!before.0.is_empty(), "{mode:?}: visible rows are reported");
            assert!(before.2.is_some() && !before.3.is_empty(), "{mode:?}: a file header is pinned");
            rt.update(|s, _| crate::land_commits_reading(s, 1));
            rt.frame(1.0 / 60.0);
            assert_eq!(place(&rt), before, "{mode:?}: the first frame after the first landing");
            frames(&mut rt);
            assert_eq!(place(&rt), before, "{mode:?}: after the first landing");
            let id = id(&rt);
            let before_last = reading_view(&rt);
            let strip = strip_height(&rt);
            let top = viewport_rect(&rt, &id)[1];
            land(&mut rt, 2);
            let after_last = reading_view(&rt);
            assert_eq!(strip_height(&rt), 0.0, "{mode:?}: the last landing took the strip away");
            assert_last_landing_kept_the_view(&before_last, &after_last, top, viewport_rect(&rt, &id)[1], strip, &format!("{mode:?}"));
        }
    }

    #[test]
    fn a_waiting_commit_says_it_is_loading_and_ignores_marks_steps_and_presses() {
        let _serial = crate::test_support::serial();
        let mut rt = reading_window(DiffMode::Unified);
        let id = id(&rt);
        let item = rt.state.store.selected().cloned().unwrap();
        let set = rt.state.store.commits[&id].value().unwrap().clone();
        assert_eq!((set.read(), set.stands()), (2, 3));
        let entry = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("commit-entry-2")).expect("the waiting entry");
        let label = format!("{}, {}, loading", set.commits[2].short(), set.commits[2].title);
        assert_eq!(entry.label.as_deref(), Some(label.as_str()));

        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
        frames(&mut rt);
        assert!(!rt.elements().iter().any(|e| e.path.contains("commit-2") && e.key.as_deref() == Some("viewed")), "no Viewed box on a waiting section");
        assert!(!rt.elements().iter().any(|e| e.path.contains("commit-entry-2") && e.key.as_deref() == Some("skip")), "no Skip button on a waiting entry");
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("commit-2")), "its section is drawn");

        rt.update(|s, tx| {
            assert!(super::super::step(s, tx, 1));
        });
        frames(&mut rt);
        assert_eq!(rt.state.spies[&id].commit_aimed.or(rt.state.spies[&id].commit), Some(2), "] stops at the waiting commit");
        rt.update(|s, tx| {
            assert!(super::super::step(s, tx, 1));
        });
        frames(&mut rt);
        assert_eq!(rt.state.spies[&id].commit_aimed.or(rt.state.spies[&id].commit), Some(2), "] stays there");

        rt.update(|s, tx| {
            assert!(super::super::toggle_viewed(s, tx));
        });
        frames(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some(commits::STILL_LOADING));
        assert_eq!(rt.state.store.commit_mark(&item, &set.commits[2].sha), None);
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("0 of 5 commits reviewed")), "the count does not include it");

        let offset = rt.scroll_offset_f64(&scroll_key(&id)).unwrap_or_default().1;
        let aim = rt.state.spies[&id].commit_aimed.or(rt.state.spies[&id].commit);
        click(&mut rt, "commit-entry-3");
        assert_eq!(rt.state.store.toast.as_deref(), Some(commits::STILL_LOADING));
        assert_eq!(rt.state.spies[&id].commit_aimed.or(rt.state.spies[&id].commit), aim, "pressing a later entry does not jump");
        assert_eq!(rt.scroll_offset_f64(&scroll_key(&id)).unwrap_or_default().1, offset);
        assert_eq!(rt.state.store.commit_mark(&item, &set.commits[3].sha), None);
    }

    #[test]
    fn saved_marks_on_waiting_commits_stay_frozen_until_files_arrive() {
        use crate::data::models::CommitMark;
        let _serial = crate::test_support::serial();
        let mut rt = reading_window(DiffMode::Unified);
        let id = id(&rt);
        let item = rt.state.store.selected().cloned().unwrap();
        let set = rt.state.store.commits[&id].value().unwrap().clone();
        let (skipped, viewed) = (set.commits[2].sha.clone(), set.commits[3].sha.clone());
        rt.update({
            let (id, item, skipped, viewed) = (id.clone(), item.clone(), skipped.clone(), viewed.clone());
            move |s, _| {
                let held = s.store.commits.remove(&id).expect("the partial set");
                assert!(s.store.set_commit_mark(&item, &skipped, Some(CommitMark::Skipped)));
                assert!(s.store.set_commit_mark(&item, &viewed, Some(CommitMark::Viewed)));
                s.store.commits.insert(id, held);
            }
        });
        frames(&mut rt);
        assert_eq!(rt.state.store.commit_mark(&item, &skipped), Some(CommitMark::Skipped));
        assert_eq!(rt.state.store.commit_mark(&item, &viewed), Some(CommitMark::Viewed));
        assert!(text_at(&rt, "2 of 5 commits reviewed · 1 skipped").is_some());
        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
        frames(&mut rt);
        rt.update(|s, tx| assert!(super::super::toggle_viewed(s, tx)));
        frames(&mut rt);
        assert_eq!(rt.state.store.commit_mark(&item, &skipped), Some(CommitMark::Skipped), "a waiting commit cannot turn Skipped into Viewed");
        assert_eq!(rt.state.store.toast.as_deref(), Some(commits::STILL_LOADING));
        assert!(text_at(&rt, "2 of 5 commits reviewed · 1 skipped").is_some());
        assert!(rt.elements().iter().any(|e| e.path.contains("commit-2") && e.text.as_deref() == Some("Skipped")), "the saved label stays");
        let hidden = |prefix: &str| !rt.elements().iter().any(|e| e.path.contains(prefix) && matches!(e.key.as_deref(), Some("viewed" | "skip")));
        for c in 2..5 {
            assert!(hidden(&format!("commit-{c}")), "no controls on waiting section {c}");
            assert!(hidden(&format!("commit-entry-{c}")), "no controls on waiting entry {c}");
        }
        rt.update(|s, _| crate::land_commits_reading(s, 3));
        frames(&mut rt);
        assert_eq!(rt.state.store.commit_mark(&item, &skipped), Some(CommitMark::Skipped));
        assert_eq!(rt.state.store.commit_mark(&item, &viewed), Some(CommitMark::Viewed));
        assert!(rt.elements().iter().any(|e| e.path.contains("commit-2") && e.key.as_deref() == Some("viewed")));
        assert!(rt.elements().iter().any(|e| e.path.contains("commit-entry-2") && e.key.as_deref() == Some("skip")));
        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
        frames(&mut rt);
        rt.update(|s, tx| assert!(super::super::toggle_viewed(s, tx)));
        frames(&mut rt);
        assert_eq!(rt.state.store.commit_mark(&item, &skipped), Some(CommitMark::Viewed), "after arrival the mark is editable");
    }

    #[test]
    fn while_every_commit_is_waiting_the_list_and_the_first_section_are_drawn() {
        let _serial = crate::test_support::serial();
        let rt = window(|s| {
            crate::scene_commits_reading(s);
            let id = s.store.selected_id.clone().unwrap();
            let mut commits = crate::fixtures::commits();
            for commit in &mut commits {
                commit.set_files(Vec::new());
                commit.files_read = crate::data::models::FilesRead::Waiting;
            }
            s.store.commits.insert(id, Loadable::Loaded(Rc::new(CommitSet::new(commits))));
        });
        for c in 0..5 {
            assert!(has_key(&rt, &format!("commit-entry-{c}")), "the whole list is drawn: {c}");
        }
        assert!(has_key(&rt, "commit-0"), "the first section is drawn");
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Loading this commit’s files…")));
        assert!(text_at(&rt, "0 of 5 commits reviewed").is_some());
        assert!(!rt.elements().iter().any(|e| e.path.contains("commit-0") && e.key.as_deref() == Some("viewed")));
    }

    fn focus_card(rt: &mut Runtime<App>) {
        rt.update(|_, tx| tx.focus(CARD, true));
        frames(rt);
    }

    fn key_down(rt: &mut Runtime<App>, shift: bool) {
        rt.key(KeyEvent { key: Key::Down, mods: Mods { shift, ..Mods::default() } });
        frames(rt);
    }

    fn land(rt: &mut Runtime<App>, n: usize) {
        rt.update(|s, _| crate::land_commits_reading(s, n));
        frames(rt);
    }

    fn commits_reading(mode: DiffMode, first_folded: bool) -> Runtime<App> {
        let mut rt = reading_window(mode);
        focus_card(&mut rt);
        if first_folded {
            let id = id(&rt);
            let item = rt.state.store.selected().cloned().unwrap();
            let sha = rt.state.store.commits[&id].value().unwrap().commits[0].sha.clone();
            let mark_sha = sha.clone();
            rt.update(move |s, _| {
                let held = s.store.commits.remove(&id).expect("the partial set");
                assert!(s.store.set_commit_mark(&item, &mark_sha, Some(crate::data::models::CommitMark::Viewed)));
                s.store.commits.insert(id, held);
            });
            frames(&mut rt);
            let item = rt.state.store.selected().cloned().unwrap();
            assert_eq!(rt.state.store.commit_mark(&item, &sha), Some(crate::data::models::CommitMark::Viewed));
        }
        rt
    }

    fn down_three_lines(rt: &mut Runtime<App>) {
        key_down(rt, false);
        for _ in 0..3 {
            key_down(rt, true);
        }
    }

    fn landings_keep_cursor_selection_and_copy(mode: DiffMode, first_folded: bool) {
        let mut rt = commits_reading(mode, first_folded);
        let id = id(&rt);
        key_down(&mut rt, false);
        let cursor = diff(&rt).cursor().expect("a line has the cursor");
        let shown = &rt.state.diff_view.shown[&id];
        let f = shown.entries.file(cursor.file).expect("the cursor is on a file's line");
        let set = rt.state.store.commits[&id].value().unwrap();
        assert!(set.owner[f] < set.read(), "{mode:?}: the cursor is in a loaded commit");
        if first_folded {
            assert_eq!(set.owner[f], 1, "{mode:?}: the cursor is in commit 1");
        }
        for _ in 0..3 {
            key_down(&mut rt, true);
        }
        let cursor = diff(&rt).cursor().expect("a line has the cursor");
        let selection = diff(&rt).selection().expect("four lines are picked");
        let text = diff(&rt).selected_text().expect("the picked lines have text");
        let copied = copy_over(&mut rt);
        assert_eq!(copied, text, "{mode:?}: Cmd+C copies the picked lines");
        land(&mut rt, 1);
        assert_eq!(diff(&rt).cursor(), Some(cursor), "{mode:?}: the cursor survives the first landing");
        assert_eq!(diff(&rt).selection(), Some(selection), "{mode:?}: the selection survives the first landing");
        assert_eq!(diff(&rt).selected_text(), Some(text.clone()), "{mode:?}: the selected text survives the first landing");
        assert_eq!(copy_over(&mut rt), copied, "{mode:?}: Cmd+C copies the same after the first landing");
        land(&mut rt, 2);
        assert_eq!(diff(&rt).cursor(), Some(cursor), "{mode:?}: the cursor survives the rest");
        assert_eq!(diff(&rt).selection(), Some(selection), "{mode:?}: the selection survives the rest");
        assert_eq!(diff(&rt).selected_text(), Some(text.clone()), "{mode:?}: the selected text survives the rest");
        assert_eq!(copy_over(&mut rt), copied, "{mode:?}: Cmd+C copies the same after the rest");

        let mut control = commits_reading(mode, first_folded);
        down_three_lines(&mut control);
        key_down(&mut control, false);
        key_down(&mut rt, false);
        assert_eq!(diff(&rt).cursor(), diff(&control).cursor(), "{mode:?}: Down reaches the next line it would without a landing");

        let mut extended = commits_reading(mode, first_folded);
        down_three_lines(&mut extended);
        let start = diff(&extended).selection().unwrap().start;
        land(&mut extended, 3);
        key_down(&mut extended, true);
        let selection = diff(&extended).selection().expect("Shift+Down extends the restored selection");
        assert_eq!(selection.start, start, "{mode:?}: Shift+Down extends from the same start");
        let mut control = commits_reading(mode, first_folded);
        down_three_lines(&mut control);
        key_down(&mut control, true);
        assert_eq!(Some(selection), diff(&control).selection(), "{mode:?}: Shift+Down extends as without a landing");
    }

    #[test]
    fn a_cursor_and_line_selection_in_a_loaded_commit_survive_files_landing_in_every_layout() {
        let _serial = crate::test_support::serial();
        for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
            landings_keep_cursor_selection_and_copy(mode, false);
        }
    }

    #[test]
    fn a_cursor_and_line_selection_in_commit_1_survive_files_landing_with_commit_0_viewed() {
        let _serial = crate::test_support::serial();
        for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
            landings_keep_cursor_selection_and_copy(mode, true);
        }
    }

    fn line_rect(rt: &Runtime<App>, wanted: &str) -> [f32; 4] {
        let says = |text: &str| text.replace('\u{200b}', "") == wanted;
        let room = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(CARD)).expect("the diff").rect;
        let inside = |rect: &[f32; 4]| rect[1] > room[1] + 40.0 && rect[1] + rect[3] < room[1] + room[3];
        let mut at: Vec<[f32; 4]> = rt.elements().into_iter().filter(|e| e.text.as_deref().is_some_and(says) && inside(&e.rect)).map(|e| e.rect).collect();
        at.sort_by(|a, b| a[0].total_cmp(&b[0]));
        *at.last().expect("the line is on screen")
    }

    fn number(rt: &Runtime<App>, wanted: &str) -> (f32, f32) {
        let rect = line_rect(rt, wanted);
        (rect[0] - 24.0, rect[1] + rect[3] / 2.0)
    }

    fn drag(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) {
        rt.pointer_move(from.0, from.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(from.0, from.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(to.0, to.1);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(to.0, to.1);
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
    }

    const SERDE: &str = "serde = { version = \"1\", features = [\"derive\"] }";
    const TRACING: &str = "tracing = \"0.1\"";

    #[test]
    fn a_line_number_drag_survives_files_landing_in_every_layout() {
        let _serial = crate::test_support::serial();
        for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
            let mut rt = reading_window(mode);
            let (from, to) = (number(&rt, SERDE), number(&rt, TRACING));
            drag(&mut rt, from, to);
            let selection = diff(&rt).selection().expect("the drag picked a range");
            assert_ne!(selection.start, selection.end, "{mode:?}: a range of lines");
            assert!(rt.state.line_comment.is_none(), "{mode:?}: Commits mode opens no comment box");
            assert!(rt.state.line_range.written.is_none(), "{mode:?}: no range comment is written");
            let text = diff(&rt).selected_text().expect("the range has text");
            let copied = copy_over(&mut rt);
            assert_eq!(copied, text, "{mode:?}: Cmd+C copies the range");
            land(&mut rt, 1);
            assert_eq!(diff(&rt).selection(), Some(selection), "{mode:?}: the range survives the first landing");
            assert_eq!(diff(&rt).selected_text(), Some(text.clone()), "{mode:?}: the range text survives the first landing");
            assert_eq!(copy_over(&mut rt), copied, "{mode:?}: Cmd+C copies the range after the first landing");
            land(&mut rt, 2);
            assert_eq!(diff(&rt).selection(), Some(selection), "{mode:?}: the range survives the rest");
            assert_eq!(diff(&rt).selected_text(), Some(text), "{mode:?}: the range text survives the rest");
            assert_eq!(copy_over(&mut rt), copied, "{mode:?}: Cmd+C copies the range after the rest");
        }
    }

    #[test]
    fn a_line_number_drag_held_while_files_land_keeps_the_range_so_far() {
        let _serial = crate::test_support::serial();
        for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
            let mut rt = reading_window(mode);
            let (from, to) = (number(&rt, SERDE), number(&rt, TRACING));
            rt.pointer_move(from.0, from.1);
            rt.frame(1.0 / 60.0);
            rt.pointer_down(from.0, from.1);
            rt.frame(1.0 / 60.0);
            rt.pointer_move(to.0, to.1);
            rt.frame(1.0 / 60.0);
            let held = diff(&rt).selection().expect("dragging picked a range");
            assert_ne!(held.start, held.end, "{mode:?}: a range before landing");
            let text = diff(&rt).selected_text().expect("the range has text");
            rt.update(|s, _| crate::land_commits_reading(s, 1));
            rt.frame(1.0 / 60.0);
            let first = diff(&rt).selection();
            frames(&mut rt);
            let landed = diff(&rt).selection();
            let beyond = number(&rt, "axum = \"0.7\"");
            rt.pointer_move(beyond.0, beyond.1);
            frames(&mut rt);
            let moved = diff(&rt).selection();
            rt.pointer_up(beyond.0, beyond.1);
            frames(&mut rt);
            let released = diff(&rt).selection();
            assert_eq!((first, landed), (Some(held), Some(held)), "{mode:?}: the range so far stays through the landing");
            assert_eq!(moved, Some(held), "{mode:?}: further moves do not extend it");
            assert_eq!(released, Some(held), "{mode:?}: releasing keeps it");
            assert!(rt.state.line_comment.is_none(), "{mode:?}: no comment box opens");
            assert!(rt.state.line_range.written.is_none(), "{mode:?}: no range comment is written");
            assert_eq!(copy_over(&mut rt), text, "{mode:?}: it still copies the same text");
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Place {
        top: String,
        top_y: f32,
        visible: Vec<String>,
    }

    fn direct_rows(rt: &Runtime<App>, id: &str) -> Vec<(String, [f32; 4])> {
        let vp = viewport_rect(rt, id);
        let (top, bottom) = (vp[1], vp[1] + vp[3]);
        let mut rows: Vec<(String, [f32; 4])> = rt
            .elements()
            .into_iter()
            .filter(|e| {
                if e.exiting || !e.path.contains("/rows/") {
                    return false;
                }
                let Some((_, row)) = e.path.split_once("/rows/") else { return false };
                !row.contains('/') && e.key.as_deref().is_some_and(|k| k.starts_with("df")) && e.rect[1] + e.rect[3] > top + 0.5 && e.rect[1] < bottom - 0.5
            })
            .map(|e| (e.key.unwrap_or_default(), [e.rect[0], e.rect[1], e.rect[2], e.rect[3]]))
            .collect();
        rows.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]).then(a.1[0].total_cmp(&b.1[0])).then(a.0.cmp(&b.0)));
        rows
    }

    fn place_of(rt: &Runtime<App>, id: &str) -> Place {
        let top = viewport_rect(rt, id)[1];
        let rows = direct_rows(rt, id);
        let (first, _) = rows.first().expect("a row at the top");
        Place { top: first.clone(), top_y: rows[0].1[1] - top, visible: rows.into_iter().map(|(k, _)| k).collect() }
    }

    fn place_control(rt: &mut Runtime<App>, id: &str, place: &Place) {
        for _ in 0..8 {
            let current = place_of(rt, id);
            if current == *place {
                return;
            }
            if current.top == place.top {
                let offset = rt.scroll_offset_f64(&scroll_key(id)).unwrap_or_default().1;
                let delta = f64::from(current.top_y - place.top_y);
                rt.update(|_, tx| tx.scroll_to_instant_f64(scroll_key(id), 0.0, offset + delta));
            } else {
                rt.update(|_, tx| tx.scroll_key_to(format!("{}/rows/{}", scroll_key(id), place.top), place.top_y));
            }
            frames(rt);
        }
        panic!("control cannot reach place {place:?}; it sits at {:?}", place_of(rt, id));
    }

    fn control_marks(mode: DiffMode, place: &Place) -> Vec<usize> {
        let (mut rt, id) = stream_reading(mode);
        stream_send(&mut rt, &id, stream_full());
        focus_card(&mut rt);
        place_control(&mut rt, &id, place);
        rt.key(v_event());
        frames(&mut rt);
        v_marks(&rt)
    }

    fn last_landing_run(
        mode: DiffMode,
        setup: &dyn Fn(&mut Runtime<App>),
        timing: &str,
        key: Option<Key>,
        change_view: Option<DiffMode>,
        press_v: bool,
    ) -> (Vec<usize>, Place) {
        let (mut rt, id) = stream_reading(mode);
        stream_send(&mut rt, &id, stream_list());
        stream_send(&mut rt, &id, stream_files(0..2));
        focus_card(&mut rt);
        setup(&mut rt);
        frames(&mut rt);
        let msg = stream_msg(&rt, &id, stream_files(2..5));
        let send = |rt: &mut Runtime<App>| {
            rt.update(|s, _| {
                if let Some(to) = change_view {
                    prefs::update(|p| p.diff_mode = to);
                }
                s.store.bg.send(msg);
            });
        };
        match timing {
            "landing" => {
                send(&mut rt);
                if let Some(k) = key.clone() {
                    rt.key(KeyEvent::from(k));
                }
                if press_v {
                    rt.key(v_event());
                }
                frames(&mut rt);
            }
            "next" => {
                send(&mut rt);
                rt.frame(1.0 / 60.0);
                if let Some(k) = key.clone() {
                    rt.key(KeyEvent::from(k));
                }
                if press_v {
                    rt.key(v_event());
                }
                frames(&mut rt);
            }
            _ => {
                send(&mut rt);
                frames(&mut rt);
                if let Some(k) = key.clone() {
                    rt.key(KeyEvent::from(k));
                }
                if press_v {
                    rt.key(v_event());
                }
                frames(&mut rt);
            }
        }
        let place = place_of(&rt, &id);
        (v_marks(&rt), place)
    }

    fn last_landing_v(mode: DiffMode, setup: &dyn Fn(&mut Runtime<App>), timing: &str, key: Option<Key>) -> (Vec<usize>, Place) {
        let (_, place) = last_landing_run(mode, setup, timing, key.clone(), None, false);
        let (marks, _) = last_landing_run(mode, setup, timing, key, None, true);
        (marks, place)
    }

    #[test]
    fn the_last_landing_marks_the_commit_main_would_in_one_window() {
        let _serial = crate::test_support::serial();
        for mode in VIEWS {
            for timing in ["landing", "next", "later"] {
                let (marks, place) = last_landing_v(mode, &|_| {}, timing, None);
                let expected = control_marks(mode, &place);
                assert!(!expected.is_empty(), "{mode:?} {timing}: the control has a commit to mark");
                if timing == "landing" {
                    assert!(marks.is_empty() || marks == expected, "{mode:?} {timing}: refused or the control's mark, not {marks:?} (control {expected:?})");
                } else {
                    assert_eq!(marks, expected, "{mode:?} {timing}: marks match the full-set control");
                }
            }
            for (name, setup) in [
                (
                    "bottom edge",
                    Box::new(|rt: &mut Runtime<App>| {
                        nudge(rt, -100000.0);
                        frames(rt);
                        nudge(rt, 10.0);
                    }) as Box<dyn Fn(&mut Runtime<App>)>,
                ),
                (
                    "jump to waiting commit",
                    Box::new(|rt: &mut Runtime<App>| {
                        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
                        frames(rt);
                        nudge(rt, 10.0);
                    }),
                ),
            ] {
                for timing in ["landing", "next", "later"] {
                    let (marks, place) = last_landing_v(mode, &*setup, timing, None);
                    let expected = control_marks(mode, &place);
                    if timing == "landing" {
                        assert!(marks.is_empty() || marks == expected, "{mode:?} {name} {timing}: refused or control, not {marks:?} (control {expected:?})");
                    } else {
                        assert_eq!(marks, expected, "{mode:?} {name} {timing}: matches control");
                    }
                }
            }
        }
    }

    #[test]
    fn a_landing_with_down_or_pagedown_refuses_while_loading_and_matches_main_at_the_last() {
        let _serial = crate::test_support::serial();
        for mode in VIEWS {
            for key in [Key::Down, Key::PageDown] {
                // Middle landing: the request is still partial, so v is refused.
                let (mut rt, id) = stream_reading(mode);
                stream_send(&mut rt, &id, stream_list());
                stream_send(&mut rt, &id, stream_files(0..2));
                focus_card(&mut rt);
                let middle = stream_msg(&rt, &id, stream_files(2..3));
                rt.update(|s, _| s.store.bg.send(middle));
                rt.key(KeyEvent::from(key.clone()));
                rt.key(v_event());
                frames(&mut rt);
                assert!(v_marks(&rt).is_empty(), "{mode:?} {key:?}: a middle landing refuses v");
                // Last landing: Down/PageDown in the landing frame, then v, must refuse or match the control.
                let setup = |rt: &mut Runtime<App>| {
                    rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
                    frames(rt);
                    nudge(rt, 10.0);
                };
                let (marks, place) = last_landing_v(mode, &setup, "landing", Some(key.clone()));
                let expected = control_marks(mode, &place);
                assert!(marks.is_empty() || marks == expected, "{mode:?} {key:?}: refused or the control's mark, not {marks:?} (control {expected:?})");
                let (marks, place) = last_landing_v(mode, &setup, "next", Some(key.clone()));
                let expected = control_marks(mode, &place);
                assert_eq!(marks, expected, "{mode:?} {key:?}: next matches the control");
                let (marks, place) = last_landing_v(mode, &setup, "later", Some(key));
                let expected = control_marks(mode, &place);
                assert_eq!(marks, expected, "{mode:?}: later matches the control");
            }
        }
    }

    #[test]
    fn a_landing_in_the_same_frame_as_a_change_of_view_then_v_matches_the_control() {
        let _serial = crate::test_support::serial();
        for (from, to) in [(DiffMode::Unified, DiffMode::Split), (DiffMode::Split, DiffMode::Inline), (DiffMode::Inline, DiffMode::Unified)] {
            let setup = |rt: &mut Runtime<App>| {
                rt.update(|s, tx| {
                    let id = s.store.selected_id.clone().expect("a request");
                    let set = s.store.commits.get(&id).and_then(Loadable::value).cloned().expect("the partial set");
                    let f = set.spans[0].start;
                    super::super::go(s, tx, super::super::Jump::Commit(Some(1)));
                    let turn = s.review_history.user_turn(&id);
                    s.spies.entry(id.clone()).or_default().hunks.restore(Some((f, 0)), turn);
                });
                frames(rt);
                let id = id(rt);
                let p = place_of(rt, &id);
                let top_commit = commit_for_row_key(&rt.state, &id, &p.top);
                let aim = hunks::aimed(&rt.state, &id).and_then(|(f, _)| {
                    let set = rt.state.store.commits.get(&id)?.value()?;
                    set.owner.get(f).copied()
                });
                assert_ne!(top_commit, aim, "setup puts the top on another commit than the hunk mark");
            };
            for timing in ["next", "later"] {
                let (_, place) = last_landing_run(from, &setup, timing, None, Some(to), false);
                let (marks, _) = last_landing_run(from, &setup, timing, None, Some(to), true);
                let expected = control_marks(to, &place);
                assert!(!expected.is_empty(), "{from:?}->{to:?} {timing}: the control has a commit to mark");
                assert_eq!(marks, expected, "{from:?}->{to:?} {timing}: marks match the full-set control");
            }
        }
    }

    #[test]
    fn commits_while_loading_switch_flipped_halfway_keeps_the_strip_guard_and_last_landing() {
        let _serial = crate::test_support::serial();
        for (start, flip) in [(false, true), (true, false)] {
            // Before the last landing: the strip stays and marks are refused after the switch flips.
            let (mut rt, id) = stream_reading(DiffMode::Unified);
            prefs::update(|p| p.experimental_commits_while_loading = start);
            stream_send(&mut rt, &id, stream_list());
            stream_send(&mut rt, &id, stream_files(0..2));
            focus_card(&mut rt);
            prefs::update(|p| p.experimental_commits_while_loading = flip);
            frames(&mut rt);
            assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("marks-wait")), "{start}->{flip}: the strip stays until the last landing");
            letter(&mut rt, "v");
            frames(&mut rt);
            assert!(v_marks(&rt).is_empty(), "{start}->{flip}: marks are refused until the last landing");
            assert_eq!(rt.state.store.toast.as_deref(), Some(commits::MARKS_WAIT));
            for timing in ["landing", "next", "later"] {
                let setup = move |_rt: &mut Runtime<App>| {
                    prefs::update(|p| p.experimental_commits_while_loading = flip);
                };
                let (marks, place) = last_landing_v(DiffMode::Unified, &setup, timing, None);
                let expected = control_marks(DiffMode::Unified, &place);
                if timing == "landing" {
                    assert!(marks.is_empty() || marks == expected, "{start}->{flip} {timing}: refused or control, not {marks:?} (control {expected:?})");
                } else {
                    assert_eq!(marks, expected, "{start}->{flip} {timing}: matches control");
                }
            }
        }
    }

    fn realistic_reading(mode: DiffMode, r: &crate::test_support::commits::Realistic) -> (Runtime<App>, String) {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs { diff_mode: mode, commits_mode: true, ..prefs::Prefs::default() }));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        let item = r.item.clone();
        rt.update(move |s, _| {
            crate::scene_changes(s);
            s.store.bg.inert = true;
            s.store.offline = false;
            s.store.accounts.entry(item.forge).or_default().open.push(item.clone());
            s.store.selected_id = Some(item.id.clone());
            s.detail_tabs.insert(item.id.clone(), Tab::Changes);
            s.store.load_commits_if_needed(&item, &[]);
        });
        frames(&mut rt);
        (rt, r.item.id.clone())
    }

    fn realistic_last_run(r: &crate::test_support::commits::Realistic, press_v: bool) -> (Vec<usize>, Place) {
        let (mut rt, id) = realistic_reading(DiffMode::Unified, r);
        let full = r.full_commits();
        let waiting = {
            let mut c = r.commits.clone();
            for x in &mut c {
                x.set_files(Vec::new());
                x.files_read = crate::data::models::FilesRead::Waiting;
            }
            c
        };
        stream_send(&mut rt, &id, crate::data::forge::CommitsRead::List(waiting, r.cut));
        stream_send(&mut rt, &id, crate::data::forge::CommitsRead::Files(full[..199].to_vec()));
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("marks-wait")), "{}: strip while loading", r.label);
        focus_card(&mut rt);
        letter(&mut rt, "v");
        frames(&mut rt);
        assert!(v_marks(&rt).is_empty(), "{}: marks wait while loading", r.label);
        assert_eq!(rt.state.store.toast.as_deref(), Some(commits::MARKS_WAIT));
        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(199))));
        frames(&mut rt);
        nudge(&mut rt, 10.0);
        frames(&mut rt);
        let last = full[199].clone();
        assert!(last.files.is_empty(), "{}: the last commit has no files", r.label);
        let msg = stream_msg(&rt, &id, crate::data::forge::CommitsRead::Files(vec![last]));
        rt.update(|s, _| s.store.bg.send(msg));
        frames(&mut rt);
        assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("marks-wait")), "{}: strip goes after the empty last landing", r.label);
        let set = rt.state.store.commits[&id].value().expect("loaded");
        assert!(!set.loading(), "{}: the empty last landing opens the guard", r.label);
        let place = place_of(&rt, &id);
        if !press_v {
            let item = rt.state.store.selected().unwrap().clone();
            let sha = full[199].sha.clone();
            rt.update(move |s, _| assert!(s.store.set_commit_mark(&item, &sha, Some(crate::data::models::CommitMark::Viewed))));
            return (Vec::new(), place);
        }
        letter(&mut rt, "v");
        frames(&mut rt);
        (v_marks(&rt), place)
    }

    fn realistic_control(r: &crate::test_support::commits::Realistic, place: &Place) -> Vec<usize> {
        let (mut rt, id) = realistic_reading(DiffMode::Unified, r);
        stream_send(&mut rt, &id, crate::data::forge::CommitsRead::List(r.full_commits(), r.cut));
        focus_card(&mut rt);
        place_control(&mut rt, &id, place);
        letter(&mut rt, "v");
        frames(&mut rt);
        v_marks(&rt)
    }

    #[test]
    fn realistic_commits_hold_marks_release_after_an_empty_last_landing_and_v_matches_control() {
        let _serial = crate::test_support::serial();
        for r in crate::test_support::commits::ui() {
            let (_, place) = realistic_last_run(&r, false);
            let (marks, _) = realistic_last_run(&r, true);
            let expected = realistic_control(&r, &place);
            assert!(!expected.is_empty(), "{}: the control has a commit to mark", r.label);
            assert_eq!(marks, expected, "{}: v after the empty last landing marks what the control marks", r.label);
        }
    }

    fn click_key(rt: &mut Runtime<App>, key: &str, within: &str) {
        let el = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key) && e.path.contains(within) && !e.exiting)
            .unwrap_or_else(|| panic!("{key} in {within} is on screen"));
        let (x, y) = (el.rect[0] + el.rect[2] / 2.0, el.rect[1] + el.rect[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    fn row_keys(rt: &Runtime<App>) -> Vec<String> {
        let mut keys: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|e| {
                let key = e.key.clone()?;
                e.path.contains("/rows/").then_some(key)
            })
            .collect();
        keys.sort();
        keys
    }

    #[test]
    fn commits_while_loading_off_shows_nothing_until_the_full_list_like_main() {
        let _serial = crate::test_support::serial();
        for mode in VIEWS {
            let (mut rt, id) = stream_reading(mode);
            assert!(matches!(rt.state.store.commits[&id], Loadable::Loading), "{mode:?}: Loading before the full list");
            assert!(
                !rt.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("commit-entry-"))),
                "{mode:?}: nothing is drawn while Loading"
            );
            stream_send(&mut rt, &id, stream_full());
            assert!(rt.state.store.commits[&id].value().is_some(), "{mode:?}: the full list inserts the whole set");
            let entries = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("commit-entry-"))).count();
            assert_eq!(entries, 5, "{mode:?}: everything appears at once");

            let (mut control, cid) = stream_reading(mode);
            rt.update(|s, _| {
                let set = crate::data::models::CommitSet {
                    cut: Some(crate::data::models::Cut::Oldest),
                    ..crate::data::models::CommitSet::new(crate::fixtures::commits())
                };
                s.store.commits.insert(id.clone(), Loadable::Loaded(std::rc::Rc::new(set)));
            });
            control.update(|s, _| {
                let set = crate::data::models::CommitSet {
                    cut: Some(crate::data::models::Cut::Oldest),
                    ..crate::data::models::CommitSet::new(crate::fixtures::commits())
                };
                s.store.commits.insert(cid.clone(), Loadable::Loaded(std::rc::Rc::new(set)));
            });
            frames(&mut rt);
            frames(&mut control);
            for r in [&mut rt, &mut control] {
                focus_card(r);
                r.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
                frames(r);
                nudge(r, 120.0);
                frames(r);
                letter(r, "v");
                frames(r);
            }
            assert_eq!(v_marks(&rt), v_marks(&control), "{mode:?}: same marks as main's one insert");
            assert_eq!(place_of(&rt, &id), place_of(&control, &cid), "{mode:?}: same offset and top row as main's one insert");
            assert_eq!(row_keys(&rt), row_keys(&control), "{mode:?}: same rows as main's one insert");
        }
    }

    #[test]
    fn commits_while_loading_on_refuses_every_way_until_the_last_landing_and_shows_the_strip() {
        let _serial = crate::test_support::serial();
        let (mut rt, id) = stream_reading(DiffMode::Unified);
        stream_send(&mut rt, &id, stream_list());
        stream_send(&mut rt, &id, stream_files(0..2));
        focus_card(&mut rt);
        let strip = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("marks-wait")).expect("the marks-wait strip is drawn");
        assert_eq!(strip.role, "status");
        assert_eq!(strip.label.as_deref(), Some("Marks wait until all commits have loaded."));
        let item = rt.state.store.selected().expect("a selected request").clone();
        assert!(v_marks(&rt).is_empty(), "no marks start on");

        letter(&mut rt, "v");
        frames(&mut rt);
        assert!(v_marks(&rt).is_empty(), "v is refused before the last landing");
        assert_eq!(rt.state.store.toast.as_deref(), Some(commits::MARKS_WAIT));
        click_key(&mut rt, "viewed", "commit-0/");
        assert!(v_marks(&rt).is_empty(), "the Viewed box is refused");
        assert_eq!(rt.state.store.toast.as_deref(), Some(commits::MARKS_WAIT));
        click_key(&mut rt, "skip", "commit-entry-0");
        assert!(v_marks(&rt).is_empty(), "the Skip button is refused");
        rt.update(|s, tx| assert!(super::super::toggle_viewed(s, tx)));
        frames(&mut rt);
        assert!(v_marks(&rt).is_empty(), "the toggle-viewed command (menu and palette) is refused");
        let file = rt.state.store.commits[&id].value().unwrap().files[0].clone();
        rt.update(|s, _| {
            s.store.set_viewed(true, &file, &item);
        });
        frames(&mut rt);
        assert!(v_marks(&rt).is_empty(), "viewing a file in Commits mode never writes a commit mark");

        stream_send(&mut rt, &id, stream_files(2..5));
        frames(&mut rt);
        assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("marks-wait")), "the strip goes once everything is read");
        focus_card(&mut rt);
        letter(&mut rt, "v");
        frames(&mut rt);
        assert!(!v_marks(&rt).is_empty(), "v works after the last landing");
        let before = v_marks(&rt);
        rt.update(|s, _| {
            let item = s.store.selected().unwrap().clone();
            let set = s.store.commits[&id].value().unwrap().clone();
            for c in &set.commits {
                s.store.set_commit_mark(&item, &c.sha, None);
            }
        });
        frames(&mut rt);
        assert!(v_marks(&rt).is_empty());
        click_key(&mut rt, "viewed", "commit-0/");
        assert!(!v_marks(&rt).is_empty(), "the Viewed box works after the last landing (was {before:?})");
    }

    pub(crate) fn commit_at_hand_in(s: &App, id: &str) -> Option<usize> {
        commits::here(s, id)
    }

    pub(crate) fn commit_for_row_key(s: &App, id: &str, key: &str) -> Option<usize> {
        let e: usize = key.strip_prefix("df")?.split(['.', '#']).next()?.parse().ok()?;
        let shown = s.diff_view.shown.get(id)?;
        let set = s.store.commits.get(id)?.value()?;
        match shown.entries.at(e)? {
            Entry::Section(c) => Some(c),
            Entry::File(f) => set.owner.get(f).copied(),
        }
    }

    fn commit_at_hand(rt: &Runtime<App>) -> Option<usize> {
        commit_at_hand_in(&rt.state, &id(rt))
    }

    const VIEWS: [DiffMode; 3] = [DiffMode::Unified, DiffMode::Split, DiffMode::Inline];

    fn at_the_end(mode: DiffMode, dy: f32) -> Runtime<App> {
        let mut rt = reading_window(mode);
        focus_card(&mut rt);
        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
        frames(&mut rt);
        nudge(&mut rt, dy);
        frames(&mut rt);
        rt
    }

    fn marked_by_v(rt: &mut Runtime<App>) -> Vec<usize> {
        letter(rt, "v");
        let item = rt.state.store.selected().cloned().unwrap();
        let set = rt.state.store.commits[&item.id].value().unwrap().clone();
        (0..set.commits.len()).filter(|&c| rt.state.store.commit_mark(&item, &set.commits[c].sha).is_some()).collect()
    }

    fn nudge(rt: &mut Runtime<App>, dy: f32) {
        rt.wheel_event(rune::WheelEvent::new(0.0, dy).at(800.0, 500.0).precise(true));
    }

    fn stream_reading(mode: DiffMode) -> (Runtime<App>, String) {
        crate::HEADLESS.store(true, Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs { diff_mode: mode, commits_mode: true, ..prefs::Prefs::default() }));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            crate::scene_changes(s);
            s.store.bg.inert = true;
            s.store.offline = false;
            let item = s.store.selected().expect("a selected request").clone();
            s.detail_tabs.insert(item.id.clone(), Tab::Changes);
            s.store.load_commits_if_needed(&item, &[]);
        });
        frames(&mut rt);
        let id = id(&rt);
        (rt, id)
    }

    fn stream_list() -> crate::data::forge::CommitsRead {
        use crate::data::models::{Cut, FilesRead};
        let mut commits = crate::fixtures::commits();
        for commit in &mut commits {
            commit.set_files(Vec::new());
            commit.files_read = FilesRead::Waiting;
        }
        crate::data::forge::CommitsRead::List(commits, Some(Cut::Oldest))
    }

    fn stream_files(range: std::ops::Range<usize>) -> crate::data::forge::CommitsRead {
        crate::data::forge::CommitsRead::Files(crate::fixtures::commits()[range].to_vec())
    }

    fn stream_full() -> crate::data::forge::CommitsRead {
        use crate::data::models::Cut;
        crate::data::forge::CommitsRead::List(crate::fixtures::commits(), Some(Cut::Oldest))
    }

    fn stream_msg(rt: &Runtime<App>, id: &str, read: crate::data::forge::CommitsRead) -> crate::data::store::Msg {
        let request = rt.state.store.commits_request(id).expect("the commits request");
        crate::data::store::Msg::Commits { id: id.to_string(), request, read }
    }

    fn stream_send(rt: &mut Runtime<App>, id: &str, read: crate::data::forge::CommitsRead) {
        let msg = stream_msg(rt, id, read);
        rt.update(|s, _| s.store.bg.send(msg));
        frames(rt);
    }

    fn v_event() -> KeyEvent {
        KeyEvent { key: Key::Text("v".into()), mods: Mods::default() }
    }

    fn v_marks(rt: &Runtime<App>) -> Vec<usize> {
        let item = rt.state.store.selected().expect("a selected request");
        let id = id(rt);
        let Some(set) = rt.state.store.commits.get(&id).and_then(Loadable::value) else { return Vec::new() };
        (0..set.commits.len()).filter(|&c| rt.state.store.commit_mark(&item, &set.commits[c].sha).is_some()).collect()
    }

    #[test]
    fn with_nothing_landing_the_commit_at_hand_is_the_one_at_the_top() {
        let _serial = crate::test_support::serial();
        for mode in VIEWS {
            let mut rt = reading_window(mode);
            focus_card(&mut rt);
            rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(1))));
            frames(&mut rt);
            assert_eq!(commit_at_hand(&rt), Some(1), "{mode:?}");
            nudge(&mut rt, 30.0);
            frames(&mut rt);
            assert_eq!(commit_at_hand(&rt), Some(0), "{mode:?}: scrolling up lets the jump go");
            rt.set_viewport((1240.0, 880.0), 1.0);
            frames(&mut rt);
            assert_eq!(commit_at_hand(&rt), Some(0), "{mode:?}: and a resize changes nothing");
        }
    }

    #[test]
    fn files_landing_while_another_tab_shows_change_nothing_on_the_way_back() {
        let _serial = crate::test_support::serial();
        for mode in VIEWS {
            for hidden in [Tab::Overview, Tab::Conversation] {
                let run = |landing: bool| {
                    let mut rt = at_the_end(mode, 10.0);
                    rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Tab(hidden)));
                    frames(&mut rt);
                    if landing {
                        land(&mut rt, 1);
                    }
                    rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Tab(Tab::Changes)));
                    frames(&mut rt);
                    let back = diff(&rt).visible_rows().start;
                    nudge(&mut rt, 300.0);
                    frames(&mut rt);
                    (back, diff(&rt).visible_rows().start)
                };
                assert_eq!(run(true), run(false), "{mode:?} {hidden:?}");
            }
        }
    }

    #[test]
    fn files_landing_during_a_jump_leave_it_where_it_was_going() {
        let _serial = crate::test_support::serial();
        type Go = fn() -> super::super::Jump;
        let jumps: [Go; 3] = [|| super::super::Jump::Commit(Some(1)), || super::super::Jump::Commit(None), || super::super::Jump::Hunk(1, 0)];
        for mode in VIEWS {
            for (j, jump) in jumps.iter().enumerate() {
                let run = |landing: Option<usize>| {
                    let mut rt = reading_window(mode);
                    focus_card(&mut rt);
                    nudge(&mut rt, -300.0);
                    frames(&mut rt);
                    if landing == Some(0) {
                        rt.update(|s, _| crate::land_commits_reading(s, 1));
                    }
                    rt.update(|s, tx| super::super::go(s, tx, jump()));
                    for frame in 1..30 {
                        if landing == Some(frame) {
                            rt.update(|s, _| crate::land_commits_reading(s, 1));
                        }
                        rt.frame(1.0 / 60.0);
                    }
                    frames(&mut rt);
                    (diff(&rt).visible_rows().start, marked_by_v(&mut rt))
                };
                let still = run(None);
                for frame in [0, 1, 2, 4, 8] {
                    assert_eq!(run(Some(frame)), still, "{mode:?} jump {j}, landing at frame {frame}");
                }
            }
        }
    }

    #[test]
    fn the_card_is_a_stop_whose_arrows_move_the_cursor_and_return_comments() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_changes);
        rt.update(|_, tx| tx.focus(CARD, true));
        press(&mut rt, Key::Down);
        let at = diff(&rt).cursor().expect("a line has the cursor").at;
        press(&mut rt, Key::Down);
        assert_ne!(diff(&rt).cursor().map(|c| c.at), Some(at));
        press(&mut rt, Key::End);
        assert_eq!(diff(&rt).cursor().map(|c| c.file), Some(files(&rt).len() - 1));
        press(&mut rt, Key::Home);
        press(&mut rt, Key::Enter);
        assert!(rt.state.line_comment.is_some());
        assert!(focused(&rt).is_some_and(|path| path.contains("/a.c/")), "{:?}", focused(&rt));
    }

    #[test]
    fn a_single_changed_file_is_what_the_page_shows() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_diff_context);
        let id = id(&rt);
        let base = (*files(&rt)).clone();
        let refs = rt.state.store.diff_refs.get(&id).cloned();
        let land = |rt: &mut Runtime<App>, files: Vec<FileDiff>| {
            let (id, refs) = (id.clone(), refs.clone());
            rt.update(move |s, _| s.store.land_diffs(&id, Ok((files, refs))));
            frames(rt);
        };
        let check = |rt: &Runtime<App>, landed: &[FileDiff], label: &str| {
            let stored = rt.state.store.diffs.get(&id).and_then(Loadable::value).expect("the store holds the list");
            let shown = &rt.state.diff_view.shown[&id].files;
            assert!(Rc::ptr_eq(shown, stored), "{label}: the view holds the store's Rc");
            assert_eq!(shown.as_slice(), landed, "{label}: the view holds what landed");
        };
        land(&mut rt, base.clone());
        check(&rt, &base, "base");
        for (label, file) in crate::data::store::diff_refresh::changes(&base[0]) {
            let mut landed = base.clone();
            landed[0] = file;
            land(&mut rt, base.clone());
            let held = rt.state.store.diffs.get(&id).and_then(Loadable::value).expect("the store holds the list").clone();
            land(&mut rt, landed.clone());
            if label == "missing" {
                let stored = rt.state.store.diffs.get(&id).and_then(Loadable::value).expect("the store holds the list");
                assert!(Rc::ptr_eq(&held, stored), "{label}: the held Rc stays");
                check(&rt, &base, label);
            } else {
                check(&rt, &landed, label);
            }
        }
        let mut removed = base.clone();
        removed.pop();
        land(&mut rt, base.clone());
        land(&mut rt, removed.clone());
        check(&rt, &removed, "removed");

        let mut added = base.clone();
        added.push(crate::fixtures::filter_files(&["packages/aaa_new.rs"]).pop().expect("a new file"));
        land(&mut rt, base.clone());
        land(&mut rt, added.clone());
        check(&rt, &added, "added");

        let j = (1..base.len()).find(|&j| base[j] != base[0]).expect("two different files");
        let mut swapped = base.clone();
        swapped.swap(0, j);
        land(&mut rt, base.clone());
        land(&mut rt, swapped.clone());
        check(&rt, &swapped, "swapped");

        let old_line = "+    cursor: Cursor,\n";
        assert!(base[0].diff.contains(old_line), "the wide file has the line to edit");
        let mut edited = base.clone();
        edited[0].diff = edited[0].diff.replace(old_line, "+    cursor: Edited,\n");
        edited[0] = edited[0].clone().prepared();
        land(&mut rt, base.clone());
        land(&mut rt, edited.clone());
        check(&rt, &edited, "a real edit");
        assert!(
            rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.replace('\u{200b}', "").contains("cursor: Edited,"))),
            "the edited text is drawn"
        );
    }

    #[test]
    fn a_refresh_with_the_same_files_leaves_the_reader_where_they_were() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_diff_context);
        let id = id(&rt);
        let all = files(&rt);
        let refs = rt.state.store.diff_refs.get(&id).cloned();
        let fold_f = all.len() - 1;
        let fold_key = rt.state.fold_key(&id, &all[fold_f].id());
        rt.update(move |s, _| {
            s.collapsed.insert(fold_key);
        });
        frames(&mut rt);
        for _ in 0..4 {
            rt.wheel(800.0, 600.0, -120.0);
            frames(&mut rt);
        }
        assert!(diff(&rt).visible_rows().start > 0);
        let e_fold = rt.state.diff_view.shown[&id].entries.of(Entry::File(fold_f)).expect("the folded file's place");
        assert!(diff(&rt).collapsed(e_fold));
        assert!(diff(&rt).can_expand(0), "the first file has its text");
        let hidden = |rt: &Runtime<App>| (0..=diff(rt).files()[0].hunks.len()).map(|g| diff(rt).hidden(0, g)).collect::<Vec<_>>();
        let expanded = hidden(&rt);
        assert!(expanded[1].is_some_and(|h| h < 66), "the context over the second hunk is open: {expanded:?}");

        let draft_line = all[0].lines.iter().position(|l| l.kind == LineKind::Added && l.new_number.is_some()).expect("an added line");
        let key = DraftKey::Line(id.clone(), all[0].id(), draft_line);
        rt.update({
            let key = key.clone();
            move |s, _| {
                s.line_comment = Some(key.clone());
                s.draft_mut(&key).text = "keep me".into();
            }
        });
        frames(&mut rt);
        rt.update(|s, tx| {
            prefs::update(|p| p.experimental_find = true);
            find::open(s, tx);
            s.find.as_mut().expect("find is open").query = rune::TextEdit::new("cursor");
        });
        frames(&mut rt);
        let find_before = find_status(&rt);
        assert!(find_before.as_deref().is_some_and(|s| s.contains(" of ")), "{find_before:?}");

        let offset = rt.scroll_offset_f64(&scroll_key(&id)).expect("the scroll offset");
        let rows = diff(&rt).visible_rows();
        let folded = diff(&rt).collapsed(e_fold);
        let composer = diff(&rt).annotations().iter().find(|a| a.id == "c").map(|a| (a.file, a.at)).expect("the draft's line has an annotation");

        let threads_before = rt.state.store.discussions[&id].value().unwrap().as_ref().clone();
        let thread_f = if all.len() > 2 { 1 } else { (0..all.len()).find(|&f| f != fold_f).expect("a file to thread") };
        let thread_line = all[thread_f].lines.iter().rposition(|l| l.kind == LineKind::Added && l.new_number.is_some()).expect("an added line");
        let thread_number = all[thread_f].lines[thread_line].new_number.unwrap();
        let mut new_thread = threads_before[0].clone();
        new_thread.id = "t-new".into();
        for (i, note) in new_thread.notes.iter_mut().enumerate() {
            note.id = 90_000 + i as i64;
            if !note.system {
                note.position = Some(crate::data::models::Position {
                    new_path: Some(all[thread_f].new_path.clone()),
                    old_path: Some(all[thread_f].old_path.clone()),
                    new_line: Some(thread_number),
                    old_line: None,
                    head_sha: None,
                    line_range: None,
                });
            }
        }
        let mut with_thread = threads_before.clone();
        with_thread.push(new_thread.clone());
        let e_thread = rt.state.diff_view.shown[&id].entries.of(Entry::File(thread_f)).expect("the thread's file");
        let has_new_thread = |rt: &Runtime<App>| {
            diff(rt)
                .annotations()
                .iter()
                .any(|a| a.id == format!("t{}", new_thread.id) && a.file == e_thread && a.at.side == Side::New && a.at.line == thread_number as u32)
        };

        let assert_same = |rt: &Runtime<App>| {
            assert_eq!(rt.scroll_offset_f64(&scroll_key(&id)).expect("the scroll offset"), offset, "scroll offset");
            assert_eq!(diff(rt).visible_rows(), rows, "visible rows");
            assert_eq!(diff(rt).collapsed(e_fold), folded, "the fold");
            assert_eq!(hidden(rt), expanded, "the expanded context");
            assert_eq!(rt.state.line_comment.as_ref(), Some(&key), "the draft's line");
            assert_eq!(diff(rt).annotations().iter().find(|a| a.id == "c").map(|a| (a.file, a.at)), Some(composer), "the composer's line");
            assert_eq!(find_status(rt), find_before, "the find count");
            assert!(has_new_thread(rt), "the new thread is on its line");
        };
        let top_path = |rt: &Runtime<App>| -> String {
            let d = diff(rt);
            let meta = d.row_meta(d.visible_rows().start).expect("a row at the top");
            d.files()[meta.file].path().to_string()
        };
        let send_landing = |rt: &mut Runtime<App>, files: Vec<FileDiff>, threads: Option<Vec<crate::data::models::Discussion>>| {
            let (id, refs) = (id.clone(), refs.clone());
            rt.update(move |s, _| {
                if let Some(threads) = threads {
                    s.store.discussions.insert(id.clone(), Loadable::Loaded(Rc::new(threads)));
                }
                s.store.land_diffs(&id, Ok((files, refs)));
            });
            frames(rt);
        };

        send_landing(&mut rt, (*all).clone(), Some(with_thread.clone()));
        assert_same(&rt);
        send_landing(&mut rt, (*all).clone(), None);
        assert_same(&rt);

        let top_before = top_path(&rt);
        let mut changed = (*all).clone();
        changed.insert(0, crate::fixtures::filter_files(&["packages/aaa_new.rs"]).pop().expect("a new file"));
        send_landing(&mut rt, changed, None);
        assert_eq!(diff(&rt).files().len(), all.len() + 1);
        assert_eq!(top_path(&rt), top_before, "the file at the top stays at the top");
    }

    #[test]
    fn commits_while_loading_refuses_setting_changing_and_clearing_marks_for_arrived_and_waiting_commits() {
        use crate::data::models::CommitMark;
        let _serial = crate::test_support::serial();
        let (mut rt, id) = stream_reading(DiffMode::Unified);
        stream_send(&mut rt, &id, stream_list());
        stream_send(&mut rt, &id, stream_files(0..3));
        focus_card(&mut rt);
        let item = rt.state.store.selected().cloned().expect("a selected request");
        let set = rt.state.store.commits[&id].value().expect("the partial set").clone();
        assert_eq!((set.read(), set.commits.len()), (3, 5), "three arrived, two waiting");
        let shas: Vec<String> = set.commits.iter().map(|c| c.sha.clone()).collect();
        let seed = |rt: &mut Runtime<App>| {
            let (id, item, shas) = (id.clone(), item.clone(), shas.clone());
            rt.update(move |s, _| {
                let held = s.store.commits.remove(&id).expect("the partial set");
                for (c, mark) in [(1, CommitMark::Viewed), (2, CommitMark::Skipped), (3, CommitMark::Skipped), (4, CommitMark::Viewed)] {
                    assert!(s.store.set_commit_mark(&item, &shas[c], Some(mark)));
                }
                s.store.commits.insert(id, held);
            });
        };
        seed(&mut rt);
        frames(&mut rt);
        let expected = rt.state.store.commit_marks.clone();
        let expected_saved = serde_json::to_string(&prefs::read(|p| p.commit_marks.clone())).expect("serialize saved marks");
        let check = |rt: &Runtime<App>, stage: &str| {
            assert_eq!(rt.state.store.commit_marks, expected, "{stage}: store marks stay the same");
            assert_eq!(serde_json::to_string(&prefs::read(|p| p.commit_marks.clone())).unwrap(), expected_saved, "{stage}: prefs marks stay the same");
            let json = prefs::read(|p| serde_json::to_string(p).expect("serialize prefs"));
            let back: prefs::Prefs = serde_json::from_str(&json).expect("read prefs back");
            assert_eq!(back.commit_marks, expected, "{stage}: prefs written and read back");
        };
        check(&rt, "seed");

        let direct = |rt: &mut Runtime<App>, c: usize, mark: Option<CommitMark>, stage: &str| {
            let (item, sha) = (item.clone(), shas[c].clone());
            rt.update(move |s, _| assert!(!s.store.set_commit_mark(&item, &sha, mark), "{stage}: set_commit_mark is refused while loading"));
            check(rt, stage);
        };
        for (c, mark, stage) in [
            (0, Some(CommitMark::Viewed), "set Viewed on arrived unmarked commit"),
            (0, Some(CommitMark::Skipped), "set Skipped on arrived unmarked commit"),
            (1, Some(CommitMark::Skipped), "change arrived Viewed to Skipped"),
            (1, None, "clear arrived Viewed"),
            (2, Some(CommitMark::Viewed), "change arrived Skipped to Viewed"),
            (2, None, "clear arrived Skipped"),
            (3, Some(CommitMark::Viewed), "change waiting Skipped to Viewed"),
            (3, None, "clear waiting Skipped"),
            (4, Some(CommitMark::Skipped), "change waiting Viewed to Skipped"),
            (4, None, "clear waiting Viewed"),
        ] {
            direct(&mut rt, c, mark, stage);
        }

        // v at the screen top: setting from none, clearing Viewed, changing Skipped, and a waiting commit.
        letter(&mut rt, "v");
        frames(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some(commits::MARKS_WAIT));
        check(&rt, "v setting Viewed on arrived commit 0");
        for (c, stage) in [(1, "v clearing Viewed on arrived commit 1"), (2, "v changing Skipped to Viewed on arrived commit 2")] {
            rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(c))));
            frames(&mut rt);
            letter(&mut rt, "v");
            frames(&mut rt);
            assert_eq!(rt.state.store.toast.as_deref(), Some(commits::MARKS_WAIT), "{stage}: toast");
            check(&rt, stage);
        }
        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(3))));
        frames(&mut rt);
        letter(&mut rt, "v");
        frames(&mut rt);
        assert_eq!(rt.state.store.toast.as_deref(), Some(commits::STILL_LOADING), "v on a waiting commit");
        check(&rt, "v on waiting commit 3");

        // The Viewed box and Skip button on arrived commits: setting, changing and clearing.
        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(0))));
        frames(&mut rt);
        click_key(&mut rt, "viewed", "commit-0/");
        check(&rt, "Viewed box setting Viewed on arrived commit 0");
        click_key(&mut rt, "skip", "commit-entry-0");
        check(&rt, "Skip button setting Skipped on arrived commit 0");
        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(1))));
        frames(&mut rt);
        click_key(&mut rt, "viewed", "commit-1/");
        check(&rt, "Viewed box clearing Viewed on arrived commit 1");
        click_key(&mut rt, "skip", "commit-entry-1");
        check(&rt, "Skip button changing Viewed to Skipped on arrived commit 1");
        rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
        frames(&mut rt);
        click_key(&mut rt, "viewed", "commit-2/");
        check(&rt, "Viewed box changing Skipped to Viewed on arrived commit 2");
        click_key(&mut rt, "skip", "commit-entry-2");
        check(&rt, "Skip button clearing Skipped on arrived commit 2");
        assert!(!rt.elements().iter().any(|e| e.path.contains("commit-3") && matches!(e.key.as_deref(), Some("viewed" | "skip"))));
        assert!(!rt.elements().iter().any(|e| e.path.contains("commit-entry-3") && e.key.as_deref() == Some("skip")));
    }
    #[test]
    fn commits_while_loading_off_reopening_behaves_like_main_including_the_wrong_same_frame_mark() {
        let _serial = crate::test_support::serial();
        let run = |after_one_frame: bool| -> (Option<usize>, Vec<usize>, bool) {
            let (mut rt, id) = stream_reading(DiffMode::Unified);
            stream_send(&mut rt, &id, stream_full());
            let early = rt.state.store.commits[&id].value().expect("the full set").early;
            assert!(!early, "a whole list with the switch off is not early");
            focus_card(&mut rt);
            for _ in 0..2 {
                nudge(&mut rt, -300.0);
                frames(&mut rt);
            }
            rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
            frames(&mut rt);
            let close = id.clone();
            rt.update(move |s, _| s.store.close_tab(close.as_str()));
            frames(&mut rt);
            let reopen = id.clone();
            rt.update(move |s, _| s.store.open_tab(reopen.as_str(), true));
            if after_one_frame {
                rt.frame(1.0 / 60.0);
            }
            rt.key(v_event());
            frames(&mut rt);
            let place = place_of(&rt, &id);
            let top_commit = commit_for_row_key(&rt.state, &id, &place.top);
            (top_commit, v_marks(&rt), early)
        };
        let (top, marks, early) = run(false);
        assert_eq!(early, false);
        assert_eq!(top, Some(0), "the reopened screen shows commit 0");
        assert_eq!(marks, vec![2], "OFF keeps main's same-frame wrong mark of commit 2");
        let (top, marks, early) = run(true);
        assert_eq!(early, false);
        assert_eq!(top, Some(0));
        assert_eq!(marks, vec![0], "after a frame OFF marks the screen commit like main");
    }
    #[test]
    fn commits_while_loading_reopening_marks_the_screen_commit_or_none_in_every_single_window_route() {
        let _serial = crate::test_support::serial();
        let run = |route: &str, timing: &str, press_v: bool| -> (Option<usize>, Vec<usize>) {
            let (mut rt, id) = stream_reading(DiffMode::Unified);
            let click = |rt: &mut Runtime<App>, key: &str| {
                let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{route} {timing}: {key} is on screen"));
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            };
            let jump2 = |rt: &mut Runtime<App>| {
                rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
                frames(rt);
            };
            let send_final = |rt: &mut Runtime<App>| {
                let msg = stream_msg(rt, &id, stream_files(2..5));
                rt.update(|s, _| s.store.bg.send(msg));
            };
            let switch_commits = |rt: &mut Runtime<App>, on: bool| {
                rt.update(move |s, tx| {
                    tx.instant();
                    if commits::on() == on {
                        return;
                    }
                    prefs::update(|p| p.commits_mode = on);
                    if let Some(item) = s.store.selected().cloned() {
                        s.spies.remove(&item.id);
                        if on {
                            let failed = matches!(s.store.commits.get(&item.id), Some(Loadable::Failed(_)));
                            commits::load(s, &item, failed);
                        }
                        super::to_top(s, tx, &item.id);
                    }
                });
            };
            match route {
                "queue-row-closed-loading" | "queue-row-loaded" => {
                    let open = id.clone();
                    rt.update(move |s, _| s.store.open_tab(open.as_str(), false));
                    stream_send(&mut rt, &id, stream_list());
                    if route == "queue-row-loaded" {
                        stream_send(&mut rt, &id, stream_files(0..5));
                    } else {
                        stream_send(&mut rt, &id, stream_files(0..2));
                    }
                    focus_card(&mut rt);
                    for _ in 0..2 {
                        nudge(&mut rt, -300.0);
                        frames(&mut rt);
                    }
                    jump2(&mut rt);
                    let close = id.clone();
                    rt.update(move |s, _| s.store.close_tab(close.as_str()));
                    frames(&mut rt);
                    if route == "queue-row-closed-loading" {
                        send_final(&mut rt);
                        frames(&mut rt);
                    }
                    click(&mut rt, &format!("rows/{id}"));
                }
                "tab" => {
                    let (open, other) = (id.clone(), {
                        let other = rt.state.store.visible_items().iter().map(|m| m.id.clone()).find(|o| o != &id).expect("another request");
                        other
                    });
                    let (open_id, other_id) = (open.clone(), other.clone());
                    rt.update(move |s, _| {
                        s.store.open_tab(open_id.as_str(), false);
                        s.store.open_tab(other_id.as_str(), false);
                    });
                    stream_send(&mut rt, &id, stream_list());
                    stream_send(&mut rt, &id, stream_files(0..2));
                    focus_card(&mut rt);
                    for _ in 0..2 {
                        nudge(&mut rt, -300.0);
                        frames(&mut rt);
                    }
                    jump2(&mut rt);
                    click(&mut rt, &format!("tab-{other}"));
                    frames(&mut rt);
                    send_final(&mut rt);
                    frames(&mut rt);
                    click(&mut rt, &format!("tab-{id}"));
                }
                "back" => {
                    stream_send(&mut rt, &id, stream_list());
                    stream_send(&mut rt, &id, stream_files(0..2));
                    focus_card(&mut rt);
                    for _ in 0..2 {
                        nudge(&mut rt, -300.0);
                        frames(&mut rt);
                    }
                    jump2(&mut rt);
                    rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(0))));
                    frames(&mut rt);
                    rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Tab(Tab::Overview)));
                    frames(&mut rt);
                    send_final(&mut rt);
                    frames(&mut rt);
                    rt.update(|s, tx| super::super::history::back(s, tx));
                }
                "stopped-cache" => {
                    prefs::update(|p| p.experimental_commits_while_loading = true);
                    stream_send(&mut rt, &id, stream_list());
                    stream_send(&mut rt, &id, stream_files(0..2));
                    focus_card(&mut rt);
                    for _ in 0..2 {
                        nudge(&mut rt, -300.0);
                        frames(&mut rt);
                    }
                    jump2(&mut rt);
                    rt.update(|s, _| s.store.stop_loading_commits(&id));
                    frames(&mut rt);
                    rt.update(|s, _| {
                        let item = s.store.item(&id).expect("the request").clone();
                        s.store.load_commits_if_needed(&item, &[]);
                    });
                    let msg = stream_msg(&rt, &id, stream_full());
                    rt.update(|s, _| s.store.bg.send(msg));
                }
                "commits-mode-off-on" => {
                    stream_send(&mut rt, &id, stream_list());
                    stream_send(&mut rt, &id, stream_files(0..2));
                    focus_card(&mut rt);
                    for _ in 0..2 {
                        nudge(&mut rt, -300.0);
                        frames(&mut rt);
                    }
                    jump2(&mut rt);
                    switch_commits(&mut rt, false);
                    frames(&mut rt);
                    let msg = stream_msg(&rt, &id, stream_files(2..5));
                    rt.update(move |s, _| {
                        prefs::update(|p| p.commits_mode = true);
                        s.store.bg.send(msg);
                    });
                }
                "commits-mode-off-landing-on" => {
                    stream_send(&mut rt, &id, stream_list());
                    stream_send(&mut rt, &id, stream_files(0..2));
                    focus_card(&mut rt);
                    for _ in 0..2 {
                        nudge(&mut rt, -300.0);
                        frames(&mut rt);
                    }
                    jump2(&mut rt);
                    switch_commits(&mut rt, false);
                    frames(&mut rt);
                    send_final(&mut rt);
                    frames(&mut rt);
                    switch_commits(&mut rt, true);
                }
                "switch-off-mid-load" => {
                    prefs::update(|p| p.experimental_commits_while_loading = true);
                    let open = id.clone();
                    rt.update(move |s, _| s.store.open_tab(open.as_str(), false));
                    stream_send(&mut rt, &id, stream_list());
                    stream_send(&mut rt, &id, stream_files(0..2));
                    focus_card(&mut rt);
                    for _ in 0..2 {
                        nudge(&mut rt, -300.0);
                        frames(&mut rt);
                    }
                    jump2(&mut rt);
                    prefs::update(|p| p.experimental_commits_while_loading = false);
                    frames(&mut rt);
                    let close = id.clone();
                    rt.update(move |s, _| s.store.close_tab(close.as_str()));
                    frames(&mut rt);
                    send_final(&mut rt);
                    frames(&mut rt);
                    let reopen = id.clone();
                    rt.update(move |s, _| s.store.open_tab(reopen.as_str(), true));
                }
                _ => unreachable!(),
            }
            match timing {
                "frame" => {}
                "next" => {
                    rt.frame(1.0 / 60.0);
                }
                "later" => frames(&mut rt),
                _ => unreachable!(),
            }
            if press_v {
                rt.key(v_event());
            }
            frames(&mut rt);
            if route == "stopped-cache" {
                assert!(rt.state.store.commits[&id].value().expect("the whole list from the cache").early, "a whole list with the switch on is early");
            }
            let place = place_of(&rt, &id);
            let top = commit_for_row_key(&rt.state, &id, &place.top);
            let marks = if press_v { v_marks(&rt) } else { Vec::new() };
            (top, marks)
        };
        for route in [
            "queue-row-closed-loading",
            "queue-row-loaded",
            "tab",
            "back",
            "stopped-cache",
            "commits-mode-off-on",
            "commits-mode-off-landing-on",
            "switch-off-mid-load",
        ] {
            for timing in ["frame", "next", "later"] {
                let (top, none) = run(route, timing, false);
                assert!(none.is_empty(), "{route} {timing}: paired no-v run marks nothing");
                let (with_v_top, marks) = run(route, timing, true);
                assert!(
                    marks.is_empty() || top.is_some_and(|c| marks == vec![c]),
                    "{route} {timing}: v marked {marks:?}, not empty or the screen commit {top:?} (with-v top {with_v_top:?})"
                );
            }
        }
    }
    #[test]
    fn commits_with_a_comparison_open_keep_shown_files_and_v_marks_the_screen_commit() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            crate::scene_comparison(s);
            let item = s.store.selected().cloned().expect("a selected request");
            prefs::update(|p| p.commits_mode = true);
            let set = CommitSet { early: true, ..CommitSet::new(crate::fixtures::commits()) };
            s.store.commits.insert(item.id.clone(), Loadable::Loaded(Rc::new(set)));
        });
        frames(&mut rt);
        let id = id(&rt);
        assert!(rt.state.store.scope.is_some(), "the comparison is open");
        let set = rt.state.store.commits[&id].value().expect("the commit set").clone();
        assert!(Rc::ptr_eq(&rt.state.diff_view.shown[&id].files, &set.files), "Shown.files is the commit set's files with a comparison open");
        focus_card(&mut rt);
        let place = place_of(&rt, &id);
        let top = commit_for_row_key(&rt.state, &id, &place.top).expect("a commit at the top");
        letter(&mut rt, "v");
        frames(&mut rt);
        assert_eq!(v_marks(&rt), vec![top], "v marks the commit on screen");
    }
    const FRAME_SHA: &str = "5e1f0a9c2b7db84372a1520bd84e2ba9a29f0491";

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum FrameCase {
        GitlabPosted,
        GithubPosted,
        GitlabHeld,
        GithubHeld,
    }

    impl FrameCase {
        fn name(self) -> &'static str {
            match self {
                FrameCase::GitlabPosted => "gitlab-posted",
                FrameCase::GithubPosted => "github-posted",
                FrameCase::GitlabHeld => "gitlab-held",
                FrameCase::GithubHeld => "github-held",
            }
        }
        fn target(self) -> &'static str {
            match self {
                FrameCase::GitlabPosted => "5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1",
                FrameCase::GithubPosted => "rc-123456789",
                FrameCase::GitlabHeld => "draft-777",
                FrameCase::GithubHeld => "pc-333333333",
            }
        }
        fn sentinel(self) -> &'static str {
            match self {
                FrameCase::GithubPosted | FrameCase::GithubHeld => "rc-222222222",
                _ => "6a7b9c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b",
            }
        }
        fn button(self) -> &'static str {
            match self {
                FrameCase::GitlabPosted | FrameCase::GithubPosted => "post",
                FrameCase::GitlabHeld | FrameCase::GithubHeld => "hold",
            }
        }
    }

    fn frame_position() -> serde_json::Value {
        serde_json::json!({"old_path": "src/export/job.rs", "new_path": "src/export/job.rs", "old_line": 14, "new_line": 14, "head_sha": FRAME_SHA})
    }

    fn frame_gl_discussion(id: &str, note_id: i64, body: &str, position: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "id": id, "individual_note": false,
            "notes": [{
                "id": note_id, "body": body,
                "author": {"username": "robin", "name": "Robin Okafor"},
                "created_at": "2026-03-02T10:00:00Z", "system": false,
                "resolvable": true, "resolved": false, "position": position
            }]
        })
    }

    fn frame_gl_draft(id: i64, body: &str, position: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"id": id, "note": body, "discussion_id": null, "position": position})
    }

    fn frame_scene(s: &mut App, case: FrameCase) {
        crate::scene_changes(s);
        s.store.offline = false;
        let gl = s.store.selected().expect("the fixture's GitLab request").clone();
        let files = s.store.diffs.get(&gl.id).and_then(Loadable::value).expect("its changes").as_ref().clone();
        let refs = crate::data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: FRAME_SHA.into() };
        s.store.diff_refs.insert(gl.id.clone(), refs.clone());
        s.store.last_seen.insert(gl.id.clone(), (chrono::Utc::now() + chrono::Duration::hours(1)).timestamp() as f64);
        match case {
            FrameCase::GitlabPosted => {
                s.store.discussions.insert(gl.id.clone(), Loadable::Loaded(Rc::new(vec![])));
            }
            FrameCase::GitlabHeld => {
                let pending = frame_gl_draft(
                    555,
                    "Already pending",
                    serde_json::json!({"new_path": "src/export/job.rs", "old_path": "src/export/job.rs", "new_line": 31, "old_line": null, "head_sha": null}),
                );
                let threads = crate::data::gitlab::discussions_with_drafts_from_json(
                    "[]",
                    &format!("[{pending}]"),
                    &crate::data::models::Person::new("robin", "Robin Okafor"),
                    chrono::Utc::now(),
                )
                .expect("a pending draft");
                s.store.discussions.insert(gl.id.clone(), Loadable::Loaded(Rc::new(threads)));
            }
            FrameCase::GithubPosted | FrameCase::GithubHeld => {
                let gh = s.store.item_by_iid(crate::data::forge::Forge::Github, "42").expect("the fixture's GitHub pull").clone();
                s.store.diffs.insert(gh.id.clone(), Loadable::Loaded(Rc::new(files)));
                let threads = if case == FrameCase::GithubHeld {
                    let pending = Discussion {
                        id: "pc-555".into(),
                        individual_note: false,
                        node_id: None,
                        notes: vec![crate::data::models::Note {
                            id: 555,
                            body: "Already pending".into(),
                            author: crate::data::models::Person::new("robin", "Robin Okafor"),
                            created_at: chrono::Utc::now(),
                            system: false,
                            resolvable: None,
                            resolved: None,
                            position: Some(crate::data::models::Position {
                                new_path: Some("src/export/job.rs".into()),
                                old_path: Some("src/export/job.rs".into()),
                                new_line: Some(31),
                                old_line: None,
                                head_sha: None,
                                line_range: None,
                            }),
                            pending: true,
                            node_id: Some("PRRC_kwDOAbCdEf555".into()),
                        }],
                    };
                    vec![pending]
                } else {
                    vec![]
                };
                s.store.discussions.insert(gh.id.clone(), Loadable::Loaded(Rc::new(threads)));
                s.store.diff_refs.insert(gh.id.clone(), refs);
                s.store.last_seen.insert(gh.id.clone(), (chrono::Utc::now() + chrono::Duration::hours(1)).timestamp() as f64);
                s.store.forge = crate::data::forge::Forge::Github;
                s.store.select(Some(gh.id.clone()));
                s.detail_tabs.insert(gh.id.clone(), Tab::Changes);
                s.pending_jump = Some(crate::ui::detail::Jump::Tab(Tab::Changes));
            }
        }
    }

    fn frame_scene_gl_posted(s: &mut App) {
        frame_scene(s, FrameCase::GitlabPosted);
    }
    fn frame_scene_gh_posted(s: &mut App) {
        frame_scene(s, FrameCase::GithubPosted);
    }
    fn frame_scene_gl_held(s: &mut App) {
        frame_scene(s, FrameCase::GitlabHeld);
    }
    fn frame_scene_gh_held(s: &mut App) {
        frame_scene(s, FrameCase::GithubHeld);
    }

    fn frame_replies(case: FrameCase, body: &str) {
        let pos = frame_position();
        let sentinel_pos =
            serde_json::json!({"new_path": "web/src/exports.ts", "old_path": "web/src/exports.ts", "new_line": 7, "old_line": null, "head_sha": null});
        let list = match case {
            FrameCase::GitlabPosted => {
                let answer = frame_gl_discussion("5f2c9a1b7d3e4f60a8b1c2d3e4f5a6b7c8d9e0f1", 9_001, body, pos);
                let sentinel = frame_gl_discussion("6a7b9c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b", 9_500, "List sentinel", sentinel_pos);
                vec![
                    ("-X POST", Ok(answer.to_string())),
                    ("draft_notes", Ok("[]".into())),
                    ("merge_requests/214/discussions", Ok(format!("[{answer},{sentinel}]"))),
                ]
            }
            FrameCase::GitlabHeld => {
                let pending = frame_gl_draft(
                    555,
                    "Already pending",
                    serde_json::json!({"new_path": "src/export/job.rs", "old_path": "src/export/job.rs", "new_line": 31, "old_line": null, "head_sha": null}),
                );
                let answer = frame_gl_draft(777, body, pos);
                let sentinel = frame_gl_discussion("6a7b9c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b", 9_500, "List sentinel", sentinel_pos);
                vec![
                    ("-X POST", Ok(answer.to_string())),
                    ("draft_notes", Ok(format!("[{pending},{answer}]"))),
                    (" user", Ok(serde_json::json!({"username": "robin", "name": "Robin Okafor"}).to_string())),
                    ("merge_requests/214/discussions", Ok(format!("[{sentinel}]"))),
                ]
            }
            FrameCase::GithubPosted => {
                let answer = serde_json::json!({
                    "id": 123_456_789, "node_id": "PRRC_kwDOAbCdEf123", "body": body, "user": {"login": "robin"},
                    "created_at": "2026-03-02T10:00:00Z", "path": "src/export/job.rs", "line": 14, "side": "RIGHT"
                });
                let sentinel = serde_json::json!({
                    "id": 222_222_222, "node_id": "PRRC_kwDOAbCdEf222", "body": "List sentinel", "user": {"login": "maya.lind"},
                    "created_at": "2026-03-02T10:00:00Z", "path": "web/src/exports.ts", "line": 7, "side": "RIGHT"
                });
                let resolved = serde_json::json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[{
                    "id": "PRRT_kwDOAbCdEf", "isResolved": false,
                    "comments": {"nodes": [{"fullDatabaseId": "123456789"}]}
                }]}}}}});
                vec![
                    ("-X POST", Ok(answer.to_string())),
                    ("issues/42/comments?", Ok("[]".into())),
                    ("pulls/42/comments?", Ok(format!("[{answer},{sentinel}]"))),
                    ("pulls/42/reviews?", Ok("[]".into())),
                    ("reviewThreads", Ok(resolved.to_string())),
                ]
            }
            FrameCase::GithubHeld => {
                let pending = serde_json::json!({
                    "id": 333_333_333, "node_id": "PRRC_kwDOAbCdEf333", "body": body, "user": {"login": "robin"},
                    "created_at": "2026-03-02T10:00:00Z", "path": "src/export/job.rs", "line": 14, "side": "RIGHT", "pull_request_review_id": 999
                });
                let sentinel = serde_json::json!({
                    "id": 222_222_222, "node_id": "PRRC_kwDOAbCdEf222", "body": "List sentinel", "user": {"login": "maya.lind"},
                    "created_at": "2026-03-02T10:00:00Z", "path": "web/src/exports.ts", "line": 7, "side": "RIGHT"
                });
                let review = serde_json::json!({"id": 999, "body": null, "user": {"login": "robin"}, "state": "PENDING", "submitted_at": null});
                let resolved = serde_json::json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}});
                vec![
                    ("reviews(states: PENDING", Ok(serde_json::json!({"data":{"node":{"reviews":{"nodes":[]}}}}).to_string())),
                    ("addPullRequestReview(input:", Ok(serde_json::json!({"data":{"addPullRequestReview":{"clientMutationId":null}}}).to_string())),
                    ("issues/42/comments?", Ok("[]".into())),
                    ("pulls/42/comments?", Ok(format!("[{sentinel}]"))),
                    ("pulls/42/reviews?", Ok(format!("[{review}]"))),
                    ("reviews/999/comments", Ok(format!("[{pending}]"))),
                    ("reviewThreads", Ok(resolved.to_string())),
                ]
            }
        };
        *crate::data::cli::REPLIES.lock().unwrap() = list.into_iter().map(|(marker, reply)| (marker, reply.map_err(|e: &str| e.to_string()))).collect();
        *crate::data::cli::TAPE.lock().unwrap() = Some(Vec::new());
    }

    #[derive(Clone, Debug)]
    struct FrameState {
        rows: std::collections::BTreeMap<String, f32>,
        scroll: f64,
        box_h: f32,
        block_h: f32,
        boxed: bool,
        comment: bool,
    }

    fn frame_state(rt: &Runtime<App>, id: &str, target: &str) -> FrameState {
        let rows = direct_rows(rt, id).into_iter().map(|(name, r)| (name, r[1])).collect();
        let scroll = rt.scroll_offset_f64(&scroll_key(id)).unwrap_or_default().1;
        let box_rect = rt
            .elements()
            .into_iter()
            .find(|e| {
                !e.exiting
                    && e.path.contains("changes-rows-")
                    && e.path.contains("/notes/")
                    && e.key.as_deref().is_some_and(|k| k.starts_with("line-"))
                    && e.rect[2] > 0.0
            })
            .map(|e| e.rect);
        let block_rect = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.path.contains("changes-rows-") && e.key.as_deref() == Some(&format!("thread-{target}")) && e.rect[2] > 0.0)
            .map(|e| e.rect);
        FrameState {
            rows,
            scroll,
            box_h: box_rect.map_or(0.0, |r| r[3]),
            block_h: block_rect.map_or(0.0, |r| r[3]),
            boxed: box_rect.is_some(),
            comment: block_rect.is_some(),
        }
    }

    fn press_line_action(rt: &mut Runtime<App>, key: &str, scrolled: bool) {
        if scrolled {
            rt.key(KeyEvent { key: Key::Enter, mods: Mods { cmd: true, ..Default::default() } });
            return;
        }
        let at = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key) && e.path.contains("changes-rows-") && e.path.contains("/notes/") && e.rect[2] > 0.0)
            .unwrap_or_else(|| panic!("{key} on screen"))
            .rect;
        let (x, y) = (at[0] + at[2] / 2.0, at[1] + at[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }

    struct FrameCleanup;

    impl Drop for FrameCleanup {
        fn drop(&mut self) {
            *crate::data::cli::TAPE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            crate::data::cli::REPLIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }

    fn frame_record(case: FrameCase, mode: DiffMode, scroll_to: f64) {
        let scene: fn(&mut App) = match case {
            FrameCase::GitlabPosted => frame_scene_gl_posted,
            FrameCase::GithubPosted => frame_scene_gh_posted,
            FrameCase::GitlabHeld => frame_scene_gl_held,
            FrameCase::GithubHeld => frame_scene_gh_held,
        };
        let mut rt = window(scene);
        prefs::update(|p| p.diff_mode = mode);
        frames(&mut rt);
        let id = id(&rt);
        let body = if matches!(case, FrameCase::GitlabHeld | FrameCase::GithubHeld) { "Held from the window" } else { "Posted from the window" };
        press_plus(&mut rt, "    ledger: LedgerId,", true);
        assert!(rt.state.line_comment.is_some(), "{}: the box opens", case.name());
        rt.key(KeyEvent::from(Key::Text(body.into())));
        rt.frame(1.0 / 60.0);
        let row_key = rt
            .elements()
            .into_iter()
            .find(|e| {
                !e.exiting
                    && e.path.contains("changes-rows-")
                    && e.path.contains("/notes/")
                    && e.key.as_deref().is_some_and(|k| k.starts_with("line-"))
                    && e.rect[2] > 0.0
            })
            .and_then(|e| e.path.split("/rows/").nth(1).and_then(|rest| rest.split('/').next()).map(str::to_string))
            .expect("the row under the box");
        frame_replies(case, body);
        if scroll_to > 0.0 {
            rt.update(|_, tx| tx.scroll_to_instant_f64(scroll_key(&id), 0.0, scroll_to));
            frames(&mut rt);
        }
        let box_state = frame_state(&rt, &id, case.target());
        assert!(box_state.boxed && !box_state.comment && box_state.box_h > 0.0, "{} {mode:?} scroll {scroll_to}: box phase", case.name());
        let commented_y = box_state.rows.get(&row_key).copied();
        let protected: std::collections::HashSet<String> =
            box_state.rows.iter().filter(|(name, y)| *name == &row_key || commented_y.is_some_and(|cy| **y < cy)).map(|(name, _)| name.clone()).collect();
        let sentinel = case.sentinel().to_string();
        press_line_action(&mut rt, case.button(), scroll_to > 0.0);
        let mut states = vec![(box_state, false)];
        let mut moved_below = std::collections::HashSet::new();
        let mut list_frame = None;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(1));
            rt.frame(1.0 / 60.0);
            let st = frame_state(&rt, &id, case.target());
            let listed = rt.state.store.discussions.get(&id).and_then(Loadable::value).is_some_and(|threads| threads.iter().any(|t| t.id == sentinel));
            let prev = &states.last().unwrap().0;
            assert!(!(st.boxed && st.comment), "{} {mode:?} scroll {scroll_to}: both box and comment", case.name());
            if matches!(case, FrameCase::GitlabPosted | FrameCase::GithubPosted) {
                let note = if case == FrameCase::GitlabPosted { 9_001 } else { 123_456_789 };
                let has = |key: &str| rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key));
                if st.comment && !st.boxed && !listed {
                    assert!(
                        !has(&format!("edit-{note}")) && !has(&format!("delete-{note}")),
                        "{} {mode:?} scroll {scroll_to}: Edit/Delete before list",
                        case.name()
                    );
                }
                if listed {
                    assert!(
                        has(&format!("edit-{note}")) && has(&format!("delete-{note}")),
                        "{} {mode:?} scroll {scroll_to}: Edit/Delete with list",
                        case.name()
                    );
                }
            }
            if !st.boxed && !st.comment && !matches!(case, FrameCase::GitlabHeld | FrameCase::GithubHeld) {
                panic!("{} {mode:?} scroll {scroll_to}: neither box nor comment after box closed", case.name());
            }
            for (name, y) in &st.rows {
                let Some(was) = prev.rows.get(name).copied() else { continue };
                let dy = y - was;
                if dy.abs() < 0.01 {
                    continue;
                }
                assert!(!protected.contains(name), "{} {mode:?} scroll {scroll_to}: row {name} at/above the commented line moved {dy}", case.name());
                if matches!(case, FrameCase::GitlabHeld | FrameCase::GithubHeld) {
                    continue;
                }
                assert!(scroll_to < 420.0, "{} {mode:?} scroll 420: visible row {name} moved {dy}", case.name());
                assert!(dy < 0.0, "{} {mode:?} scroll {scroll_to}: row below moved down {dy}", case.name());
                assert!(prev.boxed && !st.boxed && st.comment, "{} {mode:?} scroll {scroll_to}: row below moved outside box->comment", case.name());
                assert!(moved_below.insert(name.clone()), "{} {mode:?} scroll {scroll_to}: row below moved more than once", case.name());
            }
            states.push((st, listed));
            if listed && list_frame.is_none() {
                list_frame = Some(states.len() - 1);
                break;
            }
        }
        let list_frame = list_frame.unwrap_or_else(|| panic!("{} {mode:?} scroll {scroll_to}: list never landed", case.name()));
        let comment_frame =
            states.iter().position(|(st, _)| st.comment && !st.boxed).unwrap_or_else(|| panic!("{} {mode:?} scroll {scroll_to}: no comment", case.name()));
        if !matches!(case, FrameCase::GitlabHeld | FrameCase::GithubHeld) {
            assert!(comment_frame < list_frame, "{} {mode:?} scroll {scroll_to}: answer and list landed in one frame", case.name());
            let first = &states[comment_frame].0;
            for (st, _) in &states[comment_frame + 1..=list_frame] {
                assert!((st.scroll - first.scroll).abs() < 0.01, "{} {mode:?} scroll {scroll_to}: scroll moved before list", case.name());
                assert!((st.block_h - first.block_h).abs() < 0.01, "{} {mode:?} scroll {scroll_to}: block height moved before list", case.name());
                for (name, y) in &first.rows {
                    if let Some(now) = st.rows.get(name) {
                        assert!((now - y).abs() < 0.01, "{} {mode:?} scroll {scroll_to}: row {name} moved from comment to list", case.name());
                    }
                }
            }
        }
        let last = &states[list_frame].0;
        if scroll_to >= 420.0 {
            assert!(last.rows.len() >= 2, "{} {mode:?} scroll 420: rows are on screen", case.name());
        }
    }

    #[test]
    fn frame_answer_and_list_landing_keep_rows_and_scroll() {
        let _serial = crate::test_support::serial();
        let _clean = FrameCleanup;
        for case in [FrameCase::GitlabPosted, FrameCase::GithubPosted, FrameCase::GitlabHeld, FrameCase::GithubHeld] {
            for mode in [DiffMode::Unified, DiffMode::Split, DiffMode::Inline] {
                for scroll in [0.0, 190.0, 420.0] {
                    frame_record(case, mode, scroll);
                }
            }
        }
    }

    #[test]
    fn incomplete_commits_stay_in_one_window() {
        let _serial = crate::test_support::serial();
        for early in [false, true] {
            for how in ["refresh", "edit", "auto"] {
                let (mut rt, id) = stream_reading(DiffMode::Unified);
                prefs::update(|p| p.experimental_commits_while_loading = early);
                let mut commits = crate::fixtures::commits();
                commits[0].files[0].missing = true;
                stream_send(&mut rt, &id, crate::data::forge::CommitsRead::List(commits, Some(crate::data::models::Cut::Oldest)));
                let held = rt.state.store.commits[&id].value().expect("the incomplete set").clone();
                assert!(held.incomplete() && held.early == early, "early={early} {how}: the fixture is incomplete");
                let item = rt.state.store.selected().expect("a selected request").clone();
                let sha = held.commits[0].sha.clone();
                rt.update(|s, _| assert!(s.store.set_commit_mark(&item, &sha, Some(crate::data::models::CommitMark::Viewed))));
                focus_card(&mut rt);
                rt.update(|s, tx| super::super::go(s, tx, super::super::Jump::Commit(Some(2))));
                frames(&mut rt);
                nudge(&mut rt, 120.0);
                frames(&mut rt);
                let at = |rt: &Runtime<App>| (rt.scroll_offset_f64(&scroll_key(&id)).map(|o| o.1.round()), rt.state.spies.get(&id).and_then(|s| s.commit));
                let before = at(&rt);
                assert!(before.0.is_some_and(|y| y > 0.0), "early={early} {how}: a nonzero scroll before {before:?}");
                assert!(before.1.is_some(), "early={early} {how}: the spy sees a commit before {before:?}");
                assert_eq!(v_marks(&rt), vec![0], "early={early} {how}: the mark is on commit 0");
                let request = rt.state.store.commits_request(&id).expect("its commits request");
                match how {
                    "refresh" => rt.update(|s, _| s.store.refresh()),
                    "auto" => rt.update(|s, _| s.store.refresh_auto()),
                    _ => rt.update(|s, _| {
                        s.store.bg.send(crate::data::store::Msg::Edited { result: Ok(()), message: "Saved".into(), ticket: 1 });
                    }),
                }
                frames(&mut rt);
                assert_eq!(rt.state.store.commits_request(&id), Some(request), "early={early} {how}: no new commit request");
                let after = rt.state.store.commits.get(&id).and_then(Loadable::value).expect("the set stays loaded");
                assert!(Rc::ptr_eq(&held, after), "early={early} {how}: the same incomplete set stays");
                assert!(after.incomplete() && after.early == early, "early={early} {how}: still incomplete and early={early}");
                assert!(
                    !rt.elements().iter().any(|e| { e.key.as_deref() == Some("marks-wait") || e.text.as_deref() == Some("Loading this commit’s files…") }),
                    "early={early} {how}: nothing loads"
                );
                assert_eq!(at(&rt), before, "early={early} {how}: reading position stays");
                assert_eq!(v_marks(&rt), vec![0], "early={early} {how}: the mark stays");
                assert_eq!(rt.state.store.commit_mark(&item, &sha), Some(crate::data::models::CommitMark::Viewed), "early={early} {how}: the store mark stays");
            }
        }
    }
}
