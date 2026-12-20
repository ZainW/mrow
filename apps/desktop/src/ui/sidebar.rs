//! The queue: the account, the three modes, the filter and the rows, grouped by when each
//! review was asked for.

use std::rc::Rc;

use rune::{El, GrowthSpec, Key, KeyEvent, PointerPress, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::headless::listbox::aria_option;
use rune_kit::list_nav::{self, NavAction, NavPolicy, NavStep};
use rune_kit::{Kit, Skeleton, TextInput};

use crate::app::App;
use crate::data::forge::Forge;
use crate::data::models::{Date, MergeRequest, PipelineStatus, ReviewState};
use crate::data::prefs::{self, Appearance};
use crate::data::snooze;
use crate::data::store::{QueueMode, Store};
use crate::ui::components::{
    Chrome, ChromeButton, avatar, forge_mark, forge_mark_quiet, long_date, message, pipeline_dot, reach, short_time, state_color, state_icon,
};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{CHROME_HEIGHT, MEDIUM, Pal, SEMIBOLD, mono, ui};
use crate::ui::tips::{self, Tip, Tipped};
use crate::ui::{actions, menus};

/// The list's key: it holds the keyboard while the keys move through its rows.
const LIST: &str = "queue";
/// The keys on the face of the queue's filter.
const FILTER_KEYS: &str = "filter-keys";
/// How tall the list takes a row to be before it's measured, and how tall each row of the outline
/// a first load draws is: the list is as long either way, and a page of it as many rows.
const ROW_HEIGHT: f32 = 68.0;
/// The rows a first load outlines.
const OUTLINED: usize = 6;

/// A line in the list: a section's title, a merge request, or a line of the snoozed fold.
enum Line {
    Header(&'static str),
    /// A request, whether it's selected, whether it's unread, and when it came back (and
    /// whether I moved it), for those in "Changes came in".
    Item(MergeRequest, bool, bool, Option<(Date, bool)>),
    Fold(Fold),
}

pub fn sidebar(s: &App, p: &Pal, k: &Kit, dark: bool) -> El {
    let store = &s.store;
    let mut c = col().key("sidebar").w(s.sidebar_shown()).h_full().min_h(0.0).fill(p.chrome);
    // Before any account works the card says what's missing and has the one button that looks
    // again. The sidebar has no list to filter, sort or count, so it shows none of those: only
    // whose account this would be, and the footer.
    if crate::data::first_run::rows(store).is_some() {
        let top = row().key("account-bar").w_full().center_y().child(account_head(store, p));
        return c
            .child(el().px(8.0).pt(2.0).pb(6.0).child(top))
            .child(el().key(LIST).grow(1.0).min_h(0.0).w_full())
            .child(crate::ui::components::rule(p))
            .child(footer(s, p, dark));
    }
    let top = row().key("account-bar").w_full().gap(2.0).center_y().child(account_switcher(store, p)).child(crate::ui::inbox::bell(s, p));
    c = c.child(el().px(8.0).pt(2.0).pb(6.0).child(top));
    c = c.child(mode_bar(s, p));
    let oldest = prefs::read(|p| p.oldest_first);
    // Mine is all one author, sorted by whose move it is: it filters by standing instead.
    let mine = store.mode == QueueMode::Mine;
    let mut filter_row = row().key("filter-row").gap(FILTER_GAP).pl(FILTER_INSET).pr(FILTER_END).pt(10.0).center_y().child(filter_box(s, p, k, filter_room(s)));
    if mine {
        c = c.child(filter_row.pr(FILTER_INSET)).child(el().px(10.0).pt(8.0).child(crate::ui::mine::filters(store, p)));
    } else {
        filter_row = filter_row.child(author_menu(store, p)).child(
            ChromeButton::new("sort", if oldest { "Oldest first. Click for newest first" } else { "Newest first. Click for oldest first" })
                .icon(if oldest { &I::SORT_UP } else { &I::SORT_DOWN }, 13.0)
                .on(oldest)
                .build(p)
                .on_press(|_: &mut App| prefs::update(|p| p.oldest_first = !p.oldest_first)),
        );
        c = c.child(filter_row);
        if let Some(name) = selected_author(store) {
            c = c.child(el().px(10.0).pt(8.0).child(author_chip(s, p, &name)));
        }
    }
    c = c.child(list(s, p, k));
    // The list scrolls under a hairline, so a row cut off by the footer reads as cut, not as clipped.
    c.child(crate::ui::components::rule(p)).child(footer(s, p, dark))
}

/// How the switcher's head names an account under "All accounts": its name on it, and a word
/// for one that couldn't be reached, whose rows are as the last fetch left them.
fn account_words(store: &Store, forge: Forge) -> String {
    let who = store.me_of(forge).map_or_else(|| forge.name().to_string(), |me| format!("@{}", me.username));
    if is_down(store, forge) { format!("{who} offline") } else { who }
}

/// The accounts under "All accounts": those that couldn't be reached, then the rest. The one
/// that's down comes first, where a narrow sidebar never cuts it.
fn accounts_down_and_up(store: &Store) -> (Vec<Forge>, Vec<Forge>) {
    store.forges().into_iter().partition(|f| is_down(store, *f))
}

/// Whether an account couldn't be reached. One whose forge asked Mrow to slow down isn't down:
/// the footer says what it asked, on a line of its own.
fn is_down(store: &Store, forge: Forge) -> bool {
    store.is_offline(forge) && store.accounts.get(&forge).and_then(|a| a.error.as_deref()).is_some_and(|error| !crate::data::limits::is_slow_down(error))
}

/// What the switcher's head says under "All accounts", in one breath.
pub fn combined_subtitle(store: &Store) -> String {
    let (down, up) = accounts_down_and_up(store);
    down.into_iter().chain(up).map(|f| account_words(store, f)).collect::<Vec<_>>().join(" · ")
}

/// What the account button holds beside its names: its padding, the accounts' marks, the
/// chevron and the gaps between them.
const ACCOUNT_AROUND_NAMES: f32 = 2.0 * 8.0 + 20.0 + 10.0 + 3.0 * 8.0;
/// The least room worth giving the accounts that answered, after one that's down: a word's start.
const UP_ROOM: f32 = 28.0;

/// The line under the account's name. Always there, so the name doesn't move when a first load
/// lands and brings the username.
fn account_subtitle(store: &Store, p: &Pal) -> El {
    let font = ui(12.0, 400.0);
    let line = |words: String, color: rune::Color| text(words).font(font).color(color).single_line();
    if store.combined() {
        // Only the account that's down is red; the one that answered is as quiet as ever.
        let (down, up) = accounts_down_and_up(store);
        let words = |forges: &[Forge]| forges.iter().map(|f| account_words(store, *f)).collect::<Vec<_>>().join(" · ");
        let mut parts = row().gap(4.0).center_y();
        if !down.is_empty() {
            parts = parts.child(line(words(&down), p.red));
        }
        // The account that answered fades out where the room ends. With too little left for a
        // word of it, it and its dot go: a narrow sidebar ended the line in a stray "· (".
        let measure = |words: &str| rune::text::measure(words, &[], font, None).0;
        let room = rune::memo::layout_with("account", |[_, _, w, _]| w).map(|w| w - ACCOUNT_AROUND_NAMES);
        let fits = down.is_empty() || room.is_none_or(|room| room - measure(&words(&down)) - measure("·") - 2.0 * 4.0 >= UP_ROOM);
        if !down.is_empty() && !up.is_empty() && fits {
            parts = parts.child(line("·".into(), p.tertiary));
        }
        if !up.is_empty() && fits {
            parts = parts.child(line(words(&up), p.tertiary).truncate_fade().shrink().min_w(0.0));
        }
        return parts;
    }
    // A forge that asked Mrow to slow down isn't offline: the footer says what it asked.
    if store.error().filter(|e| !crate::data::limits::is_slow_down(e)).is_some() {
        return line("Offline".into(), p.red);
    }
    let host = store.forge.cli().host();
    let words = match store.me() {
        Some(me) if host.is_empty() => format!("@{}", me.username),
        Some(me) => format!("@{} · {host}", me.username),
        None if host.is_empty() => "\u{a0}".to_string(),
        None => host,
    };
    line(words, p.tertiary).truncate()
}

/// The account's head before any account works: its forge, and that nobody is signed in. It
/// switches nothing, so it's no button.
fn account_head(store: &Store, p: &Pal) -> El {
    let names = col()
        .child(text(store.forge.name()).font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
        .child(text("Not signed in").font(ui(12.0, 400.0)).color(p.secondary).single_line());
    row().key("account").h(38.0).px(8.0).gap(8.0).center_y().child(forge_mark(p, store.forge, 20.0)).child(names)
}

/// Both accounts' marks overlapped in one square: the head of All accounts.
pub(crate) fn both_marks(p: &Pal, forges: &[Forge], size: f32) -> El {
    let small = (size * 0.55).round();
    let mut stack = el().size(size, size);
    for (i, f) in forges.iter().enumerate() {
        let at = (size - small) * i as f32 / forges.len().saturating_sub(1).max(1) as f32;
        // A ring in the sidebar's colour keeps the one on top from running into the other.
        stack = stack.child(
            el().pin(Some(at), Some(at), None, None).size(small + 2.0, small + 2.0).radius(small * 0.3).fill(p.chrome).center().child(forge_mark(p, *f, small)),
        );
    }
    stack
}

fn account_switcher(store: &Store, p: &Pal) -> El {
    let forge = store.forge;
    let combined = store.combined();
    let title = if combined { "All accounts" } else { forge.name() };
    let names = col().child(text(title).font(ui(13.0, SEMIBOLD)).color(p.text).single_line()).child(account_subtitle(store, p));
    // What waits in the other accounts, each beside its forge's mark, so the count says where.
    // With both in the list, the room goes to naming them and the rows carry the accounts.
    let others: Vec<_> = store.forges().into_iter().filter(|f| !combined && *f != forge).map(|f| (f, store.waiting_count(f))).filter(|(_, n)| *n > 0).collect();
    let mut label = if combined { format!("Accounts: all, {}", combined_subtitle(store)) } else { format!("Account: {}", forge.name()) };
    for (other, n) in &others {
        label.push_str(&format!(", {n} waiting in {}", other.name()));
    }
    let mut r = reach(p, row().key("account"))
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .role("button")
        .label(label)
        .h(38.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .hover(p.hover)
        .press(p.hover)
        .child(if combined { both_marks(p, &store.forges(), 20.0) } else { forge_mark(p, forge, 20.0) })
        .child(names.shrink().min_w(0.0))
        .child(icon(&I::CHEVRON_UP_DOWN, 10.0).color(p.tertiary))
        .child(el().grow(1.0));
    for (other, n) in others {
        r = r.child(
            row()
                .h(18.0)
                .pl(3.0)
                .pr(6.0)
                .gap(4.0)
                .center_y()
                .radius(9.0)
                .fill(p.accent_soft)
                .help(format!("{n} waiting in {}", other.name()))
                .child(forge_mark(p, other, 12.0))
                .child(text(n.to_string()).font(ui(11.0, SEMIBOLD).features("'tnum' 1")).color(p.accent).single_line()),
        );
    }
    // Each account under what the button does, with the keys that go straight to it.
    let mut tip = Tip::new("Switch account");
    let accounts = store.forges();
    for (index, account) in accounts.iter().enumerate().take(2).filter(|_| accounts.len() > 1) {
        tip = tip.row(account.name()).command(&format!("account-{index}"));
    }
    if accounts.len() > 1 {
        tip = tip.row("All accounts").command("account-all");
    }
    tip.on(r).on_press(|s: &mut App, tx: &mut Tx| menus::accounts(s, tx))
}

/// The spacing the mode tabs give up, a rung at a time, before a word or a count goes: each
/// tab's padding, then the gap between them.
const MODE_RUNGS: [(f32, f32); 5] = [(7.0, 2.0), (6.0, 2.0), (5.0, 2.0), (4.0, 2.0), (4.0, 1.0)];
/// The row's inset from the sidebar's edges, and what it tightens to before a count would go.
const MODE_INSET: f32 = 8.0;
const MODE_INSET_TIGHT: f32 = 5.0;

fn mode_bar(s: &App, p: &Pal) -> El {
    let store = &s.store;
    // Four titles and their counts fit the default width on one line. In a narrower sidebar the
    // tabs tighten their spacing first, then "To review" shortens, then the spacing tightens to
    // its last rung, and only then does a count go: Reviewed's first, since To review's and
    // Mine's are what's waiting. The row's inset gives a few points before those two would go.
    let font = ui(13.0, MEDIUM).features("'tnum' 1");
    let entries: Vec<(QueueMode, usize)> = QueueMode::ALL.into_iter().map(|mode| (mode, store.count(mode))).collect();
    let label = |mode: QueueMode, count: usize, short: bool, count_shown: bool| -> String {
        let name = if short && mode == QueueMode::ToReview { "Review" } else { mode.title() };
        if count_shown && count > 0 && mode != QueueMode::Done { format!("{name} {count}") } else { name.to_string() }
    };
    let total = |labels: &[String], pad: f32, gap: f32| -> f32 {
        labels.iter().map(|words| rune::text::measure(words, &[], font, None).0 + 2.0 * pad).sum::<f32>() + gap * (labels.len().saturating_sub(1)) as f32
    };
    let labels = |short: bool, counted: &dyn Fn(QueueMode) -> bool| -> Vec<String> {
        entries.iter().map(|&(mode, count)| label(mode, count, short, counted(mode))).collect()
    };
    let (tightest_pad, tightest_gap) = MODE_RUNGS[MODE_RUNGS.len() - 1];
    let room = |inset: f32| s.sidebar_shown() - 2.0 * inset;
    let whole = labels(false, &|_| true);
    let shortened = labels(true, &|_| true);
    let waiting = labels(true, &|mode| mode != QueueMode::Reviewed);
    let fits = |labels: &[String], rungs: &[(f32, f32)], inset: f32| rungs.iter().copied().find(|&(pad, gap)| total(labels, pad, gap) <= room(inset));
    let (inset, (pad, gap), drawn) = if let Some(rung) = fits(&whole, &MODE_RUNGS[..2], MODE_INSET) {
        (MODE_INSET, rung, whole)
    } else if let Some(rung) = fits(&shortened, &MODE_RUNGS[1..], MODE_INSET) {
        (MODE_INSET, rung, shortened)
    } else if let Some(rung) = fits(&waiting, &MODE_RUNGS[1..], MODE_INSET) {
        (MODE_INSET, rung, waiting)
    } else if total(&waiting, tightest_pad, tightest_gap) <= room(MODE_INSET_TIGHT) {
        (MODE_INSET_TIGHT, (tightest_pad, tightest_gap), waiting)
    } else {
        // Counts in the hundreds in the narrowest sidebar: the open tab keeps its own, then none.
        let open = labels(true, &|mode| mode == store.mode);
        let drawn = if total(&open, tightest_pad, tightest_gap) <= room(MODE_INSET_TIGHT) { open } else { labels(true, &|_| false) };
        (MODE_INSET_TIGHT, (tightest_pad, tightest_gap), drawn)
    };
    let mut r = row().key("modes").w_full().px(inset).gap(gap).center_y().flex_wrap();
    for (index, (mode, count)) in entries.into_iter().enumerate() {
        let title = if count > 0 && mode != QueueMode::Done { format!("{} {count}", mode.title()) } else { mode.title().to_string() };
        let b = ChromeButton::new(format!("mode-{index}"), title).shown(drawn[index].clone()).style(Chrome::Text).pad(pad).on(store.mode == mode).build(p);
        let command = format!("mode-{index}");
        let b = match your_move(mode, count) {
            // Said to a screen reader whether or not the tab has keys for the tip to carry it.
            Some(counted) => Tip::new(mode.title()).command(&command).row(counted.clone()).on(b.description(counted)),
            None => b.tip_if_keys(mode.title(), &command),
        };
        let b = b.on_press(move |s: &mut App, tx: &mut Tx| {
            // Switched often, from the keyboard too: the list changes at once.
            tx.instant();
            s.store.set_mode(mode);
        });
        r = r.child(b);
    }
    r
}

/// What Mine's number counts, for its tip: not how many the list holds, which the marks under
/// the tabs count by standing, but the ones in the list's "Your move" section (`Store::count`).
/// The other lists' numbers are how many they hold, and say nothing more.
fn your_move(mode: QueueMode, count: usize) -> Option<String> {
    match (mode, count) {
        (QueueMode::Mine, 1) => Some("1 is your move".into()),
        (QueueMode::Mine, n) if n > 1 => Some(format!("{n} are your move")),
        _ => None,
    }
}

/// Empties the filter and the list's own copy of it.
fn clear_filter(s: &mut App) {
    s.filter.clear();
    s.store.filter.clear();
}

/// The filter row's inset from the sidebar's edge, its end beside the buttons after the field,
/// and the gap between its parts.
const FILTER_INSET: f32 = 10.0;
const FILTER_END: f32 = 6.0;
const FILTER_GAP: f32 = 2.0;
/// The filter's own type, and the side of the glyph before its words.
const FILTER_FONT: f32 = 13.0;
const FILTER_GLYPH: f32 = 12.0;
/// The least clear space between the field's words and the keys after them. Under it the keys
/// go: the words say what the field is, and the keys are a hint.
const FILTER_KEYS_CLEAR: f32 = 12.0;

/// How wide the filter's row leaves its field: the sidebar less the row's insets and, beside
/// every list but Mine, the two buttons after it.
fn filter_room(s: &App) -> f32 {
    let after = if s.store.mode == QueueMode::Mine { FILTER_INSET } else { FILTER_END + 2.0 * (FILTER_GAP + CHROME_HEIGHT) };
    s.sidebar_shown() - FILTER_INSET - after
}

/// The keys that put the caret in the filter (⌘K, or my own), for its face: while it's empty
/// and the caret is elsewhere, and only in a field `room` wide enough to show its words whole
/// with the keys clear of them. A narrow sidebar keeps the words.
fn filter_keys(s: &App, k: &Kit, words: &str, room: f32) -> Option<rune::Shortcut> {
    let keys = actions::keys_for("filter").filter(|_| s.filter.text.is_empty() && !s.filter.focused)?;
    // The kit's field: its padding, the glyph, six points, the words, then what trails them
    // eight points on, and the padding again.
    let pad = k.metrics.field.map_or(8.0, |field| field.padding_x);
    let words = rune::text::measure(words, &[], ui(FILTER_FONT, 400.0), None).0;
    let needed = pad + FILTER_GLYPH + 6.0 + words + FILTER_KEYS_CLEAR.max(8.0) + tips::keycaps_width(k, &keys) + pad;
    (needed <= room).then_some(keys)
}

fn filter_box(s: &App, p: &Pal, k: &Kit, room: f32) -> El {
    let noun = if s.store.combined() { "requests".to_string() } else { s.store.forge.plural_noun() };
    let words = format!("Filter {noun}");
    let keys = filter_keys(s, k, &words, room);
    let mut input = TextInput::new(&s.filter)
        .width(None)
        .height(28.0)
        .text_style(ui(FILTER_FONT, 400.0))
        .leading_icon(&I::FILTER)
        .leading_icon_size(FILTER_GLYPH)
        .placeholder(words)
        .on_edit(|s: &mut App| &mut s.filter)
        .on_change(|s: &mut App, _: &mut Tx| {
            s.store.filter = s.filter.text.clone();
        })
        .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| match ev.key {
            rune::Key::Escape => {
                clear_filter(s);
                tx.focus("queue", false);
                true
            }
            rune::Key::Down => {
                s.store.select_offset(1);
                tx.focus("queue", false);
                true
            }
            _ => false,
        })
        .on_submit(|_: &mut App, tx: &mut Tx| tx.focus("queue", false));
    if !s.filter.text.is_empty() {
        // Clearing leaves the caret in the field, ready for the next filter.
        input = input.clear_button().clear_button_label("Clear the filter").on_action(|s: &mut App, tx: &mut Tx| {
            clear_filter(s);
            tx.focus("filter", false);
        });
    }
    // For the eye alone, and nothing to press: a press on the keys lands on the field under
    // them, as one anywhere else on it does.
    if let Some(keys) = &keys {
        input = input.trailing(tips::keycaps(&crate::ui::components::field_caps(p), keys).key(FILTER_KEYS).inert());
    }
    // A screen reader is told the keys whether or not they're drawn. The kit's field has no
    // shortcut of its own to give its editor, so they're what describes it.
    if let Some(keys) = actions::keys_for("filter") {
        input = input.description(tips::written(&keys));
    }
    // The sidebar's quiet well rather than the kit's box, which is a card with an edge: the field
    // draws plain inside it, icon and clear button included, and the well takes the ring the
    // kit's boxed fields show while they hold the caret.
    input
        .plain()
        .build(k)
        .key("filter")
        .fill(p.hover)
        .radius(7.0)
        .focus_within_ring(1.0, -1.0, k.c.border_focus)
        .focus_within_ring_except("action")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
}

fn selected_author(store: &Store) -> Option<String> {
    let username = store.author_filter.as_ref()?;
    let name = store.open_view().into_iter().chain(store.done_view()).find(|m| &m.author.username == username).map(|m| m.author.name.clone());
    Some(name.unwrap_or_else(|| username.clone()))
}

/// The author menu's ids. Rune takes no empty one, and no username starts with a dash.
const EVERYONE: &str = "-everyone";
const AUTHOR: &str = "author:";

fn author_menu(store: &Store, p: &Pal) -> El {
    let on = store.author_filter.is_some();
    ChromeButton::new("author", "Filter by Author").icon(if on { &I::PERSON_FILL } else { &I::PERSON }, 13.0).on(on).build(p).on_press(
        |s: &mut App, tx: &mut Tx| {
            let mut menu = PopupMenu::new().item(PopupItem::new(EVERYONE, "Everyone").checked(s.store.author_filter.is_none())).separator();
            for (person, count) in s.store.authors() {
                let on = s.store.author_filter.as_deref() == Some(person.username.as_str());
                menu = menu.item(PopupItem::new(format!("{AUTHOR}{}", person.username), format!("{}  {count}", person.name)).checked(on));
            }
            crate::ui::popup::menu(tx, menu, "author", |s: &mut App, picked, _| {
                let Some(id) = picked else { return };
                if id == EVERYONE {
                    s.store.author_filter = None;
                } else if let Some(username) = id.strip_prefix(AUTHOR) {
                    s.store.author_filter = Some(username.to_string());
                }
            });
        },
    )
}

fn author_chip(s: &App, p: &Pal, name: &str) -> El {
    let store = &s.store;
    let username = store.author_filter.clone().unwrap_or_default();
    let person = crate::data::models::Person::new(&username, name);
    row()
        .key("author-chip")
        .h(26.0)
        .pl(7.0)
        .pr(4.0)
        .gap(7.0)
        .center_y()
        .radius(7.0)
        .fill(p.accent_soft)
        .child(avatar(s, p, &person, 16.0))
        .child(text(format!("By {name}")).font(ui(12.0, MEDIUM)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(
            reach(p, el().key("everyone"))
                .role("button")
                .label("Show everyone’s")
                .size(22.0, 22.0)
                .radius(6.0)
                .hover(p.hover)
                .center()
                .help("Show everyone’s")
                .child(icon(&I::SMALL_X, 12.0).color(p.secondary))
                .on_press(|s: &mut App| s.store.author_filter = None),
        )
}

fn list(s: &App, p: &Pal, k: &Kit) -> El {
    let store = &s.store;
    if first_load(store) {
        return loading(store, p, k);
    }
    let empty = || el().key(LIST).role("group").label(store.mode.title()).grow(1.0).min_h(0.0).w_full().center().focusable(true).child(empty_state(s, p));
    if store.mode == QueueMode::Mine {
        return match crate::ui::mine::rows(s, p) {
            Some(rows) => queue(store, rows),
            None => empty(),
        };
    }
    let sections = store.sections();
    let folds = fold_lines(store, sections.is_empty());
    if sections.is_empty() && folds.is_empty() {
        return empty();
    }
    let mark = store.combined();
    let mut lines = Vec::new();
    for section in sections {
        lines.push(Line::Header(section.title));
        for item in section.items {
            let selected = store.selected_id.as_deref() == Some(item.id.as_str());
            let unread = store.is_unread(&item);
            let came = store.came_back_at(&item);
            lines.push(Line::Item(item, selected, unread, came));
        }
    }
    lines.extend(folds.into_iter().map(Line::Fold));
    let places = places(lines.iter().map(|l| match l {
        Line::Header(_) => false,
        Line::Item(..) => true,
        Line::Fold(f) => f.is_request(),
    }));
    let lines = Rc::new(lines);
    let pal = *p;
    let keys = lines.clone();
    let version: Vec<&str> = lines
        .iter()
        .map(|l| match l {
            Line::Header(t) => *t,
            Line::Item(m, ..) => m.id.as_str(),
            Line::Fold(f) => f.key(),
        })
        .chain(mark.then_some("forge-marks"))
        .collect();
    let rows = col()
        .key("rows")
        .w_full()
        .pb(12.0)
        .growth(GrowthSpec::default())
        .virtual_rows_version(&version)
        .virtual_rows(
            lines.len(),
            ROW_HEIGHT,
            move |_: &App, i| match &keys[i] {
                Line::Header(t) => std::borrow::Cow::Owned(format!("h-{t}")),
                Line::Item(m, ..) => std::borrow::Cow::Owned(m.id.clone()),
                Line::Fold(f) => std::borrow::Cow::Owned(f.key().to_string()),
            },
            move |s: &App, i| match &lines[i] {
                Line::Header(t) => section_header(&pal, t),
                Line::Item(m, selected, unread, came) => sidebar_row(s, &pal, m, *selected, *unread, *came, mark),
                Line::Fold(f) => fold_row(&s.store, &pal, meta_line(s), f),
            },
        )
        .virtual_row_set_pos(places);
    queue(store, rows)
}

/// How tall the current list takes a row to be before it's measured.
fn row_height(store: &Store) -> f32 {
    if store.mode == QueueMode::Mine { crate::ui::mine::ROW_HEIGHT } else { ROW_HEIGHT }
}

/// Where each row stands among the list's requests ("3 of 12"), for a screen reader: `requests`
/// says which rows are one. A title or a fold's head has no place, and isn't counted. The list
/// hands these to `El::virtual_row_set_pos`, which knows only the rows it has built.
pub fn places(requests: impl Iterator<Item = bool>) -> impl Fn(usize) -> Option<(usize, Option<usize>)> + 'static {
    let mut count = 0;
    let places: Vec<Option<usize>> = requests
        .map(|request| {
            request.then(|| {
                count += 1;
                count
            })
        })
        .collect();
    move |i| places.get(i).copied().flatten().map(|at| (at, Some(count)))
}

/// The scrolling list around a mode's rows: a list box whose options are the requests. It keeps
/// the keyboard while the keys move through it, and names the selected request as the one they're
/// on.
fn queue(store: &Store, rows: El) -> El {
    let list = col()
        .key(LIST)
        // Refreshes and filtering change the list in place, without rows growing or fading.
        .instant_changes()
        .role("listbox")
        .label(store.mode.title())
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .focusable(true)
        .no_focus_ring()
        .on_key(on_key)
        .child(rows)
        .scroll(ScrollSpec { stick_bottom: false });
    match &store.selected_id {
        Some(id) => list.active_descendant(format!("rows/{id}")),
        None => list,
    }
}

// MARK: The keys

/// A row the keys can stand on: a request, or the head of a fold or a stack.
#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    Request(String),
    Head(Head),
}

/// The head of a fold or a stack: where its button is, and what it folds.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    /// Its row's key in the list.
    pub row: String,
    /// The key of the button in that row, which takes the keyboard.
    pub button: &'static str,
    pub open: bool,
    pub folds: Folds,
}

/// What a head opens and closes.
#[derive(Clone, Debug, PartialEq)]
pub enum Folds {
    Snoozed,
    Waiting,
    /// A stack in Mine, by `Stack::key`.
    Stack(String),
}

impl Head {
    fn set_open(&self, store: &mut Store, open: bool) {
        match &self.folds {
            Folds::Snoozed => store.snoozed_open = open,
            Folds::Waiting => store.waiting_open = open,
            Folds::Stack(key) if store.open_stacks.contains(key) != open => store.toggle_stack(key),
            Folds::Stack(_) => {}
        }
    }
}

/// The rows the keys stand on, in the order the list draws them.
pub fn stops(store: &Store) -> Vec<Stop> {
    let mut stops: Vec<Stop> = if store.mode == QueueMode::Mine {
        store.mine_lines().iter().filter_map(crate::ui::mine::stop).collect()
    } else {
        store.sections().into_iter().flat_map(|section| section.items).map(|item| Stop::Request(item.id)).collect()
    };
    stops.extend(fold_lines(store, false).iter().filter_map(Fold::stop));
    stops
}

/// A fold's or a stack's head as the list draws it now, wherever its row went: a stack folded
/// to one row has another head than the same stack open.
fn head_of(stops: &[Stop], folds: &Folds) -> Option<Head> {
    stops.iter().find_map(|stop| match stop {
        Stop::Head(head) if &head.folds == folds => Some(head.clone()),
        _ => None,
    })
}

/// Puts the keyboard on `stop`, at once: a request is selected, and the list holds the keys as
/// it does after a click; a head takes them itself, and shows it with its ring.
fn stand_on(s: &mut App, tx: &mut Tx, stop: &Stop) {
    tx.instant();
    match stop {
        Stop::Request(id) => {
            s.store.select(Some(id.clone()));
            tx.scroll_into_view(format!("rows/{id}"));
            if !tx.focused().is_some_and(|key| key == LIST) {
                tx.focus(LIST, true);
            }
        }
        Stop::Head(head) => {
            tx.scroll_into_view(format!("rows/{}", head.row));
            tx.focus_when_shown_in(head.row.clone(), head.button, true);
        }
    }
}

/// Opens or closes what `head` folds, from the keyboard, and keeps the keyboard on its head.
fn fold(s: &mut App, tx: &mut Tx, head: &Head, open: bool) {
    tx.instant();
    head.set_open(&mut s.store, open);
    match head_of(&stops(&s.store), &head.folds) {
        Some(now) if now.row == head.row => {}
        Some(now) => stand_on(s, tx, &Stop::Head(now)),
        None => tx.focus(LIST, true),
    }
}

/// Where a step from `at` lands among `stops`. j and k (`requests`) step through the requests
/// alone, as they did before the heads took the keyboard; the other keys stop on every row.
/// With the keyboard nowhere in the list, every step but End starts from the top.
fn target(stops: &[Stop], at: Option<usize>, step: NavStep, requests: bool) -> Option<usize> {
    let rows: Vec<usize> = (0..stops.len()).filter(|&i| !requests || Some(i) == at || matches!(stops[i], Stop::Request(_))).collect();
    let from = at.and_then(|at| rows.iter().position(|&i| i == at));
    let to = match (from, step) {
        (None, NavStep::End) => step.target(None, rows.len(), false)?,
        (None, _) => 0,
        (Some(_), _) => step.target(from, rows.len(), false)?,
    };
    rows.get(to).copied()
}

/// The keys in the list. What the arrows, Home, End and the paging keys mean is rune-kit's
/// (`list_nav`): they move through the requests and the heads of folds and stacks, a page being
/// what the list shows. j and k step through the requests alone. On a request, Return opens it
/// in the browser and Right and Left show and hide everything folded away; on a head, Return,
/// Space, Right and Left open and close what it folds.
fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd || !list_nav::allows_list_mods(ev.mods) {
        return false;
    }
    let stops = stops(&s.store);
    let head = stops.iter().position(|stop| matches!(stop, Stop::Head(head) if tx.focus_within(&format!("rows/{}", head.row))));
    let selected = || s.store.selected_id.as_ref().and_then(|id| stops.iter().position(|stop| matches!(stop, Stop::Request(at) if at == id)));
    let at = head.or_else(selected);
    let go = |s: &mut App, tx: &mut Tx, step: NavStep, requests: bool| {
        if let Some(to) = target(&stops, at, step, requests).filter(|to| Some(*to) != at) {
            stand_on(s, tx, &stops[to]);
        }
        true
    };
    match &ev.key {
        Key::Text(t) if t == "j" => return go(s, tx, NavStep::Down, true),
        Key::Text(t) if t == "k" => return go(s, tx, NavStep::Up, true),
        _ => {}
    }
    if let Some(Stop::Head(head)) = head.map(|i| &stops[i]) {
        let open = match &ev.key {
            Key::Right => Some(true),
            Key::Left => Some(false),
            Key::Enter => Some(!head.open),
            Key::Text(t) if t == " " => Some(!head.open),
            _ => None,
        };
        if let Some(open) = open {
            fold(s, tx, head, open);
            return true;
        }
    }
    match NavPolicy::list(false).decode(ev, 1) {
        Some(NavAction::Move { step: step @ (NavStep::PageUp(_) | NavStep::PageDown(_)), .. }) => {
            let down = matches!(step, NavStep::PageDown(_));
            let row = row_height(&s.store);
            // A page is what the list shows, which only its layout knows.
            tx.read_layout(LIST, move |s: &mut App, rect: Option<[f32; 4]>, tx: &mut Tx| {
                let page = list_nav::page_size(rect.map_or(0.0, |rect| rect[3]), row);
                let step = if down { NavStep::PageDown(page) } else { NavStep::PageUp(page) };
                if let Some(to) = target(&stops, at, step, false).filter(|to| Some(*to) != at) {
                    stand_on(s, tx, &stops[to]);
                }
            });
            true
        }
        Some(NavAction::Move { step, .. }) => go(s, tx, step, false),
        Some(NavAction::Activate) => {
            if let Some(item) = s.store.selected() {
                let _ = tx.open_url(&item.web_url);
            }
            true
        }
        // Right shows what's folded away (in Mine, every part of the stacks too), Left folds it
        // again: the folds are in reach of the keys from any request.
        _ if matches!(ev.key, Key::Right | Key::Left) => {
            let open = matches!(ev.key, Key::Right);
            if s.store.mode == QueueMode::Mine {
                s.store.unfold_stacks(open);
            }
            if matches!(s.store.mode, QueueMode::ToReview | QueueMode::Mine) {
                s.store.set_folds_open(open);
            }
            tx.instant();
            if let Some(id) = &s.store.selected_id {
                tx.scroll_into_view(format!("rows/{id}"));
            }
            true
        }
        _ => false,
    }
}

/// A section's title: the name of the group of requests under it, and no request itself.
pub fn section_header(p: &Pal, title: &str) -> El {
    el().role("group")
        .label(title.to_string())
        .w_full()
        .px(18.0)
        .pt(14.0)
        .pb(4.0)
        .child(text(title.to_string()).font(ui(12.0, MEDIUM)).color(p.tertiary).single_line().a11y_hidden())
}

// MARK: A first load

/// Whether the account's lists have never arrived: nothing loaded, nothing saved from the last
/// run. A refresh of lists already here keeps them on screen, under the header's turning arrow.
fn first_load(store: &Store) -> bool {
    store.is_loading && store.last_refreshed().is_none()
}

/// The outline of a list on its way: a section's title and a few rows, each as tall as the list
/// takes a row to be, so the first request lands where the first outlined row was.
/// It says what it's waiting on aloud, and pulses unless the system asks for less motion.
fn loading(store: &Store, p: &Pal, k: &Kit) -> El {
    let row_height = row_height(store);
    // The sidebar's quiet well, as its filter field is: the kit's own placeholder colour is for
    // the page's paper, and all but vanishes on the sidebar's ground in a light theme.
    let bar = |width: f32, height: f32| Skeleton::new().size(width, height).radius(3.0).color(p.hover).build(k);
    let fill = |height: f32| Skeleton::new().height(height).radius(3.0).color(p.hover).build(k);
    // The title's own line, unseen, keeps the outline's title as tall as a real one.
    let title = el()
        .w_full()
        .px(18.0)
        .pt(if store.mode == QueueMode::Mine { 16.0 } else { 14.0 })
        .pb(4.0)
        .child(text("\u{a0}").font(ui(12.0, MEDIUM)).single_line().a11y_hidden())
        .child(bar(64.0, 9.0).pin(Some(18.0), None, None, Some(7.0)));
    // No two neighbours alike, so the outline reads as titles and not as a table.
    const SHAPES: [(f32, f32, f32); 3] = [(0.62, 74.0, 96.0), (0.84, 58.0, 72.0), (0.44, 86.0, 110.0)];
    let mut rows = col().key("rows").w_full().pb(8.0).child(title);
    for i in 0..OUTLINED {
        let (second, reference, author) = SHAPES[i % SHAPES.len()];
        let lines = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .h_full()
            .justify_between()
            .child(row().gap(10.0).center_y().child(fill(10.0).grow(1.0).shrink().min_w(0.0)).child(bar(18.0, 9.0)))
            .child(el().w_frac(second).child(fill(10.0)))
            .child(row().gap(8.0).center_y().child(bar(reference, 9.0)).child(bar(author, 9.0)));
        let card = row().w_full().h_full().gap(8.0).pl(10.0).pr(12.0).py(11.0).child(el().size(6.0, 6.0)).child(lines);
        rows = rows.child(el().key(format!("outline-{i}")).w_full().h(row_height).px(8.0).pb(1.0).child(card));
    }
    let status = col().key("queue-loading").role("status").label(format!("Asking {}…", store.forge.name())).w_full().child(rows);
    col().key(LIST).role("group").label(store.mode.title()).grow(1.0).min_h(0.0).w_full().focusable(true).no_focus_ring().clip_y().child(status)
}

/// A request's row as an option of the list box: named in one breath, and saying whether it's
/// the selected one; the list gives it its place (`places`). It never takes the keyboard itself:
/// the list does, and names the selected row as the one the keys are on.
pub fn option(row: El, name: &str, selected: bool) -> El {
    aria_option(row, Some(name), selected, selected, false, None).focusable(false)
}

/// A request's title as a row sets it: a leading "Draft:" or "WIP:" is the Draft badge's to say.
/// The forge's own title is untouched.
pub fn display_title(item: &MergeRequest) -> &str {
    let title = item.title.trim_start();
    for marker in ["draft:", "wip:", "[draft]", "[wip]", "(draft)", "(wip)"] {
        if let Some(head) = title.get(..marker.len())
            && head.eq_ignore_ascii_case(marker)
        {
            let rest = title[marker.len()..].trim_start();
            if !rest.is_empty() {
                return rest;
            }
        }
    }
    &item.title
}

/// What a screen reader calls a request in the list: its title, its reference, who wrote it,
/// why it's here, and where it stands, which the row otherwise shows as marks.
fn spoken(item: &MergeRequest, reason: Option<&str>, unread: bool, mark: bool) -> String {
    let mut said = vec![display_title(item).to_string(), item.short_reference()];
    said.extend(mark.then(|| item.kind().name().to_string()));
    said.push(item.author.name.clone());
    said.extend(reason.map(str::to_string));
    if unread {
        said.push("unread".into());
    }
    if item.draft {
        said.push("draft".into());
    }
    match item.state.as_str() {
        "merged" | "closed" => said.push(item.state.clone()),
        _ if item.my_state != ReviewState::Unreviewed => said.push(item.my_state.label().to_lowercase()),
        _ => {}
    }
    if let (Some(pipe), true) = (item.pipeline, item.is_open())
        && pipe != PipelineStatus::Success
    {
        said.push(format!("pipeline {}", pipe.label().to_lowercase()));
    }
    said.join(", ")
}

fn stack_place(store: &Store, item: &MergeRequest) -> Option<(usize, usize)> {
    if matches!(store.mode, QueueMode::ToReview | QueueMode::Reviewed) { store.review_stack(item).place(&item.iid) } else { None }
}

fn sidebar_row(s: &App, p: &Pal, item: &MergeRequest, selected: bool, unread: bool, came: Option<(Date, bool)>, mark: bool) -> El {
    let stale = item.is_open() && item.my_state.needs_review() && !item.draft && (chrono::Utc::now() - item.requested_at).num_seconds() > 2 * 86_400;
    let when = match came {
        Some((at, _)) => at,
        None if item.is_open() => item.requested_at,
        None => item.merged_at.unwrap_or(item.updated_at),
    };
    // Quiet text on the selected row's fill steps up a shade, to stay readable.
    let quiet = if selected { p.secondary } else { p.tertiary };
    let time_help = if let Some((at, moved)) = came {
        format!("{} {}", if moved { "You moved it back" } else { "New commits" }, long_date(at))
    } else if !item.is_open() {
        let state = item.state.clone();
        let mut chars = state.chars();
        let state = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
        format!("{state} {}", crate::data::store::relative(item.merged_at.or(item.closed_at).unwrap_or(item.updated_at)))
    } else {
        let asked = if item.requested_at_is_guess {
            "Opened"
        } else if item.was_re_requested() {
            "Review re-requested"
        } else {
            "Review requested"
        };
        format!("{asked} {}", long_date(item.requested_at))
    };
    let title_row = row()
        .gap(6.0)
        .items_start()
        .child(
            text(display_title(item).to_string())
                .font(ui(13.0, MEDIUM).lines(1.3))
                .color(if item.draft { p.secondary } else { p.text })
                .wrap()
                .max_lines(2)
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(
            text(short_time(when))
                .font(ui(12.0, MEDIUM).features("'tnum' 1"))
                .color(if stale { p.accent } else { quiet })
                .single_line()
                .pt(1.5)
                .help(time_help),
        );
    // The reference is what identifies the request, so the author's name gives way first. Only
    // a project name long enough to take most of the line is cut, from its start, keeping the
    // number whole.
    let reference = item.short_reference();
    let reference_font = mono(12.0, 400.0);
    let author_font = ui(12.0, 400.0);
    let place = stack_place(&s.store, item);
    let fit = fit_meta(
        meta_line(s),
        mark,
        rune::text::measure(&reference, &[], reference_font, None).0,
        rune::text::measure(&item.author.name, &[], author_font, None).0,
        place,
        &|asked_again| badges(p, item, asked_again).1,
    );
    // With both accounts in one list, each row opens its meta line with its forge's mark.
    let mut meta = row().h(META_HEIGHT).gap(META_GAP).center_y();
    if mark {
        meta = meta.child(forge_mark_quiet(p, item.kind(), 12.0).help(item.kind().name()));
    }
    meta = meta.child(text(reference).font(reference_font).color(quiet).single_line().truncate_head().min_w(fit.reference));
    if fit.author {
        meta = meta
            .child(text("·").font(author_font).color(quiet))
            .child(text(item.author.name.clone()).font(author_font).color(p.secondary).single_line().truncate().shrink().min_w(0.0));
    }
    meta = meta.child(el().grow(1.0).min_w(META_SPRING));
    if let Some((at, of)) = place {
        meta = meta.child(crate::ui::stack::place_chip(p, at, of, fit.short_place));
    }
    let (marks, marks_width) = badges(p, item, fit.asked_again);
    if marks_width > 0.0 {
        meta = meta.child(marks);
    }
    let mut body = col().gap(3.0).grow(1.0).shrink().min_w(0.0).child(title_row);
    // Why it's here, under the title, only when that's news: asked again, new commits, moved
    // back. The ordinary case is the author on the meta line. A reader hears the whole reason.
    let reason = match came {
        Some((_, moved)) => Some(crate::data::mine::came_back_reason(item, moved)),
        None => crate::data::mine::review_reason(item),
    };
    let news = match came {
        Some((_, moved)) => Some((crate::data::mine::came_back_reason(item, moved), p.accent)),
        None => crate::data::mine::news_reason(item).map(|reason| {
            let waiting = item.my_state.needs_review() && !item.draft;
            (reason, if waiting && item.was_re_requested() { p.accent } else { p.secondary })
        }),
    };
    if let Some((line, color)) = &news {
        body = body.child(text(line.clone()).font(ui(12.0, 400.0)).color(*color).single_line().truncate());
    }
    let body = body.child(meta);
    let dot = el().size(6.0, 6.0).mt(6.0).radius(3.0).fill(if unread { p.accent } else { p.accent.alpha(0.0) });
    // The row says all of this in one name, so a reader doesn't walk its texts one by one.
    let card = row().key("card").w_full().items_start().gap(8.0).pl(10.0).pr(12.0).py(7.0).radius(7.0).child(dot).child(body).a11y_hidden();
    let card = if selected { card.fill(p.selected) } else { card.hover(p.hover) };
    let id = item.id.clone();
    let id2 = item.id.clone();
    let id3 = item.id.clone();
    let mut name = spoken(item, reason.as_deref(), unread, mark);
    if let Some((at, of)) = place {
        name.push_str(&format!(", part {at} of {of} in its stack"));
    }
    option(el().key(item.id.clone()), &name, selected)
        .w_full()
        .px(8.0)
        .pb(1.0)
        .child(card)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            if tx.mods().cmd {
                s.store.open_tab(&id, false);
            } else {
                s.store.select(Some(id.clone()));
            }
            tx.focus("queue", false);
        })
        .on_double_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.store.open_tab(&id2, true);
        })
        .on_secondary_press(move |s: &mut App, at: PointerPress, tx: &mut Tx| menus::row(s, &id3, at, tx))
}

