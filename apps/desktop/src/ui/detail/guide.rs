//! A reading order for the outstanding files. The list and the diff share the same order.
use super::*;
use crate::data::ask::review;
use crate::data::file_category::{self, Category};
use rune_kit::{Collapsible, ControlSize};
use std::collections::BTreeMap;

pub(super) fn enabled(s: &App, item: &MergeRequest) -> bool {
    prefs::read(|p| p.experimental_guided_review) && item.is_open() && !s.store.is_mine(item)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Chapter {
    Revisit,
    Author(usize),
    Contracts,
    Configuration,
    Implementation,
    Tests,
    Docs,
    Generated,
}

impl Chapter {
    fn of(file: &FileDiff) -> Self {
        match file_category::category(file) {
            Some(Category::Tests | Category::Stories) => return Self::Tests,
            Some(Category::Generated) => return Self::Generated,
            None => {}
        }
        let path = file.path();
        let name = path.rsplit('/').next().unwrap_or(path);
        let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
        if matches!(ext, "sql" | "graphql" | "gql" | "proto" | "prisma") || name.ends_with(".d.ts") || name.ends_with(".schema.json") {
            return Self::Contracts;
        }
        if matches!(ext, "md" | "mdx" | "rst") || path.starts_with("docs/") {
            return Self::Docs;
        }
        if matches!(name, "package.json" | "go.mod" | "Dockerfile" | "Makefile") || matches!(ext, "toml" | "yaml" | "yml" | "ini") {
            return Self::Configuration;
        }
        if crate::data::exports::declarations(file).next().is_some() {
            return Self::Contracts;
        }
        Self::Implementation
    }
}

// Only scan the changed lines once per diff. Viewed state and filters can change independently.
thread_local! {
    static CHAPTERS: RefCell<Option<(std::rc::Weak<Vec<FileDiff>>, Rc<Vec<Chapter>>)>> = const { RefCell::new(None) };
}

fn chapters(files: &Rc<Vec<FileDiff>>) -> Rc<Vec<Chapter>> {
    CHAPTERS.with(|slot| {
        let mut cache = slot.borrow_mut();
        let key = Rc::downgrade(files);
        if let Some((old, chapters)) = &*cache
            && old.ptr_eq(&key)
        {
            return chapters.clone();
        }
        let chapters = Rc::new(files.iter().map(Chapter::of).collect::<Vec<_>>());
        *cache = Some((key, chapters.clone()));
        chapters
    })
}

#[derive(Default)]
pub(super) struct Plan(BTreeMap<Chapter, Vec<usize>>);

impl Plan {
    fn order(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.values().flatten().copied()
    }

    pub(super) fn first(&self) -> Option<usize> {
        self.order().next()
    }

    pub(super) fn after(&self, current: usize) -> Option<usize> {
        let mut iter = self.order();
        iter.find(|&f| f == current);
        iter.next().or_else(|| self.order().find(|&f| f != current))
    }
}

/// A plain Markdown list stays useful in the forge. Only paths already in the diff can be visited.
fn walkthrough(description: &str) -> Vec<(&str, &str)> {
    let mut inside = false;
    let mut fence = None;
    let mut steps = Vec::new();
    for line in description.lines().map(str::trim) {
        if let Some(marker) = ["```", "~~~"].into_iter().find(|m| line.starts_with(m)) {
            if fence == Some(marker) {
                fence = None;
            } else if fence.is_none() {
                fence = Some(marker);
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if line.starts_with('#') {
            inside = line.eq_ignore_ascii_case("## Review guide");
            continue;
        }
        if inside
            && let Some((path, note)) = line.strip_prefix("- `").and_then(|l| l.split_once('`'))
            && !path.is_empty()
            && !steps.iter().any(|(p, _)| *p == path)
        {
            steps.push((path, note.trim_start_matches([' ', '—', '-', ':'])));
            if steps.len() == 24 {
                break;
            }
        }
    }
    steps
}

/// The 1-based step number and optional note for each path in the author's guide.
pub(super) type Steps = HashMap<String, (usize, String)>;

thread_local! {
    static STEPS: RefCell<Option<(String, Rc<Steps>)>> = const { RefCell::new(None) };
}

/// The plan, file list and headers share one parse, even as viewed marks change.
pub(super) fn steps(item: &MergeRequest) -> Rc<Steps> {
    STEPS.with(|slot| {
        let mut cache = slot.borrow_mut();
        if let Some((description, steps)) = &*cache
            && description == &item.description
        {
            return steps.clone();
        }
        let steps: Rc<Steps> =
            Rc::new(walkthrough(&item.description).into_iter().enumerate().map(|(i, (path, note))| (path.to_owned(), (i + 1, note.to_owned()))).collect());
        *cache = Some((item.description.clone(), steps.clone()));
        steps
    })
}

pub(super) fn order(s: &App, item: &MergeRequest, files: &Rc<Vec<FileDiff>>, filter: &Filtered) -> Vec<usize> {
    let plan = plan(s, item, files, filter);
    let mut indices: Vec<_> = plan.order().collect();
    let scoped = s.store.scoped(&item.id);
    indices.extend(filter.shown().into_iter().filter(|&f| viewed_in(s, &files[f], item, scoped) == Viewed::Yes));
    indices
}

pub(super) fn viewed(s: &App, file: &FileDiff, item: &MergeRequest) -> Viewed {
    viewed_in(s, file, item, s.store.scoped(&item.id))
}

fn viewed_in(s: &App, file: &FileDiff, item: &MergeRequest, scoped: bool) -> Viewed {
    if !scoped {
        return s.store.viewed(file, item);
    }
    let id = file.id();
    if s.store.scoped_marks.contains(&id) {
        Viewed::Yes
    } else if s.store.viewed_files.get(&item.id).is_some_and(|m| m.contains_key(&id)) {
        Viewed::Changed
    } else {
        Viewed::No
    }
}

pub(super) fn plan(s: &App, item: &MergeRequest, files: &Rc<Vec<FileDiff>>, filter: &Filtered) -> Plan {
    let scoped = s.store.scoped(&item.id) && s.store.scoped_files.as_ref().and_then(Loadable::value).is_some_and(|active| Rc::ptr_eq(active, files));
    let mut plan = Plan::default();
    let chapters = chapters(files);
    let steps = steps(item);
    for (f, file) in files.iter().enumerate() {
        if filter.is_hidden(f) {
            continue;
        }
        let chapter = match viewed_in(s, file, item, scoped) {
            Viewed::Yes => continue,
            Viewed::Changed => Chapter::Revisit,
            Viewed::No => steps.get(file.path()).map(|(number, _)| Chapter::Author(*number)).unwrap_or(chapters[f]),
        };
        plan.0.entry(chapter).or_default().push(f);
    }
    plan
}

pub(super) fn overview(s: &App, p: &Pal, page: &Page) -> El {
    let item = &page.item;
    let files = &page.files;
    let changed = files.iter().filter(|f| s.store.viewed(f, item) == Viewed::Changed).count();
    let saved = checkpoint(item);
    let newer = saved.as_ref().zip(s.store.diff_refs.get(&item.id)).is_some_and(|(sha, r)| *sha != r.head_sha);
    let first = plan(s, item, files, &filter::current(s, item, files)).first();
    let viewed = s.store.viewed_count(files, item);
    let open = page.threads.iter().filter(|t| is_open(t)).count();
    let status = if changed == 1 && page.room == Room::Wide {
        let file = files.iter().find(|f| s.store.viewed(f, item) == Viewed::Changed).unwrap();
        format!("Changed since you viewed it  ·  {}", file.path())
    } else if changed > 0 {
        format!("{changed} {} changed since you viewed {}", if changed == 1 { "file" } else { "files" }, if changed == 1 { "it" } else { "them" })
    } else if newer {
        "New changes since your checkpoint".into()
    } else if viewed == files.len() {
        "All files viewed".into()
    } else if let Some(f) = first {
        files[f].path().to_owned()
    } else {
        "Remaining files are hidden".into()
    };
    let mut progress = format!("{viewed} of {} viewed", files.len());
    if page.talk {
        progress += &format!("  ·  {open} open {}", if open == 1 { "thread" } else { "threads" });
    }
    let label = if newer || viewed > 0 && first.is_some() || changed > 0 {
        "Continue review"
    } else if first.is_some() {
        "Start review"
    } else {
        "Open Changes"
    };
    let id = item.id.clone();
    let button = action_button(p, "start-changes", None, label, false, true).focusable(true).press_on_return().on_press(move |s: &mut App, tx: &mut Tx| {
        if s.store.selected_id.as_ref() != Some(&id) {
            return;
        }
        if commits::on() {
            prefs::update(|p| p.commits_mode = false);
        }
        s.spies.remove(&id);
        if newer {
            s.store.compare(true);
            go(s, tx, Jump::File(None));
        } else {
            s.store.scope = None;
            let target = s.store.selected().and_then(|m| first_unviewed(s, m));
            go(s, tx, Jump::File(target));
        }
    });
    row().w_full().pt(20.0).child(
        row()
            .w_full()
            .px(14.0)
            .py(12.0)
            .gap(12.0)
            .flex_wrap()
            .center_y()
            .radius(10.0)
            .fill(p.well)
            .border(1.0, p.line)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(text(status).font(ui(14.0, MEDIUM)).color(p.text).single_line().truncate_head())
                    .child(text(progress).font(ui(12.0, 400.0).features("'tnum' 1")).color(p.secondary).wrap()),
            )
            .child(button),
    )
}

pub(super) fn checkpoint(item: &MergeRequest) -> Option<String> {
    prefs::read(|p| p.review_checkpoints.get(&item.web_url).cloned())
}

pub(super) fn save(s: &mut App, item: &MergeRequest, clear: bool) {
    let Some(head) = s.store.diff_refs.get(&item.id).map(|r| r.head_sha.clone()) else { return };
    prefs::update(|p| {
        if clear {
            p.review_checkpoints.remove(&item.web_url);
        } else {
            p.review_checkpoints.insert(item.web_url.clone(), head);
        }
    });
    s.store.scope = None;
    s.spies.remove(&item.id);
    s.store.show(if clear { "Checkpoint cleared." } else { "Checkpoint saved on this device." });
}

pub(super) fn toolbar(s: &App, p: &Pal, page: &Page) -> El {
    let item = &page.item;
    let id = item.id.clone();
    let Some(range) = s.store.comparison_range(&id) else { return el() };
    let saved = checkpoint(item).is_some();
    let newer = saved && range.from != range.to;
    let state = s.store.comparison.as_ref().filter(|(r, _)| r == &range).map(|(_, v)| v);
    let busy = matches!(state, Some(Loadable::Loading));
    let scoped = s.store.scoped(&id) || (busy && s.store.scope.as_ref() == Some(&range));
    let mut bar = row().w_full().px(12.0).py(4.0).center_y().flex_wrap().gap(8.0);
    if newer {
        let key = id.clone();
        let switch = SegmentedControl::new(&["All changes", "Since checkpoint"], Some(scoped as usize))
            .fit()
            .label("Changes to review")
            .on_pick(move |s: &mut App, i, tx: &mut Tx| {
                tx.instant();
                if i == 1 {
                    s.store.compare(true);
                } else {
                    s.store.scope = None;
                }
                s.spies.remove(&key);
                tx.scroll_to_instant(scroll_key(&key, Tab::Changes), 0.0, 0.0);
            })
            .build(&page.look.k);
        bar = bar.child(switch.help(format!("{} · Switch to All changes to comment on lines.", range.label())));
    }
    if busy {
        bar = bar.child(Spinner::new().size(12.0).build(&page.look.k).help("Comparing revisions…"));
        if page.room == Room::Wide || !newer {
            bar = bar.child(text("Comparing…").font(ui(12.0, 400.0)).color(p.secondary));
        }
    } else if !newer && !saved && !matches!(state, Some(Loadable::Loaded(_))) {
        bar = bar.child(
            ChromeButton::new("analyze-files", "Analyze functions")
                .style(Chrome::Text)
                .build(p)
                .focusable(true)
                .press_on_return()
                .help("Find changed functions and possible callers in your local clone.")
                .on_press(|s: &mut App| s.store.compare(false)),
        );
    } else if !newer || page.room == Room::Wide {
        let caption = if saved {
            format!("{}{}", &range.from.chars().take(8).collect::<String>(), if newer { "" } else { " · current checkpoint" })
        } else {
            "Local analysis".into()
        };
        bar = bar.child(text(caption).font(mono(11.5, 400.0)).color(p.secondary).single_line().help(range.label()));
    }
    let menu = ChromeButton::new("checkpoint-menu", "Review checkpoint")
        .style(Chrome::Icon)
        .icon(&I::ELLIPSIS, 16.0)
        .build(p)
        .focusable(true)
        .press_on_return()
        .help("Review checkpoint")
        .on_press(move |_: &mut App, tx: &mut Tx| {
            let mut menu = PopupMenu::new().item(PopupItem::new("save", "Save checkpoint now"));
            if saved {
                menu = menu.item(PopupItem::new("clear", "Clear checkpoint"));
            }
            let id = id.clone();
            crate::ui::popup::menu(tx, menu, "checkpoint-menu", move |s: &mut App, pick, _| {
                if let Some(item) = s.store.selected().cloned().filter(|m| m.id == id)
                    && let Some(action) = pick
                {
                    save(s, &item, action == "clear");
                }
            });
        });
    let mut block = col().w_full().child(bar.child(el().grow(1.0)).child(menu));
    if let Some(Loadable::Failed(message)) = state {
        block = block.child(
            row().px(12.0).pb(6.0).gap(8.0).center_y().child(text(message.clone()).font(ui(12.0, 400.0)).color(p.secondary).wrap().grow(1.0).shrink()).child(
                ChromeButton::new("retry-comparison", "Retry")
                    .style(Chrome::Text)
                    .build(p)
                    .focusable(true)
                    .press_on_return()
                    .on_press(move |s: &mut App| s.store.compare(newer)),
            ),
        );
    }
    block
}

pub(crate) fn attachment(file: &FileDiff, l: usize, base: Option<&str>) -> crate::data::ask::Attachment {
    let start = file.lines[..=l].iter().rposition(|a| a.kind == LineKind::Hunk).unwrap_or(0);
    let lines = &file.lines[start..];
    let end = lines.iter().skip(1).position(|a| a.kind == LineKind::Hunk).map_or(lines.len(), |i| i + 1);
    let number = lines[..end].iter().find(|l| l.kind == LineKind::Added).and_then(|l| l.new_number).or_else(|| lines[..end].iter().find_map(|l| l.old_number));
    let name = file.path().rsplit('/').next().unwrap_or_default();
    let mut label = format!("{name}{}", number.map(|n| format!(":{n}")).unwrap_or_default());
    if let Some(sha) = base {
        label += &format!(" · since {}", sha.chars().take(8).collect::<String>());
    }
    let mut excerpt = format!("{}\n", file.path());
    for line in lines[..end].iter().take(80) {
        let sign = match line.kind {
            LineKind::Added => "+",
            LineKind::Removed => "-",
            _ => " ",
        };
        excerpt.push_str(&format!("{sign}{}\n", line.text.chars().take(240).collect::<String>()));
    }
    crate::data::ask::Attachment { label, excerpt }
}

/// Every hunk of an open request has Ask, mine included.
pub(super) fn asks(item: &MergeRequest) -> bool {
    item.is_open()
}

/// Attaches the hunk at line `l` of file `f` to `id`'s Ask chat and shows it. With `send`, it
/// asks `EXPLAIN_HUNK` too, unless the agent is mid-answer: sending would stop it, so the
/// question waits in the box.
fn attach_hunk(s: &mut App, tx: &mut Tx, id: &str, files: &[FileDiff], f: usize, l: usize, send: bool) {
    if s.store.selected_id.as_deref() != Some(id) {
        return;
    }
    let base = s.store.scope.as_ref().filter(|_| s.store.scoped(id)).map(|r| r.from.clone());
    s.ask.chat_mut(id).attachment = Some(attachment(&files[f], l, base.as_deref()));
    s.set_ask_visible(true);
    if send && s.ask.chat(id).is_none_or(|c| c.phase == crate::data::ask::Phase::Idle) {
        crate::ui::ask::send(s, tx, id, review::EXPLAIN_HUNK);
    } else if send {
        s.ask.chat_mut(id).draft = rune::TextEdit::new(review::EXPLAIN_HUNK.to_string());
    }
    crate::ui::ask::focus_composer(tx);
}

/// A hunk header's two actions, for the pointer: Ask attaches the hunk and leaves the question to
/// me; Explain attaches it and sends a fixed one. Neither is a Tab stop, since a hunk repeats
/// down the page; the commands "Ask About This Hunk" and "Explain This Hunk" reach them by keys.
/// Where the bar is short of room both shrink to icons, so the range text keeps its width.
pub(super) fn ask(_: &App, p: &Pal, page: &Page, f: usize, l: usize) -> El {
    let id = page.item.id.clone();
    let wide = page.room == Room::Wide;
    let button = |key: String, title: &str, glyph: &'static rune::Icon, tip: &str, send: bool| {
        let (id, files) = (id.clone(), page.files.clone());
        let b = ChromeButton::new(key, if wide { title } else { "" }).style(Chrome::Text);
        let b = if wide { b.icon(glyph, 12.0) } else { b.icon(glyph, 14.0).pad(7.0) };
        let b = b.build(p).label(title).focusable(false);
        let b = if wide { b } else { b.gap(0.0) };
        crate::ui::tips::Tip::new(tip).for_pointer(b).on_press(move |s: &mut App, tx: &mut Tx| attach_hunk(s, tx, &id, &files, f, l, send))
    };
    row().gap(2.0).center_y().child(button(format!("ask-hunk-{f}-{l}"), "Ask", &I::BUBBLE_TEXT, "Attach this hunk to Ask", false)).child(button(
        format!("explain-hunk-{f}-{l}"),
        "Explain",
        &I::SEARCH,
        "Attach this hunk to Ask and ask what it does and what to check",
        true,
    ))
}

/// The file the reader is on in Changes, as J, K and V see it.
fn reading(s: &App, item: &MergeRequest) -> Option<usize> {
    let spy = s.spies.get(&item.id)?;
    spy.file.as_ref().map(|p| p.what).or(spy.aimed).or(spy.top)
}

/// Why "Ask About This Hunk" and "Explain This Hunk" can't act now, or the file and line of the
/// hunk they would: the first hunk of the file the reader is on (the page tracks files, not lines).
fn hunk_in_reach(s: &App) -> Result<(usize, usize), &'static str> {
    let Some(item) = s.store.selected().filter(|m| asks(m)) else { return Err("Open a review that’s still open first.") };
    if s.tab(&item.id) != Tab::Changes {
        return Err("Open the Changes tab first.");
    }
    if commits::on() {
        return Err("Switch the Changes tab to Files first.");
    }
    let Some(files) = s.store.review_files(&item.id).and_then(Loadable::value) else { return Err("The changes haven’t loaded yet.") };
    if files.is_empty() {
        return Err("There are no changed files to ask about.");
    }
    // Nothing tracked yet means the reader is at the top, on the first file.
    let f = reading(s, item).unwrap_or(0).min(files.len() - 1);
    match files[f].lines.iter().position(|l| l.kind == LineKind::Hunk) {
        Some(l) => Ok((f, l)),
        None => Err("This file has no hunk to ask about."),
    }
}

