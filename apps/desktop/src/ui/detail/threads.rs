use rune::{El, Tx, col, el, icon, row, text};

use super::{I, Tab, down_the_page, resolved};
use crate::app::App;
use crate::data::models::{Discussion, MergeRequest, Note};
use crate::ui::components::{avatar, reach_within};
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, ui};
use crate::ui::tips::Tip;

const FOLDED_HEIGHT: f32 = 30.0;
fn state_key(item: &str, thread: &str) -> String {
    format!("{item}|{thread}")
}

pub(super) fn wants_eyes(s: &App, item: &MergeRequest, thread: &Discussion) -> bool {
    thread.notes.iter().any(|n| !n.system && (n.pending || s.store.is_fresh(item, n)))
}

pub(super) fn starts_open(s: &App, item: &MergeRequest, thread: &Discussion) -> bool {
    resolved(thread) != Some(true) || wants_eyes(s, item, thread) || s.is_replying(item, thread)
}

pub(super) fn shows_open(s: &App, item: &MergeRequest, thread: &Discussion) -> bool {
    s.thread_folds.get(&state_key(&item.id, &thread.id)).copied().unwrap_or_else(|| starts_open(s, item, thread))
}

pub(super) fn set_open(s: &mut App, item: &str, thread: &str, open: bool) {
    s.thread_folds.insert(state_key(item, thread), open);
}

pub(super) fn unfold(s: &mut App, item: &str, thread: &str) {
    let folded =
        s.store.item(item).zip(s.store.discussions.get(item).and_then(|t| t.value())).and_then(|(it, ts)| ts.iter().find(|t| t.id == thread).map(|t| (it, t)));
    if folded.is_some_and(|(it, t)| !shows_open(s, it, t)) {
        set_open(s, item, thread, true);
    }
}

pub(super) fn stay(s: &mut App, item: &MergeRequest, thread: &Discussion) {
    let open = shows_open(s, item, thread);
    set_open(s, &item.id, &thread.id, open);
}

pub(super) fn toggle_picked(s: &mut App, tx: &mut Tx) -> bool {
    let Some(item) = s.store.selected().cloned() else { return false };
    tx.instant();
    let picked = super::picked_thread(s, &item.id).filter(|_| s.tab(&item.id) == Tab::Changes);
    let thread = picked.and_then(|id| s.store.discussions.get(&item.id).and_then(|t| t.value()).and_then(|ts| ts.iter().find(|t| t.id == id)).cloned());
    match thread {
        Some(thread) => {
            let open = shows_open(s, &item, &thread);
            set_open(s, &item.id, &thread.id, !open);
        }
        None => s.store.show("Press N to pick a thread on the changes to fold."),
    }
    true
}

pub(super) fn set_all(s: &mut App, tx: &mut Tx, open: bool) -> bool {
    let Some(item) = s.store.selected().cloned() else { return false };
    tx.instant();
    let threads = s.store.discussions.get(&item.id).and_then(|t| t.value()).cloned().unwrap_or_default();
    let files = s.store.diffs.get(&item.id).and_then(|f| f.value()).cloned().unwrap_or_default();
    let head = s.store.diff_refs.get(&item.id).map(|r| r.head_sha.clone());
    let placed = super::Placed::new(&threads, head.as_deref(), &files);
    for (t, at) in placed.at.iter().enumerate() {
        if at.is_some() {
            set_open(s, &item.id, &threads[t].id, open);
        }
    }
    true
}

fn named(thread: &Discussion) -> String {
    let Some(position) = thread.position() else { return "a line".into() };
    let path = position.new_path.clone().or_else(|| position.old_path.clone()).unwrap_or_default();
    let at = match position.lines() {
        Some((_, from, to)) => format!("lines {from} to {to}"),
        None => format!("line {}", position.new_line.or(position.old_line).unwrap_or(0)),
    };
    format!("{path} {at}")
}

pub(super) fn fold_mark(p: &Pal, item: &MergeRequest, thread: &Discussion) -> El {
    let (id, thread_id) = (item.id.clone(), thread.id.clone());
    let mark = el()
        .key("thread-mark")
        .role("button")
        .label(format!("Fold the thread on {}", named(thread)))
        .expanded(true)
        .size(18.0, 18.0)
        .center()
        .radius(4.0)
        .hover(p.hover)
        .child(icon(&I::CHEVRON_DOWN, 10.0).color(p.tertiary));
    down_the_page(Tip::new("Fold the thread"), mark).on_press(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        set_open(s, &id, &thread_id, false);
    })
}

