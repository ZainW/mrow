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
use std::ops::Range;
use std::rc::Rc;

use rune::text::Span;
use rune::{El, GrowthSpec, PointerButton, PointerEvent, PointerPress, PopupAnchor, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, icon, rich, row, text};
use rune_kit::diff::Expand;
use rune_kit::headless::{TabItem, Tabs};
use rune_kit::{Callout, Kit, Placement, SegmentedControl, Skeleton, Spinner};

use crate::app::{App, DraftKey, FoldKey};
use crate::data::diff::{DiffMode, LineKind};
use crate::data::file_category::{Filtered, Hide};
use crate::data::file_tree::FileTree;
use crate::data::models::{CommitSet, Discussion, FileDiff, MergeRequest, Note, PipelineStatus, ReviewState, Verdict};
use crate::data::prefs;
use crate::data::store::{Loadable, Viewed, relative};
use crate::ui::components::{
    Chrome, ChromeButton, action_button, action_button_waiting, action_icon_button, action_icon_button_waiting, avatar, chip, comment_count, filled_mark, keys,
    long_date, month_day, pipeline_dot, progress_bar, reach, reach_within, rule, state_icon, writing_area,
};
use crate::ui::icons as I;
use crate::ui::markdown::{self, Doc};
use crate::ui::overlay::{Arrival, Panel};
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{CHROME_HEIGHT, MEDIUM, Pal, READING_WIDTH, SEMIBOLD, mono, serif, ui};
use crate::ui::tips::{Tip, Tipped};
use crate::ui::{Look, actions, look};

mod commits;
mod copying;
pub(crate) mod destination;
pub(crate) mod diff_view;
mod exports;
pub mod files;
mod filter;
pub(crate) mod find;
pub(crate) mod guide;
pub(crate) mod history;
pub(crate) mod hunks;
pub(crate) mod image_diff;
pub(crate) mod line_rows;
mod moved;
mod order;
pub(crate) mod outbox;
pub(crate) mod ranges;
pub(crate) mod since;
mod threads;
pub(crate) mod unplaced;
mod walk;

use diff_view::{Entries, Entry};
use order::{Order, Rank};

pub const LARGE_FILE: usize = 400;
const PAGE_WIDTH: f32 = 1100.0;
const CHANGES_INSET: f32 = 18.0;
const CHANGES_TOP: f32 = 16.0;
const PAGE_TOP: f32 = 34.0;
/// Room the floating find bar takes above the page, so it never covers the diff toolbar.
const FIND_BAR_ROOM: f32 = 20.0;
const LINE_ROOM: f32 = 96.0;
const BAR_ROOM: f32 = 760.0;
const TIGHT_ROOM: f32 = 520.0;
const SLIVER_ROOM: f32 = 400.0;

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

    fn list_key(self) -> &'static str {
        match self {
            Tab::Overview => "overview-rows",
            Tab::Changes => "changes-rows",
            Tab::Conversation => "conversation-rows",
        }
    }
}

