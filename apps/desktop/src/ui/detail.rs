//! A merge request on its card: a bar of tabs, and one tab's page under it. Overview is the ask
//! (its header), the description and where the review stands; Changes lists the files, then
//! each file's lines with the threads on them; Conversation is every thread, then the comment
//! box. One of my own ends its overview with what's left before it merges instead. Approve is in
//! the bar on every tab, so approving never takes a scroll.
//!
//! Each tab is a virtualized list in its own scroll view, so only the rows on screen are built:
//! a diff of thousands of lines costs what a screenful does. All three stay mounted, the other
//! two hidden rather than unmounted, because Rune drops a scroll view's offset and its rows'
//! measured heights once it leaves the tree: kept, each tab is where it was left when it shows.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::{DefaultHasher, Entry};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use rune::text::Span;
use rune::{El, GrowthSpec, PointerPress, PopupAnchor, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, icon, rich, row, text};
use rune_kit::headless::{TabItem, Tabs};
use rune_kit::{Callout, Kit, Placement, SegmentedControl, Skeleton, Spinner};

use crate::app::{App, DraftKey};
use crate::data::diff::{DiffLine, DiffMode, Gap, Item, LineKind, REVEAL_STEP, Reveal};
use crate::data::file_category::{Filtered, Hide};
use crate::data::file_tree::FileTree;
use crate::data::models::{CommitSet, Discussion, FileDiff, MergeRequest, Note, PipelineStatus, ReviewState, Verdict};
use crate::data::prefs;
use crate::data::store::{Loadable, Viewed, relative};
use crate::ui::components::{
    Chrome, ChromeButton, action_button, action_button_waiting, action_icon_button, action_icon_button_waiting, avatar, chip, comment_count, filled_mark, keys,
    long_date, month_day, pipeline_dot, progress_bar, reach, reach_within, rule, state_icon, writing_area,
};
use crate::ui::diff;
use crate::ui::icons as I;
use crate::ui::markdown::{self, Doc};
use crate::ui::overlay::{Arrival, Panel};
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, READING_WIDTH, SEMIBOLD, mono, serif, ui};
use crate::ui::tips::{Tip, Tipped};
use crate::ui::{Look, actions, look};

mod commits;
pub(crate) mod destination;
mod exports;
pub mod files;
mod filter;
pub(crate) mod find;
pub(crate) mod guide;
pub(crate) mod history;
pub(crate) mod hunks;
pub(crate) mod image_diff;
pub(crate) mod kit_diff;
mod moved;
pub(crate) mod outbox;
pub(crate) mod ranges;
pub(crate) mod since;
mod threads;
pub(crate) mod unplaced;
mod walk;

/// Files longer than this wait for a click before their lines are drawn.
pub const LARGE_FILE: usize = 400;
/// The Changes tab's column; the others keep the reading measure.
const PAGE_WIDTH: f32 = 1100.0;
const CHANGES_INSET: f32 = 18.0;
const CHANGES_TOP: f32 = 16.0;
/// Where a tab's page starts: the room above its first row.
const PAGE_TOP: f32 = 34.0;
/// How far under the top of the Changes tab a jump to a thread's line puts it, so the lines
/// before it show too.
const LINE_ROOM: f32 = 96.0;
/// The narrowest card whose bar has room for Approve written out beside the tabs, the forge's
/// icon and a busy line. A narrower one has its tabs closer together, Revoke for Revoke
/// Approval, and the busy spinner without its line (which becomes its tip).
const BAR_ROOM: f32 = 760.0;
/// The narrowest card whose bar still fits that: the tabs, the busy spinner, the forge's icon and
/// Approve written out. A narrower one (the window at its minimum, or the Ask panel open in a
/// small window) leaves the way out to the window's toolbar and shows Approve as its icon.
const TIGHT_ROOM: f32 = 520.0;
/// The narrowest card whose bar still fits the three tabs beside More, Review and Approve as
/// icons. A narrower one (Ask open in a 900-point window) is a sliver: its tabs stand closer
/// still and More's items move to the window's own More menu, before any tab is cut.
const SLIVER_ROOM: f32 = 400.0;

/// The tabs of a merge request's card, in the bar's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Overview,
    Changes,
    Conversation,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Overview, Tab::Changes, Tab::Conversation];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Changes => "Changes",
            Tab::Conversation => "Conversation",
        }
    }

    /// The key of the tab's list of rows, the scope its rows are found in.
    fn list_key(self) -> &'static str {
        match self {
            Tab::Overview => "overview-rows",
            Tab::Changes => "changes-rows",
            Tab::Conversation => "conversation-rows",
        }
    }
}

/// The key of a merge request's scroll view on `tab`.
pub fn scroll_key(id: &str, tab: Tab) -> String {
    format!("{}-{id}", tab.list_key())
}

/// Where a jump lands: a tab where it was left, or a place on one.
#[derive(Clone, Debug, PartialEq)]
pub enum Jump {
    Tab(Tab),
    /// A file's header at the top of the Changes tab; none is the tab's own top.
    File(Option<usize>),
    /// A commit's header at the top of the Changes tab in commit mode; none is the tab's own top.
    Commit(Option<usize>),
    /// A hunk header, indexed in the files and lines of the current Changes view.
    Hunk(usize, usize),
    /// The diff line a thread (by its id) is on, in the Changes tab.
    Line(String),
    /// A thread, by its id, in the Conversation tab.
    Thread(String),
    /// The comment box at the end of the conversation, with the caret in it.
    Composer,
}

impl Jump {
    fn tab(&self) -> Tab {
        match self {
            Jump::Tab(tab) => *tab,
            Jump::File(_) | Jump::Commit(_) | Jump::Hunk(..) | Jump::Line(_) => Tab::Changes,
            Jump::Thread(_) | Jump::Composer => Tab::Conversation,
        }
    }
}

/// Where the reader is in a merge request, from what its Changes and Conversation tabs show, for
/// the keys that move through it: J and K by file, H and L by hunk, N and P by thread.
#[derive(Clone, Debug, Default)]
pub struct Spy {
    hunks: hunks::Cursor,
    /// The file the first row on screen belongs to; none above the first file.
    top: Option<usize>,
    /// The tab shows its end.
    bottom: bool,
    /// The file the last jump went to, kept while the tab's end stops it reaching the top.
    aimed: Option<usize>,
    /// The file a jump put the reader on, marked on its header until they scroll off it.
    file: Option<Picked<usize>>,
    /// In commit mode, the commit the first row on screen belongs to, and the one the last jump went to.
    commit: Option<usize>,
    commit_aimed: Option<usize>,
    /// Where the first row on screen sits, in the order N and P go: on Changes and on Conversation.
    first: [(usize, usize); 2],
    /// The thread N or P went to on Changes and on Conversation, marked while it's on screen.
    thread: [Option<Picked<String>>; 2],
}

/// A file or thread the keyboard went to, and the row it's on. It stays picked until that row
/// has shown and then scrolled away, so a jump still on its way there doesn't lose it.
#[derive(Clone, Debug)]
struct Picked<T> {
    what: T,
    row: Row,
    shown: bool,
}

impl<T> Picked<T> {
    fn new(what: T, row: Row) -> Self {
        Picked { what, row, shown: false }
    }

    /// Notes whether its row is among those on screen; false once it has shown and gone.
    fn stays(&mut self, on_screen: &[Row]) -> bool {
        let here = on_screen.contains(&self.row);
        self.shown |= here;
        here || !self.shown
    }
}

/// Which of a spy's pair a tab uses; the overview has none of its own.
fn slot(tab: Tab) -> usize {
    if tab == Tab::Changes { 0 } else { 1 }
}

/// Where N or P goes in `order`, each thread's place on a tab and its index, in the tab's order:
/// the next or previous after the thread `on` (its own place), or with none picked, the first at
/// or under `top`, the first row on screen, or the last above it. None past either end.
fn thread_after(order: &[((usize, usize), usize)], on: Option<((usize, usize), usize)>, top: (usize, usize), forward: bool) -> Option<usize> {
    let found = match (on, forward) {
        (Some(at), true) => order.iter().find(|&&o| o > at),
        (Some(at), false) => order.iter().rev().find(|&&o| o < at),
        (None, true) => order.iter().find(|&&(k, _)| k >= top),
        (None, false) => order.iter().rev().find(|&&(k, _)| k < top),
    };
    found.map(|&(_, t)| t)
}

/// The file V goes on to after `from`: the next one not viewed, then from the first.
fn next_unviewed(viewed: &[bool], from: usize) -> Option<usize> {
    (from + 1..viewed.len()).chain(0..from.min(viewed.len())).find(|&f| !viewed[f])
}

/// Where row `i` of the changes sits in the order of their rows, (file, `Item::place`): a row
/// between lines counts as the line after it.
fn diff_place(rows: &[Row], i: usize) -> (usize, usize) {
    for row in rows.iter().skip(i) {
        match row {
            Row::Line(f, l) => return (*f, *l),
            Row::Merged(f, old, new) => return (*f, Item::Merged { old: *old, new: *new }.place()),
            Row::Split(f, old, new) => return (*f, Item::Pair(*old, *new).place()),
            Row::Gap(f, gap) => return (*f, gap.at),
            Row::FileHeader(f) | Row::Exports(f) | Row::Export(f, _) | Row::Notice(f, ..) | Row::Picture(f) | Row::Top(f) => return (*f, 0),
            Row::Footer(f) => return (*f, usize::MAX),
            Row::Shown(..) => {}
            _ => return (0, 0),
        }
    }
    (usize::MAX, 0)
}

/// Where row `i` of the conversation sits in the order of its threads.
fn talk_place(rows: &[Row], i: usize) -> (usize, usize) {
    match rows.get(i) {
        Some(Row::Thread(t)) => (*t, 0),
        Some(Row::Composer) => (usize::MAX, 0),
        _ => (0, 0),
    }
}

/// The file `by` files on from `from`, in a list of `files`, stopping at either end. None is the
/// top of the tab, before the first file.
fn step_file(from: Option<usize>, by: i64, files: usize) -> Option<usize> {
    let at = from.map_or(0, |f| f.min(files.saturating_sub(1)) as i64 + 1);
    match (at + by).clamp(0, files as i64) {
        0 => None,
        i => Some(i as usize - 1),
    }
}

/// The file `by` files on from `from` among those `shown` (by index in all the request's), as
/// `step_file` does. A `from` that isn't shown, a file a jump revealed that the filter hides
/// again, sits between its neighbours: J goes to the first file shown after it and K to the last
/// shown before it.
fn step_shown(shown: &[usize], from: Option<usize>, by: i64) -> Option<usize> {
    let Some(f) = from else { return step_file(None, by, shown.len()).map(|i| shown[i]) };
    match shown.binary_search(&f) {
        Ok(at) => step_file(Some(at), by, shown.len()).map(|i| shown[i]),
        Err(before) => {
            let to = if by > 0 { before as i64 + by - 1 } else { before as i64 + by };
            usize::try_from(to).ok().and_then(|i| shown.get(i.min(shown.len().saturating_sub(1)))).copied()
        }
    }
}

/// `step_file` over all `files` when the filter hides none (`shown` is None), and `step_shown`
/// over the files it leaves when it hides some.
fn step_to(shown: Option<&[usize]>, files: usize, from: Option<usize>, by: i64) -> Option<usize> {
    match shown {
        Some(shown) => step_shown(shown, from, by),
        None => step_file(from, by, files),
    }
}

/// One row of a tab's page.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Header,
    Description,
    /// Where the review stands and where to start; on my own, what's left before it merges.
    Standing,
    Loading,
    Failed(String),
    Empty(&'static str),
    /// "Since your review", on a return visit after a push: how much there is to revisit.
    SinceHead,
    /// In place of the card when nothing can be compared: one quiet line.
    SinceNote,
    /// The file list's first row: how many files I've viewed.
    ListHead,
    /// In commit mode: the switch alone, over a list that isn't there yet.
    ModeBar,
    /// The commit list's first row, its commit rows, and a commit's header and files in the diff under it.
    CommitHead,
    CommitEntry(usize),
    CommitSection(usize),
    CommitFile(usize),
    /// A folder of the file list, by its index in the page's `FileTree`.
    Folder(usize),
    /// A file's row in the file list.
    Entry(usize),
    /// In place of the file list when the quick filter hides every file.
    AllHidden,
    /// In place of it when the experimental filter's words are in no file's path.
    NoMatch,
    ListEnd,
    FileHeader(usize),
    Exports(usize),
    Export(usize, usize),
    Notice(usize, String, bool),
    /// A changed picture's two versions compared (experimental), in place of a notice that
    /// there's nothing to show, or over an SVG's lines.
    Picture(usize),
    Top(usize),
    Line(usize, usize),
    /// Inline: a removed line and the added line that replaced it, as one row.
    Merged(usize, usize, usize),
    /// Split: the old line and the new one side by side, either missing; a line both sides share
    /// has the same index on both.
    Split(usize, Option<usize>, Option<usize>),
    Footer(usize),
    Thread(usize),
    Composer,
    /// Unchanged lines a file's diff leaves out, with the ways to show them.
    Gap(usize, Gap),
    /// One of those lines, shown: its file, and its numbers on the new and old sides.
    Shown(usize, i64, i64),
    /// The pipeline's jobs (GitHub's checks), on the overview.
    Pipeline,
}

impl Row {
    /// The file a row of the changes belongs to.
    fn file(&self) -> Option<usize> {
        match self {
            Row::FileHeader(f)
            | Row::Exports(f)
            | Row::Export(f, _)
            | Row::CommitFile(f)
            | Row::Notice(f, ..)
            | Row::Picture(f)
            | Row::Top(f)
            | Row::Line(f, _)
            | Row::Merged(f, ..)
            | Row::Split(f, ..)
            | Row::Footer(f)
            | Row::Gap(f, _)
            | Row::Shown(f, ..) => Some(*f),
            _ => None,
        }
    }

    fn key(&self, files: &[FileDiff], threads: &[Discussion]) -> String {
        match self {
            Row::Header => "header".into(),
            Row::Description => "description".into(),
            Row::Standing => "standing".into(),
            Row::Loading => "loading".into(),
            Row::Failed(_) => "failed".into(),
            Row::Empty(_) => "empty".into(),
            Row::SinceHead => "since-review".into(),
            Row::SinceNote => "since-note".into(),
            Row::ListHead => "files".into(),
            Row::ModeBar => "mode".into(),
            Row::CommitHead => "commits".into(),
            Row::CommitEntry(c) => format!("commit-entry:{c}"),
            Row::CommitSection(c) => format!("commit:{c}"),
            Row::CommitFile(f) => format!("commit-file:{}", files[*f].id()),
            Row::Folder(d) => format!("folder:{d}"),
            Row::Entry(f) => format!("entry:{}", files[*f].id()),
            Row::AllHidden => "all-hidden".into(),
            Row::NoMatch => "files-none".into(),
            Row::ListEnd => "files-end".into(),
            Row::FileHeader(f) => format!("file:{}", files[*f].id()),
            Row::Exports(f) => format!("exports:{}", files[*f].id()),
            Row::Export(f, l) => format!("export:{f}:{l}"),
            Row::Notice(f, ..) => format!("notice:{}", files[*f].id()),
            Row::Picture(f) => format!("picture:{}", files[*f].id()),
            Row::Top(f) => format!("top:{}", files[*f].id()),
            Row::Line(f, l) => format!("line:{f}:{l}"),
            // Keyed by the added line, so a jump to a thread on either lands on the row.
            Row::Merged(f, _, new) => format!("line:{f}:{new}"),
            Row::Split(f, old, new) => format!("line:{f}:{}", new.or(*old).unwrap_or(0)),
            Row::Footer(f) => format!("footer:{}", files[*f].id()),
            Row::Thread(t) => format!("thread:{}", threads[*t].id),
            Row::Composer => "composer".into(),
            Row::Gap(f, gap) => format!("gap:{}:{}", files[*f].id(), gap.new_start),
            Row::Shown(f, new, _) => format!("shown:{}:{new}", files[*f].id()),
            Row::Pipeline => "pipeline".into(),
        }
    }
}

/// Everything a row needs that isn't on `App`, worked out once per frame and shared by the tabs.
#[derive(Clone)]
struct Page {
    room: Room,
    item: MergeRequest,
    files: Rc<Vec<FileDiff>>,
    /// The files by folder, for the file list.
    tree: Rc<FileTree>,
    /// The changes arrived (possibly with no files), and the threads.
    changes: bool,
    talk: bool,
    threads: Rc<Vec<Discussion>>,
    placed: Rc<Placed>,
    steps: Rc<guide::Steps>,
    /// Changes lists the files in the reading order rather than the forge's tree.
    ordered: bool,
    since: Option<Rc<crate::data::since::Since>>,
    /// A thread has a note written since I last looked.
    fresh: bool,
    look: Rc<Look>,
    /// I opened it: its overview ends with what's left before it merges, and nobody approves it.
    mine: bool,
    /// In commit mode, the commits whose files `files` is; the threads aren't placed on them.
    commits: Option<Rc<CommitSet>>,
    code: CodeRows,
    /// Which of `files` the quick filter hides, and what it offers to hide.
    filter: Rc<Filtered>,
    /// Which of `files` the experimental filter's words keep in the list, while it narrows it.
    kept: Option<Rc<Vec<bool>>>,
}

/// Shared measurements and text for drawing and copying the code rows.
#[derive(Clone)]
struct CodeRows {
    hunks: Rc<Vec<(usize, hunks::Place)>>,
    /// Changes whenever the lines the rows show do, which lets go of a selection over them.
    revision: u64,
    /// The texts of the files with lines shown from their gaps, by file.
    shown: Rc<HashMap<usize, Rc<Vec<String>>>>,
    /// How many digits each file's line numbers take.
    digits: Rc<Vec<usize>>,
}

impl Page {
    /// The Changes tab's page in commit mode: the commits' files in place of the request's.
    fn with_commits(&self, set: Rc<CommitSet>) -> Page {
        Page {
            room: self.room,
            item: self.item.clone(),
            files: set.files.clone(),
            tree: self.tree.clone(),
            changes: true,
            talk: self.talk,
            threads: Rc::default(),
            placed: Rc::default(),
            steps: Rc::default(),
            ordered: false,
            since: self.since.clone(),
            fresh: self.fresh,
            look: self.look.clone(),
            mine: self.mine,
            filter: Rc::new(Filtered::off(set.files.len())),
            commits: Some(set),
            code: self.code.clone(),
            kept: None,
        }
    }

    /// What remembers a large file's lines were asked for.
    fn expand_key(&self, s: &App, f: usize) -> String {
        match &self.commits {
            Some(set) => commits::expand_key(&self.item, set, f),
            None => s.fold_key(&self.item.id, &self.files[f].id()),
        }
    }
}

/// How much room a card's bar has for its buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Room {
    /// Icons alone, and no way out to the forge: the window's toolbar has one.
    Tight,
    /// The forge's icon, Revoke for Revoke Approval.
    Narrow,
    /// Everything written out.
    #[default]
    Wide,
}

/// The room in the bar of a card `[x, y, w, h]`.
pub fn room([_, _, w, _]: [f32; 4]) -> Room {
    if w < TIGHT_ROOM {
        Room::Tight
    } else if w < BAR_ROOM {
        Room::Narrow
    } else {
        Room::Wide
    }
}

/// Whether the card is a sliver: narrower than `SLIVER_ROOM`.
fn sliver(s: &App) -> bool {
    s.card_width.get() < SLIVER_ROOM
}

/// Whether the bar of `item`'s card leaves its More to the window's More menu: on a sliver of a
/// card, for a request that isn't mine (mine has no Approve, so its More has the room).
pub fn more_in_overflow(s: &App, item: &MergeRequest) -> bool {
    sliver(s) && !s.store.is_mine(item) && crate::ui::menus::snoozes(s, item)
}

/// The card of `item`: the bar, drawn for the `room` it has, and the open tab's page under it.
pub fn detail(s: &App, p: &Pal, _k: &Kit, item: &MergeRequest, room: Room) -> El {
    let look = look(p.dark);
    let store = &s.store;
    let diffs = store.diffs.get(&item.id);
    let talk = store.discussions.get(&item.id);
    let files: Rc<Vec<FileDiff>> = diffs.and_then(Loadable::value).cloned().unwrap_or_default();
    let threads: Rc<Vec<Discussion>> = talk.and_then(Loadable::value).cloned().unwrap_or_default();
    let head = store.diff_refs.get(&item.id).map(|r| r.head_sha.clone());
    let commits = commits::on().then(|| store.commits.get(&item.id).cloned().unwrap_or(Loadable::Loading));
    let active = store.review_files(&item.id);
    let scoped = store.scoped(&item.id);
    let lists = page_rows(s, item, active, talk, head, commits.as_ref());
    let mine = store.is_mine(item);
    let page = Rc::new(Page {
        room,
        item: item.clone(),
        files,
        tree: lists.tree.clone(),
        changes: matches!(diffs, Some(Loadable::Loaded(_))),
        talk: matches!(talk, Some(Loadable::Loaded(_))),
        threads,
        placed: lists.conversation.clone(),
        steps: lists.steps.clone(),
        ordered: lists.ordered,
        since: lists.since.clone(),
        fresh: lists.fresh,
        look,
        mine,
        commits: None,
        code: lists.code.clone(),
        filter: lists.filter.clone(),
        kept: lists.kept.clone(),
    });
    // In commit mode the Changes tab draws the commits' files, and the other tabs the request's.
    let changes_page = match commits {
        Some(Loadable::Loaded(set)) => Rc::new(page.with_commits(set)),
        _ if scoped => {
            Rc::new(Page { files: active.and_then(Loadable::value).unwrap().clone(), placed: lists.placed.clone(), threads: Rc::default(), ..(*page).clone() })
        }
        _ => page.clone(),
    };
    let open = s.tab(&item.id);
    let filter_status = (open == Tab::Changes).then(|| filter::status(&page.look.p, &changes_page)).flatten();
    let mut overview = if page.since.is_some() || (guide::guided(s, item) && !page.files.is_empty()) {
        vec![Row::Header, Row::Standing, Row::Description]
    } else {
        vec![Row::Header, Row::Description, Row::Standing]
    };
    if crate::ui::pipeline::shows(s, item) {
        overview.push(Row::Pipeline);
    }
    let overview = Rc::new(overview);
    let overview_keys = Rc::new(overview.iter().map(|r| r.key(&page.files, &page.threads)).collect::<Vec<_>>());
    let pages = col()
        .key("pages")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(tab_page(s, &page, Tab::Overview, (overview_keys, overview, None), open))
        // Experimental: Rune's diff view draws the files' lines, under Mrow's own file list.
        .child(match kit_diff::page(s, &changes_page, &lists, open) {
            Some(changes) => changes,
            None => tab_page(s, &changes_page, Tab::Changes, (lists.keys, lists.rows, Some(lists.version)), open),
        })
        .child(tab_page(s, &page, Tab::Conversation, (lists.talk_keys, lists.talk_rows, Some(lists.version)), open));
    let mut review = col().key("review").w_full().h_full().min_h(0.0).child(bar(s, &page, open, room));
    if let Some(notice) = moved::notice(s, &page.look.p, &page) {
        review = review.child(notice);
    }
    review = review.children(unplaced::notices(s, &page.look.p, &page.item));
    if let Some(status) = filter_status {
        review = review.child(status);
    }
    let review = review.child(pages);
    // Over the page, out of its flow: opening it moves nothing.
    match find::bar(s, &page, open, room) {
        Some(bar) => review.child(bar),
        None => review,
    }
}

/// What row `i` of the changes has to copy.
fn code_of(page: &Page, rows: &[Row], split: bool, i: usize) -> diff::Code {
    let (f, item) = match rows.get(i) {
        Some(&Row::Line(f, l)) => (f, Item::Line(l)),
        Some(&Row::Merged(f, old, new)) => (f, Item::Merged { old, new }),
        Some(&Row::Split(f, old, new)) => (f, Item::Pair(old, new)),
        Some(&Row::Shown(f, new, _)) => {
            let line = page.code.shown.get(&f).and_then(|lines| lines.get((new - 1).max(0) as usize)).cloned().unwrap_or_default();
            return if split { diff::Code::Split(Some(line.clone()), Some(line)) } else { diff::Code::One(line) };
        }
        _ => return diff::Code::None,
    };
    diff::code(&page.files[f], item)
}

/// A tab's rows, their keys, and for a long list the version those keys go with.
type Rows = (Rc<Vec<String>>, Rc<Vec<Row>>, Option<u64>);

/// The room under a page's last row.
const PAGE_BOTTOM: f32 = 60.0;
/// A row of the file list, a file's or a folder's.
const LIST_ROW: f32 = 26.0;
/// A file's header over its diff, and the space under one that's folded or under a file's foot.
const FILE_HEAD: f32 = 36.0;
const CARD_GAP: f32 = 14.0;
/// The file list's toolbar, and the row of chips under it with its hairline: the chips have
/// that row only where the toolbar has no room for them (`chips_on_toolbar`).
const LIST_TOOLBAR: f32 = 34.0;
const LIST_CHIPS: f32 = 43.0;
/// The toolbar's two switches as the kit draws them, Files and Commits and the diff's three
/// views, rounded up; and between the toolbar's things in the Wide room.
const MODE_SWITCH: f32 = 157.0;
const DIFF_SWITCH: f32 = 205.0;
const TOOLBAR_GAP: f32 = 12.0;
/// The viewed count's bar in the Wide room, and the gap before it.
const PROGRESS_BAR: f32 = 54.0;
const PROGRESS_GAP: f32 = 8.0;

/// How tall row `i` of the changes is taken to be before it's built, so a long page is as long
/// as it will turn out and the scroller doesn't jump as rows are measured. None where a row's
/// height isn't known without building it: the list's default stands in.
fn row_estimate(s: &App, page: &Page, rows: &[Row], i: usize) -> Option<f32> {
    match &rows[i] {
        row @ (Row::SinceHead | Row::SinceNote) => since::estimate(page, row),
        Row::ListHead => Some(list_head_height(s, page)),
        Row::ModeBar => Some(6.0 + LIST_TOOLBAR + CARD_GAP),
        Row::CommitHead => Some(commits::head_height(page)),
        Row::CommitEntry(_) => Some(commits::ENTRY_HEIGHT),
        Row::Folder(_) | Row::Entry(_) => Some(LIST_ROW),
        Row::ListEnd => Some(6.0 + CARD_GAP),
        Row::FileHeader(f) => Some(file_header_height(s, page, *f)),
        Row::CommitFile(_) => Some(FILE_HEAD),
        Row::Top(_) => Some(4.0),
        Row::Footer(_) => Some(10.0 + CARD_GAP),
        Row::Line(f, l) if page.files[*f].lines[*l].kind == LineKind::Hunk => Some(diff::HUNK_HEIGHT),
        Row::Exports(_) => Some(exports::HEAD_HEIGHT),
        Row::Export(..) => Some(exports::ITEM_HEIGHT),
        row @ (Row::Line(..) | Row::Merged(..) | Row::Split(..)) => threads::estimate(s, page, row).or(Some(CODE_LINE)),
        Row::Shown(..) => Some(CODE_LINE),
        _ => None,
    }
}

/// A line of a diff with nothing under it. Most of a long page is these: at the list's default
/// of 22 a ten-thousand-line diff would be taken for twenty thousand points longer than it is.
const CODE_LINE: f32 = 20.0;

/// The file list's head as `list_head` builds it: its toolbar, then the lines and chips under it.
fn list_head_height(s: &App, page: &Page) -> f32 {
    let mut height = 6.0 + LIST_TOOLBAR;
    if guide::local_tools(s, &page.item) {
        height += guide::TOOLBAR_HEIGHT;
    }
    if guide::shows_order_line(s, page) {
        height += guide::ORDER_LINE_HEIGHT;
    }
    if filter::shows_bar(page) && chips_on_toolbar(s, page).is_none() {
        height += LIST_CHIPS;
    }
    height
}

/// "1 of 4 viewed", and the count itself.
fn viewed_status(s: &App, page: &Page, compact: bool) -> (usize, String) {
    let files = &page.files;
    let viewed = if s.store.scoped(&page.item.id) { s.store.scoped_marks.len() } else { s.store.viewed_count(files, &page.item) };
    (viewed, if compact { format!("{viewed}/{} viewed", files.len()) } else { format!("{viewed} of {} viewed", files.len()) })
}

fn status_font() -> rune::TextStyle {
    ui(12.0, MEDIUM).features("'tnum' 1")
}

/// Where the quick filter's chips go when they aren't in a row of their own.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum OnToolbar {
    /// Beside everything the toolbar holds.
    Whole,
    /// With the toolbar drawn as a narrow card's is: the viewed count without its bar, and the
    /// reading order's menu as the one word.
    Tight,
}

/// Whether the quick filter's chips go on the file list's toolbar, and how: in the Wide room,
/// while what the toolbar holds leaves them the width they measure, drawn whole or, failing
/// that, tight. Then the list starts a row higher, and so does the code. `list_head` draws by
/// it and `list_head_height` counts by it.
fn chips_on_toolbar(s: &App, page: &Page) -> Option<OnToolbar> {
    if page.room != Room::Wide || !filter::shows_bar(page) {
        return None;
    }
    // The toolbar inside the list's card: the page's column, its two edges, its padding.
    let room = (s.card_width.get() - 2.0 * CHANGES_INSET).min(PAGE_WIDTH) - 2.0 - 2.0 * 12.0;
    let measure = |words: &str, font: rune::TextStyle| rune::text::measure(words, &[], font, None).0;
    let mut held = MODE_SWITCH + TOOLBAR_GAP + measure(&viewed_status(s, page, false).1, status_font()) + TOOLBAR_GAP + DIFF_SWITCH;
    if files::on() && !page.files.is_empty() {
        held += files::FIELD_WIDTH + TOOLBAR_GAP;
    }
    held += filter::chips_width(page) + TOOLBAR_GAP;
    let menu = |short| guide::order_menu_width(s, page, short).filter(|_| since::marks_files(page.since.as_deref())).map_or(0.0, |menu| menu + 4.0);
    if held + PROGRESS_GAP + PROGRESS_BAR + menu(false) <= room {
        Some(OnToolbar::Whole)
    } else if held + menu(true) <= room {
        Some(OnToolbar::Tight)
    } else {
        None
    }
}

/// A file's header as `file_header` builds it: folded it stands apart from the next; open, an
/// author's note for it goes under it, taken at one line of words.
fn file_header_height(s: &App, page: &Page, f: usize) -> f32 {
    let file = &page.files[f];
    if s.is_collapsed(&page.item, &file.id()) {
        return FILE_HEAD + CARD_GAP;
    }
    let noted = guide::guided(s, &page.item) && page.steps.get(file.path()).is_some_and(|(_, note)| !note.is_empty());
    // The hairline under the note, between it and the exports' band.
    let ruled = noted && !crate::data::exports::by_file(&page.files)[f].is_empty();
    FILE_HEAD + if noted { AUTHORS_NOTE } else { 0.0 } + if ruled { BAND_RULE } else { 0.0 }
}