// MARK: The snoozed fold

/// A line of the fold at the end of To review and Mine: what's snoozed or muted out of the list.
pub enum Fold {
    /// Above the fold, when nothing else is left in the list.
    Note(&'static str),
    Head {
        snoozed: usize,
        muted: usize,
        open: bool,
    },
    Held {
        item: MergeRequest,
        back: String,
        muted: bool,
        selected: bool,
        mark: bool,
    },
    /// Requests I asked changes on, waiting on their authors.
    WaitingHead {
        count: usize,
        open: bool,
    },
    Waiting {
        item: MergeRequest,
        selected: bool,
        mark: bool,
    },
}

impl Fold {
    /// Its row's key. A held request keys by its ID, as in the list, so the keys can reach it.
    pub fn key(&self) -> &str {
        match self {
            Fold::Note(_) => "snoozed-note",
            Fold::Head { .. } => "snoozed",
            Fold::Held { item, .. } | Fold::Waiting { item, .. } => &item.id,
            Fold::WaitingHead { .. } => "waiting",
        }
    }

    /// Whether the line is a request, which has a place among the list's requests.
    pub fn is_request(&self) -> bool {
        matches!(self, Fold::Held { .. } | Fold::Waiting { .. })
    }

    /// The line as a row the keys stand on; none for the note above the folds.
    fn stop(&self) -> Option<Stop> {
        let head = |row: &str, open: bool, folds| Stop::Head(Head { row: row.to_string(), button: HEAD, open, folds });
        match self {
            Fold::Note(_) => None,
            Fold::Head { open, .. } => Some(head(self.key(), *open, Folds::Snoozed)),
            Fold::WaitingHead { open, .. } => Some(head(self.key(), *open, Folds::Waiting)),
            Fold::Held { item, .. } | Fold::Waiting { item, .. } => Some(Stop::Request(item.id.clone())),
        }
    }
}

/// The key of a head's button inside its row.
pub const HEAD: &str = "head";

/// A head's button as the keys reach it: the arrows land on it from the rows around it, and it
/// shows the keyboard on it with a ring, which a click never draws. Tab passes it by, the list
/// being one stop, and it says whether what it folds is showing. Its `tip` is the pointer's
/// alone: the arrows pass heads all day.
pub fn head(button: El, p: &Pal, open: bool, tip: Tip) -> El {
    tip.for_pointer(button)
        .expanded(open)
        .focusable(true)
        .keyboard_focus_only()
        .tab_index(-1)
        .focus_ring(2.0, -2.0, p.accent)
        // Folded away under the keyboard (a refresh, a filter), it hands the keys back to the list.
        .focus_return(LIST)
}

/// The folds' lines for the current list: those waiting on their authors, then the snoozed
/// ones, each a count and, when open, its requests. `alone` says the list has nothing else,
/// which a line above the folds says unless a filter is what emptied it.
pub fn fold_lines(store: &Store, alone: bool) -> Vec<Fold> {
    let waiting = store.waiting_items();
    let held = store.held_items();
    if held.is_empty() && waiting.is_empty() {
        return vec![];
    }
    let mut lines = Vec::new();
    if alone && !store.filtering() {
        lines.push(Fold::Note(if store.mode == QueueMode::Mine { "Nothing else of yours is open." } else { "Nothing else is waiting on you." }));
    }
    let selected = |item: &MergeRequest| store.selected_id.as_deref() == Some(item.id.as_str());
    if !waiting.is_empty() {
        lines.push(Fold::WaitingHead { count: waiting.len(), open: store.waiting_open });
        if store.waiting_open {
            lines.extend(waiting.into_iter().map(|item| Fold::Waiting { selected: selected(&item), mark: store.combined(), item }));
        }
    }
    if !held.is_empty() {
        let muted = held.iter().filter(|(_, h)| h.hold.muted()).count();
        lines.push(Fold::Head { snoozed: held.len() - muted, muted, open: store.snoozed_open });
        if store.snoozed_open {
            let now = chrono::Local::now();
            lines.extend(held.into_iter().map(|(item, h)| Fold::Held {
                selected: selected(&item),
                back: snooze::back_label(h.hold, &now),
                muted: h.hold.muted(),
                mark: store.combined(),
                item,
            }));
        }
    }
    lines
}

/// `line_width` is how wide a row's meta line is (`meta_line`).
pub fn fold_row(store: &Store, p: &Pal, line_width: f32, line: &Fold) -> El {
    match line {
        Fold::Note(note) => el().key("snoozed-note").w_full().px(18.0).pt(14.0).child(text(*note).font(ui(13.0, 400.0)).color(p.secondary).wrap()),
        Fold::Head { snoozed, muted, open } => fold_head(p, "snoozed", &snooze::fold_label(*snoozed, *muted), *open, |s| s.snoozed_open = !s.snoozed_open),
        Fold::Held { item, back, muted, selected, mark } => {
            let verb = if *muted { "Unmute" } else { "Unsnooze" };
            quiet_row(store, p, line_width, item, back, *selected, *mark, QuietAction { key: "unsnooze", verb, icon: &I::UNDO, run: Store::unsnooze })
        }
        Fold::WaitingHead { count, open } => fold_head(p, "waiting", &format!("Waiting on authors {count}"), *open, |s| s.waiting_open = !s.waiting_open),
        Fold::Waiting { item, selected, mark } => quiet_row(
            store,
            p,
            line_width,
            item,
            &crate::data::mine::waiting_line(item),
            *selected,
            *mark,
            QuietAction { key: "review-again", verb: "Review again", icon: &I::REFRESH, run: Store::review_again },
        ),
    }
}

/// "3 snoozed", a press away from showing them. Set like a section's title, since it is one.
fn fold_head(p: &Pal, key: &'static str, label: &str, open: bool, toggle: fn(&mut Store)) -> El {
    let button = row()
        .key(HEAD)
        .role("button")
        // Open or not is said as its state, so its name is only what it folds.
        .label(label.to_string())
        .w_full()
        .h(26.0)
        .pl(8.0)
        .pr(12.0)
        .gap(6.0)
        .center_y()
        .radius(6.0)
        .hover_group()
        .hover(p.hover)
        .press(p.hover)
        .child(el().size(10.0, 10.0).center().child(crate::ui::mine::chevron(p, open)))
        .child(text(label.to_string()).font(ui(12.0, MEDIUM).features("'tnum' 1")).color(p.tertiary).group_color(p.secondary).single_line())
        .on_press(move |s: &mut App, tx: &mut Tx| {
            // Opened from a long list, often from the keyboard: it lands at once.
            tx.instant();
            toggle(&mut s.store);
        });
    let tip = Tip::new(if open { "Hide them" } else { "Show them" }).keys(tips::keys(if open { "left" } else { "right" }));
    el().key(key).w_full().px(8.0).pt(10.0).child(head(button, p, open, tip))
}

/// The button on a fold row that moves it back: Unsnooze, Unmute or Review again.
struct QuietAction {
    key: &'static str,
    verb: &'static str,
    icon: &'static rune::Icon,
    run: fn(&mut Store, &str),
}

/// A request in an open fold: quieter than the list's rows, with a line saying what happened
/// since or when it comes back. The action shows on hover and while it's selected; the row's
/// menu and the Review menu carry it too, so it's never only a hover away.
fn quiet_row(store: &Store, p: &Pal, line_width: f32, item: &MergeRequest, line: &str, selected: bool, mark: bool, action: QuietAction) -> El {
    let back = line;
    let verb = action.verb;
    let run = action.run;
    let id = item.id.clone();
    let undo = el()
        .key(action.key)
        .role("button")
        .label(format!("{verb} {}", item.title))
        .focusable(false)
        .size(22.0, 22.0)
        .pin(None, Some(-3.0), Some(-5.0), None)
        .radius(6.0)
        .center()
        .group_opacity(if selected { 1.0 } else { 0.0 }, 1.0)
        .hover(p.hover)
        .press(p.hover)
        .help(verb)
        .child(icon(action.icon, 12.0).color(p.secondary))
        .on_press({
            let id = id.clone();
            move |s: &mut App, tx: &mut Tx| {
                tx.instant();
                run(&mut s.store, &id);
            }
        });
    let title_row = row()
        .gap(8.0)
        .items_start()
        .child(text(item.title.clone()).font(ui(13.0, MEDIUM).lines(1.3)).color(p.secondary).wrap().max_lines(2).grow(1.0).shrink().min_w(0.0))
        .child(el().size(16.0, 16.0).child(undo));
    let quiet = if selected { p.secondary } else { p.tertiary };
    // The note is what the row is here to say (when it's back, what happened since), so it stays
    // whole and the reference's project gives way to it, down to the number and a few letters.
    let reference = item.short_reference();
    let reference_font = mono(12.0, 400.0);
    let note_font = ui(12.0, 400.0);
    let whole = rune::text::measure(&reference, &[], reference_font, None).0;
    let place = stack_place(store, item);
    let taken = if mark { 12.0 + META_GAP } else { 0.0 }
        + 2.0 * META_GAP
        + rune::text::measure("·", &[], note_font, None).0
        + rune::text::measure(back, &[], note_font, None).0.ceil()
        + place.map_or(0.0, |(at, of)| 2.0 * META_GAP + crate::ui::stack::place_chip_width(at, of, true));
    let room = (line_width - taken).max(REFERENCE_LEAST);
    let mut meta = row().h(META_HEIGHT).gap(META_GAP).center_y();
    if mark {
        meta = meta.child(forge_mark_quiet(p, item.kind(), 12.0).help(item.kind().name()));
    }
    let mut meta = meta
        .child(text(reference).font(reference_font).color(quiet).single_line().truncate_head().min_w(if whole <= room { whole.ceil() } else { room.floor() }))
        .child(text("·").font(note_font).color(quiet))
        .child(text(back.to_string()).font(note_font).color(quiet).single_line().truncate().shrink().min_w(0.0));
    let mut name = format!("{}, {}, {back}", item.title, item.short_reference());
    if let Some((at, of)) = place {
        // Beside a note there's never room for the words.
        meta = meta.child(el().grow(1.0)).child(crate::ui::stack::place_chip(p, at, of, true));
        name.push_str(&format!(", part {at} of {of} in its stack"));
    }
    let body = col().gap(4.0).grow(1.0).shrink().min_w(0.0).child(title_row).child(meta);
    // Its text lines up with the list's titles, past the unread dot's column.
    let card = row()
        .key("card")
        .w_full()
        .gap(8.0)
        .pl(24.0)
        .pr(12.0)
        .py(8.0)
        .radius(7.0)
        .hover_group()
        .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
        .child(body)
        // The row names itself, and offers its button as an action of its own: the button shows
        // only under the pointer, where a screen reader has none.
        .a11y_hidden();
    let card = if selected { card.fill(p.selected) } else { card.hover(p.hover) };
    let act = id;
    let (id, id2) = (item.id.clone(), item.id.clone());
    let name = if mark { format!("{name}, {}", item.kind().name()) } else { name };
    option(el().key(item.id.clone()), &name, selected)
        .a11y_action(action.key, verb, move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            run(&mut s.store, &act);
        })
        .w_full()
        .px(8.0)
        .pb(1.0)
        .child(card)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            s.store.select(Some(id.clone()));
            tx.focus("queue", false);
        })
        .on_secondary_press(move |s: &mut App, at: PointerPress, tx: &mut Tx| menus::row(s, &id2, at, tx))
}

