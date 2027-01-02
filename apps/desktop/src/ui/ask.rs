use std::path::{Path, PathBuf};

use rune::text::Span;
use rune::{Cursor, El, FileDialogOptions, GrowthSpec, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, icon, rich, row, text};
use rune_kit::{Callout, Collapsible, ControlSize, Kit, Link};

use crate::app::{App, DraftKey, ProposalState, ProposalTarget};
use crate::data::ask::agents::{AgentKind, Reach};
use crate::data::ask::citations;
use crate::data::ask::model::{AgentModel, MAKERS, aliases, featured};
use crate::data::ask::proposals::{self, Proposal, Segment};
use crate::data::ask::{Chat, Entry, EntryKind, Phase, Roster, wall};
use crate::data::models::MergeRequest;
use crate::ui::components::{ChromeButton, action_button, copy_button, keys, reach, rule, writing_area};
use crate::ui::detail::ReviewAction;
use crate::ui::icons as I;
use crate::ui::markdown::{self, Doc};
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{CARD_RADIUS, MEDIUM, Pal, SEMIBOLD, mono, serif, ui};
use crate::ui::tips::{self, Tip, Tipped};

pub const COMPOSER: &str = "ask-composer";
const COMPOSER_INPUT: &str = "ask-composer-input";
const ELAPSED: &str = "ask-elapsed";

const SUGGESTIONS: [(&str, &rune::Icon, &str); 4] = [
    ("Summarize", &I::LIST, "Summarize what this changes and why"),
    ("What could break?", &I::WARNING, "What could break, and where should I look first?"),
    ("Missing tests", &I::TESTS, "Are any tests missing for this change?"),
    ("Trickiest part", &I::PUZZLE, "Explain the trickiest part of the diff"),
];

const EDIT_SUGGESTIONS: [(&str, &rune::Icon, &str); 3] = [
    ("Address threads", &I::BUBBLE_TEXT, "Address the open review threads: make the changes, then run the relevant tests"),
    ("Run the tests", &I::TESTS, "Run the tests that cover this change and fix what fails"),
    ("Tidy up", &I::SEAL_CHECK, "Tidy this change: fix lint and formatting, then check it still builds"),
];

const SPARK: [&str; 10] = ["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"];
const SPARK_PERIOD: f32 = 1.2;
const SPARK_STEP: f64 = SPARK_PERIOD as f64 / SPARK.len() as f64;
const SPARK_FPS: f32 = (1.0 / SPARK_STEP) as f32;
static TURN: [(f32, f32); 5] = [(0.0, 1.0), (0.09999, 1.0), (0.1, 0.0), (0.99999, 0.0), (1.0, 1.0)];

thread_local! {
    static REDUCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn turn(i: usize) -> rune::Cycle {
    rune::Cycle { period: SPARK_PERIOD, phase: i as f32 / SPARK.len() as f32, stops: &TURN, still: if i == 4 { 1.0 } else { 0.0 }, fps: SPARK_FPS }
}

fn spark(p: &Pal, animating: bool, size: f32) -> El {
    let animating = animating && !REDUCED.with(std::cell::Cell::get);
    if !animating {
        return el().size(size + 2.0, size + 2.0).center().a11y_hidden().child(text("✻").font(ui(size, SEMIBOLD)).color(p.accent));
    }
    let mut box_el = el().size(size + 2.0, size + 2.0).a11y_hidden();
    for (i, glyph) in SPARK.iter().enumerate() {
        box_el = box_el
            .child(el().absolute(0.0, 0.0).size(size + 2.0, size + 2.0).center().child(text(*glyph).font(ui(size, SEMIBOLD)).color(p.accent)).cycle(turn(i)));
    }
    box_el
}

pub fn panel(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, reduced: bool) -> El {
    REDUCED.with(|r| r.set(reduced));
    let chat = s.ask.chat(&item.id);
    let empty = chat.is_none_or(Chat::is_empty);
    let mut c = col()
        .key("ask")
        .role("complementary")
        .label(format!("Ask {}", s.ask.agent_for(&item.id).name()))
        .w(s.ask_shown())
        .h_full()
        .radius(CARD_RADIUS)
        .fill(p.paper)
        .border(1.0, p.line)
        .clip_rounded(CARD_RADIUS)
        .child(header(s, p, item, empty))
        .child(rule(p));
    if empty {
        c = c
            .child(el().grow(1.0).min_h(12.0))
            .child(greeting(s, p, item))
            .child(el().w_full().px(12.0).child(composer(s, p, k, item, chat)))
            .child(if chat.is_some_and(|c| c.attachment.is_some() || !c.draft.text.is_empty()) { el() } else { chips(p, item, chat.is_some_and(Chat::edits)) })
            .child(el().grow(1.0).min_h(12.0));
    } else {
        let chat = chat.unwrap();
        c = c.child(transcript(s, p, item, chat)).child(el().w_full().px(12.0).pb(12.0).child(composer(s, p, k, item, Some(chat))));
    }
    row().key("ask-wrap").h_full().child(c)
}

fn header(s: &App, p: &Pal, item: &MergeRequest, empty: bool) -> El {
    let has_entries = s.ask.chat(&item.id).is_some_and(|c| !c.entries.is_empty());
    let mut r = row().key("ask-header").w_full().h(40.0).pl(14.0).pr(8.0).gap(6.0).center_y().child(agent_chip(s, p, item));
    if !empty {
        r = r.child(text(item.reference()).font(mono(12.0, 400.0)).color(p.tertiary).single_line().help(item.title.clone()));
    }
    let id = item.id.clone();
    r.child(el().grow(1.0))
        .child(
            ChromeButton::new("ask-new", "New Chat")
                .icon(&I::PENCIL_SQUARE, 13.0)
                .keys(crate::ui::actions::keys_for("new-chat"))
                .enabled(has_entries)
                .build(p)
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    s.ask.new_chat(&id);
                    focus_composer(tx);
                }),
        )
        .child(
            ChromeButton::new("ask-close", "Close")
                .icon(&I::CLOSE, 12.0)
                .keys(crate::ui::actions::keys_for("ask"))
                .build(p)
                .on_press(|s: &mut App| s.set_ask_visible(false)),
        )
}

fn agent_chip(s: &App, p: &Pal, item: &MergeRequest) -> El {
    let agent = s.ask.agent_for(&item.id);
    let started = s.ask.chat(&item.id).is_some_and(|c| !c.is_empty());
    let id = item.id.clone();
    let chip = row()
        .key("ask-agent")
        .role("button")
        .label(format!("Ask {}", agent.name()))
        .help(if started { "Choose the agent. Another agent starts a new chat." } else { "Choose the agent" })
        .h(28.0)
        .ml(-6.0)
        .px(6.0)
        .gap(6.0)
        .center_y()
        .radius(7.0)
        .hover(p.hover)
        .press_scale(0.97)
        .child(icon(&I::SPARK, 13.0).color(p.accent))
        .child(text(format!("Ask {}", agent.name())).font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
        .child(icon(&I::CHEVRON_DOWN, 8.0).color(p.tertiary))
        .on_press(move |s: &mut App, tx: &mut Tx| open_agent_menu(s, tx, &id));
    reach(p, chip)
}

pub fn open_agent_menu(s: &mut App, tx: &mut Tx, chat: &str) {
    let current = s.ask.agent_for(chat);
    let mut menu = PopupMenu::new();
    for kind in AgentKind::ALL {
        menu = menu.item(PopupItem::new(kind.raw(), format!("{} — {}", kind.name(), kind.blurb())).checked(kind == current));
    }
    let chat = chat.to_string();
    crate::ui::popup::menu(tx, menu, "ask-agent", move |s: &mut App, picked, tx: &mut Tx| {
        let Some(kind) = picked.as_deref().and_then(AgentKind::from_raw) else { return };
        s.ask.choose_agent(kind, Some(&chat));
        focus_composer(tx);
    });
}

pub fn focus_composer(tx: &mut Tx) {
    tx.focus_when_shown(COMPOSER_INPUT, false);
}

fn greeting(s: &App, p: &Pal, item: &MergeRequest) -> El {
    col()
        .key("ask-greeting")
        .w_full()
        .px(28.0)
        .pb(18.0)
        .gap(8.0)
        .items_center()
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(spark(p, false, 22.0))
                .child(text(format!("Ask about {}", item.reference())).font(serif(22.0, SEMIBOLD)).color(p.text).single_line()),
        )
        .child(
            text(if s.ask.chat(&item.id).is_some_and(Chat::edits) {
                format!(
                    "{} reads the description, the diff and the threads, and works in a checkout of {}: it can edit files and run commands there. It commits only when you say so, and leaves pushing to you. It isn’t signed in to {}, so the comments it drafts post only when you post them.",
                    s.ask.agent_for(&item.id).name(),
                    item.source_branch,
                    item.kind().name()
                )
            } else {
                let agent = s.ask.agent_for(&item.id);
                let only = if s.ask.chat(&item.id).is_some_and(Chat::agent_only_reads) {
                    format!(" {} only reads here; to edit and run commands, ask Claude, Cursor or pi.", agent.name())
                } else {
                    String::new()
                };
                format!(
                    "{} reads the description, the diff, the threads and your clone. It can’t edit files or run commands, and the comments it drafts post only when you post them.{only}",
                    agent.name()
                )
            })
            .font(ui(13.0, 400.0).lines(1.45))
            .color(p.secondary)
            .wrap()
            .align(rune::Align::Center),
        )
}

