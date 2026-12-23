use rune::{El, Key, KeyEvent, PointerButton, PointerEvent, Tx, WheelEvent, col, el, icon, row, text};
use rune_kit::headless::{TooltipEvent, TooltipPhase, TooltipState};
use rune_kit::{HoverCard, Kit, Placement};

use crate::app::App;
use crate::data::forge::Forge;
use crate::data::mine::Standing;
use crate::data::models::{MergeRequest, Person, ReviewState, ReviewerKind, fnv1a};
use crate::data::prefs;
use crate::data::store::relative;
use crate::ui::components::{avatar, pipeline_color, state_icon};
use crate::ui::detail::Tab;
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{MEDIUM, Pal, SEMIBOLD, mono, ui};

const CARD: &str = "hover";
pub const SURFACE: &str = "hover-card";
const GAP: f32 = 6.0;

pub fn on() -> bool {
    prefs::read(|p| p.experimental_hover_cards)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Subject {
    Request(String),
    Person { person: Person, on: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub anchor: String,
    pub subject: Subject,
}

pub struct Hover {
    target: Option<Target>,
    timing: TooltipState,
    over: Option<(String, Tab)>,
    polled: Option<String>,
}

impl Default for Hover {
    fn default() -> Self {
        // The kit's preset (300 ms to open, 200 ms to cross the gap), which opens for the keyboard
        // too and closes at a press on what it hangs from.
        Hover { target: None, timing: TooltipState::hover_card().open_on_focus(true).dismiss_on_press(true), over: None, polled: None }
    }
}

impl Hover {
    pub fn shown(&self) -> Option<&Target> {
        self.target.as_ref().filter(|_| self.timing.is_open())
    }

    pub fn idle(&self) -> bool {
        self.timing.phase() == TooltipPhase::Closed
    }

    fn is(&self, anchor: &str) -> bool {
        self.target.as_ref().is_some_and(|t| t.anchor == anchor)
    }

    fn aim(&mut self, target: Target) {
        if self.target.as_ref() != Some(&target) {
            self.timing.reset();
            self.target = Some(target);
        }
    }

    fn step(&mut self, event: TooltipEvent) -> Option<f64> {
        let _ = self.timing.step(event);
        self.timing.next_due()
    }

    pub fn enter(&mut self, target: Target, now: f64) -> Option<f64> {
        self.aim(target);
        self.step(TooltipEvent::TriggerEnter { now })
    }

    pub fn leave(&mut self, anchor: &str, now: f64) -> Option<f64> {
        if !self.is(anchor) {
            return None;
        }
        self.step(TooltipEvent::TriggerLeave { now })
    }

    pub fn over_card(&mut self, over: bool, now: f64) -> Option<f64> {
        self.step(if over { TooltipEvent::ContentEnter { now } } else { TooltipEvent::ContentLeave { now } })
    }

    pub fn focus(&mut self, target: Target, now: f64) {
        self.aim(target);
        self.step(TooltipEvent::Focus { now });
    }

    pub fn blur(&mut self, anchor: &str, now: f64) -> Option<f64> {
        if !self.is(anchor) {
            return None;
        }
        self.step(TooltipEvent::Blur { now })
    }

    pub fn dismiss(&mut self) -> bool {
        let was = !self.idle();
        // The machine's Escape: closed at once, with no grace and no warm reopening.
        self.step(TooltipEvent::Escape { now: 0.0 });
        was
    }

    pub fn clear(&mut self) {
        self.timing.reset();
        self.target = None;
        self.over = None;
    }

    pub fn tick(&mut self, now: f64) -> Option<f64> {
        self.step(TooltipEvent::Tick { now })
    }

    pub fn pin(&mut self, target: Target) {
        self.focus(target, 0.0);
        self.over = None;
    }
}

fn place(s: &App) -> Option<(String, Tab)> {
    let id = s.store.selected_id.clone()?;
    let tab = s.tab(&id);
    Some((id, tab))
}

pub fn covered(s: &App) -> bool {
    s.palette.open || covered_behind_palette(s)
}

pub fn covered_behind_palette(s: &App) -> bool {
    crate::ui::overlay::front(s).is_some() || s.popup.is_some() || s.lightbox.shown.is_some() || s.snooze_date.is_open()
}

fn wake(tx: &mut Tx, due: Option<f64>) {
    if let Some(due) = due {
        tx.wake_at(due);
    }
}

fn hovered(s: &mut App, target: &Target, over: bool, tx: &mut Tx) {
    let now = tx.clock();
    let due = if !over {
        s.hover.leave(&target.anchor, now)
    } else if tx.pressing() || covered(s) {
        None
    } else {
        s.hover.over = place(s);
        s.hover.enter(target.clone(), now)
    };
    wake(tx, due);
}

fn focused(s: &mut App, target: &Target, focused: bool, tx: &mut Tx) {
    let now = tx.clock();
    if !focused {
        let due = s.hover.blur(&target.anchor, now);
        wake(tx, due);
    } else if tx.focus_visible() && !covered(s) {
        tx.instant();
        s.hover.over = place(s);
        s.hover.focus(target.clone(), now);
    }
}

fn trigger(e: El, target: Target) -> El {
    let (resting, reached) = (target.clone(), target.clone());
    e.key(target.anchor)
        .help("")
        .on_hover_change(move |s: &mut App, over, tx: &mut Tx| hovered(s, &resting, over, tx))
        .on_focus_change(move |s: &mut App, on, tx: &mut Tx| focused(s, &reached, on, tx))
}

pub fn dismiss(s: &mut App) -> bool {
    s.hover.dismiss()
}

pub fn key(s: &mut App, ev: &KeyEvent) -> bool {
    let shown = s.hover.shown().is_some();
    s.hover.dismiss() && shown && ev.key == Key::Escape
}

pub fn watch(s: &App, root: El) -> El {
    if !on() {
        return root;
    }
    let root = root.on_any_press(|s: &mut App, _: PointerButton, _: PointerEvent, tx: &mut Tx| {
        if !tx.is_hovered(SURFACE) {
            s.hover.dismiss();
        }
    });
    if s.hover.idle() {
        return root;
    }
    root.on_wheel(|s: &mut App, _: WheelEvent, _: &mut Tx| {
        s.hover.dismiss();
        false
    })
    .on_key_preview(|s: &mut App, ev: &KeyEvent, _: &mut Tx| key(s, ev))
}

pub fn poll(s: &mut App, clock: f64, tx: &mut Tx, snapped: bool) -> bool {
    if s.hover.target.is_none() && s.hover.polled.is_none() {
        return false;
    }
    if !on() || covered(s) || s.hover.over.as_ref().is_some_and(|over| Some(over) != place(s).as_ref()) {
        s.hover.clear();
    } else if s.hover.target.is_some() {
        let before = s.hover.shown().is_some();
        if let Some(due) = s.hover.tick(clock) {
            tx.wake_at(due);
        }
        // A card arriving after its rest, or leaving after its grace, comes and goes on the kit's
        // overlay motion (Reduce Motion keeps its fade and drops the rest); nothing the reader
        // did this frame asked for speed.
        if s.hover.shown().is_some() != before && !snapped {
            tx.animated();
        }
    }
    let now = s.hover.shown().map(|t| t.anchor.clone());
    let changed = now != s.hover.polled;
    s.hover.polled = now;
    changed
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct References {
    doc: String,
    known: Vec<(String, String)>,
}

fn in_project(item: &MergeRequest, base: &str) -> bool {
    item.web_url.strip_prefix(base).is_some_and(|rest| rest.starts_with("/-/merge_requests/") || rest.starts_with("/pull/"))
}

pub fn references(s: &App, forge: Forge, base: Option<&str>, doc: &str, source: &str) -> Option<References> {
    if !on() || !source.contains(['#', '!']) {
        return None;
    }
    let base = base?.trim_end_matches('/');
    let here = s.store.selected_id.as_deref();
    let mut known: Vec<(String, String)> = Vec::new();
    let lists = s.store.accounts.values().flat_map(|a| a.open.iter().chain(&a.mine).chain(&a.done));
    for item in lists.filter(|m| m.forge == forge && Some(m.id.as_str()) != here && in_project(m, base)) {
        if !known.iter().any(|(iid, _)| *iid == item.iid) {
            known.push((item.iid.clone(), item.id.clone()));
        }
    }
    (!known.is_empty()).then(|| References { doc: doc.to_string(), known })
}

pub fn reference_key(doc: &str, content: &str, at: usize) -> String {
    format!("{}-{at}", block_key(doc, content))
}

fn block_key(doc: &str, content: &str) -> String {
    format!("hover-ref-{:x}", fnv1a(&format!("{doc}\n{content}")))
}

impl References {
    /// The request `mark` and `number` name, when Mrow has it. GitLab's `!12` is a merge request
    /// and its `#12` an issue; GitHub's `#12` is whichever has that number, so a pull request
    /// Mrow has by it is the one.
    pub fn request(&self, forge: Forge, mark: char, number: &str) -> Option<&str> {
        if !matches!((forge, mark), (Forge::Gitlab, '!') | (Forge::Github, '#')) {
            return None;
        }
        self.known.iter().find(|(iid, _)| iid == number).map(|(_, id)| id.as_str())
    }

    pub fn block_key(&self, content: &str) -> String {
        block_key(&self.doc, content)
    }

    pub fn pill(&self, pill: El, forge: Forge, mark: char, number: &str, block: &str, at: usize) -> El {
        let Some(id) = self.request(forge, mark, number) else { return pill };
        trigger(pill, Target { anchor: format!("{block}-{at}"), subject: Subject::Request(id.to_string()) })
    }
}

pub fn person_key(slot: &str) -> String {
    format!("hover-person-{slot}")
}

pub fn person(e: El, slot: &str, person: &Person, item: &MergeRequest) -> El {
    if !on() {
        return e;
    }
    trigger(e, Target { anchor: person_key(slot), subject: Subject::Person { person: person.clone(), on: item.id.clone() } })
}

pub fn person_stop(e: El, p: &Pal, slot: &str, said: String, about: &Person, item: &MergeRequest) -> El {
    if !on() {
        return e;
    }
    let stop = person(e, slot, about, item).role("img").label(said);
    stop.focusable(true).keyboard_focus_only().focus_ring(2.0, 1.0, p.accent)
}

pub fn layers(s: &App, p: &Pal, k: &Kit) -> Vec<El> {
    let mut layer = Vec::new();
    let Some(target) = s.hover.shown().filter(|_| on()) else { return layer };
    let card = match &target.subject {
        Subject::Request(id) => s.store.item(id).map(|item| (format!("{} {}", item.full_reference(), item.title), 320.0, request_card(s, p, k, item))),
        Subject::Person { person, on } => s.store.item(on).map(|item| (person.name.clone(), 264.0, person_card(s, p, person, item))),
    };
    let Some((label, width, body)) = card else { return layer };
    HoverCard::new(CARD)
        .anchor_key(target.anchor.clone())
        // Above, so the prose still to be read stays in view; Rune flips it below when there's no
        // room, and slides it along to stay in the window. Either way it clears what it hangs from.
        .placement(Placement::TopStart)
        .gutter(GAP)
        .width(width)
        .role("note")
        .label(label)
        .open(true)
        .on_hover_tx(|s: &mut App, over, tx: &mut Tx| {
            let due = s.hover.over_card(over, tx.clock());
            wake(tx, due);
        })
        .child(body)
        .build_overlay(k, &mut layer);
    layer
        .into_iter()
        .map(|surface| {
            surface.on_escape(|s: &mut App, tx: &mut Tx| {
                tx.instant();
                s.hover.dismiss();
            })
        })
        .collect()
}

fn hairline(p: &Pal) -> El {
    el().w_full().h(1.0).fill(p.line)
}

fn fact(mark: El, words: String, ink: rune::Color) -> El {
    row()
        .w_full()
        .gap(7.0)
        .items_start()
        .child(el().size(14.0, 17.0).center().child(mark))
        .child(text(words).font(ui(12.5, MEDIUM).lines(1.35)).color(ink).wrap().max_lines(2).grow(1.0).shrink().min_w(0.0))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stands {
    Mine(Standing, String),
    Merged,
    Closed,
    Draft,
    Review(ReviewState),
    Open,
}

pub fn standing(s: &App, item: &MergeRequest) -> Stands {
    match item.state.as_str() {
        "merged" => Stands::Merged,
        "closed" => Stands::Closed,
        _ if s.store.is_mine(item) => {
            let status = s.store.status_of(item);
            Stands::Mine(status.standing, status.step)
        }
        _ if item.draft => Stands::Draft,
        _ if item.my_state == ReviewState::Unknown => Stands::Open,
        _ => Stands::Review(item.my_state),
    }
}

fn request_card(s: &App, p: &Pal, k: &Kit, item: &MergeRequest) -> El {
    let mut top = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(item.full_reference()).font(mono(12.0, 400.0)).color(p.secondary).single_line().truncate().grow(1.0).shrink().min_w(0.0));
    if let Some(pipe) = item.pipeline {
        top = top.child(
            row()
                .gap(5.0)
                .center_y()
                .child(el().size(7.0, 7.0).radius(3.5).fill(pipeline_color(p, pipe)))
                .child(text(pipe.label()).font(ui(12.0, 400.0)).color(p.tertiary).single_line()),
        );
    }
    let age = match (item.merged_at, item.closed_at) {
        (Some(at), _) => format!("merged {}", relative(at)),
        (None, Some(at)) => format!("closed {}", relative(at)),
        (None, None) => format!("opened {}", relative(item.created_at)),
    };
    let by = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(avatar(s, p, &item.author, 16.0).help(""))
        .child(text(item.author.name.clone()).font(ui(12.0, MEDIUM)).color(p.secondary).single_line().truncate().shrink().min_w(0.0))
        .child(text(format!("· {age}")).font(ui(12.0, 400.0)).color(p.tertiary).single_line());
    let stands = match standing(s, item) {
        Stands::Mine(standing, step) => fact(crate::ui::mine::standing_mark(p, standing, 13.0, k.c.surface_raised).help(""), step, p.text),
        Stands::Merged => fact(icon(&I::MERGE, 13.0).color(p.blue), "Merged".into(), p.text),
        Stands::Closed => fact(icon(&I::CLOSE, 13.0).color(p.red), "Closed".into(), p.text),
        Stands::Draft => fact(icon(&I::DASHED_CIRCLE, 13.0).color(p.tertiary), "Draft".into(), p.secondary),
        Stands::Review(state) => fact(state_icon(p, state, 13.0), format!("Your review: {}", state.label().to_lowercase()), p.text),
        Stands::Open => fact(icon(&I::PULL, 13.0).color(p.secondary), "Open".into(), p.secondary),
    };
    col()
        .w_full()
        .padding(8.0)
        .gap(8.0)
        .child(top)
        .child(text(item.title.clone()).font(ui(14.0, SEMIBOLD).lines(1.3)).color(p.text).wrap().max_lines(2).w_full())
        .child(by)
        .child(hairline(p))
        .child(stands)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Known {
    Author,
    Asked,
    Reviewer(ReviewState),
    Team,
    Favourite,
}

pub fn known(person: &Person, item: &MergeRequest) -> Vec<Known> {
    let same = |a: &str| a.eq_ignore_ascii_case(&person.username);
    let mut out = Vec::new();
    if same(&item.author.username) {
        out.push(Known::Author);
    } else if item.requested_by.as_ref().is_some_and(|by| same(&by.username)) && !item.requested_at_is_guess {
        out.push(Known::Asked);
    }
    if let Some(reviewer) = item.reviewers.iter().find(|r| same(&r.person.username)) {
        out.push(if reviewer.kind == ReviewerKind::Team { Known::Team } else { Known::Reviewer(reviewer.state) });
    }
    if crate::data::reviewers::of(item).has(&person.username) {
        out.push(Known::Favourite);
    }
    out
}

fn person_card(s: &App, p: &Pal, person: &Person, item: &MergeRequest) -> El {
    let me = s.store.me_of(item.kind()).is_some_and(|m| m.username.eq_ignore_ascii_case(&person.username));
    let noun = item.kind().noun();
    let name = if me { format!("{} (you)", person.name) } else { person.name.clone() };
    let head = row().w_full().gap(10.0).center_y().child(avatar(s, p, person, 36.0).help("")).child(
        col()
            .gap(1.0)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .child(text(name).font(ui(14.0, SEMIBOLD).lines(1.3)).color(p.text).single_line().truncate())
            .child(text(format!("@{}", person.username)).font(mono(12.0, 400.0)).color(p.tertiary).single_line().truncate()),
    );
    let facts: Vec<El> = known(person, item)
        .into_iter()
        .map(|known| match known {
            Known::Author => fact(icon(&I::PULL, 13.0).color(p.secondary), format!("Opened this {noun}"), p.text),
            Known::Asked => fact(icon(&I::PERSON, 13.0).color(p.secondary), "Asked for your review".into(), p.text),
            Known::Reviewer(state) => fact(state_icon(p, state, 13.0), format!("Reviewer · {}", state.label()), p.text),
            Known::Team => fact(icon(&I::PERSON_FILL, 13.0).color(p.secondary), "A team asked to review".into(), p.text),
            Known::Favourite => fact(icon(&I::STAR_FILL, 13.0).color(p.amber), "One of your favourite reviewers".into(), p.secondary),
        })
        .collect();
    let mut c = col().w_full().padding(8.0).gap(8.0).child(head);
    if !facts.is_empty() {
        c = c.child(hairline(p)).child(col().w_full().gap(5.0).children(facts));
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(anchor: &str) -> Target {
        Target { anchor: anchor.into(), subject: Subject::Request(format!("gitlab:fieldnotes/ledger!{anchor}")) }
    }

    #[test]
    fn a_rest_opens_the_card_and_a_pass_does_not() {
        let mut h = Hover::default();
        assert_eq!(h.enter(target("a"), 1.0), Some(1.3), "it asks for the clock when the rest is up");
        assert!(h.shown().is_none() && !h.idle());
        h.tick(1.2);
        assert!(h.shown().is_none(), "not before the rest is up");
        h.tick(1.3);
        assert_eq!(h.shown(), Some(&target("a")));
        let mut h = Hover::default();
        h.enter(target("a"), 1.0);
        assert_eq!(h.leave("a", 1.1), None);
        h.tick(1.5);
        assert!(h.shown().is_none() && h.idle());
    }

    #[test]
    fn the_card_waits_while_the_pointer_crosses_to_it() {
        let mut h = Hover::default();
        h.enter(target("a"), 0.0);
        h.tick(0.3);
        assert_eq!(h.leave("a", 1.0), Some(1.2), "a moment's grace, not gone at once");
        assert!(h.shown().is_some());
        h.over_card(true, 1.1);
        h.tick(5.0);
        assert!(h.shown().is_some());
        assert_eq!(h.over_card(false, 6.0), Some(6.2));
        h.enter(target("a"), 6.1);
        h.tick(9.0);
        assert!(h.shown().is_some());
        h.leave("a", 10.0);
        h.tick(10.1);
        assert!(h.shown().is_some());
        h.tick(10.2);
        assert!(h.shown().is_none() && h.idle());
    }

    #[test]
    fn a_dismissal_closes_at_once_and_stays_closed_until_the_pointer_comes_back() {
        let mut h = Hover::default();
        h.enter(target("a"), 0.0);
        h.tick(0.3);
        assert!(h.dismiss());
        assert!(h.shown().is_none() && h.idle(), "no grace for Escape, a press or a scroll");
        h.tick(5.0);
        assert!(h.shown().is_none(), "the pointer still resting there doesn't bring it back");
        h.leave("a", 6.0);
        h.enter(target("a"), 7.0);
        h.tick(7.3);
        assert!(h.shown().is_some(), "leaving and coming back does");
        let mut h = Hover::default();
        h.enter(target("a"), 0.0);
        assert!(h.dismiss());
        h.tick(1.0);
        assert!(h.shown().is_none());
        assert!(!h.dismiss(), "nothing to take down");
    }

    #[test]
    fn there_is_one_card_and_another_takes_its_place() {
        let mut h = Hover::default();
        h.enter(target("a"), 0.0);
        h.tick(0.3);
        h.enter(target("b"), 1.0);
        assert!(h.shown().is_none());
        assert_eq!(h.leave("a", 1.05), None);
        h.tick(1.3);
        assert_eq!(h.shown(), Some(&target("b")));
    }

    #[test]
    fn the_keyboard_opens_it_at_once_and_blur_closes_it() {
        let mut h = Hover::default();
        h.focus(target("a"), 2.0);
        assert_eq!(h.shown(), Some(&target("a")));
        assert_eq!(h.blur("a", 3.0), Some(3.2));
        h.tick(3.2);
        assert!(h.shown().is_none());
    }

    #[test]
    fn a_reference_names_a_request_only_as_its_forge_writes_one() {
        let r = References { doc: "note-1".into(), known: vec![("240".into(), "gitlab:fieldnotes/ledger!240".into())] };
        assert_eq!(r.request(Forge::Gitlab, '!', "240"), Some("gitlab:fieldnotes/ledger!240"));
        assert_eq!(r.request(Forge::Gitlab, '#', "240"), None, "GitLab's #240 is an issue");
        assert_eq!(r.request(Forge::Gitlab, '!', "12"), None, "not one Mrow has");
        assert_eq!(r.request(Forge::Github, '#', "240"), Some("gitlab:fieldnotes/ledger!240"));
        assert_eq!(r.request(Forge::Github, '!', "240"), None);
        assert_ne!(reference_key("note-1", "See !240", 4), reference_key("note-2", "See !240", 4), "two comments' pills are told apart");
        assert_ne!(reference_key("note-1", "See !240", 4), reference_key("note-1", "Or see !240", 7));
    }

    const FRAME: f64 = 1.0 / 60.0;
    const BASE: &str = "https://gitlab.example.com/fieldnotes/ledger";

    fn window(scene: fn(&mut App)) -> rune::Runtime<App> {
        crate::HEADLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut rt = crate::window_app().headless_runtime((1240.0, 820.0), rune::Env::new(true, 1.0));
        rt.update(|s, _| scene(s));
        wait(&mut rt, 0.3);
        rt
    }

    fn comment() -> rune::Runtime<App> {
        let mut rt = window(crate::scene_hover_reference);
        rt.update(|s, _| s.hover.clear());
        wait(&mut rt, 0.1);
        rt
    }

    fn wait(rt: &mut rune::Runtime<App>, seconds: f64) {
        for _ in 0..(seconds / FRAME).round() as usize {
            rt.frame(FRAME);
        }
    }

    fn element(rt: &rune::Runtime<App>, key: &str) -> Option<rune::ElementInfo> {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting)
    }

    fn card(rt: &rune::Runtime<App>) -> Option<rune::ElementInfo> {
        element(rt, SURFACE)
    }

    fn settled(rt: &mut rune::Runtime<App>) -> [f32; 4] {
        rt.settle_all();
        rt.frame(FRAME);
        card(rt).expect("the card").rect
    }

    fn pill_key(reference: &str) -> String {
        let body = crate::fixtures::references_thread().notes[0].body.clone();
        reference_key("note-41", &body, body.find(reference).expect("the comment names it"))
    }

    fn middle(rect: [f32; 4]) -> (f32, f32) {
        (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
    }

    fn point_at(rt: &mut rune::Runtime<App>, key: &str) -> (f32, f32) {
        let (x, y) = middle(element(rt, key).unwrap_or_else(|| panic!("no element keyed {key}")).rect);
        rt.pointer_move(x, y);
        rt.frame(FRAME);
        (x, y)
    }

    fn rest_on_240(rt: &mut rune::Runtime<App>) -> (f32, f32) {
        let at = point_at(rt, &pill_key("!240"));
        wait(rt, 0.5);
        assert!(card(rt).is_some(), "resting on a reference Mrow has opens its card");
        at
    }

    fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
        a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
    }

    #[test]
    fn resting_on_a_reference_opens_its_card_clear_of_the_pill_and_passing_over_does_not() {
        let _serial = crate::test_support::serial();
        let mut rt = comment();
        let key = pill_key("!240");
        point_at(&mut rt, &key);
        wait(&mut rt, 0.15);
        assert!(card(&rt).is_none());
        rt.pointer_move(40.0, 700.0);
        wait(&mut rt, 0.6);
        assert!(card(&rt).is_none(), "a pointer passing over opens nothing");
        assert!(rt.state.hover.idle());
        point_at(&mut rt, &key);
        wait(&mut rt, 0.25);
        assert!(card(&rt).is_none(), "not before the rest is up");
        wait(&mut rt, 0.3);
        let shown = card(&rt).expect("the card");
        assert_eq!(shown.role, "note");
        assert!(shown.label.as_deref().is_some_and(|l| l.starts_with("fieldnotes/ledger!240 ")), "{:?}", shown.label);
        let (at, pill) = (settled(&mut rt), element(&rt, &key).unwrap().rect);
        assert!(!overlap(at, pill), "the card never covers the pill it describes: {at:?} {pill:?}");
        assert!(at[0] >= 0.0 && at[1] >= 0.0 && at[0] + at[2] <= 1240.0 && at[1] + at[3] <= 820.0, "inside the window: {at:?}");
        let says = |words: &str| rt.elements().iter().any(|e| e.path.contains(SURFACE) && e.text.as_deref() == Some(words));
        let item = rt.state.store.mine().iter().find(|m| m.iid == "240").cloned().unwrap();
        assert!(says(&item.title));
        assert!(says(&rt.state.store.status_of(&item).step), "my own request's next step");
        assert_eq!(element(&rt, &key).unwrap().help, None);
    }

    #[test]
    fn the_card_stays_while_the_pointer_is_on_it_and_goes_a_moment_after_it_leaves() {
        let _serial = crate::test_support::serial();
        let mut rt = comment();
        rest_on_240(&mut rt);
        let (x, y) = middle(settled(&mut rt));
        rt.pointer_move(x, y);
        wait(&mut rt, 1.0);
        assert!(card(&rt).is_some(), "it stays while the pointer is on it");
        rt.pointer_move(40.0, 700.0);
        wait(&mut rt, 0.1);
        assert!(card(&rt).is_some(), "not gone at once");
        wait(&mut rt, 0.6);
        assert!(card(&rt).is_none(), "gone once the grace is up");
    }

    #[test]
    fn escape_a_scroll_a_press_and_another_key_each_take_it_down_at_once() {
        let _serial = crate::test_support::serial();
        let key = |key| rune::KeyEvent { key, mods: rune::Mods::default() };
        let mut rt = comment();
        let (x, y) = rest_on_240(&mut rt);
        rt.key(key(rune::Key::Escape));
        rt.frame(FRAME);
        assert!(rt.state.hover.shown().is_none(), "Escape");
        wait(&mut rt, 1.0);
        assert!(card(&rt).is_none(), "and the pointer still resting there doesn't bring it back");
        for (what, act) in [
            // As a window's wheel arrives (`Runtime::wheel` scrolls without asking any handler).
            (
                "a scroll",
                (|rt: &mut rune::Runtime<App>, x, y| rt.wheel_event(rune::WheelEvent::new(0.0, -40.0).at(x, y))) as fn(&mut rune::Runtime<App>, f32, f32),
            ),
            ("a press", |rt, _, _| {
                rt.pointer_down(700.0, 110.0);
                rt.pointer_up(700.0, 110.0);
            }),
            ("a key", |rt, _, _| rt.key(rune::KeyEvent { key: rune::Key::Text("x".into()), mods: rune::Mods::default() })),
        ] {
            let mut rt = comment();
            let (x, y) = rest_on_240(&mut rt);
            act(&mut rt, x, y);
            rt.frame(FRAME);
            assert!(rt.state.hover.shown().is_none(), "{what} takes the card down");
            wait(&mut rt, 0.3);
            assert!(card(&rt).is_none(), "{what}");
        }
        let _ = (x, y);
    }

    #[test]
    fn the_card_sits_above_its_pill_and_below_when_there_is_no_room_and_the_scroll_goes_on() {
        let _serial = crate::test_support::serial();
        let mut rt = window(|s| {
            crate::scene_hover_person(s);
            s.hover.clear();
            let id = s.store.selected_id.clone().unwrap();
            let filler: String = (1..40).map(|n| format!("Paragraph {n} of a long description.\n\n")).collect();
            let request = s.store.accounts.get_mut(&Forge::Gitlab).unwrap().open.iter_mut().find(|m| m.id == id).unwrap();
            request.description = format!("See !240 for the columns.\n\n{filler}");
        });
        let pill =
            |rt: &rune::Runtime<App>| rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("hover-ref-"))).expect("the pill");
        let rest = |rt: &mut rune::Runtime<App>| {
            let at = pill(rt);
            let (x, y) = middle(at.rect);
            rt.pointer_move(x, y);
            wait(rt, 0.5);
            (settled(rt), at.rect, (x, y))
        };
        let (above, at, (x, y)) = rest(&mut rt);
        assert!(above[1] + above[3] <= at[1], "above the pill, clear of it: {above:?} {at:?}");
        assert!((above[0] - at[0]).abs() < 1.0, "its edge on the pill's: {above:?} {at:?}");
        rt.wheel_event(rune::WheelEvent::new(0.0, -(at[1] - 92.0)).at(x, y).precise(true));
        rt.frame(FRAME);
        assert!(rt.state.hover.shown().is_none(), "the scroll takes the card down");
        wait(&mut rt, 0.3);
        let moved = pill(&rt).rect;
        assert!((moved[1] - 92.0).abs() < 2.0, "and the page scrolled all the same: {moved:?}");
        rt.pointer_move(40.0, 700.0);
        wait(&mut rt, 0.3);
        let (below, at, _) = rest(&mut rt);
        assert!(below[1] >= at[1] + at[3], "below the pill when there's no room above: {below:?} {at:?}");
        assert!(below[1] + below[3] <= 820.0 && below[0] + below[2] <= 1240.0);
    }

    #[test]
    fn a_key_goes_on_to_the_field_being_typed_in_and_escape_is_spent_on_the_card() {
        let _serial = crate::test_support::serial();
        let mut rt = comment();
        let id = rt.state.store.selected_id.clone().unwrap();
        let draft = crate::app::DraftKey::Comment(id);
        let composer = |rt: &rune::Runtime<App>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("input") && e.path.contains("/composer/"));
        let (x, y) = middle(composer(&rt).expect("the comment box").rect);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        wait(&mut rt, 0.1);
        let typing = |rt: &rune::Runtime<App>| composer(rt).is_some_and(|e| e.focused);
        assert!(typing(&rt), "the comment box has the keyboard");
        rest_on_240(&mut rt);
        rt.key(rune::KeyEvent::from(rune::Key::Text("x".into())));
        rt.frame(FRAME);
        rt.frame(FRAME);
        assert!(card(&rt).is_none(), "typing takes the card down");
        assert_eq!(rt.state.draft_text(&draft), "x", "and the letter still lands in the box");
        rt.pointer_move(40.0, 700.0);
        wait(&mut rt, 0.4);
        rest_on_240(&mut rt);
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        rt.frame(FRAME);
        rt.frame(FRAME);
        assert!(card(&rt).is_none());
        assert!(typing(&rt), "one layer at a time: Escape closed the card and nothing behind it");
        assert_eq!(rt.state.draft_text(&draft), "x");
    }

    #[test]
    fn a_press_before_the_rest_is_up_means_no_card() {
        let _serial = crate::test_support::serial();
        let mut rt = comment();
        point_at(&mut rt, &pill_key("!240"));
        wait(&mut rt, 0.1);
        rt.pointer_down(700.0, 110.0);
        rt.pointer_up(700.0, 110.0);
        wait(&mut rt, 0.6);
        assert!(card(&rt).is_none());
    }

    #[test]
    fn a_selection_dragged_across_a_reference_opens_nothing() {
        let _serial = crate::test_support::serial();
        let mut rt = comment();
        let (x, y) = middle(element(&rt, &pill_key("!240")).unwrap().rect);
        rt.pointer_move(x + 160.0, y);
        rt.pointer_down(x + 160.0, y);
        rt.frame(FRAME);
        rt.pointer_move(x, y);
        wait(&mut rt, 0.6);
        assert!(card(&rt).is_none(), "no card while a selection is being dragged");
        assert!(rt.state.hover.idle(), "and none waiting for the button to come up");
    }

    #[test]
    fn the_keyboard_reaching_a_reference_opens_its_card_at_once() {
        let _serial = crate::test_support::serial();
        let mut rt = comment();
        let key = pill_key("!169");
        rt.update(move |_, tx| tx.focus(key, true));
        rt.frame(FRAME);
        rt.frame(FRAME);
        let shown = card(&rt).expect("no wait for the keyboard");
        assert!(shown.label.as_deref().is_some_and(|l| l.starts_with("fieldnotes/ledger!169 ")));
        assert!(!element(&rt, SURFACE).unwrap().focused && !rt.elements().iter().any(|e| e.path.contains(SURFACE) && e.focused), "focus stays on the pill");
        assert!(rt.elements().iter().any(|e| e.path.contains(SURFACE) && e.text.as_deref() == Some("Merged")));
    }

    #[test]
    fn a_reference_mrow_doesnt_have_stays_a_plain_link() {
        let _serial = crate::test_support::serial();
        let mut rt = comment();
        let plain = rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("ref-") && k.ends_with("-12"))).expect("the #12 pill");
        assert_eq!(plain.help.as_deref(), Some("Open in GitLab"));
        let (x, y) = middle(plain.rect);
        rt.pointer_move(x, y);
        wait(&mut rt, 1.0);
        assert!(card(&rt).is_none() && rt.state.hover.idle(), "no card, and nothing waiting");
    }

    #[test]
    fn the_card_goes_with_the_review_it_opened_over() {
        let _serial = crate::test_support::serial();
        let mut rt = comment();
        rest_on_240(&mut rt);
        rt.update(|s, _| {
            let other = s.store.visible_items().iter().find(|m| m.iid == "88").map(|m| m.id.clone());
            s.store.select(other);
        });
        wait(&mut rt, 0.1);
        assert!(card(&rt).is_none() && rt.state.hover.shown().is_none());
    }

    #[test]
    fn a_card_never_shares_the_window_with_a_sheet_a_panel_or_the_palette() {
        let _serial = crate::test_support::serial();
        let covers: [(&str, fn(&mut App)); 4] = [
            ("Settings", |s| s.settings_open = true),
            ("the palette", |s| s.palette.open = true),
            ("the inbox", |s| s.inbox_open = true),
            ("the review panel", |s| s.review_panel = s.store.selected_id.clone()),
        ];
        for (what, open) in covers {
            let mut rt = comment();
            rest_on_240(&mut rt);
            rt.update(move |s, _| open(s));
            wait(&mut rt, 0.1);
            assert!(card(&rt).is_none() && rt.state.hover.shown().is_none(), "{what} opening takes the card down");
            let mut rt = comment();
            rt.update(move |s, _| open(s));
            wait(&mut rt, 0.1);
            let key = pill_key("!169");
            rt.update(move |_, tx| tx.focus(key, true));
            wait(&mut rt, 0.6);
            assert!(card(&rt).is_none() && rt.state.hover.idle(), "no card beside {what}");
        }
    }

    #[test]
    fn reduce_motion_shows_the_card_without_its_motion() {
        let _serial = crate::test_support::serial();
        // Reduce Motion keeps Rune's fade, as it should; it's the movement that goes.
        let arrives = |reduced: bool| {
            let mut rt = comment();
            rt.set_system_reduced_motion(reduced);
            rt.frame(FRAME);
            point_at(&mut rt, &pill_key("!240"));
            for _ in 0..60 {
                rt.frame(FRAME);
                if let Some(card) = card(&rt) {
                    return card.scale;
                }
            }
            panic!("the card never came");
        };
        let scale = arrives(false);
        assert!(scale < 0.999, "it grows in on the kit's overlay motion: {scale}");
        let scale = arrives(true);
        assert!((scale - 1.0).abs() < 1e-3, "at its size from the first frame under Reduce Motion: {scale}");
    }

    #[test]
    fn with_the_experiment_off_the_page_is_as_it_was() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_hover_reference);
        rt.update(|s, _| {
            s.hover.clear();
            prefs::update(|p| p.experimental_hover_cards = false);
        });
        wait(&mut rt, 0.1);
        assert!(!rt.elements().iter().any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("hover-"))), "nothing of the cards is in the tree");
        let pill = rt.elements().into_iter().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("ref-") && k.ends_with("-240"))).expect("the !240 pill");
        assert_eq!(pill.help.as_deref(), Some("Open in GitLab"));
        let (x, y) = middle(pill.rect);
        rt.pointer_move(x, y);
        wait(&mut rt, 1.0);
        assert!(card(&rt).is_none());
        assert!(rt.state.hover.idle() && rt.state.hover.target.is_none(), "the pointer resting there set nothing going");
        let mut rt = window(crate::scene_hover_reference);
        assert!(card(&rt).is_some());
        rt.update(|_, _| prefs::update(|p| p.experimental_hover_cards = false));
        wait(&mut rt, 0.1);
        assert!(card(&rt).is_none());
    }

    #[test]
    fn resting_on_a_reviewer_opens_their_card() {
        let _serial = crate::test_support::serial();
        let mut rt = window(crate::scene_hover_person);
        let pinned = card(&rt).expect("the scene's card");
        assert_eq!(pinned.label.as_deref(), Some("Tomás Varga"));
        rt.update(|s, _| s.hover.clear());
        wait(&mut rt, 0.1);
        assert!(card(&rt).is_none());
        let key = person_key("reviewer-tomas.v");
        assert_eq!(element(&rt, &key).unwrap().help, None, "the card says the state the tooltip did");
        point_at(&mut rt, &key);
        wait(&mut rt, 0.5);
        assert!(card(&rt).is_some(), "their card");
        let at = settled(&mut rt);
        assert!(!overlap(at, element(&rt, &key).unwrap().rect), "clear of their line: {at:?}");
        let says = |words: &str| rt.elements().iter().any(|e| e.path.contains(SURFACE) && e.text.as_deref() == Some(words));
        assert!(says("@tomas.v") && says("Reviewer · Approved") && says("One of your favourite reviewers"));
    }

    #[test]
    fn what_mrow_knows_about_someone_is_their_part_in_the_review() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let (accounts, ..) = crate::fixtures::load();
        let item = accounts[&Forge::Gitlab].open.iter().find(|m| m.iid == "214").cloned().unwrap();
        assert_eq!(known(&item.author, &item), vec![Known::Author]);
        let tomas = item.reviewers.iter().find(|r| r.person.username == "tomas.v").unwrap().person.clone();
        assert_eq!(known(&tomas, &item), vec![Known::Reviewer(ReviewState::Approved)]);
        crate::data::reviewers::toggle(&item, &tomas);
        assert_eq!(known(&tomas, &item), vec![Known::Reviewer(ReviewState::Approved), Known::Favourite]);
        assert_eq!(known(&Person::new("jonah.ek", "Jonah Ek"), &item), vec![], "someone who only commented");
    }

    #[test]
    fn references_are_looked_up_in_the_lists_mrow_has_and_nowhere_else() {
        let _serial = crate::test_support::serial();
        let mut on = prefs::Prefs::default();
        on.experimental_hover_cards = true;
        prefs::set_ephemeral(Some(on));
        let mut s = App::default();
        let (accounts, diffs, threads) = crate::fixtures::load();
        s.store.load_fixture(accounts, diffs, threads);
        let here = s.store.open().iter().find(|m| m.iid == "214").map(|m| m.id.clone());
        s.store.select(here);
        let found = references(&s, Forge::Gitlab, Some(&format!("{BASE}/")), "note-1", "See !240 and !169.").expect("the project's requests");
        assert!(found.request(Forge::Gitlab, '!', "240").is_some(), "one of my own");
        assert!(found.request(Forge::Gitlab, '!', "169").is_some(), "a merged one from Done");
        assert_eq!(found.request(Forge::Gitlab, '!', "214"), None, "the one on screen");
        assert_eq!(found.request(Forge::Gitlab, '!', "88"), None, "another project's number");
        assert_eq!(found.request(Forge::Gitlab, '!', "9999"), None, "one Mrow has never seen");
        assert_eq!(references(&s, Forge::Gitlab, Some(BASE), "note-1", "No reference here."), None);
        assert_eq!(references(&s, Forge::Gitlab, None, "note-1", "See !240"), None);
        assert_eq!(
            references(&s, Forge::Gitlab, Some("https://gitlab.example.com/fieldnotes/led"), "note-1", "See !240"),
            None,
            "a project whose name only starts the same"
        );
        prefs::update(|p| p.experimental_hover_cards = false);
        assert_eq!(references(&s, Forge::Gitlab, Some(BASE), "note-1", "See !240"), None, "off, nothing is looked up");
    }

    #[test]
    fn a_request_stands_by_its_next_step_when_its_mine_and_by_my_review_when_it_isnt() {
        let _serial = crate::test_support::serial();
        prefs::set_ephemeral(Some(prefs::Prefs::default()));
        let mut s = App::default();
        let (accounts, diffs, threads) = crate::fixtures::load();
        s.store.load_fixture(accounts, diffs, threads);
        let mine = s.store.mine().iter().find(|m| m.iid == "240").cloned().unwrap();
        let status = s.store.status_of(&mine);
        assert_eq!(standing(&s, &mine), Stands::Mine(status.standing, status.step));
        let asked = s.store.open().iter().find(|m| m.iid == "214").cloned().unwrap();
        assert_eq!(standing(&s, &asked), Stands::Review(ReviewState::Unreviewed));
        let merged = s.store.done().iter().find(|m| m.iid == "169").cloned().unwrap();
        assert_eq!(standing(&s, &merged), Stands::Merged);
    }
}