/// The gap between the parts of a row's meta line, and the line's height: a chip or a badge on
/// it is taller than its text, and a row with one is no taller than a row without.
const META_GAP: f32 = 6.0;
const META_HEIGHT: f32 = 16.0;
/// The least the spring between a meta line's two ends keeps.
const META_SPRING: f32 = 4.0;
/// Narrower than this, an author's name is a letter and an ellipsis: it goes instead.
const AUTHOR_LEAST: f32 = 44.0;
/// The least a reference keeps when even its project's name has to be cut: the number and a few
/// letters before it.
pub const REFERENCE_LEAST: f32 = 64.0;

/// How wide a row's meta line is: the sidebar, less the row's margins, its card's padding and
/// the unread dot's column.
pub fn meta_line(s: &App) -> f32 {
    s.sidebar_shown() - 52.0
}

/// What a row's meta line has room for.
#[derive(Debug, PartialEq)]
struct MetaFit {
    /// The least the reference is drawn at: all of it, unless the line can't hold that.
    reference: f32,
    author: bool,
    /// The mark that a review was asked for again, which the reason line over it says in words.
    asked_again: bool,
    /// "2/4" for "2 of 4".
    short_place: bool,
}

/// What fits on a meta line `line` wide, given how wide its reference and its author's name are
/// whole, its place in a stack and how wide its badges are with and without the asked-again
/// mark. What gives way, in order: the author (once there's no room for more than a letter of
/// the name), the asked-again mark, the words of the place, and at last the reference's project.
fn fit_meta(line: f32, mark: bool, reference: f32, author: f32, place: Option<(usize, usize)>, badges: &dyn Fn(bool) -> f32) -> MetaFit {
    let lead = if mark { 12.0 + META_GAP } else { 0.0 };
    // Everything after the reference with the author gone: the spring, the place, the badges.
    let tail = |asked_again: bool, short_place: bool| {
        let place = place.map_or(0.0, |(at, of)| META_GAP + crate::ui::stack::place_chip_width(at, of, short_place));
        let badges = Some(badges(asked_again)).filter(|width| *width > 0.0).map_or(0.0, |width| META_GAP + width);
        META_GAP + META_SPRING + place + badges
    };
    // Beside an author, a long project's name takes no more than most of the line.
    let shared = reference.min(line * 0.6).ceil();
    let dot = rune::text::measure("·", &[], ui(12.0, 400.0), None).0;
    let for_author = line - lead - shared - 2.0 * META_GAP - dot - tail(true, false);
    if for_author >= author.min(AUTHOR_LEAST) {
        return MetaFit { reference: shared, author: true, asked_again: true, short_place: false };
    }
    let rungs = [(true, false), (false, false), (false, true)];
    let (asked_again, short_place) = rungs.into_iter().find(|&(asked, short)| lead + reference + tail(asked, short) <= line).unwrap_or((false, true));
    let room = (line - lead - tail(asked_again, short_place)).max(REFERENCE_LEAST);
    MetaFit { reference: if reference <= room { reference.ceil() } else { room.floor() }, author: false, asked_again, short_place }
}

