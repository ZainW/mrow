use super::*;
use crate::data::models::{Commit, CommitMark, CommitSet, Cut, FilesRead};
use crate::data::prefs;
use rune_kit::Link;

pub const STILL_LOADING: &str = "This commit’s files are still loading.";

pub fn on() -> bool {
    prefs::read(|p| p.commits_mode)
}

pub const MARKS_WAIT: &str = "Marks wait until all commits have loaded.";

pub(super) fn waiting_strip(s: &App, p: &Pal, id: &str) -> Option<El> {
    s.store.commits.get(id)?.value().filter(|set| on() && set.loading())?;
    Some(super::moved::strip(p, "marks-wait", super::moved::strip_words(p, MARKS_WAIT).a11y_hidden(), el()).role("status").label(MARKS_WAIT))
}

pub(super) fn load(s: &mut App, item: &MergeRequest, again: bool) {
    let on_screen: Vec<String> = crate::ui::windows::on_screen(s).into_iter().map(str::to_string).collect();
    if again {
        s.store.reload_commits(item, &on_screen);
    } else {
        s.store.load_commits_if_needed(item, &on_screen);
    }
}

pub(super) fn fold_key(item: &MergeRequest, set: &CommitSet, f: usize) -> FoldKey {
    FoldKey::in_commit(&item.id, &set.commits[set.owner[f]].sha, &set.files[f].id())
}

fn open_key(item: &MergeRequest, commit: &Commit) -> String {
    format!("{}|{}", item.id, commit.sha)
}

pub(super) fn key_for_file(item: &MergeRequest, set: &CommitSet, f: usize) -> String {
    open_key(item, &set.commits[set.owner[f]])
}

fn folded(s: &App, item: &MergeRequest, set: &CommitSet, c: usize) -> bool {
    let commit = &set.commits[c];
    s.store.commit_mark(item, &commit.sha).is_some() && !s.commits_open.contains(&open_key(item, commit))
}

pub(super) fn folds(s: &App, item: &MergeRequest, set: &CommitSet) -> Vec<bool> {
    (0..set.commits.len()).map(|c| folded(s, item, set, c)).collect()
}

pub(super) fn rows(set: &CommitSet) -> Vec<Row> {
    if set.commits.is_empty() {
        return vec![Row::ModeBar, Row::Empty("No commits.")];
    }
    std::iter::once(Row::CommitHead).chain((0..set.commits.len()).map(Row::CommitEntry)).chain([Row::ListEnd]).collect()
}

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
                diff_view::invalidate_all(s, &item.id);
                if commits {
                    let again = matches!(s.store.commits.get(&item.id), Some(Loadable::Failed(_)))
                        || s.store.commits.get(&item.id).and_then(Loadable::value).is_some_and(|set| set.incomplete());
                    load(s, &item, again);
                }
                diff_view::to_top(s, tx, &item.id);
            }
        })
        .build(k)
}

pub(super) fn mode_bar(page: &Page) -> El {
    let k = &page.look.k;
    col().w_full().px(1.0).pt(6.0).pb(14.0).child(row().h(34.0).px(12.0).center_y().child(mode_switch(k, true)).child(el().grow(1.0)).child(diff_switch(k)))
}

fn set_of(page: &Page) -> &CommitSet {
    page.commits.as_deref().expect("commit rows are drawn for a page with commits")
}

const ENTRY_HEIGHT: f32 = 28.0;

