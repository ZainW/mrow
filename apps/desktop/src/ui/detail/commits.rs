//! Review by commit: the Changes tab with the request's commits in place of its files. A card
//! lists the commits, oldest first, and under it the diff goes commit by commit, each commit's
//! header over its files. A commit I've viewed or skipped folds to its header.
//!
//! The commits' files are laid end to end in one list (`CommitSet::files`), so the rows that draw
//! a file's diff are the ones the whole request's files use. A file changed by two commits has a
//! diff under each. Nothing here places the request's threads: their lines are on the whole
//! request's diff, not on a commit's.

use super::*;
use crate::data::models::{Commit, CommitMark, CommitSet, Cut, FilesRead};
use crate::data::prefs;
use rune_kit::Link;

/// Whether the Changes tab lists commits.
pub fn on() -> bool {
    prefs::read(|p| p.commits_mode)
}

/// The key a large file of a commit is expanded under.
pub(super) fn expand_key(item: &MergeRequest, set: &CommitSet, f: usize) -> String {
    format!("{}|{}|{}", item.id, set.commits[set.owner[f]].sha, set.files[f].id())
}

fn open_key(item: &MergeRequest, commit: &Commit) -> String {
    format!("{}|{}", item.id, commit.sha)
}

pub(super) fn key_for_file(item: &MergeRequest, set: &CommitSet, f: usize) -> String {
    open_key(item, &set.commits[set.owner[f]])
}

/// Whether commit `c` shows only its header: I've viewed or skipped it, and haven't asked for its files.
fn folded(s: &App, item: &MergeRequest, set: &CommitSet, c: usize) -> bool {
    let commit = &set.commits[c];
    s.store.commit_mark(item, &commit.sha).is_some() && !s.commits_open.contains(&open_key(item, commit))
}

/// What the rows depend on besides the commits: which are folded, and which large files are
/// expanded.
/// Nothing marked or expanded for this request, the usual case, is no state at all.
pub(super) fn view_state(s: &App, item: &MergeRequest, set: &CommitSet) -> Vec<u8> {
    let mut state = Vec::new();
    if s.store.commit_marks.contains_key(&item.id) {
        state.extend((0..set.commits.len()).map(|c| folded(s, item, set, c) as u8));
    }
    let prefix = format!("{}|", item.id);
    if s.expanded_large.iter().any(|k| k.starts_with(&prefix)) {
        state.push(2);
        state.extend((0..set.files.len()).map(|f| s.expanded_large.contains(&expand_key(item, set, f)) as u8));
    }
    state
}

/// The rows of the Changes tab in commit mode.
pub(super) fn rows(s: &App, item: &MergeRequest, set: &CommitSet) -> Vec<Row> {
    let n = set.commits.len();
    if n == 0 {
        return vec![Row::ModeBar, Row::Empty("No commits.")];
    }
    let mut rows = vec![Row::CommitHead];
    rows.extend((0..n).map(Row::CommitEntry));
    rows.push(Row::ListEnd);
    for c in 0..n {
        rows.push(Row::CommitSection(c));
        if folded(s, item, set, c) {
            continue;
        }
        for f in set.spans[c].clone() {
            let file = &set.files[f];
            rows.push(Row::CommitFile(f));
            if file.too_large || (file.diff.is_empty() && file.collapsed) {
                rows.push(Row::Notice(f, format!("This diff is too large to show here. Open it in {}.", item.kind().name()), false));
            } else if file.lines.is_empty() {
                let text = if file.renamed_file { "Renamed without changes." } else { "No changes to show (binary or mode change)." };
                rows.push(Row::Notice(f, text.into(), false));
            } else if waits_for_click(file) && !s.expanded_large.contains(&expand_key(item, set, f)) {
                rows.push(Row::Notice(f, format!("{} lines. Show the diff", file.lines.len()), true));
            } else {
                rows.push(Row::Top(f));
                let mode = prefs::read(|p| p.diff_mode);
                rows.extend(diff::items(file, mode).iter().map(|&it| row_of(f, it, file, mode)));
            }
            rows.push(Row::Footer(f));
        }
    }
    rows
}

/// A row's key. A file under two commits has the same id under each, so the file's index goes in.
pub(super) fn row_keys(rows: &[Row], set: &CommitSet) -> Vec<String> {
    use std::fmt::Write;
    rows.iter()
        .map(|row| {
            let mut key = row.key(&set.files, &[]);
            if let Some(f) = row.file() {
                let _ = write!(key, "@{f}");
            }
            key
        })
        .collect()
}