/// The author's note under a file's header, as `file_header` draws it and `file_header_height`
/// counts it: the padding over and under it, its label's size, the gap, and its words' size.
const NOTE_PAD: f32 = 8.0;
const NOTE_LABEL: f32 = 12.0;
const NOTE_GAP: f32 = 3.0;
const NOTE_WORDS: f32 = 13.0;
/// A line of interface text is this many times its size.
const TEXT_LINE: f32 = 1.25;
/// The band that holds the note, at one line of words.
const AUTHORS_NOTE: f32 = 2.0 * NOTE_PAD + NOTE_GAP + (NOTE_LABEL + NOTE_WORDS) * TEXT_LINE;
/// The hairline between two bands of the well's colour under a file's header.
const BAND_RULE: f32 = 1.0;

/// One tab's scroll view. The `open` tab's fills the card; the others stay mounted, hidden, so
/// they keep their place.
fn tab_page(s: &App, page: &Rc<Page>, tab: Tab, (keys, rows, version): Rows, open: Tab) -> El {
    let id = page.item.id.clone();
    let count = rows.len();
    let built = (page.clone(), rows.clone());
    let finding = find::open_on(s, &id);
    // The same with Find open: its bar floats over the page's top corner and moves nothing, and
    // the scroll margin below keeps a match that's stepped to out from under it.
    let top = if tab == Tab::Changes { CHANGES_TOP } else { PAGE_TOP };
    let mut list = col().key(tab.list_key()).w_full().growth(GrowthSpec::default());
    if let Some(version) = version {
        list = list.virtual_rows_version(&(id.as_str(), version));
    }
    #[cfg(test)]
    let named = keys.clone();
    list = list.virtual_rows(
        count,
        22.0,
        move |_: &App, i| Cow::Owned(keys[i].clone()),
        move |s: &App, i| frame(tab, built.0.room, count, i, top, row_content(s, &built.0, tab, &built.1, i)),
    );
    if tab == Tab::Changes {
        let (page, rows) = (page.clone(), rows.clone());
        let split = prefs::read(|p| p.diff_mode) == DiffMode::Split;
        let revision = page.code.revision;
        if let Some(version) = version {
            let (page, rows) = (page.clone(), rows.clone());
            let room = page.room as u8;
            let chips = chips_on_toolbar(s, &page);
            let estimate = move |s: &App, i: usize| {
                // The page's margins are part of its first and last rows (`frame`).
                let margins = if i == 0 { top } else { 0.0 } + if i + 1 == count { PAGE_BOTTOM } else { 0.0 };
                match row_estimate(s, &page, &rows, i) {
                    Some(height) => Some(height + margins),
                    None if margins > 0.0 => Some(22.0 + margins),
                    None => None,
                }
            };
            #[cfg(test)]
            if tab == open {
                tests::ESTIMATED.with(|e| *e.borrow_mut() = (0..count.min(400)).map(|i| (named[i].clone(), estimate(s, i))).collect());
            }
            list = list.virtual_row_estimates(estimate).virtual_row_estimates_version((version, room, s.thread_folds_version, chips));
        }
        list = diff::selects(list, count, revision, split.then_some(s.selecting_old_side), move |i| code_of(&page, &rows, split, i));
    }
    let view = col().key(scroll_key(&id, tab)).w_full().min_h(0.0);
    if tab != open {
        return view.hidden(true).child(list).scroll(ScrollSpec { stick_bottom: false });
    }
    if tab != Tab::Overview {
        let seen = id.clone();
        let commits = page.commits.clone();
        let hunks = page.code.hunks.clone();
        list = list.on_visible_rows(move |s: &mut App, range: Range<usize>| {
            let spy = s.spies.entry(seen.clone()).or_default();
            let on_screen = rows.get(range.clone()).unwrap_or_default();
            // A mark that goes rebuilds its row; anything else here is bookkeeping.
            let mut unmarked = false;
            if let Some(picked) = &mut spy.thread[slot(tab)] {
                if !picked.stays(on_screen) {
                    spy.thread[slot(tab)] = None;
                    unmarked = true;
                }
            }
            if tab == Tab::Conversation {
                spy.first[1] = talk_place(&rows, range.start);
                return unmarked;
            }
            spy.first[0] = diff_place(&rows, range.start);
            spy.top = rows.get(range.start).and_then(Row::file);
            let top_hunk = hunks::at_row(&hunks, range.start, spy.top);
            unmarked |= spy.hunks.observe(top_hunk, s.review_history.user_turn(&seen, false));
            if let Some(set) = &commits {
                spy.commit = rows.get(range.start).and_then(|r| r.commit(set));
                if let Some(aim) = spy.commit_aimed {
                    let header = rows.partition_point(|r| r.commit(set) < Some(aim));
                    if !(spy.bottom && range.contains(&header) && rows.get(header) == Some(&Row::CommitSection(aim))) {
                        spy.commit_aimed = None;
                    }
                }
            }
            if let Some(aim) = spy.aimed {
                if !(spy.bottom && on_screen.contains(&Row::FileHeader(aim))) {
                    spy.aimed = None;
                }
            }
            // The file stays marked while the reader is in it: its rows at the top, or its
            // header in view.
            if let Some(picked) = &mut spy.file {
                let inside = spy.top == Some(picked.what);
                if !picked.stays(on_screen) && !inside {
                    spy.file = None;
                    unmarked = true;
                }
            }
            unmarked
        });
    }
    let mut view = view.grow(1.0).role("tabpanel").label(tab.title()).child(list).scroll(ScrollSpec { stick_bottom: false });
    view = walk::watch(view, &id, tab);
    if finding {
        // A match stepped to never lands under the find bar.
        view = view.scroll_margin(find::ROOM);
    }
    if tab == Tab::Changes {
        if prefs::read(|p| p.diff_mode) == DiffMode::Split {
            view = diff::clicks_pick_a_column(view);
        }
        view = ranges::scrolls(s, view);
        // Only J and K read it, so reaching or leaving the bottom rebuilds nothing.
        view = view.on_at_bottom_if(move |s: &mut App, at| {
            s.spies.entry(id.clone()).or_default().bottom = at;
            false
        });
    }
    view = view.on_scroll_offset(s.review_history.watch(&page.item.id, tab, false));
    if s.bench.is_some() { view.chain_scroll_offset(crate::bench::note_scroll) } else { view }
}

/// The bar over the page: the tabs, then what's under way, the way out to the forge and Approve.
fn bar(s: &App, page: &Page, open: Tab, room: Room) -> El {
    let p = &page.look.p;
    let item = &page.item;
    let narrow = room < Room::Wide;
    let sliver = sliver(s);
    // The tabs give way before the buttons do: their counts go, then they stand closer, then
    // More's items go to the window's menu, and only then are they cut short (their keys still
    // switch them) so Approve stays in reach.
    // Rune's headless tabs make them a tab list: each tab says which it is of how many, whether
    // it's the open one and which page it shows, and the arrows, Home and End move among them,
    // opening the one they land on.
    let mut tabs = Tabs::new("tabs").label(format!("Parts of the {}", item.kind().noun())).tablist(if narrow {
        row().key("tabs").gap(2.0).center_y().pr(TAB_DOT_ROOM)
    } else {
        row().key("tabs").gap(2.0).center_y().shrink().min_w(0.0).clip_rounded(0.0)
    });
    for (index, tab) in Tab::ALL.into_iter().enumerate() {
        let count = match tab {
            Tab::Overview => 0,
            Tab::Changes if page.changes => page.files.len(),
            Tab::Changes => item.file_count.max(0) as usize,
            Tab::Conversation => page.threads.len(),
        };
        let fresh = tab == Tab::Conversation && page.fresh;
        let mut label = tab.title().to_string();
        // Where the tabs can be cut, the dot is drawn outside what cuts them (`TAB_FRESH`).
        let pad = if sliver {
            4.0
        } else if narrow {
            6.0
        } else {
            10.0
        };
        let mut button = ChromeButton::new(format!("tab-{index}"), tab.title()).style(Chrome::Text).on(tab == open).strong(true).dot(fresh && !narrow).pad(pad);
        if count > 0 {
            // On a sliver of a card the counts go first; a screen reader still hears them.
            if room > Room::Tight {
                button = button.count(count);
            }
            label = format!("{label} {count}");
        }
        if fresh {
            label.push_str(", with something new");
        }
        if tab == open {
            tabs = tabs.selected(index);
        }
        // The arrows move among the tabs, so a tab's tip (its keys) is the pointer's alone.
        let button = button.build(p);
        let button = match actions::keys_for(actions::tab_command(tab)) {
            Some(keys) => Tip::new(tab.title()).keys(Some(keys)).for_pointer(button),
            None => button,
        };
        tabs = tabs.tab(TabItem::new(tab.title(), label).controls(scroll_key(&item.id, tab)).trigger(button));
    }
    let tabs = tabs.on_select_tx(move |s: &mut App, index: usize, _: &str, tx: &mut Tx| go(s, tx, Jump::Tab(Tab::ALL[index]))).build_tablist();
    // Short of room, the tabs scroll under faded edges, as the header's strip does, instead of
    // stopping mid-word; the open one is brought into view.
    let tabs = if narrow {
        let shown = format!("tab-{}", Tab::ALL.iter().position(|t| *t == open).unwrap_or(0));
        let reveal = el().key(format!("reveal-{shown}")).a11y_hidden().transition(rune::Transition::none()).on_mount(move |_: &mut App, tx: &mut Tx| {
            tx.scroll_into_view_in(TAB_SCROLL, shown.clone());
        });
        let scroller = row()
            .key(TAB_SCROLL)
            .h(48.0)
            .center_y()
            .shrink()
            .min_w(0.0)
            .scroll_x()
            .scroll_x_wheel(true)
            .scroll_fade(rune::ScrollFade::feather(TAB_FADE))
            .scroll_margin(TAB_FADE)
            .child(tabs)
            .child(reveal);
        // The unread dot hangs off the last tab's words. Drawn inside the scroller it was cut
        // with them; here it's at the end of what shows of the tabs, which is the last tab's
        // own end whenever that tab fits.
        let dot = page.fresh.then(|| el().key(TAB_FRESH).pin(None, Some(16.0), Some(1.0), None).size(5.0, 5.0).radius(2.5).fill(p.accent).inert());
        row().h(48.0).shrink().min_w(0.0).child(scroller).children(dot)
    } else {
        tabs
    };
    let r = row().key("bar").w_full().h(48.0).px(12.0).gap(8.0).center_y();
    // The scroller takes what the buttons leave, so no spacer's second gap is lost beside it.
    let mut r = if narrow { r.child(row().grow(1.0).shrink().min_w(0.0).child(tabs)) } else { r.child(tabs).child(el().grow(1.0)) };
    if let Some(busy) = &s.store.busy {
        r = r.child(Spinner::new().size(14.0).build(&page.look.k).help(busy.clone()));
        if !narrow {
            r = r.child(text(busy.clone()).font(ui(12.0, 400.0)).color(p.secondary).single_line().truncate().shrink().min_w(0.0));
        }
    }
    if room > Room::Tight {
        r = r.child(forge_button(p, item));
    }
    if (page.mine || crate::ui::menus::snoozes(s, item)) && !more_in_overflow(s, item) {
        r = r.child(crate::ui::manage::more_button(s, p, item));
    }
    let pending = s.store.pending_count(item);
    if reviews(item, page.mine, pending, summary_waits(s, item)) {
        r = r.child(review_button(s, p, item, room, pending));
    }
    if approves(item, page.mine) {
        r = r.child(approval_button(s, p, item, room));
    }
    col().w_full().child(r).child(rule(p))
}

/// Whether the bar offers Approve: on an open request that isn't mine (nobody approves their
/// own), whichever tab is open.
pub fn approves(item: &MergeRequest, mine: bool) -> bool {
    item.is_open() && !mine
}

/// Whether the bar offers to finish a review: where it offers Approve, and on my own while
/// there's something of mine to send there: comments held, or a summary in hand (`summary`).
/// The summary counts so that its box is never out of reach: the comments can go out and the
/// summary be refused, and then it's all that's left.
fn reviews(item: &MergeRequest, mine: bool, pending: usize, summary: bool) -> bool {
    item.is_open() && (!mine || pending > 0 || summary)
}

/// Whether a summary of `item`'s review is in hand: written in its box, sent or not, or being
/// written, which is the panel open on it. An open panel stays until it's closed, whatever its
/// box holds: emptied to be written again, the box is still where the caret is.
fn summary_waits(s: &App, item: &MergeRequest) -> bool {
    s.review_panel.as_ref() == Some(&item.id) || !s.draft_text(&DraftKey::Summary(item.id.clone())).is_empty()
}

/// Whether the selected merge request's bar has the review button, which its panel hangs from.
pub fn offers_review(s: &App, item: &MergeRequest) -> bool {
    reviews(item, s.store.is_mine(item), s.store.pending_count(item), summary_waits(s, item))
}

/// The scroller the tabs are in on a card too narrow for them, and how far it fades at an edge
/// it has scrolled past.
const TAB_SCROLL: &str = "tabs-scroll";
const TAB_FADE: f32 = 16.0;
/// The unread dot of a bar whose tabs scroll.
const TAB_FRESH: &str = "tabs-fresh";
/// What the tab row keeps past its last tab, so the unread dot hanging off it isn't cut.
const TAB_DOT_ROOM: f32 = 3.0;

/// The key of the bar's Approve.
const APPROVE_BUTTON: &str = "approve";

/// The key of the review button, which the review panel hangs from and hands focus back to.
const REVIEW_BUTTON: &str = "review-button";

/// Review, with the number of comments held in it: it opens the panel that submits them. On a
/// narrow card its icon alone, the count on its corner.
fn review_button(s: &App, p: &Pal, item: &MergeRequest, room: Room, pending: usize) -> El {
    let open = s.review_panel.as_deref() == Some(item.id.as_str());
    let label = match pending {
        0 => "Review".to_string(),
        1 => "Review, 1 pending comment".to_string(),
        n => format!("Review, {n} pending comments"),
    };
    let count = |size: f32| crate::ui::components::count_pill(p, &pending.to_string(), size);
    // With comments held, finishing the review is the next step, so Review is the filled one
    // (and Approve goes neutral). On my own request it's the only button, so it stays quiet.
    let prominent = pending > 0 && !s.store.is_mine(item);
    let mut b = if room == Room::Wide {
        let b = action_button(p, REVIEW_BUTTON, Some(&I::BUBBLE_TEXT), "Review", prominent, true);
        // The count's pill is the accent's on paper; on the filled button it's paper on the accent.
        if pending > 0 { b.child(if prominent { crate::ui::components::count_pill_on_accent(p, &pending.to_string(), 17.0) } else { count(17.0) }) } else { b }
    } else {
        let b = action_icon_button(p, REVIEW_BUTTON, &I::BUBBLE_TEXT, "Review", prominent, true);
        // A ring of the bar's colour keeps the count off the button's outline.
        // The pill hangs 6 points past the button's edge: a margin keeps 10 between it and the next.
        if pending > 0 {
            b.mr(8.0).child(el().pin(None, Some(-6.0), Some(-6.0), None).padding(1.5).radius(9.0).fill(p.paper).inert().child(count(15.0)))
        } else {
            b
        }
    };
    if open && !prominent {
        b = b.fill(p.hover);
    }
    b.label(label).expanded(open).tip_if_keys("Review", "review").on_press(actions::review)
}

/// The request the review panel is open on, while there's a button for it to hang from: the
/// one on the card, as long as its bar still offers the review.
pub fn reviewing(s: &App) -> Option<&MergeRequest> {
    let id = s.review_panel.as_ref()?;
    s.store.selected().filter(|m| &m.id == id && offers_review(s, m))
}

/// The panel under the review button: the summary, and the three ways to end the review.
/// Approve and Request Changes aren't mine to give on my own request, so they aren't there.
pub fn review_panel(s: &App, p: &Pal, k: &Kit) -> Option<Vec<El>> {
    let item = reviewing(s)?;
    let id = &item.id;
    let pending = s.store.pending_count(item);
    let mine = s.store.is_mine(item);
    let key = DraftKey::Summary(id.clone());
    let keyed = id.clone();
    let empty = TextEditHolder::empty();
    let summary = s.draft(&key).unwrap_or(&empty.0);
    let idle = s.store.busy.is_none();
    let note = s.store.review_note(item);
    // A review needs something in it: a held comment, a summary, or a verdict that says enough.
    // One whose words went out without their verdict has said it already.
    let said = pending > 0 || !summary.text.trim().is_empty() || s.store.verdict_owed(item);
    let edit_key = key.clone();
    // The window's height under the review button, which is all the panel has to grow into.
    let room = rune::memo::layout_size("root").zip(rune::memo::window_layout(REVIEW_BUTTON)).map(|(window, [_, y, _, h])| window[1] - (y + h));
    let field = writing_area(summary)
        .placeholder("Sum up your review, if you like. Markdown works.")
        .auto_grow(3, outbox::summary_lines(room.map(|room| room - if note.is_some() { outbox::NOTE_ROOM } else { 0.0 }), pending > 0))
        .on_edit(move |s: &mut App| s.draft_mut(&edit_key))
        .on_key({
            let id = id.clone();
            move |s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| match ev.key {
                rune::Key::Escape => {
                    s.review_panel = None;
                    true
                }
                _ => outbox::on_key(s, &id, ev),
            }
        })
        .build(k)
        .border(1.0, p.line)
        .radius(8.0)
        .padding(10.0);
    let field = crate::ui::spelling::checked(field, &summary.text);
    let held = match pending {
        // Mine has no verdict to give: what's written here goes as a comment.
        0 if mine => "Nothing pending. Your summary posts as a comment.".to_string(),
        0 => "Nothing pending yet. Your summary and verdict post on their own.".to_string(),
        1 => "1 pending comment posts with it.".to_string(),
        n => format!("{n} pending comments post with it."),
    };
    let mut verdicts = row().w_full().gap(8.0).center_y().justify_end();
    // Nobody approves their own or asks themselves for changes: on mine, Comment stands alone.
    for verdict in Verdict::ALL.into_iter().filter(|v| !mine || *v == Verdict::Comment) {
        let enabled = outbox::allowed(verdict, idle, said, mine);
        let id = id.clone();
        // The filled one is the verdict ⌘↩ sends, as everywhere a comment is written.
        // An approval waits for the changes it approves; the other verdicts don't.
        if let Some(why) = s.store.approval_waits(item).filter(|_| verdict == Verdict::Approve && enabled) {
            verdicts = verdicts.child(action_button_waiting(p, outbox::verdict_key(verdict), None, verdict.title(), why));
            continue;
        }
        let button = action_button(p, outbox::verdict_key(verdict), None, verdict.title(), verdict == Verdict::Comment, enabled);
        let button = button.on_press(move |s: &mut App| s.submit_review(&id, verdict));
        verdicts = verdicts.child(button.tip(verdict.title(), outbox::keys_of(verdict)));
    }
    // The panel never outgrows the window: the list of comments gives way and scrolls, and the
    // heading, the summary and the verdicts stay where they are.
    let mut body = col()
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .shrink()
        .min_h(0.0)
        .child(text("Finish your review").font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
        .child(text(held).font(ui(12.0, 400.0)).color(p.secondary).wrap());
    let threads = s.store.discussions.get(id).and_then(Loadable::value).map(|t| t.as_slice()).unwrap_or_default();
    let files = s.store.diffs.get(id).and_then(Loadable::value).map(|f| f.as_slice()).unwrap_or_default();
    let head = s.store.diff_refs.get(id).map(|r| r.head_sha.as_str());
    body = body.children(outbox::list(s, p, item, &outbox::entries(threads, head, files)));
    body = body.child(col().key("review-summary").w_full().child(field));
    // Each verdict's keys as keycaps before its name. An item never breaks inside itself: where
    // the three don't fit a line (their names off macOS), the last goes whole to the next.
    let hints = Verdict::ALL.into_iter().filter(|v| !mine || *v == Verdict::Comment).filter_map(|verdict| {
        let caps = crate::ui::tips::keycaps(k, &outbox::keys_of(verdict)?);
        Some(row().gap(5.0).center_y().child(caps).child(text(verdict.title()).font(ui(12.0, 400.0)).color(p.tertiary).single_line()))
    });
    body = body.child(row().key("review-keys").w_full().flex_wrap().gaps(14.0, 4.0).center_y().a11y_hidden().children(hints));
    if mine {
        body = body.child(text(format!("This {} is yours, so you can only comment on it.", item.kind().noun())).font(ui(12.0, 400.0)).color(p.tertiary).wrap());
    }
    // Why an approval here wasn't sent, and how to finish: it stays after its message has gone.
    if let Some(note) = note {
        let mark = icon(&I::EXCLAIM_CIRCLE, 13.0).color(p.amber).a11y_hidden();
        let words = text(note.to_string()).font(ui(12.0, MEDIUM)).color(p.text).wrap().grow(1.0).shrink().min_w(0.0);
        body = body.child(row().key("review-note").w_full().gap(8.0).child(el().pt(2.0).child(mark)).child(words));
    }
    let content = col()
        .w(outbox::WIDTH)
        .max_h(outbox::MAX_HEIGHT)
        .min_h(0.0)
        .on_key(move |s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| outbox::on_key(s, &keyed, ev))
        .child(body)
        .child(rule(p))
        .child(row().w_full().padding(12.0).child(verdicts));
    let panel =
        Panel { key: "review-panel", label: "Finish your review", anchor: REVIEW_BUTTON, placement: Placement::BottomEnd, gap: 6.0, arrival: Arrival::Grows };
    let mut layers = panel.layers(k, content, |s: &mut App, _: &mut Tx| s.review_panel = None);
    // A press on the bar's Approve is a press outside the panel, which would only close it: a
    // layer over the button takes the press instead, and the keyboard goes to the panel's Approve.
    if let Some([x, y, w, h]) = rune::memo::window_layout(APPROVE_BUTTON).filter(|_| approves(item, mine)) {
        // The panel is a modal, so the layer is placed as part of it, where it hears the press.
        let over = el().key("approve-over-panel").size(w, h).a11y_hidden().on_press(actions::approve);
        layers.push(over.anchored_rect([x, y, w, 0.0], rune::Side::Bottom, rune::Align::Start, 0.0).anchored_margin(0.0).anchored_scope("review-panel"));
    }
    Some(layers)
}

/// The way out to the forge, as its icon alone, bare like More beside it: the window's toolbar
/// has the same button, and this one is named in its label and tip, with ⌘O.
fn forge_button(p: &Pal, item: &MergeRequest) -> El {
    let title = format!("Open in {}", item.kind().name());
    ChromeButton::new("open-forge", title.clone()).icon(&I::ARROW_UP_RIGHT, 14.0).build(p).tip_for(title, "open").on_press(actions::open_in_browser)
}

/// The rows of the Changes tab and of the Conversation tab with their keys, where the threads
/// go, and whether one has something new.
#[derive(Clone)]
struct PageRows {
    rows: Rc<Vec<Row>>,
    keys: Rc<Vec<String>>,
    talk_rows: Rc<Vec<Row>>,
    talk_keys: Rc<Vec<String>>,
    placed: Rc<Placed>,
    conversation: Rc<Placed>,
    steps: Rc<guide::Steps>,
    ordered: bool,
    since: Option<Rc<crate::data::since::Since>>,
    tree: Rc<FileTree>,
    fresh: bool,
    /// Counts the times the rows were worked out, so the list re-reads its keys only then.
    version: u64,
    code: CodeRows,
    filter: Rc<Filtered>,
    kept: Option<Rc<Vec<bool>>>,
}

/// What those rows are made of. Changes and threads compare by pointer: the store shares them.
struct Inputs {
    item: String,
    /// When I last looked at it before this visit, which decides what's new.
    seen: Option<f64>,
    diffs: Option<Loadable<Rc<Vec<FileDiff>>>>,
    /// During a checkpoint comparison the Conversation tab still links to the full diff.
    full: Option<Loadable<Rc<Vec<FileDiff>>>>,
    talk: Option<Loadable<Rc<Vec<Discussion>>>>,
    head: Option<String>,
    reviewed_head: Option<Option<String>>,
    review_history: bool,
    file_count: i64,
    viewed_revision: u64,
    viewer: Option<String>,
    /// How each file is folded: 0 open, 1 collapsed, 2 a large file expanded.
    folds: Vec<u8>,
    expanded_exports: Vec<usize>,
    /// The file list's folders opened or closed by hand: their paths, and whether they're open.
    folders: Vec<(String, bool)>,
    /// The store's `context_version`: how much of the files' gaps shows, and their texts.
    context: u64,
    mode: DiffMode,
    /// In commit mode, the commits, and which are folded and which large files are expanded.
    commits: Option<Loadable<Rc<CommitSet>>>,
    commit_view: Vec<u8>,
    /// What the quick filter hides: none in commit mode.
    quick: Option<Hide>,
    /// The files it hides that a jump asked for.
    revealed: Vec<usize>,
    /// What the experimental filter narrows the file list to: none while it's off or empty.
    find: Option<files::Narrowing>,
    // Reorder only when the walkthrough or viewed marks change; the last is whether the reading order is showing.
    guided: Option<(Rc<guide::Steps>, u64, bool)>,
    scoped: bool,
    /// Whether changed pictures are compared (experimental).
    pictures: bool,
    /// Experimental: Rune's diff view draws the files' lines, so the page lists none of them.
    kit: bool,
}

impl Inputs {
    fn same(&self, other: &Inputs) -> bool {
        fn same<T>(a: &Option<Loadable<Rc<T>>>, b: &Option<Loadable<Rc<T>>>) -> bool {
            match (a, b) {
                (Some(Loadable::Loaded(a)), Some(Loadable::Loaded(b))) => Rc::ptr_eq(a, b),
                (Some(Loadable::Failed(a)), Some(Loadable::Failed(b))) => a == b,
                (None | Some(Loadable::Idle | Loadable::Loading), None | Some(Loadable::Idle | Loadable::Loading)) => true,
                _ => false,
            }
        }
        self.item == other.item
            && self.seen == other.seen
            && same(&self.diffs, &other.diffs)
            && same(&self.full, &other.full)
            && same(&self.talk, &other.talk)
            && self.head == other.head
            && self.reviewed_head == other.reviewed_head
            && self.review_history == other.review_history
            && self.file_count == other.file_count
            && self.viewed_revision == other.viewed_revision
            && self.viewer == other.viewer
            && self.folds == other.folds
            && self.expanded_exports == other.expanded_exports
            && self.folders == other.folders
            && self.context == other.context
            && self.mode == other.mode
            // In file mode there are no commits; in commit mode they may be loading still.
            && self.commits.is_some() == other.commits.is_some()
            && same(&self.commits, &other.commits)
            && self.commit_view == other.commit_view
            && self.quick == other.quick
            && self.revealed == other.revealed
            && self.find == other.find
            && self.guided == other.guided
            && self.scoped == other.scoped
            && self.pictures == other.pictures
            && self.kit == other.kit
    }
}

thread_local! {
    /// The rows of each request on screen, kept while what they're made of stays the same: a
    /// big diff has tens of thousands of rows, too many to list again every frame, or on every
    /// switch of tab. One entry per request, the one drawn last first: with a request in a
    /// window of its own, each window's keys read its own rows whatever the other drew since.
    /// It holds no more than the requests on screen (`windows::on_screen`), so one, usually.
    static PAGE_ROWS: RefCell<Vec<(Inputs, PageRows)>> = const { RefCell::new(Vec::new()) };
    static VERSION: Cell<u64> = const { Cell::new(0) };
}

/// Reads the rows kept for the request `id`, as its page last drew them; none before it has.
fn kept_page<T>(id: &str, read: impl FnOnce(&Inputs, &PageRows) -> Option<T>) -> Option<T> {
    PAGE_ROWS.with(|cache| {
        let cache = cache.borrow();
        let (inputs, page) = cache.iter().find(|(inputs, _)| inputs.item == id)?;
        read(inputs, page)
    })
}

/// How many requests' rows are kept, for the self-tests.
#[cfg(test)]
fn kept_pages() -> usize {
    PAGE_ROWS.with(|cache| cache.borrow().len())
}

fn page_rows(
    s: &App,
    item: &MergeRequest,
    diffs: Option<&Loadable<Rc<Vec<FileDiff>>>>,
    talk: Option<&Loadable<Rc<Vec<Discussion>>>>,
    head: Option<String>,
    commits: Option<&Loadable<Rc<CommitSet>>>,
) -> PageRows {
    let files: &[FileDiff] = diffs.and_then(Loadable::value).map_or(&[], |f| f.as_slice());
    // This runs for every file each time the view does: nothing folded costs nothing, and
    // otherwise one key per file serves both lookups.
    let folds = if s.collapsed.is_empty() && s.expanded_large.is_empty() {
        vec![0; files.len()]
    } else {
        files
            .iter()
            .map(|file| {
                let key = s.fold_key(&item.id, &file.id());
                if s.collapsed.contains(&key) {
                    1
                } else if s.expanded_large.contains(&key) {
                    2
                } else {
                    0
                }
            })
            .collect()
    };
    let diff = diffs.and_then(Loadable::value);
    let quick = filter::hide();
    let revealed = match (quick, diff) {
        (Some(_), Some(diff)) => filter::revealed(s, item, diff),
        _ => Vec::new(),
    };
    let prefix = format!("{}|", item.id);
    let mut folders: Vec<(String, bool)> = s.folders.iter().filter_map(|(key, &open)| key.strip_prefix(&prefix).map(|path| (path.to_string(), open))).collect();
    folders.sort();
    let scoped = s.store.scoped(&item.id);
    let viewed = s.store.viewed_files.get(&item.id);
    let (reviewed_head, saved_checkpoint) =
        prefs::read(|p| (p.reviewed_revisions.get(&item.web_url).map(|r| r.head.clone()), p.review_checkpoints.contains_key(&item.web_url)));
    let seen = s.store.seen_before.get(&item.id).copied();
    let review_history = item.is_open()
        && !s.store.is_mine(item)
        && (reviewed_head.is_some()
            || saved_checkpoint
            || item.my_review_at.is_some()
            || item.pushed_since_review.is_some()
            || (seen.is_some() && viewed.is_some()));
    let inputs = Inputs {
        item: item.id.clone(),
        seen,
        diffs: diffs.cloned(),
        full: if scoped { s.store.diffs.get(&item.id).cloned() } else { None },
        talk: talk.cloned(),
        head,
        reviewed_head,
        review_history,
        file_count: item.file_count,
        viewed_revision: if review_history { s.store.viewed_revision } else { 0 },
        viewer: s.store.accounts.get(&item.forge).and_then(|account| account.me.as_ref()).map(|me| me.username.clone()),
        folds,
        expanded_exports: exports::expanded(s, item, files),
        folders,
        context: s.store.context_version,
        mode: prefs::read(|p| p.diff_mode),
        commits: commits.cloned(),
        commit_view: commits.and_then(Loadable::value).map_or_else(Vec::new, |set| commits::view_state(s, item, set)),
        quick,
        guided: (commits.is_none() && guide::guided(s, item)).then(|| (guide::steps(item), s.store.viewed_revision, guide::applies(s, item, files))),
        scoped,
        revealed,
        find: files::narrowing(s, &item.id),
        pictures: image_diff::enabled(),
        kit: commits.is_none() && kit_diff::shows(s, item),
    };
    // With one window the request drawn last is the one drawn now, so the first is the hit.
    let cached = PAGE_ROWS.with(|c| c.borrow().iter().find(|(was, _)| was.item == inputs.item).and_then(|(was, rows)| was.same(&inputs).then(|| rows.clone())));
    if let Some(rows) = cached {
        return rows;
    }
    let threads: &[Discussion] = talk.and_then(Loadable::value).map_or(&[], |t| t.as_slice());
    let since = if inputs.review_history {
        let files = s.store.diffs.get(&item.id).and_then(Loadable::value).map(|files| files.as_slice());
        let compare =
            crate::data::since::Changes { head: inputs.head.as_deref(), files, complete: files.is_some_and(|files| files.len() as i64 == item.file_count) };
        let since = prefs::read(|p| {
            crate::data::since::compare(
                p.reviewed_revisions.get(&item.web_url),
                compare,
                viewed,
                talk.and_then(Loadable::value).map(|threads| threads.as_slice()),
                inputs.viewer.as_deref(),
                |note| s.store.is_fresh(item, note),
            )
        });
        (!matches!(since, crate::data::since::Since::SameHead)).then(|| Rc::new(since))
    } else {
        None
    };
    let mut placed = Placed::new(if inputs.scoped { &[] } else { threads }, inputs.head.as_deref(), files);
    let filter = Rc::new(match (inputs.quick, diff) {
        (Some(hide), Some(diff)) => filter::filtered(diff, hide, &inputs.revealed),
        _ => Filtered::off(files.len()),
    });
    let hidden = if inputs.quick.is_some() { filter.hidden_count() } else { 0 };
    if let Some(diff) = diff.filter(|_| hidden > 0) {
        placed.on_hidden = filter::threads_on_hidden(diff, threads, &filter);
    }
    let tree = if hidden == 0 { FileTree::new(files) } else { FileTree::of_kept(files, &filter.shown()) };
    let kept = inputs.find.as_ref().map(|find| Rc::new(files::matching(files, find)));
    let mut rows: Vec<Row> = since::rows(since.as_deref(), item);
    match diffs {
        _ if commits.is_some() => {}
        Some(Loadable::Loaded(_)) if files.is_empty() && inputs.scoped => {
            rows.extend([Row::ListHead, Row::ListEnd, Row::Empty("No changes since your checkpoint.")])
        }
        Some(Loadable::Loaded(_)) if files.is_empty() => rows.push(Row::Empty("No changes.")),
        Some(Loadable::Loaded(_)) => {
            rows.push(Row::ListHead);
            let guided = diff.filter(|_| inputs.guided.as_ref().is_some_and(|g| g.2)).map(|files| guide::order(s, item, files, &filter));
            rows.extend(files::rows(s, item, &tree, guided.as_deref(), kept.as_deref().map(Vec::as_slice)));
            if hidden == files.len() {
                rows.push(Row::AllHidden);
            }
            rows.push(Row::ListEnd);
            let order = if inputs.kit { Vec::new() } else { guided.unwrap_or_else(|| filter.shown()) };
            let exported = diff.map(crate::data::exports::by_file).unwrap_or_default();
            for f in order {
                let file = &files[f];
                rows.push(Row::FileHeader(f));
                if inputs.folds[f] == 1 {
                    continue;
                }
                if !exported[f].is_empty() {
                    rows.push(Row::Exports(f));
                    if inputs.expanded_exports.binary_search(&f).is_ok() {
                        rows.extend(exported[f].iter().map(|&l| Row::Export(f, l)));
                    }
                }
                let picture = inputs.pictures && image_diff::compares(file);
                if picture {
                    rows.push(Row::Picture(f));
                }
                if let Some(why) = unshown(item, file) {
                    // A picture's row says this itself when the file turns out not to be one.
                    if !picture {
                        rows.push(Row::Notice(f, why, false));
                    }
                } else if waits_for_click(file) && inputs.folds[f] != 2 {
                    rows.push(Row::Notice(f, format!("{} lines. Show the diff", file.lines.len()), true));
                } else {
                    rows.push(Row::Top(f));
                    if inputs.scoped {
                        rows.extend(diff::items(file, inputs.mode).iter().map(|i| row_of(f, *i, file, inputs.mode)));
                    } else {
                        context_rows(s, item, f, file, inputs.mode, &mut rows);
                    }
                }
                rows.push(Row::Footer(f));
            }
        }
        Some(Loadable::Failed(e)) => rows.push(Row::Failed(e.clone())),
        _ => rows.push(Row::Loading),
    }
    let keys = match commits {
        Some(Loadable::Loaded(set)) => {
            rows.extend(commits::rows(s, item, set));
            commits::row_keys(&rows, set)
        }
        Some(commits) => {
            rows.push(Row::ModeBar);
            rows.push(match commits {
                Loadable::Failed(e) => Row::Failed(e.clone()),
                _ => Row::Loading,
            });
            rows.iter().map(|r| r.key(files, threads)).collect()
        }
        None => rows.iter().map(|r| r.key(files, threads)).collect(),
    };
    let code = code_rows(s, item, &inputs, &rows, &keys, files);
    let talk_rows = conversation_rows(talk, threads.len());
    let talk_keys = talk_rows.iter().map(|r| r.key(files, threads)).collect();
    let fresh = inputs.seen.is_some() && threads.iter().any(|t| s.store.has_fresh(item, t));
    let version = VERSION.with(|v| {
        v.set(v.get() + 1);
        v.get()
    });
    let placed = Rc::new(placed);
    let conversation = if scoped {
        let full = inputs.full.as_ref().and_then(Loadable::value).map_or(&[][..], |f| f.as_slice());
        Rc::new(Placed::new(threads, inputs.head.as_deref(), full))
    } else {
        placed.clone()
    };
    let made = PageRows {
        rows: Rc::new(rows),
        keys: Rc::new(keys),
        talk_rows: Rc::new(talk_rows),
        talk_keys: Rc::new(talk_keys),
        placed,
        conversation,
        steps: inputs.guided.as_ref().map(|(steps, ..)| steps.clone()).unwrap_or_default(),
        ordered: inputs.guided.as_ref().is_some_and(|g| g.2),
        since,
        tree: Rc::new(tree),
        fresh,
        version,
        code,
        filter,
        kept,
    };
    // These take the place of the request's last, and go first. What's kept for a request no
    // longer on screen goes, so the rows held never outnumber the windows showing one.
    let on_screen = crate::ui::windows::on_screen(s);
    PAGE_ROWS.with(|c| {
        let mut kept = c.borrow_mut();
        kept.retain(|(was, _)| was.item != inputs.item && on_screen.contains(&was.item.as_str()));
        kept.insert(0, (inputs, made.clone()));
    });
    made
}

/// What copying reads for these `rows`. Its revision comes from what their lines say rather than
/// from `version`, so a comment arriving doesn't let go of a selection.
fn code_rows(s: &App, item: &MergeRequest, inputs: &Inputs, rows: &[Row], keys: &[String], files: &[FileDiff]) -> CodeRows {
    let files = match inputs.commits.as_ref().and_then(Loadable::value) {
        Some(set) => set.files.as_slice(),
        None => files,
    };
    let mut revision = DefaultHasher::new();
    (&inputs.item, &inputs.head, inputs.mode == DiffMode::Split, keys).hash(&mut revision);
    for file in files {
        file.digest.hash(&mut revision);
    }
    let mut shown = HashMap::new();
    let mut digits: Vec<_> = files.iter().map(diff::file_digits).collect();
    for row in rows {
        let Row::Shown(f, new, old) = *row else { continue };
        digits[f] = digits[f].max(diff::number_digits(new.max(old)));
        if let Entry::Vacant(slot) = shown.entry(f) {
            if let Some(text) = s.store.file_text(item, &files[f]).and_then(Loadable::value) {
                slot.insert(text.clone());
            }
        }
    }
    let hunks = rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| match *row {
            Row::Line(f, l) if files[f].lines[l].kind == LineKind::Hunk => Some((i, (f, l))),
            _ => None,
        })
        .collect();
    CodeRows { hunks: Rc::new(hunks), revision: revision.finish(), shown: Rc::new(shown), digits: Rc::new(digits) }
}