pub(super) fn folded(s: &App, p: &Pal, item: &MergeRequest, thread: &Discussion, here: bool) -> El {
    let notes: Vec<&Note> = thread.notes.iter().filter(|n| !n.system).collect();
    let mut people: Vec<&crate::data::models::Person> = Vec::new();
    for note in &notes {
        if !people.iter().any(|person| person.username == note.author.username) {
            people.push(&note.author);
        }
    }
    let faces = row().gap(2.0).center_y().children(people.iter().take(3).map(|person| avatar(s, p, person, 16.0)));
    let first = notes.first().map(|n| n.body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()).unwrap_or_default();
    let replies = notes.len().saturating_sub(1);
    let mut line = row()
        .key("fold")
        .role("button")
        .label(format!("Show the thread on {}: {first}", named(thread)))
        .expanded(false)
        .w_full()
        .h(FOLDED_HEIGHT)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .fill(p.paper)
        .border(1.0, if here { super::here_line(p) } else { p.strong_line })
        .hover(p.hover)
        .child(icon(&I::CHEVRON_RIGHT, 10.0).color(p.tertiary))
        .child(faces)
        .child(text(first).font(ui(13.0, 400.0)).color(p.secondary).single_line().truncate().grow(1.0).shrink().min_w(0.0));
    if replies > 0 {
        line = line
            .child(text(if replies == 1 { "1 reply".to_string() } else { format!("{replies} replies") }).font(ui(12.0, 400.0)).color(p.tertiary).single_line());
    }
    if notes.iter().any(|n| n.pending) {
        line = line.child(text("Pending").font(ui(12.0, SEMIBOLD)).color(p.accent).single_line());
    }
    if notes.iter().any(|n| s.store.is_fresh(item, n)) {
        line = line.child(
            row()
                .gap(4.0)
                .center_y()
                .child(el().size(5.0, 5.0).radius(2.5).fill(p.accent))
                .child(text("New").font(ui(12.0, SEMIBOLD)).color(p.accent).single_line()),
        );
    }
    if resolved(thread) == Some(true) {
        line = line.child(
            row().gap(4.0).center_y().child(icon(&I::CHECK, 11.0).color(p.green)).child(text("Resolved").font(ui(12.0, MEDIUM)).color(p.green).single_line()),
        );
    }
    let (id, thread_id) = (item.id.clone(), thread.id.clone());
    let line = reach_within(p, down_the_page(Tip::new("Show the thread"), line)).on_press(move |s: &mut App, tx: &mut Tx| {
        tx.instant();
        set_open(s, &id, &thread_id, true);
    });
    col().key(format!("thread-{}", thread.id)).w_full().child(line)
}