fn chips(p: &Pal, item: &MergeRequest, edits: bool) -> El {
    let mut r = row().key("ask-chips").w_full().px(16.0).pt(12.0).gap(6.0).flex_wrap().justify_center();
    let suggestions: &[(&str, &rune::Icon, &'static str)] = if edits { &EDIT_SUGGESTIONS } else { &SUGGESTIONS };
    for &(label, glyph, prompt) in suggestions {
        let id = item.id.clone();
        r = r.child(reach(
            p,
            row()
                .key(format!("suggest-{label}"))
                .role("button")
                .label(label)
                .help(prompt)
                .h(30.0)
                .px(11.0)
                .gap(6.0)
                .center_y()
                .radius(15.0)
                .fill(p.paper)
                .border(1.0, p.strong_line)
                .hover(p.hover)
                .hover_group()
                .press_scale(0.97)
                .child(icon(glyph, 11.0).color(p.tertiary).group_color(p.accent))
                .child(text(label).font(ui(12.0, 400.0)).color(p.secondary).single_line())
                .on_press(move |s: &mut App, tx: &mut Tx| send(s, tx, &id, prompt)),
        ));
    }
    r
}

pub(crate) fn send(s: &mut App, tx: &mut Tx, id: &str, question: &str) {
    if s.ask.chat(id).is_some_and(|c| c.phase != Phase::Idle) {
        s.ask.steer(id, question);
    } else {
        s.ask.ask(id, question);
    }
    tx.scroll_to_bottom(transcript_key(id));
}

#[derive(Clone, Copy, Hash)]
struct At {
    index: usize,
    id: u64,
}

impl At {
    fn entry(self, chat: &Chat) -> Option<&Entry> {
        chat.entries.get(self.index).filter(|e| e.id == self.id)
    }
}

#[derive(Hash)]
enum Row {
    Question(At, Option<At>),
    Activity(At, At),
    Answer(At),
    Note(At),
    Failure(At),
    Working,
    Steer,
}

impl Row {
    fn key(&self) -> String {
        match self {
            Row::Question(q, _) => format!("q-{}", q.id),
            Row::Activity(first, _) => format!("steps-{}", first.id),
            Row::Answer(a) => format!("a-{}", a.id),
            Row::Note(n) => format!("n-{}", n.id),
            Row::Failure(f) => format!("f-{}", f.id),
            Row::Working => "ask-working".into(),
            Row::Steer => "ask-steer".into(),
        }
    }
}

fn is_step(e: &Entry) -> bool {
    matches!(e.kind, EntryKind::Thought | EntryKind::Tool { .. } | EntryKind::Declined)
}

fn rows_of(entries: &[Entry]) -> Vec<Row> {
    let at = |index: usize| At { index, id: entries[index].id };
    let mut contexts: Vec<(u64, At)> = Vec::new();
    for (i, _) in entries.iter().enumerate().filter(|(_, e)| e.kind == EntryKind::Context) {
        if i > 0 && entries[i - 1].kind == EntryKind::Question {
            contexts.push((entries[i - 1].id, at(i)));
        } else if i + 1 < entries.len() && entries[i + 1].kind == EntryKind::Question {
            contexts.push((entries[i + 1].id, at(i)));
        }
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut steps: Option<(At, At)> = None;
    for (i, e) in entries.iter().enumerate() {
        let row = match e.kind {
            _ if is_step(e) => {
                steps = Some((steps.map_or(at(i), |(first, _)| first), at(i)));
                continue;
            }
            EntryKind::Context => continue,
            EntryKind::Answer if e.text.trim().is_empty() => continue,
            EntryKind::Question => Row::Question(at(i), contexts.iter().find(|(q, _)| *q == e.id).map(|(_, c)| *c)),
            EntryKind::Answer => Row::Answer(at(i)),
            EntryKind::Note => Row::Note(at(i)),
            _ => Row::Failure(at(i)),
        };
        rows.extend(steps.take().map(|(first, last)| Row::Activity(first, last)));
        rows.push(row);
    }
    rows.extend(steps.take().map(|(first, last)| Row::Activity(first, last)));
    rows
}

struct Page {
    item: MergeRequest,
    pal: Pal,
    kit: std::rc::Rc<Kit>,
    rows: Vec<Row>,
    entries: usize,
}

fn transcript(s: &App, p: &Pal, item: &MergeRequest, chat: &Chat) -> El {
    let mut rows = rows_of(&chat.entries);
    let entries = rows.len();
    if chat.phase != Phase::Idle && !matches!(rows.last(), Some(Row::Activity(..) | Row::Answer(_))) {
        rows.push(Row::Working);
    }
    if chat.steer.is_some() {
        rows.push(Row::Steer);
    }
    let count = rows.len();
    let version = stamp(&rows);
    let page = std::rc::Rc::new(Page { item: item.clone(), pal: *p, kit: p.kit(), rows, entries });
    let (keys, sizes) = (page.clone(), page.clone());
    let list = col()
        .key("ask-rows")
        .w_full()
        .px(16.0)
        .pt(16.0)
        .pb(12.0)
        .gap(16.0)
        .growth(GrowthSpec::default())
        .virtual_rows_version(version)
        .virtual_overscan(2.0, 1.75)
        .virtual_rows(count, 40.0, move |_: &App, i| keys.rows[i].key().into(), move |s: &App, i| chat_row(s, &page, i))
        .virtual_row_estimates(move |s: &App, i| estimate(s, &sizes, i))
        .virtual_row_estimates_version((version, s.ask_shown().to_bits()));
    let view = col().key(transcript_key(&item.id)).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: true }).child(list);
    if s.bench.is_some() { view.on_scroll_offset(crate::bench::note_chat_scroll) } else { view }
}

fn transcript_key(id: &str) -> String {
    format!("ask-transcript-{id}")
}

fn stamp(of: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher as _;
    let mut hasher = std::hash::DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

fn chat_row(s: &App, page: &Page, index: usize) -> El {
    #[cfg(test)]
    tests::BUILT.with(|built| built.borrow_mut().push(page.rows[index].key()));
    let (p, k, item) = (&page.pal, &*page.kit, &page.item);
    let Some(chat) = s.ask.chat(&item.id) else { return el() };
    let working = chat.phase != Phase::Idle;
    let last = index + 1 == page.entries;
    let built = match page.rows[index] {
        Row::Question(q, context) => q.entry(chat).map(|e| question(p, item, e, context.and_then(|c| c.entry(chat)))),
        Row::Activity(first, end) => steps(chat, first, end).map(|steps| activity(s, p, k, chat, &steps, working && last)),
        Row::Answer(a) => a.entry(chat).map(|e| {
            let copy = ends_turn(&page.rows, index, working).then(|| turn_answer(&page.rows, index, chat));
            answer(s, p, k, item, chat, e, working && last, copy, last && !working)
        }),
        Row::Note(n) => n.entry(chat).map(|e| note(p, e)),
        Row::Failure(f) => f.entry(chat).map(|e| failure(p, k, item, e, last && !working)),
        Row::Working => Some(working_row(p, item, chat)),
        Row::Steer => chat.steer.as_deref().map(|steer| steering(p, chat, steer)),
    };
    built.unwrap_or_else(el)
}

fn steps(chat: &Chat, first: At, last: At) -> Option<Vec<&Entry>> {
    first.entry(chat).and(last.entry(chat))?;
    Some(chat.entries[first.index..=last.index].iter().filter(|e| is_step(e)).collect())
}

fn estimate(s: &App, page: &Page, index: usize) -> Option<f32> {
    let chat = s.ask.chat(&page.item.id)?;
    let wide = (((s.ask_shown() - 34.0) / 7.5) as usize).max(20);
    let lines = |e: &Entry| (e.text.len() / wide + 1) as f32;
    Some(match page.rows[index] {
        Row::Question(q, context) => 22.0 + 20.0 * lines(q.entry(chat)?) + if context.is_some() { 27.0 } else { 0.0 },
        Row::Answer(a) => 21.0 * lines(a.entry(chat)?),
        Row::Failure(_) | Row::Steer => 60.0,
        Row::Activity(..) | Row::Note(_) | Row::Working => 16.0,
    })
}

fn working_row(p: &Pal, item: &MergeRequest, chat: &Chat) -> El {
    let label = if chat.reopening {
        "Opening the earlier chat".to_string()
    } else if chat.preparing() {
        format!("Checking out {}", item.source_branch)
    } else if chat.phase == Phase::Starting {
        format!("Starting {}", chat.agent.name())
    } else {
        verb(chat.turn_started).to_string()
    };
    let since = if chat.reopening { None } else { chat.turn_started };
    working_line(p, &label, since, chat.stoppable())
}

fn ends_turn(rows: &[Row], index: usize, working: bool) -> bool {
    for later in &rows[index + 1..] {
        match later {
            Row::Answer(_) => return false,
            Row::Question(..) => return true,
            _ => {}
        }
    }
    !working
}

fn turn_answer(rows: &[Row], index: usize, chat: &Chat) -> String {
    let mut parts: Vec<String> = Vec::new();
    for earlier in rows[..=index].iter().rev() {
        match earlier {
            Row::Question(..) => break,
            Row::Answer(a) => parts.extend(a.entry(chat).map(|e| citations::expand(&e.text, chat.folder()).trim().to_string())),
            _ => {}
        }
    }
    parts.reverse();
    parts.join("\n\n")
}

fn question(p: &Pal, item: &MergeRequest, e: &Entry, context: Option<&Entry>) -> El {
    let mut c = col().key(format!("q-{}", e.id)).w_full().radius(10.0).fill(p.well.alpha(0.55)).border(1.0, p.line).clip_rounded(10.0);
    if let Some(context) = context {
        c = c
            .child(
                row()
                    .w_full()
                    .h(26.0)
                    .px(12.0)
                    .gap(6.0)
                    .center_y()
                    .help(format!("Shared with the first question: {}", context.text))
                    .child(icon(&I::PULL, 10.0).color(p.accent))
                    .child(text(item.reference()).font(mono(12.0, MEDIUM)).color(p.secondary).single_line())
                    .child(text(context.text.clone()).font(ui(12.0, 400.0)).color(p.tertiary).single_line().truncate().shrink().min_w(0.0)),
            )
            .child(rule(p));
    }
    c.child(
        text(e.text.clone()).font(ui(14.0, 400.0).lines(1.4)).color(p.text).wrap().selectable(true).selection_color(p.selection()).px(12.0).py(10.0).w_full(),
    )
}

fn steering(p: &Pal, chat: &Chat, message: &str) -> El {
    col()
        .key("ask-steer")
        .role("status")
        .label(format!("Interrupting {} to send: {message}", chat.agent.name()))
        .w_full()
        .radius(10.0)
        .border(1.0, p.line)
        .clip_rounded(10.0)
        .child(
            row()
                .w_full()
                .h(26.0)
                .px(12.0)
                .gap(6.0)
                .center_y()
                .child(icon(&I::STOP, 10.0).color(p.tertiary))
                .child(text(format!("Interrupting {}…", chat.agent.name())).font(ui(12.0, 400.0)).color(p.tertiary).single_line()),
        )
        .child(rule(p))
        .child(text(message.to_string()).font(ui(14.0, 400.0).lines(1.4)).color(p.secondary).wrap().px(12.0).py(10.0).w_full())
}

#[allow(clippy::too_many_arguments)]
fn answer(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, chat: &Chat, e: &Entry, live: bool, copy: Option<String>, latest: bool) -> El {
    let mut c = col().key(format!("a-{}", e.id)).w_full().gap(6.0).hover_group();
    let segments = if proposals::has_comments(&e.text) { proposals::split(&e.text) } else { vec![Segment::Text(e.text.clone())] };
    let first = if segments.iter().any(|segment| matches!(segment, Segment::Comment(_))) { first_unposted(s, chat, &item.id) } else { None };
    for (index, segment) in segments.into_iter().enumerate() {
        c = c.child(match segment {
            Segment::Text(text) => {
                let source = expanded(&text, chat.folder());
                let key = format!("ask-{}-{}-{index}", item.id, e.id);
                markdown::markdown(
                    s,
                    p,
                    k,
                    Doc {
                        key: &key,
                        source: &source,
                        base: item.project_url(),
                        forge: item.kind(),
                        size: 14.0,
                        serif: true,
                        streaming: live,
                        in_thread: false,
                        secondary: false,
                    },
                )
            }
            Segment::Comment(proposal) => {
                let key = proposal.key(&item.id);
                let first = first.as_ref() == Some(&key);
                proposal_card(s, p, k, item, &key, proposal, first)
            }
        });
    }
    if live {
        c = c.child(spark(p, true, 14.0).mt(2.0));
    } else if let Some(copy) = copy {
        let id = item.id.clone();
        let body = copy.clone();
        let comment = row()
            .key(format!("comment-{}", e.id))
            .role("button")
            .label("Comment")
            .help(format!("Put this answer in the {}’s comment box, to edit and post", item.kind().noun()))
            .h(22.0)
            .px(5.0)
            .gap(4.0)
            .center_y()
            .radius(6.0)
            .hover(p.hover)
            .child(icon(&I::BUBBLE_TEXT, 11.0).color(p.tertiary))
            .child(text("Comment").font(ui(12.0, 400.0)).color(p.tertiary))
            .on_press(move |s: &mut App, tx: &mut Tx| draft_comment(s, tx, &id, &body));
        let comment = reach(p, comment);
        let what = format!("answer-{}", e.id);
        let said = copy.clone();
        let word = row()
            .key(format!("copy-word-{}", e.id))
            .a11y_hidden()
            .h(22.0)
            .pr(5.0)
            .center_y()
            .child(text("Copy").font(ui(12.0, 400.0)).color(p.tertiary))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                tx.copy(said.clone());
                s.copied = Some((what.clone(), tx.clock() + 1.5));
                tx.wake_after(std::time::Duration::from_millis(1550));
            });
        let buttons = row().gap(4.0).center_y().ml(-5.0).child(copy_button(s, p, &format!("answer-{}", e.id), copy, "Copy Answer")).child(word);
        let buttons = if proposals::has_comments(&e.text) { buttons } else { buttons.child(comment) };
        c = c.child(if latest { buttons } else { buttons.group_opacity(0.0, 1.0) });
    }
    c
}