/// A row's badges, and how wide they draw (nothing, with none). `asked_again` says whether the
/// mark of a review asked for again has room.
fn badges(p: &Pal, item: &MergeRequest, asked_again: bool) -> (El, f32) {
    const GAP: f32 = 5.0;
    let mut r = row().gap(GAP).center_y();
    let mut widths: Vec<f32> = Vec::new();
    if item.draft {
        let font = ui(11.0, MEDIUM);
        widths.push(rune::text::measure("Draft", &[], font, None).0.ceil() + 10.0);
        r = r.child(el().h(16.0).px(5.0).radius(4.0).fill(p.hover).center().child(text("Draft").font(font).color(p.secondary).single_line()));
    }
    if asked_again && item.was_re_requested() && item.my_state.needs_review() {
        widths.push(11.0);
        r = r.child(icon(&I::REFRESH, 11.0).color(p.tertiary).help("Review re-requested"));
    }
    if item.state == "merged" {
        widths.push(11.0);
        r = r.child(icon(&I::MERGE, 11.0).color(p.blue).help("Merged"));
    } else if item.state == "closed" {
        widths.push(11.0);
        r = r.child(icon(&I::CLOSED_CIRCLE, 11.0).color(p.tertiary).help("Closed"));
    } else if item.my_state != crate::data::models::ReviewState::Unreviewed {
        let _ = state_color;
        widths.push(11.0);
        r = r.child(state_icon(p, item.my_state, 11.0).help(item.my_state.label()));
    }
    if let (Some(pipe), true) = (item.pipeline, item.is_open()) {
        r = r.child(match pipe {
            crate::data::models::PipelineStatus::Failed => {
                widths.push(12.0);
                crate::ui::components::filled_mark(&I::DISC, &I::CLOSE, p.red, p.chrome, 12.0).help(format!("Pipeline: {}", pipe.label()))
            }
            _ => {
                widths.push(7.0);
                pipeline_dot(p, pipe)
            }
        });
    }
    let width = widths.iter().sum::<f32>() + GAP * widths.len().saturating_sub(1) as f32;
    (r, width)
}