pub fn cannot_ask_hunk(s: &App) -> Option<&'static str> {
    hunk_in_reach(s).err()
}

/// The commands: attach the hunk the reader is at to Ask, and with `send` ask about it.
pub fn ask_hunk(s: &mut App, tx: &mut Tx, send: bool) {
    let Ok((f, l)) = hunk_in_reach(s) else { return };
    let Some(id) = s.store.selected_id.clone() else { return };
    let Some(files) = s.store.review_files(&id).and_then(Loadable::value).cloned() else { return };
    attach_hunk(s, tx, &id, &files, f, l, send);
}

pub(super) fn disclosure(p: &Pal, label: String, key: String, expanded: bool) -> Collapsible {
    let (words, ink) = (label.clone(), p.secondary);
    Collapsible::new(label, expanded)
        .key(key)
        .control_size(ControlSize::Small)
        .arrow_start()
        .arrow_always()
        .arrow_glyph(&I::CHEVRON_RIGHT)
        .arrow_size(11.0)
        .arrow_color(p.secondary)
        .focus_ring_inset()
        .title_with(move |_, _| text(words).font(ui(12.0, MEDIUM)).color(ink).single_line().truncate().shrink().min_w(0.0))
}

pub(super) fn annotation_surface(p: &Pal) -> El {
    col().w_full().fill(p.well).px(12.0).border_sides([0.0, 1.0, 0.0, 1.0], p.strong_line)
}