fn proposal_card(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, key: &str, proposal: Proposal, first: bool) -> El {
    let state = s.proposal_states.get(key).copied();
    let done = matches!(state, Some(ProposalState::Posted | ProposalState::Held));
    let editing = s.proposal_editing.contains(key) && !done;
    let short = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
    let target = s.proposal_target(&item.id, &proposal);
    let waiting = matches!(target, ProposalTarget::Waiting);
    let action = card_action(s, item, &target);
    let (place, warning) = match target {
        ProposalTarget::Waiting => (format!("On {} line {}", short(proposal.path.as_deref().unwrap_or("")), proposal.line.unwrap_or(0)), None),
        ProposalTarget::Line(file, line) => {
            let number = line.new_number.or(line.old_number).unwrap_or(0);
            (format!("On {} line {number}", short(&file.new_path)), None)
        }
        ProposalTarget::Whole { missed: None } => (format!("On {}", item.reference()), None),
        ProposalTarget::Whole { missed: Some((path, Some(line))) } => (
            format!("On {}", item.reference()),
            Some(format!("Line {line} of {} isn’t in the diff, so this posts on the {} with its place written in.", short(&path), item.kind().noun())),
        ),
        ProposalTarget::Whole { missed: Some((path, None)) } => (
            format!("On {}", item.reference()),
            Some(format!("It names {} but no line, so it posts on the {} with the file written in.", short(&path), item.kind().noun())),
        ),
    };
    let status = match state {
        _ if proposal.open => "Drafting…".to_string(),
        None if waiting => "Loading the diff…".into(),
        Some(ProposalState::Posting) => "Posting…".into(),
        Some(ProposalState::Posted) => format!("Posted to {}", item.kind().name()),
        Some(ProposalState::Holding) => "Adding to your review…".into(),
        Some(ProposalState::Held) => "In your review".into(),
        Some(ProposalState::Failed) => "Couldn’t post".into(),
        None => "Not posted".into(),
    };
    let tint = match state {
        Some(ProposalState::Posted | ProposalState::Held) => p.green,
        Some(ProposalState::Failed) => p.red,
        _ => p.tertiary,
    };
    let mut head = row()
        .w_full()
        .h(30.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .child(icon(&I::BUBBLE_TEXT, 11.0).color(p.accent))
        .child(text(format!("Draft comment · {place}")).font(ui(12.0, MEDIUM)).color(p.secondary).single_line().truncate().shrink().min_w(0.0))
        .child(el().grow(1.0));
    if done {
        head = head.child(icon(&I::CHECK, 11.0).color(tint));
    }
    head = head.child(text(status).font(ui(12.0, 400.0)).color(tint).single_line());
    let body_text = s.proposal_text(key, &item.id, &proposal);
    let body = if editing {
        let edit_key = key.to_string();
        let empty = rune::TextEdit::new("");
        let edit = s.proposal_edits.get(key).unwrap_or(&empty);
        let (keys_key, keys_id, keyed) = (key.to_string(), item.id.clone(), proposal.clone());
        let adds = action == ReviewAction::AddToReview;
        let hint = if adds { "⌘↩ to add to your review" } else { "⌘↩ to post" };
        let field = writing_area(edit)
            .placeholder("The comment, as it will be posted")
            .auto_grow(4, 16)
            .on_edit(move |s: &mut App| s.proposal_edits.entry(edit_key.clone()).or_insert_with(|| rune::TextEdit::new("")))
            .on_key(move |s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| match ev.key {
                rune::Key::Enter if ev.mods.cmd => {
                    if adds {
                        s.hold_proposal(&keys_key, &keys_id, &keyed);
                    } else {
                        s.post_proposal(&keys_key, &keys_id, &keyed);
                    }
                    true
                }
                rune::Key::Escape => {
                    s.proposal_editing.remove(&keys_key);
                    tx.focus_when_shown(format!("edit-{keys_key}"), true);
                    true
                }
                _ => false,
            })
            .build(k)
            .key(field_key(key))
            .border(1.0, p.line)
            .radius(8.0)
            .padding(10.0);
        let hint = text(keys(&format!("{hint} · esc to finish"))).font(ui(12.0, 400.0)).color(p.tertiary).single_line().truncate().w_full().px(2.0);
        crate::ui::spelling::checked(col().w_full().padding(8.0).gap(6.0).child(field).child(hint), &edit.text)
    } else {
        let doc_key = format!("proposal-{key}");
        el().w_full().px(12.0).py(10.0).child(markdown::markdown(
            s,
            p,
            k,
            Doc {
                key: &doc_key,
                source: &body_text,
                base: item.project_url(),
                forge: item.kind(),
                size: 14.0,
                serif: false,
                streaming: false,
                in_thread: false,
                secondary: false,
            },
        ))
    };
    let mut card = col()
        .key(format!("proposal-{key}"))
        .w_full()
        .radius(10.0)
        .fill(p.well.alpha(0.55))
        .border(1.0, if done { p.green.alpha(0.35) } else { p.strong_line })
        .clip_rounded(10.0)
        .child(head)
        .child(rule(p))
        .child(body);
    if let Some(warning) = warning.filter(|_| !done) {
        card = card.child(el().w_full().px(12.0).pb(10.0).child(Callout::warning().description(warning).description_font(ui(12.0, 400.0).lines(1.4)).build(k)));
    }
    if proposal.open || matches!(state, Some(ProposalState::Posting | ProposalState::Holding | ProposalState::Posted | ProposalState::Held)) {
        return card;
    }
    let can_post = !body_text.trim().is_empty() && s.store.busy.is_none() && !waiting;
    let (edit_key, edit_text) = (key.to_string(), body_text.clone());
    let edit_button = action_button(p, format!("edit-{key}"), Some(&I::PENCIL_SQUARE), if editing { "Done" } else { "Edit" }, false, true).on_press(
        move |s: &mut App, tx: &mut Tx| {
            if !s.proposal_editing.remove(&edit_key) {
                s.proposal_edits.entry(edit_key.clone()).or_insert_with(|| rune::TextEdit::new(edit_text.clone()));
                s.proposal_editing.insert(edit_key.clone());
                tx.focus_when_shown(field_key(&edit_key), false);
            }
        },
    );
    let (post_key, id, posted) = (key.to_string(), item.id.clone(), proposal.clone());
    let retry = state == Some(ProposalState::Failed);
    let post_label = match (retry, &action) {
        (true, _) => "Try Again",
        (_, ReviewAction::AddToReview) => "Post Now",
        _ => "Post",
    };
    let leads = !matches!(action, ReviewAction::AddToReview);
    let post_help = format!("Post this comment to {} as you", item.kind().name());
    let post_button = {
        let (key, id, posted) = (post_key.clone(), id.clone(), posted.clone());
        let glyph = leads.then_some(&I::BUBBLE_TEXT);
        action_button(p, format!("post-{key}"), glyph, post_label, leads && first, can_post)
            .help(post_help)
            .on_press(move |s: &mut App| s.post_proposal(&key, &id, &posted))
    };
    let mut buttons = row().w_full().px(12.0).pb(10.0).gap(8.0).center_y().child(el().grow(1.0)).child(edit_button);
    match action {
        ReviewAction::AddToReview | ReviewAction::StartReview => {
            let adding = matches!(action, ReviewAction::AddToReview);
            let label = if adding { "Add to Review" } else { "Start a Review" };
            let help = if adding {
                format!("Add this comment to your pending review on {}. It posts when you finish the review.", item.kind().name())
            } else {
                format!("Start a review on {} with this comment. It posts when you finish the review.", item.kind().name())
            };
            let hold = action_button(p, format!("hold-{key}"), adding.then_some(&I::BUBBLE_TEXT), label, adding && first, can_post)
                .help(help)
                .on_press(move |s: &mut App| s.hold_proposal(&post_key, &id, &posted));
            buttons = if adding { buttons.child(post_button).child(hold) } else { buttons.child(hold).child(post_button) };
        }
        ReviewAction::PostOnly(_) => buttons = buttons.child(post_button),
    }
    card.child(buttons)
}

pub(crate) fn card_action(s: &App, item: &MergeRequest, target: &ProposalTarget) -> ReviewAction {
    let holdable = match target {
        ProposalTarget::Line(..) | ProposalTarget::Waiting => true,
        ProposalTarget::Whole { .. } => item.kind().drafts_general_comments(),
    };
    if !holdable || !item.is_open() {
        return ReviewAction::PostOnly(None);
    }
    if s.store.has_pending_review(item) { ReviewAction::AddToReview } else { ReviewAction::StartReview }
}

fn first_unposted(s: &App, chat: &Chat, id: &str) -> Option<String> {
    #[cfg(test)]
    tests::LOOKED.with(|looked| looked.set(looked.get() + 1));
    let drafted = chat.entries.iter().filter(|e| e.kind == EntryKind::Answer && proposals::has_comments(&e.text)).flat_map(|e| proposals::split(&e.text));
    let mut keys = drafted.filter_map(|segment| match segment {
        Segment::Comment(proposal) => Some(proposal.key(id)),
        Segment::Text(_) => None,
    });
    keys.find(|key| !matches!(s.proposal_states.get(key), Some(ProposalState::Posting | ProposalState::Posted | ProposalState::Holding | ProposalState::Held)))
}

fn field_key(key: &str) -> String {
    format!("proposal-edit-{key}")
}

fn draft_comment(s: &mut App, tx: &mut Tx, id: &str, body: &str) {
    let key = DraftKey::Comment(id.to_string());
    let draft = s.draft_mut(&key);
    let text = if draft.text.trim().is_empty() { body.to_string() } else { format!("{}\n\n{body}", draft.text.trim_end()) };
    *draft = rune::TextEdit::new(text);
    crate::ui::detail::go(s, tx, crate::ui::detail::Jump::Composer);
}

thread_local! {
    static EXPANDED: std::cell::RefCell<std::collections::HashMap<(u64, Option<PathBuf>), std::rc::Rc<str>>> = Default::default();
}

fn expanded(text: &str, checkout: Option<&std::path::Path>) -> std::rc::Rc<str> {
    if !text.contains("```") {
        return text.into();
    }
    let key = (crate::data::models::fnv1a(text) as u64, checkout.map(PathBuf::from));
    EXPANDED.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 400 {
            m.clear();
        }
        m.entry(key).or_insert_with(|| captioned(&citations::expand(text, checkout)).into()).clone()
    })
}

fn captioned(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let cited = line.strip_prefix("```").and_then(|info| {
            let (path, lines) = info.split_once(" line")?;
            let ext = path.rsplit_once('.').map(|(_, e)| e).filter(|e| !e.contains('/'))?;
            Some((path.to_string(), format!("line{lines}"), ext.to_string()))
        });
        match cited {
            Some((path, lines, ext)) => {
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                out.push(format!("`{name}` · {lines}"));
                out.push(String::new());
                out.push(format!("```{ext}"));
            }
            None => out.push(line.to_string()),
        }
    }
    out.join("\n")
}

fn note(p: &Pal, e: &Entry) -> El {
    row()
        .gap(6.0)
        .center_y()
        .child(icon(if matches!(e.text.as_str(), "Stopped" | "Interrupted") { &I::STOP } else { &I::EXCLAIM_CIRCLE }, 12.0).color(p.tertiary))
        .child(text(e.text.clone()).font(ui(12.0, 400.0)).color(p.tertiary).wrap())
}

fn failure(p: &Pal, k: &Kit, item: &MergeRequest, e: &Entry, retry: bool) -> El {
    let said = text(e.text.clone()).font(ui(13.0, 400.0).lines(1.4)).color(p.text).wrap().selectable(true).selection_color(p.selection()).w_full();
    let mut c = Callout::danger().role(if retry { "alert" } else { "note" }).child(said);
    if retry {
        let id = item.id.clone();
        c = c.action(
            action_button(p, "ask-retry", Some(&I::REFRESH), "Try Again", false, true)
                .focusable(true)
                .press_on_return()
                .on_press(move |s: &mut App| s.ask.retry(&id)),
        );
    }
    c.build(k).key(format!("f-{}", e.id))
}

fn duration(seconds: f64) -> String {
    let whole = seconds.round() as i64;
    if whole < 60 { format!("{whole}s") } else { format!("{}m {}s", whole / 60, whole % 60) }
}

pub fn split_title(title: &str) -> (String, String) {
    let shorten = |t: &str| -> String {
        t.split(' ').map(|w| if w.contains('/') && !w.starts_with('"') { w.rsplit('/').next().unwrap_or(w) } else { w }).collect::<Vec<_>>().join(" ")
    };
    let mut words = title.splitn(2, ' ');
    let first = words.next().unwrap_or("");
    if first.is_empty() || !first.chars().all(char::is_alphabetic) {
        return (String::new(), shorten(title));
    }
    let mut c = first.chars();
    let verb = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
    (verb, words.next().map(shorten).unwrap_or_default())
}

fn live_label(steps: &[&Entry]) -> String {
    let Some(last) = steps.last() else { return "Thinking".into() };
    match &last.kind {
        EntryKind::Tool { kind, done: None } => {
            let (_, rest) = split_title(&last.text);
            match kind.as_str() {
                "read" if rest.is_empty() => "Reading".into(),
                "read" => format!("Reading {rest}"),
                "search" if rest.is_empty() => "Searching the code".into(),
                "search" => format!("Searching {rest}"),
                "fetch" => format!("Fetching {rest}"),
                "edit" if !rest.is_empty() => format!("Editing {rest}"),
                "execute" => {
                    let line = last.text.lines().next().unwrap_or_default();
                    format!("Running {}", line.strip_prefix("Run ").unwrap_or(line))
                }
                _ => last.text.clone(),
            }
        }
        _ => "Thinking".into(),
    }
}

pub fn summary(steps: &[&Entry]) -> String {
    let (mut reads, mut searches, mut fetches, mut others, mut declined) = (Vec::new(), 0, 0, 0, 0);
    let (mut edits, mut commands) = (0, 0);
    let (mut thinking, mut thought) = (0.0, false);
    let refused: Vec<&str> = steps.iter().filter(|s| s.kind == EntryKind::Declined).filter_map(|s| s.tool_id.as_deref()).collect();
    for step in steps {
        match &step.kind {
            EntryKind::Tool { .. } if step.tool_id.as_deref().is_some_and(|id| refused.contains(&id)) => {}
            EntryKind::Thought => {
                thought = true;
                thinking += step.finished - step.started;
            }
            EntryKind::Tool { kind, .. } => match kind.as_str() {
                "read" => reads.push(split_title(&step.text).1.split(' ').next().unwrap_or("").to_string()),
                "search" => searches += 1,
                "fetch" => fetches += 1,
                "edit" | "delete" | "move" => edits += 1,
                "execute" => commands += 1,
                _ => others += 1,
            },
            EntryKind::Declined => declined += 1,
            _ => {}
        }
    }
    let plural = |n: usize, one: &str, many: &str| if n == 1 { one.to_string() } else { many.replace('#', &n.to_string()) };
    let mut parts: Vec<String> = Vec::new();
    if thought {
        parts.push(if thinking >= 1.0 { format!("thought for {}", duration(thinking)) } else { "thought".into() });
    }
    match reads.as_slice() {
        [one] if !one.is_empty() => parts.push(format!("read {one}")),
        [] => {}
        many => parts.push(format!("read {} files", many.len())),
    }
    if searches > 0 {
        parts.push(plural(searches, "searched the code", "searched # times"));
    }
    if fetches > 0 {
        parts.push(plural(fetches, "fetched 1 page", "fetched # pages"));
    }
    if edits > 0 {
        parts.push(plural(edits, "made 1 change", "made # changes"));
    }
    if commands > 0 {
        parts.push(plural(commands, "ran 1 command", "ran # commands"));
    }
    if others > 0 {
        parts.push(plural(others, "used 1 tool", "used # tools"));
    }
    if declined > 0 {
        parts.push(plural(declined, "declined 1 request", "declined # requests"));
    }
    let joined = match parts.len() {
        0 => String::new(),
        1 => parts[0].clone(),
        2 => format!("{} and {}", parts[0], parts[1]),
        n => format!("{}, and {}", parts[..n - 1].join(", "), parts[n - 1]),
    };
    let mut c = joined.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn activity(s: &App, p: &Pal, k: &Kit, chat: &Chat, steps: &[&Entry], live: bool) -> El {
    let key = format!("{}|{}", chat.id, steps[0].id);
    let open = s.ask_open.contains(&key);
    let label = if live { live_label(steps) } else { summary(steps) };
    let said = text(label.clone()).font(ui(13.0, 400.0)).color(p.secondary).single_line().truncate().shrink().min_w(0.0);
    let since = chat.turn_started.filter(|_| live).map(|since| elapsed(p, since, true));
    let toggle = key.clone();
    let mut fold = Collapsible::new(label, open)
        .key(format!("act-{}", steps[0].id))
        .control_size(ControlSize::Mini)
        .grow_header()
        .arrow_always()
        .arrow_glyph(&I::CHEVRON_RIGHT)
        .arrow_size(9.0)
        .arrow_color(p.tertiary)
        .title_with(move |_, _| row().gap(6.0).center_y().shrink().min_w(0.0).child(said).children(since))
        .on_toggle_tx(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            if !s.ask_open.remove(&toggle) {
                s.ask_open.insert(toggle.clone());
            }
        });
    if live {
        fold = fold.leading(spark(p, true, 12.0));
    }
    if open {
        let mut list = col().w_full().pt(10.0);
        for (i, step) in steps.iter().enumerate() {
            let last = i + 1 == steps.len();
            list = list.child(step_row(s, p, k, chat, step, live && last, last));
        }
        fold = fold.child(list);
    }
    let (head, list) = fold.build_parts(k);
    col().role("group").w_full().child(head.help(if open { "Hide the steps" } else { "Show the steps" })).children(list)
}