impl Row {
    /// The commit a row of the commits' diff belongs to; the list's own rows belong to none.
    pub(super) fn commit(&self, set: &CommitSet) -> Option<usize> {
        match self {
            Row::CommitSection(c) => Some(*c),
            _ => self.file().map(|f| set.owner[f]),
        }
    }
}

// MARK: Switch

/// The two ways to read the changes, as a switch at the head of the list.
pub(super) fn mode_switch(k: &Kit, commits: bool) -> El {
    SegmentedControl::new(&["Files", "Commits"], Some(commits as usize))
        .label("Review by")
        .fit()
        .on_pick(|s: &mut App, index: usize, tx: &mut Tx| {
            tx.instant();
            let commits = index == 1;
            if on() == commits {
                return;
            }
            prefs::update(|p| p.commits_mode = commits);
            if let Some(item) = s.store.selected().cloned() {
                s.spies.remove(&item.id);
                if commits && matches!(s.store.commits.get(&item.id), Some(Loadable::Failed(_))) {
                    // Switching to it again is the way to try again.
                    s.store.reload_commits(&item);
                } else if commits {
                    s.store.load_commits_if_needed(&item);
                }
                // The other list is another length: start it at its top.
                tx.scroll_to_instant(scroll_key(&item.id, Tab::Changes), 0.0, 0.0);
            }
        })
        .build(k)
}

/// The switch alone, over a list that isn't there yet (or has nothing in it), where the list's
/// head puts it.
pub(super) fn mode_bar(page: &Page) -> El {
    let k = &page.look.k;
    col().w_full().px(1.0).pt(6.0).pb(14.0).child(row().h(34.0).px(12.0).center_y().child(mode_switch(k, true)).child(el().grow(1.0)).child(diff_switch(k)))
}

// MARK: List

fn set_of(page: &Page) -> &CommitSet {
    page.commits.as_deref().expect("commit rows are drawn for a page with commits")
}

/// A commit's row in the list.
pub(super) const ENTRY_HEIGHT: f32 = 28.0;

/// How tall `head` is: its toolbar and hairline, and a line when the forge listed only some.
pub(super) fn head_height(page: &Page) -> f32 {
    6.0 + 34.0 + 9.0 + if set_of(page).cut.is_some() { 26.0 } else { 0.0 }
}

/// The list's head: how many of the commits I've reviewed, in words and as a bar.
pub(super) fn head(s: &App, p: &Pal, page: &Page) -> El {
    let set = set_of(page);
    let (viewed, skipped) = s.store.commit_counts(&page.item, set);
    let total = set.commits.len();
    let reviewed = viewed + skipped;
    let done = reviewed == total && total > 0;
    let narrow = page.room != Room::Wide;
    // Below the Wide room the count shortens and leaves the skipped to the rows, which strike
    // them through: the toolbar stays one line.
    let mut said = if narrow { format!("{reviewed}/{total} reviewed") } else { format!("{reviewed} of {total} commits reviewed") };
    if skipped > 0 && !narrow {
        said.push_str(&format!(" · {skipped} skipped"));
    }
    // The Files head's toolbar, with commits counted in place of files: the count and its bar
    // together after the switch, the diff's layout at the far end, a hairline under the row.
    let progress = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .min_w(0.0)
        .child(
            text(said).font(ui(12.0, MEDIUM).features("'tnum' 1")).color(if done { p.green } else { p.secondary }).single_line().truncate().shrink().min_w(0.0),
        )
        .child(progress_bar(p, if total == 0 { 0.0 } else { reviewed as f32 / total as f32 }, if narrow { 36.0 } else { 54.0 }).a11y_hidden());
    let toolbar = row()
        .min_h(34.0)
        .px(12.0)
        .gap(if narrow { 8.0 } else { 12.0 })
        .center_y()
        .flex_wrap()
        .child(mode_switch(&page.look.k, true))
        .child(progress)
        .child(row().grow(1.0).justify_end().child(if narrow { diff_menu(p) } else { diff_switch(&page.look.k) }));
    let edge = list_edge(p, true).child(toolbar).child(el().w_full().px(12.0).pt(4.0).pb(4.0).child(rule(p)));
    match set.cut {
        Some(cut) => edge.child(row().h(26.0).px(12.0).center_y().child(quiet(p, cut_said(cut, total)))),
        None => edge,
    }
}