pub(super) fn annotations(s: &App, p: &Pal, page: &Page, f: usize) -> Option<El> {
    let (head, list) = annotation_parts(s, p, page, f)?;
    Some(annotation_surface(p).role("group").child(head).children(list))
}

pub(super) fn annotation_parts(s: &App, p: &Pal, page: &Page, f: usize) -> Option<(El, Option<El>)> {
    let item = &page.item;
    let (range, Loadable::Loaded(data)) = s.store.comparison.as_ref()? else { return None };
    if range.id != item.id || s.store.comparison_range(&item.id).as_ref() != Some(range) || (checkpoint(item).is_some() && !s.store.scoped(&item.id)) {
        return None;
    }
    let path = page.files[f].path();
    let notes = data.notes.get(path)?;
    let key = format!("{}|{path}", item.id);
    let expanded = s.store.expanded_notes.contains(&key);
    let callers = notes.iter().filter(|n| n.caller).count();
    let n = notes.len() - callers;
    let mut label = format!("{n} {}", if n == 1 { "function" } else { "functions" });
    if callers > 0 {
        label += &format!("  ·  {callers} possible {}", if callers == 1 { "caller" } else { "callers" });
    }
    if data.skipped > 0 {
        label += "  ·  Partial analysis";
    }
    let mut fold = disclosure(p, label, format!("notes-{f}"), expanded).on_toggle_tx(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        if !s.store.expanded_notes.remove(&key) {
            s.store.expanded_notes.insert(key.clone());
        }
    });
    if expanded {
        for (i, note) in notes.iter().take(50).enumerate() {
            let target = page.files.iter().position(|file| file.path() == note.path);
            let line = note.line;
            let title = match line {
                Some(n) if !note.caller => format!("{}  ·  {}:{n}", note.label, note.path),
                _ => note.label.clone(),
            };
            let mut link =
                row().key(format!("note-{f}-{i}")).h(26.0).px(12.0).radius(5.0).center_y().child(
                    text(title.clone()).font(mono(12.0, 400.0)).color(p.text).single_line().truncate_middle().shrink().help_when_truncated(title.clone()),
                );
            if let Some(target) = target {
                link = link
                    .role("button")
                    .label(title)
                    .focusable(true)
                    .press_on_return()
                    .hover(p.hover)
                    .on_press(move |s: &mut App, tx: &mut Tx| open_source(s, tx, target, line));
            }
            fold = fold.child(link);
        }
        if notes.len() > 50 {
            fold = fold.child(text(format!("{} more matches", notes.len() - 50)).font(ui(12.0, 400.0)).color(p.secondary));
        }
    }
    let (head, list) = fold.build_parts(&page.look.k);
    // The row's own height, and its chevron under the file header's: the kit centres a chevron in
    // a 16 point box, 2.5 points right of where this one sits.
    let head = head.h(28.0).ml(-2.5).help("Matches names in changed Rust, JavaScript and TypeScript files. Macros and dynamic calls can hide callers.");
    Some((head, list))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guide_ignores_examples_repeats_and_following_sections() {
        let description = "\n```md\n## Review guide\n- `bad.rs`\n```\n## Review guide\n- `b.rs` — Start here\n- `a.rs`\n- `b.rs` — Again\n## Tests\n- `x.rs`";
        assert_eq!(walkthrough(description), [("b.rs", "Start here"), ("a.rs", "")]);
    }
}
