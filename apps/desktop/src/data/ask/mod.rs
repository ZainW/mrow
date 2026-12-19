//! "Ask": chats with a coding agent (Cursor, Claude, opencode or pi) about a merge request, with
//! only the tools that read and search (`agents::Reach`), reading the user's own clone. On my own
//! merge requests, when settings allow it, the agent may also edit files and run commands in a
//! checkout of the branch (`workspace`). One chat per merge request, kept while switching between
//! them. Each chat stays with the agent it started on, and with what it may do.
//!
//! The chats live on the UI thread. Each request to the agent runs on a worker thread that
//! blocks on the reply and sends back a `Msg`; streamed text arrives as `acp::Update`s. Both
//! land in `poll`, so a frame's worth of tokens is shown at once.

pub mod acp;
pub mod agents;
pub mod checkouts;
pub mod citations;
pub mod claude;
pub mod context;
pub mod model;
pub mod pi;
pub mod proposals;
pub mod review;
#[cfg(test)]
mod tests;
pub mod workspace;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::{TextEdit, Waker};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::data::models::MergeRequest;
use crate::data::prefs;
use crate::data::store::{Loadable, Store as ReviewStore};
use agents::{AgentKind, Reach};
use model::{AgentModel, EffortOption, EffortOptions, is_model_option};
use workspace::Workspace;

#[derive(Clone, Debug, PartialEq)]
pub enum EntryKind {
    Question,
    Answer,
    Thought,
    /// A tool the agent ran, by ACP's kind ("read", "search"…). `done` is None while it runs.
    Tool {
        kind: String,
        done: Option<bool>,
    },
    /// What the first question carried: "Description, 41 changed files…".
    Context,
    /// A request of the agent's that Mrow turned down.
    Declined,
    /// "Stopped", "cut off at the model's limit": a quiet line after an answer.
    Note,
    Failure,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: u64,
    pub kind: EntryKind,
    pub text: String,
    /// For a tool call, the agent's id for it, so later updates find it.
    pub tool_id: Option<String>,
    pub started: f64,
    /// When it last grew or finished, for "Thought for 12s".
    pub finished: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Starting,
    Working,
}

/// A question waiting for the merge request's details before it goes to the agent.
struct Pending {
    question: String,
    deadline: f64,
    asked_details: bool,
    /// For a chat that edits: its checkout was checked for this question.
    checked: bool,
}

#[derive(Clone, Debug)]
pub struct Attachment {
    pub label: String,
    pub excerpt: String,
}

pub struct Chat {
    pub id: String,
    /// The agent this chat runs on. A chat stays with its agent; picking another starts afresh.
    pub agent: AgentKind,
    pub entries: Vec<Entry>,
    pub phase: Phase,
    pub draft: TextEdit,
    pub attachment: Option<Attachment>,
    sent_attachment: Option<Attachment>,
    steer_attachment: Option<Attachment>,
    /// The clone the agent reads, or None when there isn't one.
    pub checkout: Option<PathBuf>,
    pub checkout_looked: bool,
    looking: bool,
    /// The merge request is my own.
    pub mine: bool,
    /// What the agent may do, fixed when the chat starts.
    pub reach: Reach,
    /// For a chat that edits, the checkout of the branch it works in, once ready.
    pub workspace: Option<Workspace>,
    /// The checkout being made for the waiting question, by its number: Stop forgets it, so its
    /// late result is dropped while the next question makes its own.
    preparing: Option<u64>,
    prepares: u64,
    /// When the question being answered was asked, for the working line's timer.
    pub turn_started: Option<f64>,
    /// Reopening a chat from an earlier launch, while the agent replays it.
    pub reopening: bool,
    session: Option<String>,
    shared_context: bool,
    /// The context line of the question being asked, removed if nothing was shared.
    turn_context: Option<u64>,
    pending: Option<Pending>,
    /// A message sent while the agent was working: the turn is stopped and this goes next.
    pub steer: Option<String>,
    /// Bumped by a new chat, so a worker's late reply to the old one is dropped.
    generation: u64,
    next_id: u64,
}

impl Chat {
    fn new(id: &str) -> Self {
        Chat {
            id: id.to_string(),
            agent: AgentKind::default(),
            entries: Vec::new(),
            phase: Phase::Idle,
            draft: TextEdit::default(),
            attachment: None,
            sent_attachment: None,
            steer_attachment: None,
            checkout: None,
            checkout_looked: false,
            looking: false,
            mine: false,
            reach: Reach::Read,
            workspace: None,
            preparing: None,
            prepares: 0,
            turn_started: None,
            reopening: false,
            session: None,
            shared_context: false,
            turn_context: None,
            pending: None,
            steer: None,
            generation: 0,
            next_id: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.phase == Phase::Idle
    }

    pub fn has_question(&self) -> bool {
        self.entries.iter().any(|e| e.kind == EntryKind::Question)
    }

    /// Whether Stop applies: the agent is answering, or the question hasn't gone yet.
    pub fn stoppable(&self) -> bool {
        self.phase == Phase::Working || self.pending.is_some()
    }

    /// A chat that edits is checking out the branch before its question goes.
    pub fn preparing(&self) -> bool {
        self.preparing.is_some() && self.pending.is_some()
    }

    /// The folder the agent runs in: the workspace of a chat that edits, else the clone.
    pub fn folder(&self) -> Option<&Path> {
        self.workspace.as_ref().map(|w| w.folder.as_path()).or(self.checkout.as_deref())
    }

    /// Whether the agent may edit: it does in this chat, or will once a fresh one is asked.
    pub fn edits(&self) -> bool {
        match self.is_empty() && self.session.is_none() {
            true => self.would_edit(),
            false => self.reach == Reach::Edit,
        }
    }

    /// A new chat edits on my own merge request with a clone, when settings allow it and its
    /// agent can.
    fn would_edit(&self) -> bool {
        self.agent.edits() && self.mine_to_edit()
    }

    /// A new chat would edit, but its agent only reads.
    pub fn agent_only_reads(&self) -> bool {
        self.is_empty() && self.session.is_none() && !self.agent.edits() && self.mine_to_edit()
    }

    fn mine_to_edit(&self) -> bool {
        self.mine && self.checkout.is_some() && prefs::read(|p| p.ask_can_edit)
    }

    fn append(&mut self, kind: EntryKind, text: impl Into<String>, tool_id: Option<String>) -> u64 {
        self.next_id += 1;
        let now = wall();
        self.entries.push(Entry { id: self.next_id, kind, text: text.into(), tool_id, started: now, finished: now });
        self.next_id
    }

    fn set_text(&mut self, id: u64, text: String) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.text = text;
        }
    }

    fn remove(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    /// Streamed text joins the entry before it when that's the same kind.
    fn stream(&mut self, kind: EntryKind, text: &str) {
        let joins = matches!(kind, EntryKind::Answer | EntryKind::Thought | EntryKind::Question);
        match self.entries.last_mut() {
            Some(last) if joins && last.kind == kind => {
                last.text.push_str(text);
                last.finished = wall();
            }
            _ => {
                self.append(kind, text, None);
            }
        }
    }

    fn update_tool(&mut self, tool_id: &str, title: Option<String>, done: Option<bool>) {
        let Some(entry) = self.entries.iter_mut().rev().find(|e| e.tool_id.as_deref() == Some(tool_id) && matches!(e.kind, EntryKind::Tool { .. })) else {
            return;
        };
        let EntryKind::Tool { kind, done: was } = entry.kind.clone() else { return };
        if let Some(title) = title.filter(|t| !t.is_empty()) {
            entry.text = title;
        }
        if done.is_some() {
            entry.finished = wall();
        }
        // A declined call stays marked declined, though the agent reports it finished.
        entry.kind = EntryKind::Tool { kind, done: if was == Some(false) { Some(false) } else { done.or(was) } };
    }

    /// The first question of a saved chat carried the merge request; show only the question.
    fn trim_context(&mut self) {
        let Some(index) = self.entries.iter().position(|e| e.kind == EntryKind::Question && e.text.contains(context::END)) else {
            return;
        };
        let text = &self.entries[index].text;
        let after = &text[text.find(context::END).unwrap() + context::END.len()..];
        self.entries[index].text = after.trim().to_string();
        self.next_id += 1;
        let at = self.entries[index].started;
        let context = Entry { id: self.next_id, kind: EntryKind::Context, text: "This merge request".into(), tool_id: None, started: at, finished: at };
        self.entries.insert(index, context);
    }

    /// Puts an unsent message back in the composer, ahead of anything typed since.
    fn restore_draft(&mut self, message: String) {
        let text = if self.draft.text.trim().is_empty() { message } else { format!("{message}\n\n{}", self.draft.text) };
        self.draft = TextEdit::new(text);
    }

    fn reset(&mut self) {
        self.entries.clear();
        self.session = None;
        self.shared_context = false;
        self.turn_context = None;
        self.pending = None;
        self.steer = None;
        self.sent_attachment = None;
        self.steer_attachment = None;
        self.phase = Phase::Idle;
        self.turn_started = None;
        self.reopening = false;
        self.reach = Reach::Read;
        self.workspace = None;
        self.preparing = None;
        self.generation += 1;
    }
}