/// What the list says when the forge listed only some of the commits.
fn cut_said(cut: Cut, shown: usize) -> String {
    match cut {
        Cut::Newest => format!("Showing the first {shown} commits"),
        Cut::Oldest => format!("Showing the latest {shown} commits"),
    }
}

/// What a commit's header says when its files didn't all come.
fn files_note(commit: &Commit, n: usize) -> Option<String> {
    match commit.files_read {
        FilesRead::Whole => None,
        FilesRead::Capped => Some(format!("Showing the first {n} files of this commit")),
        FilesRead::Failed(_) => Some("Couldn’t load this commit’s files".into()),
    }
}

fn quiet(p: &Pal, said: String) -> El {
    text(said).font(ui(12.0, 400.0)).color(p.tertiary).single_line()
}

fn files_said(n: usize) -> String {
    if n == 1 { "1 file".to_string() } else { format!("{n} files") }
}

/// A cell of the list that keeps its width and sets its content against the right.
fn cell(width: f32, child: El) -> El {
    row().w(width).justify_end().center_y().child(child)
}

/// The mark in front of a commit: viewed, or not (skipped ones are struck through instead).
fn mark_of(p: &Pal, mark: Option<CommitMark>, ink: rune::Color) -> El {
    match mark {
        Some(CommitMark::Viewed) => viewed_mark(p, Viewed::Yes, ink),
        _ => viewed_mark(p, Viewed::No, ink),
    }
}

fn skip_label(mark: Option<CommitMark>) -> &'static str {
    if mark == Some(CommitMark::Skipped) { "Unskip" } else { "Skip" }
}

/// A commit's title, struck through and quiet when skipped, quiet when viewed.
fn title_of(p: &Pal, commit: &Commit, mark: Option<CommitMark>, size: f32, weight: f32) -> El {
    let quiet = mark.is_some();
    let t = text(commit.title.clone()).font(ui(size, weight)).color(if quiet { p.tertiary } else { p.text });
    if mark == Some(CommitMark::Skipped) { t.strike(0, commit.title.len(), None) } else { t }
}

/// Sets a commit viewed or skipped, or back to neither when it's already so. A commit folds
/// when it's marked and opens when it isn't.
fn toggle_mark(s: &mut App, item: &MergeRequest, sha: &str, want: CommitMark) {
    let now = (s.store.commit_mark(item, sha) != Some(want)).then_some(want);
    s.store.set_commit_mark(item, sha, now);
    s.commits_open.remove(&format!("{}|{sha}", item.id));
}

fn skip_button(p: &Pal, item: &MergeRequest, sha: &str, mark: Option<CommitMark>) -> El {
    let (item, sha) = (item.clone(), sha.to_string());
    let label = skip_label(mark);
    let b = row()
        .key("skip")
        .role("button")
        .label(format!("{label} this commit"))
        .h(22.0)
        .px(6.0)
        .center()
        .radius(6.0)
        .hover(p.hover)
        .help(if mark == Some(CommitMark::Skipped) { "Count it as not skipped" } else { "Set it aside: it folds, and counts as reviewed" })
        .child(text(label).font(ui(12.0, MEDIUM)).color(p.secondary).single_line())
        .on_press(move |s: &mut App| toggle_mark(s, &item, &sha, CommitMark::Skipped));
    reach(p, b)
}

/// A commit of the list: its mark, short sha and title, who wrote it and when, how much it
/// touches, and Skip. A click goes to its header.
pub(super) fn entry(s: &App, p: &Pal, page: &Page, c: usize) -> El {
    let set = set_of(page);
    let item = &page.item;
    let commit = &set.commits[c];
    let mark = s.store.commit_mark(item, &commit.sha);
    let dim = if mark.is_some() { 0.6 } else { 1.0 };
    let files = match commit.files_read {
        FilesRead::Whole => files_said(set.spans[c].len()),
        FilesRead::Capped => format!("{}+ files", set.spans[c].len()),
        FilesRead::Failed(_) => String::new(),
    };
    let row = row()
        .key(format!("commit-entry-{c}"))
        .role("button")
        .label(format!("{}, {}", commit.short(), commit.title))
        .h(ENTRY_HEIGHT)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .hover(p.hover)
        .child(mark_of(p, mark, p.well))
        .child(text(commit.short().to_string()).font(mono(12.0, 400.0)).color(p.tertiary).single_line().w(58.0))
        .child(title_of(p, commit, mark, 12.0, 400.0).single_line().truncate().grow(1.0).shrink().min_w(0.0).help_when_truncated(commit.title.clone()))
        // Who, when and how many files give way to the title where there's no room for all: the
        // commit's own header says them.
        .children((page.room == Room::Wide).then(|| avatar(s, p, &commit.author, 16.0).opacity(dim)))
        .children((page.room == Room::Wide).then(|| text(relative(commit.authored_at)).font(ui(12.0, 400.0)).color(p.tertiary).single_line().w(88.0)))
        .children((page.room == Room::Wide).then(|| cell(54.0, text(files).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.tertiary).single_line())))
        .child(cell(104.0, count_columns(p, commit.added, commit.removed).opacity(dim)))
        .child(cell(46.0, skip_button(p, item, &commit.sha, mark)))
        .on_press(move |s: &mut App, tx: &mut Tx| go(s, tx, Jump::Commit(Some(c))));
    list_edge(p, false).child(row)
}

