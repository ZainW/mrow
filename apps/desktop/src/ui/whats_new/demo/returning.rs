//! Coming back to a review and finishing it, over a made-up change to a ledger's exports: the
//! Changes list saying which files to read again, a thread hanging from its line, the Finish
//! Review panel, then both accounts in one list. Each chapter is a part of the window at its own
//! size, drawn with the pieces the app draws it with, so the stage holds less of it than a
//! window does: the panel without its summary box, the queue without its lists.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use rune::text::Span;
use rune::{El, Transition, col, el, icon, rich, row, text};
use rune_kit::Kit;

use super::{ROWS, card, file, frame, key_tag};
use crate::data::diff::DiffMode;
use crate::data::forge::Forge;
use crate::data::models::{FileDiff, PipelineStatus, Verdict};
use crate::data::since::{File as Revisit, Patch, Reason, Since, Update};
use crate::data::store::Viewed;
use crate::ui::actions;
use crate::ui::components::{action_button, chip, filled_mark, forge_mark, forge_mark_quiet, pipeline_dot, rule};
use crate::ui::detail::{outbox, since};
use crate::ui::diff;
use crate::ui::icons as I;
use crate::ui::sidebar::both_marks;
use crate::ui::theme::{self, CARD_RADIUS, GUTTER, LineHeight as _, MEDIUM, Pal, SEMIBOLD, mono, serif, ui};
use crate::ui::tips;

/// Taller than a diff's stage: the Finish Review panel is the tallest thing here.
const HEIGHT: f32 = 316.0;

pub fn beats(chapter: usize) -> &'static [f64] {
    match chapter {
        // The list is read, then V marks the first file viewed, and the next.
        0 => &[0.0, 2.2, 3.4],
        // The thread is read, then E resolves it.
        1 => &[0.0, 2.6],
        // The panel is read, then its keys approve.
        2 => &[0.0, 2.8],
        // One account's list, then both.
        _ => &[0.0, 1.2],
    }
}

pub fn length(chapter: usize) -> f64 {
    match chapter {
        0 => 4.8,
        2 => 5.0,
        _ => 4.6,
    }
}

pub fn still(chapter: usize) -> usize {
    if chapter == 3 { 1 } else { 0 }
}

pub struct Pose {
    view: View,
    key: Option<Key>,
    /// Which press of its key this is, so a second press shows as one.
    press: usize,
}

#[derive(Clone, Copy)]
enum View {
    /// Changes on a return visit, the first `viewed` of the files to read again marked viewed.
    Since { viewed: usize },
    /// A file's lines with a thread on one of them, open or resolved and folded.
    Thread { resolved: bool },
    /// The Finish Review panel over Changes, or the page once the review has gone.
    Finish { sent: bool },
    /// The queue beside a review: one account's requests, or both accounts'.
    Accounts { all: bool },
}

#[derive(Clone, Copy)]
enum Key {
    Viewed,
    Resolve,
    Approve,
    AllAccounts,
}

pub fn pose(chapter: usize, beat: usize) -> Pose {
    let (view, key) = match (chapter, beat) {
        (0, 0) => (View::Since { viewed: 0 }, None),
        (0, n) => (View::Since { viewed: n.min(2) }, Some(Key::Viewed)),
        (1, 0) => (View::Thread { resolved: false }, None),
        (1, _) => (View::Thread { resolved: true }, Some(Key::Resolve)),
        (2, 0) => (View::Finish { sent: false }, None),
        (2, _) => (View::Finish { sent: true }, Some(Key::Approve)),
        (_, 0) => (View::Accounts { all: false }, None),
        _ => (View::Accounts { all: true }, Some(Key::AllAccounts)),
    };
    Pose { view, key, press: beat }
}