pub fn scroll_key(id: &str, tab: Tab) -> String {
    format!("{}-{id}", tab.list_key())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Jump {
    Tab(Tab),
    /// A file by its place among those on show, which a comparison has fewer of.
    File(Option<usize>),
    /// A file by its place in All Changes, which it leaves a comparison for.
    Whole(usize),
    Commit(Option<usize>),
    Hunk(usize, usize),
    Gap(usize, usize),
    Line(String),
    Thread(String),
    Composer,
}

impl Jump {
    fn tab(&self) -> Tab {
        match self {
            Jump::Tab(tab) => *tab,
            Jump::File(_) | Jump::Whole(_) | Jump::Commit(_) | Jump::Hunk(..) | Jump::Gap(..) | Jump::Line(_) => Tab::Changes,
            Jump::Thread(_) | Jump::Composer => Tab::Conversation,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Spy {
    hunks: hunks::Cursor,
    top: Option<usize>,
    aimed: Option<usize>,
    file: Option<Picked<usize>>,
    commit: Option<usize>,
    commit_aimed: Option<usize>,
    /// The commit at the top of the main window and of the request's own, once each has drawn these files.
    pub(super) tops: [Option<usize>; 2],
    /// The reader's turn at a landing. Until the next, each window goes by its own of `tops`, not the shared `commit`.
    landed: Option<u64>,
    /// Once two windows show this request, keep deciding Commits v from the local screen until the spy resets.
    strict: bool,
    /// How many rows of the file at the top are over the view.
    row: usize,
    talk: usize,
    thread: [Option<Picked<String>>; 2],
}

impl Spy {
    /// A landing forgets where the reader was in Changes; Rune's next report fills it from the rows on screen.
    pub(super) fn forget_changes(&mut self, turn: u64) {
        self.landed = Some(turn);
        self.commit = None;
        self.commit_aimed = None;
        self.aimed = None;
        self.top = None;
        self.row = 0;
        self.file = None;
        self.hunks.clear();
    }

    /// Moves its marks from their files' places among `was` to those files' places among `now`.
    fn follow(&mut self, was: &[FileDiff], now: &[FileDiff]) {
        let to = |f: usize| {
            let id = was.get(f)?.id();
            now.iter().position(|file| file.id() == id)
        };
        self.top = self.top.and_then(to);
        self.aimed = self.aimed.and_then(to);
        self.file = self.file.take().and_then(|picked| Some(Picked { what: to(picked.what)?, ..picked }));
        self.hunks.follow(|(f, l)| Some((to(f).filter(|&to| now[to].digest == was[f].digest)?, l)));
    }
}

#[derive(Clone, Debug)]
struct Picked<T> {
    what: T,
    shown: bool,
}

impl<T> Picked<T> {
    fn new(what: T) -> Self {
        Picked { what, shown: false }
    }

    fn stays(&mut self, here: bool) -> bool {
        self.shown |= here;
        here || !self.shown
    }
}

fn slot(tab: Tab) -> usize {
    if tab == Tab::Changes { 0 } else { 1 }
}

/// The thread after (or before) the one the keys are on, else after the place at the `top` of the
/// view, else the first (or last).
fn thread_after<P: Ord + Copy>(order: &[(P, usize)], on: Option<(P, usize)>, top: Option<P>, forward: bool) -> Option<usize> {
    let found = match (on, top, forward) {
        (Some(at), _, true) => order.iter().find(|&&o| o > at),
        (Some(at), _, false) => order.iter().rev().find(|&&o| o < at),
        (None, Some(top), true) => order.iter().find(|&&(k, _)| k >= top),
        (None, Some(top), false) => order.iter().rev().find(|&&(k, _)| k < top),
        (None, None, true) => order.first(),
        (None, None, false) => order.last(),
    };
    found.map(|&(_, t)| t)
}

fn next_unviewed(viewed: &[bool], from: usize) -> Option<usize> {
    (from + 1..viewed.len()).chain(0..from.min(viewed.len())).find(|&f| !viewed[f])
}

fn talk_place(rows: &[Row], i: usize) -> usize {
    match rows.get(i) {
        Some(Row::Thread(t)) => *t,
        Some(Row::Composer) => usize::MAX,
        _ => 0,
    }
}

fn step_file(from: Option<usize>, by: i64, files: usize) -> Option<usize> {
    let at = from.map_or(0, |f| f.min(files.saturating_sub(1)) as i64 + 1);
    match (at + by).clamp(0, files as i64) {
        0 => None,
        i => Some(i as usize - 1),
    }
}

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

fn step_to(shown: Option<&[usize]>, files: usize, from: Option<usize>, by: i64) -> Option<usize> {
    match shown {
        Some(shown) => step_shown(shown, from, by),
        None => step_file(from, by, files),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Header,
    Description,
    Standing,
    Loading,
    Failed(String),
    Empty(&'static str),
    SinceHead,
    SinceNote,
    ListHead,
    ModeBar,
    CommitHead,
    CommitEntry(usize),
    Folder(usize),
    Entry(usize),
    AllHidden,
    NoMatch,
    ListEnd,
    Thread(usize),
    Composer,
    Pipeline,
}

impl Row {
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
            Row::Folder(d) => format!("folder:{d}"),
            Row::Entry(f) => format!("entry:{}", files[*f].id()),
            Row::AllHidden => "all-hidden".into(),
            Row::NoMatch => "files-none".into(),
            Row::ListEnd => "files-end".into(),
            Row::Thread(t) => format!("thread:{}", threads[*t].id),
            Row::Composer => "composer".into(),
            Row::Pipeline => "pipeline".into(),
        }
    }
}

#[derive(Clone)]
struct Page {
    room: Room,
    item: MergeRequest,
    files: Rc<Vec<FileDiff>>,
    tree: Rc<FileTree>,
    changes: bool,
    talk: bool,
    threads: Rc<Vec<Discussion>>,
    placed: Rc<Placed>,
    steps: Rc<guide::Steps>,
    ordered: bool,
    since: Option<Rc<crate::data::since::Since>>,
    fresh: bool,
    look: Rc<Look>,
    mine: bool,
    commits: Option<Rc<CommitSet>>,
    entries: Rc<Entries>,
    filter: Rc<Filtered>,
    kept: Option<Rc<Vec<bool>>>,
}

impl Page {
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
            entries: self.entries.clone(),
            kept: None,
        }
    }

    fn fold_key(&self, s: &App, f: usize) -> FoldKey {
        match &self.commits {
            Some(set) => commits::fold_key(&self.item, set, f),
            None => s.fold_key(&self.item.id, &self.files[f].id()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Room {
    Tight,
    Narrow,
    #[default]
    Wide,
}

pub fn room([_, _, w, _]: [f32; 4]) -> Room {
    if w < TIGHT_ROOM {
        Room::Tight
    } else if w < BAR_ROOM {
        Room::Narrow
    } else {
        Room::Wide
    }
}

fn sliver(s: &App) -> bool {
    s.card_width.get() < SLIVER_ROOM
}

pub fn more_in_overflow(s: &App, item: &MergeRequest) -> bool {
    sliver(s) && !s.store.is_mine(item) && crate::ui::menus::snoozes(s, item)
}

pub fn detail(s: &App, p: &Pal, _k: &Kit, item: &MergeRequest, room: Room) -> El {
    let look = look(p.dark);
    let store = &s.store;
    let diffs = store.diffs.get(&item.id);
    let talk = store.discussions.get(&item.id);
    let files: Rc<Vec<FileDiff>> = diffs.and_then(Loadable::value).cloned().unwrap_or_default();
    let threads: Rc<Vec<Discussion>> = talk.and_then(Loadable::value).cloned().unwrap_or_default();
    let commits = commits_of(s, item);
    let active = store.review_files(&item.id);
    let scoped = store.scoped(&item.id);
    let lists = page_rows(s, item);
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
        entries: lists.entries.clone(),
        filter: lists.overview_filter.clone(),
        kept: lists.kept.clone(),
    });
    let changes_page = match commits {
        Some(Loadable::Loaded(set)) => Rc::new(page.with_commits(set)),
        _ if scoped => Rc::new(Page {
            files: active.and_then(Loadable::value).unwrap().clone(),
            placed: lists.placed.clone(),
            filter: lists.filter.clone(),
            threads: Rc::default(),
            ..(*page).clone()
        }),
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
    let mut pages = col()
        .key("pages")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(tab_page(s, &page, Tab::Overview, (overview_keys, overview, None), open))
        .child(match diff_view::page(s, &changes_page, &lists, open) {
            Some(changes) => changes,
            None => tab_page(s, &changes_page, Tab::Changes, (lists.keys, lists.rows, Some(lists.version)), open),
        })
        .child(tab_page(s, &page, Tab::Conversation, (lists.talk_keys, lists.talk_rows, Some(lists.version)), open));
    if find::open_on(s, &item.id) {
        pages = pages.pt(FIND_BAR_ROOM);
    }
    if s.review_history.waits(&item.id, open) {
        let id = item.id.clone();
        pages = pages.on_any_press(move |s: &mut App, _: PointerButton, _: PointerEvent, tx: &mut Tx| {
            if tx.is_hovered("pages") {
                history::let_go(s, &id, open);
            }
        });
    }
    let mut review = col().key("review").w_full().h_full().min_h(0.0).child(bar(s, &page, open, room));
    if let Some(notice) = moved::notice(s, &page.look.p, &page) {
        review = review.child(notice);
    }
    if open == Tab::Changes
        && let Some(wait) = commits::waiting_strip(s, &page.look.p, &item.id)
    {
        review = review.child(wait);
    }
    review = review.children(unplaced::notices(s, &page.look.p, &page.item));
    if let Some(status) = filter_status {
        review = review.child(status);
    }
    let review = review.child(pages);
    match find::bar(s, &page, open, room) {
        Some(bar) => review.child(bar),
        None => review,
    }
}

type Rows = (Rc<Vec<String>>, Rc<Vec<Row>>, Option<u64>);

const PAGE_BOTTOM: f32 = 60.0;
/// The toolbar's two switches as the kit draws them, Files and Commits and the diff's three
/// views, rounded up; and between the toolbar's things in the Wide room.
const MODE_SWITCH: f32 = 157.0;
const DIFF_SWITCH: f32 = 205.0;
const TOOLBAR_GAP: f32 = 12.0;
const PROGRESS_BAR: f32 = 54.0;
const PROGRESS_GAP: f32 = 8.0;

fn viewed_status(s: &App, page: &Page, compact: bool) -> (usize, String) {
    let files = &page.files;
    let viewed = if s.store.scoped(&page.item.id) { s.store.scoped_marks.len() } else { s.store.viewed_count(files, &page.item) };
    (viewed, if compact { format!("{viewed}/{} viewed", files.len()) } else { format!("{viewed} of {} viewed", files.len()) })
}

fn status_font() -> rune::TextStyle {
    ui(12.0, MEDIUM).features("'tnum' 1")
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum OnToolbar {
    Whole,
    Tight,
    /// Tight, and the diff's layout is the menu a narrow card has.
    Menu,
}

/// How wide a button that opens a menu is, as `ChromeButton` draws one with a chevron.
fn menu_width(name: &str) -> f32 {
    rune::text::measure(name, &[], ui(13.0, MEDIUM).features("'tnum' 1"), None).0 + 37.0
}

fn chips_on_toolbar(s: &App, page: &Page) -> Option<OnToolbar> {
    if page.room != Room::Wide || !filter::shows_bar(page) {
        return None;
    }
    let room = (s.card_width.get() - 2.0 * CHANGES_INSET).min(PAGE_WIDTH) - 2.0 - 2.0 * 12.0;
    let measure = |words: &str, font: rune::TextStyle| rune::text::measure(words, &[], font, None).0;
    let mut held = MODE_SWITCH + TOOLBAR_GAP + measure(&viewed_status(s, page, false).1, status_font()) + TOOLBAR_GAP;
    if files::on() && !page.files.is_empty() && !list_hidden(page) {
        held += files::FIELD_WIDTH + TOOLBAR_GAP;
    }
    held += filter::chips_width(page) + TOOLBAR_GAP;
    let menu = |short| {
        let order = guide::order_menu_width(s, page, short).filter(|_| since::marks_files(page.since.as_deref()));
        let toggle = if short { CHROME_HEIGHT } else { measure(list_toggle_name(page), ui(13.0, MEDIUM)) + 2.0 * 10.0 };
        order.map_or(0.0, |menu| menu + 4.0) + toggle + 4.0
    };
    let layouts = DiffMode::ALL.iter().map(|mode| menu_width(mode.name())).fold(0.0, f32::max);
    if held + PROGRESS_GAP + PROGRESS_BAR + menu(false) + DIFF_SWITCH <= room {
        Some(OnToolbar::Whole)
    } else if held + menu(true) + DIFF_SWITCH <= room {
        Some(OnToolbar::Tight)
    } else if held + menu(true) + layouts <= room {
        Some(OnToolbar::Menu)
    } else {
        None
    }
}

fn tab_page(s: &App, page: &Rc<Page>, tab: Tab, (keys, rows, version): Rows, open: Tab) -> El {
    let id = page.item.id.clone();
    let count = rows.len();
    let built = (page.clone(), rows.clone());
    let finding = find::open_on(s, &id);
    let top = if tab == Tab::Changes { CHANGES_TOP } else { PAGE_TOP };
    let mut list = col().key(tab.list_key()).w_full().growth(GrowthSpec::default());
    if let Some(version) = version {
        list = list.virtual_rows_version(&(id.as_str(), version));
    }
    list = list.virtual_rows(
        count,
        22.0,
        move |_: &App, i| Cow::Owned(keys[i].clone()),
        move |s: &App, i| frame(tab, built.0.room, count, i, top, row_content(s, &built.0, tab, &built.1, i)),
    );
    let view = col().key(scroll_key(&id, tab)).w_full().min_h(0.0);
    if tab != open {
        return view.hidden(true).child(list).scroll(ScrollSpec { stick_bottom: false });
    }
    if tab == Tab::Conversation {
        let (seen, threads) = (id.clone(), page.threads.clone());
        list = list.on_visible_rows(move |s: &mut App, range: Range<usize>| {
            let spy = s.spies.entry(seen.clone()).or_default();
            spy.talk = talk_place(&rows, range.start);
            let on_screen = |id: &str| rows.get(range.clone()).into_iter().flatten().any(|row| matches!(row, Row::Thread(t) if threads[*t].id == id));
            let gone = spy.thread[slot(tab)].as_mut().is_some_and(|picked| {
                let here = on_screen(&picked.what);
                !picked.stays(here)
            });
            if gone {
                spy.thread[slot(tab)] = None;
            }
            gone
        });
    }
    let mut view = view.grow(1.0).role("tabpanel").label(tab.title()).child(list).scroll(ScrollSpec { stick_bottom: false });
    view = walk::watch(view, &id, tab);
    if finding {
        view = view.scroll_margin(find::ROOM);
    }
    view.on_scroll_offset(s.review_history.watch(&page.item.id, tab))
}

fn bar(s: &App, page: &Page, open: Tab, room: Room) -> El {
    let p = &page.look.p;
    let item = &page.item;
    let narrow = room < Room::Wide;
    let sliver = sliver(s);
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
        let pad = if sliver {
            4.0
        } else if narrow {
            6.0
        } else {
            10.0
        };
        let mut button = ChromeButton::new(format!("tab-{index}"), tab.title())
            .style(Chrome::Text)
            .on(tab == open)
            .selected(tab == open)
            .strong(true)
            .dot(fresh && !narrow)
            .pad(pad);
        if count > 0 {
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
        let button = button.build(p);
        let button = match actions::keys_for(actions::tab_command(tab)) {
            Some(keys) => Tip::new(tab.title()).keys(Some(keys)).for_pointer(button),
            None => button,
        };
        tabs = tabs.tab(TabItem::new(tab.title(), label).controls(scroll_key(&item.id, tab)).trigger(button));
    }
    let tabs = tabs.on_select_tx(move |s: &mut App, index: usize, _: &str, tx: &mut Tx| go(s, tx, Jump::Tab(Tab::ALL[index]))).build_tablist();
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
        let dot = page.fresh.then(|| el().key(TAB_FRESH).pin(None, Some(16.0), Some(1.0), None).size(5.0, 5.0).radius(2.5).fill(p.accent).inert());
        row().h(48.0).shrink().min_w(0.0).child(scroller).children(dot)
    } else {
        tabs
    };
    let r = row().key("bar").w_full().h(48.0).px(12.0).gap(8.0).center_y();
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

pub fn approves(item: &MergeRequest, mine: bool) -> bool {
    item.is_open() && !mine
}

fn reviews(item: &MergeRequest, mine: bool, pending: usize, summary: bool) -> bool {
    item.is_open() && (!mine || pending > 0 || summary)
}

fn summary_waits(s: &App, item: &MergeRequest) -> bool {
    s.review_panel.as_ref() == Some(&item.id) || !s.draft_text(&DraftKey::Summary(item.id.clone())).is_empty()
}

pub fn offers_review(s: &App, item: &MergeRequest) -> bool {
    reviews(item, s.store.is_mine(item), s.store.pending_count(item), summary_waits(s, item))
}

const TAB_SCROLL: &str = "tabs-scroll";
const TAB_FADE: f32 = 16.0;
const TAB_FRESH: &str = "tabs-fresh";
const TAB_DOT_ROOM: f32 = 3.0;

const APPROVE_BUTTON: &str = "approve";

const REVIEW_BUTTON: &str = "review-button";

fn review_button(s: &App, p: &Pal, item: &MergeRequest, room: Room, pending: usize) -> El {
    let open = s.review_panel.as_deref() == Some(item.id.as_str());
    let label = match pending {
        0 => "Review".to_string(),
        1 => "Review, 1 pending comment".to_string(),
        n => format!("Review, {n} pending comments"),
    };
    let count = |size: f32| crate::ui::components::count_pill(p, &pending.to_string(), size);
    let prominent = pending > 0 && !s.store.is_mine(item);
    let mut b = if room == Room::Wide {
        let b = action_button(p, REVIEW_BUTTON, Some(&I::BUBBLE_TEXT), "Review", prominent, true);
        if pending > 0 { b.child(if prominent { crate::ui::components::count_pill_on_accent(p, &pending.to_string(), 17.0) } else { count(17.0) }) } else { b }
    } else {
        let b = action_icon_button(p, REVIEW_BUTTON, &I::BUBBLE_TEXT, "Review", prominent, true);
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

pub fn reviewing(s: &App) -> Option<&MergeRequest> {
    let id = s.review_panel.as_ref()?;
    s.store.selected().filter(|m| &m.id == id && offers_review(s, m))
}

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
    let said = pending > 0 || !summary.text.trim().is_empty() || s.store.verdict_owed(item);
    let edit_key = key.clone();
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
        0 if mine => "Nothing pending. Your summary posts as a comment.".to_string(),
        0 => "Nothing pending yet. Your summary and verdict post on their own.".to_string(),
        1 => "1 pending comment posts with it.".to_string(),
        n => format!("{n} pending comments post with it."),
    };
    let mut verdicts = row().w_full().gap(8.0).center_y().justify_end();
    for verdict in Verdict::ALL.into_iter().filter(|v| !mine || *v == Verdict::Comment) {
        let enabled = outbox::allowed(verdict, idle, said, mine);
        let id = id.clone();
        if let Some(why) = s.store.approval_waits(item).filter(|_| verdict == Verdict::Approve && enabled) {
            verdicts = verdicts.child(action_button_waiting(p, outbox::verdict_key(verdict), None, verdict.title(), why));
            continue;
        }
        let button = action_button(p, outbox::verdict_key(verdict), None, verdict.title(), verdict == Verdict::Comment, enabled);
        let button = button.on_press(move |s: &mut App| s.submit_review(&id, verdict));
        verdicts = verdicts.child(button.tip(verdict.title(), outbox::keys_of(verdict)));
    }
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
    let hints = Verdict::ALL.into_iter().filter(|v| !mine || *v == Verdict::Comment).filter_map(|verdict| {
        let caps = crate::ui::tips::keycaps(k, &outbox::keys_of(verdict)?);
        Some(row().gap(5.0).center_y().child(caps).child(text(verdict.title()).font(ui(12.0, 400.0)).color(p.tertiary).single_line()))
    });
    body = body.child(row().key("review-keys").w_full().flex_wrap().gaps(14.0, 4.0).center_y().a11y_hidden().children(hints));
    if mine {
        body = body.child(text(format!("This {} is yours, so you can only comment on it.", item.kind().noun())).font(ui(12.0, 400.0)).color(p.tertiary).wrap());
    }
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

fn forge_button(p: &Pal, item: &MergeRequest) -> El {
    let title = format!("Open in {}", item.kind().name());
    ChromeButton::new("open-forge", title.clone()).icon(&I::ARROW_UP_RIGHT, 14.0).build(p).tip_for(title, "open").on_press(actions::open_in_browser)
}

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
    version: u64,
    entries: Rc<Entries>,
    filter: Rc<Filtered>,
    /// Over the files of All Changes, which the Overview goes by during a comparison too.
    overview_filter: Rc<Filtered>,
    kept: Option<Rc<Vec<bool>>>,
}

struct Inputs {
    item: String,
    seen: Option<f64>,
    diffs: Option<Loadable<Rc<Vec<FileDiff>>>>,
    full: Option<Loadable<Rc<Vec<FileDiff>>>>,
    talk: Option<Loadable<Rc<Vec<Discussion>>>>,
    head: Option<String>,
    reviewed_head: Option<Option<String>>,
    review_history: bool,
    file_count: i64,
    viewed_revision: u64,
    viewer: Option<String>,
    folders: Vec<(String, bool)>,
    commits: Option<Loadable<Rc<CommitSet>>>,
    folded_commits: Vec<bool>,
    quick: Option<Hide>,
    revealed: Vec<usize>,
    find: Option<files::Narrowing>,
    guided: Option<(Rc<guide::Steps>, u64, bool)>,
    scoped: bool,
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
            && self.folders == other.folders
            && self.commits.is_some() == other.commits.is_some()
            && same(&self.commits, &other.commits)
            && self.folded_commits == other.folded_commits
            && self.quick == other.quick
            && self.revealed == other.revealed
            && self.find == other.find
            && self.guided == other.guided
            && self.scoped == other.scoped
    }
}

thread_local! {
    static PAGE_ROWS: RefCell<Vec<(Inputs, PageRows)>> = const { RefCell::new(Vec::new()) };
    static VERSION: Cell<u64> = const { Cell::new(0) };
}

fn kept_page<T>(id: &str, read: impl FnOnce(&Inputs, &PageRows) -> Option<T>) -> Option<T> {
    PAGE_ROWS.with(|cache| {
        let cache = cache.borrow();
        let (inputs, page) = cache.iter().find(|(inputs, _)| inputs.item == id)?;
        read(inputs, page)
    })
}

#[cfg(test)]
fn kept_pages() -> usize {
    PAGE_ROWS.with(|cache| cache.borrow().len())
}

fn commits_of(s: &App, item: &MergeRequest) -> Option<Loadable<Rc<CommitSet>>> {
    commits::on().then(|| s.store.commits.get(&item.id).cloned().unwrap_or(Loadable::Loading))
}

fn changed_files<'a>(s: &'a App, id: &str) -> Option<&'a Rc<Vec<FileDiff>>> {
    if commits::on() { s.store.commits.get(id)?.value().map(|set| &set.files) } else { s.store.review_files(id)?.value() }
}

fn page_rows(s: &App, item: &MergeRequest) -> PageRows {
    let diffs = s.store.review_files(&item.id);
    let talk = s.store.discussions.get(&item.id);
    let head = s.store.diff_refs.get(&item.id).map(|r| r.head_sha.clone());
    let commits = commits_of(s, item);
    let set = commits.as_ref().and_then(Loadable::value);
    let files: &[FileDiff] = diffs.and_then(Loadable::value).map_or(&[], |f| f.as_slice());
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
        folders,
        folded_commits: set.map_or_else(Vec::new, |set| commits::folds(s, item, set)),
        commits: commits.clone(),
        quick,
        guided: (commits.is_none() && guide::guided(s, item))
            .then(|| (guide::steps(item), s.store.viewed_revision, diff.is_some_and(|files| guide::applies(s, item, files)))),
        scoped,
        revealed,
        find: files::narrowing(s, &item.id),
    };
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
    let mut entries = Entries::default();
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
            entries = Entries::files(&guided.unwrap_or_else(|| filter.shown()));
        }
        Some(Loadable::Failed(e)) => rows.push(Row::Failed(e.clone())),
        _ => rows.push(Row::Loading),
    }
    match &commits {
        Some(Loadable::Loaded(set)) => {
            rows.extend(commits::rows(set));
            entries = Entries::commits(set, &inputs.folded_commits);
        }
        Some(commits) => {
            rows.push(Row::ModeBar);
            rows.push(match commits {
                Loadable::Failed(e) => Row::Failed(e.clone()),
                _ => Row::Loading,
            });
        }
        None => {}
    }
    let keys = rows.iter().map(|r| r.key(files, threads)).collect();
    let talk_rows = conversation_rows(talk, threads.len());
    let talk_keys = talk_rows.iter().map(|r| r.key(files, threads)).collect();
    let fresh = inputs.seen.is_some() && threads.iter().any(|t| s.store.has_fresh(item, t));
    let version = VERSION.with(|v| {
        v.set(v.get() + 1);
        v.get()
    });
    let placed = Rc::new(placed);
    let (conversation, overview_filter) = if scoped {
        let full = inputs.full.as_ref().and_then(Loadable::value).cloned().unwrap_or_default();
        (Rc::new(Placed::new(threads, inputs.head.as_deref(), &full)), Rc::new(filter::current(s, item, &full)))
    } else {
        (placed.clone(), filter.clone())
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
        entries: Rc::new(entries),
        filter,
        overview_filter,
        kept,
    };
    let on_screen = crate::ui::windows::on_screen(s);
    PAGE_ROWS.with(|c| {
        let mut kept = c.borrow_mut();
        kept.retain(|(was, _)| was.item != inputs.item && on_screen.contains(&was.item.as_str()));
        kept.insert(0, (inputs, made.clone()));
    });
    made
}