/// A file's lines with the gaps around its hunks: the lines shown from each gap's ends, the
/// gap's row while some of it is hidden, and the hunk headers the keyboard can land on.
fn context_rows(s: &App, item: &MergeRequest, f: usize, file: &FileDiff, mode: DiffMode, rows: &mut Vec<Row>) {
    let gaps = s.store.gaps(item, file);
    let has_text = s.store.file_text(item, file).is_some_and(|t| t.value().is_some());
    let push_gap = |gap: &Gap, rows: &mut Vec<Row>| {
        if !has_text {
            rows.push(Row::Gap(f, *gap));
            return;
        }
        let (top, hidden, bottom) = s.store.shown(item, file, gap).split(gap);
        rows.extend(top.map(|n| Row::Shown(f, n, gap.old_number(n))));
        if hidden != Some(0) {
            rows.push(Row::Gap(f, *gap));
        }
        rows.extend(bottom.map(|n| Row::Shown(f, n, gap.old_number(n))));
    };
    let mut gaps = gaps.iter().peekable();
    for item in diff::items(file, mode).iter() {
        let l = item.first();
        while let Some(gap) = gaps.next_if(|g| g.at == l) {
            push_gap(gap, rows);
        }
        rows.push(row_of(f, *item, file, mode));
    }
    for gap in gaps {
        push_gap(gap, rows);
    }
}

/// The row that shows `item` of a file in `mode`.
fn row_of(f: usize, item: Item, file: &FileDiff, mode: DiffMode) -> Row {
    match item {
        Item::Line(l) if mode == DiffMode::Split && file.lines[l].kind == LineKind::Context => Row::Split(f, Some(l), Some(l)),
        Item::Line(l) => Row::Line(f, l),
        Item::Merged { old, new } => Row::Merged(f, old, new),
        Item::Pair(old, new) => Row::Split(f, old, new),
    }
}

/// The row that shows line `l` of file `f` in the mode now, and the line it is keyed by.
fn row_for(files: &[FileDiff], f: usize, l: usize) -> (Row, usize) {
    let mode = prefs::read(|p| p.diff_mode);
    let Some(file) = files.get(f).filter(|file| l < file.lines.len()) else { return (Row::Line(f, l), l) };
    let item = if mode == DiffMode::Unified { Item::Line(l) } else { diff::items(file, mode).iter().copied().find(|i| i.has(l)).unwrap_or(Item::Line(l)) };
    (row_of(f, item, file, mode), item.anchor())
}

/// What a file says in place of lines it has none of to show; none for a file that shows them.
fn unshown(item: &MergeRequest, file: &FileDiff) -> Option<String> {
    if file.too_large || (file.diff.is_empty() && file.collapsed) {
        Some(format!("This diff is too large to show here. Open it in {}.", item.kind().name()))
    } else if file.lines.is_empty() {
        Some(if file.renamed_file { "Renamed without changes." } else { "No changes to show (binary or mode change)." }.into())
    } else {
        None
    }
}

/// A long or generated file, whose lines wait for a click.
fn waits_for_click(file: &FileDiff) -> bool {
    file.lines.len() > LARGE_FILE || file.generated_file
}

/// The Conversation tab's rows: every thread, those on a line too, then the comment box.
fn conversation_rows(talk: Option<&Loadable<Rc<Vec<Discussion>>>>, threads: usize) -> Vec<Row> {
    let mut rows = Vec::new();
    match talk {
        Some(Loadable::Loaded(_)) => {
            if threads == 0 {
                rows.push(Row::Empty("No comments yet."));
            }
            rows.extend((0..threads).map(Row::Thread));
            rows.push(Row::Composer);
        }
        Some(Loadable::Failed(e)) => rows.push(Row::Failed(e.clone())),
        _ => rows.push(Row::Loading),
    }
    rows
}

/// Shows the tab `jump` is on, and scrolls to the place it names there: a file unfolds first,
/// and a line's file shows all its lines.
pub fn go(s: &mut App, tx: &mut Tx, jump: Jump) {
    if !matches!(jump, Jump::Tab(_)) {
        history::remember(s);
    }
    go_untracked(s, tx, jump);
}

fn go_untracked(s: &mut App, tx: &mut Tx, jump: Jump) {
    let Some(id) = s.store.selected_id.clone() else { return };
    s.detail_destination = None;
    tx.instant();
    s.detail_tabs.insert(id.clone(), jump.tab());
    if matches!(jump, Jump::Line(_)) {
        s.store.scope = None;
    }
    let files = s.store.review_files(&id).and_then(Loadable::value).cloned().unwrap_or_default();
    if matches!(jump, Jump::File(Some(_)) | Jump::Line(_)) && commits::on() {
        // Files and threads are the whole request's: the list goes back to its files to show them.
        prefs::update(|p| p.commits_mode = false);
    }
    match jump {
        Jump::Tab(_) => {}
        Jump::File(f) => {
            if let Some(f) = f {
                filter::reveal(s, &id, &files, f);
            }
            let spy = s.spies.entry(id.clone()).or_default();
            spy.hunks.clear();
            spy.aimed = f;
            spy.file = f.filter(|&f| f < files.len()).map(|f| Picked::new(f, Row::FileHeader(f)));
            match f.and_then(|f| Some((f, files.get(f)?))) {
                Some((f, file)) => {
                    s.collapsed.remove(&s.fold_key(&id, &file.id()));
                    if !kit_diff::to_file(s, tx, &id, f) {
                        land(tx, Tab::Changes, format!("file:{}", file.id()), 0.0);
                    }
                }
                None => {
                    kit_diff::to_top(s, tx, &id);
                    tx.scroll_to_instant(scroll_key(&id, Tab::Changes), 0.0, 0.0);
                }
            }
        }
        Jump::Commit(c) => {
            let spy = s.spies.entry(id.clone()).or_default();
            spy.hunks.clear();
            spy.commit_aimed = c;
            match c {
                Some(c) => land(tx, Tab::Changes, format!("commit:{c}"), 0.0),
                None => tx.scroll_to_instant(scroll_key(&id, Tab::Changes), 0.0, 0.0),
            }
        }
        Jump::Hunk(f, l) => hunks::land_hunk(s, tx, &id, f, l),
        Jump::Line(thread) => {
            let threads = s.store.discussions.get(&id).and_then(Loadable::value).cloned().unwrap_or_default();
            let head = s.store.diff_refs.get(&id).map(|r| r.head_sha.as_str());
            let Some((f, l)) = threads.iter().find(|t| t.id == thread).and_then(|t| line_of(t, head, &files)) else { return };
            // The reader is in the thread's file now: V marks that one. A file the quick filter hides shows for it.
            filter::reveal(s, &id, &files, f);
            let (row, anchor) = row_for(&files, f, l);
            s.spies.entry(id.clone()).or_default().file = Some(Picked::new(f, row));
            threads::unfold(s, &id, &thread);
            hunks::aim_at_line(s, &id, &files, f, l);
            let key = format!("{id}|{}", files[f].id());
            s.collapsed.remove(&key);
            if waits_for_click(&files[f]) {
                s.expanded_large.insert(key);
            }
            if !kit_diff::to_line(s, tx, &id, f, l) {
                land(tx, Tab::Changes, format!("line:{f}:{anchor}"), LINE_ROOM);
            }
        }
        Jump::Thread(thread) => land(tx, Tab::Conversation, format!("thread:{thread}"), 0.0),
        Jump::Composer => {
            tx.scroll_into_view_in(Tab::Conversation.list_key(), "composer");
            focus_draft(s, tx, &DraftKey::Comment(id));
        }
    }
}

/// An analysis result may have no line in the current request (e.g. a reverted edit).
/// Fall back to the file header in that case.
pub fn open_source(s: &mut App, tx: &mut Tx, f: usize, line: Option<i64>) {
    let Some(id) = s.store.selected_id.clone() else { return };
    let Some(files) = s.store.review_files(&id).and_then(Loadable::value).cloned() else { return };
    let Some(file) = files.get(f) else { return };
    let Some(l) = line.and_then(|n| file.lines.iter().position(|l| l.new_number == Some(n))) else {
        return go(s, tx, Jump::File(Some(f)));
    };
    open_diff_line(s, tx, &id, &files, f, l);
}

fn open_diff_line(s: &mut App, tx: &mut Tx, id: &str, files: &Rc<Vec<FileDiff>>, f: usize, l: usize) {
    history::remember(s);
    let file = &files[f];
    tx.instant();
    if commits::on() {
        prefs::update(|p| p.commits_mode = false);
    }
    s.detail_tabs.insert(id.to_owned(), Tab::Changes);
    filter::reveal(s, id, files, f);
    let (row, anchor) = row_for(files, f, l);
    s.spies.entry(id.to_owned()).or_default().file = Some(Picked::new(f, row));
    hunks::aim_at_line(s, id, files, f, l);
    let key = s.fold_key(id, &file.id());
    s.collapsed.remove(&key);
    if waits_for_click(file) {
        s.expanded_large.insert(key);
    }
    if !kit_diff::to_line(s, tx, id, f, l) {
        land(tx, Tab::Changes, format!("line:{f}:{anchor}"), LINE_ROOM);
    }
}

/// Scrolls `tab`'s row `key` to `at` points under the top of the page. A row far down a big diff
/// isn't built yet: revealing it builds it, then it lands.
fn land(tx: &mut Tx, tab: Tab, key: String, at: f32) {
    tx.scroll_into_view_in(tab.list_key(), key.clone());
    tx.scroll_key_to(format!("{}/{key}", tab.list_key()), at);
}

/// Whether the Changes tab lists commits rather than files.
pub fn lists_commits() -> bool {
    commits::on()
}

/// `[` and `]`: the previous or next commit's header at the top, in commit mode. False in file
/// mode, where the keys are for typing.
pub fn step_commit(s: &mut App, tx: &mut Tx, by: i64) -> bool {
    commits::step(s, tx, by)
}

/// J and K: on the Changes tab, the next or previous file's header at the top; on another tab J
/// opens the Changes tab. False with nothing open.
pub fn step(s: &mut App, tx: &mut Tx, by: i64) -> bool {
    if commits::on() {
        return commits::step(s, tx, by);
    }
    let Some(id) = s.store.selected_id.clone() else { return false };
    if s.tab(&id) != Tab::Changes {
        if by > 0 {
            history::remember(s);
            go(s, tx, Jump::Tab(Tab::Changes));
        }
        return true;
    }
    let files = s.store.review_files(&id).and_then(Loadable::value).cloned();
    let from = s.spies.get(&id).and_then(|spy| spy.hunks.aimed().map(|(f, _)| f).or(spy.aimed).or(spy.top));
    if let (Some(files), Some(item)) = (&files, s.store.item(&id))
        && guide::applies(s, item, files)
    {
        let order = guide::order(s, item, files, &filter::current(s, item, files));
        let at = from.and_then(|f| order.iter().position(|&i| i == f));
        let target = step_file(at, by, order.len()).map(|i| order[i]);
        go(s, tx, Jump::File(target));
        return true;
    }
    // Only the files the quick filter leaves are stepped through, and only when it hides some.
    let shown = files.as_ref().zip(s.store.item(&id)).and_then(|(files, item)| filter::shown(s, item, files));
    let to = step_to(shown.as_deref(), files.map_or(0, |f| f.len()), from, by);
    go(s, tx, Jump::File(to));
    true
}

/// N and P (`open`), ⇧N and ⇧P: the next or previous thread, open ones only or every one. On the
/// Changes tab it's the threads on the diff's lines, in their order, each shown under its line;
/// elsewhere the Conversation tab opens at the thread's card. It starts from the thread it last
/// went to while that's on screen, or else from the first row on screen, and stops at the ends,
/// saying so. False with nothing open.
pub fn step_thread(s: &mut App, tx: &mut Tx, forward: bool, open: bool) -> bool {
    let Some(id) = s.store.selected_id.clone() else { return false };
    let tab = if s.tab(&id) == Tab::Changes { Tab::Changes } else { Tab::Conversation };
    let (threads, places) = thread_places(s, &id, tab);
    let mut spy = s.spies.get(&id).cloned().unwrap_or_default();
    if tab == Tab::Changes && (commits::on() || s.store.scoped(&id)) {
        // The rows on screen are a commit's, not the request's: N starts from the first thread, P from the last.
        spy.first[0] = if forward { (0, 0) } else { (usize::MAX, 0) };
    }
    // Use visual ranks for traversal, keeping original file indices for the jump.
    let mut order: Vec<_> = places.iter().filter(|(_, t)| !open || is_open(&threads[*t])).copied().collect();
    if tab == Tab::Changes
        && !s.store.scoped(&id)
        && let Some(files) = s.store.diffs.get(&id).and_then(Loadable::value)
        && let Some(item) = s.store.item(&id).filter(|m| guide::applies(s, m, files))
    {
        let mut ranks = vec![0; files.len()];
        for (rank, f) in guide::order(s, item, files, &filter::current(s, item, files)).into_iter().enumerate() {
            ranks[f] = rank;
        }
        for ((file, _), _) in &mut order {
            *file = ranks[*file];
        }
        order.sort();
        if let Some(rank) = ranks.get(spy.first[0].0) {
            spy.first[0].0 = *rank;
        }
    }
    let on = spy.thread[slot(tab)].as_ref().and_then(|p| order.iter().find(|(_, t)| threads[*t].id == p.what)).copied();
    let kind = if open { "open threads" } else { "threads" };
    let Some(t) = thread_after(&order, on, spy.first[slot(tab)], forward) else {
        tx.instant();
        let line = match (order.is_empty(), tab) {
            (true, Tab::Changes) => format!("No {kind} on the changed lines"),
            (true, _) => format!("No {kind}"),
            (false, _) => format!("No {kind} further {}", if forward { "down" } else { "up" }),
        };
        s.store.show(&line);
        return true;
    };
    let jump = pick(s, &id, tab, &threads[t].id, &places, t);
    go(s, tx, jump);
    true
}

/// Each thread's place on `tab` of request `id`, and its index, in the tab's order: (file, line)
/// for those on the diff's lines in the changes, (index, 0) for every one in the conversation.
fn thread_places(s: &App, id: &str, tab: Tab) -> (Rc<Vec<Discussion>>, Vec<((usize, usize), usize)>) {
    let threads = s.store.discussions.get(id).and_then(Loadable::value).cloned().unwrap_or_default();
    let places = if tab == Tab::Changes {
        let files = s.store.diffs.get(id).and_then(Loadable::value).cloned().unwrap_or_default();
        let head = s.store.diff_refs.get(id).map(|r| r.head_sha.as_str());
        let placed = Placed::new(&threads, head, &files);
        let mode = prefs::read(|p| p.diff_mode);
        // In Inline and Split a row can hold two lines, out of their order: a thread goes by its row's place.
        let place = |(f, l): (usize, usize)| match files.get(f) {
            Some(file) if mode != DiffMode::Unified => (f, diff::items(file, mode).iter().find(|i| i.has(l)).map_or(l, |i| i.place())),
            _ => (f, l),
        };
        // N and P go by the threads the Changes tab shows: those on a file the quick filter hides are in the conversation.
        let filter = s.store.item(id).map(|item| filter::current(s, item, &files));
        let shown = |f: usize| filter.as_ref().is_none_or(|filter| !filter.is_hidden(f));
        let mut places: Vec<_> = placed.at.iter().enumerate().filter_map(|(t, at)| at.filter(|&(f, _)| shown(f)).map(|at| (place(at), t))).collect();
        places.sort();
        places
    } else {
        (0..threads.len()).map(|t| ((t, 0), t)).collect()
    };
    (threads, places)
}

/// Picks thread `t` (`thread` by id) on `tab` for the keys, and gives the jump that shows it.
fn pick(s: &mut App, id: &str, tab: Tab, thread: &str, places: &[((usize, usize), usize)], t: usize) -> Jump {
    let row = match places.iter().find(|(_, i)| *i == t) {
        Some(((f, l), _)) if tab == Tab::Changes => row_for(&s.store.diffs.get(id).and_then(Loadable::value).cloned().unwrap_or_default(), *f, *l).0,
        _ => Row::Thread(t),
    };
    s.spies.entry(id.to_string()).or_default().thread[slot(tab)] = Some(Picked::new(thread.to_string(), row));
    if tab == Tab::Changes { Jump::Line(thread.to_string()) } else { Jump::Thread(thread.to_string()) }
}

/// A thread of the selected request picked on `tab` as N would pick it, and the jump to it, for
/// the scenes. None when the tab doesn't show it.
pub fn pick_thread(s: &mut App, tab: Tab, thread: &str) -> Option<Jump> {
    let id = s.store.selected_id.clone()?;
    let (threads, places) = thread_places(s, &id, tab);
    let &(_, t) = places.iter().find(|(_, t)| threads[*t].id == thread)?;
    Some(pick(s, &id, tab, thread, &places, t))
}

/// The thread N or P is on, on the tab that's open: its id.
fn picked_thread(s: &App, id: &str) -> Option<String> {
    let tab = s.tab(id);
    if tab == Tab::Overview {
        return None;
    }
    s.spies.get(id)?.thread[slot(tab)].as_ref().map(|p| p.what.clone())
}

/// Fold Thread: folds the thread N or P is on, or opens it again.
pub fn fold_picked(s: &mut App, tx: &mut Tx) -> bool {
    threads::toggle_picked(s, tx)
}

/// Fold All Threads, or with `open` Unfold All Threads: the threads on the changes' lines.
pub fn fold_all(s: &mut App, tx: &mut Tx, open: bool) -> bool {
    threads::set_all(s, tx, open)
}

/// V, on the Changes tab: marks the file the reader is on viewed, folding it, and goes on to the
/// next file not viewed yet, as the checkbox on its header and then J would; on a file already
/// viewed, unmarks and unfolds it and stays. Above the first file it goes to the first not
/// viewed. False on another tab or with nothing open.
pub fn toggle_viewed(s: &mut App, tx: &mut Tx) -> bool {
    let Some(item) = s.store.selected().cloned() else { return false };
    if s.tab(&item.id) != Tab::Changes {
        return false;
    }
    if commits::on() {
        commits::toggle_viewed(s, &item.id);
        return true;
    }
    let files = s.store.review_files(&item.id).and_then(Loadable::value).cloned().unwrap_or_default();
    if files.is_empty() {
        return true;
    }
    // With the keyboard in the file list, V is for the row it's on.
    if files::toggle_viewed(s, tx, &item, &files) {
        return true;
    }
    let spy = s.spies.get(&item.id).cloned().unwrap_or_default();
    // The quick filter's hidden files aren't on the page to be marked or gone on to.
    let filter = filter::current(s, &item, &files);
    let shown = filter.shown();
    let hidden = filter.hidden_count();
    let every = match hidden {
        0 => "You’ve viewed every file.".to_string(),
        n => format!("You’ve viewed every file shown. {n} {} hidden by the quick filter.", if n == 1 { "file is" } else { "files are" }),
    };
    let on = spy
        .hunks
        .aimed()
        .map(|(f, _)| f)
        .or(spy.file.map(|p| p.what))
        .or(spy.aimed)
        .or(spy.top)
        .map(|f| f.min(files.len() - 1))
        .and_then(|f| shown.iter().position(|&o| o == f));
    let Some(at) = on else {
        match first_unviewed(s, &item) {
            Some(f) => go(s, tx, Jump::File(Some(f))),
            None => s.store.show(&every),
        }
        return true;
    };
    let f = shown[at];
    let now = guide::viewed(s, &files[f], &item) != Viewed::Yes;
    if now {
        // The file folds: a control among its lines hands the keyboard to its head.
        walk::fold_takes_focus(s, tx, &item.id, f);
    }
    // Capture the chapter before marking the file removes it from the guide.
    if now && guide::applies(s, &item, &files) {
        let next = guide::plan(s, &item, &files, &filter).after(f);
        set_viewed(s, &item, &files[f], true);
        if let Some(next) = next {
            go(s, tx, Jump::File(Some(next)));
        } else {
            go(s, tx, Jump::Tab(Tab::Overview));
            s.store.show(&every);
        }
        return true;
    }
    set_viewed(s, &item, &files[f], now);
    let viewed: Vec<bool> = shown.iter().map(|&o| s.store.viewed(&files[o], &item) == Viewed::Yes).collect();
    let next = if now { next_unviewed(&viewed, at).map(|i| shown[i]) } else { Some(f) };
    go(s, tx, Jump::File(Some(next.unwrap_or(f))));
    if next.is_none() {
        // The jump back to its header unfolds it; the file just marked stays folded.
        s.collapsed.insert(format!("{}|{}", item.id, files[f].id()));
        s.store.show(&every);
    }
    true
}

/// Marks a file viewed, folding it, or not, unfolding it: the Viewed checkbox and V.
fn set_viewed(s: &mut App, item: &MergeRequest, file: &FileDiff, now: bool) {
    let key = s.fold_key(&item.id, &file.id());
    if s.store.scoped(&item.id) {
        s.store.viewed_revision += 1;
        if now {
            s.store.scoped_marks.insert(file.id());
        } else {
            s.store.scoped_marks.remove(&file.id());
        }
        // Only transfer a mark if the two patches match.
        if let Some(full) = s.store.diffs.get(&item.id).and_then(Loadable::value).cloned()
            && let Some(current) = full.iter().find(|f| f.id() == file.id())
            && current.digest == file.digest
        {
            s.store.set_viewed(now, current, item);
        }
    } else {
        s.store.set_viewed(now, file, item);
    }
    if now {
        s.collapsed.insert(key);
    } else {
        s.collapsed.remove(&key);
    }
}

/// R: a reply to the thread N or P is on, with the caret in it; with none picked, how to pick one.
pub fn reply_to_picked(s: &mut App, tx: &mut Tx) -> bool {
    let Some(item) = s.store.selected().cloned() else { return false };
    let Some(thread) = picked_thread(s, &item.id) else {
        s.store.show("Press N to pick a thread to reply to.");
        return true;
    };
    let threads = s.store.discussions.get(&item.id).and_then(Loadable::value).cloned().unwrap_or_default();
    let Some(thread) = threads.iter().find(|t| t.id == thread) else { return false };
    if !takes_replies(thread) {
        let why = item.kind().draft_reply_limit(thread).filter(|_| thread.individual_note);
        s.store.show(why.unwrap_or("This thread takes no replies."));
        return true;
    }
    tx.instant();
    // On a folded thread the box needs the card.
    threads::unfold(s, &item.id, &thread.id);
    s.replying.insert(format!("{}|{}", item.id, thread.id));
    focus_draft(s, tx, &DraftKey::Reply(item.id.clone(), thread.id.clone()));
    true
}

/// C: the comment box at the end of the conversation, with the caret in it. False with nothing
/// open.
pub fn write_comment(s: &mut App, tx: &mut Tx) -> bool {
    let open = s.store.selected_id.is_some();
    if open {
        go(s, tx, Jump::Composer);
    }
    open
}

/// Clears the Changes tab's quick filter, as Show all does.
pub fn show_all_files(s: &mut App, tx: &mut Tx) {
    filter::show_all(s, tx);
}