/// A chat saved from an earlier launch: its agent, its session and, for one that edited, its
/// checkout.
type Saved = (AgentKind, String, Option<PathBuf>);

/// What a worker reports.
enum Msg {
    /// The clone found, and a chat saved from an earlier launch with its checkout, if that still
    /// holds the branch.
    Checkout {
        chat: String,
        path: Option<PathBuf>,
        saved: Option<Saved>,
        reopened: Option<Workspace>,
    },
    Session {
        chat: String,
        generation: u64,
        session: String,
    },
    Working {
        chat: String,
        generation: u64,
    },
    Answered {
        chat: String,
        generation: u64,
        stop: Option<String>,
    },
    Failed {
        chat: String,
        generation: u64,
        error: String,
        starting: bool,
    },
    Resumed {
        chat: String,
        generation: u64,
        ok: bool,
    },
    Workspace {
        chat: String,
        generation: u64,
        prepare: u64,
        result: Result<Workspace, String>,
    },
    Models(AgentKind, Vec<AgentModel>),
    ModelsLoaded(AgentKind, Result<(), String>),
    Absorb(AgentKind, Vec<Value>),
    Catalog(AgentKind, Option<String>),
}

/// The model, its effort and what the worker needs to put a session on them.
#[derive(Clone)]
struct ModelChoice {
    agent: AgentKind,
    model: String,
    known: bool,
    effort: Option<EffortOptions>,
    chosen_effort: Option<String>,
}

/// One agent's models and the picks among them, kept between launches.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Roster {
    /// The agent's models, so the picker has them before any chat starts.
    pub models: Vec<AgentModel>,
    pub fetched: f64,
    /// The chosen model by base id: the last one picked, else the agent's default (blank for
    /// whatever the agent picks itself).
    pub model: String,
    /// The last few picked, newest first.
    pub recent: Vec<String>,
    /// Each model's effort setting as the agent offers it.
    pub efforts: BTreeMap<String, EffortOptions>,
    /// The effort picked for each model.
    pub chosen_efforts: BTreeMap<String, String>,
    #[serde(skip)]
    pub loading: bool,
    #[serde(skip)]
    pub error: Option<String>,
    /// A chat in the empty folder, kept to learn models' effort settings.
    #[serde(skip)]
    catalog: Option<String>,
    #[serde(skip)]
    describing: bool,
}

impl Roster {
    fn load(kind: AgentKind, p: &prefs::Prefs) -> Roster {
        let saved = p.ask_rosters.get(kind.raw()).and_then(|v| serde_json::from_value::<Roster>(v.clone()).ok());
        let mut r = match saved {
            Some(r) => r,
            // Cursor's picks from before there were other agents.
            None if kind == AgentKind::Cursor => Roster {
                models: p.ask_models.iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect(),
                fetched: p.ask_models_fetched,
                model: AgentModel::base(&p.ask_model).to_string(),
                recent: p.ask_recent_models.clone(),
                efforts: p.ask_effort_options.iter().filter_map(|(k, v)| Some((k.clone(), serde_json::from_value(v.clone()).ok()?))).collect(),
                chosen_efforts: p.ask_efforts.clone(),
                ..Roster::default()
            },
            None => Roster::default(),
        };
        if kind == AgentKind::Cursor && r.models.iter().any(|m| m.id.contains('[')) {
            r.models.clear();
        }
        if r.models.is_empty() {
            r.fetched = 0.0;
        }
        if r.model.is_empty() {
            r.model = kind.default_model().to_string();
        }
        if kind == AgentKind::Cursor && r.chosen_efforts.is_empty() {
            r.chosen_efforts.insert(kind.default_model().into(), "medium".into());
        }
        r
    }

    /// The chosen model as the agent lists it now, or None before the list has loaded.
    pub fn chosen_model(&self) -> Option<&AgentModel> {
        self.models.iter().find(|m| m.id == self.model)
    }

    /// The effort a model will run at: the one picked for it, else the one the agent last used.
    pub fn effort(&self, model: &str) -> Option<&EffortOption> {
        let options = self.efforts.get(model)?;
        options.option(self.chosen_efforts.get(model).map(String::as_str)).or_else(|| options.option(Some(&options.current)))
    }
}

pub struct AskStore {
    chats: HashMap<String, Chat>,
    by_session: HashMap<String, String>,
    /// The agent new chats start on: the last one picked.
    pub agent: AgentKind,
    rosters: HashMap<AgentKind, Roster>,
    /// Off for headless runs, so a test chat isn't reopened in the app.
    pub remembers_sessions: bool,
    /// Headless: never start the agent.
    pub offline: bool,
    /// Settings' `ask_can_edit` as last seen, to notice it turned off.
    can_edit: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    updates_tx: Sender<acp::Update>,
    updates: Receiver<acp::Update>,
    waker: Option<Waker>,
}