fn missing_diff(item: &MergeRequest) -> String {
    let forge = item.kind().name();
    format!("{forge} didn’t send the changes for this file. Open it on {forge}.")
}

fn unshown(item: &MergeRequest, file: &FileDiff) -> Option<String> {
    if file.missing {
        Some(missing_diff(item))
    } else if file.too_large || (file.diff.is_empty() && file.collapsed) {
        Some(format!("This diff is too large to show here. Open it in {}.", item.kind().name()))
    } else if file.lines.is_empty() {
        Some(if file.renamed_file { "Renamed without changes." } else { "No changes to show (binary or mode change)." }.into())
    } else {
        None
    }
}

fn waits_for_click(file: &FileDiff) -> bool {
    file.lines.len() > LARGE_FILE || file.generated_file
}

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

pub fn go(s: &mut App, tx: &mut Tx, jump: Jump) {
    if !matches!(jump, Jump::Tab(_)) {
        history::remember(s);
    }
    go_untracked(s, tx, jump);
}

/// Leaves a comparison or the commits for All Changes.
fn to_all_changes(s: &mut App) {
    if commits::on() {
        prefs::update(|p| p.commits_mode = false);
    }
    s.store.scope = None;
}

fn go_untracked(s: &mut App, tx: &mut Tx, jump: Jump) {
    let Some(id) = s.store.selected_id.clone() else { return };
    s.detail_destination = None;
    tx.instant();
    s.detail_tabs.insert(id.clone(), jump.tab());
    if matches!(jump, Jump::Line(_) | Jump::Whole(_)) {
        to_all_changes(s);
    }
    if matches!(jump, Jump::File(Some(_))) && commits::on() {
        prefs::update(|p| p.commits_mode = false);
    }
    if !matches!(jump, Jump::Tab(_)) {
        history::let_go(s, &id, jump.tab());
    }
    if jump.tab() == Tab::Changes {
        // Before any mark is set: it moves those there are to the files now shown.
        diff_view::sync(s, tx, &id);
    }
    let files = s.store.review_files(&id).and_then(Loadable::value).cloned().unwrap_or_default();
    match jump {
        Jump::Tab(_) => {}
        Jump::File(f) => show_file(s, tx, &id, &files, f),
        Jump::Whole(f) => show_file(s, tx, &id, &files, Some(f)),
        Jump::Commit(c) => {
            let spy = s.spies.entry(id.clone()).or_default();
            spy.hunks.clear();
            spy.commit_aimed = c;
            match c {
                Some(c) => diff_view::to_entry(s, tx, &id, Entry::Section(c)),
                None => diff_view::to_top(s, tx, &id),
            }
        }
        Jump::Hunk(f, l) => hunks::land_hunk(s, tx, &id, f, l),
        Jump::Gap(f, gap) => diff_view::reveal_context(s, tx, &id, f, &[(gap, Expand::Up)]),
        Jump::Line(thread) => {
            let threads = s.store.discussions.get(&id).and_then(Loadable::value).cloned().unwrap_or_default();
            let head = s.store.diff_refs.get(&id).map(|r| r.head_sha.as_str());
            let Some((f, l)) = threads.iter().find(|t| t.id == thread).and_then(|t| line_of(t, head, &files)) else { return };
            threads::unfold(s, &id, &thread);
            show_line(s, tx, &id, &files, f, l);
        }
        Jump::Thread(thread) => land(tx, Tab::Conversation, format!("thread:{thread}"), 0.0),
        Jump::Composer => {
            tx.scroll_into_view_in(scroll_key(&id, Tab::Conversation), "composer");
            focus_draft(s, tx, &DraftKey::Comment(id));
        }
    }
}

fn show_file(s: &mut App, tx: &mut Tx, id: &str, files: &Rc<Vec<FileDiff>>, f: Option<usize>) {
    if let Some(f) = f {
        filter::reveal(s, id, files, f);
    }
    let spy = s.spies.entry(id.to_owned()).or_default();
    spy.hunks.clear();
    spy.aimed = f;
    spy.file = f.filter(|&f| f < files.len()).map(Picked::new);
    match f.and_then(|f| Some((f, files.get(f)?))) {
        Some((f, file)) => {
            s.collapsed.remove(&s.fold_key(id, &file.id()));
            diff_view::to_entry(s, tx, id, Entry::File(f));
        }
        None => diff_view::to_top(s, tx, id),
    }
}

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
    tx.instant();
    if commits::on() {
        prefs::update(|p| p.commits_mode = false);
    }
    s.detail_tabs.insert(id.to_owned(), Tab::Changes);
    history::let_go(s, id, Tab::Changes);
    diff_view::sync(s, tx, id);
    show_line(s, tx, id, files, f, l);
}