pub fn stage(p: &Pal, k: &Kit, pose: &Pose) -> El {
    let view = match pose.view {
        View::Since { viewed } => card(p).gap(8.0).child(since_head(p, viewed)).child(file_list(p, viewed)).child(next_file(p, k, viewed)).key("since"),
        View::Thread { resolved } => card(p).child(thread_file(p, k, resolved)).key("thread"),
        View::Finish { sent } => finish(p, sent).key("finish"),
        View::Accounts { all } => window(p, all).key("accounts"),
    };
    // A chapter fades in over the one before it; what happens inside one lands as it does in the app.
    let mut held = el().w_full().h_full().child(view.transition(Transition::opacity().springs(ROWS)));
    if let Some(key) = pose.key {
        held = held.child(key_tag(p, format!("keycap-{}", pose.press), key.caps(k), key.says()));
    }
    frame(p, HEIGHT, held)
}

impl Key {
    /// The keys as the app has them now, a person's own shortcuts included.
    fn caps(self, k: &Kit) -> Option<El> {
        let keys = match self {
            Key::Viewed => actions::keys_for("toggle-viewed"),
            Key::Resolve => actions::keys_for("resolve-thread"),
            Key::Approve => outbox::keys_of(Verdict::Approve),
            Key::AllAccounts => actions::keys_for("account-all"),
        };
        keys.map(|keys| tips::keycaps(k, &keys))
    }

    fn says(self) -> &'static str {
        match self {
            Key::Viewed => "Viewed, next file",
            Key::Resolve => "Resolve Thread",
            Key::Approve => Verdict::Approve.title(),
            Key::AllAccounts => "All Accounts",
        }
    }
}

// MARK: The change

/// A changed file of the request, as the list and the page know it.
struct Changed {
    file: FileDiff,
    /// Why it wants another look since my review; none for one viewed whose patch is as it was.
    why: Option<(Patch, bool)>,
}

const JOB: usize = 0;

/// The request's files in the order Changes reads them on a return visit: the ones to look at
/// again, then the rest.
static FILES: LazyLock<Vec<Changed>> = LazyLock::new(|| {
    let changed = |path, diff, new, why| Changed { file: file(path, diff, new), why };
    vec![
        changed(
            "src/export/job.rs",
            "@@ -28,3 +28,4 @@ async fn run(&mut self, out: &mut Writer) -> Result<usize> {\n-    while let Some(row) = self.next_row().await? {\n+    while let Some(rows) = self.next_batch().await? {\n+        written += rows.len();\n         out.flush().await?;\n     }\n",
            false,
            Some((Patch::Changed, true)),
        ),
        changed(
            "web/src/exports.ts",
            "@@ -4,2 +4,2 @@ export async function exportLedger(id: string) {\n-  const file = await startExport(id);\n+  const job = await startExport(id);\n   return poll(job);\n",
            false,
            Some((Patch::Changed, false)),
        ),
        changed(
            "tests/export_retry.rs",
            "@@ -0,0 +1,3 @@\n+#[tokio::test]\n+async fn a_dropped_batch_is_sent_again() {\n+    let job = ExportJob::new(ledger());\n",
            true,
            Some((Patch::New, false)),
        ),
        changed("docs/exports.md", "@@ -6,1 +6,2 @@\n Exports run on a read replica.\n+Partial files are kept for an hour.\n", false, None),
    ]
});

/// What the app's comparison says once the first `viewed` files to read again are marked viewed:
/// a file leaves it as its patch is viewed.
fn comparison(viewed: usize) -> Since {
    let mut files = BTreeMap::new();
    for (f, changed) in FILES.iter().enumerate().skip(viewed) {
        if let Some((patch, reply)) = changed.why {
            let revisit = Revisit { patch: Some(patch), current: Some(f), reply: reply.then(|| "reply".to_string()), older_thread: None };
            files.insert(changed.file.new_path.clone(), revisit);
        }
    }
    let unchanged = FILES.len() - files.len();
    Since::Updated(Update { files, unchanged, ..Update::default() })
}

/// Whether file `f` is marked viewed, with the first `viewed` of the list read again.
fn state(f: usize, viewed: usize) -> Viewed {
    match FILES[f].why {
        _ if f < viewed => Viewed::Yes,
        Some((Patch::Changed, _)) => Viewed::Changed,
        Some(_) => Viewed::No,
        None => Viewed::Yes,
    }
}

// MARK: Since your review