fn empty_state(s: &App, p: &Pal) -> El {
    let store = &s.store;
    let forge = store.forge;
    if let (Some(error), None) = (store.error(), store.last_refreshed()) {
        // The forge's tool writes the command to run in backticks, which nothing here sets as code.
        return message(p, Some(&I::WARNING), &[&error.replace('`', "")]).child(
            ChromeButton::new("try-again", "Try Again").icon(&I::REFRESH, 13.0).style(Chrome::Field).build(p).on_press(|s: &mut App| s.store.refresh()),
        );
    }
    if store.mode == QueueMode::Mine && store.filter.is_empty() && store.mine_filter.is_some_and(|_| !store.mine_view().is_empty()) {
        return message(p, None, &["None of yours stand like that."]);
    }
    if !store.filter.is_empty() || store.author_filter.is_some() {
        let line = if store.filter.is_empty() { "Nothing from this author here.".to_string() } else { format!("Nothing matches “{}”", store.filter) };
        return message(p, None, &[&line]);
    }
    let done_days = prefs::read(|p| p.done_days);
    let (glyph, line) = match store.mode {
        QueueMode::ToReview => (&I::SEAL_CHECK, "No reviews waiting on you.".to_string()),
        QueueMode::Reviewed => (&I::TRAY, "Nothing you’ve reviewed is still open.".to_string()),
        QueueMode::Mine => match store.mine_error() {
            Some(error) => (&I::WARNING, format!("Couldn’t load yours: {error}")),
            None => (&I::TRAY, format!("None of your {} are open.", if store.combined() { "requests".to_string() } else { forge.plural_noun() })),
        },
        QueueMode::Done => (&I::TRAY, format!("Nothing merged or closed in the last {done_days} days.")),
    };
    message(p, Some(glyph), &[&line])
}

/// What the footer says of the last refresh: its words, whether they're a warning, and its tip.
fn refresh_status(store: &Store) -> Option<(String, bool, String)> {
    let last = store.last_refreshed()?;
    // With both accounts in the list, one down leaves the list up: the footer names it.
    let down: Vec<Forge> = if store.combined() { store.forges().into_iter().filter(|f| is_down(store, *f)).collect() } else { vec![] };
    let offline = store.error().filter(|e| !crate::data::limits::is_slow_down(e));
    let warning = offline.is_some() || !down.is_empty();
    let at = last.with_timezone(&chrono::Local).format("%H:%M").to_string();
    let label = match (&offline, store.from_cache(), short_time(last)) {
        (Some(_), _, _) => "Offline".to_string(),
        _ if !down.is_empty() => format!("{} offline", down.iter().map(|f| f.name()).collect::<Vec<_>>().join(" and ")),
        // Lists from the last run, until the refresh lands: say how old they are.
        // A duration ("3d"), not a date ("Nov 3"), which reads fine without "ago".
        (None, true, ago) if ago != "now" && !ago.ends_with(|c: char| c.is_ascii_digit()) => format!("Updated {ago} ago"),
        (None, _, ago) => format!("Updated {ago}"),
    };
    let tip = match offline {
        Some(error) => error,
        None if !down.is_empty() => format!("Its rows are as the last fetch left them, at {at}."),
        None if store.from_cache() => format!("Saved at {at}, from the last time Mrow ran. Refreshing…"),
        None => at,
    };
    Some((label, warning, tip))
}

const RESTART: &str = "Restart to Update";

fn footer(s: &App, p: &Pal, dark: bool) -> El {
    let store = &s.store;
    let ready = s.updater.ready();
    // An update waiting takes the place of when the queue last updated, and never of a warning:
    // an account that's down is said beside it, with its error a tip away.
    let status = refresh_status(store).filter(|(_, warning, _)| ready.is_none() || *warning);
    let status_font = ui(12.0, 400.0);
    // What the row holds between its padding: Settings, the status, the update, the appearance
    // button, a gap between each and the spring. With an update waiting, its pill shortens to
    // "Update" before Settings gives up its word, and the status is never what gives way first.
    let room = s.sidebar_shown() - 16.0;
    let settings_width = |word: bool| if word { 20.0 + 13.0 + 7.0 + rune::text::measure("Settings", &[], ui(13.0, MEDIUM), None).0.ceil() } else { 28.0 };
    let status_width = status.as_ref().map_or(0.0, |(label, ..)| 4.0 + rune::text::measure(label, &[], status_font, None).0.ceil());
    let needs = |word: bool, pill: &str| settings_width(word) + 4.0 + status_width + 4.0 + update_width(pill) + 4.0 + 28.0;
    let (word, pill) = match ready {
        None => (true, None),
        Some(_) => {
            let (word, pill) =
                [(true, RESTART), (true, "Update"), (false, "Update")].into_iter().find(|&(word, pill)| needs(word, pill) <= room).unwrap_or((false, "Update"));
            (word, Some(pill))
        }
    };
    // Dragged narrow, or beside an update, the keys move into a tip.
    let wide = word && pill.is_none() && s.sidebar_shown() >= 280.0;
    let settings = ChromeButton::new("settings", "Settings").icon(&I::GEAR, 13.0);
    let settings = if word { settings.style(Chrome::Text).keys(actions::keys_for("settings").filter(|_| wide)).build(p) } else { settings.build(p) };
    let settings = if wide || !word { settings } else { settings.tip_if_keys("Settings", "settings") };
    let mut r = row().key("footer").padding(8.0).gap(4.0).center_y().child(settings.on_press(actions::show_settings)).child(el().grow(1.0));
    if let Some((label, warning, tip)) = status {
        r = r.child(
            text(label)
                .key("refresh-status")
                .font(status_font)
                .color(if warning { p.red } else { p.tertiary })
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0)
                // Twice the row’s gap before the Update pill: at 4 points the two read as one control.
                .mr(if pill.is_some() { 4.0 } else { 0.0 })
                .help(tip),
        );
    }
    if let (Some(ready), Some(pill)) = (ready, pill) {
        r = r.child(update_button(p, &ready.version, pill));
    }
    let bar = r.child(ChromeButton::new("appearance", "Switch Appearance").icon(&I::APPEARANCE, 14.0).build(p).on_press(move |_: &mut App| {
        prefs::update(|p| p.appearance = if dark { Appearance::Light } else { Appearance::Dark });
        crate::platform::apply_appearance();
    }));
    match slowed_note(store, p) {
        Some(note) => col().w_full().child(note).child(bar),
        None => bar,
    }
}

/// What a forge that asked Mrow to slow down says, on a line of its own over the footer: it's
/// too long to share the footer's row, and its time is the part that matters.
fn slowed_note(store: &Store, p: &Pal) -> Option<El> {
    let (forge, until) = store.slowed_down(chrono::Utc::now())?;
    let at = crate::data::limits::time_of_day(until);
    let line = format!("{} asked Mrow to slow down · trying again at {at}", forge.name());
    // The time stays with its words: wrapped, the line ended "at 02:13" on its own.
    let together = line.find("trying").unwrap_or(line.len())..line.len();
    let tip = format!("{} asked Mrow to slow down, so its refreshes wait until {at}. Refresh asks now.", forge.name());
    Some(
        col()
            .key("slowed-down")
            .role("status")
            .w_full()
            .label(line.clone())
            .px(16.0)
            .pt(8.0)
            .child(text(line).font(ui(12.0, 400.0)).color(p.tertiary).wrap().no_wrap_range(together).w_full().help(tip)),
    )
}

fn update_font() -> rune::TextStyle {
    ui(12.0, SEMIBOLD)
}

/// How wide [`update_button`] draws with `words` on it.
fn update_width(words: &str) -> f32 {
    18.0 + rune::text::measure(words, &[], update_font(), None).0.ceil()
}

/// A downloaded update, waiting on a restart: a Tab stop like every button, the last thing the
/// footer says. `words` is what's on it ("Update" where there's no room for all of it).
fn update_button(p: &Pal, version: &str, words: &str) -> El {
    reach(p, row().key("restart-update"))
        .role("button")
        .label(RESTART)
        .h(22.0)
        .px(9.0)
        .center_y()
        .radius(11.0)
        .fill(p.accent_soft)
        .hover(p.accent.alpha(0.22))
        .press(p.accent.alpha(0.28))
        .child(text(words.to_string()).font(update_font()).color(p.accent).single_line())
        .help(format!("Mrow {version} is downloaded. Restarting puts it in place."))
        .on_press(actions::restart_to_update)
}

#[cfg(test)]
mod tests {
    use rune::{Key, KeyEvent, Runtime};

    use super::*;

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn click_at(rt: &mut Runtime<App>, (x, y): (f32, f32)) {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    }

    fn press(rt: &mut Runtime<App>, key: Key) {
        rt.key(KeyEvent::from(key));
        frames(rt);
    }

    fn filtering(rt: &Runtime<App>) -> bool {
        rt.find_by_role("textbox", "Filter merge requests").is_ok_and(|field| field.focused)
    }