fn show_line(s: &mut App, tx: &mut Tx, id: &str, files: &Rc<Vec<FileDiff>>, f: usize, l: usize) {
    open_file(s, id, files, f);
    s.spies.entry(id.to_owned()).or_default().file = Some(Picked::new(f));
    hunks::aim_at_line(s, id, files, f, l);
    diff_view::to_line(s, tx, id, f, l);
}

fn open_file(s: &mut App, id: &str, files: &Rc<Vec<FileDiff>>, f: usize) {
    let set = s.store.commits.get(id).and_then(Loadable::value).filter(|_| commits::on()).cloned();
    let key = match set.zip(s.store.item(id).cloned()) {
        Some((set, item)) => {
            s.commits_open.insert(commits::key_for_file(&item, &set, f));
            commits::fold_key(&item, &set, f)
        }
        None => {
            filter::reveal(s, id, files, f);
            s.fold_key(id, &files[f].id())
        }
    };
    s.collapsed.remove(&key);
    if waits_for_click(&files[f]) {
        s.expanded_large.insert(key);
    }
}

fn land(tx: &mut Tx, tab: Tab, key: String, at: f32) {
    tx.scroll_into_view_in(tab.list_key(), key.clone());
    tx.scroll_key_to(format!("{}/{key}", tab.list_key()), at);
}

pub fn lists_commits() -> bool {
    commits::on()
}

pub fn load_commits(s: &mut App, item: &MergeRequest) {
    commits::load(s, item, false);
}

pub fn step_commit(s: &mut App, tx: &mut Tx, by: i64) -> bool {
    commits::step(s, tx, by)
}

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
    let from = s.spies.get(&id).and_then(|spy| hunks::aimed(s, &id).map(|(f, _)| f).or(spy.aimed).or(spy.top));
    if let (Some(files), Some(item)) = (&files, s.store.item(&id))
        && guide::applies(s, item, files)
    {
        let order = guide::order(s, item, files, &filter::current(s, item, files));
        let at = from.and_then(|f| order.iter().position(|&i| i == f));
        let target = step_file(at, by, order.len()).map(|i| order[i]);
        go(s, tx, Jump::File(target));
        return true;
    }
    let shown = files.as_ref().zip(s.store.item(&id)).and_then(|(files, item)| filter::shown(s, item, files));
    let to = step_to(shown.as_deref(), files.map_or(0, |f| f.len()), from, by);
    go(s, tx, Jump::File(to));
    true
}

pub fn step_thread(s: &mut App, tx: &mut Tx, forward: bool, open: bool) -> bool {
    let Some(id) = s.store.selected_id.clone() else { return false };
    let tab = if s.tab(&id) == Tab::Changes { Tab::Changes } else { Tab::Conversation };
    let threads = s.store.discussions.get(&id).and_then(Loadable::value).cloned().unwrap_or_default();
    let spy = s.spies.get(&id);
    let on = spy.and_then(|spy| spy.thread[slot(tab)].as_ref()).map(|picked| picked.what.as_str());
    let next = if tab == Tab::Changes {
        let (places, top) = line_places(s, &id, &threads);
        next_thread(&threads, &places, on, top, forward, open)
    } else {
        let places: Vec<_> = (0..threads.len()).map(|t| (t, t)).collect();
        next_thread(&threads, &places, on, Some(spy.map_or(0, |spy| spy.talk)), forward, open)
    };
    let t = match next {
        Ok(t) => t,
        Err(none) => {
            let kind = if open { "open threads" } else { "threads" };
            let line = match (none, tab) {
                (true, Tab::Changes) => format!("No {kind} on the changed lines"),
                (true, _) => format!("No {kind}"),
                (false, _) => format!("No {kind} further {}", if forward { "down" } else { "up" }),
            };
            tx.instant();
            s.store.show(&line);
            return true;
        }
    };
    let jump = pick(s, &id, tab, &threads[t].id);
    go(s, tx, jump);
    true
}

/// The thread to go to from the one the keys are `on`, or whether there's none at all.
fn next_thread<P: Ord + Copy>(
    threads: &[Discussion],
    places: &[(P, usize)],
    on: Option<&str>,
    top: Option<P>,
    forward: bool,
    open: bool,
) -> Result<usize, bool> {
    let on = on.and_then(|id| places.iter().find(|(_, t)| threads[*t].id == id)).copied();
    let order: Vec<_> = places.iter().filter(|(_, t)| !open || is_open(&threads[*t])).copied().collect();
    thread_after(&order, on, top, forward).ok_or(order.is_empty())
}

type LinePlace = (Rank, usize);

/// Where the threads on lines are in All Changes, in the order they're drawn there, and the place at
/// the top of the view while that's what it shows.
fn line_places(s: &App, id: &str, threads: &[Discussion]) -> (Vec<(LinePlace, usize)>, Option<LinePlace>) {
    let Some((item, files)) = s.store.item(id).zip(s.store.diffs.get(id).and_then(Loadable::value)) else { return Default::default() };
    let order = Order::of(&guide::in_order(s, item, files, &filter::current(s, item, files)));
    let head = s.store.diff_refs.get(id).map(|r| r.head_sha.as_str());
    let place = |(f, l): (usize, usize)| Some((order.rank(f)?, diff_view::row_in_file(s, id, files, f, l)));
    let placed = Placed::new(threads, head, files);
    let mut places: Vec<_> = placed.at.iter().enumerate().filter_map(|(t, at)| Some((place((*at)?)?, t))).collect();
    places.sort();
    let shown = !commits::on() && !s.store.scoped(id);
    let top = s.spies.get(id).filter(|_| shown).and_then(|spy| Some((order.rank(spy.top?)?, spy.row)));
    (places, top)
}

fn pick(s: &mut App, id: &str, tab: Tab, thread: &str) -> Jump {
    s.spies.entry(id.to_string()).or_default().thread[slot(tab)] = Some(Picked::new(thread.to_string()));
    if tab == Tab::Changes { Jump::Line(thread.to_string()) } else { Jump::Thread(thread.to_string()) }
}

pub fn pick_thread(s: &mut App, tab: Tab, thread: &str) -> Option<Jump> {
    let id = s.store.selected_id.clone()?;
    let threads = s.store.discussions.get(&id).and_then(Loadable::value).cloned().unwrap_or_default();
    let t = threads.iter().position(|t| t.id == thread)?;
    if tab == Tab::Changes {
        line_places(s, &id, &threads).0.iter().find(|(_, on)| *on == t)?;
    }
    Some(pick(s, &id, tab, thread))
}

fn picked_thread(s: &App, id: &str) -> Option<String> {
    let tab = s.tab(id);
    if tab == Tab::Overview {
        return None;
    }
    s.spies.get(id)?.thread[slot(tab)].as_ref().map(|p| p.what.clone())
}

pub fn fold_picked(s: &mut App, tx: &mut Tx) -> bool {
    threads::toggle_picked(s, tx)
}

pub fn fold_all(s: &mut App, tx: &mut Tx, open: bool) -> bool {
    threads::set_all(s, tx, open)
}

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
    if files::toggle_viewed(s, tx, &item, &files) {
        return true;
    }
    let spy = s.spies.get(&item.id).cloned().unwrap_or_default();
    let filter = filter::current(s, &item, &files);
    let shown = filter.shown();
    let hidden = filter.hidden_count();
    let every = match hidden {
        0 => "You’ve viewed every file.".to_string(),
        n => format!("You’ve viewed every file shown. {n} {} hidden by the quick filter.", if n == 1 { "file is" } else { "files are" }),
    };
    let on = hunks::aimed(s, &item.id)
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
    let guided = (now && guide::applies(s, &item, &files)).then(|| guide::plan(s, &item, &files, &filter).after(f));
    if !set_viewed(s, &item, &files[f], now) {
        return true;
    }
    if let Some(next_before_marking) = guided {
        if let Some(next) = next_before_marking {
            go(s, tx, Jump::File(Some(next)));
        } else {
            go(s, tx, Jump::Tab(Tab::Overview));
            s.store.show(&every);
        }
        return true;
    }
    let viewed: Vec<bool> = shown.iter().map(|&o| guide::viewed(s, &files[o], &item) == Viewed::Yes).collect();
    let next = if now { next_unviewed(&viewed, at).map(|i| shown[i]) } else { Some(f) };
    go(s, tx, Jump::File(Some(next.unwrap_or(f))));
    if next.is_none() {
        s.collapsed.insert(s.fold_key(&item.id, &files[f].id()));
        s.store.show(&every);
    }
    true
}

fn set_viewed(s: &mut App, item: &MergeRequest, file: &FileDiff, now: bool) -> bool {
    let key = s.fold_key(&item.id, &file.id());
    if s.store.scoped(&item.id) {
        s.store.viewed_revision += 1;
        if now {
            s.store.scoped_marks.insert(file.id());
        } else {
            s.store.scoped_marks.remove(&file.id());
        }
        if let Some(full) = s.store.diffs.get(&item.id).and_then(Loadable::value).cloned()
            && let Some(current) = full.iter().find(|f| f.id() == file.id())
            && current.digest == file.digest
        {
            s.store.set_viewed(now, current, item);
        }
    } else if !s.store.set_viewed(now, file, item) {
        return false;
    }
    if now {
        s.collapsed.insert(key);
    } else {
        s.collapsed.remove(&key);
    }
    true
}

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
    threads::unfold(s, &item.id, &thread.id);
    s.replying.insert(format!("{}|{}", item.id, thread.id));
    focus_draft(s, tx, &DraftKey::Reply(item.id.clone(), thread.id.clone()));
    true
}

pub fn write_comment(s: &mut App, tx: &mut Tx) -> bool {
    let open = s.store.selected_id.is_some();
    if open {
        go(s, tx, Jump::Composer);
    }
    open
}

pub fn show_all_files(s: &mut App, tx: &mut Tx) {
    filter::show_all(s, tx);
}

pub fn first_unviewed(s: &App, item: &MergeRequest) -> Option<usize> {
    let files = s.store.review_files(&item.id).and_then(Loadable::value)?;
    let filter = filter::current(s, item, files);
    if guide::applies(s, item, files) {
        return guide::plan(s, item, files, &filter).first();
    }
    files.iter().enumerate().position(|(f, file)| !filter.is_hidden(f) && guide::viewed(s, file, item) != Viewed::Yes)
}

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