// MARK: Diff

/// A commit's header: its sha, title and message, who wrote it, when, and how much it touches,
/// with the checkbox that marks it viewed and the button that skips it. A commit I've dealt with
/// says so, and has its files behind "Show Files".
pub(super) fn section(s: &App, p: &Pal, page: &Page, c: usize) -> El {
    let set = set_of(page);
    let item = &page.item;
    let commit = &set.commits[c];
    let mark = s.store.commit_mark(item, &commit.sha);
    let fold = folded(s, item, set, c);
    let n = set.spans[c].len();
    let mut top = row().w_full().gap(10.0).center_y().child(chip(p, None, commit.short(), p.secondary, None, true));
    top = top.child(title_of(p, commit, mark, 14.0, SEMIBOLD).wrap().selectable(true).selection_style(p.quiet_selection()).grow(1.0).shrink().min_w(0.0));
    top = top.child(viewed_box(p, &item.clone(), &commit.sha, mark)).child(skip_button(p, item, &commit.sha, mark));
    // Its words select apart from the diff's lines, so copying code across commits leaves them.
    let mut card = col().w_full().gap(10.0).px(14.0).py(12.0).fill(p.paper).radius(10.0).border(1.0, p.strong_line).selection_group(true).child(top);
    if !commit.body.is_empty() {
        card = card.child(
            text(commit.body.clone())
                .font(ui(13.0, 400.0).lines(1.45))
                .color(p.secondary)
                .wrap()
                .selectable(true)
                .selection_style(p.quiet_selection())
                .max_w(760.0),
        );
    }
    let mut by = row()
        .gap(8.0)
        .center_y()
        .child(avatar(s, p, &commit.author, 16.0))
        .child(text(commit.author.name.clone()).font(ui(12.0, 400.0)).color(p.secondary).single_line().truncate().shrink().min_w(0.0))
        .child(text("·").font(ui(12.0, 400.0)).color(p.tertiary))
        .child(text(relative(commit.authored_at)).font(ui(12.0, 400.0)).color(p.secondary).single_line());
    if !matches!(commit.files_read, FilesRead::Failed(_)) {
        by = by.child(text("·").font(ui(12.0, 400.0)).color(p.tertiary)).child(text(files_said(n)).font(ui(12.0, 400.0)).color(p.secondary).single_line());
    }
    if commit.added + commit.removed > 0 {
        by = by.child(counts(p, commit.added, commit.removed));
    }
    card = card.child(by);
    if let Some(note) = files_note(commit, n) {
        let mut line = quiet(p, note);
        if let FilesRead::Failed(e) = &commit.files_read {
            line = line.help(e.clone());
        }
        card = card.child(line);
    }
    if let Some(mark) = mark {
        let open_key = open_key(item, commit);
        // The checkbox says a commit is viewed; only a skipped one says so here.
        let mut said = Vec::new();
        if mark == CommitMark::Skipped {
            said.push("Skipped".to_string());
        }
        if fold && n > 0 {
            said.push(format!("{} folded", files_said(n)));
        }
        let mut line = row().min_h(22.0).gap(10.0).center_y();
        if !said.is_empty() {
            line = line.child(text(said.join(" · ")).font(ui(12.0, 400.0)).color(p.secondary).single_line());
        }
        if n > 0 {
            // A commit's files are rows of the list under this card, so this says whether they're
            // there rather than holding them.
            let files = Link::new(if fold { "Show Files" } else { "Hide Files" }).font(ui(12.0, MEDIUM)).on_press(move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                if !s.commits_open.remove(&open_key) {
                    s.commits_open.insert(open_key.clone());
                }
            });
            line = line.child(files.build(&page.look.k).key("fold").role("button").expanded(!fold));
        }
        if !said.is_empty() || n > 0 {
            card = card.child(line);
        }
    }
    el().w_full().pb(if fold { 14.0 } else { 10.0 }).child(card.key(format!("commit-{c}")))
}