    /// The window on a made-up scene, the list holding the keyboard as it does after a click on
    /// a row.
    fn window(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, tx| {
            scene(s);
            tx.focus(LIST, true);
        });
        frames(&mut rt);
        rt
    }

    /// A queue too long for the window: the fixture's reviews and twenty more like the first.
    fn long(s: &mut App) {
        crate::scene_snoozed_folded(s);
        let first = s.store.selected().cloned().expect("a review");
        if let Some(a) = s.store.accounts.get_mut(&crate::data::forge::Forge::Gitlab) {
            a.open.extend((0..20).map(|n| {
                let mut more = first.clone();
                more.iid = format!("9{n:02}");
                more.id = format!("{}-{n}", first.id);
                more.title = format!("Ledger paging, part {n}");
                more.requested_at = first.requested_at - chrono::Duration::days(n + 9);
                more
            }));
        }
    }

    fn element(rt: &Runtime<App>, path: &str) -> Option<rune::ElementInfo> {
        rt.elements().into_iter().find(|e| e.path.ends_with(path))
    }

    /// The key of whatever holds the keyboard.
    fn focus(rt: &Runtime<App>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key)
    }

    /// The row of a head's button, when the keyboard is on one.
    fn on_head(rt: &Runtime<App>) -> Option<String> {
        let at = rt.elements().into_iter().find(|e| e.focused)?;
        stops(&rt.state.store).into_iter().find_map(|stop| match stop {
            Stop::Head(head)
                if at.key.as_deref() == Some(head.button)
                    && rt.elements().iter().any(|e| e.key.as_deref() == Some(head.row.as_str()) && at.path.starts_with(&e.path)) =>
            {
                Some(head.row)
            }
            _ => None,
        })
    }

    /// Whether the selected request's row is drawn whole inside the list.
    fn selection_in_view(rt: &Runtime<App>) -> bool {
        let id = rt.state.store.selected_id.clone().expect("a selection");
        let list = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(LIST)).expect("the list").rect;
        let row = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(id.as_str())).unwrap_or_else(|| panic!("{id} has a row")).rect;
        row[1] >= list[1] - 0.5 && row[1] + row[3] <= list[1] + list[3] + 0.5
    }

    fn requests(store: &Store) -> Vec<String> {
        stops(store)
            .into_iter()
            .filter_map(|stop| match stop {
                Stop::Request(id) => Some(id),
                Stop::Head(_) => None,
            })
            .collect()
    }

    /// What a screen reader is told of the element keyed `key`.
    fn told(rt: &Runtime<App>, key: &str) -> rune::rune_json::Value {
        fn find<'a>(v: &'a rune::rune_json::Value, key: &str) -> Option<&'a rune::rune_json::Value> {
            if v["key"] == key {
                return Some(v);
            }
            v["children"].as_array()?.iter().find_map(|c| find(c, key))
        }
        find(&rt.accessibility_json(), key).cloned().unwrap_or_else(|| panic!("{key} is in the accessibility tree"))
    }

    fn states(node: &rune::rune_json::Value) -> Vec<String> {
        node["states"].as_array().map(|all| all.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default()
    }

    #[test]
    fn the_keys_stand_on_what_the_store_steps_through() {
        let _serial = crate::test_support::serial();
        for scene in
            [crate::scene_to_review, crate::scene_waiting, crate::scene_snoozed, crate::scene_mine, crate::scene_mine_open, crate::scene_mine_snoozed, long]
        {
            let rt = window(scene);
            let visible: Vec<String> = rt.state.store.visible_items().into_iter().map(|m| m.id).collect();
            assert!(!visible.is_empty());
            assert_eq!(requests(&rt.state.store), visible);
        }
    }

    #[test]
    fn home_end_and_the_paging_keys_move_through_a_long_list_and_keep_the_row_in_view() {
        let _serial = crate::test_support::serial();
        let mut rt = window(long);
        let all = requests(&rt.state.store);
        assert!(all.len() >= 20, "{} requests", all.len());
        let at = |rt: &Runtime<App>| all.iter().position(|id| Some(id) == rt.state.store.selected_id.as_ref());
        assert_eq!(at(&rt), Some(0));
        let list = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(LIST)).expect("the list").rect;
        let page = list_nav::page_size(list[3], ROW_HEIGHT);
        assert!(page > 1 && page < all.len() - 1, "a page of {page} is part of the list");

        press(&mut rt, Key::PageDown);
        assert_eq!(at(&rt), Some(page), "a page down is what the list shows, less a row");
        assert!(selection_in_view(&rt));
        press(&mut rt, Key::Down);
        assert_eq!(at(&rt), Some(page + 1));
        press(&mut rt, Key::Up);
        press(&mut rt, Key::PageUp);
        assert_eq!(at(&rt), Some(0));
        assert!(selection_in_view(&rt));
        press(&mut rt, Key::Up);
        assert_eq!(at(&rt), Some(0), "it stops at the top");

        // End is the last row the keys stand on, which here is the snoozed fold's head, under
        // the head of those waiting on their authors; the last request is a step above both,
        // scrolled into view.
        press(&mut rt, Key::End);
        assert_eq!(on_head(&rt).as_deref(), Some("snoozed"));
        assert_eq!(at(&rt), Some(0), "a head is no request: the selection stays");
        press(&mut rt, Key::Up);
        assert_eq!(on_head(&rt).as_deref(), Some("waiting"));
        press(&mut rt, Key::Up);
        assert_eq!(at(&rt), Some(all.len() - 1));
        assert_eq!(focus(&rt).as_deref(), Some(LIST), "and the list has the keyboard again");
        assert!(selection_in_view(&rt));
        press(&mut rt, Key::Home);
        assert_eq!(at(&rt), Some(0));
        assert!(selection_in_view(&rt));

        // j and k step as they always have, and Return still opens the request in the browser.
        press(&mut rt, Key::Text("j".into()));
        press(&mut rt, Key::Text("j".into()));
        press(&mut rt, Key::Text("k".into()));
        assert_eq!(at(&rt), Some(1));
        // A modifier leaves the key to whatever command has it.
        rt.key(KeyEvent { key: Key::Down, mods: rune::Mods { alt: true, ..Default::default() } });
        frames(&mut rt);
        assert_eq!(at(&rt), Some(1));
    }

    #[test]
    fn a_folds_head_takes_the_keyboard_and_says_whether_it_is_open() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_waiting);
        let all = requests(&rt.state.store);
        let regular = rt.state.store.sections().iter().map(|s| s.items.len()).sum::<usize>();
        assert!(rt.state.store.waiting_open && !rt.state.store.snoozed_open);
        let head = |rt: &Runtime<App>, row: &str| element(rt, &format!("{row}/{HEAD}")).unwrap_or_else(|| panic!("{row} has a head"));
        let waiting = head(&rt, "waiting");
        assert_eq!((waiting.role, waiting.expanded, waiting.focusable), ("button", Some(true), true));
        assert_eq!(head(&rt, "snoozed").expanded, Some(false));

        // The arrows stop on a head on their way down the list; j passes it by.
        rt.update(|s, _| s.store.select(Some(all[regular - 1].clone())));
        frames(&mut rt);
        press(&mut rt, Key::Text("j".into()));
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&all[regular]), "j goes from request to request");
        press(&mut rt, Key::Up);
        assert_eq!(on_head(&rt).as_deref(), Some("waiting"));
        let waiting = head(&rt, "waiting");
        assert!(waiting.focused && waiting.focus_visible, "it shows the keyboard on it");
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&all[regular]), "and selects nothing");

        // Left closes it, Right opens it, Return and Space turn it over; the keyboard stays put.
        press(&mut rt, Key::Left);
        assert!(!rt.state.store.waiting_open);
        assert_eq!(head(&rt, "waiting").expanded, Some(false));
        assert_eq!(states(&told(&rt, HEAD)).iter().filter(|s| *s == "collapsed").count(), 1, "a reader hears it closed");
        press(&mut rt, Key::Left);
        assert!(!rt.state.store.waiting_open, "closed stays closed");
        press(&mut rt, Key::Enter);
        assert!(rt.state.store.waiting_open);
        press(&mut rt, Key::Text(" ".into()));
        assert!(!rt.state.store.waiting_open);
        press(&mut rt, Key::Right);
        assert!(rt.state.store.waiting_open);
        assert_eq!(on_head(&rt).as_deref(), Some("waiting"));
        assert!(!rt.state.store.snoozed_open, "one head opens its own fold alone");

        // Down goes into the fold it opened, k comes back out past the head.
        press(&mut rt, Key::Down);
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&all[regular]));
        assert_eq!(focus(&rt).as_deref(), Some(LIST));
        press(&mut rt, Key::Text("k".into()));
        assert_eq!(rt.state.store.selected_id.as_ref(), Some(&all[regular - 1]));

        // On a request, Right and Left still open and close every fold at once.
        press(&mut rt, Key::Right);
        assert!(rt.state.store.waiting_open && rt.state.store.snoozed_open);
        press(&mut rt, Key::Left);
        assert!(!rt.state.store.waiting_open && !rt.state.store.snoozed_open);

        // A click on a head opens it and leaves the keyboard where it was, with no ring.
        let at = head(&rt, "snoozed").rect;
        click_at(&mut rt, (at[0] + at[2] / 2.0, at[1] + at[3] / 2.0));
        assert!(rt.state.store.snoozed_open);
        assert!(!head(&rt, "snoozed").focused);
        // Tab passes the heads by: the list is one stop.
        rt.update(|_, tx| tx.focus(LIST, true));
        frames(&mut rt);
        press(&mut rt, Key::Tab);
        assert_eq!(on_head(&rt), None);
        assert_ne!(focus(&rt).as_deref(), Some(LIST));
    }

    #[test]
    fn a_stacks_head_opens_and_folds_it_from_the_keyboard() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_mine);
        let heads = |rt: &Runtime<App>| -> Vec<Head> {
            stops(&rt.state.store)
                .into_iter()
                .filter_map(|stop| match stop {
                    Stop::Head(head) => Some(head),
                    Stop::Request(_) => None,
                })
                .collect()
        };
        let stack = heads(&rt).into_iter().find(|head| head.row.starts_with("stack-")).expect("a stack with a part on me");
        let Folds::Stack(key) = stack.folds.clone() else { panic!("a stack's head") };
        assert!(!stack.open);
        let shown = requests(&rt.state.store).len();

        // Walk down to it with the arrows.
        for _ in 0..stops(&rt.state.store).len() {
            if on_head(&rt).as_deref() == Some(stack.row.as_str()) {
                break;
            }
            press(&mut rt, Key::Down);
        }
        assert_eq!(on_head(&rt).as_deref(), Some(stack.row.as_str()));
        let button = element(&rt, &format!("/{HEAD}")).filter(|e| e.focused).or_else(|| rt.elements().into_iter().find(|e| e.focused)).expect("the head");
        assert_eq!((button.role, button.expanded), ("button", Some(false)));
        press(&mut rt, Key::Right);
        assert!(rt.state.store.open_stacks.contains(&key));
        assert!(requests(&rt.state.store).len() > shown, "every part shows");
        assert_eq!(on_head(&rt).as_deref(), Some(stack.row.as_str()));
        assert_eq!(rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.expanded), Some(true));
        press(&mut rt, Key::Text(" ".into()));
        assert!(!rt.state.store.open_stacks.contains(&key));
        assert_eq!(requests(&rt.state.store).len(), shown);
        assert_eq!(on_head(&rt).as_deref(), Some(stack.row.as_str()), "the keyboard stays on the head");

        // The line that counts the folded parts opens the stack too, and hands the keyboard to
        // the stack's head when it goes.
        let folded = heads(&rt).into_iter().find(|head| head.row.starts_with("fold-")).expect("parts folded away");
        rt.update(move |s, tx| stand_on(s, tx, &Stop::Head(folded.clone())));
        frames(&mut rt);
        assert!(on_head(&rt).is_some_and(|row| row.starts_with("fold-")));
        press(&mut rt, Key::Enter);
        assert!(rt.state.store.open_stacks.contains(&key));
        assert_eq!(on_head(&rt).as_deref(), Some(stack.row.as_str()));
    }

    #[test]
    fn a_row_reads_as_an_option_with_its_place_in_the_list() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_waiting);
        let all = requests(&rt.state.store);
        let selected = rt.state.store.selected_id.clone().expect("a selection");
        let item = rt.state.store.selected().cloned().unwrap();

        let list = told(&rt, LIST);
        assert_eq!((list["role"].as_str(), list["name"].as_str()), (Some("list-box"), Some("To review")));
        assert_eq!(list["activeDescendant"].as_str(), Some(selected.as_str()), "the selected row is the one the keys are on");

        let row = told(&rt, &selected);
        let at = all.iter().position(|id| *id == selected).unwrap();
        assert_eq!(row["role"].as_str(), Some("list-box-option"));
        let reason = crate::data::mine::review_reason(&item).expect("a reason");
        assert_eq!(
            row["name"].as_str(),
            Some(format!("{}, {}, {}, {reason}", display_title(&item), item.short_reference(), item.author.name).as_str()),
            "the name carries the reason the row doesn't show"
        );
        // Its place is its own; how many there are is said once, by the rows' container.
        assert_eq!((row["position"].as_u64(), told(&rt, "rows")["setSize"].as_u64()), (Some(at as u64 + 1), Some(all.len() as u64)));
        assert!(states(&row).contains(&"selected".to_string()), "{row}");
        assert!(row["children"].as_array().is_none_or(|inside| inside.is_empty()), "its texts are the row's name, not rows of their own: {row}");

        // Another row is an option too, not the selected one; one in a fold counts on from the list.
        let other = all.iter().find(|id| **id != selected).unwrap();
        let other = told(&rt, other);
        assert_eq!(other["role"].as_str(), Some("list-box-option"));
        assert!(states(&other).contains(&"unselected".to_string()), "{other}");
        let waiting = told(&rt, all.last().unwrap());
        assert_eq!(waiting["position"].as_u64(), Some(all.len() as u64));
        assert!(waiting["name"].as_str().is_some_and(|name| name.ends_with("No new commits")), "{waiting}");
        assert_eq!(waiting["customActions"][0]["description"].as_str(), Some("Review again"), "its hover button is an action of the row's");

        // A section's title names a group, and has no place among the requests.
        // Which day leads the list is the clock's to say: a request three hours old is
        // yesterday's until three in the morning, and today's after.
        let title = rt.elements().into_iter().find(|e| e.role == "group" && matches!(e.label.as_deref(), Some("Yesterday" | "Today"))).expect("a title");
        assert!(title.path.contains("/rows/"));
        let day = title.label.clone().unwrap_or_default();
        let title = told(&rt, &format!("h-{day}"));
        assert_eq!((title["role"].as_str(), title["name"].as_str()), (Some("group"), Some(day.as_str())));
        assert!(title["position"].is_null() && title["setSize"].is_null(), "{title}");
        assert!(told(&rt, "waiting")["position"].is_null(), "nor has a fold's head");
        let mine = |key: &str| key == LIST || key == HEAD || key.starts_with("h-") || all.iter().any(|id| id == key);
        let issues: Vec<_> = rt.a11y_audit().into_iter().filter(|issue| issue.key.as_deref().is_some_and(mine)).collect();
        assert!(issues.is_empty(), "{issues:?}");
    }

    /// A line of Mine's checklist that goes somewhere (the failed job, the open thread, the part
    /// below) is a button, so the keyboard reaches it; and nothing that takes a press or the
    /// keyboard in this window is left without a name.
    #[test]
    fn the_checklist_lines_that_go_somewhere_are_tab_stops_and_every_control_has_a_name() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_mine_stack);
        let lines: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| e.role == "button" && e.path.contains("/checks/")).collect();
        assert!(!lines.is_empty(), "the stack's part has a line that goes to the part below");
        for line in &lines {
            assert!(line.focusable, "{:?} takes the keyboard", line.label);
        }
        let nameless: Vec<String> = rt.elements().into_iter().filter(|e| e.focusable && e.label.as_deref().unwrap_or("").is_empty()).map(|e| e.path).collect();
        assert!(nameless.is_empty(), "{nameless:?}");
    }

    #[test]
    fn an_ordinary_row_is_two_lines_of_title_and_one_of_meta() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_waiting);
        let heights: Vec<(String, f32)> =
            rt.elements().into_iter().filter(|e| e.role == "option").map(|e| (e.key.clone().unwrap_or_default(), e.rect[3])).collect();
        eprintln!("ROW HEIGHTS {heights:?}");
        for item in rt.state.store.sections().into_iter().flat_map(|s| s.items) {
            let (_, height) = heights.iter().find(|(key, _)| *key == item.id).expect("a row");
            let news = crate::data::mine::news_reason(&item).is_some();
            assert!(*height <= if news { 92.0 } else { 72.0 }, "{} is {height} tall", item.title);
        }
    }

    #[test]
    fn a_title_leaves_its_draft_marker_to_the_badge() {
        let _serial = crate::test_support::serial();
        let mut item = window(crate::scene_waiting).state.store.selected().cloned().expect("a request");
        for (title, shown) in [
            ("Draft: move PDFs", "move PDFs"),
            ("WIP:  move PDFs", "move PDFs"),
            ("[Draft] move PDFs", "move PDFs"),
            ("Drafting a plan", "Drafting a plan"),
            ("Draft:", "Draft:"),
        ] {
            item.title = title.into();
            assert_eq!(display_title(&item), shown);
        }
    }

    #[test]
    fn a_forge_that_asked_for_slower_says_so_in_the_footer_and_isnt_offline() {
        let _serial = crate::test_support::serial();
        let rt = window(crate::scene_slowed_down);
        let said = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("slowed-down")).and_then(|e| e.label).expect("a line over the footer");
        assert!(said.starts_with("GitHub asked Mrow to slow down · trying again at "), "{said}");
        let (hh, mm) = said.rsplit_once(' ').unwrap().1.split_once(':').expect("a time of day");
        assert!(hh.len() == 2 && mm.len() == 2, "{said}");
        assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some("Offline")), "the lists are what it had, not offline");
    }

    #[test]
    fn a_first_load_outlines_the_queue_where_its_rows_land() {
        let _serial = crate::test_support::serial();
        for mode in [QueueMode::ToReview, QueueMode::Mine] {
            let mut rt = window(crate::scene_queue_loading);
            rt.update(|s, _| s.store.set_mode(mode));
            frames(&mut rt);
            let status = rt.find_by_role("status", "Asking GitLab…").expect("it says what it's waiting on");
            assert!(status.path.contains("/queue/"));
            let outlined: Vec<rune::ElementInfo> =
                rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|key| key.starts_with("outline-"))).collect();
            assert_eq!(outlined.len(), OUTLINED);
            let tall = if mode == QueueMode::Mine { crate::ui::mine::ROW_HEIGHT } else { ROW_HEIGHT };
            assert!(outlined.iter().all(|row| row.rect[3] == tall), "each as tall as the list takes a row to be");
            assert!(rt.elements().iter().all(|e| e.role != "option"), "no request yet");
            let first = outlined[0].rect[1];

            // The lists arrive: the first request is where the first outlined row was.
            rt.update(|s, _| {
                crate::fixture(s);
                s.store.set_mode(mode);
                s.store.is_loading = false;
            });
            frames(&mut rt);
            assert!(rt.find_by_role("status", "Asking GitLab…").is_err());
            let row = rt.elements().into_iter().find(|e| e.role == "option").expect("a request");
            assert_eq!(row.rect[1], first, "{mode:?}: nothing jumps");

            // A refresh of lists already here keeps them on screen.
            rt.update(|s, _| s.store.is_loading = true);
            frames(&mut rt);
            assert!(rt.find_by_role("status", "Asking GitLab…").is_err());
            assert!(rt.elements().iter().any(|e| e.role == "option"));
        }
    }

    #[test]
    fn the_filter_clears_and_hands_the_keyboard_to_the_list() {
        let _serial = crate::test_support::serial();
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| crate::scene_to_review(s));
        frames(&mut rt);
        let field = rt.find("filter").expect("the filter");
        assert!(rt.find_by_role("button", "Clear the filter").is_err(), "nothing to clear yet");

        // Its button clears it and leaves the caret there for the next filter.
        click_at(&mut rt, field);
        press(&mut rt, Key::Text("ledger".into()));
        assert_eq!(rt.state.store.filter, "ledger");
        let clear = rt.find_by_role("button", "Clear the filter").expect("a clear button once there's text").rect;
        click_at(&mut rt, (clear[0] + clear[2] / 2.0, clear[1] + clear[3] / 2.0));
        assert_eq!((rt.state.filter.text.as_str(), rt.state.store.filter.as_str()), ("", ""));
        assert!(filtering(&rt));
        press(&mut rt, Key::Text("hooks".into()));
        assert_eq!(rt.state.store.filter, "hooks", "typing still goes to the field");

        // Escape clears it too, and goes back to the list.
        press(&mut rt, Key::Escape);
        assert_eq!((rt.state.filter.text.as_str(), rt.state.store.filter.as_str()), ("", ""));
        assert!(!filtering(&rt));

        // Down moves into the list, a row on, and keeps the filter.
        let before = rt.state.store.selected_id.clone();
        click_at(&mut rt, field);
        press(&mut rt, Key::Text("e".into()));
        press(&mut rt, Key::Down);
        assert!(!filtering(&rt));
        assert_eq!(rt.state.store.filter, "e");
        assert_ne!(rt.state.store.selected_id, before, "the selection moved a row");
    }

    #[test]
    fn mines_filters_are_one_tab_stop_the_arrows_move_through_and_say_which_is_on() {
        use crate::data::mine::Standing;
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_mine);
        // Tab comes to the row once, on the chip that's on.
        let mut stops: Vec<String> = Vec::new();
        for _ in 0..60 {
            press(&mut rt, Key::Tab);
            match focus(&rt) {
                Some(key) if stops.contains(&key) => break,
                Some(key) => stops.push(key),
                None => {}
            }
        }
        let chips: Vec<&String> = stops.iter().filter(|key| key.starts_with("standing-")).collect();
        assert_eq!(chips, ["standing-all"], "one stop for the row: {stops:?}");

        rt.update(|_, tx| tx.focus("standing-all", true));
        frames(&mut rt);
        press(&mut rt, Key::Right);
        assert_eq!(focus(&rt).as_deref(), Some("standing-ready"));
        assert_eq!(rt.state.store.mine_filter, None, "the arrows move the keyboard, and filter nothing");
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.store.mine_filter, Some(Standing::Ready));
        assert_eq!(focus(&rt).as_deref(), Some("standing-ready"), "the keyboard stays on the chip it pressed");
        let pressed = |rt: &Runtime<App>, key: &str| states(&told(rt, key)).iter().any(|state| state == "checked");
        assert!(pressed(&rt, "standing-ready"), "{}", told(&rt, "standing-ready"));
        assert!(!pressed(&rt, "standing-all"));
        assert_eq!(told(&rt, "standing-ready")["role"], "button");
        press(&mut rt, Key::End);
        assert_eq!(focus(&rt).as_deref(), Some("standing-draft"));
        press(&mut rt, Key::Text(" ".into()));
        assert_eq!(rt.state.store.mine_filter, Some(Standing::Draft));
        press(&mut rt, Key::Text(" ".into()));
        assert_eq!(rt.state.store.mine_filter, None, "pressing the one that's on shows everything again");
        assert!(pressed(&rt, "standing-all"));
    }

    #[test]
    fn the_palette_has_a_command_for_each_of_mines_filters_on_the_mine_list_alone() {
        use crate::data::mine::Standing;
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_mine);
        let ids = ["mine-all", "mine-ready", "mine-needs-you", "mine-waiting", "mine-draft"];
        let offered = |rt: &Runtime<App>| -> Vec<&'static str> { actions::listed(&rt.state).into_iter().map(|c| c.id).filter(|id| ids.contains(id)).collect() };
        assert_eq!(offered(&rt), ids);
        for (id, standing) in ids.into_iter().zip([None, Some(Standing::Ready), Some(Standing::NeedsYou), Some(Standing::Waiting), Some(Standing::Draft)]) {
            assert_eq!(crate::ui::mine::filter_command(standing), id);
            let run = actions::listed(&rt.state).into_iter().find(|c| c.id == id).expect("listed").run;
            rt.update(|s, _| s.store.mine_filter = Some(Standing::Held));
            rt.update(|s, tx| run(s, tx));
            assert_eq!(rt.state.store.mine_filter, standing, "{id}");
        }
        rt.update(|s, _| s.store.set_mode(QueueMode::ToReview));
        assert!(offered(&rt).is_empty(), "none of them off the Mine list");
    }

    /// The window at a sidebar width, on a scene.
    fn window_at(window: f32, width: f32, scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs { sidebar_width: width as f64, ..prefs::Prefs::default() }));
        let mut rt = crate::window_app().headless_runtime((window, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt);
        rt
    }

    #[test]
    fn a_meta_line_gives_up_the_author_then_the_asked_again_mark_then_the_places_words() {
        let badges = |asked_again: bool| if asked_again { 80.0 } else { 64.0 };
        let none = |_: bool| 0.0;
        // Room for everything.
        assert_eq!(fit_meta(248.0, false, 80.0, 70.0, None, &none), MetaFit { reference: 80.0, author: true, asked_again: true, short_place: false });
        // Room for most of a name: it's cut, not dropped.
        assert!(fit_meta(160.0, false, 80.0, 70.0, None, &none).author);
        // A name shorter than the least stays whole or goes.
        assert!(fit_meta(132.0, false, 80.0, 24.0, None, &none).author);
        // No room for more than a letter: the author goes, and the reference is whole.
        let fit = fit_meta(196.0, true, 80.0, 70.0, None, &badges);
        assert_eq!(fit, MetaFit { reference: 80.0, author: false, asked_again: true, short_place: false });
        // Nor for the mark of a review asked again, which the line over it says in words.
        let fit = fit_meta(188.0, true, 80.0, 70.0, None, &badges);
        assert_eq!(fit, MetaFit { reference: 80.0, author: false, asked_again: false, short_place: false });
        // The worst a row carries in the narrowest sidebar: the mark and the words go, and the
        // reference gives up its project's first letters, never its number.
        let fit = fit_meta(188.0, true, 86.0, 70.0, Some((2, 4)), &badges);
        assert!(!fit.author && !fit.asked_again && fit.short_place, "{fit:?}");
        assert!(fit.reference >= REFERENCE_LEAST && fit.reference <= 86.0, "{fit:?}");
        // A project name longer than the line shares it with the author.
        let fit = fit_meta(248.0, false, 300.0, 70.0, None, &none);
        assert!(fit.author && fit.reference <= 248.0 * 0.6 + 1.0, "{fit:?}");
    }

    #[test]
    fn nothing_on_a_row_runs_past_its_edge_in_a_narrow_sidebar() {
        let _serial = crate::test_support::serial();
        let scenes: [(&str, fn(&mut App)); 5] = [
            ("crowded", crate::scene_queue_crowded),
            ("review", crate::scene_review_stack),
            ("mine", crate::scene_mine),
            ("mine open", crate::scene_mine_open),
            ("snoozed", crate::scene_snoozed),
        ];
        for (name, scene) in scenes {
            for (window, width) in [(760.0, 240.0), (760.0, 250.0), (1240.0, 240.0), (1240.0, 300.0)] {
                let rt = window_at(window, width, scene);
                let rows = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("rows")).expect("the rows");
                // Inside a row's margin and its card's padding.
                let edge = width - 8.0 - 12.0 + 0.5;
                let mut drawn = 0;
                for e in rt.elements().into_iter().filter(|e| e.path.starts_with(&rows.path) && e.path != rows.path) {
                    // A row's own box, its card and a head's button run to the row's margin; what's in them stops at the padding.
                    let within = if e.text.is_some() { edge } else { width + 0.5 };
                    assert!(e.rect[0] + e.rect[2] <= within, "{name} at {width}: {:?} {:?} ends at {}", e.key, e.text, e.rect[0] + e.rect[2]);
                    drawn += 1;
                }
                assert!(drawn > 10, "{name} at {width}: the rows are drawn");
            }
        }
        // The crowded row at its narrowest names no author, and keeps its number.
        let rt = window_at(1240.0, 240.0, crate::scene_queue_crowded);
        let id = "gitlab:fieldnotes/ledger!214";
        let row = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(id)).expect("its row");
        let texts: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&row.path)).filter_map(|e| e.text).collect();
        assert!(texts.iter().any(|t| t == "2/4") && texts.iter().any(|t| t == "Draft"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.contains("Maya Lindqvist")), "{texts:?}");
        // The row still says it all aloud.
        let said = told(&rt, id)["name"].as_str().unwrap_or_default().to_string();
        assert!(said.contains("Maya Lindqvist") && said.contains("part 2 of 4"), "{said}");
    }

    /// The element keyed `key`, when it's drawn.
    fn keyed(rt: &Runtime<App>, key: &str) -> Option<rune::ElementInfo> {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key))
    }

    /// The texts drawn inside the element keyed `key`, in order.
    fn texts_in(rt: &Runtime<App>, key: &str) -> Vec<String> {
        let within = keyed(rt, key).unwrap_or_else(|| panic!("no element {key}"));
        rt.elements().into_iter().filter(|e| e.path.starts_with(&within.path)).filter_map(|e| e.text).collect()
    }

    #[test]
    fn before_an_account_works_the_sidebar_shows_whose_it_would_be_and_nothing_to_press_but_settings() {
        let _serial = crate::test_support::serial();
        for (window, width) in [(1240.0, 300.0), (760.0, 300.0), (1240.0, 240.0)] {
            let rt = window_at(window, width, crate::scene_first_run);
            // The forge's monogram, its name, and where it stands.
            assert_eq!(texts_in(&rt, "account"), ["GL", "GitLab", "Not signed in"]);
            assert!(!keyed(&rt, "account").expect("the head").focusable, "there's no account to switch to");
            for gone in ["mode-0", "filter", "author", "sort", "inbox-bell", "try-again"] {
                assert!(keyed(&rt, gone).is_none(), "{gone} has nothing to act on");
            }
            // The card says what's wrong, once, and has the one button that looks again.
            assert!(keyed(&rt, "check-again").is_some());
            let said: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).filter(|t| t.contains("rejected") || t == "Offline").collect();
            assert!(said.is_empty(), "{said:?}");
            assert!(keyed(&rt, "settings").is_some() && keyed(&rt, "appearance").is_some());
        }
        // One account answering brings the whole sidebar back.
        let mut rt = window_at(1240.0, 300.0, crate::scene_first_run);
        rt.update(|s, _| {
            let gitlab = s.store.accounts.entry(Forge::Gitlab).or_default();
            gitlab.error = None;
            gitlab.me = Some(crate::data::models::Person::new("robin", "Robin"));
        });
        frames(&mut rt);
        assert!(keyed(&rt, "mode-0").is_some() && keyed(&rt, "inbox-bell").is_some() && keyed(&rt, "account").is_some_and(|e| e.focusable));
    }

    #[test]
    fn a_failed_load_wraps_inside_the_sidebar_without_its_backticks() {
        let _serial = crate::test_support::serial();
        // Signed in, as far as the store knows, and the first fetch failed: no first-run card.
        fn scene(s: &mut App) {
            s.store.offline = true;
            let cli = Forge::Gitlab.cli();
            let error = cli.tidy("no authentication source is provided. Login first", 4);
            s.store.accounts.insert(Forge::Gitlab, crate::data::store::Account { error: Some(error), ..Default::default() });
            prefs::update(|p| p.github_enabled = false);
        }
        for (window, width) in [(760.0, 240.0), (760.0, 250.0), (1240.0, 300.0)] {
            let mut rt = window_at(window, width, |_| {});
            rt.update(|s, _| scene(s));
            frames(&mut rt);
            if crate::data::first_run::rows(&rt.state.store).is_some() {
                // The store reads this failure as a sign-in missing: the card has it.
                assert!(keyed(&rt, "try-again").is_none());
                continue;
            }
            let message = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.contains("rejected"))).expect("the message");
            assert!(!message.text.as_deref().unwrap_or_default().contains('`'), "{:?}", message.text);
            assert!(message.rect[0] >= 8.0 && message.rect[0] + message.rect[2] <= width - 8.0, "width {width}: {:?}", message.rect);
        }
    }

    #[test]
    fn all_accounts_names_the_one_thats_down_first_and_only_it_as_a_warning() {
        let _serial = crate::test_support::serial();
        for (window, width) in [(1240.0, 240.0), (1240.0, 300.0)] {
            let rt = window_at(window, width, crate::scene_all_accounts_offline);
            let said = texts_in(&rt, "account");
            // The account that answered is named where there's room for a word of it, and
            // goes with its dot where there isn't: no line ends in a stray "· @".
            let all: &[&str] = if width > 240.0 { &["All accounts", "@rokafor offline", "·", "@robin"] } else { &["All accounts", "@rokafor offline"] };
            assert_eq!(said[2..], *all, "width {width}: after the two monograms");
            // The one that's down is drawn whole, however narrow the sidebar.
            let head = keyed(&rt, "account").expect("the head");
            let down = rt.elements().into_iter().find(|e| e.path.starts_with(&head.path) && e.text.as_deref() == Some("@rokafor offline")).expect("its words");
            let whole = rune::text::measure("@rokafor offline", &[], ui(12.0, 400.0), None).0;
            assert!(down.rect[2] >= whole - 0.5, "width {width}: {} of {whole}", down.rect[2]);
            assert_eq!(combined_subtitle(&rt.state.store), "@rokafor offline · @robin");
        }
    }

    #[test]
    fn the_footer_holds_an_update_a_warning_and_a_slow_down_at_every_width() {
        let _serial = crate::test_support::serial();
        for (window, width, words) in [(1240.0, 240.0, "Update"), (760.0, 250.0, "Update"), (1240.0, 300.0, "Update"), (1240.0, 520.0, RESTART)] {
            let rt = window_at(window, width, crate::scene_footer_full);
            let status = keyed(&rt, "refresh-status").expect("the warning");
            assert_eq!(status.text.as_deref(), Some("GitHub offline"), "width {width}: an update doesn't hide an account that's down");
            let whole = rune::text::measure("GitHub offline", &[], ui(12.0, 400.0), None).0;
            assert!(status.rect[2] >= whole - 0.5, "width {width}: the warning is whole: {} of {whole}", status.rect[2]);
            assert!(status.help.as_deref().is_some_and(|tip| !tip.is_empty()), "and its tip says more");
            let pill = keyed(&rt, "restart-update").expect("the update");
            assert_eq!(texts_in(&rt, "restart-update"), [words], "width {width}");
            assert_eq!(pill.accessible_name.as_deref(), Some(RESTART), "whatever it has room to draw, it's named in full");
            assert!(pill.focusable, "and Tab comes to it");
            assert!(status.rect[0] + status.rect[2] <= pill.rect[0] + 0.5, "the update comes last");
            let appearance = keyed(&rt, "appearance").expect("the appearance button");
            assert!(pill.rect[0] + pill.rect[2] <= appearance.rect[0] + 0.5 && appearance.rect[0] + appearance.rect[2] <= width - 8.0 + 0.5, "width {width}");
            // Beside an update the footer writes no keys out.
            assert!(!texts_in(&rt, "footer").iter().any(|t| t.contains('+') || t.contains('⌘')), "{:?}", texts_in(&rt, "footer"));
            assert!(keyed(&rt, "slowed-down").is_some(), "the slow-down keeps its own line");
        }
    }

    #[test]
    fn the_account_switcher_and_the_author_chips_clear_button_are_tab_stops() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_to_review);
        rt.update(|s, _| s.store.author_filter = s.store.selected().map(|m| m.author.username.clone()));
        frames(&mut rt);
        for key in ["account", "everyone"] {
            assert!(keyed(&rt, key).is_some_and(|e| e.focusable), "{key}");
        }
        rt.update(|_, tx| tx.focus("everyone", true));
        frames(&mut rt);
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.store.author_filter, None, "Return clears the author, as a click does");
        let rt = window(crate::scene_mine);
        assert!(keyed(&rt, "ask-again").is_some_and(|e| e.focusable));
    }

    /// "To review" is drawn as "Review" in a narrow sidebar, a letter from "Reviewed". That is
    /// for the eye, which has the open tab's fill to go by: a screen reader is given each tab's
    /// whole name and its count at every width, and the short form nowhere in the window.
    #[test]
    fn a_screen_reader_is_never_given_a_shortened_tab_name() {
        let _serial = crate::test_support::serial();
        let whole = ["To review 3", "Reviewed 1", "Mine 4", "Done"];
        let mut shortened = 0;
        for scene in [crate::scene_to_review as fn(&mut App), crate::scene_mine] {
            for (window, width) in [(760.0, 200.0), (760.0, 240.0), (760.0, 250.0), (1240.0, 240.0), (1240.0, 300.0), (1240.0, 520.0)] {
                let rt = window_at(window, width, scene);
                let drawn = texts_in(&rt, "mode-0").join(" ");
                shortened += usize::from(drawn.starts_with("Review "));
                let tree = rt.accessibility_tree();
                let nodes: Vec<_> = tree.nodes.iter().map(|(_, node)| node).collect();
                for (index, name) in whole.into_iter().enumerate() {
                    let key = format!("mode-{index}");
                    let tab = nodes.iter().find(|n| n.author_id() == Some(key.as_str())).unwrap_or_else(|| panic!("width {width}: no {key}"));
                    assert_eq!(tab.label(), Some(name), "width {width}: {key} as it's read out, drawn as {drawn:?}");
                    assert_eq!(tab.children().len(), 0, "width {width}: nothing under {key} is read in its place");
                }
                let short = |said: Option<&str>| said.is_some_and(|said| said == "Review" || said.starts_with("Review "));
                assert!(!nodes.iter().any(|n| short(n.label()) || short(n.value())), "width {width}: the short form is read nowhere");
            }
        }
        assert!(shortened >= 6, "the narrow widths did draw the short form: {shortened}");
    }

    /// Mine's number is the requests that are my move, fewer than the marks under it add up to:
    /// its tip and what a screen reader hears say what it counts, in the list's own words.
    #[test]
    fn the_mine_tab_says_what_its_number_counts() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_mine);
        let count = rt.state.store.count(QueueMode::Mine);
        let listed = rt.state.store.mine_view().into_iter().filter(|m| m.is_open()).count();
        assert!(count > 1 && count < listed, "the fixture's number is not how many are listed: {count} of {listed}");
        let counted = format!("{count} are your move");
        assert!(texts_in(&rt, "queue").iter().any(|t| t == "Your move"), "the section the number counts is titled so");
        let heard = |rt: &Runtime<App>, key: &str| {
            let tree = rt.accessibility_tree();
            let node = tree.nodes.iter().map(|(_, n)| n).find(|n| n.author_id() == Some(key)).unwrap_or_else(|| panic!("no node {key}"));
            (node.label().map(str::to_string), node.description().map(str::to_string))
        };
        assert_eq!(heard(&rt, "mode-2"), (Some(format!("Mine {count}")), Some(counted.clone())));
        // The other tabs' numbers are how many their lists hold: nothing more to say.
        assert_eq!(heard(&rt, "mode-0").1, None);
        assert_eq!(heard(&rt, "mode-1").1, None);
        // Under the pointer: the tab's name with its keys, then what the number counts.
        let at = rt.find("mode-2").expect("the Mine tab");
        rt.pointer_move(at.0, at.1);
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
        let tip = rt.help_tooltip().map(|(words, _)| words.to_string()).expect("its tip");
        assert!(tip.starts_with("Mine") && tip.ends_with(&counted), "{tip}");

        assert_eq!(your_move(QueueMode::Mine, 0), None, "no number, nothing to explain");
        assert_eq!(your_move(QueueMode::Mine, 1).as_deref(), Some("1 is your move"));
        assert_eq!(your_move(QueueMode::ToReview, 3), None);
    }

    /// ⌘K is one of the keys used most, and the filter's own face is where it's shown: at the
    /// field's end while it's empty and the caret is elsewhere, for the eye alone.
    #[test]
    fn the_filters_keys_are_on_its_face_while_it_is_empty_and_the_caret_is_elsewhere() {
        let _serial = crate::test_support::serial();
        let mut rt = window_at(1240.0, 300.0, crate::scene_to_review);
        let keys = actions::keys_for("filter").expect("the filter has keys");
        let caps = |rt: &Runtime<App>| keyed(rt, FILTER_KEYS).map(|_| texts_in(rt, FILTER_KEYS));
        // The command's own keys, a cap each, as the keycap helper names them here.
        let drawn = caps(&rt).expect("the keys are on the field's face");
        assert_eq!((drawn.len(), drawn.last().map(String::as_str)), (keys.menu_keycaps().len(), Some("K")), "{drawn:?}");
        let shown = keyed(&rt, FILTER_KEYS).unwrap();
        let field = keyed(&rt, "filter").unwrap();
        assert!(shown.rect[0] + shown.rect[2] <= field.rect[0] + field.rect[2] && shown.rect[0] > field.rect[0] + field.rect[2] / 2.0, "at the field's end");
        // Nothing to Tab to or press, in it or under it.
        let parts: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| e.path.starts_with(&shown.path)).collect();
        assert!(parts.iter().all(|e| e.inert && !e.focusable && e.role != "button"), "{parts:?}");
        // A screen reader passes the caps by and hears the keys once, as what describes the field.
        let said = tips::written(&keys);
        let heard = |rt: &Runtime<App>| {
            let tree = rt.accessibility_tree();
            let nodes: Vec<_> = tree.nodes.iter().map(|(_, node)| node).collect();
            let named = |words: &str| nodes.iter().filter(|n| n.label() == Some(words) || n.value() == Some(words)).count();
            let cap_nodes: usize = drawn.iter().map(|cap| named(cap)).sum::<usize>() + named(&said);
            let in_tree = nodes.iter().any(|n| n.author_id() == Some(FILTER_KEYS));
            let field = nodes.iter().find(|n| n.label() == Some("Filter merge requests")).expect("the field");
            (cap_nodes, in_tree, field.description().map(str::to_string))
        };
        assert_eq!(heard(&rt), (0, false, Some(said.clone())));

        // A press on the keys is a press on the field: the caret goes in, and the keys go.
        rt.pointer_down(shown.rect[0] + shown.rect[2] / 2.0, shown.rect[1] + shown.rect[3] / 2.0);
        rt.pointer_up(shown.rect[0] + shown.rect[2] / 2.0, shown.rect[1] + shown.rect[3] / 2.0);
        frames(&mut rt);
        assert!(filtering(&rt), "the field took the press");
        assert_eq!(caps(&rt), None, "with the caret in it, its end is clear");
        // Back in the list, they're back; and ⌘K itself takes them away again.
        press(&mut rt, Key::Escape);
        assert!(!filtering(&rt) && caps(&rt).is_some());
        rt.update(actions::focus_filter);
        frames(&mut rt);
        assert!(filtering(&rt) && caps(&rt).is_none());
        // Typed in and left, the field shows what was typed and its clear button, and no keys.
        rt.key(KeyEvent::from(Key::Text("export".into())));
        frames(&mut rt);
        rt.update(|_, tx| tx.focus(LIST, false));
        frames(&mut rt);
        assert!(!filtering(&rt) && rt.state.filter.text == "export");
        assert_eq!(caps(&rt), None, "nothing sits over what's typed");
        assert!(rt.find_by_role("button", "Clear the filter").is_ok(), "the clear button has that place");
        assert_eq!(heard(&rt).2, Some(said), "a screen reader is told the keys whatever shows");
    }

    /// The keys give way before they crowd: a field too narrow for its words and the keys clear
    /// of them keeps the words. Every list has the same field, with more room in Mine, where
    /// no buttons follow it, and shorter words in All accounts.
    #[test]
    fn the_filters_keys_go_where_the_field_has_no_room_for_them() {
        let _serial = crate::test_support::serial();
        let all_accounts: fn(&mut App) = |s| {
            crate::fixture(s);
            crate::fixtures::github_extras(&mut s.store.accounts);
            s.store.all_accounts = true;
        };
        let k = Pal::new(true).kit();
        let keys = actions::keys_for("filter").expect("the filter has keys");
        let mut seen = [0, 0];
        for (name, scene, words) in [
            ("To review", crate::scene_to_review as fn(&mut App), "Filter merge requests"),
            ("Mine", crate::scene_mine, "Filter merge requests"),
            ("All accounts", all_accounts, "Filter requests"),
        ] {
            for (window, width) in [(760.0, 240.0), (760.0, 250.0), (1240.0, 240.0), (1240.0, 250.0), (1240.0, 300.0), (1240.0, 360.0), (1240.0, 520.0)] {
                let rt = window_at(window, width, scene);
                let at = format!("{name} at {width}");
                let field = keyed(&rt, "filter").unwrap_or_else(|| panic!("{at}: no field")).rect;
                assert!((field[2] - filter_room(&rt.state)).abs() < 0.5, "{at}: the room the row leaves is what's laid out: {field:?}");
                let ends = field[0] + 8.0 + FILTER_GLYPH + 6.0 + rune::text::measure(words, &[], ui(FILTER_FONT, 400.0), None).0;
                assert!(rt.find_by_role("textbox", words).is_ok(), "{at}: the field says {words}");
                let fits = filter_keys(&rt.state, &k, words, field[2]).is_some();
                seen[usize::from(fits)] += 1;
                match keyed(&rt, FILTER_KEYS) {
                    Some(shown) => {
                        assert!(fits, "{at}: drawn where it was said not to fit");
                        assert!((shown.rect[2] - tips::keycaps_width(&k, &keys)).abs() < 0.5, "{at}: as wide as it was counted: {:?}", shown.rect);
                        assert!(shown.rect[0] - ends >= FILTER_KEYS_CLEAR - 0.5, "{at}: clear of the words, which end at {ends}: {:?}", shown.rect);
                        assert!(shown.rect[0] + shown.rect[2] <= field[0] + field[2], "{at}: and inside the field");
                    }
                    None => {
                        assert!(!fits, "{at}: there was room");
                        // The words keep the room the keys would have taken.
                        assert!(ends <= field[0] + field[2], "{at}: the words fit whole: they end at {ends} in {field:?}");
                    }
                }
            }
        }
        assert!(seen[0] > 0 && seen[1] > 0, "both happen across these widths: {seen:?}");
        // The default sidebar shows them beside every list, and the narrowest beside none but Mine's wider field.
        for scene in [crate::scene_to_review as fn(&mut App), crate::scene_mine, all_accounts] {
            assert!(keyed(&window_at(1240.0, 300.0, scene), FILTER_KEYS).is_some());
        }
        assert!(keyed(&window_at(760.0, 250.0, crate::scene_to_review), FILTER_KEYS).is_none(), "a compact window's sidebar has no room beside the buttons");

        // My own keys are what's drawn; longer ones need more room, and none leaves the field bare.
        let window = |keys: &str, width: f64, scene: fn(&mut App)| {
            crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
            let shortcuts = [("filter".to_string(), keys.to_string())].into_iter().collect();
            prefs::set_ephemeral(Some(prefs::Prefs { experimental_shortcuts: true, shortcuts, sidebar_width: width, ..prefs::Prefs::default() }));
            let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
            rt.update(|s, _| scene(s));
            frames(&mut rt);
            rt
        };
        let rt = window("ctrl+alt+shift+u", 400.0, crate::scene_mine);
        let drawn = texts_in(&rt, FILTER_KEYS);
        assert_eq!((drawn.len(), drawn.last().map(String::as_str)), (4, Some("U")), "{drawn:?}");
        assert!(keyed(&window("ctrl+alt+shift+u", 300.0, crate::scene_to_review), FILTER_KEYS).is_none(), "four caps don't fit beside the buttons");
        assert!(keyed(&window("", 400.0, crate::scene_mine), FILTER_KEYS).is_none(), "no keys, nothing to show");
    }

    #[test]
    fn the_mode_tabs_stay_on_one_line_and_keep_their_labels_when_compact() {
        let _serial = crate::test_support::serial();
        // Narrow, "To review" shortens and Reviewed's count goes; what's waiting on me keeps its
        // counts at every width, whichever tab is open.
        let narrow = ["Review 3", "Reviewed", "Mine 4", "Done"];
        let whole = ["To review 3", "Reviewed 1", "Mine 4", "Done"];
        for scene in [crate::scene_to_review as fn(&mut App), crate::scene_mine] {
            for (window, width, drawn) in
                [(760.0, 240.0, narrow), (760.0, 250.0, narrow), (1240.0, 240.0, narrow), (1240.0, 300.0, whole), (1240.0, 520.0, whole)]
            {
                let rt = window_at(window, width, scene);
                let modes: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("mode-"))).collect();
                assert_eq!(modes.len(), 4);
                assert!(
                    modes.windows(2).all(|w| w[0].rect[1] == w[1].rect[1]),
                    "width {width}: the four tabs stay on one line: {:?}",
                    modes.iter().map(|e| e.rect).collect::<Vec<_>>()
                );
                // The row's inset gives a few points before a count would go.
                assert!(
                    modes.iter().all(|e| e.rect[0] >= MODE_INSET_TIGHT && e.rect[0] + e.rect[2] <= width - MODE_INSET_TIGHT + 0.01),
                    "width {width}: the tabs fit inside the sidebar: {:?}",
                    modes.iter().map(|e| e.rect).collect::<Vec<_>>()
                );
                for (e, name) in modes.iter().zip(whole) {
                    assert_eq!(e.accessible_name.as_deref(), Some(name), "width {width}: its label keeps the full words and count");
                }
                let shown: Vec<String> = modes
                    .iter()
                    .map(|mode| rt.elements().into_iter().filter(|e| e.path.starts_with(&mode.path)).find_map(|e| e.text).unwrap_or_default())
                    .collect();
                assert_eq!(shown, drawn, "width {width}");
            }
        }
    }
}