fn frame(tab: Tab, room: Room, count: usize, i: usize, top: f32, content: El) -> El {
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
        Row::Folder(d) => folder_row(s, p, page, *d, files::seat(s, page, rows, i)),
        Row::Entry(f) => entry_row(s, p, page, *f, files::seat(s, page, rows, i)),
        Row::AllHidden => filter::all_hidden(p, page),
        Row::NoMatch => files::no_match(s, p, page),
        Row::ListEnd => {
            el().w_full().pb(14.0).child(el().w_full().h(6.0).fill(p.well).corners([0.0, 0.0, 10.0, 10.0]).border_sides([0.0, 1.0, 1.0, 1.0], p.line))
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

fn load_failed(p: &Pal, k: &Kit, item: &MergeRequest, tab: Tab, what: &str, message: &str) -> El {
    let it = item.clone();
    let again = action_button(p, "load-again", Some(&I::REFRESH), "Try Again", false, true).label(format!("Try loading the {what} again")).on_press(
        move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            match tab {
                Tab::Changes if commits::on() => commits::load(s, &it, true),
                _ => s.store.reload_details(&it),
            }
        },
    );
    Callout::danger().role("alert").description(format!("Couldn’t load the {what}: {message}")).action(again).build(k).max_w(READING_WIDTH)
}

fn heading(p: &Pal, title: &str) -> El {
    col()
        .w_full()
        .pt(44.0)
        .child(rule(p))
        .child(text(title.to_string()).font(serif(22.0, SEMIBOLD).lines(1.25)).color(p.text).pt(22.0).selectable(true).selection_color(p.selection()))
}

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

fn before_it_merges(s: &App, p: &Pal, item: &MergeRequest) -> El {
    col().w_full().gap(14.0).child(heading(p, "Before it merges")).child(crate::ui::mine::checklist(s, p, item))
}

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

fn how_it_ended_here(s: &App, p: &Pal, item: &MergeRequest) -> El {
    let ended = how_it_ended(p, item);
    match crate::ui::manage::reopen_button(s, p, item) {
        Some(reopen) => ended.child(row().child(reopen)),
        None => ended,
    }
}

pub fn jump_to_open_thread(s: &mut App, tx: &mut Tx) {
    destination::thread(s, tx, None);
}

fn resolved(thread: &Discussion) -> Option<bool> {
    let mut notes = thread.notes.iter().filter(|n| !n.system && !n.pending).peekable();
    (notes.peek()?.resolvable == Some(true)).then(|| notes.all(|n| n.resolved == Some(true)))
}

fn is_open(thread: &Discussion) -> bool {
    resolved(thread) == Some(false)
}

fn approval_button(s: &App, p: &Pal, item: &MergeRequest, room: Room) -> El {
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
        let title = if pending > 0 { "Approve…" } else { "Approve" };
        if let Some(why) = s.store.approval_waits(item).filter(|_| pending == 0) {
            let waiting = match room {
                Room::Tight => action_icon_button_waiting(p, APPROVE_BUTTON, &I::SEAL_CHECK, title, why),
                _ => action_button_waiting(p, APPROVE_BUTTON, Some(&I::CHECK), title, why),
            };
            return waiting.help_open(s.tip_held == Some(APPROVE_BUTTON));
        }
        let approve = match room {
            Room::Tight => action_icon_button(p, APPROVE_BUTTON, &I::SEAL_CHECK, title, prominent, idle),
            Room::Narrow if pending > 0 => action_button(p, APPROVE_BUTTON, None, title, prominent, idle),
            _ => action_button(p, APPROVE_BUTTON, Some(&I::CHECK), title, prominent, idle),
        };
        let approve = match (pending, quiet) {
            (0, Some(why)) => Tip::new("Approve").command("approve").row(why).on(approve.description(why)),
            (0, None) => approve.tip_if_keys("Approve", "approve"),
            (1, _) => approve.tip_for("Opens your review, to send your pending comment with the approval", "approve"),
            _ => approve.tip_for("Opens your review, to send your pending comments with the approval", "approve"),
        };
        approve.help_open(s.tip_held == Some(APPROVE_BUTTON)).on_press(actions::approve)
    }
}

pub(super) fn approve_is_quiet(item: &MergeRequest) -> Option<&'static str> {
    if item.draft {
        Some("Still a draft")
    } else if item.pipeline == Some(PipelineStatus::Failed) {
        Some("Its pipeline failed")
    } else {
        None
    }
}

fn viewed_mark(p: &Pal, state: Viewed, ink: rune::Color) -> El {
    match state {
        Viewed::Yes => filled_mark(&I::DISC, &I::SMALL_CHECK, p.green, ink, 12.0).help("Viewed"),
        Viewed::Changed => filled_mark(&I::DISC, &I::DOT, p.amber, ink, 12.0).help("Changed since you viewed it"),
        Viewed::No => icon(&I::PLAIN_CIRCLE, 12.0).color(p.tertiary).help("Not viewed yet"),
    }
}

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

fn list_hidden(page: &Page) -> bool {
    !page.entries.is_empty() && prefs::read(|p| p.files_hidden)
}

fn list_toggle_name(page: &Page) -> &'static str {
    match (list_hidden(page), page.commits.is_some()) {
        (false, false) => "Hide Files",
        (true, false) => "Show Files",
        (false, true) => "Hide Commits",
        (true, true) => "Show Commits",
    }
}

fn list_toggle(p: &Pal, page: &Page, short: bool) -> Option<El> {
    if page.entries.is_empty() {
        return None;
    }
    let button = ChromeButton::new("list-toggle", list_toggle_name(page));
    let button = if short { button.icon(&I::LIST, 14.0) } else { button.style(Chrome::Text) };
    let tip = match (list_hidden(page), page.commits.is_some()) {
        (false, false) => "Fold the files away to give the diff more room",
        (true, false) => "Show the files over the diff again",
        (false, true) => "Fold the commits away to give the diff more room",
        (true, true) => "Show the commits over the diff again",
    };
    let toggle = button.build(p).help(tip).focusable(true).press_on_return().on_press(|_: &mut App, tx: &mut Tx| {
        tx.instant();
        prefs::update(|p| p.files_hidden = !p.files_hidden);
    });
    Some(toggle)
}

fn list_head(s: &App, p: &Pal, page: &Page) -> El {
    let files = &page.files;
    let narrow = page.room != Room::Wide;
    let compact = narrow && (guide::offers(s, &page.item, files) || guide::local_tools(s, &page.item));
    let (viewed, status) = viewed_status(s, page, compact);
    let done = viewed == files.len() && viewed > 0;
    let inline = chips_on_toolbar(s, page);
    let tight = matches!(inline, Some(OnToolbar::Tight | OnToolbar::Menu));
    let order = since::marks_files(page.since.as_deref()).then(|| guide::order_menu(s, p, page, narrow || tight)).flatten();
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
        .children((!list_hidden(page)).then(|| files::field(s, p, &page.look.k, page)).flatten())
        .children(inline.and_then(|_| filter::chips(p, page)));
    let mode = if narrow || inline == Some(OnToolbar::Menu) { diff_menu(p) } else { diff_switch(&page.look.k) };
    let toggle = list_toggle(p, page, narrow || tight);
    let toolbar = toolbar.child(row().grow(1.0).gap(4.0).center_y().justify_end().children(order).children(toggle).child(mode));
    let mut head = list_edge(p, true).child(toolbar);
    if list_hidden(page) {
        return head;
    }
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

fn list_edge(p: &Pal, top: bool) -> El {
    let edge = col().w_full().px(1.0).fill(p.well);
    if top { edge.pt(6.0).corners([10.0, 10.0, 0.0, 0.0]).border_sides([1.0, 1.0, 0.0, 1.0], p.line) } else { edge.border_sides([0.0, 1.0, 0.0, 1.0], p.line) }
}

fn folder_key(id: &str, path: &str) -> String {
    format!("{id}|{path}")
}

fn folder_open(s: &App, item: &MergeRequest, tree: &FileTree, d: usize) -> bool {
    let path = &tree.folders[d].path;
    files::narrowed_open(s, &item.id, path).unwrap_or_else(|| s.folders.get(&folder_key(&item.id, path)).copied().unwrap_or_else(|| tree.opens(d)))
}

const LIST_INDENT: f32 = 22.0;

fn folder_row(s: &App, p: &Pal, page: &Page, d: usize, seat: files::Seat) -> El {
    let item = &page.item;
    let folder = &page.tree.folders[d];
    let (id, path) = (item.id.clone(), folder.path.clone());
    let open = folder_open(s, item, &page.tree, d);
    let listed = files::folder(page, d);
    let states: Vec<Viewed> = listed.files.iter().map(|&f| guide::viewed(s, &page.files[f], item)).collect();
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
    let label = if label_at > 0 { label.truncate_middle() } else { label.truncate_head() }.grow(1.0).shrink().min_w(0.0);
    let whole = if file.renamed_file && file.old_path != file.new_path { format!("{} → {path}", file.old_path) } else { path.to_string() };
    let label = path_tip(label, &whole, label_at == 0 && whole == path);
    let (id, at) = (page.item.id.clone(), path.to_string());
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
    let spoken = if file.missing { format!("{spoken}, {}", missing_diff(&page.item)) } else { spoken };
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
    let quiet = state == Viewed::Yes && revisit.is_none();
    let mut notes = rune::row().gap(6.0).center_y().opacity(if quiet { 0.6 } else { 1.0 });
    let said = [exports::mark(p, file, exported), revisit, hint.map(|hint| entry_note(p, hint))];
    for (at, note) in said.into_iter().flatten().enumerate() {
        if at > 0 {
            notes = notes.child(text("·").font(ui(11.5, 400.0)).color(p.tertiary).single_line().a11y_hidden());
        }
        notes = notes.child(note);
    }
    let numbers = if file.missing { missing_label(p, page) } else { count_columns(p, file.added, file.removed) };
    let row = row.child(notes).child(numbers.opacity(if state == Viewed::Yes { 0.6 } else { 1.0 })).child(viewed_mark(p, state, p.well)).on_press(
        move |s: &mut App, tx: &mut Tx| {
            files::pressed(s, &id, &at);
            go(s, tx, Jump::File(Some(f)));
        },
    );
    list_edge(p, false).child(files::item(row, p, seat, depth, None))
}

fn entry_note(p: &Pal, says: String) -> El {
    text(says).font(ui(11.5, 400.0).features("'tnum' 1")).color(p.secondary).single_line()
}

fn path_tip(name: El, whole: &str, says: bool) -> El {
    if says { name.help_when_truncated(whole) } else { name.help(whole) }
}

fn file_path(p: &Pal, path: &str) -> El {
    let basename = path.rfind('/').map_or(0, |slash| slash + 1);
    let name = Span::new(basename, path.len()).color(p.text).weight(MEDIUM);
    path_tip(rich(path.to_string(), vec![name]).font(mono(12.0, 400.0)).color(p.secondary).single_line().truncate_head().shrink().min_w(0.0), path, true)
}

fn missing_label(p: &Pal, page: &Page) -> El {
    text("Missing diff").font(ui(12.0, 400.0)).color(p.secondary).single_line().help(missing_diff(&page.item))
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
    name = name.child(if file.missing { missing_label(p, page) } else { counts(p, file.added, file.removed) });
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
                            go(s, tx, Jump::Whole(index));
                        }
                    },
                );
            },
        );
    if s.spies.get(&item.id).and_then(|spy| spy.file.as_ref()).is_some_and(|picked| picked.what == f) {
        box_ = box_.fill(p.selected);
    }
    box_
}