fn step_row(s: &App, p: &Pal, k: &Kit, chat: &Chat, step: &Entry, live: bool, last: bool) -> El {
    let failed = matches!(step.kind, EntryKind::Tool { done: Some(false), .. } | EntryKind::Declined);
    let glyph: &rune::Icon = match &step.kind {
        EntryKind::Thought => &I::BRAIN,
        EntryKind::Declined => &I::EXCLAIM_CIRCLE,
        EntryKind::Tool { kind, .. } => match kind.as_str() {
            "read" => &I::DOC_ARROW,
            "search" => &I::SEARCH,
            "fetch" => &I::OPEN_EXTERNAL,
            "execute" => &I::TERMINAL,
            "edit" | "delete" | "move" => &I::PENCIL_SQUARE,
            _ => &I::CPU,
        },
        _ => &I::PLAIN_CIRCLE,
    };
    let mut gutter =
        col().w(16.0).self_stretch().items_center().child(el().h(18.0).center().child(icon(glyph, 11.0).color(if failed { p.red } else { p.tertiary })));
    if !last {
        gutter = gutter.child(el().w(1.0).grow(1.0).mt(2.0).fill(p.line));
    }
    let content = match &step.kind {
        EntryKind::Thought => {
            let seconds = step.finished - step.started;
            let title = if live {
                "Thinking…".to_string()
            } else if seconds >= 1.0 {
                format!("Thought for {}", duration(seconds))
            } else {
                "Thought".into()
            };
            let key = format!("{}|thought-{}", chat.id, step.id);
            let whole = s.ask_open.contains(&key);
            let body = step.text.trim().to_string();
            let long = body.chars().count() > 280;
            let mut c = col().w_full().gap(4.0).child(el().h(18.0).center_y().child(text(title).font(ui(12.0, MEDIUM)).color(p.secondary))).child({
                let t = text(body).font(ui(12.0, 400.0).lines(1.45)).color(p.tertiary).wrap().selectable(true).selection_style(p.quiet_selection());
                if whole { t } else { t.max_lines(4) }
            });
            if long {
                let more = Link::new(if whole { "Show less" } else { "Show all" }).font(ui(12.0, MEDIUM)).on_press(move |s: &mut App, tx: &mut Tx| {
                    tx.instant();
                    if !s.ask_open.remove(&key) {
                        s.ask_open.insert(key.clone());
                    }
                });
                c = c.child(more.build(k).key(format!("show-{}", step.id)).role("button").expanded(whole).self_start());
            }
            c
        }
        EntryKind::Tool { done, .. } => {
            let (verb, rest) = split_title(&step.text);
            let line = if rest.is_empty() { verb.clone() } else { format!("{verb}  {rest}") };
            let spans = vec![Span::new(0, verb.len()).weight(MEDIUM).color(p.secondary), Span::new(verb.len(), line.len()).mono().size(12.0).color(p.tertiary)];
            let mut r = row()
                .w_full()
                .min_h(18.0)
                .gap(5.0)
                .center_y()
                .help(step.text.clone())
                .child(rich(line, spans).font(ui(12.0, 400.0)).max_lines(2).truncate().grow(1.0).shrink().min_w(0.0));
            if done.is_none() {
                r = r.child(rune_kit::Spinner::new().size(10.0).build(k));
            }
            col().w_full().child(r)
        }
        EntryKind::Declined => {
            col().child(el().min_h(18.0).center_y().child(text(format!("{}: not allowed in Mrow", step.text)).font(ui(12.0, 400.0)).color(p.secondary).wrap()))
        }
        _ => col(),
    };
    row().w_full().gap(9.0).child(gutter).child(content.grow(1.0).shrink().min_w(0.0).pb(if last { 0.0 } else { 10.0 }))
}

fn verb(turn: Option<f64>) -> &'static str {
    const VERBS: [&str; 8] = ["Thinking", "Pondering", "Considering", "Mulling", "Reviewing", "Cogitating", "Deliberating", "Puzzling"];
    turn.map_or(VERBS[0], |t| VERBS[(t as i64).rem_euclid(VERBS.len() as i64) as usize])
}

fn working_line(p: &Pal, label: &str, since: Option<f64>, stoppable: bool) -> El {
    let mut r = row()
        .key("ask-working")
        .role("status")
        .label(format!("{label}…"))
        .gap(7.0)
        .center_y()
        .child(spark(p, true, 13.0))
        .child(text(format!("{label}…")).font(ui(13.0, MEDIUM)).color(p.secondary).single_line());
    if let Some(since) = since {
        r = r.child(elapsed(p, since, stoppable));
    }
    r
}

fn elapsed(p: &Pal, since: f64, stoppable: bool) -> El {
    let seconds = (wall() - since).max(0.0).floor();
    let quiet = |words: String| text(words).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.tertiary).single_line();
    if seconds < 1.0 {
        return quiet(String::new()).key(ELAPSED);
    }
    let escape = crate::ui::tips::keys("escape").filter(|_| stoppable);
    let Some(escape) = escape else { return quiet(duration(seconds)).key(ELAPSED) };
    row()
        .key(ELAPSED)
        .gap(5.0)
        .center_y()
        .child(quiet(format!("{} ·", duration(seconds))))
        .child(crate::ui::tips::keycaps(&p.kit(), &escape))
        .child(quiet("to stop".into()))
}

fn composer(s: &App, p: &Pal, k: &Kit, item: &MergeRequest, chat: Option<&Chat>) -> El {
    let empty_edit = rune::TextEdit::new("");
    let edit = chat.map_or(&empty_edit, |c| &c.draft);
    let working = chat.is_some_and(Chat::stoppable);
    let idle = chat.is_none_or(|c| c.phase == Phase::Idle);
    let typed = !edit.text.trim().is_empty();
    let steers = !idle && typed;
    let stops = working && !typed;
    let can_send = (idle || steers) && typed;
    let placeholder = match chat {
        Some(c) if c.attachment.is_some() => "Ask about this change…".to_string(),
        Some(c) if !idle && !c.reopening => format!("Steer {}…", c.agent.name()),
        Some(c) if c.has_question() => "Reply…".to_string(),
        _ => format!("How can I help with {}?", item.reference()),
    };
    let (edit_id, key_id) = (item.id.clone(), item.id.clone());
    let field = rune::text_input(edit, ui(14.0, 400.0).lines(1.4))
        .key(COMPOSER_INPUT)
        .w_full()
        .color(p.text)
        .placeholder(placeholder.clone(), p.tertiary)
        .caret(p.text, k.selection())
        .label(placeholder)
        .on_edit(move |s: &mut App| &mut s.ask.chat_mut(&edit_id).draft)
        .on_input_key(move |s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| match ev.key {
            rune::Key::Enter if !ev.mods.alt && !ev.mods.shift => {
                let draft = s.ask.chat_mut(&key_id).draft.text.clone();
                send(s, tx, &key_id, &draft);
                true
            }
            rune::Key::Escape if s.ask.chat(&key_id).is_some_and(Chat::stoppable) => {
                s.ask.stop(&key_id);
                true
            }
            rune::Key::Escape => {
                s.set_ask_visible(false);
                true
            }
            _ => false,
        });
    let field = rune::auto_grow(field, 1, 10);
    let (send_id, stop_id) = (item.id.clone(), item.id.clone());
    let active = can_send || stops;
    let help = if stops {
        Tip::new("Stop").keys(tips::keys("escape"))
    } else if steers {
        Tip::new("Stop and send").keys(tips::keys("enter")).row("Just stop").keys(tips::keys("escape"))
    } else {
        Tip::new("Send").keys(tips::keys("enter")).row("New line").keys(tips::keys("alt+enter"))
    };
    let send_button = el().key("ask-send").role("button").label(if stops {
        "Stop"
    } else if steers {
        "Steer"
    } else {
        "Send"
    });
    let send_button = help
        .on(send_button)
        .size(28.0, 28.0)
        .ml(4.0)
        .radius(8.0)
        .center()
        .fill(p.accent.alpha(if active { 1.0 } else { 0.35 }))
        .child(icon(if stops { &I::STOP } else { &I::ARROW_UP }, if stops { 11.0 } else { 13.0 }).color(p.paper));
    let send_button = if !active {
        send_button.disabled(true)
    } else if stops {
        reach(p, send_button.press_scale(0.97).on_press(move |s: &mut App| s.ask.stop(&stop_id)))
    } else {
        reach(
            p,
            send_button.press_scale(0.97).on_press(move |s: &mut App, tx: &mut Tx| {
                let draft = s.ask.chat_mut(&send_id).draft.text.clone();
                send(s, tx, &send_id, &draft);
            }),
        )
    };
    let mut attachment = el();
    if let Some(att) = chat.and_then(|chat| chat.attachment.as_ref()) {
        let id = item.id.clone();
        let names_file = att.label.split(" · ").next().is_some_and(|head| !head.contains(' '));
        let face = if names_file { mono(12.0, 400.0) } else { ui(12.0, MEDIUM) };
        attachment = row().w_full().px(12.0).pt(10.0).child(reach(
            p,
            row()
                .key("ask-attachment")
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .radius(6.0)
                .fill(p.selected)
                .center_y()
                .shrink()
                .min_w(0.0)
                .role("button")
                .label(format!("Remove context {}", att.label))
                .help(format!("Remove {} from this question", att.label))
                .hover(p.hover)
                .child(text(att.label.clone()).font(face).color(p.text).single_line().truncate_head().shrink().min_w(0.0))
                .child(icon(&I::CLOSE, 12.0).color(p.secondary))
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    s.ask.chat_mut(&id).attachment = None;
                    focus_composer(tx);
                }),
        ));
    }
    col()
        .key(COMPOSER)
        .w_full()
        .radius(16.0)
        .fill(p.elevated)
        .border(1.0, if edit.focused { p.accent.alpha(0.45) } else { p.strong_line })
        .shadow(2.0, 8.0, crate::ui::theme::shade(0.05))
        .child(attachment)
        .child(
            el().key("ask-field")
                .w_full()
                .px(14.0)
                .pt(12.0)
                .pb(8.0)
                .cursor(Cursor::Text)
                .on_press(|_: &mut App, tx: &mut Tx| focus_composer(tx))
                .role("group")
                .a11y_actions(&[])
                .child(field),
        )
        .child(
            row()
                .w_full()
                .px(8.0)
                .pb(8.0)
                .gap(2.0)
                .center_y()
                .child(clone_chip(p, item, chat, s.ask.agent_for(&item.id)))
                .child(el().grow(1.0).min_w(6.0))
                .child(model_chip(s, p, item))
                .child(send_button),
        )
}

fn composer_chip(p: &Pal, key: &str, glyph: Option<&'static rune::Icon>, title: String, trailing: Option<String>, tint: rune::Color) -> El {
    let mut r = row().key(key.to_string()).role("button").label(title.clone()).h(28.0).px(8.0).gap(5.0).center_y().radius(8.0).hover(p.hover).press_scale(0.97);
    if let Some(g) = glyph {
        r = r.child(icon(g, 12.0).color(tint));
    }
    r = r.child(text(title).font(ui(12.0, MEDIUM)).color(tint).single_line().truncate().shrink().min_w(0.0));
    if let Some(t) = trailing {
        r = r.child(text(t).font(ui(12.0, 400.0)).color(p.tertiary).single_line());
    }
    reach(p, r.child(icon(&I::CHEVRON_DOWN, 8.0).color(p.tertiary)))
}

fn clone_chip(p: &Pal, item: &MergeRequest, chat: Option<&Chat>, agent: AgentKind) -> El {
    let checkout = chat.and_then(|c| c.checkout.clone());
    let folder = chat.and_then(Chat::folder).map(Path::to_path_buf);
    let looked = chat.is_some_and(|c| c.checkout_looked);
    let started = chat.is_some_and(|c| !c.entries.is_empty());
    let edits = chat.is_some_and(Chat::edits);
    let home = std::env::var("HOME").unwrap_or_default();
    let shown = |f: &Path| f.to_string_lossy().replacen(&home, "~", 1);
    let another = if started { " (starts a new chat)." } else { "." };
    let title = match (&folder, looked) {
        _ if edits => item.source_branch.clone(),
        (Some(f), _) => f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        (None, true) => "No clone".into(),
        (None, false) => "Looking…".into(),
    };
    let read = format!("{} It doesn’t post to {}.", agent.reach(Reach::Read), item.kind().name());
    let help = match &folder {
        _ if edits => {
            let place = match chat.and_then(|c| c.workspace.as_ref()) {
                Some(w) => format!("works in {}, a checkout of {}", shown(&w.folder), item.source_branch),
                None => format!("works in a checkout of {}, made when you ask", item.source_branch),
            };
            format!(
                "{} {place}. {} It isn’t signed in to {}, commits only when you ask, and doesn’t push: it tells you how.{}\nClick to choose another clone{another}",
                agent.name(),
                agent.reach(Reach::Edit),
                item.kind().name(),
                if agent == AgentKind::Claude && crate::data::ask::claude::edits_in_auto_mode() {
                    " Claude runs in auto mode, which holds back pushes and deletions you didn’t ask for."
                } else {
                    ""
                },
            )
        }
        None => format!("No clone of {} found, so {} sees only the {}. Click to choose one.\n{read}", item.project_path, agent.name(), item.kind().noun()),
        Some(f) => format!(
            "{} reads {} as it is, whatever branch it’s on; the {}’s own changes come from the diff.\nClick to choose another clone{another}\n{read}",
            agent.name(),
            shown(f),
            item.kind().noun(),
        ),
    };
    let tint = if folder.is_none() && looked { p.amber } else { p.secondary };
    let (project, id, directory) = (item.project_path.clone(), item.id.clone(), checkout.clone());
    let glyph: &'static rune::Icon = if edits { &I::PENCIL_SQUARE } else { &I::FOLDER };
    composer_chip(p, "ask-clone", Some(glyph), title, None, tint).help(help).on_press(move |s: &mut App, tx: &mut Tx| {
        let home = std::env::var("HOME").map(PathBuf::from).ok();
        let options = FileDialogOptions {
            title: format!("Choose your local clone of {project}{}", if started { ". This starts a new chat." } else { "" }),
            directory: directory.clone().or(home),
            ..Default::default()
        };
        let id = id.clone();
        let _ = s;
        tx.open_folder(options, move |s: &mut App, result, tx: &mut Tx| {
            if let Ok(Some(folder)) = result {
                if let Some(item) = s.store.item(&id).cloned() {
                    s.ask.choose_folder(folder, &item);
                    focus_composer(tx);
                }
            }
        });
    })
}