#[cfg(test)]
mod tests {
    use rune::{ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

    use super::super::{Jump, go, pick_thread, step_thread};
    use super::*;
    use crate::ui::actions;

    fn app(scene: fn(&mut App)) -> Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::data::prefs::set_ephemeral(Some(crate::data::prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        frames(&mut rt, 30);
        rt
    }

    fn frames(rt: &mut Runtime<App>, n: usize) {
        for _ in 0..n {
            rt.frame(1.0 / 60.0);
        }
    }

    fn item(rt: &Runtime<App>) -> MergeRequest {
        rt.state.store.selected().cloned().expect("a review is open")
    }

    fn thread(rt: &Runtime<App>, id: &str) -> Discussion {
        let item = item(rt);
        rt.state.store.discussions.get(&item.id).and_then(|t| t.value()).and_then(|ts| ts.iter().find(|t| t.id == id)).cloned().expect("the thread")
    }

    fn open(rt: &Runtime<App>, id: &str) -> bool {
        shows_open(&rt.state, &item(rt), &thread(rt, id))
    }

    fn jump_to(rt: &mut Runtime<App>, id: &'static str) {
        rt.update(move |s, tx| {
            let jump = pick_thread(s, Tab::Changes, id).expect("the thread is on a line");
            go(s, tx, jump);
        });
        frames(rt, 6);
    }

    fn press_key(rt: &mut Runtime<App>, letter: &str) {
        rt.update(|s, tx| {
            assert!(actions::on_key(s, &KeyEvent { key: Key::Text(letter.into()), mods: Mods::default() }, tx));
        });
        frames(rt, 6);
    }

    fn command(rt: &mut Runtime<App>, id: &str) {
        let run = actions::listed(&rt.state).into_iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no command {id} offered")).run;
        rt.update(move |s, tx| run(s, tx));
        frames(rt, 6);
    }

    fn find(rt: &Runtime<App>, inside: &str, key: &str) -> Option<ElementInfo> {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && e.path.contains(inside) && e.rect[2] > 0.0 && !e.exiting)
    }

    fn click(rt: &mut Runtime<App>, e: &ElementInfo) {
        let (x, y) = (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        frames(rt, 1);
        rt.pointer_up(x, y);
        frames(rt, 6);
    }

    #[test]
    fn a_resolved_thread_starts_folded_and_what_wants_eyes_starts_open() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        assert!(!open(&rt, "t4"));
        assert!(open(&rt, "t1"), "a new note and a pending one");
        assert!(open(&rt, "draft-22"), "a pending note alone");
        assert!(open(&rt, "t5"), "unresolved and read");
        let (item, mut resolved_pending) = (item(&rt), thread(&rt, "t4"));
        resolved_pending.notes.push(Note { pending: true, ..resolved_pending.notes[0].clone() });
        assert!(starts_open(&rt.state, &item, &resolved_pending));
        rt.state.replying.insert(format!("{}|t4", item.id));
        assert!(open(&rt, "t4"), "a reply under way keeps it open");
        rt.state.replying.clear();
        rt.update(|s, _| set_open(s, &item.id, "t4", true));
        assert!(open(&rt, "t4"));
        rt.update(|s, _| set_open(s, &item.id, "t1", false));
        assert!(!open(&rt, "t1"));
    }

    #[test]
    fn a_jump_to_a_thread_unfolds_it_from_wherever_it_comes() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        assert!(!open(&rt, "t4"));
        rt.update(|s, tx| go(s, tx, Jump::Line("t4".into())));
        frames(&mut rt, 6);
        assert!(open(&rt, "t4"));
        assert!(find(&rt, "thread-t4", "resolve").is_some(), "its card is drawn");
        assert!(find(&rt, "thread-t4", "fold").is_none());
        rt.update(|s, tx| go(s, tx, Jump::Line("t5".into())));
        frames(&mut rt, 6);
        assert_eq!(rt.state.thread_folds.len(), 1, "only the folded one was written down");
    }