fn viewed_toggle(p: &Pal, page: &Page, f: usize, state: Viewed) -> El {
    let item = page.item.clone();
    let file = page.files[f].clone();
    let on = state == Viewed::Yes;
    let mark = viewed_check(p, on);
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

pub(super) fn viewed_check(p: &Pal, on: bool) -> El {
    if on { filled_mark(&I::ROUNDED_FILL, &I::SMALL_CHECK, p.green, p.paper, 13.0) } else { icon(&I::SQUARE, 13.0).color(p.tertiary) }
}

pub(super) fn viewed_ground(p: &Pal, checkbox: El, on: bool) -> El {
    if on { checkbox.fill(p.hover) } else { checkbox.hover(p.hover) }
}

fn down_the_page(tip: Tip, control: El) -> El {
    tip.for_pointer(control)
}

fn show_diff(p: &Pal, page: &Page, s: &App, f: usize) -> El {
    let message = format!("{} lines. Show the diff", page.files[f].lines.len());
    let key = page.fold_key(s, f);
    let face = el()
        .key("show-diff")
        .role("button")
        .label(message.clone())
        .w_full()
        .py(14.0)
        .center()
        .fill(p.paper)
        .hover(p.hover)
        .child(text(message).font(ui(12.0, 400.0)).color(p.accent));
    reach_within(p, face).on_press(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        s.expanded_large.insert(key.clone());
    })
}

#[derive(Default)]
struct Placed {
    at: Vec<Option<(usize, usize)>>,
    by_file: Vec<Vec<usize>>,
    on_hidden: usize,
}

impl Placed {
    fn new(threads: &[Discussion], head: Option<&str>, files: &[FileDiff]) -> Placed {
        let mut placed = Placed { by_file: vec![Vec::new(); files.len()], ..Placed::default() };
        placed.at = threads.iter().map(|thread| line_of(thread, head, files)).collect();
        for (index, at) in placed.at.iter().enumerate() {
            if let Some((f, _)) = *at {
                placed.by_file[f].push(index);
            }
        }
        placed
    }

    fn on_hidden(&self) -> usize {
        self.on_hidden
    }
}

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

#[derive(Clone, Copy, PartialEq)]
enum Head {
    Bare,
    Place,
    Link,
}

fn thread_card(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, thread: &Discussion, shows: Head, here: bool) -> El {
    let notes: Vec<&Note> = thread.notes.iter().filter(|n| !n.system).collect();
    let resolved = resolved(thread) == Some(true);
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

fn here_line(p: &Pal) -> rune::Color {
    p.accent.alpha(0.55)
}

fn is_here(s: &App, item: &MergeRequest, tab: Tab, thread: &Discussion) -> bool {
    s.spies.get(&item.id).and_then(|spy| spy.thread[slot(tab)].as_ref()).is_some_and(|p| p.what == thread.id)
}

fn takes_replies(thread: &Discussion) -> bool {
    let notes: Vec<&Note> = thread.notes.iter().filter(|n| !n.system).collect();
    !thread.unnamed() && notes.iter().any(|n| !n.pending) && (!thread.individual_note || notes.first().and_then(|n| n.position.as_ref()).is_some())
}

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
    let face = if here { face.tip_if_keys(name, "resolve-thread") } else { face };
    reach_within(p, face).on_press(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        threads::stay(s, &it, &th);
        s.store.set_resolved(&it, &th, !resolved);
    })
}

pub fn cannot_resolve(s: &App) -> Option<&'static str> {
    resolving(s).err()
}

pub fn picked_is_resolved(s: &App) -> Option<bool> {
    resolving(s).ok().map(|(_, _, done)| done)
}

const PICK_TO_RESOLVE: &str = "Press N to pick a thread to resolve.";

fn resolving(s: &App) -> Result<(MergeRequest, Discussion, bool), &'static str> {
    let item = s.store.selected().ok_or(PICK_TO_RESOLVE)?;
    let picked = picked_thread(s, &item.id).ok_or(PICK_TO_RESOLVE)?;
    let threads = s.store.discussions.get(&item.id).and_then(Loadable::value).ok_or(PICK_TO_RESOLVE)?;
    let thread = threads.iter().find(|t| t.id == picked).ok_or(PICK_TO_RESOLVE)?;
    match resolved(thread).filter(|_| takes_replies(thread)) {
        Some(done) if item.is_open() => Ok((item.clone(), thread.clone(), done)),
        Some(_) => Err("Threads on a request that isn’t open stay as they are."),
        None => Err("This thread can’t be resolved."),
    }
}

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
                tx.instant();
                s.confirm_delete = Some((id.clone(), th.clone(), n));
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

pub fn cancel_delete(s: &mut App, tx: &mut Tx) {
    tx.instant();
    let Some((id, _, note)) = s.confirm_delete.take() else { return };
    if tx.focus_within(&confirm_delete_key(note)) {
        tx.focus_when_shown_in(threads_in(s, &id), format!("delete-{note}"), true);
    }
}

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

fn pending_mark(p: &Pal) -> El {
    let fill = if p.dark { p.accent_soft } else { p.accent_soft.alpha(p.accent_soft.a * 2.0 / 3.0) };
    el().h(18.0)
        .px(6.0)
        .radius(5.0)
        .center()
        .fill(fill)
        .help("Only you can see this until you submit your review")
        .child(text("Pending").font(ui(11.0, SEMIBOLD)).color(p.accent).single_line())
}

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
    tx.focus_when_shown_in(threads_in(s, key.item()), composer_key(key), false);
}

fn threads_in(s: &App, id: &str) -> &'static str {
    match s.tab(id) {
        Tab::Changes => diff_view::CARD,
        tab => tab.list_key(),
    }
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
                if matches!(key_key, DraftKey::Comment(_)) {
                    // Keep the draft where it is and let the field give up the keyboard.
                    false
                } else {
                    cancel(s, &key_key);
                    true
                }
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

struct TextEditHolder(rune::TextEdit);

impl TextEditHolder {
    fn empty() -> TextEditHolder {
        TextEditHolder(rune::TextEdit::new(""))
    }
}