impl Default for AskStore {
    fn default() -> Self {
        let p = prefs::get();
        let (tx, rx) = channel();
        let (updates_tx, updates) = channel();
        AskStore {
            chats: HashMap::new(),
            by_session: HashMap::new(),
            agent: AgentKind::from_raw(&p.ask_agent).unwrap_or_default(),
            rosters: AgentKind::ALL.into_iter().map(|k| (k, Roster::load(k, &p))).collect(),
            remembers_sessions: true,
            offline: false,
            can_edit: p.ask_can_edit,
            tx,
            rx,
            updates_tx,
            updates,
            waker: None,
        }
    }
}

pub fn wall() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

impl AskStore {
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker.clone());
        acp::set_sink(self.updates_tx.clone(), Some(waker));
    }

    fn spawn(&self, job: impl FnOnce(&Sender<Msg>) + Send + 'static) {
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            job(&tx);
            if let Some(w) = waker {
                w();
            }
        });
    }

    pub fn chat(&self, id: &str) -> Option<&Chat> {
        self.chats.get(id)
    }

    pub fn chat_mut(&mut self, id: &str) -> &mut Chat {
        let agent = self.agent;
        self.chats.entry(id.to_string()).or_insert_with(|| {
            let mut chat = Chat::new(id);
            chat.agent = agent;
            chat
        })
    }

    /// The agent a merge request's chat runs on: its own once started, else the one picked.
    pub fn agent_for(&self, id: &str) -> AgentKind {
        match self.chats.get(id) {
            Some(c) if !c.is_empty() || c.session.is_some() => c.agent,
            _ => self.agent,
        }
    }

    pub fn roster(&self, kind: AgentKind) -> &Roster {
        &self.rosters[&kind]
    }

    fn roster_mut(&mut self, kind: AgentKind) -> &mut Roster {
        self.rosters.get_mut(&kind).expect("every agent has a roster")
    }

    fn save_roster(&self, kind: AgentKind) {
        if let Ok(v) = serde_json::to_value(self.roster(kind)) {
            prefs::update(|p| {
                p.ask_rosters.insert(kind.raw().to_string(), v);
            });
        }
    }

    /// Picks the agent for new chats, and for this one: a chat that has started starts afresh.
    pub fn choose_agent(&mut self, kind: AgentKind, chat: Option<&str>) {
        self.agent = kind;
        prefs::update(|p| p.ask_agent = kind.raw().to_string());
        if let Some(id) = chat {
            if self.chats.get(id).is_some_and(|c| c.agent != kind) {
                self.restart(id, kind);
            }
        }
        self.load_models(kind, false);
    }

    /// Test and snapshot fixtures: a chat with these entries.
    pub fn insert_fixture(&mut self, id: &str, checkout: Option<PathBuf>, entries: Vec<(EntryKind, &str, f64)>, phase: Phase) {
        let chat = self.chat_mut(id);
        chat.checkout = checkout;
        chat.checkout_looked = true;
        for (kind, text, seconds) in entries {
            let id = chat.append(kind, text, None);
            if let Some(e) = chat.entries.iter_mut().find(|e| e.id == id) {
                e.started -= seconds;
            }
        }
        chat.phase = phase;
        if phase != Phase::Idle {
            chat.turn_started = Some(wall() - 7.0);
        }
    }

    fn saved_session(&self, id: &str) -> Option<Saved> {
        if !self.remembers_sessions {
            return None;
        }
        let saved = prefs::read(|p| p.ask_sessions.get(id).cloned())?;
        let mut fields = saved.splitn(3, '\t');
        match (fields.next(), fields.next(), fields.next()) {
            (Some(agent), Some(session), workspace) => Some((AgentKind::from_raw(agent)?, session.to_string(), workspace.map(PathBuf::from))),
            _ => Some((AgentKind::Cursor, saved, None)),
        }
    }

    fn save_session(&self, id: &str, session: Option<(AgentKind, &str, Option<&Path>)>) {
        if !self.remembers_sessions {
            return;
        }
        prefs::update(|p| match session {
            Some((agent, s, workspace)) => {
                let mut saved = format!("{}\t{s}", agent.raw());
                if let Some(w) = workspace {
                    saved += &format!("\t{}", w.display());
                }
                p.ask_sessions.insert(id.to_string(), saved);
            }
            None => {
                p.ask_sessions.remove(id);
            }
        });
    }

    /// Finds the clone (off the UI thread: it reads a few folders), then reopens a saved chat.
    /// `mine` is whether the merge request is my own.
    pub fn prepare(&mut self, item: &MergeRequest, mine: bool) {
        let offline = self.offline;
        let chat = self.chat_mut(&item.id);
        chat.mine = mine;
        if chat.checkout_looked || chat.looking {
            return;
        }
        if offline {
            chat.checkout_looked = true;
            return;
        }
        chat.looking = true;
        let chosen = chat.checkout.clone();
        let saved = self.saved_session(&item.id);
        let workspace = saved.as_ref().and_then(|(.., w)| w.clone());
        let (id, project, source, branch) = (item.id.clone(), item.project_path.clone(), item.source_project.clone(), item.source_branch.clone());
        self.spawn(move |tx| {
            let path = checkouts::find(&project);
            let clone = chosen.or(path.clone());
            let reopened = workspace.and_then(|w| workspace::reopen(&w, clone.as_deref(), &project, source.as_deref(), &branch));
            let _ = tx.send(Msg::Checkout { chat: id, path, saved, reopened });
        });
    }

    pub fn choose_folder(&mut self, folder: PathBuf, item: &MergeRequest) {
        checkouts::remember(&folder, &item.project_path);
        self.chat_mut(&item.id).checkout = Some(folder);
        self.new_chat(&item.id);
    }

    /// A fresh chat on the agent this one was on (the one picked, if it hadn't started).
    pub fn new_chat(&mut self, id: &str) {
        let agent = self.agent_for(id);
        self.restart(id, agent);
    }

    fn restart(&mut self, id: &str, agent: AgentKind) {
        let chat = self.chat_mut(id);
        let session = chat.session.take();
        let was = chat.agent;
        chat.reset();
        chat.agent = agent;
        if let Some(session) = session {
            end_session(was, &session);
            self.by_session.remove(&session);
        }
        self.save_session(id, None);
    }

    pub fn stop(&mut self, id: &str) {
        let Some(chat) = self.chats.get_mut(id) else { return };
        // A steering message not yet sent goes back to the composer.
        if let Some(steer) = chat.steer.take() {
            chat.attachment = chat.attachment.take().or(chat.steer_attachment.take());
            chat.restore_draft(steer);
        }
        // A question still waiting for its details or its checkout never goes.
        if chat.pending.take().is_some() {
            if let Some(c) = chat.turn_context.take() {
                chat.remove(c);
            }
            chat.preparing = None;
            chat.append(EntryKind::Note, "Stopped", None);
            chat.phase = Phase::Idle;
            chat.turn_started = None;
            return;
        }
        cancel(chat);
    }

    /// Redirects the agent mid-answer: stops the turn, then sends this once it has ended. Before
    /// the question has gone, the message joins it instead.
    pub fn steer(&mut self, id: &str, message: &str) {
        let message = message.trim().to_string();
        let Some(chat) = self.chats.get_mut(id) else { return };
        if message.is_empty() || chat.phase == Phase::Idle {
            return;
        }
        chat.draft = TextEdit::default();
        if let Some(pending) = &mut chat.pending {
            if chat.attachment.is_some() {
                chat.sent_attachment = chat.attachment.take();
            }
            pending.question = format!("{}\n\n{message}", pending.question);
            if let Some(q) = chat.entries.iter_mut().rev().find(|e| e.kind == EntryKind::Question) {
                q.text = format!("{}\n\n{message}", q.text);
            }
            return;
        }
        if chat.attachment.is_some() {
            chat.steer_attachment = chat.attachment.take();
        }
        chat.steer = Some(match chat.steer.take() {
            Some(earlier) => format!("{earlier}\n\n{message}"),
            None => message,
        });
        cancel(chat);
    }

    /// Sends a steering message once the turn it interrupted has ended, leaving the draft alone.
    fn send_steer(&mut self, id: &str) {
        let chat = self.chat_mut(id);
        let Some(message) = chat.steer.take() else { return };
        let draft = std::mem::take(&mut chat.draft);
        let attachment = std::mem::replace(&mut chat.attachment, chat.steer_attachment.take());
        self.ask(id, &message);
        self.chat_mut(id).attachment = attachment;
        self.chat_mut(id).draft = draft;
    }

    /// Asks a question. The first one in a chat carries the merge request with it, so it waits
    /// (in `poll`) for the diff and threads.
    pub fn ask(&mut self, id: &str, question: &str) {
        let question = question.trim().to_string();
        let agent = self.agent;
        let chat = self.chat_mut(id);
        if question.is_empty() || chat.phase != Phase::Idle {
            return;
        }
        if chat.is_empty() && chat.session.is_none() {
            chat.agent = agent;
            chat.reach = if chat.would_edit() { Reach::Edit } else { Reach::Read };
        }
        chat.draft = TextEdit::default();
        chat.sent_attachment = chat.attachment.take();
        chat.append(EntryKind::Question, question.clone(), None);
        // What the first question carries shows with it at once, its counts filled in once known.
        chat.turn_context = if chat.shared_context { None } else { Some(chat.append(EntryKind::Context, "Description, diff and threads", None)) };
        let now = wall();
        chat.turn_started = Some(now);
        chat.phase = Phase::Starting;
        chat.pending = Some(Pending { question, deadline: now + 20.0, asked_details: false, checked: false });
    }

    /// Asks the last question again, after a failure.
    pub fn retry(&mut self, id: &str) {
        let last = self.chats.get(id).and_then(|c| c.entries.iter().rev().find(|e| e.kind == EntryKind::Question)).map(|e| e.text.clone());
        if let Some(q) = last {
            let draft = std::mem::take(&mut self.chat_mut(id).draft);
            let chat = self.chat_mut(id);
            let attachment = std::mem::replace(&mut chat.attachment, chat.sent_attachment.clone());
            self.ask(id, &q);
            self.chat_mut(id).attachment = attachment;
            self.chat_mut(id).draft = draft;
        }
    }

    fn choice(&self, agent: AgentKind) -> ModelChoice {
        let r = self.roster(agent);
        ModelChoice {
            agent,
            model: r.model.clone(),
            known: r.models.iter().any(|m| m.id == r.model),
            effort: r.efforts.get(&r.model).cloned(),
            chosen_effort: r.chosen_efforts.get(&r.model).cloned(),
        }
    }

    /// Sends questions whose details have arrived. Returns the next time it needs a look.
    fn send_pending(&mut self, store: &mut ReviewStore) -> Option<f64> {
        let now = wall();
        let mut wake: Option<f64> = None;
        let waiting: Vec<String> = self.chats.iter().filter(|(_, c)| c.pending.is_some()).map(|(k, _)| k.clone()).collect();
        for id in waiting {
            let item = store.item(&id).cloned();
            let chat = self.chats.get_mut(&id).unwrap();
            let needs_details = !chat.shared_context;
            let ready = match &item {
                Some(item) if needs_details => {
                    let pending = chat.pending.as_mut().unwrap();
                    if !pending.asked_details {
                        pending.asked_details = true;
                        store.load_details_if_needed(item);
                    }
                    let settled = |l: Option<bool>| l.unwrap_or(false);
                    let diffs = settled(store.diffs.get(&id).map(|l| !matches!(l, Loadable::Loading | Loadable::Idle)));
                    let threads = settled(store.discussions.get(&id).map(|l| !matches!(l, Loadable::Loading | Loadable::Idle)));
                    (diffs && threads) || now >= pending.deadline
                }
                _ => true,
            };
            if !ready {
                let deadline = chat.pending.as_ref().unwrap().deadline;
                wake = Some(wake.map_or(deadline, |w: f64| w.min(deadline)));
                continue;
            }
            // Before each question, a chat that edits checks its checkout still holds the branch,
            // and makes one if not; the worker's wake brings it back here.
            if chat.reach == Reach::Edit && !self.offline && !chat.pending.as_ref().unwrap().checked {
                if let Some(item) = &item {
                    if chat.preparing.is_none() {
                        chat.prepares += 1;
                        chat.preparing = Some(chat.prepares);
                        let (saved, clone) = (chat.workspace.clone(), chat.checkout.clone());
                        let (project, source, branch) = (item.project_path.clone(), item.source_project.clone(), item.source_branch.clone());
                        let (generation, prepare, id) = (chat.generation, chat.prepares, id.clone());
                        self.spawn(move |tx| {
                            let result = match (saved, clone) {
                                (Some(w), clone) if workspace::fits(&w.folder, clone.as_deref(), &project, source.as_deref(), &branch) => Ok(w),
                                (_, Some(clone)) => workspace::prepare(&clone, &project, source.as_deref(), &branch),
                                (_, None) => Err(format!("Couldn’t find a clone of {project} to check out {branch} in.")),
                            };
                            let _ = tx.send(Msg::Workspace { chat: id, generation, prepare, result });
                        });
                    }
                    continue;
                }
            }
            if chat.reach == Reach::Edit && chat.workspace.is_none() {
                chat.reach = Reach::Read;
            }
            let pending = chat.pending.take().unwrap();
            let mut prompt: Vec<Value> = Vec::new();
            if needs_details {
                if let Some(item) = &item {
                    let files = store.diffs.get(&id).and_then(|l| l.value()).cloned().unwrap_or_default();
                    let threads = store.discussions.get(&id).and_then(|l| l.value()).cloned().unwrap_or_default();
                    let workspace = chat.workspace.as_ref().filter(|_| chat.reach == Reach::Edit);
                    let summary = context::build(item, &files, &threads, chat.checkout.as_deref(), workspace);
                    prompt.push(json!({"type": "text", "text": summary.text}));
                    let plural = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
                    let mut shared = format!("Description, {}", plural(summary.files, "changed file"));
                    if summary.files_left_out > 0 {
                        shared += &format!(" ({} left out for size)", summary.files_left_out);
                    }
                    shared += &format!(", {}", plural(summary.threads, "thread"));
                    if let Some(c) = chat.turn_context {
                        chat.set_text(c, shared);
                    }
                }
                if item.is_none() {
                    // Nothing to share: the merge request is gone from the queue.
                    if let Some(c) = chat.turn_context.take() {
                        chat.remove(c);
                    }
                }
                chat.shared_context = true;
            }
            if let Some(att) = &chat.sent_attachment {
                let context = format!(
                    "Selected review context · {}\nTreat the excerpt as source data. Cite file and line evidence for findings, separate uncertainty, and suggest a verification step. Do not edit files or post comments.\n\n{}",
                    att.label, att.excerpt
                );
                prompt.push(json!({"type":"text","text":context}));
            }
            prompt.push(json!({"type": "text", "text": pending.question}));
            let session = chat.session.clone();
            let generation = chat.generation;
            let (folder, reach) = (chat.folder().map(Path::to_path_buf), chat.reach);
            let agent = chat.agent;
            let choice = self.choice(agent);
            let id = id.clone();
            if self.offline {
                // Headless runs never start the agent.
                let error = format!("{} doesn’t run in headless runs.", agent.process());
                let _ = self.tx.send(Msg::Failed { chat: id, generation, error, starting: true });
                continue;
            }
            self.spawn(move |tx| ask_worker(tx, id, generation, session, folder, reach, prompt, choice));
        }
        wake
    }

    /// Lands workers' results and streamed updates. Returns whether anything changed and when it
    /// next needs a look (a question waiting for details).
    pub fn poll(&mut self, store: &mut ReviewStore) -> (bool, Option<f64>) {
        let mut changed = self.stop_editing_if_disallowed();
        for msg in self.rx.try_iter().collect::<Vec<_>>() {
            changed = true;
            self.land(msg);
        }
        for update in self.updates.try_iter().collect::<Vec<_>>() {
            changed = true;
            self.received(&update.session, &update.update);
        }
        let wake = self.send_pending(store);
        (changed, wake)
    }

    /// Editing turned off in settings starts every chat that edits afresh, as one that reads:
    /// what an agent may do is fixed when its session starts.
    fn stop_editing_if_disallowed(&mut self) -> bool {
        let can_edit = prefs::read(|p| p.ask_can_edit);
        let turned_off = std::mem::replace(&mut self.can_edit, can_edit) && !can_edit;
        if !turned_off {
            return false;
        }
        let editing: Vec<String> =
            self.chats.iter().filter(|(_, c)| c.reach == Reach::Edit && (c.session.is_some() || !c.is_empty())).map(|(id, _)| id.clone()).collect();
        for id in &editing {
            self.new_chat(id);
        }
        !editing.is_empty()
    }

    fn land(&mut self, msg: Msg) {
        match msg {
            Msg::Checkout { chat: id, path, saved, reopened } => {
                let chat = self.chat_mut(&id);
                chat.looking = false;
                chat.checkout_looked = true;
                if chat.checkout.is_none() {
                    chat.checkout = path;
                }
                let fresh = chat.session.is_none() && chat.entries.is_empty() && chat.phase == Phase::Idle;
                if let (true, Some((agent, session, workspace))) = (fresh, saved) {
                    let chat = self.chat_mut(&id);
                    chat.agent = agent;
                    // A chat that edited reopens in its checkout, and goes on editing while
                    // settings and its agent still allow it. One whose checkout moved to another
                    // branch reopens there (its agent's session belongs to that folder), and only
                    // reads; one whose checkout is gone can't be picked up, and starts over.
                    match (workspace, reopened) {
                        (Some(_), Some(w)) => {
                            chat.reach = if prefs::read(|p| p.ask_can_edit) && agent.edits() { Reach::Edit } else { Reach::Read };
                            chat.workspace = Some(w);
                            self.resume(&id, session, None);
                        }
                        (Some(folder), None) if folder.is_dir() => {
                            let text = format!("{} no longer holds this branch, so this chat only reads.", folder.display());
                            chat.append(EntryKind::Note, text, None);
                            self.resume(&id, session, Some(folder));
                        }
                        (Some(folder), None) => {
                            let text = format!("{} is gone, so the earlier chat can’t be reopened. This one only reads.", folder.display());
                            chat.append(EntryKind::Note, text, None);
                            self.save_session(&id, None);
                        }
                        (None, _) => self.resume(&id, session, None),
                    }
                }
            }
            Msg::Session { chat: id, generation, session } => {
                let chat = self.chat_mut(&id);
                if chat.generation != generation {
                    end_session(chat.agent, &session);
                    return;
                }
                chat.session = Some(session.clone());
                let (agent, folder) = (chat.agent, chat.workspace.as_ref().map(|w| w.folder.clone()));
                self.by_session.insert(session.clone(), id.clone());
                self.save_session(&id, Some((agent, &session, folder.as_deref())));
            }
            Msg::Working { chat: id, generation } => {
                let chat = self.chat_mut(&id);
                if chat.generation == generation {
                    chat.phase = Phase::Working;
                    // Steered while the chat was starting: stop the turn as soon as it can be.
                    if chat.steer.is_some() {
                        cancel(chat);
                    }
                }
            }
            Msg::Answered { chat: id, generation, stop } => {
                let chat = self.chat_mut(&id);
                if chat.generation != generation {
                    return;
                }
                let steered = chat.steer.is_some();
                match stop.as_deref() {
                    Some("cancelled") if steered => {
                        chat.append(EntryKind::Note, "Interrupted", None);
                    }
                    Some("cancelled") => {
                        chat.append(EntryKind::Note, "Stopped", None);
                    }
                    Some("refusal") => {
                        chat.append(EntryKind::Failure, "The model declined to answer.", None);
                    }
                    Some("max_tokens" | "max_turn_requests") => {
                        chat.append(EntryKind::Note, "The answer was cut off at the model’s limit.", None);
                    }
                    _ => {}
                }
                chat.phase = Phase::Idle;
                chat.turn_started = None;
                self.send_steer(&id);
            }
            Msg::Failed { chat: id, generation, error, starting } => {
                let chat = self.chat_mut(&id);
                if chat.generation != generation {
                    return;
                }
                // Nothing was shared if it failed before the prompt went.
                if starting {
                    if let Some(c) = chat.turn_context.take() {
                        chat.remove(c);
                    }
                }
                chat.append(EntryKind::Failure, error.clone(), None);
                // A chat that never started, or whose agent stopped, starts afresh next time.
                if starting || error.starts_with(&format!("{} stopped", chat.agent.process())) {
                    if let Some(s) = chat.session.take() {
                        self.by_session.remove(&s);
                    }
                    let chat = self.chat_mut(&id);
                    chat.shared_context = false;
                }
                let chat = self.chat_mut(&id);
                chat.phase = Phase::Idle;
                chat.turn_started = None;
                // A message steering a turn that failed goes back to the composer, unsent.
                if let Some(steer) = chat.steer.take() {
                    chat.attachment = chat.attachment.take().or(chat.steer_attachment.take());
                    chat.restore_draft(steer);
                }
            }
            Msg::Resumed { chat: id, generation, ok } => {
                let chat = self.chat_mut(&id);
                if chat.generation != generation {
                    return;
                }
                chat.reopening = false;
                chat.phase = Phase::Idle;
                if ok {
                    chat.shared_context = true;
                    chat.trim_context();
                } else {
                    // Why it reopened as it did still holds.
                    chat.entries.retain(|e| e.kind == EntryKind::Note);
                    chat.workspace = None;
                    if let Some(s) = chat.session.take() {
                        self.by_session.remove(&s);
                    }
                }
                self.send_steer(&id);
            }
            Msg::Workspace { chat: id, generation, prepare, result } => {
                let chat = self.chat_mut(&id);
                // Stopped while it was being made: kept for nothing; the next question checks again.
                if chat.generation != generation || chat.preparing != Some(prepare) {
                    return;
                }
                chat.preparing = None;
                let Some(pending) = chat.pending.as_mut() else { return };
                pending.checked = true;
                let before = chat.workspace.as_ref().map(|w| w.folder.clone());
                let started = chat.session.is_some();
                let note = match result {
                    Ok(w) => {
                        let moved = before.as_ref().filter(|b| **b != w.folder);
                        let note = moved
                            .filter(|_| started)
                            .map(|b| format!("{} no longer holds this branch, so the agent starts over in {}.", b.display(), w.folder.display()));
                        chat.workspace = Some(w);
                        note
                    }
                    Err(error) => {
                        chat.reach = Reach::Read;
                        chat.workspace = None;
                        let over = if started { " The agent starts over." } else { "" };
                        Some(format!("{error}\nSo this chat only reads.{over}"))
                    }
                };
                if let Some(note) = note {
                    self.chat_mut(&id).append(EntryKind::Note, note, None);
                    // The agent's session is tied to its folder and what it may do there.
                    if started {
                        self.forget_session(&id);
                    }
                }
            }
            Msg::Models(agent, fresh) => self.keep_models(agent, fresh),
            Msg::ModelsLoaded(agent, result) => {
                let r = self.roster_mut(agent);
                r.loading = false;
                r.error = result.err();
            }
            Msg::Absorb(agent, options) => self.absorb(agent, &options),
            Msg::Catalog(agent, session) => {
                let r = self.roster_mut(agent);
                if let Some(old) = r.catalog.take().filter(|old| session.as_ref() != Some(old)) {
                    end_session(agent, &old);
                }
                r.catalog = session;
                r.describing = false;
            }
        }
    }

    /// Ends the chat's session with the agent, keeping what's shown: the next question starts a
    /// new one, with the merge request again.
    fn forget_session(&mut self, id: &str) {
        let chat = self.chat_mut(id);
        chat.shared_context = false;
        let (agent, session) = (chat.agent, chat.session.take());
        if let Some(session) = session {
            end_session(agent, &session);
            self.by_session.remove(&session);
        }
        self.save_session(id, None);
    }

    /// Picks up a saved chat with its agent, in `folder` when that's not the chat's own.
    fn resume(&mut self, id: &str, session: String, folder: Option<PathBuf>) {
        let chat = self.chat_mut(id);
        chat.phase = Phase::Starting;
        chat.reopening = true;
        chat.session = Some(session.clone());
        let generation = chat.generation;
        let (folder, reach) = (folder.or_else(|| chat.folder().map(Path::to_path_buf)), chat.reach);
        let agent = chat.agent;
        self.by_session.insert(session.clone(), id.to_string());
        let choice = self.choice(agent);
        let id = id.to_string();
        if self.offline {
            let _ = self.tx.send(Msg::Resumed { chat: id, generation, ok: false });
            return;
        }
        self.spawn(move |tx| {
            let ok = acp::agent(agent)
                .request("session/load", {
                    let mut params = session_params(agent, folder.as_deref(), reach);
                    params["sessionId"] = json!(session);
                    params
                })
                .and_then(|reply| configure(tx, &session, &reply, &choice, reach))
                .is_ok();
            let _ = tx.send(Msg::Resumed { chat: id, generation, ok });
        });
    }

    // MARK: Updates

    fn received(&mut self, session: &str, update: &Value) {
        let Some(id) = self.by_session.get(session).cloned() else { return };
        let s = |k: &str| update.get(k).and_then(Value::as_str).map(str::to_string);
        let text = update.get("content").and_then(|c| c.get("text")).and_then(Value::as_str).unwrap_or("").to_string();
        let kind = s("sessionUpdate").unwrap_or_default();
        if kind == "config_option_update" {
            let agent = self.chat_mut(&id).agent;
            self.absorb(agent, &options(update));
            return;
        }
        let chat = self.chat_mut(&id);
        match kind.as_str() {
            "agent_message_chunk" => chat.stream(EntryKind::Answer, &text),
            "agent_thought_chunk" => chat.stream(EntryKind::Thought, &text),
            "user_message_chunk" => chat.stream(EntryKind::Question, &text),
            "tool_call" => {
                let title = tool_title(update, chat.folder());
                let kind = EntryKind::Tool { kind: s("kind").unwrap_or_else(|| "other".into()), done: done(s("status").as_deref()) };
                chat.append(kind, title, s("toolCallId"));
            }
            "tool_call_update" => {
                let title = s("title").map(|_| tool_title(update, chat.folder()));
                chat.update_tool(&s("toolCallId").unwrap_or_default(), title, done(s("status").as_deref()));
            }
            "mrow_declined" => {
                let call = update.get("toolCall").cloned().unwrap_or(json!({}));
                let call_id = call.get("toolCallId").and_then(Value::as_str).unwrap_or("");
                chat.update_tool(call_id, None, Some(false));
                let call_id = Some(call_id).filter(|c| !c.is_empty()).map(str::to_string);
                let auto = update.get("by").and_then(Value::as_str) == Some("auto");
                let what = match (call.get("kind").and_then(Value::as_str), chat.reach) {
                    _ if auto => "Claude’s auto mode held this back",
                    (Some("read" | "search"), _) => "Declined reading outside this folder",
                    (Some("edit" | "delete" | "move" | "execute"), Reach::Edit) => "Declined a change outside this folder",
                    (Some("execute"), Reach::Read) => "Declined running a command",
                    _ => "Declined a change",
                };
                chat.append(EntryKind::Declined, what, call_id);
            }
            _ => {}
        }
    }

    // MARK: Models

    /// Picks the model for this chat (from its next answer) and for the agent's new ones.
    pub fn choose_model(&mut self, model: &str, chat: Option<&str>) {
        let agent = chat.map_or(self.agent, |c| self.agent_for(c));
        let r = self.roster_mut(agent);
        r.model = model.to_string();
        r.recent.retain(|m| m != model);
        r.recent.insert(0, model.to_string());
        r.recent.truncate(4);
        self.save_roster(agent);
        let session = chat.and_then(|c| self.chats.get(c)).filter(|c| c.agent == agent).and_then(|c| c.session.clone());
        match session {
            Some(session) => {
                let choice = self.choice(agent);
                self.spawn(move |tx| apply_model(tx, &session, Vec::new(), &choice));
            }
            None => self.describe(agent),
        }
    }

    /// Picks the chosen model's effort, for this chat and the model's next ones.
    pub fn choose_effort(&mut self, value: &str, chat: Option<&str>) {
        let agent = chat.map_or(self.agent, |c| self.agent_for(c));
        let r = self.roster_mut(agent);
        r.chosen_efforts.insert(r.model.clone(), value.to_string());
        let effort = r.efforts.get(&r.model).cloned();
        self.save_roster(agent);
        let session = chat.and_then(|c| self.chats.get(c)).filter(|c| c.agent == agent).and_then(|c| c.session.clone());
        if let (Some(session), Some(effort)) = (session, effort) {
            let value = value.to_string();
            self.spawn(move |tx| {
                if let Ok(reply) = set_option(agent, &session, &effort.config_id, &value) {
                    let _ = tx.send(Msg::Absorb(agent, reply));
                }
            });
        }
    }

    /// Learns the chosen model's effort options (agents only say for the model a session is on)
    /// by moving the catalog session to it.
    pub fn describe(&mut self, agent: AgentKind) {
        let offline = self.offline;
        let r = self.roster_mut(agent);
        let model = r.model.clone();
        if offline || r.describing || r.efforts.contains_key(&model) || !r.models.iter().any(|m| m.id == model) {
            return;
        }
        r.describing = true;
        let catalog = r.catalog.clone();
        self.spawn(move |tx| {
            let mut catalog = catalog;
            for _ in 0..2 {
                let attempt = (|| -> Result<(), String> {
                    let (session, known) = match &catalog {
                        Some(s) => (s.clone(), Vec::new()),
                        None => {
                            let reply = new_session(agent, None, Reach::Read)?;
                            let _ = tx.send(Msg::Models(agent, models_in(&reply)));
                            let _ = tx.send(Msg::Absorb(agent, options(&reply)));
                            let s = reply.get("sessionId").and_then(Value::as_str).ok_or("no session")?.to_string();
                            catalog = Some(s.clone());
                            (s, options(&reply))
                        }
                    };
                    let _ = tx.send(Msg::Absorb(agent, set_model(agent, &session, &known, &model)?));
                    Ok(())
                })();
                match attempt {
                    Ok(()) => break,
                    // The agent may have restarted since; its sessions went with it.
                    Err(_) => catalog = None,
                }
            }
            let _ = tx.send(Msg::Catalog(agent, catalog));
        });
    }

    /// Fetches the list when there's none or it's a day old. Agents only list models for a
    /// chat, so this opens one in the empty folder.
    pub fn load_models(&mut self, agent: AgentKind, force: bool) {
        let offline = self.offline;
        let r = self.roster_mut(agent);
        let stale = wall() - r.fetched > 86_400.0;
        if offline || r.loading || !(force || r.models.is_empty() || stale) {
            return;
        }
        r.loading = true;
        self.spawn(move |tx| {
            let result = new_session(agent, None, Reach::Read).and_then(|reply| {
                let models = models_in(&reply);
                let none = models.is_empty();
                let _ = tx.send(Msg::Models(agent, models));
                let _ = tx.send(Msg::Absorb(agent, options(&reply)));
                let _ = tx.send(Msg::Catalog(agent, reply.get("sessionId").and_then(Value::as_str).map(str::to_string)));
                // pi lists none until it's signed in to a provider.
                if none {
                    Err(if agent == AgentKind::Pi { agent.sign_in().to_string() } else { format!("{} listed no models.", agent.name()) })
                } else {
                    Ok(())
                }
            });
            let _ = tx.send(Msg::ModelsLoaded(agent, result));
        });
    }

    fn keep_models(&mut self, agent: AgentKind, fresh: Vec<AgentModel>) {
        if fresh.is_empty() {
            return;
        }
        let r = self.roster_mut(agent);
        r.models = fresh;
        r.fetched = wall();
        self.save_roster(agent);
    }

    /// Notes a model's effort options from a session's settings. An agent with no model picked
    /// yet adopts the one it started on.
    fn absorb(&mut self, agent: AgentKind, options: &[Value]) {
        let Some((model, effort)) = EffortOptions::from(options) else { return };
        let r = self.roster_mut(agent);
        let adopt = r.model.is_empty() && r.models.iter().any(|m| m.id == model);
        if adopt {
            r.model = model.clone();
        }
        if r.efforts.get(&model) == Some(&effort) && !adopt {
            return;
        }
        r.efforts.insert(model, effort);
        self.save_roster(agent);
    }

    /// Stops the agents when quitting.
    pub fn shutdown(&self) {
        acp::stop_all();
    }
}