/// The first file of `item` I haven't viewed, or have and it changed since, among those the quick
/// filter shows.
pub fn first_unviewed(s: &App, item: &MergeRequest) -> Option<usize> {
    let files = s.store.review_files(&item.id).and_then(Loadable::value)?;
    let filter = filter::current(s, item, files);
    if guide::applies(s, item, files) {
        return guide::plan(s, item, files, &filter).first();
    }
    files.iter().enumerate().position(|(f, file)| !filter.is_hidden(f) && s.store.viewed(file, item) != Viewed::Yes)
}

/// The conversation on its way: the outline of two threads, where the threads will be.
fn threads_loading(p: &Pal, k: &Kit) -> El {
    let thread = |name: f32, lines: usize| {
        let words = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(11.0)
            .pt(3.0)
            .child(Skeleton::new().size(name, 11.0).build(k))
            .child(Skeleton::new().height(11.0).lines(lines).build(k));
        let comment = row().w_full().padding(14.0).gap(10.0).items_start().child(Skeleton::new().circle(22.0).build(k)).child(words);
        col().w_full().radius(10.0).border(1.0, p.line).child(comment)
    };
    col().key("threads-loading").role("status").label("Loading the conversation…").w_full().gap(16.0).child(thread(132.0, 2)).child(thread(96.0, 3))
}

/// Centres a row's content in its tab's column, the reading measure or the changes' wider one,
/// with the page's margins.
fn frame(tab: Tab, room: Room, count: usize, i: usize, top: f32, content: El) -> El {
    // A card with no room for the bar written out has none to spare for wide margins either.
    let reading = if room == Room::Wide { 44.0 } else { 22.0 };
    let (width, inset) = if tab == Tab::Changes { (PAGE_WIDTH, CHANGES_INSET) } else { (READING_WIDTH, reading) };
    let mut outer = row().w_full().px(inset).justify_center();
    if i == 0 {
        outer = outer.pt(top);
    }
    if i + 1 == count {
        outer = outer.pb(PAGE_BOTTOM);
    }
    outer.child(col().w_full().max_w(width).child(content))
}

/// Row `i` of a tab's page, before the page's margins go round it.
fn row_content(s: &App, page: &Page, tab: Tab, rows: &[Row], i: usize) -> El {
    let p = &page.look.p;
    let k = &*page.look.k;
    let item = &page.item;
    let what = match tab {
        Tab::Changes if commits::on() => "commits",
        Tab::Changes => "changes",
        _ => "conversation",
    };
    let content = match &rows[i] {
        Row::Header => header(s, p, k, item),
        Row::Description if s.editing_request(&item.id).is_some() => crate::ui::manage::description_editor(s, p, k, item).unwrap_or_else(el),
        Row::Description => {
            let body = if item.description.trim().is_empty() {
                text("No description.").font(serif(16.0, 400.0).italic()).color(p.tertiary)
            } else {
                markdown::markdown(
                    s,
                    p,
                    k,
                    Doc {
                        key: &item.id,
                        source: &item.description,
                        base: item.project_url(),
                        forge: item.kind(),
                        size: 16.0,
                        serif: true,
                        streaming: false,
                        in_thread: true,
                        secondary: false,
                    },
                )
            };
            el().w_full().max_w(READING_WIDTH).pt(30.0).child(body)
        }
        Row::Standing if !item.is_open() => how_it_ended_here(s, p, item),
        Row::Standing if page.mine => before_it_merges(s, p, item),
        Row::Standing => standing(s, p, page),
        Row::Loading if tab == Tab::Conversation => threads_loading(p, k),
        Row::Loading => row()
            .gap(8.0)
            .center_y()
            .child(Spinner::new().size(14.0).build(k))
            .child(text(format!("Loading the {what}…")).font(ui(13.0, 400.0)).color(p.secondary)),
        Row::Failed(message) => load_failed(p, k, item, tab, what, message),
        Row::Empty(message) => el().child(text(*message).font(ui(13.0, 400.0)).color(p.tertiary)),
        Row::SinceHead => since::head(p, page, page.since.as_deref().unwrap()),
        Row::SinceNote => since::note(p, page.since.as_deref().unwrap()),
        Row::ListHead => list_head(s, p, page),
        Row::ModeBar => commits::mode_bar(page),
        Row::CommitHead => commits::head(s, p, page),
        Row::CommitEntry(c) => commits::entry(s, p, page, *c),
        Row::CommitSection(c) => commits::section(s, p, page, *c),
        Row::CommitFile(f) => commits::file_header(p, page, *f),
        Row::Folder(d) => folder_row(s, p, page, *d, files::seat(s, page, rows, i)),
        Row::Entry(f) => entry_row(s, p, page, *f, files::seat(s, page, rows, i)),
        Row::AllHidden => filter::all_hidden(p, page),
        Row::NoMatch => files::no_match(s, p, page),
        Row::ListEnd => {
            el().w_full().pb(14.0).child(el().w_full().h(6.0).fill(p.well).corners([0.0, 0.0, 10.0, 10.0]).border_sides([0.0, 1.0, 1.0, 1.0], p.line))
        }
        Row::FileHeader(f) => file_header(s, p, page, *f),
        Row::Exports(f) => exports::disclosure(s, p, page, *f),
        Row::Export(f, l) => exports::item(p, page, *f, *l),
        Row::Notice(f, message, expands) => notice(s, p, page, *f, message, *expands),
        Row::Picture(f) => image_diff::compare(s, p, k, page, *f),
        Row::Top(_) => top_row(s, p, page, rows, i),
        Row::Line(f, l) => line_row(s, p, k, page, *f, *l),
        Row::Merged(f, old, new) => merged_row(s, p, k, page, *f, *old, *new),
        Row::Split(f, old, new) => split_row(s, p, k, page, *f, *old, *new),
        Row::Gap(f, gap) => gap_row(s, p, k, page, *f, gap),
        Row::Shown(f, new, old) => shown_row(s, p, k, page, *f, *new, *old),
        Row::Footer(_) => {
            el().w_full().pb(14.0).child(el().w_full().h(10.0).fill(p.paper).corners([0.0, 0.0, 10.0, 10.0]).border_sides([0.0, 1.0, 1.0, 1.0], p.strong_line))
        }
        Row::Thread(t) => {
            let head = if page.placed.at[*t].is_some() { Head::Link } else { Head::Place };
            let thread = &page.threads[*t];
            let here = is_here(s, item, Tab::Conversation, thread);
            el().w_full().pt(if i == 0 { 0.0 } else { 16.0 }).child(thread_card(s, p, k, item, thread, head, here))
        }
        Row::Composer => el().w_full().pt(if i == 0 { 0.0 } else { 24.0 }).child(composer(
            s,
            p,
            k,
            DraftKey::Comment(item.id.clone()),
            "Leave a comment. Markdown works.",
            "Comment",
            false,
        )),
        Row::Pipeline => crate::ui::pipeline::section(s, p, k, item),
    };
    content
}

/// A tab whose load failed: what the forge said, and the way to ask it again. The key is one
/// the whole page has once, so the keyboard stays on it while the load runs and fails again.
fn load_failed(p: &Pal, k: &Kit, item: &MergeRequest, tab: Tab, what: &str, message: &str) -> El {
    let it = item.clone();
    let again = action_button(p, "load-again", Some(&I::REFRESH), "Try Again", false, true).label(format!("Try loading the {what} again")).on_press(
        move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            match tab {
                Tab::Changes if commits::on() => s.store.reload_commits(&it),
                _ => s.store.reload_details(&it),
            }
        },
    );
    Callout::danger().role("alert").description(format!("Couldn’t load the {what}: {message}")).action(again).build(k).max_w(READING_WIDTH)
}

/// A part's title over a rule.
fn heading(p: &Pal, title: &str) -> El {
    col()
        .w_full()
        .pt(44.0)
        .child(rule(p))
        .child(text(title.to_string()).font(serif(22.0, SEMIBOLD).lines(1.25)).color(p.text).pt(22.0).selectable(true).selection_color(p.selection()))
}

/// Where the review stands, in one sentence: what's left to view and which threads are open.
fn sum_up(s: &App, page: &Page) -> String {
    let item = &page.item;
    let open = page.threads.iter().filter(|t| is_open(t)).count();
    let viewed = s.store.viewed_count(&page.files, item);
    let files = match page.files.len() - viewed {
        _ if !page.changes || page.files.is_empty() => None,
        0 => Some("You’ve viewed every file".to_string()),
        1 => Some("1 file still to view".to_string()),
        n => Some(format!("{n} files still to view")),
    };
    let threads = match open {
        _ if !page.talk => None,
        0 => Some("no threads are open".to_string()),
        1 => Some("1 thread is open".to_string()),
        n => Some(format!("{n} threads are open")),
    };
    match (files, threads) {
        (Some(files), Some(threads)) => format!("{files}, and {threads}."),
        (Some(files), None) => format!("{files}."),
        (None, Some(threads)) => format!("{}{}.", threads[..1].to_uppercase(), &threads[1..]),
        (None, None) => "There’s nothing to sum up yet.".to_string(),
    }
}

/// The end of the overview of a request I'm reviewing: where the review stands, and the way into
/// the changes at the first file not viewed yet.
fn standing(s: &App, p: &Pal, page: &Page) -> El {
    if page.since.is_some() || (guide::guided(s, &page.item) && !page.files.is_empty()) {
        return guide::overview(s, p, page);
    }
    let (title, jump) = match first_unviewed(s, &page.item) {
        Some(f) => {
            let path = &page.files[f].new_path;
            (format!("Start with {}", path.rsplit('/').next().unwrap_or(path)), Jump::File(Some(f)))
        }
        None => ("See the Changes".to_string(), Jump::Tab(Tab::Changes)),
    };
    let start = action_button(p, "start-changes", None, &title, false, true).on_press(move |s: &mut App, tx: &mut Tx| go(s, tx, jump.clone()));
    col().w_full().pt(34.0).child(rule(p)).child(
        row()
            .w_full()
            .pt(20.0)
            .gaps(12.0, 16.0)
            .center_y()
            .flex_wrap()
            .child(
                text(sum_up(s, page))
                    .font(serif(16.0, 400.0).lines(1.6))
                    .color(p.text)
                    .wrap()
                    .selectable(true)
                    .selection_color(p.selection())
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0),
            )
            .child(start),
    )
}

/// The end of the overview of an open request of my own: what stands between it and its merge.
fn before_it_merges(s: &App, p: &Pal, item: &MergeRequest) -> El {
    col().w_full().gap(14.0).child(heading(p, "Before it merges")).child(crate::ui::mine::checklist(s, p, item))
}

/// The end of the overview of a request that's merged or closed, mine or not: there's nothing
/// left to review or to do.
fn how_it_ended(p: &Pal, item: &MergeRequest) -> El {
    let end = if item.state == "merged" { "was merged" } else { "was closed without merging" };
    col().w_full().gap(14.0).child(heading(p, "How it ended")).child(
        text(format!("This {} {end}.", item.kind().noun()))
            .font(serif(16.0, 400.0).lines(1.6))
            .color(p.text)
            .wrap()
            .selectable(true)
            .selection_color(p.selection()),
    )
}

/// How a request ended, and on one of mine just closed, the way to reopen it.
fn how_it_ended_here(s: &App, p: &Pal, item: &MergeRequest) -> El {
    let ended = how_it_ended(p, item);
    match crate::ui::manage::reopen_button(s, p, item) {
        Some(reopen) => ended.child(row().child(reopen)),
        None => ended,
    }
}

/// The Conversation tab at the first thread someone can still resolve.
pub fn jump_to_open_thread(s: &mut App, tx: &mut Tx) {
    destination::thread(s, tx, None);
}

/// Whether a thread that can be resolved has been; none for one that can't (a plain comment).
fn resolved(thread: &Discussion) -> Option<bool> {
    let mut notes = thread.notes.iter().filter(|n| !n.system && !n.pending).peekable();
    (notes.peek()?.resolvable == Some(true)).then(|| notes.all(|n| n.resolved == Some(true)))
}

/// A thread someone can still resolve.
fn is_open(thread: &Discussion) -> bool {
    resolved(thread) == Some(false)
}

/// Approve, or Revoke Approval once approved, as the `room` allows: written out, then Revoke
/// for short, then their icons alone, named in full in their labels and tips.
fn approval_button(s: &App, p: &Pal, item: &MergeRequest, room: Room) -> El {
    // With comments pending the filled button is Review's; Approve waits as a neutral one. So
    // it does where approving is rarely the next step, and its tip says which.
    let pending = s.store.pending_count(item);
    let quiet = approve_is_quiet(item).filter(|_| pending == 0);
    let prominent = pending == 0 && quiet.is_none();
    let idle = s.store.busy.is_none();
    if i_approved(s, item) {
        let it = item.clone();
        let revoke = match room {
            Room::Wide => action_button(p, "revoke", Some(&I::UNDO), "Revoke Approval", false, idle),
            Room::Narrow => action_button(p, "revoke", Some(&I::UNDO), "Revoke", false, idle).label("Revoke Approval").help("Revoke Approval"),
            Room::Tight => action_icon_button(p, "revoke", &I::UNDO, "Revoke Approval", false, idle),
        };
        revoke.on_press(move |s: &mut App| {
            if s.store.busy.is_none() {
                s.store.unapprove(&it)
            }
        })
    } else {
        // With comments pending it opens the review panel, where they go out with the approval,
        // and its face says it opens something: "Approve…", as the command is "Finish Review…".
        let title = if pending > 0 { "Approve…" } else { "Approve" };
        // Pressed with nothing pending it approves, which it can't before the changes are here
        // to have been read: it waits for them, and its tip says so.
        if let Some(why) = s.store.approval_waits(item).filter(|_| pending == 0) {
            let waiting = match room {
                Room::Tight => action_icon_button_waiting(p, APPROVE_BUTTON, &I::SEAL_CHECK, title, why),
                _ => action_button_waiting(p, APPROVE_BUTTON, Some(&I::CHECK), title, why),
            };
            // A scene holds its tip open, to draw it.
            return waiting.help_open(s.tip_held == Some(APPROVE_BUTTON));
        }
        let approve = match room {
            // Its icon alone is a seal: a bare tick in a bordered square reads as a checkbox.
            Room::Tight => action_icon_button(p, APPROVE_BUTTON, &I::SEAL_CHECK, title, prominent, idle),
            // Written out with its three dots it's a word longer than the tabs beside Ask have
            // room for, so there it goes without its tick.
            Room::Narrow if pending > 0 => action_button(p, APPROVE_BUTTON, None, title, prominent, idle),
            _ => action_button(p, APPROVE_BUTTON, Some(&I::CHECK), title, prominent, idle),
        };
        let approve = match (pending, quiet) {
            // Its name and keys, then why it isn't the filled button; said to a screen reader
            // whether or not it has keys for the tip to carry it.
            (0, Some(why)) => Tip::new("Approve").command("approve").row(why).on(approve.description(why)),
            (0, None) => approve.tip_if_keys("Approve", "approve"),
            (1, _) => approve.tip_for("Opens your review, to send your pending comment with the approval", "approve"),
            _ => approve.tip_for("Opens your review, to send your pending comments with the approval", "approve"),
        };
        // A scene holds its tip open, to draw it.
        approve.help_open(s.tip_held == Some(APPROVE_BUTTON)).on_press(actions::approve)
    }
}

/// Why Approve isn't the filled button on a request with nothing pending: it's still a draft,
/// or its pipeline failed, and approving is rarely what comes next. The button is as it is
/// with comments pending, neutral and working, so the loudest thing on screen isn't the step
/// least likely to be right.
pub(super) fn approve_is_quiet(item: &MergeRequest) -> Option<&'static str> {
    if item.draft {
        Some("Still a draft")
    } else if item.pipeline == Some(PipelineStatus::Failed) {
        Some("Its pipeline failed")
    } else {
        None
    }
}

/// Viewed, changed since, or not yet, its marks knocked out in `ink` (the surface under them).
fn viewed_mark(p: &Pal, state: Viewed, ink: rune::Color) -> El {
    match state {
        Viewed::Yes => filled_mark(&I::DISC, &I::SMALL_CHECK, p.green, ink, 12.0).help("Viewed"),
        Viewed::Changed => filled_mark(&I::DISC, &I::DOT, p.amber, ink, 12.0).help("Changed since you viewed it"),
        Viewed::No => icon(&I::PLAIN_CIRCLE, 12.0).color(p.tertiary).help("Not viewed yet"),
    }
}

// MARK: Header

fn header(s: &App, p: &Pal, k: &Kit, item: &MergeRequest) -> El {
    let mut top = row()
        .gap(8.0)
        .center_y()
        .child(text(item.project_path.clone()).font(mono(12.0, 400.0)).color(p.tertiary).single_line().truncate().shrink().min_w(0.0))
        .child(text(format!("{}{}", item.kind().reference_mark(), item.iid)).font(mono(12.0, MEDIUM)).color(p.secondary).single_line());
    if item.draft {
        top = top.child(chip(p, None, "Draft", p.secondary, None, false));
    }
    if item.state == "merged" {
        top = top.child(chip(p, Some(&I::MERGE), "Merged", p.blue, None, false));
    }
    if item.state == "closed" {
        top = top.child(chip(p, Some(&I::CLOSE), "Closed", p.red, None, false));
    }
    let mine = s.store.is_mine(item);
    let editing = s.editing_request(&item.id).is_some();
    if mine && item.is_open() && !editing {
        top = top.child(el().grow(1.0)).child(crate::ui::manage::edit_button(p, item).my(-6.0));
    }
    let title = match crate::ui::manage::title_field(s, p, k, item) {
        Some(field) => field,
        None => text(item.title.clone())
            .font(serif(27.0, SEMIBOLD).lines(1.15).tracking(-0.2))
            .color(p.text)
            .wrap()
            .selectable(true)
            .selection_color(p.selection())
            .w_full()
            .max_w(READING_WIDTH),
    };
    let mut c = col()
        .w_full()
        .gap(14.0)
        .child(top)
        .child(title)
        .child(if mine { opened_line(s, p, item) } else { request_line(s, p, item) })
        .child(chips(p, item, mine));
    if mine && item.is_open() {
        c = c.child(crate::ui::mine::next_step(s, p, item).mt(4.0));
    }
    let stack = if mine { crate::ui::mine::stack_section(s, p, item) } else { crate::ui::stack::section(s, p, item) };
    if let Some(stack) = stack {
        c = c.child(stack.pt(2.0));
    }
    c.child(reviewers(s, p, item))
}

/// "You opened this 2 days ago", for a merge request of my own.
fn opened_line(s: &App, p: &Pal, item: &MergeRequest) -> El {
    let line = format!("You opened this {}", relative(item.created_at));
    row()
        .gap(8.0)
        .center_y()
        .child(crate::ui::hover::person_stop(avatar(s, p, &item.author, 22.0), p, "author", item.author.name.clone(), &item.author, item))
        .child(rich(line, vec![Span::new(0, 3).weight(SEMIBOLD).color(p.text)]).font(ui(13.0, 400.0)).color(p.secondary).help(long_date(item.created_at)))
}

fn request_line(s: &App, p: &Pal, item: &MergeRequest) -> El {
    let asker = item.requested_by.clone().unwrap_or_else(|| item.author.clone());
    let (name, rest) = if item.requested_at_is_guess {
        (item.author.name.clone(), format!(" opened this {}", relative(item.created_at)))
    } else {
        let verb = if item.was_re_requested() { " re-requested your review " } else { " requested your review " };
        (asker.name.clone(), format!("{verb}{}", relative(item.requested_at)))
    };
    let line = format!("{name}{rest}");
    let spans = vec![Span::new(0, name.len()).weight(SEMIBOLD).color(p.text)];
    // The picture and the sentence keep to one row, the sentence wrapping in what the picture
    // leaves; only what's said after it goes to a line of its own on a narrow card.
    let asked = row()
        .gap(8.0)
        .items_start()
        .shrink()
        .min_w(0.0)
        .child(crate::ui::hover::person_stop(avatar(s, p, &asker, 22.0), p, "asker", asker.name.clone(), &asker, item))
        .child(
            rich(line, spans).font(ui(13.0, 400.0).lines(18.0 / 13.0)).color(p.secondary).wrap().shrink().min_w(0.0).pt(2.0).help(long_date(item.requested_at)),
        );
    let mut r = row().w_full().gap(8.0).center_y().flex_wrap().child(asked);
    if item.requested_by.as_ref().map(|r| &r.username) != Some(&item.author.username) {
        r = r.child(text(format!("· by {}", item.author.name)).font(ui(13.0, 400.0)).color(p.tertiary));
    }
    if item.was_re_requested() {
        r = r.child(text(format!("· first asked {}", month_day(item.first_requested_at))).font(ui(13.0, 400.0)).color(p.tertiary));
    }
    r
}

fn chips(p: &Pal, item: &MergeRequest, mine: bool) -> El {
    let branch = item.source_branch.clone();
    // Its name says what a press does; the chip's own text, both branches, is read after it.
    let copies = chip(p, Some(&I::BRANCH), &format!("{} → {}", item.source_branch, item.target_branch), p.secondary, None, true)
        .key("branch")
        .role("button")
        .label(format!("Copy branch name {branch}"))
        .help("Copy the source branch’s name")
        .hover(p.hover)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.copy(branch.clone());
            s.store.show(&format!("Copied {branch}"));
        });
    let mut r = row().w_full().gap(6.0).flex_wrap().child(reach(p, copies));
    let files = if item.file_count == 1 { "file" } else { "files" };
    // The same green and red as the file list, so the totals read as the sum of its rows.
    r = r.child(
        row()
            .h(22.0)
            .px(8.0)
            .gap(6.0)
            .center_y()
            .radius(6.0)
            .fill(p.hover)
            .child(text(format!("+{}", item.additions)).font(mono(12.0, 400.0)).color(p.green).single_line())
            .child(text(format!("−{}", item.deletions)).font(mono(12.0, 400.0)).color(p.removed).single_line())
            .child(text(format!("· {} {files}", item.file_count)).font(mono(12.0, 400.0)).color(p.secondary).single_line()),
    );
    if let Some(pipe) = item.pipeline {
        r = r.child(
            row()
                .h(22.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(p.hover)
                .child(pipeline_dot(p, pipe))
                .child(text(format!("Pipeline {}", pipe.label().to_lowercase())).font(ui(12.0, MEDIUM)).color(p.secondary).single_line()),
        );
    }
    // On my own, the next step says where the merge stands, stack and all.
    if item.is_open() && !mine {
        if let Some(status) = item.merge_status_label() {
            let tint = if item.merge_status.as_deref() == Some("conflict") { p.red } else { p.secondary };
            r = r.child(chip(p, None, status, tint, None, false));
        }
    }
    for label in &item.labels {
        let (fill, tint) = match p.label_colors(&label.color) {
            Some((bg, fg)) => (Some(bg), fg),
            None => (None, p.secondary),
        };
        r = r.child(chip(p, None, &label.title, tint, fill, false));
    }
    r
}

fn reviewers(s: &App, p: &Pal, item: &MergeRequest) -> El {
    let me = s.store.me_of(item.kind()).map(|m| m.username.clone());
    let mut r = row().gap(14.0).center_y().flex_wrap().child(text("Reviewers").font(ui(12.0, MEDIUM)).color(p.tertiary));
    for reviewer in &item.reviewers {
        let name = if Some(&reviewer.person.username) == me.as_ref() { "You".to_string() } else { reviewer.person.name.clone() };
        let mark =
            if reviewer.state == ReviewState::Unreviewed { icon(&I::DASHED_CIRCLE, 12.0).color(p.secondary) } else { state_icon(p, reviewer.state, 12.0) };
        let line = row()
            .gap(6.0)
            .center_y()
            .help(reviewer.state.label())
            .child(avatar(s, p, &reviewer.person, 18.0))
            .child(text(name).font(ui(12.0, MEDIUM)).color(p.text).single_line())
            .child(mark);
        // The whole line is what their card hangs from: it says the state the tooltip would.
        // And it is a Tab stop while the card is on: few of them, once, at the head of the page.
        let said = format!("{}, {}", reviewer.person.name, reviewer.state.label());
        r = r.child(crate::ui::hover::person_stop(line.radius(5.0), p, &format!("reviewer-{}", reviewer.person.username), said, &reviewer.person, item));
    }
    if item.is_open() && s.store.is_mine(item) {
        r = r.child(crate::ui::manage::reviewers_button(s, p, item).ml(-8.0).my(-5.0));
    }
    r
}

fn i_approved(s: &App, item: &MergeRequest) -> bool {
    let Some(me) = s.store.me_of(item.kind()) else { return false };
    item.approved_by.iter().any(|a| a.eq_ignore_ascii_case(&me.username))
}

// MARK: Changes

/// The file list's head: how many of the files I've viewed, in words and as a bar, and under it
/// the quick filter's chips when it's on. The count is of every file, hidden or not.
fn list_head(s: &App, p: &Pal, page: &Page) -> El {
    let files = &page.files;
    let narrow = page.room != Room::Wide;
    // Below the Wide room the diff's layout is a menu, so the toolbar stays one line; the count
    // shortens too where the reading order or the checkpoint's tools want the room.
    let compact = narrow && (guide::offers(s, &page.item, files) || guide::local_tools(s, &page.item));
    let (viewed, status) = viewed_status(s, page, compact);
    let done = viewed == files.len() && viewed > 0;
    // The chips take what the toolbar has free, and a row of their own only when that's too little.
    let inline = chips_on_toolbar(s, page);
    let tight = inline == Some(OnToolbar::Tight);
    // On a return visit the rows say why their files come first, so the reading order keeps
    // only its menu, in this toolbar, and no line of its own.
    let order = since::marks_files(page.since.as_deref()).then(|| guide::order_menu(s, p, page, narrow || tight)).flatten();
    // Below the Wide room the count's bar gives its place to that menu: the two don't both fit.
    let bar = (!tight && (!narrow || order.is_none()))
        .then(|| progress_bar(p, viewed as f32 / files.len().max(1) as f32, if narrow { 36.0 } else { PROGRESS_BAR }).a11y_hidden());
    let progress =
        row().gap(PROGRESS_GAP).center_y().child(text(status).font(status_font()).color(if done { p.green } else { p.secondary }).single_line()).children(bar);
    let toolbar = row()
        .min_h(34.0)
        .px(12.0)
        .gap(if narrow { 8.0 } else { TOOLBAR_GAP })
        .center_y()
        .flex_wrap()
        .child(commits::mode_switch(&page.look.k, false))
        .child(progress)
        .children(files::field(s, p, &page.look.k, page))
        .children(inline.and_then(|_| filter::chips(p, page)));
    let mode = if narrow { diff_menu(p) } else { diff_switch(&page.look.k) };
    let toolbar = toolbar.child(row().grow(1.0).gap(4.0).center_y().justify_end().children(order).child(mode));
    let mut head = list_edge(p, true).child(toolbar);
    if guide::local_tools(s, &page.item) {
        head = head.child(guide::toolbar(s, p, page));
    }
    if let Some(line) = guide::order_line(s, p, page) {
        head = head.child(line);
    }
    match filter::bar(p, page).filter(|_| inline.is_none()) {
        Some(bar) => head.child(bar),
        None => head,
    }
}

/// Unified, Inline and Split as a menu named for the one that shows, where the switch has no room.
fn diff_menu(p: &Pal) -> El {
    let now = prefs::read(|p| p.diff_mode);
    ChromeButton::new("diff-view-menu", now.name())
        .icon(&I::CHEVRON_DOWN, 10.0)
        .style(Chrome::Text)
        .build(p)
        .help("Diff view")
        .focusable(true)
        .press_on_return()
        .on_press(|_: &mut App, tx: &mut Tx| {
            let mut menu = PopupMenu::new();
            for mode in DiffMode::ALL {
                menu = menu.item(PopupItem::new(mode.name(), mode.name()));
            }
            crate::ui::popup::menu(tx, menu, "diff-view-menu", |_: &mut App, pick, _| {
                if let Some(mode) = DiffMode::ALL.iter().find(|m| Some(m.name()) == pick.as_deref()) {
                    prefs::update(|p| p.diff_mode = *mode);
                }
            });
        })
}

/// Unified, Inline and Split as one control, the same as the Files and Commits switch beside it;
/// a pick lays the diffs out at once.
pub fn diff_switch(k: &Kit) -> El {
    let now = prefs::read(|p| p.diff_mode);
    let names: Vec<&str> = DiffMode::ALL.iter().map(|m| m.name()).collect();
    SegmentedControl::new(&names, DiffMode::ALL.iter().position(|&m| m == now))
        .label("Diff view")
        .fit()
        .on_pick(|_: &mut App, index: usize, tx: &mut Tx| {
            tx.instant();
            prefs::update(|p| p.diff_mode = DiffMode::ALL[index]);
        })
        .build(k)
}

/// A slice of the file list's card: its sides, and with `top` its rounded top too. The list is
/// one card drawn a row at a time, so a request touching thousands of files builds only the
/// rows in sight.
fn list_edge(p: &Pal, top: bool) -> El {
    let edge = col().w_full().px(1.0).fill(p.well);
    if top { edge.pt(6.0).corners([10.0, 10.0, 0.0, 0.0]).border_sides([1.0, 1.0, 0.0, 1.0], p.line) } else { edge.border_sides([0.0, 1.0, 0.0, 1.0], p.line) }
}

/// What remembers whether a folder of `item`'s file list is open.
fn folder_key(id: &str, path: &str) -> String {
    format!("{id}|{path}")
}

/// Whether folder `d` of `item`'s file list is open: as it was left, or as the list's length
/// decides; in a list the experimental filter narrows, as that says.
fn folder_open(s: &App, item: &MergeRequest, tree: &FileTree, d: usize) -> bool {
    let path = &tree.folders[d].path;
    files::narrowed_open(s, &item.id, path).unwrap_or_else(|| s.folders.get(&folder_key(&item.id, path)).copied().unwrap_or_else(|| tree.opens(d)))
}

/// How far a row of the file list sits in for each folder it's in: a child's icon lines up
/// under its folder's name.
const LIST_INDENT: f32 = 22.0;