pub(super) fn head(s: &App, p: &Pal, page: &Page) -> El {
    let set = set_of(page);
    let (viewed, skipped) = s.store.commit_counts(&page.item, set);
    let total = set.commits.len();
    let reviewed = viewed + skipped;
    let done = reviewed == total && total > 0;
    let narrow = page.room != Room::Wide;
    let mut said = if narrow { format!("{reviewed}/{total} reviewed") } else { format!("{reviewed} of {total} commits reviewed") };
    if skipped > 0 && !narrow {
        said.push_str(&format!(" · {skipped} skipped"));
    }
    let progress = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .min_w(0.0)
        .child(
            text(said).font(ui(12.0, MEDIUM).features("'tnum' 1")).color(if done { p.green } else { p.secondary }).single_line().truncate().shrink().min_w(0.0),
        )
        .child(progress_bar(p, if total == 0 { 0.0 } else { reviewed as f32 / total as f32 }, if narrow { 36.0 } else { 54.0 }).a11y_hidden());
    let toolbar =
        row().min_h(34.0).px(12.0).gap(if narrow { 8.0 } else { 12.0 }).center_y().flex_wrap().child(mode_switch(&page.look.k, true)).child(progress).child(
            row().grow(1.0).gap(4.0).center_y().justify_end().children(list_toggle(p, page, narrow)).child(if narrow {
                diff_menu(p)
            } else {
                diff_switch(&page.look.k)
            }),
        );
    let edge = list_edge(p, true).child(toolbar);
    if list_hidden(page) {
        return edge;
    }
    let edge = edge.child(el().w_full().px(12.0).pt(4.0).pb(4.0).child(rule(p)));
    match set.cut {
        Some(cut) => edge.child(row().h(26.0).px(12.0).center_y().child(quiet(p, cut_said(cut, total)))),
        None => edge,
    }
}

fn cut_said(cut: Cut, shown: usize) -> String {
    match cut {
        Cut::Newest => format!("Showing the first {shown} commits"),
        Cut::Oldest => format!("Showing the latest {shown} commits"),
    }
}

fn files_note(commit: &Commit, n: usize) -> Option<String> {
    match commit.files_read {
        FilesRead::Whole => None,
        FilesRead::Capped => Some(format!("Showing the first {n} files of this commit")),
        FilesRead::Failed(_) => Some("Couldn’t load this commit’s files".into()),
        FilesRead::Waiting => Some("Loading this commit’s files…".into()),
    }
}

fn quiet(p: &Pal, said: String) -> El {
    text(said).font(ui(12.0, 400.0)).color(p.tertiary).single_line()
}

fn files_said(n: usize) -> String {
    if n == 1 { "1 file".to_string() } else { format!("{n} files") }
}

fn cell(width: f32, child: El) -> El {
    row().w(width).justify_end().center_y().child(child)
}

fn mark_of(p: &Pal, mark: Option<CommitMark>, ink: rune::Color) -> El {
    match mark {
        Some(CommitMark::Viewed) => viewed_mark(p, Viewed::Yes, ink),
        _ => viewed_mark(p, Viewed::No, ink),
    }
}

fn skip_label(mark: Option<CommitMark>) -> &'static str {
    if mark == Some(CommitMark::Skipped) { "Unskip" } else { "Skip" }
}

fn title_of(p: &Pal, commit: &Commit, mark: Option<CommitMark>, size: f32, weight: f32) -> El {
    let quiet = mark.is_some();
    let t = text(commit.title.clone()).font(ui(size, weight)).color(if quiet { p.tertiary } else { p.text });
    if mark == Some(CommitMark::Skipped) { t.strike(0, commit.title.len(), None) } else { t }
}

fn toggle_mark(s: &mut App, item: &MergeRequest, sha: &str, want: CommitMark) {
    let now = (s.store.commit_mark(item, sha) != Some(want)).then_some(want);
    if !s.store.set_commit_mark(item, sha, now) {
        s.store.show(MARKS_WAIT);
        return;
    }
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

pub(super) fn entry(s: &App, p: &Pal, page: &Page, c: usize) -> El {
    let set = set_of(page);
    let item = &page.item;
    let commit = &set.commits[c];
    let mark = s.store.commit_mark(item, &commit.sha);
    let waiting = matches!(commit.files_read, FilesRead::Waiting);
    let dim = if mark.is_some() { 0.6 } else { 1.0 };
    let files = match commit.files_read {
        FilesRead::Whole => files_said(set.spans[c].len()),
        FilesRead::Capped => format!("{}+ files", set.spans[c].len()),
        FilesRead::Failed(_) | FilesRead::Waiting => String::new(),
    };
    let label = if waiting { format!("{}, {}, loading", commit.short(), commit.title) } else { format!("{}, {}", commit.short(), commit.title) };
    let counts = if waiting { cell(104.0, quiet(p, "Loading…".into())) } else { cell(104.0, count_columns(p, commit.added, commit.removed).opacity(dim)) };
    let skip = if waiting { cell(46.0, el()) } else { cell(46.0, skip_button(p, item, &commit.sha, mark)) };
    let id = item.id.clone();
    let row = row()
        .key(format!("commit-entry-{c}"))
        .role("button")
        .label(label)
        .h(ENTRY_HEIGHT)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .hover(p.hover)
        .child(mark_of(p, mark, p.well))
        .child(text(commit.short().to_string()).font(mono(12.0, 400.0)).color(p.tertiary).single_line().w(58.0))
        .child(title_of(p, commit, mark, 12.0, 400.0).single_line().truncate().grow(1.0).shrink().min_w(0.0).help_when_truncated(commit.title.clone()))
        .children((page.room == Room::Wide).then(|| avatar(s, p, &commit.author, 16.0).opacity(dim)))
        .children((page.room == Room::Wide).then(|| text(relative(commit.authored_at)).font(ui(12.0, 400.0)).color(p.tertiary).single_line().w(88.0)))
        .children((page.room == Room::Wide).then(|| cell(54.0, text(files).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.tertiary).single_line())))
        .child(counts)
        .child(skip)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            let still = s.store.commits.get(&id).and_then(Loadable::value).is_some_and(|set| c >= set.stands());
            if still {
                s.store.show(STILL_LOADING);
                return;
            }
            go(s, tx, Jump::Commit(Some(c)));
        });
    list_edge(p, false).child(row)
}