/// The card over Changes on a return visit, in the app's own sentence.
fn since_head(p: &Pal, viewed: usize) -> El {
    let all = row().h(24.0).px(8.0).center_y().radius(6.0).child(text("All Changes").font(ui(12.0, MEDIUM)).color(p.text).single_line());
    row()
        .w_full()
        .h(36.0)
        .pl(14.0)
        .pr(6.0)
        .gap(10.0)
        .center_y()
        .radius(10.0)
        .fill(p.well)
        .border(1.0, p.line)
        .child(text("Since your review").font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
        .child(text(since::sentence(&comparison(viewed))).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(all)
}

/// The Changes tab's list of files: each row its kind of change, its path, why it wants another
/// look, its counts and whether it's viewed.
fn file_list(p: &Pal, viewed: usize) -> El {
    let comparison = comparison(viewed);
    let Since::Updated(update) = &comparison else { unreachable!("the demo's comparison is an update") };
    let mut list = col().w_full().py(3.0).radius(10.0).fill(p.well).border(1.0, p.line);
    for (f, changed) in FILES.iter().enumerate() {
        let file = &changed.file;
        let state = state(f, viewed);
        let (glyph, tint) = if file.new_file { (&I::DOC_PLUS, p.green) } else { (&I::PENCIL_SQUARE, p.tertiary) };
        let quiet = state == Viewed::Yes;
        let mut line = row()
            .key(format!("file-{f}"))
            .w_full()
            .h(26.0)
            .px(12.0)
            .gap(8.0)
            .center_y()
            .child(el().w(14.0).center().child(icon(glyph, 12.0).color(tint)))
            .child(
                text(file.new_path.clone()).font(mono(12.0, 400.0)).color(if quiet { p.tertiary } else { p.text }).single_line().grow(1.0).shrink().min_w(0.0),
            );
        if let Some(revisit) = update.files.get(&file.new_path) {
            line = line.child(reasons(p, revisit));
        }
        let cell =
            |said: Option<String>, tint| row().min_w(40.0).justify_end().children(said.map(|t| text(t).font(mono(12.0, MEDIUM)).color(tint).single_line()));
        let counts = row()
            .gap(6.0)
            .opacity(if quiet { 0.6 } else { 1.0 })
            .child(cell((file.added > 0).then(|| format!("+{}", file.added)), p.green))
            .child(cell((file.removed > 0).then(|| format!("−{}", file.removed)), p.removed));
        list = list.child(line.child(counts).child(viewed_mark(p, state)));
    }
    list
}

/// Why a file wants another look, the most pressing first: a reply's goes to its thread, so it
/// has the ink and the bubble.
fn reasons(p: &Pal, revisit: &Revisit) -> El {
    let quiet = |says: &str| text(says.to_string()).font(ui(11.5, 400.0)).color(p.secondary).single_line();
    let mut marks = row().gap(6.0).center_y();
    for (at, reason) in revisit.reasons().into_iter().enumerate() {
        if at > 0 {
            marks = marks.child(quiet("·").color(p.tertiary));
        }
        marks = marks.child(if reason == Reason::Reply {
            row().gap(4.0).center_y().child(icon(&I::BUBBLE_LINE_12, 11.0).color(p.accent)).child(quiet(since::says(reason)).color(p.text))
        } else {
            quiet(since::says(reason))
        });
    }
    marks
}

fn viewed_mark(p: &Pal, state: Viewed) -> El {
    match state {
        Viewed::Yes => filled_mark(&I::DISC, &I::SMALL_CHECK, p.green, p.well, 12.0),
        Viewed::Changed => filled_mark(&I::DISC, &I::DOT, p.amber, p.well, 12.0),
        Viewed::No => icon(&I::PLAIN_CIRCLE, 12.0).color(p.tertiary),
    }
}

/// The file the page is on: the first not yet read again, its bar over its lines.
fn next_file(p: &Pal, k: &Kit, viewed: usize) -> El {
    let changed = &FILES[viewed];
    // A reply not seen yet fills the bubble of its file's count.
    let threads = changed.why.is_some_and(|(_, reply)| reply).then_some(true);
    let mut c = file_box(p).key(format!("page-{viewed}")).child(file_bar(p, &changed.file, state(viewed, viewed), threads)).child(strong_rule(p));
    // As many of its lines as the stage has room for under the list.
    for l in lines(&changed.file).into_iter().take(3) {
        c = c.child(line(p, k, &changed.file, l, None));
    }
    c
}

fn file_box(p: &Pal) -> El {
    col().w_full().radius(10.0).clip_rounded(10.0).border(1.0, p.strong_line).fill(p.paper)
}

fn strong_rule(p: &Pal) -> El {
    el().w_full().h(1.0).fill(p.strong_line)
}

/// A file's lines as Unified shows them, without its hunk's header.
fn lines(file: &FileDiff) -> Vec<usize> {
    diff::items(file, DiffMode::Unified).iter().map(|item| item.anchor()).filter(|&l| file.lines[l].kind != crate::data::diff::LineKind::Hunk).collect()
}

fn line(p: &Pal, k: &Kit, file: &FileDiff, l: usize, mark: Option<El>) -> El {
    diff::line_view_with(p, &file.lines[l], diff::line_spans(p, k, file, l), diff::file_digits(file), None, mark).key(format!("line-{l}"))
}

/// A file's bar in Changes: its path, its thread (`fresh` with a reply not seen yet) and
/// counts, and Viewed.
fn file_bar(p: &Pal, file: &FileDiff, state: Viewed, thread: Option<bool>) -> El {
    let path = &file.new_path;
    let name = Span::new(path.rfind('/').map_or(0, |slash| slash + 1), path.len()).color(p.text).weight(MEDIUM);
    let mut bar = row()
        .w_full()
        .h(36.0)
        .pl(12.0)
        .pr(7.0)
        .gap(8.0)
        .center_y()
        .child(icon(&I::CHEVRON_DOWN, 11.0).color(p.tertiary))
        .child(rich(path.clone(), vec![name]).font(mono(12.0, 400.0)).color(p.secondary).single_line());
    if file.new_file {
        bar = bar.child(chip(p, None, "New", p.green, None, false));
    }
    bar = bar.child(el().grow(1.0));
    if let Some(fresh) = thread {
        let (glyph, tint) = if fresh { (&I::BUBBLE_12, p.accent) } else { (&I::BUBBLE_LINE_12, p.secondary) };
        bar = bar.child(row().gap(3.0).center_y().child(icon(glyph, 12.0).color(tint)).child(text("1").font(mono(12.0, MEDIUM)).color(tint).single_line()));
    }
    let mut counts = row().gap(6.0);
    if file.added > 0 {
        counts = counts.child(text(format!("+{}", file.added)).font(mono(12.0, MEDIUM)).color(p.green).single_line());
    }
    if file.removed > 0 {
        counts = counts.child(text(format!("−{}", file.removed)).font(mono(12.0, MEDIUM)).color(p.removed).single_line());
    }
    let (said, ink) = if state == Viewed::Changed { ("Changed since viewed", p.amber) } else { ("Viewed", p.secondary) };
    let viewed = row()
        .h(24.0)
        .px(7.0)
        .ml(3.0)
        .gap(5.0)
        .center_y()
        .child(icon(&I::SQUARE, 13.0).color(p.tertiary))
        .child(text(said).font(ui(12.0, MEDIUM)).color(ink).single_line());
    bar.child(counts).child(viewed)
}

// MARK: Threads

/// The line the thread is on, in `job.rs`.
const THREAD_LINE: i64 = 28;

const ASKED: &str = "Does this flush after every batch?";
const ANSWERED: &str = "Yes, so a slow reader never holds the writer for long.";

/// The file's lines with the thread hanging from its line: a mark in the line's gutter, a rule
/// down from it, and the card starting where the code does. Resolved, it's one row.
fn thread_file(p: &Pal, k: &Kit, resolved: bool) -> El {
    let file = &FILES[JOB].file;
    let mut c = file_box(p).child(file_bar(p, file, Viewed::Changed, Some(!resolved))).child(strong_rule(p));
    for l in lines(file) {
        let on = file.lines[l].new_number == Some(THREAD_LINE);
        // A reply I haven't seen fills the mark and takes the accent, as it does the rule.
        let (glyph, ink) = if resolved { (&I::BUBBLE_LINE_12, p.secondary) } else { (&I::BUBBLE_12, p.accent) };
        let mark = on.then(|| el().size(diff::MARK_TARGET, diff::MARK_TARGET).center().child(icon(glyph, 11.0).color(ink)));
        c = c.child(line(p, k, file, l, mark));
        if on {
            let reach = diff::gutter_width(2, diff::file_digits(file));
            let rail =
                el().w(reach).self_stretch().child(el().pin(Some(reach - diff::MARK_ROOM / 2.0 - 0.5), Some(0.0), None, Some(0.0)).w(1.0).fill(if resolved {
                    p.strong_line
                } else {
                    p.accent.alpha(0.6)
                }));
            let hung = if resolved { el().w_full().py(4.0).child(folded(p)) } else { el().w_full().py(8.0).child(thread_card(p)) };
            c = c.child(
                row()
                    .key(if resolved { "folded" } else { "thread" })
                    .w_full()
                    .fill(p.well)
                    .child(rail)
                    .child(col().grow(1.0).shrink().min_w(0.0).pr(14.0).child(hung)),
            );
            // The open card takes the rest of the stage; folded, the lines under it come up.
            if !resolved {
                break;
            }
        }
    }
    c
}

/// A person's initials on a soft accent disc, as their picture is before it loads.
fn face(p: &Pal, initials: &str, size: f32) -> El {
    el().size(size, size)
        .radius(size / 2.0)
        .fill(p.accent_soft)
        .center()
        .child(text(initials.to_string()).font(ui((size * 0.42).round(), SEMIBOLD)).color(p.accent).single_line())
        .child(el().absolute(0.0, 0.0).size(size, size).radius(size / 2.0).border(1.0, p.line))
}

fn thread_card(p: &Pal) -> El {
    let note = |initials: &str, name: &str, when: &str, words: &str, fresh: bool| {
        let mut meta = row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(text(name.to_string()).font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
            .child(text(when.to_string()).font(ui(12.0, 400.0)).color(p.tertiary).single_line());
        if fresh {
            meta = meta.child(
                row()
                    .gap(4.0)
                    .center_y()
                    .child(el().size(5.0, 5.0).radius(2.5).fill(p.accent))
                    .child(text("New").font(ui(12.0, SEMIBOLD)).color(p.accent).single_line()),
            );
        }
        let body = text(words.to_string()).font(ui(14.0, 400.0).lines(1.5)).color(p.text).single_line();
        row()
            .w_full()
            .padding(14.0)
            .gap(10.0)
            .items_start()
            .child(face(p, initials, 22.0))
            .child(col().gap(6.0).grow(1.0).shrink().min_w(0.0).child(meta).child(body))
    };
    let button = |glyph: &'static rune::Icon, title: &str| {
        row()
            .h(32.0)
            .px(14.0)
            .gap(6.0)
            .center_y()
            .child(icon(glyph, 11.0).color(p.secondary))
            .child(text(title.to_string()).font(ui(12.0, MEDIUM)).color(p.secondary))
    };
    col()
        .w_full()
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(p.paper)
        .border(1.0, p.strong_line)
        .child(note("RO", "Robin Okafor", "3 days ago", ASKED, false))
        .child(el().w_full().pl(46.0).child(rule(p)))
        .child(note("ML", "Maya Lindqvist", "2 hours ago", ANSWERED, true))
        .child(rule(p))
        .child(row().w_full().center_y().child(button(&I::UNDO, "Reply")).child(el().grow(1.0)).child(button(&I::CHECK, "Resolve")))
}

/// The thread once resolved: its people's faces, its first words, how many replied, and where
/// it stands.
fn folded(p: &Pal) -> El {
    row()
        .w_full()
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .fill(p.paper)
        .border(1.0, p.strong_line)
        .child(icon(&I::CHEVRON_RIGHT, 10.0).color(p.tertiary))
        .child(row().gap(2.0).center_y().child(face(p, "RO", 16.0)).child(face(p, "ML", 16.0)))
        .child(text(ASKED).font(ui(13.0, 400.0)).color(p.secondary).single_line().truncate().grow(1.0).shrink().min_w(0.0))
        .child(text("1 reply").font(ui(12.0, 400.0)).color(p.tertiary).single_line())
        .child(
            row().gap(4.0).center_y().child(icon(&I::CHECK, 11.0).color(p.green)).child(text("Resolved").font(ui(12.0, MEDIUM)).color(p.green).single_line()),
        )
}

// MARK: Finish Review

/// The comments pending in the review: where each is, and what it says.
const PENDING: [(&str, &str); 2] = [
    ("src/export/job.rs:29", "Count the rows after the flush, so a failed one isn’t counted."),
    ("web/src/exports.ts:5", "poll could give up after a minute."),
];

/// Changes with every file viewed, and the Finish Review panel hanging over it from where the
/// Review button is; once the verdict has gone, the page and the message that says so.
fn finish(p: &Pal, sent: bool) -> El {
    let page = col().w_full().h_full().child(file_list(p, FILES.len()));
    let over = if sent {
        col().key("said").absolute(0.0, 0.0).w_full().h_full().items_center().justify_end().child(message(p, "Approved ledger!214"))
    } else {
        el().key("panel").absolute(0.0, 0.0).w_full().h_full().child(panel(p).pin(None, Some(0.0), Some(0.0), None))
    };
    card(p).child(el().w_full().h_full().child(page).child(over))
}

/// The panel's heading, its list of pending comments, how much was viewed, and the verdicts.
fn panel(p: &Pal) -> El {
    let mut list = col().w_full().radius(8.0).border(1.0, p.line).clip_rounded(8.0);
    for (at, (place, words)) in PENDING.into_iter().enumerate() {
        if at > 0 {
            list = list.child(rule(p));
        }
        let place = row()
            .w_full()
            .h(18.0)
            .gap(6.0)
            .center_y()
            .child(icon(&I::DOC_ARROW, 11.0).color(p.secondary))
            .child(text(place).font(mono(12.0, 400.0)).color(p.secondary).single_line());
        let words = text(words).font(ui(13.0, 400.0)).color(p.text).single_line().truncate().w_full();
        let tool = |glyph: &'static rune::Icon| el().size(26.0, 26.0).center().child(icon(glyph, 13.0).color(p.secondary));
        list = list.child(
            row()
                .w_full()
                .center_y()
                .pr(6.0)
                .gap(2.0)
                .child(col().grow(1.0).shrink().min_w(0.0).px(12.0).py(9.0).gap(3.0).child(place).child(words))
                .child(row().gap(8.0).child(tool(&I::PENCIL_SQUARE)).child(tool(&I::TRASH))),
        );
    }
    let mut listed = col().w_full().gap(6.0).child(list);
    if let Some(viewed) = outbox::coverage(FILES.len(), FILES.len(), 0, 0) {
        listed = listed.child(text(viewed).font(ui(12.0, 400.0)).color(p.secondary).single_line());
    }
    let body = col()
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(text("Finish your review").font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
        .child(text(format!("{} pending comments post with it.", PENDING.len())).font(ui(12.0, 400.0)).color(p.secondary).single_line())
        .child(listed);
    let mut verdicts = row().w_full().gap(8.0).center_y().justify_end();
    for verdict in Verdict::ALL {
        verdicts = verdicts.child(action_button(p, format!("demo-{}", outbox::verdict_key(verdict)), None, verdict.title(), verdict == Verdict::Comment, true));
    }
    col()
        .w(outbox::WIDTH)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(p.elevated)
        .border(1.0, p.strong_line)
        .shadow(8.0, 24.0, theme::shade(if p.dark { 0.45 } else { 0.14 }))
        .child(body)
        .child(rule(p))
        .child(row().w_full().padding(12.0).child(verdicts))
}

/// A message at the foot of the window, as the pill the app says one in.
fn message(p: &Pal, says: &str) -> El {
    row()
        .h(36.0)
        .px(16.0)
        .center_y()
        .radius(18.0)
        .fill(p.elevated)
        .border(1.0, p.line)
        .shadow(6.0, 18.0, theme::shade(if p.dark { 0.4 } else { 0.12 }))
        .child(text(says.to_string()).font(ui(13.0, 400.0)).color(p.text).single_line())
}

// MARK: All accounts

/// A request in the queue.
struct Queued {
    forge: Forge,
    project: &'static str,
    number: u32,
    title: &'static str,
    author: &'static str,
    waited: &'static str,
    unread: bool,
    pipeline: PipelineStatus,
}

impl Queued {
    fn reference(&self) -> String {
        format!("{}{}{}", self.project, self.forge.reference_mark(), self.number)
    }
}

const fn queued(
    forge: Forge,
    project: &'static str,
    number: u32,
    title: &'static str,
    author: &'static str,
    waited: &'static str,
    unread: bool,
    pipeline: PipelineStatus,
) -> Queued {
    Queued { forge, project, number, title, author, waited, unread, pipeline }
}

/// Both accounts' requests, the longest waiting last. The first is the one on the card.
const QUEUE: [Queued; 4] = [
    queued(Forge::Gitlab, "ledger", 214, "Stream ledger exports in batches on a read replica", "Maya Lindqvist", "3h", false, PipelineStatus::Success),
    queued(Forge::Github, "cli", 47, "Retry flaky registry pulls", "Jo Whitfield", "5h", true, PipelineStatus::Success),
    queued(Forge::Gitlab, "hooks", 88, "Retry webhook deliveries with jittered backoff", "Devika Rao", "1d", true, PipelineStatus::Running),
    queued(Forge::Github, "cli", 42, "Add a --dry-run flag", "Jo Whitfield", "2d", false, PipelineStatus::Success),
];

const SIDEBAR: f32 = 284.0;

/// The window: the queue on its chrome, and the review it has selected on its card.
fn window(p: &Pal, all: bool) -> El {
    let mut list = col().w_full().pt(6.0);
    for (at, request) in QUEUE.iter().enumerate().filter(|(_, request)| all || request.forge == Forge::Gitlab) {
        list = list.child(queue_row(p, request, at == 0, all));
    }
    let sidebar = col().w(SIDEBAR).h_full().child(account(p, all)).child(list);
    row().w_full().h_full().child(sidebar).child(el().grow(1.0).min_w(0.0).h_full().pl(GUTTER).child(overview(p, &QUEUE[0])))
}

/// The account switcher: one forge with what waits in the other beside it, or All accounts.
fn account(p: &Pal, all: bool) -> El {
    let (mark, title, names) = if all {
        (both_marks(p, &[Forge::Gitlab, Forge::Github], 20.0), "All accounts", "@robin · @rokafor")
    } else {
        (forge_mark(p, Forge::Gitlab, 20.0), Forge::Gitlab.name(), "@robin")
    };
    let mut head = row()
        .w_full()
        .h(38.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .child(mark)
        .child(
            col()
                .child(text(title).font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
                .child(text(names).font(ui(12.0, 400.0)).color(p.tertiary).single_line()),
        )
        .child(icon(&I::CHEVRON_UP_DOWN, 10.0).color(p.tertiary))
        .child(el().grow(1.0));
    if !all {
        let waiting = QUEUE.iter().filter(|request| request.forge == Forge::Github).count();
        head = head.child(
            row()
                .h(18.0)
                .pl(3.0)
                .pr(6.0)
                .gap(4.0)
                .center_y()
                .radius(9.0)
                .fill(p.accent_soft)
                .child(forge_mark(p, Forge::Github, 12.0))
                .child(text(waiting.to_string()).font(ui(11.0, SEMIBOLD)).color(p.accent).single_line()),
        );
    }
    el().w_full().px(8.0).child(head)
}

/// A request's row in the queue; with both accounts in the list it opens its second line with
/// its forge's mark.
fn queue_row(p: &Pal, request: &Queued, selected: bool, mark: bool) -> El {
    let quiet = if selected { p.secondary } else { p.tertiary };
    let title = row()
        .gap(6.0)
        .items_start()
        .child(text(request.title).font(ui(13.0, MEDIUM).lines(1.3)).color(p.text).wrap().max_lines(2).grow(1.0).shrink().min_w(0.0))
        .child(text(request.waited).font(ui(12.0, MEDIUM)).color(quiet).single_line().pt(1.5));
    let mut meta = row().h(16.0).gap(6.0).center_y();
    if mark {
        meta = meta.child(forge_mark_quiet(p, request.forge, 12.0));
    }
    meta = meta
        .child(text(request.reference()).font(mono(12.0, 400.0)).color(quiet).single_line())
        .child(text("·").font(ui(12.0, 400.0)).color(quiet))
        .child(text(request.author).font(ui(12.0, 400.0)).color(p.secondary).single_line().truncate().shrink().min_w(0.0))
        .child(el().grow(1.0).min_w(4.0))
        .child(pipeline_dot(p, request.pipeline));
    let dot = el().size(6.0, 6.0).mt(6.0).radius(3.0).fill(if request.unread { p.accent } else { p.accent.alpha(0.0) });
    let row = row()
        .w_full()
        .items_start()
        .gap(8.0)
        .pl(10.0)
        .pr(12.0)
        .py(7.0)
        .radius(7.0)
        .child(dot)
        .child(col().gap(3.0).grow(1.0).shrink().min_w(0.0).child(title).child(meta));
    el().key(request.reference()).w_full().px(8.0).pb(1.0).child(if selected { row.fill(p.selected) } else { row })
}

/// The top of a review's Overview: where it is, its title, who asked, and its chips.
fn overview(p: &Pal, request: &Queued) -> El {
    let place = row()
        .gap(8.0)
        .center_y()
        .child(text(format!("fieldnotes/{}", request.project)).font(mono(12.0, 400.0)).color(p.tertiary).single_line())
        .child(text(format!("{}{}", request.forge.reference_mark(), request.number)).font(mono(12.0, MEDIUM)).color(p.secondary).single_line());
    let asked = format!("{} requested your review 3 hours ago", request.author);
    let asked = rich(asked, vec![Span::new(0, request.author.len()).weight(SEMIBOLD).color(p.text)]).font(ui(13.0, 400.0)).color(p.secondary).single_line();
    let tag = || row().h(22.0).px(8.0).gap(6.0).center_y().radius(6.0).fill(p.hover);
    // The same totals as the rows of the Changes list come to.
    let (added, removed) = FILES.iter().fold((0, 0), |(added, removed), changed| (added + changed.file.added, removed + changed.file.removed));
    let chips = row()
        .w_full()
        .gap(6.0)
        .flex_wrap()
        .child(chip(p, Some(&I::BRANCH), "exports-batch → main", p.secondary, None, true))
        .child(
            tag()
                .child(text(format!("+{added}")).font(mono(12.0, 400.0)).color(p.green).single_line())
                .child(text(format!("−{removed}")).font(mono(12.0, 400.0)).color(p.removed).single_line())
                .child(text(format!("· {} files", FILES.len())).font(mono(12.0, 400.0)).color(p.secondary).single_line()),
        )
        .child(
            tag()
                .child(pipeline_dot(p, request.pipeline))
                .child(text(format!("Pipeline {}", request.pipeline.label().to_lowercase())).font(ui(12.0, MEDIUM)).color(p.secondary).single_line()),
        );
    col()
        .w_full()
        .h_full()
        .px(26.0)
        .pt(30.0)
        .gap(14.0)
        .radius(CARD_RADIUS)
        .clip_rounded(CARD_RADIUS)
        .fill(p.paper)
        .border(1.0, p.line)
        .child(place)
        .child(text(request.title).font(serif(24.0, SEMIBOLD).lines(1.15).tracking(-0.2)).color(p.text).wrap())
        .child(row().gap(8.0).center_y().child(face(p, "ML", 22.0)).child(asked))
        .child(chips)
}