/// A folder of the file list: its path from the folder it's in, how many files it holds (or of
/// them I've viewed, once I've viewed some), their lines, and a viewed mark for the lot. A click
/// opens or closes it, at once. The keyboard reaches it as a tree's row (`files`).
fn folder_row(s: &App, p: &Pal, page: &Page, d: usize, seat: files::Seat) -> El {
    let item = &page.item;
    let folder = &page.tree.folders[d];
    let (id, path) = (item.id.clone(), folder.path.clone());
    let open = folder_open(s, item, &page.tree, d);
    // In a list the experimental filter narrows, the row speaks of the files it leaves.
    let listed = files::folder(page, d);
    let states: Vec<Viewed> = listed.files.iter().map(|&f| s.store.viewed(&page.files[f], item)).collect();
    let viewed = states.iter().filter(|v| **v == Viewed::Yes).count();
    let total = listed.files.len();
    let state = if viewed == total {
        Viewed::Yes
    } else if states.contains(&Viewed::Changed) {
        Viewed::Changed
    } else {
        Viewed::No
    };
    let tally = match (viewed, total) {
        (0, 1) => "1 file".to_string(),
        (0, n) => format!("{n} files"),
        (v, n) if v == n => format!("{n} viewed"),
        (v, n) => format!("{v} of {n} viewed"),
    };
    let tip = match state {
        Viewed::Yes => "Every file viewed",
        Viewed::Changed => "A file changed since you viewed it",
        Viewed::No if viewed > 0 => "Some files viewed",
        Viewed::No => "Not viewed yet",
    };
    let row = row()
        .key(format!("folder-{d}"))
        .label(format!("{}, {tally}", folder.path))
        .h(26.0)
        .pl(12.0 + folder.depth as f32 * LIST_INDENT)
        .pr(12.0)
        .gap(8.0)
        .center_y()
        .hover(p.hover)
        .child(el().w(14.0).center().child(icon(if open { &I::CHEVRON_DOWN } else { &I::CHEVRON_RIGHT }, 11.0).color(p.tertiary)))
        .child(path_tip(
            files::name(s, p, &item.id, &folder.path, folder.label_at)
                .font(mono(12.0, MEDIUM))
                .color(if state == Viewed::Yes { p.tertiary } else { p.text })
                .single_line()
                .truncate_head()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
            &folder.path,
            folder.label_at == 0,
        ))
        .child(text(tally).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.tertiary).single_line())
        .child(count_columns(p, listed.added, listed.removed).opacity(if state == Viewed::Yes { 0.6 } else { 1.0 }))
        .child(viewed_mark(p, state, p.well).help(tip))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            files::pressed(s, &id, &path);
            files::set_open(s, tx, &id, &path, !open);
        });
    list_edge(p, false).child(files::item(row, p, seat, folder.depth, Some(open)))
}

/// A file of the file list: what kind of change it is, its name (its whole path in a flat
/// list), its lines and whether I've viewed it. A click goes to its diff. The keyboard reaches it
/// as a tree's row (`files`).
fn entry_row(s: &App, p: &Pal, page: &Page, f: usize, seat: files::Seat) -> El {
    let file = &page.files[f];
    let state = guide::viewed(s, file, &page.item);
    let (glyph, tint) = if file.new_file {
        (&I::DOC_PLUS, p.green)
    } else if file.deleted_file {
        (&I::DOC_MINUS, p.removed)
    } else if file.renamed_file {
        (&I::DOC_ARROW, p.tertiary)
    } else {
        (&I::PENCIL_SQUARE, p.tertiary)
    };
    let path = file.path();
    let guided = guide::guided(s, &page.item);
    let (label_at, depth) = if page.ordered { (0, 0) } else { (page.tree.label_at[f], page.tree.depth[f]) };
    let label =
        files::name(s, p, &page.item.id, path, label_at).font(mono(12.0, 400.0)).color(if state == Viewed::Yes { p.tertiary } else { p.text }).single_line();
    // A whole path loses its folders first; a name in a folder keeps its start and its extension.
    let label = if label_at > 0 { label.truncate_middle() } else { label.truncate_head() }.grow(1.0).shrink().min_w(0.0);
    let whole = if file.renamed_file && file.old_path != file.new_path { format!("{} → {path}", file.old_path) } else { path.to_string() };
    let label = path_tip(label, &whole, label_at == 0 && whole == path);
    let (id, at) = (page.item.id.clone(), path.to_string());
    // On a return visit the row says why the file wants another look, a changed patch included.
    let since = since::of(page.since.as_deref(), path);
    let hint = if since.is_some_and(since::says_changed) {
        None
    } else if guided && state == Viewed::Changed {
        Some("Changed".to_string())
    } else if guided && state == Viewed::No {
        page.steps.get(path).map(|(number, _)| format!("Step {number}"))
    } else {
        None
    };
    let exported = crate::data::exports::by_file(&page.files);
    let exported = &exported[f];
    let spoken = if exported.is_empty() { whole } else { format!("{whole}, {} exported", exported.len()) };
    let spoken = match since.map(since::spoken).filter(|said| !said.is_empty()) {
        Some(said) => format!("{spoken}, {said}"),
        None => spoken,
    };
    let revisit = since.and_then(|file| since::marks(p, page, path, file));
    let row = row()
        .key(format!("file-entry-{f}"))
        .label(spoken)
        .h(26.0)
        .pl(12.0 + depth as f32 * LIST_INDENT)
        .pr(12.0)
        .gap(8.0)
        .center_y()
        .hover(p.hover)
        .child(el().w(14.0).center().child(icon(glyph, 12.0).color(tint)))
        .child(label);
    // What's said of a file stands in one column, ending where the counts begin: what it exports,
    // why it wants another look since my review, then where it is in the reading order. A viewed
    // file's notes go quiet with its name, unless they're why it's to be looked at again.
    let quiet = state == Viewed::Yes && revisit.is_none();
    let mut notes = rune::row().gap(6.0).center_y().opacity(if quiet { 0.6 } else { 1.0 });
    let said = [exports::mark(p, file, exported), revisit, hint.map(|hint| entry_note(p, hint))];
    for (at, note) in said.into_iter().flatten().enumerate() {
        if at > 0 {
            notes = notes.child(text("·").font(ui(11.5, 400.0)).color(p.tertiary).single_line().a11y_hidden());
        }
        notes = notes.child(note);
    }
    let row = row
        .child(notes)
        .child(count_columns(p, file.added, file.removed).opacity(if state == Viewed::Yes { 0.6 } else { 1.0 }))
        .child(viewed_mark(p, state, p.well))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            files::pressed(s, &id, &at);
            go(s, tx, Jump::File(Some(f)));
        });
    list_edge(p, false).child(files::item(row, p, seat, depth, None))
}

/// A note on a file's row in the list (its step, that it changed, what it exports): quiet words.
fn entry_note(p: &Pal, says: String) -> El {
    text(says).font(ui(11.5, 400.0).features("'tnum' 1")).color(p.secondary).single_line()
}

/// A list row's whole path, as the tip of the `name` it shows. On the name and not on the row,
/// which the keyboard focuses on its way down the list: a tip would open under every row it
/// passed. A name that `says` the whole of it has a tip only while it's cut short.
fn path_tip(name: El, whole: &str, says: bool) -> El {
    if says { name.help_when_truncated(whole) } else { name.help(whole) }
}

/// A single run for a whole path, so a narrow header clips its directory before its name.
fn file_path(p: &Pal, path: &str) -> El {
    let basename = path.rfind('/').map_or(0, |slash| slash + 1);
    let name = Span::new(basename, path.len()).color(p.text).weight(MEDIUM);
    path_tip(rich(path.to_string(), vec![name]).font(mono(12.0, 400.0)).color(p.secondary).single_line().truncate_head().shrink().min_w(0.0), path, true)
}

/// Lines added and removed, each left out at none.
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

/// Lines added and removed in two right-aligned columns, for lists whose rows line up.
fn count_columns(p: &Pal, added: usize, removed: usize) -> El {
    let cell = |said: Option<String>, tint: rune::Color| {
        let c = row().min_w(40.0).justify_end();
        match said {
            Some(t) => c.child(text(t).font(mono(12.0, MEDIUM)).color(tint).single_line()),
            None => c,
        }
    };
    row().gap(6.0).child(cell((added > 0).then(|| format!("+{added}")), p.green)).child(cell((removed > 0).then(|| format!("−{removed}")), p.removed))
}

/// A file's bar: its name (a press on it is `fold`, which folds or unfolds the file), what kind
/// of change it is, its threads and counts, and the Viewed checkbox. `open` is how it's drawn.
fn file_bar(s: &App, p: &Pal, page: &Page, f: usize, open: bool, fold: impl Fn(&mut App) + 'static) -> El {
    let item = &page.item;
    let file = &page.files[f];
    let state = guide::viewed(s, file, item);
    let mut name = row()
        .key("fold")
        .role("button")
        .label(file.new_path.clone())
        .expanded(open)
        .h(36.0)
        .pl(12.0)
        .pr(10.0)
        .gap(8.0)
        .center_y()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(icon(if open { &I::CHEVRON_DOWN } else { &I::CHEVRON_RIGHT }, 11.0).color(p.tertiary));
    if file.renamed_file && file.old_path != file.new_path {
        name = name
            .child(text(file.old_path.clone()).font(mono(12.0, 400.0)).color(p.tertiary).single_line().truncate_head().shrink().min_w(0.0))
            .child(text("→").font(ui(12.0, 400.0)).color(p.tertiary));
    }
    name = name.child(file_path(p, file.path()));
    if file.new_file {
        name = name.child(chip(p, None, "New", p.green, None, false));
    }
    if file.deleted_file {
        name = name.child(chip(p, None, "Deleted", p.removed, None, false));
    }
    if file.generated_file {
        name = name.child(chip(p, None, "Generated", p.secondary, None, false));
    }
    name = name.child(el().grow(1.0));
    let threads = &page.placed.by_file[f];
    let fresh = threads.iter().any(|&t| s.store.has_fresh(item, &page.threads[t]));
    if let Some(count) = comment_count(p, threads.len(), fresh) {
        name = name.child(count);
    }
    name = name.child(counts(p, file.added, file.removed));
    let name = reach_within(p, name).on_press(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        fold(s);
    });
    let path = file.new_path.clone();
    let full =
        s.store.scoped(&item.id) && s.store.diffs.get(&item.id).and_then(Loadable::value).is_some_and(|files| files.iter().any(|f| f.path() == file.path()));
    let mut box_ =
        row().key(format!("file-{f}")).w_full().center_y().fill(p.paper).child(name).child(viewed_toggle(p, page, f, state).mr(7.0)).on_secondary_press(
            move |_: &mut App, at: PointerPress, tx: &mut Tx| {
                let path = path.clone();
                crate::ui::popup::menu(
                    tx,
                    {
                        let menu = PopupMenu::new().item(PopupItem::new("copy", "Copy Path"));
                        if full { menu.item(PopupItem::new("all", "Show in All Changes")) } else { menu }
                    },
                    PopupAnchor::Point(at.x, at.y),
                    move |s: &mut App, picked, tx| {
                        if picked == Some("copy") {
                            actions::copy(s, tx, path.clone());
                        } else if picked == Some("all")
                            && let Some(id) = s.store.selected_id.clone()
                            && let Some(index) = s.store.diffs.get(&id).and_then(Loadable::value).and_then(|files| files.iter().position(|f| f.path() == path))
                        {
                            s.store.scope = None;
                            s.spies.remove(&id);
                            go(s, tx, Jump::File(Some(index)));
                        }
                    },
                );
            },
        );
    // The file J, K or V put the reader on wears the selected row's tint, as the queue's does.
    if s.spies.get(&item.id).and_then(|spy| spy.file.as_ref()).is_some_and(|picked| picked.what == f) {
        box_ = box_.fill(p.selected);
    }
    box_
}

fn file_header(s: &App, p: &Pal, page: &Page, f: usize) -> El {
    let item = &page.item;
    let file = &page.files[f];
    let (mr, fid) = (item.id.clone(), file.id());
    let open = !s.is_collapsed(item, &fid);
    let box_ = file_bar(s, p, page, f, open, move |s: &mut App| s.toggle_collapsed(&mr, &fid));
    let box_ = if open {
        box_.corners([10.0, 10.0, 0.0, 0.0]).border_sides([1.0, 1.0, 0.0, 1.0], p.strong_line)
    } else {
        box_.radius(10.0).border(1.0, p.strong_line)
    };
    if open && guide::guided(s, item) {
        let mut content = col().w_full().child(box_);
        let exports = !crate::data::exports::by_file(&page.files)[f].is_empty();
        let notes = if exports { None } else { guide::annotations(s, p, page, f) };
        if let Some((_, note)) = page.steps.get(file.path()).filter(|(_, note)| !note.is_empty()) {
            let words = col()
                .w_full()
                .px(12.0)
                .py(NOTE_PAD)
                .gap(NOTE_GAP)
                .child(text("Author’s note").font(ui(NOTE_LABEL, MEDIUM)).color(p.secondary))
                .child(text(note.to_owned()).font(ui(NOTE_WORDS, 400.0)).color(p.text).wrap().selectable(true).selection_color(p.selection()));
            // A band under it is the well's colour too: one hairline tells them apart.
            let rule = (exports || notes.is_some()).then(|| band_rule(p));
            content = content.child(col().w_full().fill(p.well).border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line).child(words).children(rule));
        }
        return content.children(notes);
    }
    el().w_full().pb(if open { 0.0 } else { 14.0 }).child(box_)
}

/// The hairline between two bands of the well's colour under a file's header.
fn band_rule(p: &Pal) -> El {
    el().w_full().h(BAND_RULE).fill(p.line)
}

/// Whether file `f`'s header ends in a band of the well's colour: the author's note, or what a
/// local comparison found in it.
fn header_bands(s: &App, page: &Page, f: usize) -> bool {
    let item = &page.item;
    guide::guided(s, item)
        && (page.steps.get(page.files[f].path()).is_some_and(|(_, note)| !note.is_empty()) || guide::annotation_parts(s, &page.look.p, page, f).is_some())
}

/// The 4 points between a file's header and its first row. Under a band of the well's colour
/// they're the well's too, so no strip of paper shows between that band and a hunk's rule or
/// the hidden lines' band, which gets the hairline that tells the two apart.
fn top_row(s: &App, p: &Pal, page: &Page, rows: &[Row], i: usize) -> El {
    let top = el().w_full().h(4.0).border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line);
    let banded = match i.checked_sub(1).map(|before| &rows[before]) {
        Some(Row::Exports(_) | Row::Export(..)) => true,
        Some(Row::FileHeader(f)) => header_bands(s, page, *f),
        _ => false,
    };
    if !banded {
        // Under the header J, K or V put the reader on they wear its tint, as they wear a
        // band's: paper there was a seam between the header and its first hunk's rule.
        let picked = match (&rows[i], s.spies.get(&page.item.id).and_then(|spy| spy.file.as_ref())) {
            (Row::Top(f), Some(picked)) => picked.what == *f,
            _ => false,
        };
        return top.fill(if picked { p.selected } else { p.paper });
    }
    let rule = matches!(rows.get(i + 1), Some(Row::Gap(..))).then(|| band_rule(p).pin(Some(0.0), None, Some(0.0), Some(0.0)));
    top.fill(p.well).children(rule)
}

fn viewed_toggle(p: &Pal, page: &Page, f: usize, state: Viewed) -> El {
    let item = page.item.clone();
    let file = page.files[f].clone();
    let on = state == Viewed::Yes;
    let mark = viewed_check(p, on);
    // Three states: viewed, not, and viewed before it changed, which a checkbox calls mixed.
    let said = if state == Viewed::Changed { "Changed since viewed" } else { "Viewed" };
    let b = row().key("viewed").role("checkbox").label(said);
    let b = if state == Viewed::Changed { b.checked_mixed() } else { b.checked(on) };
    let mut b = b
        .h(24.0)
        .px(7.0)
        .gap(5.0)
        .center_y()
        .radius(6.0)
        .child(mark)
        .child(
            text(if state == Viewed::Changed && page.room != Room::Wide {
                "Changed"
            } else if state == Viewed::Changed {
                "Changed since viewed"
            } else {
                "Viewed"
            })
            .font(ui(12.0, MEDIUM))
            .color(if state == Viewed::Changed { p.amber } else { p.secondary })
            .single_line(),
        )
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            let now = guide::viewed(s, &file, &item) != Viewed::Yes;
            set_viewed(s, &item, &file, now);
        });
    b = viewed_ground(p, b, on);
    let tip = Tip::new(if on { "Mark as not viewed" } else { "Mark as viewed and fold the file" }).command("toggle-viewed");
    reach(p, down_the_page(tip, b))
}

/// The box of a Viewed checkbox, on a file's header and on a commit's. Ticked, it's the green a
/// viewed file's mark has in the list (`viewed_mark`), its check knocked out the same way: every
/// "viewed" in a review is one colour, and clay stays for unread, pending and action.
pub(super) fn viewed_check(p: &Pal, on: bool) -> El {
    if on { filled_mark(&I::ROUNDED_FILL, &I::SMALL_CHECK, p.green, p.paper, 13.0) } else { icon(&I::SQUARE, 13.0).color(p.tertiary) }
}

/// What a Viewed checkbox stands on: ticked, the neutral fill of anything switched on.
pub(super) fn viewed_ground(p: &Pal, checkbox: El, on: bool) -> El {
    if on { checkbox.fill(p.hover) } else { checkbox.hover(p.hover) }
}

/// A tip on a stop every file or thread has (Viewed, a thread's place): the pointer's alone, as
/// on what the arrows move through, so Tab from one to the next down a long page doesn't open
/// the same card at each. A screen reader is still told its keys.
fn down_the_page(tip: Tip, control: El) -> El {
    tip.for_pointer(control)
}

fn notice(s: &App, p: &Pal, page: &Page, f: usize, message: &str, expands: bool) -> El {
    let mut t = el()
        .w_full()
        .py(14.0)
        .center()
        .fill(p.paper)
        .border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line)
        .child(text(message.to_string()).font(ui(12.0, 400.0)).color(if expands { p.accent } else { p.secondary }));
    if expands {
        let key = page.expand_key(s, f);
        let id = page.item.id.clone();
        t = reach_within(p, t.key("show-diff").role("button").label(message.to_string()).hover(p.hover)).on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            // Its lines take its place: the keyboard goes back to the file's head.
            walk::fold_takes_focus(s, tx, &id, f);
            s.expanded_large.insert(key.clone());
        });
    }
    t
}

fn line_row(s: &App, p: &Pal, k: &Kit, page: &Page, f: usize, l: usize) -> El {
    let item = &page.item;
    let file = &page.files[f];
    let line = &file.lines[l];
    let digits = page.code.digits[f];
    let commentable =
        item.is_open() && page.commits.is_none() && !s.store.scoped(&item.id) && matches!(line.kind, LineKind::Context | LineKind::Added | LineKind::Removed);
    let styled = diff::line_spans(p, k, file, l);
    if line.kind == LineKind::Hunk {
        let picked = hunks::is_current(s, &item.id, f, l);
        let header = diff::hunk_text(p, &line.text);
        // One hairline over the header, from edge to edge, under Ask and Explain too. The row
        // is the hover group that brings those two to their full ink.
        return row()
            .w_full()
            .fill(p.paper)
            .h(diff::HUNK_HEIGHT)
            .center_y()
            .border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line)
            .hover_group_pointer()
            .child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).fill(p.line).inert())
            .children(hunks::header_mark(p, picked))
            .child(el().grow(1.0).shrink().min_w(0.0).clip_rounded(0.0).child(find::marked(s, page, f, &[find::Site::Line(l)], header)))
            .children((page.commits.is_none() && guide::asks(item)).then(|| guide::ask(s, p, page, f, l).mr(6.0)));
    }
    let comment = commentable.then(|| DraftKey::Line(item.id.clone(), file.id(), l));
    let mark = threads::mark(s, p, page, f, l);
    let view = find::marked(s, page, f, &[find::Site::Line(l)], diff::line_view_with(p, line, styled, digits, comment.clone(), mark));
    let view = ranges::dress(s, p, page, f, false, view, || ranges::RowLines::line(&item.id, file, line, comment));
    under_lines(s, p, k, page, f, &[(l, threads::Side::Whole)], col().w_full().fill(p.paper).border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line).child(view))
}

/// A diff row's card with what hangs under it: the threads on its lines (`lines` are their indices
/// in the file, the old side's first, each with the part of the row its thread hangs in), and the
/// comment box if one of them is being written.
fn under_lines(s: &App, p: &Pal, k: &Kit, page: &Page, f: usize, lines: &[(usize, threads::Side)], mut c: El) -> El {
    let item = &page.item;
    let file = &page.files[f];
    if s.store.scoped(&item.id) {
        return c;
    }
    c = c.children(threads::hang(s, p, k, page, f, lines));
    for &(l, _) in lines {
        let key = DraftKey::Line(item.id.clone(), file.id(), l);
        if s.line_comment.as_ref() == Some(&key) {
            let line = &file.lines[l];
            let number = line.new_number.or(line.old_number).unwrap_or(0);
            let says = ranges::placeholder(s, &key, number);
            c = c.child(
                col()
                    .w_full()
                    .px(14.0)
                    .py(10.0)
                    .fill(p.well)
                    .children(ranges::caption(s, p, &key))
                    .child(composer(s, p, k, key, &says, "Comment", true).max_w(760.0)),
            );
        }
    }
    c
}

/// Inline: a changed line once. Its comments go on the new line; threads on the old one sit here too.
fn merged_row(s: &App, p: &Pal, k: &Kit, page: &Page, f: usize, old: usize, new: usize) -> El {
    let item = &page.item;
    let file = &page.files[f];
    let comment = (item.is_open() && page.commits.is_none() && !s.store.scoped(&item.id)).then(|| DraftKey::Line(item.id.clone(), file.id(), new));
    let sites = [find::Site::Merged(old, new), find::Site::Line(old), find::Site::Line(new)];
    let marks = threads::marks(s, p, page, f, (Some(old), Some(new)));
    let merged = find::marked(s, page, f, &sites, diff::merged_view_with(p, k, file, old, new, page.code.digits[f], comment.clone(), marks));
    let merged = ranges::dress(s, p, page, f, false, merged, || {
        let line = |l: usize| (&file.lines[l], comment.is_some().then(|| DraftKey::Line(item.id.clone(), file.id(), l)));
        ranges::RowLines::sides(&item.id, file, Some(line(old)), Some(line(new)))
    });
    let card = col().w_full().fill(p.paper).border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line).child(merged);
    under_lines(s, p, k, page, f, &[(old, threads::Side::Whole), (new, threads::Side::Whole)], card)
}

/// Split: the old line beside the new. Each half's comment button writes on its own line.
fn split_row(s: &App, p: &Pal, k: &Kit, page: &Page, f: usize, old: Option<usize>, new: Option<usize>) -> El {
    let item = &page.item;
    let file = &page.files[f];
    let side = |l: Option<usize>| {
        l.map(|l| (l, (item.is_open() && page.commits.is_none() && !s.store.scoped(&item.id)).then(|| DraftKey::Line(item.id.clone(), file.id(), l))))
    };
    let mut lines: Vec<usize> = old.into_iter().chain(new).collect();
    lines.dedup();
    let sites: Vec<find::Site> = lines.iter().map(|&l| find::Site::Line(l)).collect();
    // A line both columns show has its thread under the new one.
    let marks = threads::marks(s, p, page, f, (old.filter(|&o| Some(o) != new), new));
    let halves =
        find::marked(s, page, f, &sites, diff::split_view_with(p, k, file, side(old), side(new), page.code.digits[f], Some(s.selecting_old_side), marks));
    let halves = ranges::dress(s, p, page, f, true, halves, || {
        let line = |l: Option<usize>| side(l).map(|(l, key)| (&file.lines[l], key));
        ranges::RowLines::sides(&item.id, file, line(old), line(new))
    });
    let card = col().w_full().fill(p.paper).border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line).child(halves);
    let hung: Vec<(usize, threads::Side)> = lines.iter().map(|&l| (l, threads::split_side(page, f, l, old, new))).collect();
    under_lines(s, p, k, page, f, &hung, card)
}

// MARK: Context

/// A gap of this many lines or fewer shows whole with one click.
const SMALL_GAP: i64 = 20;

/// A gap's row: the ways to show its lines, or the file loading for them. Clicks land at once.
fn gap_row(s: &App, p: &Pal, k: &Kit, page: &Page, f: usize, gap: &Gap) -> El {
    let item = &page.item;
    let file = &page.files[f];
    let source = s.store.file_text(item, file);
    let hidden = match source.and_then(Loadable::value) {
        Some(_) => s.store.shown(item, file, gap).split(gap).1,
        None => gap.len,
    };
    let lines = file.lines.len();
    let reveal = |how: Reveal, glyph: &'static rune::Icon, title: String, help: &str| -> El {
        let (mr, fid, gap) = (item.id.clone(), file.id(), *gap);
        row()
            .key(format!("reveal-{how:?}"))
            .role("button")
            .label(format!("{title}: {help}"))
            .help(help.to_string())
            .h(22.0)
            .pl(6.0)
            .pr(8.0)
            .gap(4.0)
            .center_y()
            .radius(6.0)
            .hover(p.hover)
            // Quiet between every hunk; the accent, which says “act”, only under the pointer.
            .hover_group_pointer()
            .child(icon(glyph, 12.0).color(p.secondary).group_color(p.accent))
            .child(text(title).font(ui(12.0, MEDIUM)).color(p.secondary).group_color(p.accent).single_line())
            .on_press(move |s: &mut App| {
                let Some(file) = s.store.diffs.get(&mr).and_then(Loadable::value).and_then(|f| f.iter().find(|d| d.id() == fid)).cloned() else { return };
                let Some(item) = s.store.item(&mr).cloned() else { return };
                s.store.reveal(&item, &file, &gap, how);
            })
    };
    let noun = |n: i64| if n == 1 { "line" } else { "lines" };
    // Its first glyph stands where the lines' code starts: the gutter, less a control's own inset
    // and the 3 points of air its glyph has in its box.
    let columns = if prefs::read(|p| p.diff_mode) == DiffMode::Split { 1 } else { 2 };
    let inset = diff::gutter_width(columns, page.code.digits[f]) - 9.0;
    let mut controls = row().gap(2.0).center_y().grow(1.0).shrink().min_w(0.0);
    match source {
        Some(Loadable::Loading) => {
            controls = controls
                .gap(8.0)
                .pl(6.0)
                .child(Spinner::new().size(12.0).build(k))
                .child(text("Loading the file…").font(ui(12.0, 400.0)).color(p.secondary).single_line());
        }
        Some(Loadable::Failed(e)) => {
            // Said whole, however long, with the way to try again in it; the row grows to hold it.
            let again = reveal(Reveal::Down, &I::REFRESH, "Try Again".into(), "Load the file again").focusable(true).press_on_return();
            let said = Callout::danger().role("alert").description(format!("Couldn’t load the file: {e}")).trailing(again).build(k);
            return row()
                .w_full()
                .py(6.0)
                .pr(14.0)
                .fill(p.well)
                .border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line)
                .child(el().w(inset))
                .child(el().grow(1.0).shrink().min_w(0.0).child(said));
        }
        _ => match hidden {
            Some(n) if n <= SMALL_GAP => {
                controls = controls.child(reveal(Reveal::All, &I::CHEVRON_UP_DOWN, format!("Show {n} hidden {}", noun(n)), "Show the unchanged lines here"));
            }
            Some(n) => {
                if !gap.is_first() {
                    controls = controls.child(reveal(Reveal::Down, &I::CHEVRON_DOWN, format!("{REVEAL_STEP} more"), "Show more lines under the change above"));
                }
                if !gap.is_last(lines) {
                    controls = controls.child(reveal(Reveal::Up, &I::CHEVRON_UP, format!("{REVEAL_STEP} more"), "Show more lines over the change below"));
                }
                controls = controls.child(reveal(Reveal::All, &I::CHEVRON_UP_DOWN, format!("Show all {n}"), "Show every unchanged line here"));
            }
            None => {
                controls = controls.child(reveal(Reveal::Down, &I::CHEVRON_DOWN, "Show more".into(), "Show the lines under the last change"));
            }
        },
    }
    row().w_full().h(30.0).center_y().fill(p.well).border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line).child(el().w(inset)).child(controls)
}

/// A line from a gap, shown: a context line with both its numbers, coloured with the whole file.
fn shown_row(s: &App, p: &Pal, k: &Kit, page: &Page, f: usize, new: i64, old: i64) -> El {
    let item = &page.item;
    let file = &page.files[f];
    let lines = s.store.file_text(item, file).and_then(Loadable::value).cloned().unwrap_or_default();
    let i = (new - 1).max(0) as usize;
    let line = DiffLine { kind: LineKind::Context, text: lines.get(i).cloned().unwrap_or_default(), old_number: Some(old), new_number: Some(new) };
    let head = s.store.diff_refs.get(&item.id).map_or("", |r| r.head_sha.as_str());
    let spans = diff::text_spans(p, k, &format!("{head}|{}", file.new_path), &file.new_path, &lines, i);
    let key = DraftKey::Context(item.id.clone(), file.id(), new);
    let comment = (item.is_open() && item.kind().comments_outside_diff()).then(|| key.clone());
    let split = prefs::read(|p| p.diff_mode) == DiffMode::Split;
    let digits = page.code.digits[f];
    let view = if split {
        diff::split_context(p, &line, spans, digits, comment.clone(), Some(s.selecting_old_side))
    } else {
        diff::line_view(p, &line, spans, digits, comment.clone())
    };
    let view = find::marked(s, page, f, &[find::Site::Shown(new)], view);
    let view = ranges::dress(s, p, page, f, split, view, || ranges::RowLines::line(&item.id, file, &line, comment));
    let mut c = col().w_full().fill(p.paper).border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line).child(view);
    if s.line_comment.as_ref() == Some(&key) {
        c = c.child(
            el().w_full()
                .px(14.0)
                .py(10.0)
                .fill(p.well)
                .child(composer(s, p, k, key, &format!("Comment on line {new}. Markdown works."), "Comment", true).max_w(760.0)),
        );
    }
    c
}

/// Where each thread sits in the changes: under the diff line it's about, when a line row shows
/// that line. The rest (general comments, and positions outdated or not in the diff) are in the
/// conversation only, where every thread is.
#[derive(Default)]
struct Placed {
    /// Each thread's file and line, by the thread's index.
    at: Vec<Option<(usize, usize)>>,
    by_line: HashMap<(usize, usize), Vec<usize>>,
    /// The threads under each file's lines.
    by_file: Vec<Vec<usize>>,
    /// How many threads were left on files the quick filter hides, on a line the diff shows or
    /// not, outdated or not. Counted only when the experiment hides a file.
    on_hidden: usize,
}

impl Placed {
    fn new(threads: &[Discussion], head: Option<&str>, files: &[FileDiff]) -> Placed {
        let mut placed = Placed { by_file: vec![Vec::new(); files.len()], ..Placed::default() };
        placed.at = threads.iter().map(|thread| line_of(thread, head, files)).collect();
        for (index, at) in placed.at.iter().enumerate() {
            if let Some((f, l)) = *at {
                placed.by_line.entry((f, l)).or_default().push(index);
                placed.by_file[f].push(index);
            }
        }
        placed
    }

    /// How many threads were left on the files the quick filter hides.
    fn on_hidden(&self) -> usize {
        self.on_hidden
    }

    /// Whether no thread is on a line of the changes.
    fn is_empty(&self) -> bool {
        self.by_line.is_empty()
    }

    /// The threads under line `l` of file `f`.
    fn on(&self, f: usize, l: usize) -> &[usize] {
        self.by_line.get(&(f, l)).map_or(&[], Vec::as_slice)
    }
}