pub(super) fn section(s: &App, p: &Pal, page: &Page, c: usize) -> El {
    let set = set_of(page);
    let item = &page.item;
    let commit = &set.commits[c];
    let mark = s.store.commit_mark(item, &commit.sha);
    let fold = folded(s, item, set, c);
    let waiting = matches!(commit.files_read, FilesRead::Waiting);
    let n = set.spans[c].len();
    let mut top = row().w_full().gap(10.0).center_y().child(chip(p, None, commit.short(), p.secondary, None, true));
    top = top.child(title_of(p, commit, mark, 14.0, SEMIBOLD).wrap().selectable(true).selection_style(p.quiet_selection()).grow(1.0).shrink().min_w(0.0));
    if !waiting {
        top = top.child(viewed_box(p, &item.clone(), &commit.sha, mark)).child(skip_button(p, item, &commit.sha, mark));
    }
    let mut card = col().w_full().gap(10.0).px(14.0).py(12.0).fill(p.paper).selection_group(true).child(top);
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
    if matches!(commit.files_read, FilesRead::Whole | FilesRead::Capped) {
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
    card.key(format!("commit-{c}"))
}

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
    name = name.child(el().grow(1.0)).child(if file.missing { super::missing_label(p, page) } else { counts(p, file.added, file.removed) });
    row().key(format!("commit-file-{f}")).w_full().center_y().fill(p.paper).label(file.path().to_string()).child(name)
}

pub(super) fn here(s: &App, id: &str) -> Option<usize> {
    let spy = s.spies.get(id)?;
    let own = spy.tops[usize::from(s.windows.here().is_some())];
    let early = s.store.commits.get(id).and_then(Loadable::value).is_some_and(|set| set.early);
    if own.is_none() && (early || prefs::read(|p| p.experimental_commits_while_loading)) {
        return None;
    }
    let hunk_commit = hunks::aimed(s, id).and_then(|(f, _)| s.store.commits.get(id)?.value()?.owner.get(f).copied());
    hunk_commit.or(spy.commit_aimed).or(if spy.landed.is_some() { own } else { spy.commit })
}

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
    let to = step_file(here(s, &id), by, set.stands());
    go(s, tx, Jump::Commit(to));
    true
}

pub fn toggle_viewed(s: &mut App, id: &str) {
    let Some(item) = s.store.item(id).cloned() else { return };
    let Some(Loadable::Loaded(set)) = s.store.commits.get(id).cloned() else { return };
    let strict = diff_view::strict(s, id);
    let c = if strict {
        let Some(c) = diff_view::current_commit(s, id) else { return };
        c
    } else if let Some(c) = here(s, id).map(|c| c.min(set.commits.len().saturating_sub(1))).filter(|_| !set.commits.is_empty()) {
        c
    } else {
        s.store.show("Press ] to go to a commit first.");
        return;
    };
    let commit = &set.commits[c];
    if matches!(commit.files_read, FilesRead::Waiting) {
        s.store.show(STILL_LOADING);
        return;
    }
    toggle_mark(s, &item, &commit.sha, CommitMark::Viewed);
    if strict {
        diff_view::invalidate(s, id);
    }
}