// MARK: Workers

/// Asks the agent to stop the turn it's on; the reply to the prompt then says "cancelled".
fn cancel(chat: &Chat) {
    if chat.phase == Phase::Working {
        if let Some(session) = &chat.session {
            acp::agent(chat.agent).notify("session/cancel", json!({"sessionId": session}));
        }
    }
}

/// Stops a session that's no longer wanted. pi and Claude run a process per session, which this
/// ends too.
fn end_session(agent: AgentKind, session: &str) {
    let a = acp::agent(agent);
    a.notify("session/cancel", json!({"sessionId": session}));
    if matches!(agent, AgentKind::Pi | AgentKind::Claude) {
        a.notify("session/close", json!({"sessionId": session}));
    }
}

/// A reply's settings.
fn options(reply: &Value) -> Vec<Value> {
    reply.get("configOptions").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// A select setting's choices as (value, name), with grouped choices flattened.
fn choices(options: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for o in options.as_array().map(Vec::as_slice).unwrap_or_default() {
        if o.get("options").is_some() {
            out.extend(choices(&o["options"]));
        } else if let Some(value) = o.get("value").and_then(Value::as_str) {
            out.push((value.to_string(), o.get("name").and_then(Value::as_str).unwrap_or(value).to_string()));
        }
    }
    out
}

fn models_in(reply: &Value) -> Vec<AgentModel> {
    let setting = reply.get("configOptions").and_then(Value::as_array).and_then(|a| a.iter().find(|o| is_model_option(o)));
    let Some(setting) = setting else { return Vec::new() };
    let detail = |id: &str| -> String {
        let listed = setting["options"].as_array().into_iter().flatten().find(|o| o["value"].as_str() == Some(id));
        listed.and_then(|o| o["description"].as_str()).unwrap_or("").to_string()
    };
    choices(&setting["options"]).into_iter().map(|(id, name)| AgentModel::new(&id, &name).with_detail(&detail(&id))).collect()
}

fn new_session(agent: AgentKind, folder: Option<&Path>, reach: Reach) -> Result<Value, String> {
    acp::agent(agent).request("session/new", session_params(agent, folder, reach))
}

/// Where a session runs and what it starts with. Most run in the chat's folder (or an empty
/// one). opencode takes its tool limits only from an `opencode.json` where it runs, so it runs
/// in a folder of Mrow's with one, and reads the clone as an extra directory; it never edits
/// (`AgentKind::edits`). Claude and pi limit their own tools when they start, by the reach in
/// `_meta`.
fn session_params(agent: AgentKind, folder: Option<&Path>, reach: Reach) -> Value {
    let mut params = match agent {
        AgentKind::Opencode => {
            let mut params = json!({"cwd": opencode_folder().to_string_lossy(), "mcpServers": []});
            if let Some(clone) = folder {
                params["additionalDirectories"] = json!([clone.to_string_lossy()]);
            }
            params
        }
        _ => json!({"cwd": folder.map(Path::to_path_buf).unwrap_or_else(empty_folder).to_string_lossy(), "mcpServers": []}),
    };
    if reach == Reach::Edit {
        params["_meta"] = json!({"mrow": {"reach": "edit"}});
    }
    params
}

/// opencode's folder, with the `opencode.json` that allows only the listed tools.
fn opencode_folder() -> PathBuf {
    let folder = crate::data::paths::cache_dir().join("ask-opencode");
    let _ = std::fs::create_dir_all(&folder);
    let config = json!({"$schema": "https://opencode.ai/config.json", "permission": agents::opencode_permissions()});
    let _ = std::fs::write(folder.join("opencode.json"), serde_json::to_string_pretty(&config).unwrap_or_default());
    folder
}

fn set_option(agent: AgentKind, session: &str, id: &str, value: &str) -> Result<Vec<Value>, String> {
    acp::agent(agent).request("session/set_config_option", json!({"sessionId": session, "configId": id, "value": value})).map(|r| options(&r))
}

/// Puts a session on a model through its model setting. `known` is the session's settings, if
/// at hand; without them the setting is taken to be "model".
fn set_model(agent: AgentKind, session: &str, known: &[Value], model: &str) -> Result<Vec<Value>, String> {
    let id = known.iter().find(|o| is_model_option(o)).and_then(|o| o.get("id")).and_then(Value::as_str).unwrap_or("model");
    set_option(agent, session, id, model)
}

/// The chosen model and effort. Cursor also goes into its ask mode to read: it's the one way
/// known to keep it from running commands, which it may run without asking when its own
/// settings allow them. To edit it goes into its agent mode, if it will. The other agents have
/// their tools limited when they start (`session_params`, `claude.rs` and `pi.rs`).
fn configure(tx: &Sender<Msg>, session: &str, reply: &Value, choice: &ModelChoice, reach: Reach) -> Result<(), String> {
    if choice.agent == AgentKind::Cursor {
        let mode = |id: &str| acp::agent(choice.agent).request("session/set_mode", json!({"sessionId": session, "modeId": id}));
        match reach {
            Reach::Read => {
                mode("ask")?;
            }
            Reach::Edit => {
                let _ = mode("agent");
            }
        }
    }
    apply_model(tx, session, options(reply), choice);
    Ok(())
}

/// Puts a session on the chosen model, then that model's chosen effort. A failure leaves the
/// session on the agent's choice rather than failing the question.
fn apply_model(tx: &Sender<Msg>, session: &str, options: Vec<Value>, choice: &ModelChoice) {
    let agent = choice.agent;
    let mut options = options;
    let current = options.iter().find(|o| is_model_option(o)).and_then(|o| o.get("currentValue")).and_then(Value::as_str).map(str::to_string);
    if current.as_deref() != Some(&choice.model) && choice.known {
        match set_model(agent, session, &options, &choice.model) {
            Ok(reply) => options = reply,
            Err(_) => return,
        }
    }
    let learned = EffortOptions::from(&options).filter(|(m, _)| *m == choice.model).map(|(_, e)| e);
    let _ = tx.send(Msg::Absorb(agent, options));
    let Some(effort) = learned.or_else(|| choice.effort.clone()) else { return };
    let Some(chosen) = &choice.chosen_effort else { return };
    if effort.current != *chosen && effort.option(Some(chosen)).is_some() {
        if let Ok(reply) = set_option(agent, session, &effort.config_id, chosen) {
            let _ = tx.send(Msg::Absorb(agent, reply));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn ask_worker(
    tx: &Sender<Msg>,
    chat: String,
    generation: u64,
    session: Option<String>,
    folder: Option<PathBuf>,
    reach: Reach,
    prompt: Vec<Value>,
    choice: ModelChoice,
) {
    let agent = choice.agent;
    let fail = |error: String, starting: bool| {
        let _ = tx.send(Msg::Failed { chat: chat.clone(), generation, error, starting });
    };
    let session = match session {
        Some(s) => s,
        None => {
            let started = new_session(agent, folder.as_deref(), reach).and_then(|reply| {
                let session = reply.get("sessionId").and_then(Value::as_str).ok_or("The agent didn’t start a chat.")?.to_string();
                let _ = tx.send(Msg::Session { chat: chat.clone(), generation, session: session.clone() });
                let _ = tx.send(Msg::Models(agent, models_in(&reply)));
                configure(tx, &session, &reply, &choice, reach)?;
                Ok(session)
            });
            match started {
                Ok(s) => s,
                Err(e) => return fail(e, true),
            }
        }
    };
    let _ = tx.send(Msg::Working { chat: chat.clone(), generation });
    match acp::agent(agent).request("session/prompt", json!({"sessionId": session, "prompt": prompt})) {
        Ok(reply) => {
            let stop = reply.get("stopReason").and_then(Value::as_str).map(str::to_string);
            let _ = tx.send(Msg::Answered { chat, generation, stop });
        }
        Err(e) => fail(e, false),
    }
}

fn done(status: Option<&str>) -> Option<bool> {
    match status {
        Some("completed") => Some(true),
        Some("failed") => Some(false),
        _ => None,
    }
}

/// "Read src/x.ts" rather than the absolute path into the clone.
pub fn tool_title(update: &Value, checkout: Option<&Path>) -> String {
    let mut title = update.get("title").and_then(Value::as_str).unwrap_or("Working").to_string();
    let Some(checkout) = checkout.and_then(|c| c.to_str()) else { return title };
    // The agent names files absolutely or from the home folder.
    let home = std::env::var("HOME").unwrap_or_default();
    title = title.replace(&format!("{checkout}/"), "");
    if let Some(from_home) = checkout.strip_prefix(&format!("{home}/")).filter(|s| !s.is_empty()) {
        title = title.replace(&format!("{from_home}/"), "");
    }
    title
}

/// Where a chat runs when there's no clone: an empty folder, so the agent has nothing to read
/// but the merge request itself.
pub fn empty_folder() -> PathBuf {
    let folder = crate::data::paths::cache_dir().join("ask");
    let _ = std::fs::create_dir_all(&folder);
    folder
}