/// The file and the line of it a thread is on, when the diff shows that line and the thread was
/// left on this version of it.
fn line_of(thread: &Discussion, head: Option<&str>, files: &[FileDiff]) -> Option<(usize, usize)> {
    let position = thread.notes.iter().find(|n| !n.system).and_then(|n| n.position.as_ref())?;
    if let (Some(head), Some(at)) = (head, position.head_sha.as_deref()) {
        if at != head {
            return None;
        }
    }
    let (new, path, number) = match (position.new_line, &position.new_path, position.old_line, &position.old_path) {
        (Some(line), Some(path), ..) => (true, path, line),
        (_, _, Some(line), Some(path)) => (false, path, line),
        _ => return None,
    };
    let f = files.iter().position(|f| if new { &f.new_path == path } else { &f.old_path == path })?;
    let l = files[f].lines.iter().position(|l| match l.kind {
        LineKind::Added | LineKind::Context => new && l.new_number == Some(number),
        LineKind::Removed => !new && l.old_number == Some(number),
        _ => false,
    })?;
    Some((f, l))
}

// MARK: Discussion

/// What a thread card shows above its notes.
#[derive(Clone, Copy, PartialEq)]
enum Head {
    /// Nothing: it sits under its line.
    Bare,
    /// The file and line it was left on.
    Place,
    /// That place, as a way to its line in the changes.
    Link,
}

/// A thread's card; `here`, the one N or P went to, is outlined as keyboard focus is, and its
/// Reply names R.
fn thread_card(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, thread: &Discussion, shows: Head, here: bool) -> El {
    let notes: Vec<&Note> = thread.notes.iter().filter(|n| !n.system).collect();
    let resolved = resolved(thread) == Some(true);
    // A thread on a line has a card on both tabs, and a box being written in is one text model:
    // only the card on the open tab builds it, so the caret has one field to be in.
    let live = s.tab(&item.id) == if shows == Head::Bare { Tab::Changes } else { Tab::Conversation };
    let edge = if here { here_line(p) } else { p.strong_line };
    let mut c = col().key(format!("thread-{}", thread.id)).w_full().radius(10.0).fill(p.paper).border(1.0, edge).clip_rounded(10.0);
    if shows != Head::Bare {
        if let Some(position) = notes.first().and_then(|n| n.position.as_ref()) {
            if let Some(path) = position.new_path.clone().or_else(|| position.old_path.clone()) {
                let at = ranges::place(position).or_else(|| position.new_line.or(position.old_line).map(|l| format!(":{l}"))).unwrap_or_default();
                let mut head = row()
                    .w_full()
                    .px(14.0)
                    .py(8.0)
                    .gap(6.0)
                    .center_y()
                    .fill(p.well)
                    .child(icon(&I::DOC_ARROW, 11.0).color(p.secondary))
                    .child(text(format!("{path}{at}")).font(mono(12.0, 400.0)).color(p.secondary).single_line().truncate_head().shrink().min_w(0.0))
                    .child(el().grow(1.0));
                if resolved {
                    head = head.child(chip(p, Some(&I::CHECK), "Resolved", p.green, None, false));
                }
                if shows == Head::Link {
                    let id = thread.id.clone();
                    let place = head
                        .key("show-line")
                        .role("button")
                        .label(format!("Show {path}{at} in the changes"))
                        .hover_group()
                        .hover(p.hover)
                        .child(icon(&I::CHEVRON_RIGHT, 10.0).color(p.tertiary).group_color(p.text));
                    head = reach_within(p, down_the_page(Tip::new("Show this line in the changes"), place))
                        .on_press(move |s: &mut App, tx: &mut Tx| go(s, tx, Jump::Line(id.clone())));
                }
                c = c.child(head).child(rule(p));
            }
        }
    } else if let Some(lines) = ranges::thread_caption(p, thread) {
        c = c.child(lines);
    }
    for (index, note) in notes.iter().enumerate() {
        if index > 0 {
            // A pending note's tint runs from the card's edge, so the rule over it does too.
            c = c.child(el().w_full().pl(if note.pending { 0.0 } else { 46.0 }).child(rule(p)));
        }
        c = c.child(note_view(s, p, k, item, thread, note, live));
    }
    if takes_replies(thread) {
        c = c.child(rule(p));
        let key = DraftKey::Reply(item.id.clone(), thread.id.clone());
        if s.is_replying(item, thread) && live {
            c = c.child(el().w_full().padding(10.0).child(composer(s, p, k, key, "Reply…", "Reply", true)));
        } else {
            let open = format!("{}|{}", item.id, thread.id);
            let reply = row()
                .key("reply")
                .role("button")
                .label("Reply")
                .h(32.0)
                .px(14.0)
                .gap(6.0)
                .center_y()
                .grow(1.0)
                .hover(p.hover)
                .child(icon(&I::UNDO, 11.0).color(p.secondary))
                .child(text("Reply").font(ui(12.0, MEDIUM)).color(p.secondary));
            let reply = if here { reply.children(crate::ui::tips::keys("r").map(|r| crate::ui::tips::keycaps(k, &r))) } else { reply };
            let reply = reach_within(p, reply).on_press(move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.replying.insert(open.clone());
                // The button gives way to the box, which has the caret.
                focus_draft(s, tx, &key);
            });
            let mut foot = row().w_full().center_y().child(reply);
            if let Some(done) = self::resolved(thread).filter(|_| item.is_open()) {
                if shows == Head::Bare && done {
                    foot = foot.child(text("Resolved").font(ui(12.0, 400.0)).color(p.secondary).pr(4.0));
                }
                foot = foot.child(resolve_button(p, item, thread, done, here));
            }
            c = c.child(foot);
        }
    }
    c
}

/// The outline of the thread the keys are on: the colour of rune-kit's focus ring in Mrow's
/// palette, so it reads as where they act.
fn here_line(p: &Pal) -> rune::Color {
    p.accent.alpha(0.55)
}

/// Whether `thread` is the one N or P went to on `tab`.
fn is_here(s: &App, item: &MergeRequest, tab: Tab, thread: &Discussion) -> bool {
    s.spies.get(&item.id).and_then(|spy| spy.thread[slot(tab)].as_ref()).is_some_and(|p| p.what == thread.id)
}

/// A thread with something to reply to: a thread of my pending comments alone has nothing to reply
/// to or resolve yet, and a plain comment off the diff takes none.
fn takes_replies(thread: &Discussion) -> bool {
    let notes: Vec<&Note> = thread.notes.iter().filter(|n| !n.system).collect();
    notes.iter().any(|n| !n.pending) && (!thread.individual_note || notes.first().and_then(|n| n.position.as_ref()).is_some())
}

/// Resolves the thread, or reopens a resolved one. It reads so at once. On the thread the keys
/// are on (`here`), its tip names the key that does the same.
fn resolve_button(p: &Pal, item: &MergeRequest, thread: &Discussion, resolved: bool, here: bool) -> El {
    let (it, th) = (item.clone(), thread.clone());
    let title = if resolved { "Unresolve" } else { "Resolve" };
    let name = format!("{title} Thread");
    let face = row()
        .key("resolve")
        .role("button")
        .label(name.clone())
        .h(32.0)
        .px(14.0)
        .gap(6.0)
        .center_y()
        .hover(p.hover)
        .child(icon(if resolved { &I::UNDO_CIRCLE } else { &I::CHECK }, 11.0).color(p.secondary))
        .child(text(title).font(ui(12.0, MEDIUM)).color(p.secondary));
    // Its face says the words: the tip is there for the key, which is this thread's alone.
    let face = if here { face.tip_if_keys(name, "resolve-thread") } else { face };
    reach_within(p, face).on_press(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        threads::stay(s, &it, &th);
        s.store.set_resolved(&it, &th, !resolved);
    })
}

/// Why E would do nothing to the thread N or P is on, for the palette: none picked, or one that
/// nobody resolves. None when it would resolve or reopen it.
pub fn cannot_resolve(s: &App) -> Option<&'static str> {
    resolving(s).err()
}

/// Whether the thread N or P is on is resolved, for the command's title. None with none to resolve.
pub fn picked_is_resolved(s: &App) -> Option<bool> {
    resolving(s).ok().map(|(_, _, done)| done)
}

const PICK_TO_RESOLVE: &str = "Press N to pick a thread to resolve.";

/// The thread N or P is on with its request, and whether it's resolved; or why it can't be.
fn resolving(s: &App) -> Result<(MergeRequest, Discussion, bool), &'static str> {
    let item = s.store.selected().ok_or(PICK_TO_RESOLVE)?;
    let picked = picked_thread(s, &item.id).ok_or(PICK_TO_RESOLVE)?;
    let threads = s.store.discussions.get(&item.id).and_then(Loadable::value).ok_or(PICK_TO_RESOLVE)?;
    let thread = threads.iter().find(|t| t.id == picked).ok_or(PICK_TO_RESOLVE)?;
    // As the card's own button: on an open request, a thread that takes replies and can be resolved.
    match resolved(thread).filter(|_| takes_replies(thread)) {
        Some(done) if item.is_open() => Ok((item.clone(), thread.clone(), done)),
        Some(_) => Err("Threads on a request that isn’t open stay as they are."),
        None => Err("This thread can’t be resolved."),
    }
}

/// E: resolves the thread N or P is on, or reopens it if it's resolved; with none picked, or one
/// that can't be, says so. False with nothing open.
pub fn resolve_picked(s: &mut App, tx: &mut Tx) -> bool {
    if s.store.selected().is_none() {
        return false;
    }
    tx.instant();
    match resolving(s) {
        Ok((item, thread, done)) => {
            threads::stay(s, &item, &thread);
            s.store.set_resolved(&item, &thread, !done)
        }
        Err(why) => s.store.show(why),
    }
    true
}

fn note_view(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, thread: &Discussion, note: &Note, live: bool) -> El {
    let mut meta = row().w_full().gap(6.0).center_y().child(text(note.author.name.clone()).font(ui(13.0, SEMIBOLD)).color(p.text).single_line());
    meta = if note.pending {
        meta.child(pending_mark(p))
    } else {
        meta.child(text(relative(note.created_at)).font(ui(12.0, 400.0)).color(p.tertiary).single_line().help(long_date(note.created_at)))
    };
    if s.store.is_fresh(item, note) {
        // A word as well as the dot, so it isn't told by colour alone.
        meta = meta.child(
            row()
                .gap(4.0)
                .center_y()
                .help("New since you last looked")
                .child(el().size(5.0, 5.0).radius(2.5).fill(p.accent))
                .child(text("New").font(ui(12.0, SEMIBOLD)).color(p.accent).single_line()),
        );
    }
    let edit = if note.pending { DraftKey::Edit(item.id.clone(), note.id) } else { DraftKey::Revise(item.id.clone(), thread.id.clone(), note.id) };
    let mine = s.store.wrote(item, note);
    let editing = (note.pending || mine) && s.editing.as_ref() == Some(&edit) && live;
    let confirming = mine && live && s.confirm_delete.as_ref().is_some_and(|(id, th, n)| id == &item.id && th == &thread.id && *n == note.id);
    if note.pending && item.is_open() && !editing {
        meta = meta.child(el().grow(1.0)).child(draft_buttons(s, p, item, note));
    } else if mine && !editing && !confirming {
        meta = meta.child(el().grow(1.0)).child(note_buttons(s, p, item, thread, note));
    }
    let body = if editing {
        composer(s, p, k, edit, "Edit your comment…", "Save", true)
    } else {
        markdown::markdown(
            s,
            p,
            k,
            Doc {
                key: &format!("note-{}", note.id),
                source: &note.body,
                base: item.project_url(),
                forge: item.kind(),
                size: 14.0,
                serif: false,
                streaming: false,
                in_thread: true,
                secondary: resolved(thread) == Some(true),
            },
        )
    };
    let mut content = col().gap(6.0).grow(1.0).shrink().min_w(0.0).child(meta).child(body);
    if confirming {
        content = content.child(delete_confirmation(s, p, item, thread, note));
    }
    let face = crate::ui::hover::person(avatar(s, p, &note.author, 22.0), &format!("note-{}-{}", thread.id, note.id), &note.author, item);
    let r = row().w_full().padding(14.0).gap(10.0).items_start().child(face).child(content);
    if note.pending {
        r.fill(p.accent.alpha(0.05))
    } else if mine {
        // Edit and Delete show while the pointer is over the comment, or Tab reaches them.
        r.hover_group().hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
    } else {
        r
    }
}

/// Edit and Delete on a posted comment of mine, shown on hover. A GitHub review's summary can
/// only be edited.
fn note_buttons(s: &App, p: &Pal, item: &MergeRequest, thread: &Discussion, note: &Note) -> El {
    let idle = s.store.busy.is_none() && !s.saving_note(&item.id, &thread.id, note.id);
    let (id, th, n) = (item.id.clone(), thread.id.clone(), note.id);
    let edit = ChromeButton::new(format!("edit-{n}"), "Edit").icon(&I::PENCIL_SQUARE, 13.0).enabled(idle).build(p).on_press({
        let (id, th) = (id.clone(), th.clone());
        move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.edit_posted(&id, &th, n);
            focus_draft(s, tx, &DraftKey::Revise(id.clone(), th.clone(), n));
        }
    });
    let mut buttons = row().gap(2.0).mt(-6.0).mb(-6.0).group_opacity(0.0, 1.0).child(edit);
    if item.kind().deletes_note(thread) {
        let delete =
            ChromeButton::new(format!("delete-{n}"), "Delete").icon(&I::TRASH, 13.0).enabled(idle).build(p).on_press(move |s: &mut App, tx: &mut Tx| {
                // Deleting can't be taken back, so it asks first, as merging does.
                tx.instant();
                s.confirm_delete = Some((id.clone(), th.clone(), n));
                // The button goes as the question comes: the keyboard goes to its safe answer.
                if tx.by_keys() {
                    tx.focus_when_shown_in(confirm_delete_key(n), "cancel", true);
                }
            });
        buttons = buttons.child(delete);
    }
    buttons
}

fn confirm_delete_key(note: i64) -> String {
    format!("confirm-delete-{note}")
}

/// Takes back the question before a comment is deleted: its Cancel, and Escape. The keyboard,
/// when it was on the question's buttons, goes back to the Delete that asked.
pub fn cancel_delete(s: &mut App, tx: &mut Tx) {
    tx.instant();
    let Some((id, _, note)) = s.confirm_delete.take() else { return };
    if tx.focus_within(&confirm_delete_key(note)) {
        tx.focus_when_shown_in(s.tab(&id).list_key(), format!("delete-{note}"), true);
    }
}

/// The second press that deletes a posted comment, under its text.
fn delete_confirmation(s: &App, p: &Pal, item: &MergeRequest, thread: &Discussion, note: &Note) -> El {
    let idle = s.store.busy.is_none();
    let (id, th, n) = (item.id.clone(), thread.id.clone(), note.id);
    let only = thread.notes.iter().filter(|n| !n.system).count() == 1 && !thread.individual_note;
    let question = if only { "Delete this comment and its thread? This can’t be undone." } else { "Delete this comment? This can’t be undone." };
    let cancel = action_button(p, "cancel", None, "Cancel", false, true).on_press(cancel_delete);
    let delete = action_button(p, "delete", Some(&I::TRASH), "Delete", true, idle);
    let delete = if idle { delete.fill(p.red) } else { delete };
    row()
        .key(confirm_delete_key(n))
        .w_full()
        .mt(4.0)
        .gap(8.0)
        .center_y()
        .child(text(question).font(ui(12.0, 400.0)).color(p.secondary).wrap().grow(1.0).shrink().min_w(0.0))
        .child(cancel)
        .child(delete.on_press(move |s: &mut App| s.delete_posted(&id, &th, n)))
}

/// "Pending": a comment held in my review, which nobody else sees until it's submitted.
fn pending_mark(p: &Pal) -> El {
    // On paper the pill is two thirds of the soft accent: at the whole of it, over the note's own
    // tint, the accent's ink falls a hair under 4.5 to 1 at this size.
    let fill = if p.dark { p.accent_soft } else { p.accent_soft.alpha(p.accent_soft.a * 2.0 / 3.0) };
    el().h(18.0)
        .px(6.0)
        .radius(5.0)
        .center()
        .fill(fill)
        .help("Only you can see this until you submit your review")
        .child(text("Pending").font(ui(11.0, SEMIBOLD)).color(p.accent).single_line())
}

/// Edit and Delete on a pending comment of mine.
fn draft_buttons(s: &App, p: &Pal, item: &MergeRequest, note: &Note) -> El {
    let idle = s.store.busy.is_none();
    let (id, editing) = (item.id.clone(), note.clone());
    let (it, deleting) = (item.clone(), note.clone());
    let edit = ChromeButton::new(format!("edit-{}", note.id), "Edit").icon(&I::PENCIL_SQUARE, 13.0).enabled(idle).build(p).on_press(
        move |s: &mut App, tx: &mut Tx| {
            s.edit_pending(&id, &editing);
            focus_draft(s, tx, &DraftKey::Edit(id.clone(), editing.id));
        },
    );
    let delete =
        ChromeButton::new(format!("delete-{}", note.id), "Delete from Review").icon(&I::TRASH, 13.0).enabled(idle).build(p).on_press(move |s: &mut App| {
            if s.store.busy.is_none() {
                s.store.delete_draft(&it, &deleting);
            }
        });
    row().gap(2.0).mt(-6.0).mb(-6.0).child(edit).child(delete)
}

/// Puts the caret in `key`'s comment box once it's drawn. The box is found on the tab that's
/// open, since a thread stands on two (under its line, and in the conversation), and its field as
/// the box's first control: rune-kit's text area keeps the field itself inside a keyed scroller,
/// so no path of keys names it.
pub(crate) fn focus_draft(s: &App, tx: &mut Tx, key: &DraftKey) {
    // Experimental: in Rune's diff view a box is under its line there, not in the page's list.
    let within = kit_diff::holds(s, key.item()).unwrap_or_else(|| s.tab(key.item()).list_key());
    tx.focus_when_shown_in(within, composer_key(key), false);
}