fn model_chip(s: &App, p: &Pal, item: &MergeRequest) -> El {
    let roster = s.ask.roster(s.ask.agent_for(&item.id));
    let title = match roster.chosen_model() {
        Some(m) => m.short_title(),
        None if roster.model.is_empty() => "Default model".into(),
        None => AgentModel::new(&roster.model, "").short_title(),
    };
    let effort = roster.effort(&roster.model).map(|e| e.name.clone());
    let id = item.id.clone();
    composer_chip(p, "ask-model", None, title, effort, p.secondary)
        .label("Model")
        .tip_for("Choose the model and effort", "choose-model")
        .on_press(move |s: &mut App, tx: &mut Tx| open_model_menu(s, tx, &id))
}

pub fn open_model_menu(s: &mut App, tx: &mut Tx, chat: &str) {
    let agent = s.ask.agent_for(chat);
    s.ask.retry_now();
    s.ask.load_models(agent, false);
    s.ask.describe(agent);
    let menu = model_menu(agent, s.ask.roster(agent));
    let chat = chat.to_string();
    crate::ui::popup::menu(tx, menu, "ask-model", move |s: &mut App, picked, _: &mut Tx| {
        let Some(picked) = picked else { return };
        if let Some(model) = picked_model(picked) {
            s.ask.choose_model(model, Some(&chat));
        } else if let Some(value) = picked.strip_prefix("e:") {
            s.ask.choose_effort(value, Some(&chat));
        } else if picked == "refresh" {
            let agent = s.ask.agent_for(&chat);
            s.ask.load_models(agent, true);
        }
    });
}

/// A model's id in the menu: under `LED` at the top, under `LISTED` in "More Models", where the
/// same model shows again and Rune takes no id twice.
const LED: &str = "m:";
const LISTED: &str = "all:";

fn picked_model(id: &str) -> Option<&str> {
    id.strip_prefix(LED).or_else(|| id.strip_prefix(LISTED))
}

fn model_menu(agent: AgentKind, ask: &Roster) -> PopupMenu {
    let mut menu = PopupMenu::new();
    if ask.models.is_empty() {
        let line = match (&ask.error, ask.loading) {
            (Some(e), false) => e.clone(),
            _ => format!("Asking {} for its models…", agent.name()),
        };
        menu = menu.item(PopupItem::new("none", line).enabled(false)).separator().item(PopupItem::new("refresh", "Try Again"));
    } else {
        let few = ask.models.len() <= 10;
        let mut list = if few {
            ask.models.clone()
        } else if agent == AgentKind::Claude {
            aliases(&ask.models)
        } else {
            featured(&ask.models)
        };
        for id in std::iter::once(&ask.model).chain(&ask.recent) {
            if let Some(m) = ask.models.iter().find(|m| &m.id == id) {
                if !list.contains(m) {
                    list.push(m.clone());
                }
            }
        }
        if !few {
            list.truncate(8);
        }
        for m in &list {
            let detail = m
                .blurb()
                .filter(|_| agent == AgentKind::Cursor)
                .map(str::to_string)
                .or_else(|| (!m.detail.is_empty()).then(|| m.detail.clone()))
                .unwrap_or_else(|| if ask.recent.contains(&m.id) { format!("{} · used recently", m.maker()) } else { m.maker().to_string() });
            menu = menu.item(PopupItem::new(format!("{LED}{}", m.id), format!("{} — {detail}", m.title())).checked(m.id == ask.model));
        }
        if !few {
            let mut more = PopupMenu::new();
            for maker in MAKERS {
                let models: Vec<&AgentModel> = ask.models.iter().filter(|m| m.maker() == maker).collect();
                if models.is_empty() {
                    continue;
                }
                let mut sub = PopupMenu::new();
                for m in models {
                    sub = sub.item(PopupItem::new(format!("{LISTED}{}", m.id), m.title()).checked(m.id == ask.model));
                }
                more = more.submenu(maker, sub);
            }
            menu = menu.submenu(format!("More Models ({})", ask.models.len()), more);
        }
        menu = menu.separator();
        let name = ask.chosen_model().map(AgentModel::title).unwrap_or_else(|| "This model".into());
        match ask.efforts.get(&ask.model) {
            Some(options) if !options.values.is_empty() => {
                let current = ask.effort(&ask.model).map(|e| e.value.clone());
                menu = menu.item(PopupItem::new("effort", "Effort: faster ↔ more thorough").enabled(false));
                for o in &options.values {
                    menu = menu.item(PopupItem::new(format!("e:{}", o.value), o.name.clone()).checked(current.as_deref() == Some(&o.value)));
                }
            }
            Some(_) => menu = menu.item(PopupItem::new("effort", format!("{name} sets its own effort.")).enabled(false)),
            None if ask.model.is_empty() => {}
            None => menu = menu.item(PopupItem::new("effort", format!("Asking {} for its effort levels…", agent.name())).enabled(false)),
        }
        menu = menu.separator().item(PopupItem::new("refresh", "Refresh the List"));
    }
    menu
}

/// The seconds from `clock` until the first step of the spark at or after the next whole second.
fn until_next_second(clock: f64, elapsed: f64) -> f64 {
    let due = clock + 1.0 - elapsed.fract();
    // On a step of the spark: building the view restarts Rune's wait for the next one.
    (due / SPARK_STEP).ceil() * SPARK_STEP + 0.00001 - clock
}