pub fn comment_on_line(s: &mut App, tx: &mut Tx, key: DraftKey) {
    focus_draft(s, tx, &key);
    s.line_range.written = None;
    s.line_comment = Some(key);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(size: (f32, f32), scene: impl FnOnce(&mut App)) -> rune::Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime(size, rune::Env::new(true, 1.0));
        scene(&mut rt.state);
        rt.invalidate();
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn changes(files: Vec<FileDiff>, prepare: impl FnOnce(&mut App, &MergeRequest)) -> rune::Runtime<App> {
        window((1240.0, 820.0), |app| {
            crate::fixture(app);
            let item = app.store.selected().cloned().expect("a review");
            app.store.diffs.insert(item.id.clone(), Loadable::Loaded(Rc::new(files)));
            app.detail_tabs.insert(item.id.clone(), Tab::Changes);
            prepare(app, &item);
        })
    }

    #[test]
    fn a_wider_card_never_has_the_taller_toolbar() {
        let _serial = crate::test_support::serial();
        let head = |scene: fn(&mut App), width: f32| {
            let rt = window((width, 820.0), scene);
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some("files")).expect("the list's toolbar").rect[3]
        };
        for scene in [crate::scene_changes_stacked as fn(&mut App), crate::scene_changes_filtered, crate::scene_changes] {
            let heights: Vec<f32> = (0..=14).map(|step| head(scene, 1060.0 + 30.0 * step as f32)).collect();
            assert!(heights.windows(2).all(|pair| pair[1] <= pair[0]), "{heights:?}");
            assert!(heights[0] - heights[14] > 30.0, "the chips' row is what a wide card saves: {heights:?}");
        }
        assert!(head(crate::scene_changes_stacked, 760.0) - head(crate::scene_changes_stacked, 1240.0) > 30.0, "a narrow card keeps the row");
    }

    fn diff_scroll(rt: &rune::Runtime<App>) -> f64 {
        rt.scroll_offset_f64(&diff_view::scroll_key(rt.state.store.selected_id.as_deref().unwrap())).unwrap().1
    }

    #[test]
    fn a_long_diff_scrolls_by_what_the_wheel_asked_with_no_row_correcting_it() {
        let _serial = crate::test_support::serial();
        let mut rt = window((1240.0, 820.0), crate::scene_big_diff);
        let top_of = |rt: &rune::Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect[1]);
        let mut at = diff_scroll(&rt);
        for step in 0..60 {
            let anchor = rt
                .elements()
                .into_iter()
                .filter(|e| e.path.rsplit_once("/rows/").is_some_and(|(_, row)| !row.contains('/')) && e.rect[1] > 560.0 && e.rect[1] < 780.0)
                .find_map(|e| e.key.clone().map(|key| (key, e.rect[1])));
            rt.wheel_event(rune::WheelEvent::new(0.0, -380.0).at(800.0, 560.0).precise(true));
            rt.frame(1.0 / 60.0);
            rt.frame(1.0 / 60.0);
            let now = diff_scroll(&rt);
            assert!((now - at - 380.0).abs() < 0.5, "step {step}: the diff moved {} for a wheel of 380", now - at);
            if let Some((key, was)) = anchor
                && let Some(is) = top_of(&rt, &key)
            {
                assert!((was - is - 380.0).abs() < 0.5, "step {step}: {key} moved {} for a wheel of 380", was - is);
            }
            at = now;
        }
        assert!(at > 20_000.0, "well into the diff");
    }

    fn copy_all(rt: &mut rune::Runtime<App>, start: &str) -> String {
        let mut found = None;
        for _ in 0..200 {
            found = rt
                .elements()
                .into_iter()
                .find(|e| e.rect[1] > 200.0 && e.rect[1] < 700.0 && e.text.as_deref().is_some_and(|t| t.replace('\u{200b}', "").starts_with(start)));
            if found.is_some() {
                break;
            }
            rt.wheel(800.0, 560.0, -300.0);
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

    #[test]
    fn wheel_notches_accumulate_but_precise_input_and_reduced_motion_move_directly() {
        let _serial = crate::test_support::serial();
        let mut rt = window((1240.0, 820.0), crate::scene_big_diff);
        let offset = diff_scroll;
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
    fn a_comment_under_a_line_copies_its_own_words() {
        let _serial = crate::test_support::serial();
        let (_, mut diffs, _) = crate::fixtures::load();
        let mut rt = changes(Vec::new(), |app, item| {
            let files = diffs.remove(&item.id).expect("the review's diff");
            app.store.diffs.insert(item.id.clone(), Loadable::Loaded(Rc::new(files)));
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
        });
        rt.update(|s, tx| {
            let id = s.store.selected_id.clone().unwrap();
            diff_view::reveal_context(s, tx, &id, 0, &[(0, Expand::All)]);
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

    fn quick_files() -> Vec<FileDiff> {
        crate::fixtures::filter_files(&["src/export.rs", "src/export.test.ts", "web/Button.stories.tsx", "pnpm-lock.yaml"])
    }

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
    fn c_scrolls_the_comment_box_fully_into_view_and_keeps_the_caret() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_changes(s));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt.key(rune::KeyEvent::from(rune::Key::Text("c".into())));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let field = rt.elements().into_iter().find(|e| e.focused && !e.exiting).expect("the caret is in a field");
        assert_eq!(field.role, "textbox");
        assert!(field.path.contains("conversation-rows/composer"), "{}", field.path);
        let composer = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("composer")).expect("the composer row");
        let (top, bottom) = (composer.rect[1], composer.rect[1] + composer.rect[3]);
        assert!(top >= 40.0 && bottom <= 820.0, "the composer is fully in the window: {:?}", composer.rect);
        let post = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.path.contains("conversation-rows/composer") && matches!(e.key.as_deref(), Some("post" | "hold")))
            .expect("its buttons");
        assert!(post.rect[1] + post.rect[3] <= 820.0, "the buttons are on screen: {:?}", post.rect);
    }

    #[test]
    fn escape_leaves_the_comment_box_and_ctrl_enter_sends_like_its_button() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(crate::fixtures::exported_changes(), |app, item| {
            app.detail_tabs.insert(item.id.clone(), Tab::Conversation);
        });
        let id = rt.state.store.selected_id.clone().unwrap();
        let key = DraftKey::Comment(id.clone());
        let to = key.clone();
        rt.update(move |s, tx| focus_draft(s, tx, &to));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt.key(rune::KeyEvent::from(rune::Key::Text("hello".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.draft_text(&key), "hello");
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.elements().iter().all(|e| !(e.focused && e.role == "textbox")), "Escape drops the keyboard");
        assert_eq!(rt.state.draft_text(&key), "hello", "and keeps the draft");
        let to = key.clone();
        rt.update(move |s, tx| focus_draft(s, tx, &to));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt.update(|s, _| s.store.answer = Some(Ok(())));
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods { cmd: true, ..Default::default() } });
        rt.frame(1.0 / 60.0);
        let wait = |rt: &mut rune::Runtime<App>| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while rt.state.store.busy.is_some() && std::time::Instant::now() < until {
                rt.state.store.poll(0.0);
                std::thread::yield_now();
            }
            assert!(rt.state.settle_posts());
        };
        wait(&mut rt);
        assert_eq!(rt.state.draft_text(&key), "", "Ctrl+Enter sent it, as the button does");
        rt.update(|s, _| s.store.toast = None);
        let to = key.clone();
        rt.update(move |s, tx| focus_draft(s, tx, &to));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt.key(rune::KeyEvent::from(rune::Key::Text("offline".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.draft_text(&key), "offline");
        assert!(rt.elements().iter().any(|e| e.focused && e.role == "textbox"), "the caret is back in the box");
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods { cmd: true, ..Default::default() } });
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.draft_text(&key), "offline", "a refused send keeps the draft");
        assert_eq!(rt.state.store.toast.as_deref(), Some(crate::data::store::OFFLINE), "and says why");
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
        assert_eq!(rt.state.spies[id].file.as_ref().unwrap().what, 0);
        let files = rt.state.store.diffs[id].value().unwrap();
        let removed = rt.elements().into_iter().any(|e| e.text.as_deref().is_some_and(|t| t.replace('\u{200b}', "") == files[0].lines[1].text));
        assert!(removed, "the removed line is the destination");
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
            assert!(!s.collapsed.contains(&FoldKey::all_changes(&item.id, &full[1].id())));
            set_viewed(s, &item, &files[0], true);
            set_viewed(s, &item, &files[2], true);
            assert!(s.store.scoped(&item.id), "marking files viewed keeps the comparison open");
            assert_eq!(guide::checkpoint(&item), s.store.scope.as_ref().map(|range| range.from.clone()));
            assert_eq!(s.store.viewed(&full[1], &item), Viewed::No);
        });
    }

    #[test]
    fn v_on_a_comparisons_last_file_folds_it_there_and_not_in_all_changes() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(quick_files(), |app, _| {
            crate::scene_comparison(app);
            prefs::update(|p| p.reading_order = false);
        });
        rt.update(|s, tx| {
            let item = s.store.selected().unwrap().clone();
            for _ in 0..3 {
                toggle_viewed(s, tx);
            }
            let files = s.store.review_files(&item.id).unwrap().value().unwrap().clone();
            assert!(files.iter().all(|file| s.is_collapsed(&item, &file.id())), "every file is folded in the comparison");
            s.store.scope = None;
            assert!(!files.iter().any(|file| s.is_collapsed(&item, &file.id())), "and none in All Changes");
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
        assert_eq!(rt.state.tab(&id), Tab::Changes);
        let item = rt.state.store.selected().unwrap();
        assert_eq!(rt.state.store.viewed_count(&marked, item), 4);
        assert_eq!(first_unviewed(&rt.state, item), None);
        assert_eq!(rt.state.store.viewed(&marked[3], item), Viewed::No);
    }

    fn to_start(rt: &mut rune::Runtime<App>) {
        for _ in 0..20 {
            if rt.elements().iter().any(|e| e.key.as_deref() == Some("start-changes") && e.rect[1] < 740.0) {
                break;
            }
            rt.wheel(800.0, 500.0, -200.0);
            rt.frame(1.0 / 60.0);
        }
    }

    fn walkthrough(app: &mut App, item: &MergeRequest, steps: &[&str]) {
        let mut words = String::from("Streams one batch at a time.\n\n## Review guide\n");
        for step in steps {
            words += &format!("- `{step}` — look here\n");
        }
        let request = app.store.accounts.get_mut(&item.forge).unwrap().open.iter_mut().find(|m| m.id == item.id).unwrap();
        request.description = words;
    }

    fn reading(rt: &rune::Runtime<App>) -> Vec<String> {
        let s = &rt.state;
        let item = s.store.selected().unwrap();
        let files = s.store.review_files(&item.id).unwrap().value().unwrap();
        let filter = filter::current(s, item, files);
        let order = if guide::applies(s, item, files) { guide::order(s, item, files, &filter) } else { filter.shown() };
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
        assert!(!guide::offers(&rt.state, item, &Rc::new(marked)), "nothing to put first");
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
        assert_eq!(rt.state.spies[&id].top, Some(3), "the walkthrough's first file is at the top");
        for expect in [0, 1] {
            rt.update(|s, tx| assert!(step(s, tx, 1)));
            assert_eq!(at(&rt), Some(expect), "J goes down the reading order");
        }
        rt.update(|s, tx| assert!(step(s, tx, -1)));
        assert_eq!(at(&rt), Some(0), "and K back up it");
        rt.update(|s, tx| go(s, tx, Jump::File(Some(3))));
        settle(&mut rt);
        rt.update(|s, tx| assert!(toggle_viewed(s, tx)));
        settle(&mut rt);
        assert_eq!(at(&rt), Some(0));
        let item = rt.state.store.selected().unwrap().clone();
        assert_eq!(first_unviewed(&rt.state, &item), Some(0));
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

    fn check_refused_viewed(guided: bool) {
        let toast = "GitHub didn’t send this file’s changes, so it can’t be marked as viewed.";
        for another in [false, true] {
            let mut files = crate::fixtures::filter_files(&["src/export.rs", "src/last.rs"]);
            let target = 1;
            files[target].missing = true;
            files[target].diff.clear();
            files[target] = files[target].clone().prepared();
            let marked = files.clone();
            let mut rt = changes(files, move |app, item| {
                if !another {
                    app.store.set_viewed(true, &marked[0], item);
                }
                if guided {
                    walkthrough(app, item, &["src/last.rs", "src/export.rs"]);
                }
            });
            rt.update(|s, tx| go(s, tx, Jump::File(Some(target))));
            for _ in 0..6 {
                rt.frame(1.0 / 60.0);
            }
            let s = &rt.state;
            let item = s.store.selected().unwrap();
            let files = s.store.review_files(&item.id).unwrap().value().unwrap().clone();
            assert_eq!(guide::applies(s, item, &files), guided, "guided={guided}, another={another}");
            rt.update(|s, tx| assert!(toggle_viewed(s, tx)));
            for _ in 0..10 {
                rt.frame(1.0 / 60.0);
            }
            let s = &rt.state;
            let item = s.store.selected().unwrap();
            let files = s.store.review_files(&item.id).unwrap().value().unwrap().clone();
            let case = format!("guided={guided}, another={another}");
            assert_eq!(s.store.toast.as_deref(), Some(toast), "{case}");
            assert_eq!(guide::viewed(s, &files[target], item), Viewed::No, "{case}");
            assert_eq!(s.store.viewed_count(&files, item), if another { 0 } else { 1 }, "{case}");
            assert_eq!(s.tab(&item.id), Tab::Changes, "{case}");
            assert_eq!(s.spies[&item.id].file.as_ref().map(|p| p.what), Some(target), "{case}: no advance");
            assert!(!s.is_collapsed(item, &files[target].id()), "{case}: no fold");
            if another {
                assert_eq!(guide::viewed(s, &files[0], item), Viewed::No, "{case}: the other unviewed file is left");
            }
        }
    }

    #[test]
    fn refused_viewed_shortcut() {
        let _serial = crate::test_support::serial();
        check_refused_viewed(false);
    }

    #[test]
    fn refused_viewed_guided() {
        let _serial = crate::test_support::serial();
        check_refused_viewed(true);
    }

    #[test]
    fn a_missing_file_without_a_blob_sha_is_not_folded_when_marked() {
        let _serial = crate::test_support::serial();
        let mut files = quick_files();
        files[0].missing = true;
        files[0].diff.clear();
        files[0] = files[0].clone().prepared();
        let marked = files.clone();
        let mut rt = changes(files, |app, item| {
            app.store.diff_refs.insert(
                item.id.clone(),
                crate::data::models::DiffRefs { base_sha: "a07c3e".into(), start_sha: "a07c3e".into(), head_sha: "5e1f0a9c2b7d".into() },
            );
        });
        rt.update(|s, _| {
            let item = s.store.selected().unwrap().clone();
            set_viewed(s, &item, &marked[0], true);
            assert_eq!(guide::viewed(s, &marked[0], &item), Viewed::No);
            assert!(!s.is_collapsed(&item, &marked[0].id()));
        });
    }

    #[test]
    fn start_with_goes_to_the_first_file_not_viewed_among_those_shown() {
        let _serial = crate::test_support::serial();
        let files = quick_files();
        let marked = Rc::new(files.clone());
        let (mut hiding, mut all) = (None, None);
        let _rt = changes(files, |app, item| {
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
        assert_eq!(step_shown(&shown, Some(5), 1), Some(6), "from a hidden file, J goes to the first shown after it");
        assert_eq!(step_shown(&shown, Some(5), -1), Some(3), "K to the last shown before it, not the one before that");
        assert_eq!(step_shown(&shown, Some(1), -1), Some(0));
        assert_eq!(step_shown(&shown, Some(1), 1), Some(2));
        assert_eq!(step_shown(&shown, Some(9), 1), Some(6), "past the last shown, J stays at the end");
        assert_eq!(step_shown(&shown, Some(9), -1), Some(6));
        assert_eq!(step_shown(&[2, 3], Some(0), -1), None, "before the first shown, K goes to the top");
        assert_eq!(step_shown(&[2, 3], Some(0), 1), Some(2));
        assert_eq!(step_shown(&[], None, 1), None);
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
            let on_lines = |app: &App| line_places(app, &item.id, app.store.discussions[&item.id].value().unwrap()).0.len();
            prefs::set_ephemeral(Some(quick_prefs(&["tests"])));
            hidden_in_files = Some(on_lines(app));
            prefs::set_ephemeral(Some(quick_prefs(&[])));
            files_mode = Some(on_lines(app));
            prefs::set_ephemeral(Some(prefs::Prefs { commits_mode: true, ..quick_prefs(&["tests"]) }));
            in_commits = Some(on_lines(app));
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
        let order = [((0, 8), 1), ((0, 8), 3), ((1, 2), 0)];
        assert_eq!(thread_after(&order, Some(((0, 8), 1)), Some((0, 0)), true), Some(3), "the other thread on the same line comes next");
        assert_eq!(thread_after(&order, Some(((0, 8), 3)), Some((0, 0)), true), Some(0));
        assert_eq!(thread_after(&order, Some(((1, 2), 0)), Some((0, 0)), true), None, "N on the last thread stays there");
        assert_eq!(thread_after(&order, Some(((0, 8), 3)), Some((0, 0)), false), Some(1));
        assert_eq!(thread_after(&order, Some(((0, 8), 1)), Some((0, 0)), false), None, "P on the first thread stays there");
        assert_eq!(thread_after(&[], None, Some((0, 0)), true), None, "no threads, nowhere to go");
        let screen = [((0, 8), 1), ((1, 2), 0), ((2, 5), 2)];
        assert_eq!(thread_after(&screen, None, Some((0, 0)), true), Some(1), "from the top of the tab, the first thread");
        assert_eq!(thread_after(&screen, None, Some((1, 2)), true), Some(0), "a thread at the top of the screen is the next one");
        assert_eq!(thread_after(&screen, None, Some((1, 9)), true), Some(2), "the first under the screen's top");
        assert_eq!(thread_after(&screen, None, Some((1, 9)), false), Some(0), "the last above it");
        assert_eq!(thread_after(&screen, None, Some((0, 0)), false), None);
    }

    #[test]
    fn open_threads_step_on_from_a_thread_just_resolved() {
        let open = [((0, 3), 0), ((2, 1), 2)];
        assert_eq!(thread_after(&open, Some(((1, 4), 1)), Some((0, 0)), true), Some(2));
        assert_eq!(thread_after(&open, Some(((1, 4), 1)), Some((0, 0)), false), Some(0));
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
    fn a_pick_stays_until_its_row_has_shown_and_gone() {
        let mut picked = Picked::new("t1".to_string());
        assert!(picked.stays(false), "the jump hasn't landed yet");
        assert!(picked.stays(true));
        assert!(picked.stays(true));
        assert!(!picked.stays(false), "scrolled away from it");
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
        let talk_rows = [Row::Thread(0), Row::Thread(1), Row::Composer];
        assert_eq!(talk_place(&talk_rows, 1), 1);
        assert_eq!(talk_place(&talk_rows, 2), usize::MAX, "under the last thread, P goes back to it");
        assert_eq!(conversation_rows(talk.as_ref(), 0)[0], Row::Empty("No comments yet."));

        let placed = Placed::new(threads, None, &files);
        assert_eq!(placed.at.iter().flatten().count(), 3);
        assert_eq!(placed.by_file[0].len(), 2);
        let lines: std::collections::BTreeSet<usize> = placed.at.iter().flatten().filter(|(f, _)| *f == 0).map(|&(_, l)| l).collect();
        assert_eq!(lines.len(), 2, "each under its own line");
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

    #[test]
    fn every_viewed_mark_is_the_same_green() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        let p = Pal::new(true);
        let near = |a: rune::Color, b: rune::Color| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() + (a.a - b.a).abs() < 0.004;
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
            let elsewhere = all
                .iter()
                .filter(|e| e.role == "icon" && !e.path.starts_with(&ticked.path))
                .filter_map(|e| e.text_color)
                .filter(|ink| near(*ink, mark[0]))
                .count();
            assert!(elsewhere > 0, "the list marks it in the same green");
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
        let on_changes = caret(crate::scene_changes, Some((Tab::Changes, "t1")), "r");
        assert!(on_changes.contains("/diff/") && on_changes.contains("thread-t1"), "{on_changes}");
        let in_talk = caret(crate::scene_discussion, Some((Tab::Conversation, "t1")), "r");
        assert!(in_talk.contains("conversation-rows") && in_talk.contains("thread-t1"), "{in_talk}");
    }

    #[test]
    fn approve_is_not_the_filled_button_on_a_draft_or_under_a_failed_pipeline() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        let p = Pal::new(true);
        let near = |a: rune::Color, b: rune::Color| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() + (a.a - b.a).abs() < 0.004;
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

        let rt = window(false, |item| (item.draft, item.pipeline) = (false, Some(PipelineStatus::Success)));
        let approve = button(&rt, APPROVE_BUTTON);
        assert!(near(approve.fill, p.accent) && !approve.disabled, "{:?}", approve.fill);
        assert_eq!((approve.accessible_name.as_deref(), why(&rt)), (Some("Approve"), None));

        let quiet: [(fn(&mut MergeRequest), &str); 3] = [
            (|item| (item.draft, item.pipeline) = (true, Some(PipelineStatus::Success)), "Still a draft"),
            (|item| (item.draft, item.pipeline) = (false, Some(PipelineStatus::Failed)), "Its pipeline failed"),
            (|item| (item.draft, item.pipeline) = (true, Some(PipelineStatus::Failed)), "Still a draft"),
        ];
        for (shape, said) in quiet {
            let mut rt = window(false, shape);
            let approve = button(&rt, APPROVE_BUTTON);
            assert!(near(approve.fill, p.elevated), "{said}: neutral, as it is beside a filled Review: {:?}", approve.fill);
            assert!(!approve.disabled && approve.focusable, "{said}: and still there to press");
            assert_eq!((approve.accessible_name.as_deref(), why(&rt).as_deref()), (Some("Approve"), Some(said)));
            let at = rt.find(APPROVE_BUTTON).expect("on screen");
            rt.pointer_move(at.0, at.1);
            for _ in 0..60 {
                rt.frame(1.0 / 60.0);
            }
            let tip = rt.help_tooltip().map(|(words, _)| words.to_string()).expect("its tip");
            assert!(tip.starts_with("Approve") && tip.ends_with(said), "{tip}");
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

        let rt = window(true, |item| (item.draft, item.pipeline) = (true, Some(PipelineStatus::Failed)));
        let (review, approve) = (button(&rt, REVIEW_BUTTON), button(&rt, APPROVE_BUTTON));
        assert!(near(review.fill, p.accent) && near(approve.fill, p.elevated));
        assert_eq!(approve.accessible_name.as_deref(), Some("Approve…"));
        assert!(why(&rt).is_some_and(|said| said.starts_with("Opens your review")));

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

    #[test]
    fn a_line_comment_box_clears_only_on_success_keeps_failure_text_and_keeps_what_was_typed_since() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(crate::fixtures::exported_changes(), |_, _| {});
        let id = rt.state.store.selected_id.clone().unwrap();
        let files = rt.state.store.diffs[&id].value().unwrap().clone();
        let line = files[0].lines.iter().position(|l| l.kind == LineKind::Added).unwrap();
        let key = DraftKey::Line(id.clone(), files[0].id(), line);
        rt.update(|s, _| {
            s.store
                .diff_refs
                .insert(id.clone(), crate::data::models::DiffRefs { base_sha: "0".repeat(40), start_sha: "0".repeat(40), head_sha: "a".repeat(40) });
        });
        let wait = |rt: &mut rune::Runtime<App>| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while rt.state.store.busy.is_some() && std::time::Instant::now() < until {
                rt.state.store.poll(0.0);
                std::thread::yield_now();
            }
            assert!(rt.state.settle_posts());
        };
        rt.update(|s, _| {
            s.line_comment = Some(key.clone());
            s.draft_mut(&key).text = "Keep this on failure".into();
            s.store.answer = Some(Err("no".into()));
            s.post(key.clone());
        });
        wait(&mut rt);
        assert_eq!(rt.state.draft_text(&key), "Keep this on failure");
        assert_eq!(rt.state.line_comment.as_ref(), Some(&key));
        rt.update(|s, _| {
            s.store.answer = Some(Ok(()));
            s.post(key.clone());
        });
        wait(&mut rt);
        assert_eq!(rt.state.draft_text(&key), "");
        assert_eq!(rt.state.line_comment, None);
        rt.update(|s, _| {
            s.line_comment = Some(key.clone());
            s.draft_mut(&key).text = "Sent words".into();
            s.store.answer = Some(Ok(()));
            s.post(key.clone());
            s.draft_mut(&key).text = "Sent words\nnew words".into();
        });
        wait(&mut rt);
        assert_eq!(rt.state.draft_text(&key), "new words", "what was typed after sending stays");
        assert_eq!(rt.state.store.toast.as_deref(), Some(crate::app::TYPED_SINCE));
        rt.update(|s, _| {
            s.store.busy = Some("Posting comment…".into());
            s.draft_mut(&key).text = "A second comment".into();
            s.post(key.clone());
        });
        assert!(rt.state.posting.is_empty(), "a second comment waits for busy");
        assert_eq!(rt.state.draft_text(&key), "A second comment");
    }

    #[test]
    fn entering_commits_starts_reading_them_from_the_files_list() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(crate::fixtures::filter_files(&["a.rs"]), |app, _item| {
            app.store.bg.inert = true;
            app.store.offline = false;
            prefs::set_ephemeral(Some(prefs::Prefs { commits_mode: false, ..prefs::Prefs::default() }));
        });
        let id = rt.state.store.selected_id.clone().unwrap();
        assert!(!rt.state.store.commits.contains_key(&id), "Files mode has not asked for commits");
        press(&mut rt, "segment1");
        assert!(prefs::read(|p| p.commits_mode), "clicking Commits turns commits mode on");
        assert!(rt.state.store.commits_request(&id).is_some(), "and starts reading them");
        assert!(matches!(rt.state.store.commits.get(&id), Some(Loadable::Loading)), "the list shows them loading");
    }

    #[test]
    fn reentering_commits_retries_missing_once() {
        let _serial = crate::test_support::serial();
        let mut rt = changes(crate::fixtures::filter_files(&["a.rs"]), |app, item| {
            app.store.bg.inert = true;
            app.store.offline = false;
            prefs::set_ephemeral(Some(prefs::Prefs { commits_mode: false, ..prefs::Prefs::default() }));
            let mut commits = crate::fixtures::commits();
            commits[0].files[0].missing = true;
            app.store.commits.insert(item.id.clone(), Loadable::Loaded(Rc::new(CommitSet::new(commits))));
        });
        let id = rt.state.store.selected_id.clone().unwrap();
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some("segment1") && e.label.as_deref() == Some("Commits")).expect("the Commits segment");
        press(&mut rt, "segment1");
        assert!(prefs::read(|p| p.commits_mode), "clicking Commits turns commits mode on");
        let request = rt.state.store.commits_request(&id).expect("entering Commits retries the missing set");
        rt.update(|s, _| {
            s.store.bg.send(crate::data::store::Msg::Commits { id: id.clone(), request, read: crate::data::forge::CommitsRead::Failed("HTTP 502".into()) })
        });
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let again = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("load-again")).expect("Try Again is visible");
        assert_eq!(again.accessible_name.as_deref(), Some("Try loading the commits again"));
        assert!(says(&rt, "Try Again"));
        press(&mut rt, "load-again");
        let retried = rt.state.store.commits_request(&id).expect("Try Again asks again");
        assert!(retried > request, "Try Again starts a new request");
    }
}