/// The checkbox on a commit's header.
fn viewed_box(p: &Pal, item: &MergeRequest, sha: &str, mark: Option<CommitMark>) -> El {
    let (item, sha) = (item.clone(), sha.to_string());
    let on = mark == Some(CommitMark::Viewed);
    let box_ = super::viewed_check(p, on);
    let b = row()
        .key("viewed")
        .role("checkbox")
        .checked(on)
        .label("Viewed")
        .h(24.0)
        .px(7.0)
        .gap(5.0)
        .center_y()
        .radius(6.0)
        .child(box_)
        .child(text("Viewed").font(ui(12.0, MEDIUM)).color(p.secondary).single_line())
        .on_press(move |s: &mut App| toggle_mark(s, &item, &sha, CommitMark::Viewed));
    let tip = Tip::new(if on { "Mark as not viewed" } else { "Mark as viewed and fold the commit" }).command("toggle-viewed");
    reach(p, down_the_page(tip, super::viewed_ground(p, b, on)))
}

/// A file of a commit: its name and kind of change, and its lines. It doesn't fold.
pub(super) fn file_header(p: &Pal, page: &Page, f: usize) -> El {
    let file = &page.files[f];
    let mut name = row().h(36.0).pl(14.0).pr(14.0).gap(8.0).center_y().grow(1.0).shrink().min_w(0.0);
    if file.renamed_file && file.old_path != file.new_path {
        name = name
            .child(text(file.old_path.clone()).font(mono(12.0, 400.0)).color(p.tertiary).single_line().truncate_head().shrink().min_w(0.0))
            .child(text("→").font(ui(12.0, 400.0)).color(p.tertiary));
    }
    name = name.child(super::file_path(p, file.path()));
    if file.new_file {
        name = name.child(chip(p, None, "New", p.green, None, false));
    }
    if file.deleted_file {
        name = name.child(chip(p, None, "Deleted", p.removed, None, false));
    }
    name = name.child(el().grow(1.0)).child(counts(p, file.added, file.removed));
    let head = row()
        .key(format!("commit-file-{f}"))
        .w_full()
        .center_y()
        .fill(p.paper)
        .corners([10.0, 10.0, 0.0, 0.0])
        .border_sides([1.0, 1.0, 0.0, 1.0], p.strong_line)
        .label(file.path().to_string())
        .child(name);
    el().w_full().child(head)
}

// MARK: Keys

/// The commit whose header the reader is at: the one on screen at the top, or the one a jump
/// went to while the tab's end keeps it off the top.
fn here(s: &App, id: &str) -> Option<usize> {
    let spy = s.spies.get(id)?;
    let hunk_commit = spy.hunks.aimed().and_then(|(f, _)| s.store.commits.get(id)?.value()?.owner.get(f).copied());
    hunk_commit.or(spy.commit_aimed).or(spy.commit)
}

/// `[` and `]`, and J and K: the previous or next commit's header at the top, stopping at either
/// end. Above the first commit it's the list. False in file mode, or with nothing open.
pub fn step(s: &mut App, tx: &mut Tx, by: i64) -> bool {
    let Some(id) = s.store.selected_id.clone() else { return false };
    if !on() {
        return false;
    }
    if s.tab(&id) != Tab::Changes {
        if by > 0 {
            go(s, tx, Jump::Tab(Tab::Changes));
        }
        return true;
    }
    let Some(Loadable::Loaded(set)) = s.store.commits.get(&id) else { return true };
    let to = step_file(here(s, &id), by, set.commits.len());
    go(s, tx, Jump::Commit(to));
    true
}

/// V in commit mode: marks the commit the reader is at viewed, or not viewed if it is already.
pub fn toggle_viewed(s: &mut App, id: &str) {
    let Some(item) = s.store.item(id).cloned() else { return };
    let Some(Loadable::Loaded(set)) = s.store.commits.get(id).cloned() else { return };
    let Some(c) = here(s, id).map(|c| c.min(set.commits.len().saturating_sub(1))).filter(|_| !set.commits.is_empty()) else {
        s.store.show("Press ] to go to a commit first.");
        return;
    };
    toggle_mark(s, &item, &set.commits[c].sha, CommitMark::Viewed);
}