    #[test]
    fn n_and_p_step_onto_a_folded_thread_and_open_it() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        let id = item(&rt).id;
        jump_to(&mut rt, "t5");
        assert!(!open(&rt, "t4"));
        rt.update(|s, tx| assert!(step_thread(s, tx, true, false)));
        frames(&mut rt, 6);
        assert!(open(&rt, "t4"));
        rt.update(|s, _| set_open(s, &id, "t5", false));
        rt.update(|s, tx| assert!(step_thread(s, tx, false, false)));
        frames(&mut rt, 6);
        assert!(open(&rt, "t5"));
    }

    #[test]
    fn r_on_a_folded_thread_opens_it_and_its_reply_box() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        let id = item(&rt).id;
        jump_to(&mut rt, "t4");
        command(&mut rt, "fold-thread");
        assert!(!open(&rt, "t4"), "Fold Thread folds the thread the keys are on");
        press_key(&mut rt, "r");
        assert!(open(&rt, "t4"));
        assert!(rt.state.replying.contains(&format!("{id}|t4")));
        assert!(find(&rt, "thread-t4", "reply").is_none() && find(&rt, "thread-t4", "fold").is_none(), "the box has the card");
        let mut rt = app(crate::scene_thread_fold);
        command(&mut rt, "fold-thread");
        assert_eq!(rt.state.store.toast.take().as_deref(), Some("Press N to pick a thread on the changes to fold."));
        assert!(rt.state.thread_folds.is_empty());
    }

    #[test]
    fn fold_all_and_unfold_all_take_every_thread_on_a_line() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        command(&mut rt, "fold-threads");
        for id in ["t1", "t4", "t5", "draft-22"] {
            assert!(!open(&rt, id), "{id}");
        }
        let id = item(&rt).id;
        assert!(["t3", "draft-23"].iter().all(|t| !rt.state.thread_folds.contains_key(&format!("{id}|{t}"))));
        command(&mut rt, "unfold-threads");
        for id in ["t1", "t4", "t5", "draft-22"] {
            assert!(open(&rt, id), "{id}");
        }
        let offered: Vec<_> = actions::listed(&rt.state).into_iter().filter(|c| c.id.ends_with("thread") || c.id.ends_with("threads")).collect();
        let titles = |id: &str| offered.iter().find(|c| c.id == id).map(|c| (c.title.clone(), c.keys.is_none()));
        assert_eq!(titles("fold-thread"), Some(("Fold Thread".into(), true)));
        assert_eq!(titles("fold-threads"), Some(("Fold All Threads".into(), true)));
        assert_eq!(titles("unfold-threads"), Some(("Unfold All Threads".into(), true)));
    }

    #[test]
    fn the_folded_row_opens_with_a_press_and_the_mark_beside_its_card_folds_it_again() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        rt.update(|s, tx| go(s, tx, Jump::File(Some(1))));
        frames(&mut rt, 8);
        let row = find(&rt, "thread-t4", "fold").expect("the folded row");
        assert_eq!((row.role, row.expanded, row.focusable), ("button", Some(false), true));
        let name = row.accessible_name.clone().unwrap_or_default();
        assert!(name.contains("web/src/exports.ts line 7") && name.contains("Every two seconds"), "{name}");
        assert!((26.0..=34.0).contains(&row.rect[3]), "about thirty points: {:?}", row.rect);
        let marks = |rt: &Runtime<App>| -> Vec<ElementInfo> {
            rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("thread-mark") && !e.exiting && e.rect[2] > 0.0).collect()
        };
        let on = |rt: &Runtime<App>, line: &str| marks(rt).into_iter().find(|m| m.accessible_name.as_deref().is_some_and(|n| n.ends_with(line)));
        let open_mark = on(&rt, "exports.ts line 6").expect("an open thread's mark");
        assert_eq!((open_mark.expanded, open_mark.focusable), (Some(true), false), "the mark is for the pointer; the commands are the keyboard's");
        assert!(on(&rt, "exports.ts line 7").is_none(), "a folded one is all row");
        click(&mut rt, &row);
        assert!(open(&rt, "t4"));
        let mark = on(&rt, "exports.ts line 7").expect("open, it has its mark");
        click(&mut rt, &mark);
        assert!(!open(&rt, "t4"));
        assert!(find(&rt, "thread-t4", "fold").is_some());
    }

    #[test]
    fn a_threads_card_hangs_under_its_line_with_its_mark_in_the_margin() {
        let _serial = crate::test_support::serial();
        for scene in [crate::scene_thread_fold as fn(&mut App), crate::scene_thread_fold_split] {
            let mut rt = app(scene);
            rt.update(|s, tx| go(s, tx, Jump::File(Some(1))));
            frames(&mut rt, 8);
            let mark = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("thread-mark") && e.accessible_name.as_deref().is_some_and(|n| n.ends_with("line 6")))
                .expect("its mark")
                .rect;
            let card = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("thread-t5") && e.rect[2] > 0.0).expect("its card").rect;
            let code = rt.elements().into_iter().find(|e| e.text.as_deref().is_some_and(|t| t.contains("const done"))).expect("the line's code").rect;
            assert!(card[1] >= code[1] + code[3] - 1.0 && card[1] - code[1] - code[3] < 16.0, "card {card:?}, code {code:?}");
            assert!(mark[0] + mark[2] <= card[0] && card[0] - mark[0] < 30.0, "mark {mark:?}, card {card:?}");
            assert!(mark[1] >= card[1] - 1.0 && mark[1] < card[1] + 24.0, "mark {mark:?}, card {card:?}");
        }
    }

    #[test]
    fn the_conversation_tab_keeps_every_card_open_and_unmarked() {
        let _serial = crate::test_support::serial();
        let mut rt = app(crate::scene_thread_fold);
        rt.update(|s, tx| go(s, tx, Jump::Tab(Tab::Conversation)));
        frames(&mut rt, 8);
        assert!(!open(&rt, "t4"), "folded on the changes");
        assert!(find(&rt, "conversation-rows", "resolve").is_some(), "a card with its Resolve");
        assert!(rt.elements().into_iter().all(|e| e.key.as_deref() != Some("thread-mark") || !e.path.contains("conversation-rows")));
        assert!(rt.elements().into_iter().all(|e| e.key.as_deref() != Some("fold") || !e.path.contains("conversation-rows")));
    }
}