fn composer_key(key: &DraftKey) -> String {
    match key {
        DraftKey::Comment(id) => format!("compose-{id}"),
        DraftKey::Reply(id, thread) => format!("reply-{id}-{thread}"),
        DraftKey::Line(id, file, line) => format!("line-{id}-{}-{line}", crate::data::models::fnv1a(file)),
        DraftKey::Edit(id, note) => format!("edit-{id}-{note}"),
        DraftKey::Summary(id) => format!("summary-{id}"),
        DraftKey::Revise(id, thread, note) => format!("revise-{id}-{thread}-{note}"),
        DraftKey::Context(id, file, number) => format!("context-{id}-{}-{number}", crate::data::models::fnv1a(file)),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReviewAction {
    PostOnly(Option<&'static str>),
    StartReview,
    AddToReview,
}

pub(crate) fn review_action(s: &App, key: &DraftKey) -> ReviewAction {
    let Some(item) = s.store.item(key.item()).filter(|m| m.is_open()) else { return ReviewAction::PostOnly(None) };
    match key {
        DraftKey::Line(..) | DraftKey::Context(..) => {}
        DraftKey::Comment(_) if item.kind().drafts_general_comments() => {}
        DraftKey::Reply(id, thread) => {
            let threads = s.store.discussions.get(id).and_then(Loadable::value);
            let Some(thread) = threads.and_then(|threads| threads.iter().find(|d| &d.id == thread)) else { return ReviewAction::PostOnly(None) };
            if let Some(why) = item.kind().draft_reply_limit(thread) {
                return ReviewAction::PostOnly(Some(why));
            }
        }
        _ => return ReviewAction::PostOnly(None),
    }
    if s.store.has_pending_review(item) { ReviewAction::AddToReview } else { ReviewAction::StartReview }
}

/// A comment box: the text, "⌘↩ to post", and Cancel (for all but the comment at the end) and
/// post. Where a review in progress can hold the comment, it offers that too, and once a review
/// is under way, holding it is what ⌘↩ does.
pub fn composer(s: &App, p: &Pal, k: &Kit, key: DraftKey, placeholder: &str, submit: &str, compact: bool) -> El {
    let empty = TextEditHolder::empty();
    let edit = s.draft(&key).unwrap_or(&empty.0);
    let can_post = !edit.text.trim().is_empty() && s.store.busy.is_none();
    let action = review_action(s, &key);
    let reviewing = action == ReviewAction::AddToReview;
    let edit_key = key.clone();
    let post_key = key.clone();
    let hold_key = key.clone();
    let key_key = key.clone();
    let field = writing_area(edit)
        .placeholder(placeholder)
        .auto_grow(if compact { 3 } else { 4 }, 12)
        .on_edit(move |s: &mut App| s.draft_mut(&edit_key))
        .on_key(move |s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| match ev.key {
            rune::Key::Enter if ev.mods.cmd => {
                if reviewing {
                    s.hold(key_key.clone());
                } else {
                    s.post(key_key.clone());
                }
                true
            }
            rune::Key::Escape => {
                cancel(s, &key_key);
                true
            }
            _ => false,
        })
        .build(k)
        // A hairline like the thread cards above it; the kit's input shadow vanishes on this fill.
        .border(1.0, p.line)
        .radius(10.0)
        .padding(if compact { 8.0 } else { 12.0 });
    let field = crate::ui::spelling::checked(field, &edit.text);
    let hint = match &key {
        DraftKey::Edit(..) | DraftKey::Revise(..) => "⌘↩ to save",
        _ if reviewing => "⌘↩ to add to your review",
        _ => "⌘↩ to post",
    };
    let mut buttons = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(keys(hint)).font(ui(12.0, 400.0)).color(p.tertiary).single_line().truncate().shrink().min_w(0.0))
        .child(el().grow(1.0));
    if !matches!(key, DraftKey::Comment(_)) {
        let cancel_key = key.clone();
        buttons = buttons.child(action_button(p, "cancel", None, "Cancel", false, true).on_press(move |s: &mut App| cancel(s, &cancel_key)));
    }
    let post = move |s: &mut App| s.post(post_key.clone());
    let hold = move |s: &mut App| s.hold(hold_key.clone());
    buttons = match action {
        ReviewAction::AddToReview => buttons
            .child(action_button(p, "post", None, &format!("{submit} Now"), false, can_post).on_press(post))
            .child(action_button(p, "hold", Some(&I::BUBBLE_TEXT), "Add to Review", true, can_post).on_press(hold)),
        ReviewAction::StartReview => buttons
            .child(action_button(p, "hold", None, "Start a Review", false, can_post).on_press(hold))
            .child(action_button(p, "post", Some(&I::BUBBLE_TEXT), submit, true, can_post).on_press(post)),
        ReviewAction::PostOnly(_) => {
            let glyph = (!matches!(key, DraftKey::Edit(..) | DraftKey::Revise(..))).then_some(&I::BUBBLE_TEXT);
            buttons.child(action_button(p, "post", glyph, submit, true, can_post).on_press(post))
        }
    };
    let limit = match action {
        ReviewAction::PostOnly(Some(why)) => Some(text(why).font(ui(12.0, 400.0)).color(p.secondary).wrap()),
        _ => None,
    };
    col().key(composer_key(&key)).w_full().gap(8.0).child(field).children(limit).child(buttons)
}

fn cancel(s: &mut App, key: &DraftKey) {
    match key {
        DraftKey::Comment(_) | DraftKey::Summary(_) => {}
        DraftKey::Edit(..) | DraftKey::Revise(..) => {
            s.drafts.remove(key);
            if s.editing.as_ref() == Some(key) {
                s.editing = None;
            }
        }
        DraftKey::Reply(id, thread) => {
            s.replying.remove(&format!("{id}|{thread}"));
        }
        DraftKey::Line(..) | DraftKey::Context(..) => {
            if s.line_comment.as_ref() == Some(key) {
                s.line_comment = None;
            }
            s.line_range.forget(key);
        }
    }
}

/// An empty draft for a box nobody has typed in yet.
struct TextEditHolder(rune::TextEdit);

impl TextEditHolder {
    fn empty() -> TextEditHolder {
        TextEditHolder(rune::TextEdit::new(""))
    }
}

/// Opens the comment box under a diff line (a `DraftKey::Line` or `Context`) and puts the caret in it.
pub fn comment_on_line(s: &mut App, tx: &mut Tx, key: DraftKey) {
    focus_draft(s, tx, &key);
    s.line_range.alone();
    s.line_comment = Some(key);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window on the first review's changes, showing `files`, in the default settings.
    fn changes(files: Vec<FileDiff>, prepare: impl FnOnce(&mut App, &MergeRequest)) -> rune::Runtime<App> {
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, diffs, threads) = crate::fixtures::load();
        let mut app = App::default();
        app.store.load_fixture(accounts, diffs, threads);
        let id = app.store.visible_items().first().map(|m| m.id.clone()).expect("a review");
        app.store.select(Some(id.clone()));
        app.store.diffs.insert(id.clone(), Loadable::Loaded(Rc::new(files)));
        app.detail_tabs.insert(id.clone(), Tab::Changes);
        let item = app.store.item(&id).cloned().expect("the review");
        prepare(&mut app, &item);
        let mut rt = rune::Runtime::new(app, crate::ui::view, (1240.0, 820.0), rune::Env::new(true, 1.0));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    thread_local! {
        /// What the open Changes tab's list was last told its first rows would be, by row key.
        pub(super) static ESTIMATED: RefCell<Vec<(String, Option<f32>)>> = const { RefCell::new(Vec::new()) };
    }

    /// Draws `scene` in a window of `size` and checks every row of the changes that's built
    /// against what the list was told to expect of it. Returns the kinds of row it checked, by
    /// the start of their keys.
    fn rows_are_as_tall_as_estimated(scene: fn(&mut App), size: (f32, f32)) -> std::collections::BTreeSet<String> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime(size, rune::Env::new(true, 1.0));
        rt.update(move |s, _| scene(s));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let estimated = ESTIMATED.with(|e| e.borrow().clone());
        let mut kinds = std::collections::BTreeSet::new();
        for e in rt.elements() {
            let Some((_, row)) = e.path.rsplit_once("/changes-rows/") else { continue };
            let Some((key, Some(estimate))) = estimated.iter().find(|(key, _)| !row.contains('/') && e.key.as_deref() == Some(key)) else { continue };
            // A line with a thread under it is estimated from its words, and only roughly; and in
            // a card narrower than the widest tried a long line wraps, which nothing knows
            // before it's laid out.
            if key.starts_with("line:") && (size.0 < 1240.0 || (*estimate != CODE_LINE && *estimate != diff::HUNK_HEIGHT)) {
                continue;
            }
            assert!((e.rect[3] - estimate).abs() < 0.75, "{key} at {size:?}: estimated {estimate}, drawn {}", e.rect[3]);
            kinds.insert(key.split([':', '@']).next().unwrap_or_default().to_string());
        }
        kinds
    }

    #[test]
    fn the_rows_over_the_code_are_as_tall_as_the_list_is_told() {
        let _serial = crate::test_support::serial();
        let has = |kinds: &std::collections::BTreeSet<String>, want: &[&str]| {
            for kind in want {
                assert!(kinds.contains(*kind), "no {kind} row was checked: {kinds:?}");
            }
        };
        // Everything at once, in both rooms: the Since card, the list's head with the chips, the
        // list with its rows' reasons, a file's header with the author's note under it.
        for size in [(1240.0, 820.0), (760.0, 820.0)] {
            let kinds = rows_are_as_tall_as_estimated(crate::scene_changes_stacked, size);
            has(&kinds, &["since-review", "files", "entry", "files-end", "file"]);
            // The head with the reading order's line, and the plain one.
            has(&rows_are_as_tall_as_estimated(crate::scene_changes_reading, size), &["files", "file", "exports", "top"]);
            has(&rows_are_as_tall_as_estimated(crate::scene_changes, size), &["files", "entry", "file"]);
            has(&rows_are_as_tall_as_estimated(crate::scene_changes_filtered, size), &["files", "folder", "entry", "file", "footer"]);
        }
        has(&rows_are_as_tall_as_estimated(crate::scene_changes, (1240.0, 820.0)), &["line"]);
        for size in [(1240.0, 820.0), (760.0, 820.0)] {
            has(&rows_are_as_tall_as_estimated(crate::scene_commits, size), &["commits", "commit-entry", "files-end"]);
        }
        // The list's head has two heights: with the quick filter's chips on its toolbar, where
        // they measure to fit, and with their row under it. Window by window across the widths
        // where that changes, what's drawn is what was told, so the chips never wrap a toolbar
        // that was counted as one line.
        let head = |scene: fn(&mut App), width: f32| {
            has(&rows_are_as_tall_as_estimated(scene, (width, 820.0)), &["files"]);
            ESTIMATED.with(|e| e.borrow().iter().find(|(key, _)| key == "files").and_then(|(_, height)| *height)).expect("the head's height")
        };
        for scene in [crate::scene_changes_stacked as fn(&mut App), crate::scene_changes_filtered, crate::scene_changes] {
            let heights: Vec<f32> = (0..=14).map(|step| head(scene, 1060.0 + 30.0 * step as f32)).collect();
            assert!(heights.windows(2).all(|pair| pair[1] <= pair[0]), "a wider card never has the taller head: {heights:?}");
            assert_eq!(heights[0] - heights[14], LIST_CHIPS, "the chips' row is what a wide card saves: {heights:?}");
        }
        assert_eq!(head(crate::scene_changes_stacked, 760.0) - head(crate::scene_changes_stacked, 1240.0), LIST_CHIPS, "a narrow card keeps the row");
        // Split halves the room a line has, so its long lines wrap like a narrow card's.
        has(&rows_are_as_tall_as_estimated(crate::scene_diff_inline, (1240.0, 820.0)), &["line"]);
    }

    #[test]
    fn a_long_diff_scrolls_by_what_the_wheel_asked_with_no_row_correcting_it() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_big_diff(s));
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }
        let key = scroll_key(rt.state.store.selected_id.as_deref().unwrap(), Tab::Changes);
        let offset = |rt: &rune::Runtime<App>| rt.scroll_offset_f64(&key).unwrap().1;
        // A line of code that's on screen, and where: it must move by exactly the wheel's step.
        let top_of = |rt: &rune::Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect[1]);
        let mut at = offset(&rt);
        for step in 0..60 {
            let anchor = rt
                .elements()
                .into_iter()
                .filter(|e| e.path.rsplit_once("/changes-rows/").is_some_and(|(_, row)| !row.contains('/')) && e.rect[1] > 500.0 && e.rect[1] < 780.0)
                .find_map(|e| e.key.clone().map(|key| (key, e.rect[1])));
            rt.wheel_event(rune::WheelEvent::new(0.0, -380.0).at(800.0, 500.0).precise(true));
            rt.frame(1.0 / 60.0);
            rt.frame(1.0 / 60.0);
            let now = offset(&rt);
            assert!((now - at - 380.0).abs() < 0.5, "step {step}: the page moved {} for a wheel of 380", now - at);
            if let Some((key, was)) = anchor
                && let Some(is) = top_of(&rt, &key)
            {
                assert!((was - is - 380.0).abs() < 0.5, "step {step}: {key} moved {} for a wheel of 380", was - is);
            }
            at = now;
        }
        assert!(at > 20_000.0, "well into the diff");
    }

    /// Scrolls to a line of code that starts with `start`, clicks it, selects all and copies.
    fn copy_all(rt: &mut rune::Runtime<App>, start: &str) -> String {
        let mut found = None;
        for _ in 0..200 {
            found = rt.elements().into_iter().find(|e| e.rect[1] > 200.0 && e.rect[1] < 700.0 && e.text.as_deref().is_some_and(|t| t.starts_with(start)));
            if found.is_some() {
                break;
            }
            rt.wheel(800.0, 500.0, -300.0);
            rt.frame(1.0 / 60.0);
        }
        let line = found.expect("the line scrolls into view").rect;
        let (x, y) = (line[0] + 2.0, line[1] + 8.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        for c in ['a', 'c'] {
            rt.key(rune::KeyEvent { key: rune::Key::Command(c), mods: rune::Mods { cmd: true, ..Default::default() } });
            rt.frame(1.0 / 60.0);
        }
        clipboard.text().expect("copying wrote the clipboard").to_string()
    }

    fn code_lines(files: &[FileDiff]) -> Vec<&str> {
        files.iter().flat_map(|f| &f.lines).filter(|l| !matches!(l.kind, LineKind::Hunk | LineKind::Note)).map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn wheel_notches_accumulate_but_precise_input_and_reduced_motion_move_directly() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_big_diff(s));
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }
        let key = scroll_key(rt.state.store.selected_id.as_deref().unwrap(), Tab::Changes);
        let offset = |rt: &rune::Runtime<App>| rt.scroll_offset_f64(&key).unwrap().1;
        let notch = rune::WheelEvent::new(0.0, -72.0).at(800.0, 500.0).notch(true);
        rt.wheel_event(notch);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert!(offset(&rt) > 0.0 && offset(&rt) < 72.0);
        rt.wheel_event(notch);
        for _ in 0..35 {
            rt.frame(1.0 / 60.0);
        }
        assert!((offset(&rt) - 144.0).abs() < 0.5);
        rt.wheel_event(rune::WheelEvent::new(0.0, 12.0).at(800.0, 500.0).precise(true));
        rt.frame(1.0 / 60.0);
        assert!((offset(&rt) - 132.0).abs() < 0.5);
        rt.set_system_reduced_motion(true);
        rt.frame(1.0 / 60.0);
        rt.wheel_event(notch);
        rt.frame(1.0 / 60.0);
        assert!((offset(&rt) - 204.0).abs() < 0.5);
    }

    #[test]
    fn select_all_copies_every_line_of_a_big_diff() {
        let _serial = crate::test_support::serial();
        // More lines than Rune collects from unbuilt rows by itself.
        let files = crate::fixtures::big_diff(60, 300);
        let want = code_lines(&files).join("\n");
        assert!(want.lines().count() > 10_000);
        let mut rt = changes(files, |_, _| {});
        let copied = copy_all(&mut rt, "    fn entry_");
        assert_eq!(copied.lines().count(), want.lines().count());
        assert!(copied == want, "the lines, in order");
    }

    #[test]
    fn a_comment_under_a_line_copies_its_own_words() {
        let _serial = crate::test_support::serial();
        let (_, mut diffs, _) = crate::fixtures::load();
        let mut rt = changes(Vec::new(), |app, item| {
            let files = diffs.remove(&item.id).expect("the review's diff");
            app.store.diffs.insert(item.id.clone(), Loadable::Loaded(Rc::new(files)));
            // The thread is resolved, so it starts folded: its words are in the open card.
            app.thread_folds.insert(format!("{}|t4", item.id), true);
        });
        let mut found = None;
        for _ in 0..40 {
            found =
                rt.elements().into_iter().find(|e| e.rect[1] > 200.0 && e.rect[1] < 700.0 && e.text.as_deref().is_some_and(|t| t.starts_with("It backs off")));
            if found.is_some() {
                break;
            }
            rt.wheel(800.0, 500.0, -200.0);
            rt.frame(1.0 / 60.0);
        }
        let words = found.expect("the reply scrolls into view");
        let [x, y, w, _] = words.rect;
        rt.pointer_move(x + 0.5, y + 8.0);
        rt.pointer_down(x + 0.5, y + 8.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(x + w - 1.0, y + 8.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x + w - 1.0, y + 8.0);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        rt.key(rune::KeyEvent { key: rune::Key::Command('c'), mods: rune::Mods { cmd: true, ..Default::default() } });
        rt.frame(1.0 / 60.0);
        assert_eq!(clipboard.text().expect("copying wrote the clipboard").to_string(), "It backs off to ten seconds after the first minute.");
    }

    #[test]
    fn copying_takes_the_lines_shown_from_a_gap() {
        let _serial = crate::test_support::serial();
        let file = crate::fixtures::job_rs_wide();
        let mut rt = changes(vec![file.clone()], |app, item| {
            let head = crate::fixtures::HEAD.to_string();
            let refs = crate::data::models::DiffRefs { base_sha: "a07c3e".into(), start_sha: "a07c3e".into(), head_sha: head.clone() };
            app.store.diff_refs.insert(item.id.clone(), refs);
            app.store.insert_file_text(&head, &file.new_path, crate::fixtures::JOB_RS);
            let gap = app.store.gaps(item, &file)[0];
            app.store.reveal(item, &file, &gap, Reveal::All);
        });
        let copied = copy_all(&mut rt, "/// Writes a ledger");
        let above = crate::fixtures::JOB_RS.lines().take_while(|l| !l.starts_with("/// Writes a ledger")).collect::<Vec<_>>().join("\n");
        assert!(copied.starts_with(&format!("{above}\n/// Writes a ledger")), "{copied}");
    }

    #[test]
    fn a_click_in_the_split_tabs_old_column_aims_select_all_at_it() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(vec![crate::fixtures::job_rs_wide()], |_, _| {});
        prefs::set_ephemeral(Some(prefs::Prefs { diff_mode: DiffMode::Split, ..Default::default() }));
        rt.invalidate();
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let copied = copy_all(&mut rt, "/// Writes a ledger");
        assert!(copied.contains("cursor: Option<RowId>,") && !copied.contains("cursor: Cursor,"), "{copied}");
    }

    /// Four files, one of each kind the quick filter hides and one plain.
    fn quick_files() -> Vec<FileDiff> {
        crate::fixtures::filter_files(&["src/export.rs", "src/export.test.ts", "web/Button.stories.tsx", "pnpm-lock.yaml"])
    }

    /// The settings with `hidden` hidden by the quick filter.
    fn quick_prefs(hidden: &[&str]) -> prefs::Prefs {
        prefs::Prefs { quick_filter_hidden: hidden.iter().map(|h| h.to_string()).collect(), ..Default::default() }
    }

    fn shows(rt: &rune::Runtime<App>, path: &str) -> bool {
        rt.elements().iter().any(|e| e.text.as_deref() == Some(path))
    }

    fn says(rt: &rune::Runtime<App>, words: &str) -> bool {
        shows(rt, words)
    }

    fn press(rt: &mut rune::Runtime<App>, key: &str) {
        let at = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is on screen")).rect;
        let (x, y) = (at[0] + at[2] / 2.0, at[1] + at[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
    }

    #[test]
    fn hidden_files_leave_the_list_and_the_diffs_but_the_viewed_count_keeps_them() {
        let _serial = crate::test_support::serial();
        let files = quick_files();
        let marked = files.clone();
        let rt = changes(files, |app, item| {
            prefs::set_ephemeral(Some(quick_prefs(&["tests", "generated"])));
            // One file I can see and one I can't, viewed.
            app.store.set_viewed(true, &marked[0], item);
            app.store.set_viewed(true, &marked[1], item);
        });
        assert!(shows(&rt, "src/export.rs") && shows(&rt, "web/Button.stories.tsx"));
        assert!(!shows(&rt, "src/export.test.ts") && !shows(&rt, "pnpm-lock.yaml"), "neither in the list nor under it");
        assert!(says(&rt, "2 of 4 viewed"), "the count is of all four");
        assert!(says(&rt, "2 hidden"), "and no word of threads when none are on them");
    }

    #[test]
    fn exported_changes_chip_filters_files_and_show_all_resets_it() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(crate::fixtures::exported_changes(), |_, _| {});
        assert!(says(&rt, "3 exported") && says(&rt, "1 exported"));
        press(&mut rt, "quick-filter-exported-changes");
        assert!(rt.find("quick-filter-status").is_some());
        assert!(says(&rt, "2 hidden"), "and no word of threads when none are on them");
        assert!(shows(&rt, "src/export/cursor.rs") && shows(&rt, "web/src/exports.ts"));
        assert!(!shows(&rt, "tests/export_paging.rs"));
        press(&mut rt, "quick-filter-show-all");
        assert!(shows(&rt, "tests/export_paging.rs"));
        assert!(prefs::get().quick_filter_hidden.is_empty());
    }

    #[test]
    fn return_is_a_new_line_in_a_comment_box() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(crate::fixtures::exported_changes(), |app, item| {
            app.detail_tabs.insert(item.id.clone(), Tab::Conversation);
        });
        let key = DraftKey::Comment(rt.state.store.selected_id.clone().unwrap());
        let to = key.clone();
        rt.update(move |s, tx| focus_draft(s, tx, &to));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let shift = rune::Mods { shift: true, ..Default::default() };
        let alt = rune::Mods { alt: true, ..Default::default() };
        for (word, mods) in [("one", rune::Mods::default()), ("two", shift), ("three", alt)] {
            rt.key(rune::KeyEvent::from(rune::Key::Text(word.into())));
            rt.key(rune::KeyEvent { key: rune::Key::Enter, mods });
        }
        rt.key(rune::KeyEvent::from(rune::Key::Text("four".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.draft_text(&key), "one\ntwo\nthree\nfour");
        assert!(rt.state.store.busy.is_none(), "and nothing is posted");
    }

    #[test]
    fn exported_changes_disclosure_reaches_an_old_line_with_the_keyboard() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(crate::fixtures::exported_changes(), |_, _| {});
        let head = "exports-0-trigger";
        let expanded = |rt: &rune::Runtime<App>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(head)).map(|e| (e.role, e.focusable, e.expanded));
        assert_eq!(expanded(&rt), Some(("button", true, Some(false))));
        press(&mut rt, head);
        assert_eq!(expanded(&rt), Some(("button", true, Some(true))));
        let key = |rt: &mut rune::Runtime<App>, key| {
            rt.key(rune::KeyEvent { key, mods: rune::Mods::default() });
            rt.frame(1.0 / 60.0);
        };
        rt.update(|_, tx| tx.focus(head, true));
        rt.frame(1.0 / 60.0);
        key(&mut rt, rune::Key::Tab);
        assert!(rt.elements().iter().any(|e| e.focused && e.key.as_deref() == Some("export-jump-0-1")));
        key(&mut rt, rune::Key::Enter);
        let id = rt.state.store.selected_id.as_deref().unwrap();
        let picked = rt.state.spies[id].file.as_ref().unwrap();
        assert_eq!(picked.row, Row::Line(0, 1), "the removed line is the destination");
    }

    #[test]
    fn exported_changes_and_guided_notes_share_one_row() {
        let _serial = crate::test_support::serial();
        let rt = changes(crate::fixtures::exported_changes(), |app, item| {
            prefs::update(|p| p.experimental_guided_review = true);
            let range = crate::data::analysis::Range { id: item.id.clone(), from: "0".repeat(40), to: "1".repeat(40) };
            app.store.diff_refs.insert(
                item.id.clone(),
                crate::data::models::DiffRefs { base_sha: range.from.clone(), start_sha: range.from.clone(), head_sha: range.to.clone() },
            );
            let path = "src/export/cursor.rs".to_string();
            let mut comparison = crate::data::analysis::Comparison::default();
            comparison.notes.insert(path.clone(), vec![crate::data::analysis::Note { path, label: "Changed cursor".into(), line: Some(11), caller: false }]);
            app.store.comparison = Some((range, Loadable::Loaded(Rc::new(comparison))));
        });
        let top = |key| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is shown")).rect[1];
        assert_eq!(top("exports-0-trigger"), top("notes-0-trigger"));
    }

    #[test]
    fn with_nothing_hidden_every_file_shows() {
        let _serial = crate::test_support::serial();
        let rt = changes(quick_files(), |_, _| {
            prefs::set_ephemeral(Some(quick_prefs(&[])));
        });
        for path in ["src/export.rs", "src/export.test.ts", "web/Button.stories.tsx", "pnpm-lock.yaml"] {
            assert!(shows(&rt, path), "{path}");
        }
        assert!(!says(&rt, "hidden ·"));
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("quick-filter-chips")), "the chips are there");
    }

    #[test]
    fn a_chip_hides_its_files_at_once_and_is_remembered_and_show_all_brings_them_back() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(quick_files(), |_, _| prefs::set_ephemeral(Some(quick_prefs(&[]))));
        let chip = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("quick-filter-tests")).expect("a chip for the one test");
        assert_eq!((chip.role, chip.label.as_deref()), ("button", Some("Hide tests, 1 file")));
        assert!(shows(&rt, "src/export.test.ts"));
        press(&mut rt, "quick-filter-tests");
        assert!(!shows(&rt, "src/export.test.ts"));
        assert!(shows(&rt, "src/export.rs") && shows(&rt, "pnpm-lock.yaml"));
        assert_eq!(prefs::read(|p| p.quick_filter_hidden.clone()), ["tests"], "kept for the next launch, for every request");
        assert!(says(&rt, "1 hidden"));
        press(&mut rt, "quick-filter-show-all");
        assert!(shows(&rt, "src/export.test.ts"));
        assert!(prefs::read(|p| p.quick_filter_hidden.is_empty()));
    }

    #[test]
    fn nothing_filterable_no_chips() {
        let _serial = crate::test_support::serial();
        let files = crate::fixtures::filter_files(&["src/a.rs", "README.md"]);
        let rt = changes(files, |_, _| prefs::set_ephemeral(Some(quick_prefs(&["tests"]))));
        assert!(!rt.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("quick-filter"))));
    }

    #[test]
    fn every_file_hidden_says_so_and_offers_them_back() {
        let _serial = crate::test_support::serial();
        let files = crate::fixtures::filter_files(&["src/a.test.ts", "web/Button.stories.tsx"]);
        let mut rt = changes(files, |_, _| prefs::set_ephemeral(Some(quick_prefs(&["tests", "stories"]))));
        assert!(says(&rt, "All 2 files are hidden"));
        assert!(says(&rt, "2 hidden"), "and no word of threads when none are on them");
        assert!(!shows(&rt, "src/a.test.ts"));
        press(&mut rt, "quick-filter-show-all-empty");
        assert!(shows(&rt, "src/a.test.ts") && shows(&rt, "web/Button.stories.tsx"));
        assert!(!says(&rt, "All 2 files are hidden"));
    }

    #[test]
    fn a_jump_to_a_hidden_file_shows_it() {
        let _serial = crate::test_support::serial();
        let files = quick_files();
        let marked = Rc::new(files.clone());
        let rt = changes(files, |app, item| {
            prefs::set_ephemeral(Some(quick_prefs(&["tests"])));
            filter::reveal(app, &item.id, &marked, 0);
            assert!(app.revealed.of(&item.id).is_none(), "a file that isn't hidden needn't be asked for");
            filter::reveal(app, &item.id, &marked, 1);
        });
        assert!(shows(&rt, "src/export.test.ts"), "asked for, so it shows though its chip is pressed");
        assert!(!says(&rt, "1 hidden ·"));
    }

    #[test]
    fn every_hunk_offers_ask_and_explain_and_only_explain_sends() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(quick_files(), |_, _| {});
        let id = rt.state.store.selected_id.clone().unwrap();
        press(&mut rt, "ask-hunk-0-0");
        let chat = rt.state.ask.chat(&id).unwrap();
        assert!(chat.attachment.as_ref().unwrap().excerpt.contains("src/export.rs"), "the hunk is attached");
        assert!(chat.entries.is_empty() && chat.draft.text.is_empty(), "attaching asks nothing");
        press(&mut rt, "explain-hunk-0-0");
        let chat = rt.state.ask.chat(&id).unwrap();
        let asked: Vec<&str> = chat.entries.iter().filter(|e| e.kind == crate::data::ask::EntryKind::Question).map(|e| e.text.as_str()).collect();
        assert_eq!(asked, [crate::data::ask::review::EXPLAIN_HUNK]);
        assert!(chat.attachment.is_none(), "the hunk went with the question");
    }

    #[test]
    fn the_ask_commands_require_a_current_hunk_and_its_buttons_stay_out_of_tab() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(quick_files(), |_, _| {});
        let id = rt.state.store.selected_id.clone().unwrap();
        assert_eq!(guide::cannot_ask_hunk(&rt.state), Some("Move to a hunk first."));
        // The hunk's buttons are for the pointer: no Tab stop, so Tab down a diff skips them.
        let stop = |rt: &rune::Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.focusable);
        assert_eq!((stop(&rt, "ask-hunk-0-0"), stop(&rt, "explain-hunk-0-0")), (Some(false), Some(false)));
        rt.update(|s, tx| go(s, tx, Jump::Hunk(0, 0)));
        assert_eq!(guide::cannot_ask_hunk(&rt.state), None);
        rt.update(|s, tx| guide::ask_hunk(s, tx, false));
        let chat = rt.state.ask.chat(&id).unwrap();
        assert!(chat.attachment.is_some() && chat.entries.is_empty());
        rt.update(|s, tx| guide::ask_hunk(s, tx, true));
        let asked = rt.state.ask.chat(&id).unwrap().entries.iter().any(|e| e.text == crate::data::ask::review::EXPLAIN_HUNK);
        assert!(asked);
        rt.update(|s, _| {
            s.detail_tabs.insert(id.clone(), Tab::Overview);
        });
        assert_eq!(guide::cannot_ask_hunk(&rt.state), Some("Open the Changes tab first."));
        rt.update(|s, _| {
            s.detail_tabs.insert(id.clone(), Tab::Changes);
            s.spies.remove(&id);
        });
        assert_eq!(guide::cannot_ask_hunk(&rt.state), Some("Move to a hunk first."));
    }

    #[test]
    fn check_my_review_attaches_my_held_comments_and_sends_nothing() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(quick_files(), |app, _| app.review_panel = None);
        let id = rt.state.store.selected_id.clone().unwrap();
        rt.update(|s, _| s.review_panel = Some(id.clone()));
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        press(&mut rt, "check-review");
        let chat = rt.state.ask.chat(&id).unwrap();
        let held = chat.attachment.as_ref().expect("the held comments are attached");
        assert!(held.label.starts_with("Your review · ") && held.excerpt.contains("private and not yet sent"));
        assert!(chat.entries.is_empty(), "nothing is sent until I press Return");
        assert_eq!(chat.draft.text, crate::data::ask::review::CHECK_REVIEW);
        assert!(rt.state.review_panel.is_none() && rt.state.ask_visible);
        // What I've typed is kept: the question isn't written over it.
        rt.update(|s, _| {
            s.ask.chat_mut(&id).draft = rune::TextEdit::new("my own words".to_owned());
            assert!(outbox::attach_review(s, &id));
            assert_eq!(s.ask.chat(&id).unwrap().draft.text, "my own words");
        });
        press(&mut rt, "ask-attachment");
        assert!(rt.state.ask.chat(&id).unwrap().attachment.is_none(), "the attachment can be removed");
    }

    #[test]
    fn guided_review_checkpoint_and_ask_keep_user_control() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(quick_files(), |app, _| {
            crate::scene_comparison(app);
            let id = app.store.selected_id.clone().unwrap();
            app.detail_tabs.insert(id.clone(), Tab::Changes);
            app.ask.chat_mut(&id).draft = rune::TextEdit::new("My question".to_owned());
        });
        let id = rt.state.store.selected_id.clone().unwrap();
        let item = rt.state.store.selected().unwrap().clone();
        assert!(rt.state.store.scoped(&id));
        assert_eq!(rt.state.store.review_files(&id).unwrap().value().unwrap().len(), 3);
        press(&mut rt, "notes-0-trigger");
        assert_eq!(
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some("notes-0-trigger")).map(|e| (e.role, e.expanded, e.focusable)),
            Some(("button", Some(true), true))
        );
        assert!(says(&rt, "batch_size called from tests/export_paging.rs:2"));
        press(&mut rt, "ask-hunk-0-0");
        let chat = rt.state.ask.chat(&id).unwrap();
        assert_eq!(chat.draft.text, "My question");
        assert!(chat.attachment.as_ref().unwrap().excerpt.contains("limit.clamp"));
        assert!(chat.entries.is_empty());
        assert!(rt.find("ask-chips").is_none());
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        press(&mut rt, "ask-attachment");
        assert!(rt.state.ask.chat(&id).unwrap().attachment.is_none());
        rt.update(|s, _| guide::save(s, &item, true));
        assert!(!rt.state.store.scoped(&id));
        assert_eq!(rt.state.store.review_files(&id).unwrap().value().unwrap().len(), 5);
        assert!(guide::checkpoint(&item).is_none());
    }

    #[test]
    fn guided_review_partial_patches_do_not_complete_unseen_files() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(quick_files(), |app, _| crate::scene_comparison(app));
        rt.update(|s, _| {
            let item = s.store.selected().unwrap().clone();
            let files = s.store.review_files(&item.id).unwrap().value().unwrap().clone();
            let full = s.store.diffs[&item.id].value().unwrap().clone();
            let mut partial = files[1].clone();
            partial.diff.push_str("+extra line\n");
            set_viewed(s, &item, &partial.prepared(), true);
            assert_eq!(s.store.viewed(&full[1], &item), Viewed::No);
            assert!(!s.collapsed.contains(&format!("{}|{}", item.id, full[1].id())));
            set_viewed(s, &item, &files[0], true);
            set_viewed(s, &item, &files[2], true);
            assert!(s.store.scoped(&item.id), "marking files viewed keeps the comparison open");
            assert_eq!(guide::checkpoint(&item), s.store.scope.as_ref().map(|range| range.from.clone()));
            assert_eq!(s.store.viewed(&full[1], &item), Viewed::No);
        });
    }

    #[test]
    fn reading_order_revisits_changes_then_the_walkthrough_then_the_rest_with_nothing_switched_on() {
        let _serial = crate::test_support::serial();
        let files = crate::fixtures::filter_files(&["README.md", "src/a.rs", "api.proto", "src/a.test.ts", "src/b.rs"]);
        let marked = files.clone();
        let mut rt = changes(files, |app, item| {
            let mut old = marked[1].clone();
            old.diff.push_str("+previous version\n");
            app.store.set_viewed(true, &old.prepared(), item);
            app.store.set_viewed(true, &marked[4], item);
            assert_eq!(first_unviewed(app, item), Some(1));
            prefs::set_ephemeral(Some(quick_prefs(&["tests"])));
            assert!(!prefs::read(|p| p.experimental_guided_review));
            assert_eq!(first_unviewed(app, item), Some(1));
            app.detail_tabs.insert(item.id.clone(), Tab::Overview);
        });
        let id = rt.state.store.selected_id.clone().unwrap();
        to_start(&mut rt);
        press(&mut rt, "start-changes");
        // The rest keep the forge's order: README before the contract.
        for index in [1, 0, 2] {
            assert_eq!(rt.state.tab(&id), Tab::Changes);
            assert_eq!(rt.state.spies[&id].file.as_ref().map(|p| p.what).or(rt.state.spies[&id].aimed), Some(index));
            rt.update(|s, tx| {
                assert!(actions::on_key(s, &rune::KeyEvent::from(rune::Key::Text("v".into())), tx));
            });
            for _ in 0..5 {
                rt.frame(1.0 / 60.0);
            }
        }
        // The reading order ended with the last changed file, so the last V is a plain one: it stays.
        assert_eq!(rt.state.tab(&id), Tab::Changes);
        let item = rt.state.store.selected().unwrap();
        assert_eq!(rt.state.store.viewed_count(&marked, item), 4);
        assert_eq!(first_unviewed(&rt.state, item), None);
        assert_eq!(rt.state.store.viewed(&marked[3], item), Viewed::No);
    }

    /// Scrolls the overview until its card's button is in view.
    fn to_start(rt: &mut rune::Runtime<App>) {
        for _ in 0..20 {
            if rt.elements().iter().any(|e| e.key.as_deref() == Some("start-changes") && e.rect[1] < 740.0) {
                break;
            }
            rt.wheel(800.0, 500.0, -200.0);
            rt.frame(1.0 / 60.0);
        }
    }

    /// Writes a "Review guide" of `steps` into the first review's description.
    fn walkthrough(app: &mut App, item: &MergeRequest, steps: &[&str]) {
        let mut words = String::from("Streams one batch at a time.\n\n## Review guide\n");
        for step in steps {
            words += &format!("- `{step}` — look here\n");
        }
        let request = app.store.accounts.get_mut(&item.forge).unwrap().open.iter_mut().find(|m| m.id == item.id).unwrap();
        request.description = words;
    }

    /// The files in the order the list draws them, by path.
    fn reading(rt: &rune::Runtime<App>) -> Vec<String> {
        let s = &rt.state;
        let item = s.store.selected().unwrap();
        let files = s.store.review_files(&item.id).unwrap().value().unwrap();
        let filter = filter::current(s, item, files);
        let order = guide::listed(s, item, files, &filter).unwrap_or_else(|| filter.shown());
        order.into_iter().map(|f| files[f].path().to_owned()).collect()
    }

    #[test]
    fn without_a_walkthrough_or_a_changed_file_changes_lists_files_as_the_forge_does() {
        let _serial = crate::test_support::serial();
        let files = quick_files();
        let marked = files.clone();
        let rt = changes(files, |app, item| {
            app.store.set_viewed(true, &marked[0], item);
        });
        let item = rt.state.store.selected().unwrap();
        assert!(!guide::offers(&rt.state, item, &marked), "nothing to put first");
        assert_eq!(reading(&rt), ["src/export.rs", "src/export.test.ts", "web/Button.stories.tsx", "pnpm-lock.yaml"], "a viewed file stays where it is");
        assert!(rt.find("reading-order").is_none(), "no line over the list, no order to choose");
        assert!(rt.find("reading-order-menu").is_none());
        assert!(rt.find("file-entry-0").is_some(), "the tree's rows, as before");
    }

    #[test]
    fn a_walkthrough_puts_its_files_first_and_the_line_says_why() {
        let _serial = crate::test_support::serial();
        let files = quick_files();
        let mut rt = changes(files, |app, item| walkthrough(app, item, &["pnpm-lock.yaml", "src/export.rs"]));
        assert_eq!(reading(&rt), ["pnpm-lock.yaml", "src/export.rs", "src/export.test.ts", "web/Button.stories.tsx"]);
        assert!(says(&rt, "2 walkthrough steps  ·  2 other files"));
        // The order is mine to switch: the control is a Tab stop, and the choice is kept.
        let choose = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("reading-order-menu")).expect("the control is in the list's head");
        assert_eq!((choose.role, choose.focusable, choose.label.as_deref()), ("button", true, Some("Reading Order")));
        rt.update(|_, _| prefs::update(|p| p.reading_order = false));
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(reading(&rt), ["src/export.rs", "src/export.test.ts", "web/Button.stories.tsx", "pnpm-lock.yaml"]);
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("reading-order-menu") && e.label.as_deref() == Some("As the Forge Lists Them")));
    }

    #[test]
    fn changed_again_files_come_first_and_the_filter_leaves_out_what_it_hides() {
        let _serial = crate::test_support::serial();
        let files = quick_files();
        let marked = files.clone();
        let rt = changes(files, |app, item| {
            let mut old = marked[1].clone();
            old.diff.push_str("+previous\n");
            app.store.set_viewed(true, &old.prepared(), item);
            walkthrough(app, item, &["pnpm-lock.yaml"]);
            prefs::set_ephemeral(Some(quick_prefs(&[])));
        });
        assert_eq!(reading(&rt), ["src/export.test.ts", "pnpm-lock.yaml", "src/export.rs", "web/Button.stories.tsx"]);
        assert!(says(&rt, "1 file changed again  ·  1 walkthrough step  ·  2 other files"));
        let rt = changes(quick_files(), |app, item| {
            let mut old = marked[1].clone();
            old.diff.push_str("+previous\n");
            app.store.set_viewed(true, &old.prepared(), item);
            walkthrough(app, item, &["pnpm-lock.yaml", "src/export.rs"]);
            prefs::set_ephemeral(Some(quick_prefs(&["tests", "generated"])));
        });
        assert_eq!(reading(&rt), ["src/export.rs", "web/Button.stories.tsx"], "the changed test file and the lock file are hidden");
        assert!(says(&rt, "1 walkthrough step  ·  1 other file"));
    }

    #[test]
    fn the_experiment_off_shows_no_checkpoint_or_analysis_controls() {
        let _serial = crate::test_support::serial();
        let prepare = |app: &mut App, item: &MergeRequest| {
            walkthrough(app, item, &["src/export.rs"]);
            app.detail_tabs.insert(item.id.clone(), Tab::Overview);
        };
        let mut rt = changes(quick_files(), prepare);
        to_start(&mut rt);
        assert!(rt.find("start-changes").is_some(), "the card is there for everyone");
        assert!(rt.find("checkpoint-menu").is_none());
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.detail_tabs.insert(id, Tab::Changes);
        });
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        for key in ["checkpoint-menu", "analyze-files", "compare-checkpoint"] {
            assert!(rt.find(key).is_none(), "{key}");
        }
        let mut rt = changes(quick_files(), |app, item| {
            prepare(app, item);
            prefs::update(|p| p.experimental_guided_review = true);
        });
        to_start(&mut rt);
        assert!(rt.find("checkpoint-menu").is_some(), "the experiment joins its controls to the card");
    }

    #[test]
    fn the_overview_card_starts_a_first_visit_and_continues_a_return() {
        let _serial = crate::test_support::serial();
        let files = quick_files();
        let marked = files.clone();
        let mut rt = changes(files, |app, item| {
            walkthrough(app, item, &["web/Button.stories.tsx"]);
            app.detail_tabs.insert(item.id.clone(), Tab::Overview);
        });
        to_start(&mut rt);
        let label = |rt: &rune::Runtime<App>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("start-changes")).and_then(|e| e.label);
        assert_eq!(label(&rt).as_deref(), Some("Start Reading"));
        assert!(says(&rt, "4 files to review"));
        assert!(says(&rt, "The author wrote a walkthrough of 1 file, then 3 other files"));
        rt.update(|s, _| {
            let item = s.store.selected().unwrap().clone();
            s.store.set_viewed(true, &marked[0], &item);
        });
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(label(&rt).as_deref(), Some("Continue Reading"));
        assert!(says(&rt, "Next  ·  web/Button.stories.tsx"));
    }

    #[test]
    fn j_k_and_v_follow_the_order_that_is_showing() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(quick_files(), |app, item| walkthrough(app, item, &["pnpm-lock.yaml", "src/export.rs"]));
        let id = rt.state.store.selected_id.clone().unwrap();
        let at = |rt: &rune::Runtime<App>| rt.state.spies[&id].aimed.or(rt.state.spies[&id].file.as_ref().map(|p| p.what));
        let settle = |rt: &mut rune::Runtime<App>| {
            for _ in 0..6 {
                rt.frame(1.0 / 60.0);
            }
        };
        // Straight after one another, as the keys come: the page hasn't scrolled between them.
        for expect in [3, 0, 1] {
            rt.update(|s, tx| assert!(step(s, tx, 1)));
            assert_eq!(at(&rt), Some(expect), "J goes down the reading order");
        }
        rt.update(|s, tx| assert!(step(s, tx, -1)));
        assert_eq!(at(&rt), Some(0), "and K back up it");
        // V on the first of the order marks it and goes to the second.
        rt.update(|s, tx| go(s, tx, Jump::File(Some(3))));
        settle(&mut rt);
        rt.update(|s, tx| assert!(toggle_viewed(s, tx)));
        settle(&mut rt);
        assert_eq!(at(&rt), Some(0));
        let item = rt.state.store.selected().unwrap().clone();
        assert_eq!(first_unviewed(&rt.state, &item), Some(0));
        // Switched to the forge's order, J and K and the first file follow that.
        prefs::update(|p| p.reading_order = false);
        settle(&mut rt);
        assert_eq!(first_unviewed(&rt.state, &item), Some(0));
        rt.update(|s, tx| go(s, tx, Jump::Tab(Tab::Changes)));
        rt.update(|s, tx| {
            s.spies.remove(&id);
            assert!(step(s, tx, 1));
        });
        settle(&mut rt);
        assert_eq!(at(&rt), Some(0));
        rt.update(|s, tx| assert!(step(s, tx, 1)));
        settle(&mut rt);
        assert_eq!(at(&rt), Some(1), "the forge's second file, not the walkthrough's");
    }

    #[test]
    fn v_on_the_last_file_returns_to_overview_only_while_a_reading_order_applies() {
        let _serial = crate::test_support::serial();
        let last_v = |rt: &mut rune::Runtime<App>| {
            rt.update(|s, tx| go(s, tx, Jump::File(Some(0))));
            for _ in 0..6 {
                rt.frame(1.0 / 60.0);
            }
            rt.update(|s, tx| assert!(toggle_viewed(s, tx)));
            for _ in 0..10 {
                rt.frame(1.0 / 60.0);
            }
        };
        let one = || crate::fixtures::filter_files(&["src/export.rs"]);
        let mut plain = changes(one(), |_, _| {});
        let id = plain.state.store.selected_id.clone().unwrap();
        last_v(&mut plain);
        assert_eq!(plain.state.tab(&id), Tab::Changes, "no order, so V stays where it always did");
        let mut ordered = changes(one(), |app, item| walkthrough(app, item, &["src/export.rs"]));
        last_v(&mut ordered);
        assert_eq!(ordered.state.tab(&id), Tab::Overview, "a walkthrough applies, so it goes back to the card");
    }

    #[test]
    fn viewing_the_last_file_shown_says_what_the_filter_hides_and_overview_can_show_all() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(quick_files(), |app, item| {
            walkthrough(app, item, &["src/export.rs"]);
            prefs::set_ephemeral(Some(quick_prefs(&["tests", "generated", "stories"])));
        });
        let id = rt.state.store.selected_id.clone().unwrap();
        rt.update(|s, tx| go(s, tx, Jump::File(Some(0))));
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
        rt.update(|s, tx| assert!(toggle_viewed(s, tx)));
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.tab(&id), Tab::Overview);
        let said = rt.state.store.toast.as_deref().unwrap_or_default();
        assert!(said.contains("3 files are hidden by the quick filter"), "the message names how many the filter still hides: {said}");
        to_start(&mut rt);
        assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("3 hidden by the quick filter"))));
        press(&mut rt, "overview-show-all");
        assert!(prefs::read(|p| p.quick_filter_hidden.is_empty()));
    }

    #[test]
    fn start_with_goes_to_the_first_file_not_viewed_among_those_shown() {
        let _serial = crate::test_support::serial();
        let files = quick_files();
        let marked = Rc::new(files.clone());
        let (mut hiding, mut all) = (None, None);
        let _rt = changes(files, |app, item| {
            // Only the test file and the lock file are left to view.
            app.store.set_viewed(true, &marked[0], item);
            app.store.set_viewed(true, &marked[2], item);
            prefs::set_ephemeral(Some(quick_prefs(&["tests", "generated"])));
            hiding = Some((first_unviewed(app, item), filter::current(app, item, &marked).shown()));
            prefs::set_ephemeral(Some(quick_prefs(&[])));
            all = Some(first_unviewed(app, item));
        });
        assert_eq!(hiding, Some((None, vec![0, 2])), "what's left is hidden, so there's nowhere to start");
        assert_eq!(all, Some(Some(1)));
    }

    #[test]
    fn files_step_one_at_a_time_and_stop_at_the_ends() {
        assert_eq!(step_file(None, 1, 3), Some(0));
        assert_eq!(step_file(Some(0), 1, 3), Some(1));
        assert_eq!(step_file(Some(2), 1, 3), Some(2), "J on the last file stays there");
        assert_eq!(step_file(Some(1), -1, 3), Some(0));
        assert_eq!(step_file(Some(0), -1, 3), None, "K on the first file goes to the top of the tab");
        assert_eq!(step_file(None, -1, 3), None);
        assert_eq!(step_file(None, 1, 0), None, "no files, nowhere to go");
        assert_eq!(step_file(Some(7), -1, 3), Some(1), "a file the diff no longer has counts as its last");
    }

    #[test]
    fn j_and_k_step_over_the_files_the_quick_filter_hides() {
        let shown = [0, 2, 3, 6];
        assert_eq!(step_shown(&shown, None, 1), Some(0));
        assert_eq!(step_shown(&shown, Some(0), 1), Some(2), "file 1 is hidden");
        assert_eq!(step_shown(&shown, Some(3), 1), Some(6), "files 4 and 5 are");
        assert_eq!(step_shown(&shown, Some(6), 1), Some(6), "the last shown is the end");
        assert_eq!(step_shown(&shown, Some(6), -1), Some(3));
        assert_eq!(step_shown(&shown, Some(0), -1), None, "K on the first shown goes to the top");
        assert_eq!(step_shown(&shown, Some(5), 1), Some(6), "from a hidden file, on from the last shown before it");
        assert_eq!(step_shown(&[], None, 1), None);
    }

    #[test]
    fn j_and_k_from_a_file_the_filter_hides_again_go_to_its_neighbours() {
        // A jump revealed file 5, then a chip hid it again: it sits between 3 and 6.
        let shown = [0, 2, 3, 6];
        assert_eq!(step_shown(&shown, Some(5), 1), Some(6), "J goes to the first shown after it");
        assert_eq!(step_shown(&shown, Some(5), -1), Some(3), "K to the last shown before it, not the one before that");
        assert_eq!(step_shown(&shown, Some(1), -1), Some(0));
        assert_eq!(step_shown(&shown, Some(1), 1), Some(2));
        assert_eq!(step_shown(&shown, Some(9), 1), Some(6), "past the last shown, J stays at the end");
        assert_eq!(step_shown(&shown, Some(9), -1), Some(6));
        assert_eq!(step_shown(&[2, 3], Some(0), -1), None, "before the first shown, K goes to the top");
        assert_eq!(step_shown(&[2, 3], Some(0), 1), Some(2));
        assert_eq!(step_shown(&[], Some(4), -1), None);
    }

    #[test]
    fn j_and_k_with_nothing_hidden_step_as_without_the_filter() {
        assert_eq!(step_to(None, 3, Some(7), -1), Some(1), "K from a stale index past the end goes to the file before the last");
        assert_eq!(step_to(None, 3, Some(7), -1), step_file(Some(7), -1, 3));
        assert_eq!(step_to(None, 3, Some(7), 1), Some(2));
        assert_eq!(step_to(None, 3, None, 1), Some(0));
        assert_eq!(step_to(None, 0, None, 1), None);
        assert_eq!(step_to(Some(&[0, 2, 3, 6]), 7, Some(9), -1), Some(6), "with files hidden it goes by the shown ones");
    }

    #[test]
    fn a_diffs_categories_are_worked_out_once_and_the_reveals_resolved_once() {
        let files = Rc::new(quick_files());
        let (first, again) = (filter::categories(&files), filter::categories(&files));
        assert!(Rc::ptr_eq(&first, &again), "the same diff, the same answer");
        let other = Rc::new(quick_files());
        assert!(!Rc::ptr_eq(&first, &filter::categories(&other)), "a new diff is read again");
        assert_eq!(first.len(), 4);
    }

    /// The first thread of the fixtures, moved to line 2 of `path`, as the only thread.
    fn thread_on(app: &mut App, item: &MergeRequest, path: &str, head_sha: Option<&str>) {
        let mut thread = app.store.discussions.get(&item.id).and_then(Loadable::value).and_then(|t| t.first().cloned()).expect("a thread");
        for note in &mut thread.notes {
            note.position = Some(crate::data::models::Position {
                new_path: Some(path.into()),
                old_path: Some(path.into()),
                new_line: Some(2),
                old_line: None,
                head_sha: head_sha.map(String::from),
                line_range: None,
            });
        }
        app.store.discussions.insert(item.id.clone(), Loadable::Loaded(Rc::new(vec![thread])));
    }

    #[test]
    fn n_and_p_in_commits_mode_see_the_threads_on_hidden_files() {
        let _serial = crate::test_support::serial();
        let (mut files_mode, mut hidden_in_files, mut in_commits) = (None, None, None);
        let _rt = changes(quick_files(), |app, item| {
            thread_on(app, item, "src/export.test.ts", None);
            prefs::set_ephemeral(Some(quick_prefs(&["tests"])));
            hidden_in_files = Some(thread_places(app, &item.id, Tab::Changes).1.len());
            prefs::set_ephemeral(Some(quick_prefs(&[])));
            files_mode = Some(thread_places(app, &item.id, Tab::Changes).1.len());
            prefs::set_ephemeral(Some(prefs::Prefs { commits_mode: true, ..quick_prefs(&["tests"]) }));
            in_commits = Some(thread_places(app, &item.id, Tab::Changes).1.len());
            let files = app.store.diffs.get(&item.id).and_then(Loadable::value).cloned().unwrap();
            filter::reveal(app, &item.id, &files, 1);
            assert!(app.revealed.of(&item.id).is_none(), "Commits mode has no filter to reveal a file from");
        });
        assert_eq!(files_mode, Some(1));
        assert_eq!(hidden_in_files, Some(0), "on the Changes tab as filtered, it's in the conversation");
        assert_eq!(in_commits, Some(1), "the filter has no say in commits mode");
    }

    #[test]
    fn the_hidden_threads_are_counted_by_their_file_outdated_or_not() {
        let _serial = crate::test_support::serial();
        let rt = changes(quick_files(), |app, item| {
            // Left on an older commit of the test file: no line of today's diff, still a thread on it.
            thread_on(app, item, "src/export.test.ts", Some("0ld5ha"));
            app.store
                .diff_refs
                .insert(item.id.clone(), crate::data::models::DiffRefs { base_sha: "b".into(), start_sha: "s".into(), head_sha: "n3wh3ad".into() });
            prefs::set_ephemeral(Some(quick_prefs(&["tests"])));
        });
        assert!(says(&rt, "1 hidden · 1 open thread"));
    }

    #[test]
    fn threads_step_in_the_tabs_order_and_stop_at_the_ends() {
        // Threads 3 and 1 on line 8 of the first file, 0 on line 2 of the second: by place, then
        // by index on a shared line.
        let order = [((0, 8), 1), ((0, 8), 3), ((1, 2), 0)];
        assert_eq!(thread_after(&order, Some(((0, 8), 1)), (0, 0), true), Some(3), "the other thread on the same line comes next");
        assert_eq!(thread_after(&order, Some(((0, 8), 3)), (0, 0), true), Some(0));
        assert_eq!(thread_after(&order, Some(((1, 2), 0)), (0, 0), true), None, "N on the last thread stays there");
        assert_eq!(thread_after(&order, Some(((0, 8), 3)), (0, 0), false), Some(1));
        assert_eq!(thread_after(&order, Some(((0, 8), 1)), (0, 0), false), None, "P on the first thread stays there");
        assert_eq!(thread_after(&[], None, (0, 0), true), None, "no threads, nowhere to go");
    }

    #[test]
    fn with_no_thread_picked_n_and_p_start_from_the_screen() {
        let order = [((0, 8), 1), ((1, 2), 0), ((2, 5), 2)];
        assert_eq!(thread_after(&order, None, (0, 0), true), Some(1), "from the top of the tab, the first thread");
        assert_eq!(thread_after(&order, None, (1, 2), true), Some(0), "a thread at the top of the screen is the next one");
        assert_eq!(thread_after(&order, None, (1, 9), true), Some(2), "the first under the screen's top");
        assert_eq!(thread_after(&order, None, (1, 9), false), Some(0), "the last above it");
        assert_eq!(thread_after(&order, None, (0, 0), false), None);
    }

    #[test]
    fn open_threads_step_on_from_a_thread_just_resolved() {
        // The picked thread (index 1) was just resolved: it's out of the open threads but keeps
        // its place, so N goes on past it rather than back to the top.
        let open = [((0, 3), 0), ((2, 1), 2)];
        assert_eq!(thread_after(&open, Some(((1, 4), 1)), (0, 0), true), Some(2));
        assert_eq!(thread_after(&open, Some(((1, 4), 1)), (0, 0), false), Some(0));
    }

    #[test]
    fn v_goes_on_to_the_next_file_not_viewed_then_from_the_first() {
        assert_eq!(next_unviewed(&[true, true, false, false], 1), Some(2));
        assert_eq!(next_unviewed(&[true, false, true, true], 2), Some(1), "past the last, it goes round to the first left");
        assert_eq!(next_unviewed(&[false, true, true], 1), Some(0));
        assert_eq!(next_unviewed(&[true, true, true], 1), None, "every file viewed");
        assert_eq!(next_unviewed(&[true], 0), None);
    }

    #[test]
    fn a_row_between_diff_lines_counts_as_the_line_after_it() {
        let gap = Gap { at: 4, new_start: 1, old_start: 1, len: Some(3) };
        let rows = [
            Row::ListHead,
            Row::Entry(1),
            Row::ListEnd,
            Row::FileHeader(0),
            Row::Top(0),
            Row::Shown(0, 2, 2),
            Row::Gap(0, gap),
            Row::Line(0, 4),
            Row::Footer(0),
            Row::FileHeader(1),
        ];
        assert_eq!(diff_place(&rows, 0), (0, 0));
        assert_eq!(diff_place(&rows, 1), (0, 0), "the file list's rows sit above every diff");
        assert_eq!(diff_place(&rows, 3), (0, 0));
        assert_eq!(diff_place(&rows, 5), (0, 4), "a line shown from a gap sits before the line after the gap");
        assert_eq!(diff_place(&rows, 7), (0, 4));
        assert_eq!(diff_place(&rows, 8), (0, usize::MAX), "a file's end comes after its last line");
        assert_eq!(diff_place(&rows, 9), (1, 0));
        let talk = [Row::Thread(0), Row::Thread(1), Row::Composer];
        assert_eq!(talk_place(&talk, 1), (1, 0));
        assert_eq!(talk_place(&talk, 2), (usize::MAX, 0), "under the last thread, P goes back to it");
    }

    #[test]
    fn inline_and_split_rows_place_in_the_order_they_show() {
        // Three removed lines, two added: Inline keeps the third apart, Split leaves it alone.
        let diff = "@@ -1,3 +1,2 @@\n-let a = 1;\n-let b = 2;\n-let c = 3;\n+let a = 10;\n+let b = 20;\n tail\n";
        let lines = DiffLine::parse(diff);
        let marked: Vec<usize> = crate::data::styler::word_marks(&lines).into_iter().map(|(l, _)| l).collect();
        let file = FileDiff {
            old_path: "a.rs".into(),
            new_path: "a.rs".into(),
            diff: diff.into(),
            new_file: false,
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
        .prepared();
        for mode in [DiffMode::Inline, DiffMode::Split] {
            let items = crate::data::styler::layout(&lines, mode, |l| marked.contains(&l));
            let rows: Vec<Row> = items.iter().map(|&it| row_of(0, it, &file, mode)).collect();
            let places: Vec<_> = (0..rows.len()).map(|i| diff_place(&rows, i)).collect();
            assert!(places.windows(2).all(|w| w[0] < w[1]), "{mode:?}: {rows:?} placed {places:?}");
            for (i, item) in items.iter().enumerate() {
                for l in 0..lines.len() {
                    if item.has(l) {
                        assert_eq!(places[i], (0, item.place()), "a thread on line {l} sorts with its row");
                    }
                }
            }
        }
    }

    #[test]
    fn a_pick_stays_until_its_row_has_shown_and_gone() {
        let mut picked = Picked::new("t1".to_string(), Row::Thread(2));
        assert!(picked.stays(&[Row::Thread(0)]), "the jump hasn't landed yet");
        assert!(picked.stays(&[Row::Thread(1), Row::Thread(2)]));
        assert!(picked.stays(&[Row::Thread(2), Row::Composer]));
        assert!(!picked.stays(&[Row::Composer]), "scrolled away from it");
    }

    #[test]
    fn jumps_open_the_tab_their_place_is_on() {
        assert_eq!(Jump::File(Some(2)).tab(), Tab::Changes);
        assert_eq!(Jump::Line("t1".into()).tab(), Tab::Changes);
        assert_eq!(Jump::Thread("t1".into()).tab(), Tab::Conversation);
        assert_eq!(Jump::Composer.tab(), Tab::Conversation);
    }

    #[test]
    fn every_thread_is_in_the_conversation_and_those_on_a_line_under_it_once() {
        let (_, diffs, threads) = crate::fixtures::load();
        let (id, files) = diffs.into_iter().find(|(_, files)| files[0].new_path == "src/export/job.rs").unwrap();
        let threads = &threads[&id];
        let talk = Some(Loadable::Loaded(Rc::new(threads.clone())));
        let rows = conversation_rows(talk.as_ref(), threads.len());
        let listed: Vec<usize> = rows.iter().filter_map(|r| if let Row::Thread(t) = r { Some(*t) } else { None }).collect();
        assert_eq!(listed, (0..threads.len()).collect::<Vec<_>>(), "every thread, in order");
        assert_eq!(rows.last(), Some(&Row::Composer), "it ends with the comment box");
        assert_eq!(conversation_rows(talk.as_ref(), 0)[0], Row::Empty("No comments yet."));

        let placed = Placed::new(threads, None, &files);
        // Two on lines of job.rs (one a pending draft) and one on exports.ts; general notes, and
        // one on a file the diff doesn't have, sit nowhere.
        assert_eq!(placed.at.iter().flatten().count(), 3);
        assert_eq!(placed.by_file[0].len(), 2);
        let lines: Vec<usize> = (0..files[0].lines.len()).filter(|&l| !placed.on(0, l).is_empty()).collect();
        assert_eq!(lines.len(), 2, "each under its own line");
        assert_eq!(placed.at[placed.on(0, lines[0])[0]], Some((0, lines[0])), "a jump to its line finds the row it's under");
        // The fixture's positions name no commit, so they hold for any head.
        assert_eq!(Placed::new(threads, Some("abc"), &files).at, placed.at);
    }

    #[test]
    fn pending_comments_neither_resolve_nor_reopen_a_thread() {
        let (_, _, threads) = crate::fixtures::load();
        let all: Vec<&Discussion> = threads.values().flatten().collect();
        let find = |id: &str| *all.iter().find(|t| t.id == id).unwrap();
        assert_eq!(resolved(find("t1")), Some(false), "a held reply leaves the thread open");
        assert_eq!(resolved(find("t4")), Some(true));
        assert_eq!(resolved(find("draft-22")), None, "a thread that's only a draft can't be resolved yet");
        assert!(!is_open(find("draft-22")));
    }

    #[test]
    fn review_shows_where_approve_does_and_on_my_own_with_comments_held_or_a_summary_written() {
        let (accounts, ..) = crate::fixtures::load();
        let open = accounts.values().next().unwrap().open[0].clone();
        assert!(reviews(&open, false, 0, false));
        assert!(!reviews(&open, true, 0, false), "nothing to finish on my own");
        assert!(reviews(&open, true, 2, false));
        assert!(reviews(&open, true, 0, true), "a summary of mine is something to finish");
        let merged = MergeRequest { state: "merged".into(), ..open };
        assert!(!reviews(&merged, false, 2, true));
    }

    #[test]
    fn the_bar_tightens_as_the_card_narrows() {
        assert_eq!(room([0.0, 0.0, 900.0, 600.0]), Room::Wide);
        assert_eq!(room([0.0, 0.0, 600.0, 600.0]), Room::Narrow);
        // The Ask panel open beside the default sidebar in an 1100pt window.
        assert_eq!(room([0.0, 0.0, 384.0, 600.0]), Room::Tight);
    }

    #[test]
    fn a_conversation_on_its_way_shows_its_outline_and_a_lost_one_is_said_aloud() {
        let _serial = crate::test_support::serial();
        let rt = changes(Vec::new(), |app, item| {
            app.store.discussions.insert(item.id.clone(), Loadable::Loading);
            app.detail_tabs.insert(item.id.clone(), Tab::Conversation);
        });
        let outline = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("threads-loading")).expect("the threads' outline");
        assert_eq!((outline.role, outline.label.as_deref()), ("status", Some("Loading the conversation…")));
        let rt = changes(Vec::new(), |app, item| {
            app.store.discussions.insert(item.id.clone(), Loadable::Failed("no network.".into()));
            app.detail_tabs.insert(item.id.clone(), Tab::Conversation);
        });
        assert!(rt.find("threads-loading").is_none());
        assert!(says(&rt, "Couldn’t load the conversation: no network."));
        assert!(rt.elements().iter().any(|e| e.role == "alert"));
    }

    /// Viewed is one colour wherever a review says it: the mark in the list, the checkbox on a
    /// file's header and the one on a commit's are the same green. Clay is for unread, pending
    /// and action, so a ticked box has none of it, in its mark or under it.
    #[test]
    fn every_viewed_mark_is_the_same_green() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        let p = Pal::new(true);
        let near = |a: rune::Color, b: rune::Color| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() + (a.a - b.a).abs() < 0.004;
        // A commit's checkbox, then a file's: each scene has one ticked and its mark in the list.
        for scene in [crate::scene_commits as fn(&mut App), crate::scene_start_file] {
            prefs::set_ephemeral(Some(prefs::Prefs::default()));
            let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
            rt.update(|s, _| scene(s));
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            let all = rt.elements();
            let boxes: Vec<&rune::ElementInfo> = all.iter().filter(|e| e.key.as_deref() == Some("viewed") && e.role == "checkbox").collect();
            let ticked: Vec<&&rune::ElementInfo> = boxes.iter().filter(|b| b.fill.a > 0.0).collect();
            assert!(ticked.len() == 1 && boxes.len() > 1, "one ticked box among {}", boxes.len());
            let ticked = ticked[0];
            assert!(near(ticked.fill, p.hover), "it stands on the neutral fill: {:?}", ticked.fill);
            let inks = |within: &str| all.iter().filter(|e| e.role == "icon" && e.path.starts_with(within)).filter_map(|e| e.text_color).collect::<Vec<_>>();
            let mark = inks(&ticked.path);
            assert!(near(mark[0], p.green), "its box is green: {mark:?}");
            assert!(!mark.iter().any(|ink| near(*ink, p.accent)) && !near(ticked.fill, p.accent_soft), "and nothing of it is clay");
            // The same green as the mark the list gives what's viewed.
            let elsewhere = all
                .iter()
                .filter(|e| e.role == "icon" && !e.path.starts_with(&ticked.path))
                .filter_map(|e| e.text_color)
                .filter(|ink| near(*ink, mark[0]))
                .count();
            assert!(elsewhere > 0, "the list marks it in the same green");
            // A box not ticked is the quiet square it was.
            let open = boxes.iter().find(|b| b.fill.a == 0.0).expect("one not viewed");
            assert!(inks(&open.path).iter().all(|ink| near(*ink, p.tertiary)));
        }
    }

    #[test]
    fn a_marked_commits_files_show_and_hide_from_a_button_that_says_which() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_commits(s));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let fold = |rt: &rune::Runtime<App>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("fold")).expect("a viewed commit folds its files");
        let shut = fold(&rt);
        assert_eq!((shut.role, shut.expanded, shut.focusable, shut.label.as_deref()), ("button", Some(false), true, Some("Show Files")));
        press(&mut rt, "fold");
        let open = fold(&rt);
        assert_eq!((open.expanded, open.label.as_deref()), (Some(true), Some("Hide Files")));
        assert_eq!(rt.state.commits_open.len(), 1);
    }

    #[test]
    fn c_and_r_put_the_caret_in_the_comment_box_on_the_open_tab() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        // Where the caret is after `key`, on a scene with `thread` picked on `tab` as N would.
        let caret = |scene: fn(&mut App), picked: Option<(Tab, &'static str)>, key: &str| {
            prefs::set_ephemeral(Some(prefs::Prefs::default()));
            let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
            rt.update(|s, tx| {
                scene(s);
                if let Some(jump) = picked.and_then(|(tab, thread)| pick_thread(s, tab, thread)) {
                    go(s, tx, jump);
                }
            });
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            rt.key(rune::KeyEvent::from(rune::Key::Text(key.into())));
            for _ in 0..6 {
                rt.frame(1.0 / 60.0);
            }
            let field = rt.elements().into_iter().find(|e| e.focused && !e.exiting).expect("the caret is in a field");
            assert_eq!(field.role, "textbox");
            field.path
        };
        assert!(caret(crate::scene_changes, None, "c").contains("conversation-rows/composer"));
        // The first thread is on a line near the top, so both tabs draw its card: the box is
        // the open tab's.
        let on_changes = caret(crate::scene_changes, Some((Tab::Changes, "t1")), "r");
        assert!(on_changes.contains("changes-rows") && on_changes.contains("thread-t1"), "{on_changes}");
        let in_talk = caret(crate::scene_discussion, Some((Tab::Conversation, "t1")), "r");
        assert!(in_talk.contains("conversation-rows") && in_talk.contains("thread-t1"), "{in_talk}");
    }

    /// Approve is the filled button only where approving is the likely next step. On a draft,
    /// or under a failed pipeline, it's the neutral button it is with comments pending: still
    /// there, still approving when pressed, and its tip says why it's quiet.
    #[test]
    fn approve_is_not_the_filled_button_on_a_draft_or_under_a_failed_pipeline() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        let p = Pal::new(true);
        let near = |a: rune::Color, b: rune::Color| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() + (a.a - b.a).abs() < 0.004;
        // The first review, with nothing pending unless `pending`, as `shape` leaves it.
        let window = |pending: bool, shape: fn(&mut MergeRequest)| {
            prefs::set_ephemeral(Some(prefs::Prefs::default()));
            let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
            rt.update(|s, _| {
                crate::fixture(s);
                let id = s.store.selected_id.clone().expect("a review");
                if !pending {
                    s.store.discussions.insert(id.clone(), Loadable::Loaded(Default::default()));
                }
                for item in s.store.accounts.values_mut().flat_map(|account| account.open.iter_mut()).filter(|item| item.id == id) {
                    shape(item);
                }
            });
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            rt
        };
        let button =
            |rt: &rune::Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}"));
        let why = |rt: &rune::Runtime<App>| {
            let tree = rt.accessibility_tree();
            tree.nodes.iter().map(|(_, n)| n).find(|n| n.author_id() == Some(APPROVE_BUTTON)).and_then(|n| n.description().map(str::to_string))
        };

        // Ready to approve: the filled clay action, with nothing more to say.
        let rt = window(false, |item| (item.draft, item.pipeline) = (false, Some(PipelineStatus::Success)));
        let approve = button(&rt, APPROVE_BUTTON);
        assert!(near(approve.fill, p.accent) && !approve.disabled, "{:?}", approve.fill);
        assert_eq!((approve.accessible_name.as_deref(), why(&rt)), (Some("Approve"), None));

        let quiet: [(fn(&mut MergeRequest), &str); 3] = [
            (|item| (item.draft, item.pipeline) = (true, Some(PipelineStatus::Success)), "Still a draft"),
            (|item| (item.draft, item.pipeline) = (false, Some(PipelineStatus::Failed)), "Its pipeline failed"),
            // Both: a draft is the reason that comes first.
            (|item| (item.draft, item.pipeline) = (true, Some(PipelineStatus::Failed)), "Still a draft"),
        ];
        for (shape, said) in quiet {
            let mut rt = window(false, shape);
            let approve = button(&rt, APPROVE_BUTTON);
            assert!(near(approve.fill, p.elevated), "{said}: neutral, as it is beside a filled Review: {:?}", approve.fill);
            assert!(!approve.disabled && approve.focusable, "{said}: and still there to press");
            assert_eq!((approve.accessible_name.as_deref(), why(&rt).as_deref()), (Some("Approve"), Some(said)));
            // Its tip names it, with its keys, and then says why.
            let at = rt.find(APPROVE_BUTTON).expect("on screen");
            rt.pointer_move(at.0, at.1);
            for _ in 0..60 {
                rt.frame(1.0 / 60.0);
            }
            let tip = rt.help_tooltip().map(|(words, _)| words.to_string()).expect("its tip");
            assert!(tip.starts_with("Approve") && tip.ends_with(said), "{tip}");
            // Pressed, it approves as it always did.
            let id = rt.state.store.selected_id.clone().unwrap();
            rt.update(|s, _| {
                s.store
                    .diff_refs
                    .insert(id.clone(), crate::data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "a".repeat(40) });
                s.store.answer = Some(Ok(()));
            });
            press(&mut rt, APPROVE_BUTTON);
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            assert_eq!(rt.state.store.item(&id).map(|item| item.my_state), Some(ReviewState::Approved), "{said}");
        }

        // With comments pending the bar is as it was, draft or not: Review is the filled one,
        // and Approve says it opens the review, not why it's quiet.
        let rt = window(true, |item| (item.draft, item.pipeline) = (true, Some(PipelineStatus::Failed)));
        let (review, approve) = (button(&rt, REVIEW_BUTTON), button(&rt, APPROVE_BUTTON));
        assert!(near(review.fill, p.accent) && near(approve.fill, p.elevated));
        assert_eq!(approve.accessible_name.as_deref(), Some("Approve…"));
        assert!(why(&rt).is_some_and(|said| said.starts_with("Opens your review")));

        // The rule itself: nothing else quiets it.
        let (accounts, ..) = crate::fixtures::load();
        let mut item = accounts.values().next().unwrap().open[0].clone();
        for pipeline in [None, Some(PipelineStatus::Success), Some(PipelineStatus::Running), Some(PipelineStatus::Pending), Some(PipelineStatus::Canceled)] {
            (item.draft, item.pipeline) = (false, pipeline);
            assert_eq!(approve_is_quiet(&item), None, "{pipeline:?}");
        }
    }

    #[test]
    fn approve_shows_on_others_open_requests() {
        let (accounts, ..) = crate::fixtures::load();
        let account = accounts.values().next().unwrap();
        let open = account.open.iter().find(|m| m.is_open()).unwrap();
        let merged = account.done.iter().find(|m| !m.is_open()).unwrap();
        assert!(approves(open, false));
        assert!(!approves(open, true), "nobody approves their own");
        assert!(!approves(merged, false));
    }
}