/// When the seconds beside a working chat are next due, or `None` when none are on screen.
pub fn next_second(s: &App) -> Option<std::time::SystemTime> {
    let item = s.store.selected_id.as_ref()?;
    let (top, tall) = rune::memo::window_layout_with(&transcript_key(item), |[_, y, _, h]| (y, h))?;
    let on_screen = rune::memo::window_layout_with(ELAPSED, move |[_, y, _, h]| y + h > top && y < top + tall)?;
    let since = s.ask.chat(item).filter(|_| on_screen)?.turn_started?;
    let now = wall();
    Some(std::time::UNIX_EPOCH + std::time::Duration::try_from_secs_f64(now + until_next_second(s.now, (now - since).max(0.0))).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spark_shows_one_mark_at_any_moment() {
        let period = SPARK_PERIOD as f64;
        let mut offsets: Vec<f64> = (-60..=20).map(|us| us as f64 * 1e-6).collect();
        offsets.extend([-1e-3, -1e-9, 1e-9, 1e-3]);
        for start_s in [0.0_f64, 3_600.0, 86_400.0, 2_592_000.0] {
            let start = (start_s / period).floor() * period;
            for step in 0..40 {
                let boundary = start + step as f64 * SPARK_STEP;
                for &off in &offsets {
                    let t = boundary + off;
                    if t < 0.0 {
                        continue;
                    }
                    let ops: Vec<f32> = (0..SPARK.len()).map(|i| turn(i).sample(t)).collect();
                    let sum: f32 = ops.iter().sum();
                    assert!((sum - 1.0).abs() <= 0.02, "sum {sum} at t={t} step={step} off={off}");
                    let above = ops.iter().filter(|&&o| o > 0.51).count();
                    assert!(above <= 1, "{above} marks above 0.51 at t={t} step={step} off={off}: {ops:?}");
                    if off.abs() >= 1e-3 {
                        let showing = ops.iter().position(|&o| o > 0.51).expect("one mark showing");
                        let expected = if off < 0.0 { (step + SPARK.len() - 1) % SPARK.len() } else { step % SPARK.len() };
                        assert_eq!(showing, expected, "mark at t={t} step={step} off={off}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_long_model_list_makes_a_menu_rune_takes() {
        let mut roster = Roster::default();
        roster.models = (1..=14).map(|n| AgentModel { id: format!("claude-sonnet-{n}"), name: format!("Sonnet {n}"), detail: String::new() }).collect();
        roster.model = "claude-sonnet-3".into();
        roster.recent = vec!["claude-sonnet-7".into()];
        let menu = model_menu(AgentKind::Cursor, &roster);
        assert_eq!(crate::ui::popup::problem(&menu), None);
        for id in ["m:claude-sonnet-3", "all:claude-sonnet-3"] {
            assert!(menu.find(id).is_some_and(|item| item.is_checked()), "{id}");
            assert_eq!(picked_model(id), Some("claude-sonnet-3"));
        }
    }

    use crate::data::prefs::{self, Prefs};
    use rune::{ElementInfo, Env, Key, KeyEvent, Runtime};

    thread_local! {
        pub(super) static BUILT: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
        pub(super) static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn fresh(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        rt
    }

    fn window(scene: fn(&mut App)) -> Runtime<App> {
        let mut rt = fresh(scene);
        settle(&mut rt);
        rt
    }

    const BASE: f64 = 1_800_000_000.25;

    struct Clocks {
        origin: f64,
    }

    impl Clocks {
        fn new(rt: &mut Runtime<App>) -> Clocks {
            rt.set_wall_time(std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(BASE));
            let origin = BASE - rt.clock();
            crate::data::ask::set_wall(Some(origin + rt.clock()));
            Clocks { origin }
        }

        fn tick(&self, rt: &Runtime<App>, dt: f64) {
            crate::data::ask::set_wall(Some(self.origin + rt.clock() + dt));
        }

        fn update(&self, rt: &mut Runtime<App>, f: impl FnOnce(&mut App, &mut Tx)) {
            self.tick(rt, 0.0);
            rt.update(f);
        }

        fn frame(&self, rt: &mut Runtime<App>, dt: f64) -> bool {
            self.tick(rt, dt);
            rt.frame(dt)
        }

        fn step(&self, rt: &mut Runtime<App>, dt: f64) {
            self.tick(rt, dt);
            if rt.loop_step(dt).is_err() {
                rt.frame(dt);
            }
        }
    }

    impl Drop for Clocks {
        fn drop(&mut self) {
            crate::data::ask::set_wall(None);
        }
    }

    fn timed(scene: fn(&mut App)) -> (Runtime<App>, Clocks) {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        let clocks = Clocks::new(&mut rt);
        clocks.update(&mut rt, |s, _| scene(s));
        (rt, clocks)
    }

    fn elapsed_text(rt: &Runtime<App>) -> Option<String> {
        let els = rt.elements();
        let at = els.iter().position(|e| e.key.as_deref() == Some(ELAPSED))?;
        let row = &els[at];
        if let Some(t) = &row.text {
            return Some(t.clone());
        }
        let prefix = format!("{}/", row.path);
        els[at + 1..].iter().filter(|e| e.path.starts_with(&prefix)).find_map(|e| e.text.clone())
    }

    fn quiet(rt: &mut Runtime<App>, clocks: &Clocks, seconds: f64) -> (Vec<String>, u64) {
        let before = rt.stats.commits;
        let end = rt.clock() + seconds;
        let mut seen: Vec<String> = Vec::new();
        while rt.clock() < end {
            let left = end - rt.clock();
            let dt = if rt.animating() { 1.0 / 60.0 } else { rt.wake_deadline().map_or(1.0 / 60.0, |d| (d - rt.clock()).max(1.0 / 60.0)) };
            let dt = dt.min(left);
            if dt <= 0.0 {
                break;
            }
            clocks.step(rt, dt);
            if let Some(text) = elapsed_text(rt) {
                if seen.last() != Some(&text) {
                    seen.push(text);
                }
            }
        }
        (seen, rt.stats.commits - before)
    }

    fn sleep(rt: &mut Runtime<App>, seconds: f64) {
        let end = rt.clock() + seconds;
        while rt.clock() < end {
            let left = end - rt.clock();
            let dt = if rt.animating() { 1.0 / 60.0 } else { rt.wake_deadline().map_or(left, |d| (d - rt.clock()).max(1.0 / 60.0)) };
            if dt >= left {
                break;
            }
            if rt.loop_step(dt).is_err() {
                rt.frame(dt);
            }
        }
    }

    fn settle(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            if !rt.frame(1.0 / 60.0) {
                break;
            }
        }
    }

    fn keyed(rt: &Runtime<App>, starts: &str, ends: &str) -> Option<ElementInfo> {
        rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with(starts) && k.ends_with(ends)))
    }

    fn key_on(rt: &mut Runtime<App>, key: &str, with: Key) {
        let key = key.to_string();
        rt.update(move |_, tx| tx.focus(key.clone(), true));
        settle(rt);
        rt.key(KeyEvent::from(with));
        settle(rt);
    }

    #[test]
    fn a_drafted_comment_can_join_the_review_and_leads_when_one_is_under_way() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_comment);
        let labels = |rt: &Runtime<App>, key: &str| -> Vec<String> {
            rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with(key))).filter_map(|e| e.label.clone()).collect()
        };
        assert!(!labels(&rt, "hold-").is_empty() && labels(&rt, "hold-").iter().all(|l| l == "Add to Review"));
        assert!(labels(&rt, "post-").iter().all(|l| l == "Post Now"));
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let out = seen.clone();
        rt.update(move |s, _| {
            let item = s.store.selected().unwrap().clone();
            let (whole, waiting) = (ProposalTarget::Whole { missed: None }, ProposalTarget::Waiting);
            out.borrow_mut().push((card_action(s, &item, &whole), card_action(s, &item, &waiting)));
            let mut threads = s.store.discussions[&item.id].value().unwrap().as_ref().clone();
            threads.iter_mut().flat_map(|t| &mut t.notes).for_each(|n| n.pending = false);
            s.store.discussions.insert(item.id.clone(), crate::data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
            out.borrow_mut().push((card_action(s, &item, &whole), card_action(s, &item, &waiting)));
            let mut closed = item.clone();
            closed.state = "merged".into();
            out.borrow_mut().push((card_action(s, &closed, &whole), card_action(s, &closed, &waiting)));
        });
        settle(&mut rt);
        let seen = seen.borrow();
        assert_eq!(seen[0], (ReviewAction::AddToReview, ReviewAction::AddToReview));
        assert_eq!(seen[1], (ReviewAction::StartReview, ReviewAction::StartReview));
        assert_eq!(seen[2], (ReviewAction::PostOnly(None), ReviewAction::PostOnly(None)), "no review on a closed request");
        assert!(!labels(&rt, "hold-").is_empty() && labels(&rt, "hold-").iter().all(|l| l == "Start a Review"));
        assert!(labels(&rt, "post-").iter().all(|l| l == "Post"));
    }

    #[test]
    fn a_long_code_line_scrolls_sideways_in_its_block() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_chat);
        let line = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with("let rows ="))).expect("the long code line");
        let view = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.key.as_deref() == Some("scroll")
                    && e.rect[0] <= line.rect[0]
                    && e.rect[1] <= line.rect[1]
                    && e.rect[0] + e.rect[2] >= line.rect[0] + 1.0
                    && e.rect[1] + e.rect[3] >= line.rect[1] + 1.0
            })
            .expect("the code block's sideways viewport");
        assert!(line.rect[2] > view.rect[2], "the long line overflows its viewport");
        let (x, y) = (view.rect[0] + view.rect[2] / 2.0, view.rect[1] + view.rect[3] / 2.0);
        rt.wheel_event(rune::WheelEvent::new(-80.0, 0.0).at(x, y));
        settle(&mut rt);
        let after = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with("let rows ="))).expect("the long code line");
        assert!(after.rect[0] < line.rect[0] - 1.0, "the long line moves left inside its viewport: {} to {}", line.rect[0], after.rect[0]);
    }

    #[test]
    fn a_turns_steps_open_and_close_from_the_keyboard_and_say_which() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_chat);
        let head = keyed(&rt, "act-", "-trigger").expect("the first turn's steps");
        assert_eq!((head.role, head.expanded, head.focusable), ("button", Some(false), true));
        assert_eq!(head.label.as_deref(), Some("Thought for 52s, read job.rs, and searched the code"));
        let key = head.key.unwrap();
        key_on(&mut rt, &key, Key::Enter);
        assert_eq!(keyed(&rt, &key, "").and_then(|e| e.expanded), Some(true), "Return opens them");
        assert_eq!(rt.state.ask_open.len(), 1);
        assert!(rt.elements().iter().any(|e| e.role == "region" && e.label.as_deref() == head.label.as_deref()), "and they're the region it names");
        key_on(&mut rt, &key, Key::Text(" ".into()));
        assert_eq!(keyed(&rt, &key, "").and_then(|e| e.expanded), Some(false), "Space closes them");
        assert!(rt.state.ask_open.is_empty());
    }

    #[test]
    fn a_long_thought_shows_whole_and_folds_again_with_the_keyboard_kept_in_place() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_chat);
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let long = "The job now holds a cursor across batches. ".repeat(12);
            s.ask.insert_fixture(&id, None, vec![(EntryKind::Thought, &long, 3.0)], Phase::Working);
            let chat = s.ask.chat(&id).unwrap();
            let open: Vec<String> = chat.entries.iter().map(|e| format!("{}|{}", chat.id, e.id)).collect();
            s.ask_open.extend(open);
        });
        settle(&mut rt);
        let more = rt.elements().into_iter().find(|e| e.label.as_deref() == Some("Show all")).expect("a long thought offers the rest");
        assert_eq!((more.role, more.expanded, more.focusable, more.label.as_deref()), ("button", Some(false), true, Some("Show all")));
        let key = more.key.unwrap();
        key_on(&mut rt, &key, Key::Enter);
        let less = keyed(&rt, &key, "").expect("it stays where it was");
        assert_eq!((less.expanded, less.focused, less.label.as_deref()), (Some(true), true, Some("Show less")));
        key_on(&mut rt, &key, Key::Enter);
        assert_eq!(keyed(&rt, &key, "").and_then(|e| e.expanded), Some(false));
    }

    #[test]
    fn a_failure_is_said_aloud_and_offers_another_try() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_load_failed);
        let failure = keyed(&rt, "f-", "").expect("the answer that stopped");
        assert_eq!(failure.role, "alert");
        let again = keyed(&rt, "ask-retry", "").expect("a way to try again");
        assert_eq!((again.role, again.focusable, again.label.as_deref()), ("button", true, Some("Try Again")));
        let said = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with("Couldn’t load the conversation")));
        assert!(said.is_some());
        assert_eq!(rt.elements().iter().filter(|e| e.role == "alert").count(), 2);
    }

    const CLONE: &str = "/Users/robin/code/ledger";

    fn chat_key(rt: &Runtime<App>) -> String {
        format!("ask-transcript-{}", rt.state.store.selected_id.clone().unwrap())
    }

    fn scrolled(rt: &Runtime<App>) -> (f64, f64) {
        let key = chat_key(rt);
        (rt.scroll_offset_f64(&key).unwrap().1, rt.scroll_max_f64(&key).unwrap().1)
    }

    fn at_its_end(rt: &Runtime<App>) -> bool {
        rt.scroll_at_bottom(&chat_key(rt)) == Some(true)
    }

    fn ask(rt: &mut Runtime<App>) {
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let turn = vec![(EntryKind::Question, "Is the cursor safe if the job restarts?", 2.0), (EntryKind::Answer, "", 0.0)];
            s.ask.insert_fixture(&id, Some(CLONE.into()), turn, Phase::Working);
        });
        settle(rt);
    }

    fn say(rt: &mut Runtime<App>, more: &str) {
        let more = more.to_string();
        rt.update(move |s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.ask.chat_mut(&id).entries.last_mut().unwrap().text.push_str(&more);
        });
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
    }

    fn wheel(rt: &mut Runtime<App>, by: f32) {
        rt.wheel(1030.0, 400.0, by);
        settle(rt);
    }

    fn span(rt: &Runtime<App>, key: &str) -> Option<(f32, f32)> {
        keyed(rt, key, "").map(|e| (e.rect[1], e.rect[1] + e.rect[3]))
    }

    fn built() -> Vec<String> {
        BUILT.with(|built| std::mem::take(&mut *built.borrow_mut()))
    }

    #[test]
    fn a_long_chat_opens_at_its_end_and_follows_an_answer_as_it_arrives() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_long);
        assert!(at_its_end(&rt) && scrolled(&rt).1 > 1000.0, "{:?}", scrolled(&rt));
        ask(&mut rt);
        assert!(at_its_end(&rt), "the question asked shows");
        let before = scrolled(&rt).1;
        for _ in 0..40 {
            say(&mut rt, "The job writes its cursor after each batch, so a restart reads the batch again. ");
            assert!(at_its_end(&rt), "{:?}", scrolled(&rt));
        }
        assert!(scrolled(&rt).1 > before + 300.0, "the answer grew: {before} to {:?}", scrolled(&rt));
        let view = span(&rt, &chat_key(&rt)).unwrap();
        let answer = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("a-"))).last().unwrap();
        assert!((answer.rect[1] + answer.rect[3] - view.1).abs() <= 12.0, "{:?} in {view:?}", answer.rect);
    }

    #[test]
    fn a_reader_who_scrolled_up_stays_there_while_the_answer_arrives() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_long);
        wheel(&mut rt, 900.0);
        assert!(!at_its_end(&rt));
        let (was, _) = scrolled(&rt);
        let reading =
            rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("q-")) && e.rect[1] > 140.0).expect("a question in view");
        let (key, top) = (reading.key.clone().unwrap(), reading.rect[1]);
        ask(&mut rt);
        for _ in 0..40 {
            say(&mut rt, "The job writes its cursor after each batch, so a restart reads the batch again. ");
        }
        settle(&mut rt);
        assert!(!at_its_end(&rt));
        assert!((scrolled(&rt).0 - was).abs() < 0.01, "{was} became {:?}", scrolled(&rt));
        assert_eq!(span(&rt, &key).map(|at| at.0), Some(top), "what was being read hasn't moved");
        wheel(&mut rt, -100_000.0);
        assert!(at_its_end(&rt));
        say(&mut rt, "Nothing is skipped. ");
        assert!(at_its_end(&rt));
    }

    #[test]
    fn opening_a_turns_steps_keeps_the_chat_where_it_is() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_long);
        wheel(&mut rt, 900.0);
        let (was, _) = scrolled(&rt);
        let view = span(&rt, &chat_key(&rt)).unwrap();
        let head = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.key.as_deref().is_some_and(|k| k.starts_with("act-") && k.ends_with("-trigger")) && e.rect[1] > view.0 + 40.0 && e.rect[1] < view.1 - 40.0
            })
            .expect("a turn's steps in view");
        let (key, top) = (head.key.clone().unwrap(), head.rect[1]);
        let above =
            rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("q-")) && e.rect[1] < top).last().expect("its question");
        key_on(&mut rt, &key, Key::Enter);
        assert_eq!(keyed(&rt, &key, "").and_then(|e| e.expanded), Some(true));
        assert!((scrolled(&rt).0 - was).abs() < 0.01, "{was} became {:?}", scrolled(&rt));
        assert_eq!(span(&rt, &key).map(|at| at.0), Some(top), "the line pressed stays under the keys");
        assert_eq!(span(&rt, above.key.as_deref().unwrap()).map(|at| at.0), Some(above.rect[1]), "and so does what's above it");
        key_on(&mut rt, &key, Key::Enter);
        assert!((scrolled(&rt).0 - was).abs() < 0.01);
        assert_eq!(span(&rt, &key).map(|at| at.0), Some(top));

        wheel(&mut rt, -100_000.0);
        assert!(at_its_end(&rt));
        let last = rt
            .elements()
            .into_iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("act-") && k.ends_with("-trigger")))
            .last()
            .unwrap()
            .key
            .unwrap();
        key_on(&mut rt, &last, Key::Enter);
        assert_eq!(keyed(&rt, &last, "").and_then(|e| e.expanded), Some(true));
        assert!(at_its_end(&rt));
    }

    #[test]
    fn a_long_chat_has_the_same_height_however_it_is_read() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_long);
        let rows = |rt: &Runtime<App>| -> Vec<(String, f32, f32)> {
            let view = span(rt, &chat_key(rt)).unwrap();
            let is_row = |k: &str| k.starts_with("q-") || k.starts_with("a-");
            let shown = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(is_row) && e.rect[1] + e.rect[3] > view.0 && e.rect[1] < view.1);
            shown.map(|e| (e.key.clone().unwrap(), e.rect[1], e.rect[3])).collect()
        };
        let at_end = rows(&rt);
        assert!(!at_end.is_empty());
        for _ in 0..80 {
            wheel(&mut rt, 600.0);
        }
        assert_eq!(scrolled(&rt).0, 0.0);
        assert_eq!(span(&rt, "q-1").map(|at| at.0), span(&rt, &chat_key(&rt)).map(|view| view.0 + 16.0), "the first question under the chat's top edge");
        let whole = scrolled(&rt).1;
        for _ in 0..80 {
            wheel(&mut rt, -600.0);
        }
        assert!(at_its_end(&rt));
        assert!((scrolled(&rt).1 - whole).abs() < 0.05, "as tall read down as read up: {} and {whole}", scrolled(&rt).1);
        let back = rows(&rt);
        assert_eq!(back.len(), at_end.len());
        for (now, was) in back.iter().zip(&at_end) {
            assert!(now.0 == was.0 && now.2 == was.2 && (now.1 - was.1).abs() < 0.05, "{now:?} was {was:?}");
        }
    }

    fn drawn() -> Vec<String> {
        let mut keys = built();
        keys.sort();
        keys.dedup();
        keys
    }

    #[test]
    fn only_the_rows_near_the_view_are_built() {
        let _serial = crate::test_support::serial();
        built();
        let rt = window(crate::scene_ask_long);
        let chat = rt.state.ask.chat(rt.state.store.selected_id.as_deref().unwrap()).unwrap();
        let all = rows_of(&chat.entries);
        assert!(all.len() >= 180, "{}", all.len());
        let made = drawn();
        assert!(!made.is_empty() && made.len() <= 40, "{} of {} rows built: {made:?}", made.len(), all.len());
        assert!(made.contains(&all.last().unwrap().key()) && !made.contains(&all[0].key()));
        let questions = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("q-"))).count();
        assert!(questions > 0 && questions <= 15, "{questions} of 60 questions in the tree");
    }

    #[test]
    fn an_answers_selection_is_still_copied_after_reading_elsewhere() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_long);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        let command = |rt: &mut Runtime<App>, c: char| {
            rt.key(KeyEvent { key: Key::Command(c), mods: rune::Mods { cmd: true, ..Default::default() } });
            rt.frame(1.0 / 60.0);
        };
        let line = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with("In round 60 the place"))).expect("the last answer").rect;
        let (x, y) = (line[0] + 4.0, line[1] + 8.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        command(&mut rt, 'a');
        command(&mut rt, 'c');
        let whole = clipboard.text().expect("copying wrote the clipboard").to_string();
        assert!(whole.starts_with("In round 60 the place") && whole.contains("fail the job when they differ") && !whole.contains("round 59"), "{whole}");
        for _ in 0..12 {
            wheel(&mut rt, 600.0);
        }
        assert!(keyed(&rt, "a-291", "").is_none(), "the answer is out of the rows drawn");
        let copies = clipboard.revision();
        command(&mut rt, 'c');
        assert!(clipboard.revision() > copies, "copied from where it can't be seen");
        assert_eq!(clipboard.text().map(|text| text.to_string()), Some(whole.clone()));
        wheel(&mut rt, -100_000.0);
        let copies = clipboard.revision();
        command(&mut rt, 'c');
        assert!(clipboard.revision() > copies);
        assert_eq!(clipboard.text().map(|text| text.to_string()), Some(whole));
    }

    fn press(rt: &mut Runtime<App>, key: Key, shift: bool) {
        rt.key(KeyEvent { key, mods: rune::Mods { shift, ..Default::default() } });
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn at(rt: &Runtime<App>) -> (String, String) {
        let e = rt.elements().into_iter().find(|e| e.focused && !e.exiting).expect("something has focus");
        (e.key.unwrap_or_default(), e.path)
    }

    fn to_composer(rt: &mut Runtime<App>) {
        rt.update(|_, tx| tx.focus(COMPOSER_INPUT, true));
        settle(rt);
    }

    fn walk(rt: &mut Runtime<App>, back: bool) -> Vec<String> {
        to_composer(rt);
        let mut stops = Vec::new();
        for _ in 0..600 {
            press(rt, Key::Tab, back);
            let (key, path) = at(rt);
            if key == COMPOSER_INPUT || !path.contains("/ask/") {
                break;
            }
            stops.push(key);
        }
        stops
    }

    #[test]
    fn every_control_in_the_panel_is_a_tab_stop_that_return_presses() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_comment);
        assert_eq!(walk(&mut rt, false), ["ask-clone", "ask-model"]);
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.ask.chat_mut(&id).draft = rune::TextEdit::new("And if the job restarts?");
        });
        settle(&mut rt);
        assert_eq!(walk(&mut rt, false), ["ask-clone", "ask-model", "ask-send"]);
        let mut rt = window(crate::scene_ask_chat);
        assert_eq!(walk(&mut rt, false), ["ask-clone", "ask-model", "ask-send"]);
        assert_eq!(keyed(&rt, "ask-send", "").and_then(|e| e.label).as_deref(), Some("Stop"));
        let up = walk(&mut rt, true);
        let comment = up.iter().find(|k| k.starts_with("comment-")).expect("Comment under the answer").clone();
        assert!(up.iter().any(|k| k.starts_with("copy-answer-")), "{up:?}");
        assert_eq!(up[up.len() - 3..], ["ask-close", "ask-new", "ask-agent"], "{up:?}");
        for key in ["ask-agent", "ask-clone", "ask-model", "ask-send", comment.as_str()] {
            let stop = keyed(&rt, key, "").unwrap_or_else(|| panic!("no {key}"));
            assert_eq!((stop.role, stop.focusable), ("button", true), "{key}");
        }
        let id = rt.state.store.selected_id.clone().unwrap();
        assert!(rt.state.draft(&DraftKey::Comment(id.clone())).is_none_or(|d| d.text.is_empty()));
        key_on(&mut rt, &comment, Key::Enter);
        assert!(rt.state.draft(&DraftKey::Comment(id)).is_some_and(|d| !d.text.is_empty()));
    }

    #[test]
    fn the_greetings_suggestions_and_an_attachment_are_tab_stops() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask);
        let stops = walk(&mut rt, false);
        assert_eq!(stops[..2], ["ask-clone", "ask-model"], "{stops:?}");
        assert_eq!(stops.iter().filter(|k| k.starts_with("suggest-")).count(), SUGGESTIONS.len(), "{stops:?}");

        let mut rt = window(crate::scene_ask_review);
        let id = rt.state.store.selected_id.clone().unwrap();
        assert!(rt.state.ask.chat(&id).is_some_and(|c| c.attachment.is_some()));
        assert_eq!(walk(&mut rt, true)[0], "ask-attachment");
        key_on(&mut rt, "ask-attachment", Key::Enter);
        assert!(rt.state.ask.chat(&id).is_some_and(|c| c.attachment.is_none()));
        assert_eq!(at(&rt).0, COMPOSER_INPUT, "and the keyboard is back in the box");
    }

    #[test]
    fn tab_walks_a_long_chat_through_the_rows_not_built_yet() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_long);
        assert!(keyed(&rt, "q-1", "").is_none(), "the chat opens at its end, its first rows unbuilt");
        let up = walk(&mut rt, true);
        let steps = up.iter().filter(|k| k.starts_with("act-")).count();
        let copies = up.iter().filter(|k| k.starts_with("copy-answer-")).count();
        assert_eq!((steps, copies), (60, 60), "{up:?}");
        assert_eq!(up[up.len() - 3..], ["ask-close", "ask-new", "ask-agent"]);
        let first = up.iter().position(|k| k == "ask-close").unwrap();
        assert!(up[..first].iter().all(|k| !k.starts_with("ask-")), "it never left the chat on the way: {up:?}");
        key_on(&mut rt, "ask-close", Key::Tab);
        let mut down = vec![at(&rt).0];
        for _ in 0..600 {
            press(&mut rt, Key::Tab, false);
            let (key, _) = at(&rt);
            if key == COMPOSER_INPUT {
                break;
            }
            down.push(key);
        }
        let mut back = up[..first].to_vec();
        back.reverse();
        assert_eq!(down, back);
        assert!(at_its_end(&rt) || scrolled(&rt).1 - scrolled(&rt).0 < 40.0, "{:?}", scrolled(&rt));
    }

    #[test]
    fn the_word_copy_copies_as_its_icon_does() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_comment);
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        let word = keyed(&rt, "copy-word-", "").expect("the word").rect;
        let icon = keyed(&rt, "copy-answer-", "").unwrap().rect;
        assert!(word[0] >= icon[0] + icon[2] && word[3] == icon[3], "beside the icon, as tall: {word:?} {icon:?}");
        let (x, y) = (word[0] + word[2] / 2.0, word[1] + word[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(&mut rt);
        assert!(clipboard.text().is_some_and(|t| t.to_string().starts_with("One on the cursor")), "{:?}", clipboard.text().map(|t| t.to_string()));
        assert_eq!(keyed(&rt, "copy-answer-", "").and_then(|e| e.accessible_name).as_deref(), Some("Copied"), "and the icon says so");
    }

    fn labels(rt: &Runtime<App>, key: &str) -> Vec<String> {
        rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with(key))).filter_map(|e| e.label.clone()).collect()
    }

    fn nothing_pending(rt: &mut Runtime<App>) {
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let mut threads = s.store.discussions[&id].value().unwrap().as_ref().clone();
            threads.iter_mut().flat_map(|t| &mut t.notes).for_each(|n| n.pending = false);
            s.store.discussions.insert(id, crate::data::store::Loadable::Loaded(std::rc::Rc::new(threads)));
        });
        settle(rt);
    }

    #[test]
    fn a_drafted_comment_offers_what_a_comment_box_does_on_my_own_request_too() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_comment);
        nothing_pending(&mut rt);
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let out = seen.clone();
        rt.update(move |s, _| {
            let theirs = s.store.selected().unwrap().clone();
            let mine = s.store.mine().iter().find(|m| m.is_open()).unwrap().clone();
            assert!(s.store.is_mine(&mine) && !s.store.is_mine(&theirs));
            assert!(!crate::ui::detail::offers_review(s, &mine), "nothing pending on my own: its bar has no Review");
            for item in [theirs, mine] {
                let line = card_action(s, &item, &ProposalTarget::Waiting);
                let box_says = crate::ui::detail::review_action(s, &DraftKey::Line(item.id.clone(), "src/export/job.rs".into(), 3));
                out.borrow_mut().push((line, box_says));
            }
        });
        for (card, comment_box) in seen.borrow().iter() {
            assert_eq!((card, comment_box), (&ReviewAction::StartReview, &ReviewAction::StartReview));
        }
    }

    #[test]
    fn the_chat_is_read_once_for_an_answer_however_many_comments_it_drafts() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask);
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let answer = "```comment src/a.rs:1\nUse the cursor.\n```\n".repeat(40);
            s.ask.insert_fixture(&id, None, vec![(EntryKind::Answer, &answer, 1.0)], Phase::Idle);
        });
        built();
        LOOKED.set(0);
        settle(&mut rt);
        let (rows, looked) = (built().len(), LOOKED.get());
        assert!(looked > 0 && looked <= rows, "{looked} times for {rows} rows built");
    }

    #[test]
    fn only_the_first_card_still_to_post_leads_and_start_a_review_says_what_it_starts() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_comment);
        let cards: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).filter(|k| k.starts_with("hold-")).map(|k| k[5..].to_string()).collect();
        assert_eq!(cards.len(), 2);
        let first = |rt: &Runtime<App>| {
            let s = &rt.state;
            let id = s.store.selected_id.clone().unwrap();
            first_unposted(s, s.ask.chat(&id).unwrap(), &id)
        };
        assert_eq!(first(&rt).as_deref(), Some(cards[0].as_str()));
        let fills = |key: &str| -> Vec<rune::Color> {
            rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with(key))).map(|e| e.fill).collect()
        };
        let (add, post) = (fills("hold-"), fills("post-"));
        assert!(add[0] != add[1] && add[1] == post[1] && post[0] == post[1], "one filled button, the rest neutral: {add:?} {post:?}");
        let held = cards[0].clone();
        rt.update(move |s, _| {
            s.proposal_states.insert(held.clone(), ProposalState::Held);
        });
        settle(&mut rt);
        assert_eq!(first(&rt).as_deref(), Some(cards[1].as_str()));

        let tip = |rt: &Runtime<App>| keyed(rt, "hold-", "").and_then(|e| e.help).unwrap_or_default();
        assert_eq!(tip(&rt), "Add this comment to your pending review on GitLab. It posts when you finish the review.");
        nothing_pending(&mut rt);
        assert_eq!(labels(&rt, "hold-"), ["Start a Review"]);
        assert_eq!(tip(&rt), "Start a review on GitLab with this comment. It posts when you finish the review.");
    }

    #[test]
    fn a_drafted_comments_field_takes_the_caret_and_escape_keeps_what_was_typed() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask_comment);
        let card = keyed(&rt, "hold-", "").and_then(|e| e.key).unwrap()[5..].to_string();
        key_on(&mut rt, &format!("edit-{card}"), Key::Enter);
        assert!(rt.state.proposal_editing.contains(&card));
        let (_, path) = at(&rt);
        assert!(path.contains("/#!proposal-edit-") && path.ends_with("/input"), "the caret is in the field: {path}");
        assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.ends_with("to add to your review · esc to finish"))));
        rt.key(KeyEvent::from(Key::Text("!".into())));
        settle(&mut rt);
        let mut typed = rt.state.proposal_edits[&card].text.clone();
        assert!(typed.contains('!'), "{typed}");
        rt.key(KeyEvent::from(Key::Enter));
        settle(&mut rt);
        let before = std::mem::replace(&mut typed, rt.state.proposal_edits[&card].text.clone());
        assert_eq!(typed.matches('\n').count(), before.matches('\n').count() + 1, "Return is a new line: {typed}");
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);
        assert!(!rt.state.proposal_editing.contains(&card), "Escape ends the editing");
        assert_eq!(rt.state.proposal_edits[&card].text, typed, "with the text kept");
        assert_eq!(at(&rt).0, format!("edit-{card}"), "and the keyboard on Edit, where the field was opened");
        assert!(rt.state.ask_visible, "the panel stays");

        key_on(&mut rt, &format!("edit-{card}"), Key::Enter);
        rt.key(KeyEvent { key: Key::Enter, mods: rune::Mods { cmd: true, ..Default::default() } });
        settle(&mut rt);
        let sent = rt.state.proposal_states.get(&card).copied();
        assert!(matches!(sent, Some(ProposalState::Holding | ProposalState::Failed)), "{sent:?}");
        assert!(!rt.state.proposal_editing.contains(&card));
    }

    fn step(kind: &str, text: &str) -> Entry {
        Entry { id: 1, kind: EntryKind::Tool { kind: kind.into(), done: None }, text: text.into(), tool_id: None, started: 0.0, finished: 0.0 }
    }

    #[test]
    fn escape_closes_the_ask_panel_and_keeps_the_draft() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_ask);
        let id = rt.state.store.selected_id.clone().unwrap();
        rt.update(|s, tx| {
            s.ask.chat_mut(&id).draft = rune::TextEdit::new("Half a question");
            focus_composer(tx);
        });
        settle(&mut rt);
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);
        assert!(!rt.state.ask_visible, "Escape closes the panel");
        assert_eq!(rt.state.ask.chat(&id).unwrap().draft.text, "Half a question", "and keeps what was typed");
        let tree = rt.accessibility_tree();
        let toggle = tree.nodes.iter().map(|(_, n)| n).find(|n| n.author_id() == Some("ask-toggle")).expect("the header toggle");
        assert_eq!(toggle.is_selected(), None, "closed Ask is not selected");

        let mut rt = window(crate::scene_ask);
        rt.update(|_, tx| tx.focus("ask-close", true));
        settle(&mut rt);
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);
        assert!(!rt.state.ask_visible, "Escape closes it from a control inside too");

        let mut rt = window(crate::scene_ask_chat);
        rt.update(|_, tx| focus_composer(tx));
        settle(&mut rt);
        rt.key(KeyEvent::from(Key::Escape));
        settle(&mut rt);
        assert!(rt.state.ask_visible, "a working agent is stopped, not hidden");
    }

    #[test]
    fn the_ask_panel_announces_its_toggle_and_does_not_wrap_its_box_in_a_button() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_ask);
        let field = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("ask-field")).expect("the composer box");
        assert_eq!(field.role, "group");
        let tree = rt.accessibility_tree();
        let toggle = tree.nodes.iter().map(|(_, n)| n).find(|n| n.author_id() == Some("ask-toggle")).expect("the header toggle");
        assert_eq!(toggle.is_selected(), Some(true));
    }

    #[test]
    fn a_running_command_is_named_once() {
        let label = |kind: &str, text: &str| live_label(&[&step(kind, text)]);
        assert_eq!(label("execute", "Run cargo test"), "Running cargo test");
        assert_eq!(label("execute", "cargo test --test hooks"), "Running cargo test --test hooks");
        assert_eq!(label("execute", "cd app &&\ncargo build"), "Running cd app &&");
        assert_eq!(summary(&[&step("execute", "cargo test"), &step("other", "Read a command's output")]), "Ran 1 command and used 1 tool");
    }

    #[test]
    fn moving_the_mouse_while_an_agent_works_leaves_no_timers_behind() {
        let _serial = crate::test_support::serial();
        let mut rt = fresh(crate::scene_ask_chat);
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
        for i in 0..120 {
            rt.pointer_move(700.0 + (i % 7) as f32, 400.0 + (i % 5) as f32);
            rt.frame(1.0 / 60.0);
        }
        let before = rt.stats.commits;
        sleep(&mut rt, 5.0);
        let rose = rt.stats.commits - before;
        assert!(rose <= 10, "{rose} rebuilds in 5 s with no timers");
    }

    #[test]
    fn the_spark_shows_one_glyph_at_a_time_in_order() {
        let _serial = crate::test_support::serial();
        let mut rt = fresh(crate::scene_ask_chat);
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..144 {
            rt.frame(1.0 / 60.0);
            let visible: Vec<String> = rt
                .elements()
                .into_iter()
                .filter(|e| e.path.contains("ask") && e.opacity > 0.5)
                .filter_map(|e| e.text)
                .filter(|t| SPARK.contains(&t.as_str()))
                .collect();
            assert_eq!(visible.len(), 1, "one glyph at {:.3}s: {visible:?}", rt.clock());
            if seen.last() != Some(&visible[0]) {
                seen.push(visible[0].clone());
            }
        }
        assert!(seen.len() >= SPARK.len(), "a full cycle: {seen:?}");
        for (i, glyph) in seen.iter().enumerate() {
            assert_eq!(glyph, SPARK[i % SPARK.len()], "glyph {i} in {seen:?}");
        }
    }

    #[test]
    fn the_next_second_falls_on_a_step_of_the_spark() {
        for clock in [0.0, 0.05, 1.234, 3_600.7, 864_000.3] {
            for elapsed in [0.0, 0.25, 0.999, 7.5, 600.01] {
                let w = until_next_second(clock, elapsed);
                let left = 1.0 - elapsed.fract();
                assert!(w >= left, "w {w} < left {left} at clock {clock} elapsed {elapsed}");
                assert!(w <= left + SPARK_STEP + 0.0001, "w {w} > left + step at clock {clock} elapsed {elapsed}");
                let pos = ((clock + w) / SPARK_STEP).fract() * SPARK_STEP;
                assert!(pos >= 0.0 && pos <= 0.0001, "pos {pos} at clock {clock} elapsed {elapsed}");
            }
        }
    }

    #[test]
    fn a_finished_answer_asks_for_no_more_wakes() {
        let _serial = crate::test_support::serial();
        let mut rt = fresh(crate::scene_ask_chat);
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.ask.chat_mut(&id).phase = Phase::Idle;
        });
        settle(&mut rt);
        let before = rt.stats.commits;
        sleep(&mut rt, 5.0);
        assert_eq!(rt.stats.commits, before, "no commits after the answer finished");

        rt.update(|s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let chat = s.ask.chat_mut(&id);
            chat.phase = Phase::Working;
            chat.turn_started = Some(wall() - 7.0);
            s.ask_visible = false;
        });
        settle(&mut rt);
        let before = rt.stats.commits;
        sleep(&mut rt, 5.0);
        assert_eq!(rt.stats.commits, before, "no commits while the panel is hidden");
    }

    fn working_row_scene(s: &mut App) {
        crate::scene_ask(s);
        let id = s.store.selected_id.clone().unwrap();
        s.ask.insert_fixture(&id, None, vec![], Phase::Working);
    }

    fn seconds_move_on(scene: fn(&mut App), reduced: bool) -> Result<(), String> {
        let (mut rt, clocks) = timed(scene);
        if reduced {
            rt.set_system_reduced_motion(true);
        }
        let (seen, commits) = quiet(&mut rt, &clocks, 5.0);
        if seen.len() != 5 {
            return Err(format!("expected five seconds, got {seen:?}"));
        }
        let secs: Vec<u64> =
            seen.iter().map(|s| s.strip_suffix("s ·").and_then(|n| n.parse().ok()).ok_or_else(|| format!("bad label {s:?}"))).collect::<Result<_, _>>()?;
        if !secs.windows(2).all(|w| w[1] == w[0] + 1) {
            return Err(format!("not consecutive: {seen:?}"));
        }
        if !(5..=6).contains(&commits) {
            return Err(format!("{commits} commits, wanted 5 or 6"));
        }
        Ok(())
    }

    #[test]
    fn the_seconds_move_on_by_themselves() {
        let _serial = crate::test_support::serial();
        let normal = seconds_move_on(working_row_scene, false);
        let reduced = seconds_move_on(working_row_scene, true);
        assert!(normal.is_ok() && reduced.is_ok(), "normal: {:?}, reduced: {:?}", normal.err(), reduced.err());
    }

    #[test]
    fn the_seconds_beside_a_running_step_move_on() {
        let _serial = crate::test_support::serial();
        let normal = seconds_move_on(crate::scene_ask_chat, false);
        let reduced = seconds_move_on(crate::scene_ask_chat, true);
        assert!(normal.is_ok() && reduced.is_ok(), "normal: {:?}, reduced: {:?}", normal.err(), reduced.err());
    }

    #[test]
    fn a_streaming_answer_asks_for_no_wake() {
        let _serial = crate::test_support::serial();
        let (mut rt, clocks) = timed(crate::scene_ask);
        clocks.update(&mut rt, |s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.ask.insert_fixture(
                &id,
                None,
                vec![(EntryKind::Question, "What could break?", 60.0), (EntryKind::Answer, "Two places deserve a look first.", 20.0)],
                Phase::Working,
            );
        });
        clocks.frame(&mut rt, 1.0 / 60.0);
        let (seen, commits) = quiet(&mut rt, &clocks, 5.0);
        assert!(seen.is_empty(), "{seen:?}");
        assert_eq!(commits, 0, "{commits} commits");
        let els = rt.elements();
        assert!(!els.iter().any(|e| e.key.as_deref() == Some(ELAPSED)));
        assert!(els.iter().any(|e| e.path.contains("ask") && e.opacity > 0.5 && e.text.as_deref().is_some_and(|t| SPARK.contains(&t))));
    }

    #[test]
    fn seconds_scrolled_out_of_view_ask_for_no_wake() {
        let _serial = crate::test_support::serial();
        let (mut rt, clocks) = timed(crate::scene_ask_long);
        clocks.update(&mut rt, |s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.ask.insert_fixture(&id, Some(CLONE.into()), vec![(EntryKind::Question, "Is the cursor safe?", 6.0)], Phase::Working);
        });
        let (seen, commits) = quiet(&mut rt, &clocks, 5.0);
        assert!(seen.len() >= 5 && (4..=8).contains(&commits), "{seen:?}, {commits} commits");
        let wheel_timed = |rt: &mut Runtime<App>, clocks: &Clocks, by: f32| {
            rt.wheel(1030.0, 400.0, by);
            for _ in 0..60 {
                if !clocks.frame(rt, 1.0 / 60.0) {
                    break;
                }
            }
        };
        wheel_timed(&mut rt, &clocks, 900.0);
        let (seen, commits) = quiet(&mut rt, &clocks, 5.0);
        assert_eq!(commits, 0, "{commits} commits while scrolled up: {seen:?}");
        wheel_timed(&mut rt, &clocks, -100_000.0);
        let id = rt.state.store.selected_id.clone().unwrap();
        let since = rt.state.ask.chat(&id).unwrap().turn_started.unwrap();
        let current = format!("{}s ·", (crate::data::ask::wall() - since).max(0.0).floor() as u64);
        let now = elapsed_text(&rt).expect("the seconds are back");
        assert_eq!(now, current, "shows the current second straight away");
        let (seen, commits) = quiet(&mut rt, &clocks, 1.5);
        assert!(!seen.is_empty() && commits >= 1, "{seen:?}, {commits} commits after scrolling back");
    }

    #[test]
    fn seconds_start_with_the_turn_and_stop_with_it() {
        let _serial = crate::test_support::serial();
        let (mut rt, clocks) = timed(working_row_scene);
        clocks.update(&mut rt, |s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.ask.chat_mut(&id).turn_started = None;
        });
        clocks.frame(&mut rt, 1.0 / 60.0);
        let (seen, commits) = quiet(&mut rt, &clocks, 5.0);
        assert!(seen.is_empty() && commits == 0, "no turn_started: {seen:?}, {commits} commits");

        clocks.update(&mut rt, |s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let chat = s.ask.chat_mut(&id);
            chat.turn_started = Some(wall() - 7.0);
            chat.reopening = true;
        });
        clocks.frame(&mut rt, 1.0 / 60.0);
        let (seen, commits) = quiet(&mut rt, &clocks, 5.0);
        assert!(seen.is_empty() && commits == 0, "reopening: {seen:?}, {commits} commits");

        clocks.update(&mut rt, |s, _| {
            let id = s.store.selected_id.clone().unwrap();
            let chat = s.ask.chat_mut(&id);
            chat.reopening = false;
            chat.turn_started = Some(wall() - 7.0);
        });
        clocks.frame(&mut rt, 1.0 / 60.0);
        let (seen, commits) = quiet(&mut rt, &clocks, 5.0);
        assert!(seen.len() >= 4 && commits >= 4, "turn_started: {seen:?}, {commits} commits");

        clocks.update(&mut rt, |s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.ask.chat_mut(&id).phase = Phase::Idle;
        });
        clocks.frame(&mut rt, 1.0 / 60.0);
        let (seen, commits) = quiet(&mut rt, &clocks, 5.0);
        assert!(seen.is_empty() && commits == 0, "phase Idle: {seen:?}, {commits} commits");

        clocks.update(&mut rt, |s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.ask.chat_mut(&id).phase = Phase::Working;
        });
        clocks.frame(&mut rt, 1.0 / 60.0);
        let back = rt.state.store.selected_id.clone().unwrap();
        let other = rt.state.store.open().iter().find(|m| m.id != back).unwrap().id.clone();
        clocks.update(&mut rt, move |s, _| s.store.select(Some(other)));
        clocks.frame(&mut rt, 1.0 / 60.0);
        clocks.update(&mut rt, move |s, _| s.store.select(Some(back)));
        clocks.frame(&mut rt, 1.0 / 60.0);
        let (seen, commits) = quiet(&mut rt, &clocks, 5.0);
        assert!(seen.len() >= 4 && commits >= 4, "after switching back: {seen:?}, {commits} commits");
    }

    fn setup_models_fail(rt: &mut Runtime<App>, clocks: &Clocks) {
        clocks.update(rt, |s, _| {
            let id = s.store.selected_id.clone().unwrap();
            s.ask.offline = false;
            s.ask_visible = true;
            s.ask.insert_fixture(&id, None, vec![], Phase::Idle);
            prefs::update(|p| p.agent_path = "/nowhere/agent".into());
        });
    }

    fn loads(rt: &mut Runtime<App>, clocks: &Clocks, seconds: f64) -> Vec<f64> {
        let agent = AgentKind::Cursor;
        let end = rt.clock() + seconds;
        let mut times = Vec::new();
        loop {
            if rt.state.ask.roster(agent).loading {
                times.push(rt.clock());
                while rt.state.ask.roster(agent).loading {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    clocks.frame(rt, 0.0);
                }
            }
            if rt.clock() >= end {
                break;
            }
            clocks.frame(rt, 1.0 / 60.0);
            if rt.state.ask.roster(agent).loading {
                continue;
            }
            let left = end - rt.clock();
            if left <= 0.0 {
                break;
            }
            let dt = match rt.wake_deadline() {
                Some(d) => (d - rt.clock()).max(1.0 / 60.0).min(left),
                None => left,
            };
            clocks.frame(rt, dt);
        }
        times
    }

    #[test]
    fn models_that_wont_load_are_asked_for_less_and_less_often() {
        let _serial = crate::test_support::serial();
        let (mut rt, clocks) = timed(crate::scene_to_review);
        setup_models_fail(&mut rt, &clocks);
        let times = loads(&mut rt, &clocks, 200.0);
        let gaps: Vec<i64> = times.windows(2).map(|w| (w[1] - w[0]).round() as i64).collect();
        assert_eq!(gaps, [2, 4, 8, 16, 32, 60, 60], "{times:?}");
        clocks.update(&mut rt, |s, _| {
            s.ask.load_models(AgentKind::Cursor, true);
            assert!(s.ask.roster(AgentKind::Cursor).loading, "Try Again doesn’t wait its turn");
        });
        assert_eq!(loads(&mut rt, &clocks, 0.0).len(), 1, "it lands while this test still holds the settings");
    }

    #[test]
    fn asking_for_the_models_tries_at_once_and_starts_the_waits_again() {
        let _serial = crate::test_support::serial();
        let actions: [fn(&mut App, &mut Tx); 3] = [
            |s, tx| {
                let id = s.store.selected_id.clone().unwrap();
                open_model_menu(s, tx, &id);
            },
            |s, _| {
                s.set_ask_visible(false);
                s.set_ask_visible(true);
            },
            |s, _| s.ask.choose_agent(AgentKind::Cursor, None),
        ];
        for (i, action) in actions.into_iter().enumerate() {
            let (mut rt, clocks) = timed(crate::scene_to_review);
            setup_models_fail(&mut rt, &clocks);
            let before = loads(&mut rt, &clocks, 40.0);
            let at = rt.clock();
            clocks.update(&mut rt, action);
            let after = loads(&mut rt, &clocks, 8.0);
            assert!(after.first().is_some_and(|t| *t <= at + 1.0 / 60.0 + 1e-6), "action {i}: {before:?} then {after:?}");
            let gaps: Vec<i64> = after.windows(2).map(|w| (w[1] - w[0]).round() as i64).collect();
            assert_eq!(gaps, [2, 4], "action {i}: {after:?}");
        }
    }

    #[test]
    fn declined_calls_arent_counted_as_done() {
        let call = |kind: &str, id: &str| Entry { tool_id: Some(id.into()), ..step(kind, "Edit /etc/hosts") };
        let declined = Entry { kind: EntryKind::Declined, text: "Declined a change outside this folder".into(), ..call("edit", "t1") };
        let ran = [call("edit", "t1"), declined, call("edit", "t2"), call("execute", "t3")];
        assert_eq!(summary(&ran.iter().collect::<Vec<_>>()), "Made 1 change, ran 1 command, and declined 1 request");
    }
}
