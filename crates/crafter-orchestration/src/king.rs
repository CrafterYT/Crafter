//! One run after the other, from the request to the report (build spec, section 6.3).

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crafter_core::board::Board;
use crafter_core::bus::RecvError;
use crafter_core::clock::Clock;
use crafter_core::event::{
    Agent, AgentState, ChatMessage, Event, FileActivity, FileState, MessageKind, ThinkingEffort,
    Zone,
};
use crafter_core::facade::Control;
use crafter_core::ids::{AgentId, MessageId, RunId, SessionId};
use crafter_core::model::{EffortLevel, EffortStatus};
use crafter_core::states::{RunState, StateMachine};
use crafter_core::{CrafterError, ErrorClass, Result};
use crafter_memory::{Brief, Learned, Lesson, Note, slug};
use crafter_permissions::ShellPolicy;
use crafter_runtime::RuntimeEvent;
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, sleep_until};
use tokio_util::sync::CancellationToken;

use crate::loop_guard::{Guard, LoopLimits};
use crate::plan::{Plan, Shape, Step, classify};
use crate::playbook::Play;
use crate::records::{self, Checkpoint, Folders, bullets};
use crate::result::{AgentResult, Decision, Status, Verdict, read};
use crate::review::{Seen, doubts};
use crate::roles::Role;
use crate::saved::{Point, Saved};

const LOOK_AGAIN: Duration = Duration::from_secs(2);
const MAX_LOG: usize = 30;
const MAX_DIFF: usize = 60_000;
/// More requests than this at a time are refused.
const MAX_WAITING: usize = 16;
/// How long to wait before a session is tried again, when the model was not to be reached.
const PATIENCE: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(8),
    Duration::from_secs(30),
];

/// The folder the user has open.
#[derive(Debug, Clone)]
pub struct Project {
    pub name: String,
    pub path: PathBuf,
    pub zone: Zone,
}

/// What an agent thinks with.
#[derive(Debug, Clone)]
pub struct Choice {
    pub model: Option<String>,
    pub effort: Option<EffortLevel>,
    pub status: EffortStatus,
    /// King chose it, not the user.
    pub king_pick: bool,
    /// The user chose it for this agent.
    pub by_user: bool,
    /// For the notes, such as "sonnet, High (default)".
    pub label: String,
}

/// What memory found, and what that cost.
#[derive(Debug, Clone)]
pub struct Found {
    pub brief: Brief,
    pub searched: u64,
    /// Estimated tokens of the whole notes, less those of the brief.
    pub saved: u64,
}

/// One session of an agent.
pub struct Duty {
    pub agent: AgentId,
    pub role: String,
    pub run: RunId,
    pub cwd: PathBuf,
    /// Its step in the plan.
    pub step: Option<usize>,
    /// In a few words, for the user.
    pub task: String,
    /// A session of another agent to go on with.
    pub resume: Option<String>,
    /// Where it may write.
    pub scope: Vec<PathBuf>,
    /// What the user asked for, in their words.
    pub request: String,
    pub instructions: String,
    pub prompt: String,
    pub tools: Vec<String>,
    pub shell: ShellPolicy,
    pub choice: Choice,
}

/// What King needs from the rest of Crafter.
#[async_trait::async_trait]
pub trait Office: Send + Sync {
    async fn start(&self, duty: Duty) -> Result<(SessionId, mpsc::Receiver<RuntimeEvent>)>;
    async fn stop(&self, session: &SessionId);
    /// Whether the PC has the memory for one more session.
    fn has_room(&self) -> bool;
    /// The folder that is open, or another one the user gave a zone.
    fn project(&self, at: Option<&Path>) -> Option<Project>;
    fn choice(&self, agent: &AgentId) -> Choice;
    /// Asks the notes. `None` without a vault.
    async fn remember(&self, text: String, project: String) -> Option<Found>;
    /// Saves a note inside Crafter's folder and returns its path in the vault.
    async fn save(&self, path: String, note: Note) -> String;
    async fn append(&self, path: String, new: Note, text: String);
    /// `None` without a vault.
    async fn learn(&self, lesson: Lesson) -> Option<Learned>;
    async fn ended(&self, outcome: Outcome);
    /// Another company's agent that the user has set up for work. It works in a copy, and
    /// its last words are its result.
    fn lends(&self, _role: &str) -> bool {
        false
    }
    /// King accepted what it did in its copy.
    async fn accepted(&self, _run: &RunId, _step: usize) -> Result<()> {
        Ok(())
    }
}

/// How a run went, for what Crafter learns from it.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub run: RunId,
    pub title: String,
    pub request: String,
    pub project: String,
    pub plan: Plan,
    /// The note it was started from.
    pub playbook: Option<String>,
    /// The names of the tools in the order of their use.
    pub tools: Vec<String>,
    /// `done`, `failed` or `cancelled`.
    pub status: &'static str,
    pub took: Duration,
    pub tokens: u64,
}

pub struct Limits {
    /// Sessions at the same time, without Herald's.
    pub concurrent: usize,
    pub confirm_steps: usize,
    pub task_tokens: u64,
    pub task_time: Duration,
    /// Larger changes get a Reviewer.
    pub review_lines: usize,
    pub review_rounds: usize,
    pub loops: LoopLimits,
    /// Remembers the number of the last run.
    pub state: PathBuf,
}

struct Order {
    title: String,
    text: String,
    /// Orders from before the last stop are not carried out.
    era: u64,
    play: Option<Play>,
    /// Goes on where Crafter was closed.
    resume: Option<Saved>,
}

struct Live {
    run: Arc<Run>,
    step: Option<usize>,
    given: Option<Value>,
    seen: Seen,
    guard: Guard,
    paused: watch::Sender<bool>,
    /// Ends this session alone.
    cancel: CancellationToken,
    /// Why Crafter or the user ended it.
    trouble: Option<CrafterError>,
}

#[derive(Default)]
struct State {
    live: HashMap<AgentId, Live>,
    /// Cards of King that wait for a button.
    answers: HashMap<MessageId, oneshot::Sender<String>>,
    stop: CancellationToken,
    /// The run that goes on.
    run: Option<Arc<Run>>,
    /// A run that Crafter did not finish the last time, with its card.
    interrupted: Option<(MessageId, Saved)>,
}

struct Inner {
    office: Arc<dyn Office>,
    board: Arc<Board>,
    clock: Arc<dyn Clock>,
    limits: Limits,
    roles: Vec<Role>,
    era: AtomicU64,
    /// While true, no agent does anything new.
    hold: watch::Sender<bool>,
    state: Mutex<State>,
}

#[derive(Clone)]
pub struct King {
    inner: Arc<Inner>,
    orders: mpsc::Sender<Order>,
}

/// What stays the same during a run, and its counters.
struct Run {
    id: RunId,
    title: String,
    request: String,
    project: Project,
    folders: Folders,
    header: MessageId,
    stop: CancellationToken,
    brief: Option<Found>,
    tokens: AtomicU64,
    slots: Semaphore,
    /// What a restart of Crafter needs to go on.
    saved: Mutex<Saved>,
    /// What each step did so far, over all its sessions.
    done: Mutex<HashMap<usize, Seen>>,
    lessons: Mutex<Vec<(usize, Lesson)>>,
    agents: Mutex<BTreeSet<AgentId>>,
    files: Mutex<BTreeSet<String>>,
    tools: Mutex<Vec<String>>,
    state: Mutex<RunState>,
}

/// What one session left behind.
struct Work {
    agent: AgentId,
    /// What it handed in, if it ended well and did.
    given: Result<Option<Value>>,
    seen: Seen,
    tokens: u64,
}

/// How a step ended.
struct Ended {
    summary: String,
    skipped: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stopped() -> CrafterError {
    CrafterError::app("You stopped this run.")
}

fn unfinished() -> CrafterError {
    let text = "The agent ended without handing in a result.";
    CrafterError::new(ErrorClass::InvalidOutput, text)
}

fn first_line(text: &str, longest: usize) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    match line.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.to_owned(),
    }
}

impl King {
    /// Needs a running tokio.
    pub fn new(
        office: Arc<dyn Office>,
        board: Arc<Board>,
        clock: Arc<dyn Clock>,
        roles: Vec<Role>,
        limits: Limits,
    ) -> Self {
        let (orders, mut waiting) = mpsc::channel::<Order>(MAX_WAITING);
        let inner = Arc::new(Inner {
            office,
            board,
            clock,
            limits,
            roles,
            era: AtomicU64::new(0),
            hold: watch::Sender::new(false),
            state: Mutex::default(),
        });
        let worker = inner.clone();
        tokio::spawn(async move {
            while let Some(order) = waiting.recv().await {
                if order.era == worker.era.load(Ordering::Acquire) {
                    worker.carry_out(order).await;
                }
            }
        });
        Self { inner, orders }
    }

    /// Takes a request. It starts when the ones before it are done.
    pub fn order(&self, title: &str, text: &str) -> Result<()> {
        self.take(title, text, None)
    }

    /// Starts a playbook the same way.
    pub fn play(&self, play: Play) -> Result<()> {
        self.take(&play.title.clone(), &play.request.clone(), Some(play))
    }

    /// The roles a plan may use.
    pub fn workers(&self) -> Vec<&str> {
        self.inner.workers()
    }

    fn take(&self, title: &str, text: &str, play: Option<Play>) -> Result<()> {
        let folder = play.as_ref().and_then(|play| play.folder.as_deref());
        if self.inner.office.project(folder).is_none() {
            return Err(CrafterError::app(
                "Open a folder first, so that the hive knows where to work.",
            ));
        }
        let order = Order {
            title: first_line(title, 70),
            text: text.trim().to_owned(),
            era: self.inner.era.load(Ordering::Acquire),
            play,
            resume: None,
        };
        self.send(order)
    }

    fn send(&self, order: Order) -> Result<()> {
        self.orders.try_send(order).map_err(|_| {
            CrafterError::new(
                ErrorClass::ResourceExhausted,
                "Too many requests are waiting. Try again when one is done.",
            )
        })
    }

    /// Ends the run, and forgets the requests that wait.
    pub fn stop(&self) {
        self.inner.era.fetch_add(1, Ordering::AcqRel);
        lock(&self.inner.state).stop.cancel();
        self.inner.hold.send_replace(false);
    }

    /// Stops whoever works in this role.
    pub fn stop_role(&self, role: &str) {
        let live: Vec<_> = lock(&self.inner.state).live.keys().cloned().collect();
        let start = format!("{role}-");
        for agent in live.iter().filter(|agent| agent.0.starts_with(&start)) {
            // It may just have ended.
            let _ = self.inner.control(agent, Control::Stop);
        }
    }

    /// Pauses, resumes or stops one agent, or the whole run with "king".
    pub fn control(&self, agent: &AgentId, control: Control) -> Result<()> {
        if agent.0 != "king" {
            return self.inner.control(agent, control);
        }
        match control {
            Control::Stop => self.stop(),
            _ => self.inner.pause(control == Control::Pause)?,
        }
        Ok(())
    }

    /// Offers to go on with a run that was cut off when Crafter ended.
    pub fn recover(&self) {
        self.inner.recover();
    }

    /// Before each tool of an agent: waits while it is paused, and says no when it goes in
    /// circles.
    pub async fn watch(
        &self,
        agent: &AgentId,
        tool: &str,
        input: &Value,
    ) -> std::result::Result<(), String> {
        self.inner.watch(agent, tool, input).await
    }

    /// A button on one of King's cards. `None` if the card is not from King; otherwise the
    /// note that is to be opened, if any.
    pub fn act(&self, card: &MessageId, action: &str) -> Option<Result<Option<String>>> {
        let message = self.inner.board.message(card)?;
        if message.fields.get("agent").and_then(Value::as_str) != Some("king") {
            return None;
        }
        match (message.kind, action) {
            (MessageKind::Report, "open") => {
                let path = message.fields.get("path").and_then(Value::as_str);
                Some(Ok(path.map(str::to_owned)))
            }
            (MessageKind::Plan, "start" | "cancel")
            | (MessageKind::Error, "retry" | "skip" | "stop") => {
                let waits = lock(&self.inner.state).answers.remove(card);
                Some(match waits.map(|answer| answer.send(action.to_owned())) {
                    Some(Ok(())) => Ok(None),
                    _ => Err(CrafterError::app("This was decided already.")),
                })
            }
            (MessageKind::Recovery, _) => Some(self.recovery(&message, action)),
            _ => None,
        }
    }

    fn recovery(&self, card: &ChatMessage, action: &str) -> Result<Option<String>> {
        if action == "review" {
            let path = card.fields.get("checkpointPath").and_then(Value::as_str);
            return Ok(path.map(str::to_owned));
        }
        let over = || CrafterError::app("This was decided already.");
        let saved = {
            let mut state = lock(&self.inner.state);
            let waits = state.interrupted.take_if(|(id, _)| *id == card.id);
            waits.ok_or_else(over)?.1
        };
        let resolution = if action == "resume" {
            let order = Order {
                title: saved.title.clone(),
                text: saved.request.clone(),
                era: self.inner.era.load(Ordering::Acquire),
                play: None,
                resume: Some(saved),
            };
            self.send(order)?;
            "It goes on."
        } else {
            if lock(&self.inner.state).run.is_none() {
                Saved::forget(&self.inner.limits.state);
            }
            "Left as it is."
        };
        let patch = json!({"status": "resolved", "resolution": resolution});
        self.inner.board.patch(&card.id, patch);
        Ok(None)
    }

    /// The tools with which agents talk to King. `None` if it is not one of them.
    pub async fn call(
        &self,
        agent: &AgentId,
        tool: &str,
        input: &Value,
    ) -> Option<std::result::Result<String, String>> {
        let checked = match tool {
            "crafter_submit_result" => read::<AgentResult>(input).map(drop),
            "crafter_submit_review" => read::<Verdict>(input).map(drop),
            "crafter_submit_plan" => {
                read::<Plan>(input).and_then(|plan| match plan.problem(&self.inner.workers()) {
                    Some(problem) => Err(problem),
                    None => Ok(()),
                })
            }
            "crafter_checkpoint" => return Some(self.inner.checkpoint_from(agent, input).await),
            "crafter_lesson" => return Some(self.inner.lesson_from(agent, input)),
            _ => return None,
        };
        Some(checked.and_then(|()| {
            let mut state = lock(&self.inner.state);
            let live = state.live.get_mut(agent).ok_or("This task is over.")?;
            live.given = Some(input.clone());
            Ok("Accepted. You are done; end now with one short sentence.".into())
        }))
    }
}

impl Inner {
    /// The roles a plan may use.
    fn workers(&self) -> Vec<&str> {
        let roles = self.roles.iter().filter(|role| self.can_use(role));
        roles
            .map(|role| role.id.as_str())
            .filter(|role| !matches!(*role, "king" | "reviewer"))
            .collect()
    }

    fn role(&self, id: &str) -> Result<&Role> {
        let role = self.roles.iter().find(|role| role.id == id);
        let role = role.filter(|role| self.can_use(role));
        role.ok_or_else(|| CrafterError::app(format!("There is no role {id}.")))
    }

    fn can_use(&self, role: &Role) -> bool {
        role.enabled || self.office.lends(&role.id)
    }

    fn next_number(&self) -> u32 {
        let file = &self.limits.state;
        let last = std::fs::read_to_string(file).ok();
        let last = last.and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let last = last.and_then(|state| state["last"].as_u64()).unwrap_or(0);
        let next = u32::try_from(last + 1).unwrap_or(1);
        if let Err(error) = std::fs::write(file, json!({"last": next}).to_string()) {
            tracing::warn!(%error, "the number of the run was not kept");
        }
        next
    }

    fn time(&self) -> impl std::fmt::Display + use<> {
        let now = self.clock.now().to_zoned_datetime(TimeZone::system());
        now.strftime("%H:%M:%S").to_string()
    }

    fn king(&self, state: AgentState, task: &str) {
        let id = AgentId("king".into());
        let choice = self.office.choice(&id);
        self.board.put_agent(Agent {
            id,
            name: "King".into(),
            kind: "king".into(),
            role: "Plans and checks".into(),
            state,
            task: task.into(),
            progress: 0,
            tokens: 0,
            start: None,
            king_pick: false,
            model_override: choice.model.clone().filter(|_| choice.by_user),
            model: choice.model,
            effort: Some(choice.status),
            enforcement: None,
            log: Vec::new(),
            looping: false,
        });
    }

    async fn carry_out(self: &Arc<Self>, order: Order) {
        let stop = CancellationToken::new();
        lock(&self.state).stop = stop.clone();
        let folder = order.play.as_ref().and_then(|play| play.folder.as_deref());
        let resumed = order.resume.as_ref().map(|saved| saved.project.as_path());
        let at = resumed.or(folder);
        let Some(project) = self.office.project(at) else {
            self.board.add(
                MessageKind::Error,
                json!({"agent": "king", "status": "open", "title": "No folder is open."}),
            );
            return;
        };
        let saved = order.resume.unwrap_or_else(|| Saved {
            number: self.next_number(),
            started: self.clock.now(),
            title: order.title,
            request: order.text,
            project: project.path.clone(),
            play: order.play,
            ..Saved::default()
        });
        let number = saved.number;
        let id = RunId(format!("run-{number:04}"));
        let header = self.board.add(
            MessageKind::Rungroup,
            json!({"run": id, "title": saved.title, "agents": 0, "done": 0, "total": 0,
                "status": "running", "collapsed": true}),
        );
        self.board.clear_files();
        self.board.set_run(&id, &saved.title, RunState::Received);
        self.king(AgentState::Working, "Checking the notes");
        self.board.think(ThinkingEffort::Normal);
        let brief = self
            .office
            .remember(saved.request.clone(), project.name.clone())
            .await;
        let run = Arc::new(Run {
            folders: Folders::new(saved.started, number, &project.name),
            id,
            title: saved.title.clone(),
            request: saved.request.clone(),
            project,
            header,
            stop,
            brief,
            tokens: AtomicU64::new(0),
            slots: Semaphore::new(self.limits.concurrent.max(1)),
            saved: Mutex::new(saved),
            done: Mutex::default(),
            lessons: Mutex::default(),
            agents: Mutex::default(),
            files: Mutex::default(),
            tools: Mutex::default(),
            state: Mutex::new(RunState::Received),
        });
        self.keep(&run, |_| {});
        lock(&self.state).run = Some(run.clone());
        let over = CancellationToken::new();
        tokio::spawn(self.clone().keep_decisions(run.clone(), over.clone()));
        let start = Instant::now();
        let done = self.work(&run).await;
        over.cancel();
        let (state, status, line) = match &done {
            Ok(()) => (RunState::Done, "done", "The run is done.".to_owned()),
            Err(error) if run.stop.is_cancelled() => {
                (RunState::Cancelled, "cancelled", error.to_string())
            }
            Err(error) => (RunState::Failed, "failed", error.to_string()),
        };
        if state == RunState::Failed {
            self.card(
                &run,
                MessageKind::Error,
                json!({"agent": "king", "status": "open", "title": "The run could not be finished",
                    "detail": line, "errorClass": done.as_ref().err().map(|error| error.class)}),
            );
        }
        self.enter(&run, state);
        self.timeline(&run, "king", &line).await;
        self.run_note(&run, status, Some(start.elapsed())).await;
        self.board.patch(&run.header, json!({"status": status}));
        let (plan, playbook) = {
            let saved = lock(&run.saved);
            let play = saved.play.as_ref().map(|play| play.playbook.clone());
            let play = play.filter(|playbook| !playbook.is_empty());
            (saved.plan.clone(), play)
        };
        let outcome = Outcome {
            run: run.id.clone(),
            title: run.title.clone(),
            request: run.request.clone(),
            project: run.project.name.clone(),
            plan,
            playbook,
            tools: std::mem::take(&mut lock(&run.tools)),
            status,
            took: start.elapsed(),
            tokens: run.tokens.load(Ordering::Relaxed),
        };
        self.office.ended(outcome).await;
        self.king(AgentState::Idle, "");
        self.hold.send_replace(false);
        lock(&self.state).run = None;
        Saved::forget(&self.limits.state);
    }

    /// Changes what a restart would need, and writes it down.
    fn keep(&self, run: &Run, change: impl FnOnce(&mut Saved)) {
        let mut saved = lock(&run.saved);
        change(&mut saved);
        if let Err(error) = saved.write(&self.limits.state) {
            tracing::warn!(%error, "the state of the run was not kept");
        }
    }

    fn recover(&self) {
        let Some(saved) = Saved::read(&self.limits.state) else {
            return;
        };
        let last = saved.points.values().max_by_key(|point| point.n);
        let left = saved.plan.steps.iter().enumerate();
        let left: Vec<_> = left
            .filter(|(index, _)| !saved.results.contains_key(index))
            .map(|(_, step)| step.title.as_str())
            .collect();
        let detail = match last {
            Some(point) => format!("The last checkpoint is \"{}\".", point.title),
            None => "There was no checkpoint yet, so it would start again.".into(),
        };
        let card = json!({
            "agent": "king", "status": "needs-you", "run": format!("run-{:04}", saved.number),
            "title": format!("Crafter was closed during \"{}\"", saved.title),
            "detail": detail, "remaining": left, "filesSince": saved.since,
            "checkpoint": last.map(|point| point.n),
            "checkpointPath": last.map(|point| point.path.as_str()),
        });
        let card = self.board.add(MessageKind::Recovery, card);
        lock(&self.state).interrupted = Some((card, saved));
    }

    fn pause(&self, pause: bool) -> Result<()> {
        let run = lock(&self.state).run.clone();
        let run = run.ok_or_else(|| CrafterError::app("Nothing is running."))?;
        self.hold.send_replace(pause);
        let state = if pause {
            RunState::Paused
        } else {
            *lock(&run.state)
        };
        self.board.set_run(&run.id, &run.title, state);
        self.board.change_agent(&AgentId("king".into()), |king| {
            king.state = if pause {
                AgentState::Paused
            } else {
                AgentState::Working
            };
        });
        let status = if pause { "paused" } else { "running" };
        self.board.patch(&run.header, json!({"status": status}));
        Ok(())
    }

    fn control(&self, agent: &AgentId, control: Control) -> Result<()> {
        let mut state = lock(&self.state);
        let live = state.live.get_mut(agent);
        let live = live.ok_or_else(|| CrafterError::app("This agent is not working."))?;
        let next = match control {
            Control::Pause => AgentState::Paused,
            Control::Resume => AgentState::Working,
            Control::Stop => {
                live.trouble = Some(CrafterError::app("You stopped this agent."));
                live.cancel.cancel();
                AgentState::Stopping
            }
        };
        live.paused.send_replace(control == Control::Pause);
        self.board.change_agent(agent, |agent| agent.state = next);
        Ok(())
    }

    async fn watch(
        &self,
        agent: &AgentId,
        tool: &str,
        input: &Value,
    ) -> std::result::Result<(), String> {
        let (mut own, cancel) = match lock(&self.state).live.get(agent) {
            Some(live) => (live.paused.subscribe(), live.cancel.clone()),
            None => return Ok(()),
        };
        let mut all = self.hold.subscribe();
        let free = async {
            // Either may begin again while the other one ends.
            while *own.borrow() || *all.borrow() {
                let ended = tokio::select! {
                    changed = own.changed() => changed,
                    changed = all.changed() => changed,
                };
                if ended.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            () = free => {}
            () = cancel.cancelled() => return Err("This task is over.".into()),
        }
        let mut state = lock(&self.state);
        let live = state.live.get_mut(agent).ok_or("This task is over.")?;
        let Some(circle) = live.guard.see(tool, input) else {
            lock(&live.run.tools).push(tool.to_owned());
            return Ok(());
        };
        if live.guard.trips > 1 {
            let text = "The agent went in circles, also after a warning.";
            live.trouble = Some(CrafterError::new(ErrorClass::LoopDetected, text));
            live.cancel.cancel();
        }
        self.board.change_agent(agent, |agent| agent.looping = true);
        Err(circle)
    }

    /// Shows a card with buttons, and waits for the user. `None` if the run was stopped.
    async fn answer(&self, run: &Run, card: &MessageId) -> Option<String> {
        let (sender, answer) = oneshot::channel();
        lock(&self.state).answers.insert(card.clone(), sender);
        let answer = tokio::select! {
            answer = answer => answer.ok(),
            () = run.stop.cancelled() => None,
        };
        lock(&self.state).answers.remove(card);
        answer
    }

    fn card(&self, run: &Run, kind: MessageKind, mut card: Value) -> MessageId {
        card["group"] = json!(run.id);
        self.board.add(kind, card)
    }

    fn enter(&self, run: &Run, next: RunState) {
        let mut state = lock(&run.state);
        if *state == next {
            return;
        }
        if let Err(error) = state.transition(next) {
            tracing::error!(%error, "a run took a wrong turn");
        }
        self.board.set_run(&run.id, &run.title, next);
    }

    async fn timeline(&self, run: &Run, who: &str, line: &str) {
        let title = format!("Timeline of {}", run.id.0);
        let new = Note::new("run", &title, "What happened, line by line.")
            .with_body(format!("# {title}\n\n"));
        let line = format!("- {}  [{who}]  {}\n", self.time(), line.replace('\n', " "));
        let path = format!("{}/timeline.md", run.folders.run);
        self.office.append(path, new, line).await;
    }

    async fn run_note(&self, run: &Run, status: &str, took: Option<Duration>) {
        let took = took.map_or(String::new(), |took| {
            format!(
                "\n## Stats\n\n- {} s\n- {} tokens (estimated)\n- {} checkpoints\n",
                took.as_secs(),
                run.tokens.load(Ordering::Relaxed),
                lock(&run.saved).checkpoints
            )
        });
        let play = lock(&run.saved)
            .play
            .as_ref()
            .map(|play| play.playbook.clone());
        let note = Note::new("run", &run.title, &first_line(&run.request, 200))
            .with("playbook", &play.unwrap_or_default())
            .with("run", &run.id.0)
            .with("project", &run.project.name)
            .with("status", status)
            .with_body(format!(
                "## Request\n\n{}\n\n## Folder\n\n`{}`\n{took}",
                run.request,
                run.project.path.display()
            ));
        let path = format!("{}/run.md", run.folders.run);
        self.office.save(path, note).await;
    }

    async fn work(self: &Arc<Self>, run: &Arc<Run>) -> Result<()> {
        self.enter(run, RunState::Preflight);
        self.run_note(run, "running", None).await;
        self.timeline(run, "king", &format!("Started: {}", run.title))
            .await;
        let brief = run.brief.as_ref().map(|found| &found.brief);
        let note = records::brief_note(brief, &run.title);
        let path = format!("{}/memory-brief.md", run.folders.run);
        self.office.save(path, note).await;
        if let Some(found) = &run.brief {
            let hits: Vec<_> = found
                .brief
                .hits
                .iter()
                .map(|found| {
                    json!({"path": found.hit.path, "summary": found.hit.summary,
                        "score": format!("{:.1}", found.hit.score)})
                })
                .collect();
            self.card(
                run,
                MessageKind::Memory,
                json!({"agent": "king", "ms": found.brief.took.as_millis() as u64,
                    "scanned": found.searched, "query": first_line(&run.request, 60),
                    "saved": found.saved, "hits": hits}),
            );
        }

        self.enter(run, RunState::Planning);
        let shape = classify(&run.request);
        let play = lock(&run.saved).play.clone();
        if shape == Shape::Question && play.is_none() {
            return self.answer_from_notes(run);
        }
        let kept = lock(&run.saved).plan.clone();
        let is_new = kept.steps.is_empty();
        let from_play = play.is_some();
        let plan = match (play, Plan::simple(shape, &run.request)) {
            _ if !is_new => kept,
            (Some(play), _) => play.plan,
            (None, Some(plan)) => plan,
            (None, None) => self.plan(run).await?,
        };
        let total = plan.steps.len();
        let path = format!("{}/run-plan.md", run.folders.tasks);
        let note = records::plan_note(&plan, &run.title, &run.folders);
        self.office.save(path, note).await;
        self.board.patch(&run.header, json!({"total": total}));
        let results = lock(&run.saved).results.clone();
        let mut marks: Vec<_> = (0..total)
            .map(|index| {
                if results.contains_key(&index) {
                    "done"
                } else {
                    "planned"
                }
            })
            .collect();
        let card = self.card(
            run,
            MessageKind::Plan,
            json!({"agent": "king", "steps": steps(&plan, &marks)}),
        );
        if is_new
            && (shape == Shape::Large && !from_play
                || total > self.limits.confirm_steps
                || run.project.zone == Zone::Yellow)
        {
            self.confirm(run, &card).await?;
        }
        // Only a plan that may start is gone on with.
        self.keep(run, |saved| saved.plan = plan.clone());
        let items: Vec<_> = plan
            .steps
            .iter()
            .map(|step| json!({"agent": step.role, "task": step.title}))
            .collect();
        self.card(
            run,
            MessageKind::Delegate,
            json!({"agent": "king", "items": items}),
        );

        self.enter(run, RunState::Running);
        self.king(AgentState::Working, "Watching the run");
        let results = self.schedule(run, &plan, &mut marks, &card).await?;
        self.enter(run, RunState::Reviewing);
        self.enter(run, RunState::Reporting);
        self.report(run, &plan, &results).await;
        Ok(())
    }

    fn answer_from_notes(&self, run: &Run) -> Result<()> {
        let hits = run.brief.as_ref().map(|found| found.brief.hits.as_slice());
        let text = match hits.unwrap_or_default() {
            [] => {
                "Your notes do not answer this. Ask in the chat, which can also look in your files."
                    .to_owned()
            }
            hits => hits
                .iter()
                .map(|found| format!("- **{}**: {}\n", found.hit.title, found.hit.summary))
                .fold("From your notes:\n\n".to_owned(), |all, line| all + &line),
        };
        self.board
            .add(MessageKind::Text, json!({"agent": "king", "text": text}));
        for next in [RunState::Running, RunState::Reviewing, RunState::Reporting] {
            self.enter(run, next);
        }
        Ok(())
    }

    /// King itself plans, with a model.
    async fn plan(self: &Arc<Self>, run: &Arc<Run>) -> Result<Plan> {
        self.king(AgentState::Working, "Planning");
        self.board.think(ThinkingEffort::Hard);
        let prompt = format!(
            "The request:\n\n{}\n\nThe project is {} in {}.\n\n## From memory\n\n{}",
            run.request,
            run.project.name,
            run.project.path.display(),
            records::brief_text(run.brief.as_ref().map(|found| &found.brief))
        );
        let work = self
            .session(run, self.role("king")?, None, "Planning", prompt)
            .await?;
        self.board.think(ThinkingEffort::Normal);
        let given = work.given?.ok_or_else(unfinished)?;
        read(&given).map_err(|error| CrafterError::new(ErrorClass::InvalidOutput, error))
    }

    async fn confirm(&self, run: &Run, card: &MessageId) -> Result<()> {
        self.board.patch(card, json!({"status": "pending"}));
        self.king(AgentState::Waiting, "Waiting for your OK to the plan");
        let yes = self.answer(run, card).await.as_deref() == Some("start");
        let status = if yes { "approved" } else { "cancelled" };
        self.board.patch(card, json!({"status": status}));
        self.timeline(
            run,
            "you",
            if yes {
                "Approved the plan"
            } else {
                "Refused the plan"
            },
        )
        .await;
        if yes {
            return Ok(());
        }
        run.stop.cancel();
        Err(CrafterError::app("The plan was not started."))
    }

    /// Starts each step as soon as the ones before it are done.
    async fn schedule(
        self: &Arc<Self>,
        run: &Arc<Run>,
        plan: &Plan,
        marks: &mut [&'static str],
        card: &MessageId,
    ) -> Result<Vec<String>> {
        let mut results = lock(&run.saved).results.clone();
        let all = 0..plan.steps.len();
        let mut left: BTreeSet<_> = all.filter(|index| !results.contains_key(index)).collect();
        let mut running = JoinSet::new();
        let mut failed: Option<CrafterError> = None;
        loop {
            let is_ready = |index: &usize| {
                let needs = &plan.steps[*index].depends_on;
                needs.iter().all(|on| results.contains_key(&(on - 1)))
            };
            let ready: Vec<_> = left.iter().copied().filter(is_ready).collect();
            for index in ready {
                if run.stop.is_cancelled() {
                    break;
                }
                left.remove(&index);
                marks[index] = "doing";
                let step = plan.steps[index].clone();
                let before = step.depends_on.iter().filter_map(|on| {
                    let result = results.get(&(on - 1))?;
                    Some(format!("### {}\n\n{result}\n\n", plan.steps[on - 1].title))
                });
                let before = before.collect();
                let (king, run) = (self.clone(), run.clone());
                running.spawn(async move {
                    (index, king.see_through(&run, index, &step, before).await)
                });
            }
            let done = marks
                .iter()
                .filter(|mark| matches!(**mark, "done" | "skipped"));
            self.board.patch(&run.header, json!({"done": done.count()}));
            self.board.patch(card, json!({"steps": steps(plan, marks)}));
            let Some(ended) = running.join_next().await else {
                break;
            };
            let (index, result) = ended.map_err(|error| {
                CrafterError::app("A task ended in an unexpected way.").with_source(error)
            })?;
            match result {
                Ok(ended) => {
                    marks[index] = if ended.skipped { "skipped" } else { "done" };
                    results.insert(index, ended.summary);
                    self.keep(run, |saved| saved.results = results.clone());
                }
                Err(error) => {
                    marks[index] = "failed";
                    let title = &plan.steps[index].title;
                    let text = format!("\"{title}\" was not finished: {error}");
                    failed.get_or_insert(CrafterError::new(error.class, text));
                }
            }
        }
        for index in left {
            marks[index] = "blocked";
        }
        self.board.patch(card, json!({"steps": steps(plan, marks)}));
        if run.stop.is_cancelled() {
            return Err(stopped());
        }
        match failed {
            Some(error) => Err(error),
            None => Ok(results.into_values().collect()),
        }
    }

    /// A step with everything the user decides when it goes wrong.
    async fn see_through(
        self: &Arc<Self>,
        run: &Arc<Run>,
        index: usize,
        step: &Step,
        before: String,
    ) -> Result<Ended> {
        loop {
            let error = match self.step(run, index, step, &before).await {
                Ok(summary) => {
                    self.learn(run, index).await;
                    return Ok(Ended {
                        summary,
                        skipped: false,
                    });
                }
                Err(error) => error,
            };
            if run.stop.is_cancelled() {
                return Err(error);
            }
            let line = format!("\"{}\" went wrong: {error}", step.title);
            self.timeline(run, "king", &line).await;
            let point = lock(&run.saved).points.get(&index).map(|point| point.n);
            let title = match error.class {
                ErrorClass::AuthenticationFailure => "Claude Code is not signed in".into(),
                _ => format!("\"{}\" went wrong", step.title),
            };
            let card = json!({"agent": "king", "status": "needs-you", "title": title,
                "detail": error.to_string(), "errorClass": error.class, "checkpoint": point,
                "affected": "The steps that need this one wait."});
            let card = self.card(run, MessageKind::Error, card);
            self.king(AgentState::Waiting, "Waiting for your decision");
            let answer = self.answer(run, &card).await;
            self.king(AgentState::Working, "Watching the run");
            let resolution = match answer.as_deref() {
                Some("retry") => "Tried again.",
                Some("skip") => "Skipped.",
                _ => "Stopped.",
            };
            let patch = json!({"status": "resolved", "resolution": resolution});
            self.board.patch(&card, patch);
            self.timeline(run, "you", &format!("\"{}\": {resolution}", step.title))
                .await;
            match answer.as_deref() {
                Some("retry") => {}
                Some("skip") => {
                    return Ok(Ended {
                        summary: "This step was skipped.".into(),
                        skipped: true,
                    });
                }
                _ => return Err(error),
            }
        }
    }

    /// Writes down what was learned in a step that ended well.
    async fn learn(&self, run: &Run, index: usize) {
        let lessons: Vec<_> = {
            let mut all = lock(&run.lessons);
            let (own, others) = all.drain(..).partition(|(step, _)| *step == index);
            *all = others;
            own
        };
        let commands = lock(&run.done)
            .get(&index)
            .map(|seen| seen.commands.clone());
        let commands = commands.unwrap_or_default();
        for (_, mut lesson) in lessons {
            let check = lesson.verification.trim();
            lesson.verified = !check.is_empty()
                && commands
                    .iter()
                    .any(|(command, ok)| *ok && command.contains(check));
            let card = json!({"agent": "king", "symptom": lesson.symptom, "cause": lesson.cause,
                "fix": lesson.fix});
            if let Some(learned) = self.office.learn(lesson).await {
                let card = self.card(run, MessageKind::Lesson, card);
                let patch = json!({"path": learned.path, "seen": learned.seen});
                self.board.patch(&card, patch);
            }
        }
    }

    /// `crafter_lesson`.
    fn lesson_from(&self, agent: &AgentId, input: &Value) -> std::result::Result<String, String> {
        let text = |name: &str| input[name].as_str().unwrap_or_default().trim().to_owned();
        let state = lock(&self.state);
        let live = state.live.get(agent).ok_or("This task is over.")?;
        let step = live.step.ok_or("Planning has no lessons.")?;
        let lesson = Lesson {
            symptom: text("symptom"),
            cause: text("cause"),
            fix: text("fix"),
            verification: text("verification"),
            verified: false,
            project: live.run.project.name.clone(),
            run: live.run.id.0.clone(),
        };
        if lesson.symptom.is_empty() || lesson.fix.is_empty() {
            return Err("A lesson needs a symptom and a fix.".into());
        }
        lock(&live.run.lessons).push((step, lesson));
        Ok("Noted. It is saved when your work is accepted.".into())
    }

    /// One task, until its result is accepted.
    async fn step(
        self: &Arc<Self>,
        run: &Arc<Run>,
        index: usize,
        step: &Step,
        before: &str,
    ) -> Result<String> {
        let role = self.role(&step.role)?;
        let (id, folder) = (run.folders.step_id(index), run.folders.step(index));
        let brief = records::brief_text(run.brief.as_ref().map(|found| &found.brief));
        let note = records::task_note(step, &id, &run.id.0, &brief);
        self.office.save(format!("{folder}/task.md"), note).await;

        let mut task = format!("# {}\n\n{}\n\n## Done when\n\n", step.title, step.goal);
        for item in &step.done_when {
            task.push_str(&format!("- {item}\n"));
        }
        let lent = self.office.lends(&role.id);
        let mut prompt = match lent {
            // The user's notes are not for other companies.
            true => task.clone(),
            false => format!("{task}\n## From memory\n\n{brief}"),
        };
        if !before.is_empty() {
            prompt.push_str(&format!("\n## Results of earlier steps\n\n{before}"));
        }
        if let Some(point) = lock(&run.saved).points.get(&index) {
            prompt.push_str(&format!(
                "\n## Go on from checkpoint {}\n\nSomeone began this before you and was \
                 interrupted. The changes are in the files already.\n\n{}: {}\n\nNext: {}\n",
                point.n, point.title, point.summary, point.next
            ));
        }
        let first = prompt.clone();
        let mut tokens = 0;
        let mut reminded = false;
        let mut round = 0;
        loop {
            let work = self
                .session(run, role, Some((index, step)), &step.title, prompt)
                .await?;
            tokens += work.tokens;
            let all = {
                let mut done = lock(&run.done);
                let all = done.entry(index).or_default();
                all.changes.extend(work.seen.changes);
                all.commands.extend(work.seen.commands);
                all.clone()
            };
            let given = match work.given? {
                Some(given) => given,
                None if reminded => return Err(unfinished()),
                None => {
                    reminded = true;
                    prompt = format!(
                        "{first}\n## Your work so far\n\nThe changes are in the files already, \
                         but you ended without handing in a result. Check it and hand in."
                    );
                    continue;
                }
            };
            round += 1;
            let result: AgentResult = read(&given)
                .map_err(|error| CrafterError::new(ErrorClass::InvalidOutput, error))?;
            if matches!(result.status, Status::Failed | Status::NeedsUser) {
                return Err(CrafterError::new(ErrorClass::AgentFailure, result.summary));
            }
            let mut findings = doubts(&result, &all, role.can_write());
            let small = if step.review || lent {
                0
            } else {
                self.limits.review_lines
            };
            if findings.is_empty() && all.lines() > small {
                findings = self.review(run, (index, step), round, &task, &all).await?;
            }
            if findings.is_empty() {
                if lent {
                    self.office.accepted(&run.id, index).await?;
                }
                let point = Checkpoint {
                    title: &step.title,
                    summary: &result.summary,
                    next: &result.next,
                    open: &result.open_items,
                    seen: &all,
                };
                self.checkpoint(run, index, &work.agent, &point).await;
                return Ok(result.summary);
            }
            let list = bullets(&findings);
            if round > self.limits.review_rounds || tokens > self.limits.task_tokens {
                return Err(CrafterError::new(
                    ErrorClass::InvalidOutput,
                    format!("The result is still not right:\n{list}"),
                ));
            }
            self.timeline(
                run,
                "king",
                &format!("Sent \"{}\" back once more", step.title),
            )
            .await;
            prompt = format!(
                "{first}\n## Your work so far\n\nThe changes are in the files already. This is \
                 not right yet:\n\n{list}\nCorrect it and hand in again."
            );
        }
    }

    /// `Ok` with nothing means accepted.
    async fn review(
        self: &Arc<Self>,
        run: &Arc<Run>,
        (index, step): (usize, &Step),
        round: usize,
        task: &str,
        seen: &Seen,
    ) -> Result<Vec<String>> {
        let ran: String = seen
            .commands
            .iter()
            .map(|(command, ok)| {
                format!("- `{command}`: {}\n", if *ok { "passed" } else { "failed" })
            })
            .collect();
        let prompt = format!(
            "{task}\n## Commands that Crafter saw\n\n{ran}\n## Changes\n\n{}",
            seen.diff(MAX_DIFF)
        );
        let role = self.role("reviewer")?;
        let work = self
            .session(
                run,
                role,
                Some((index, step)),
                "Reviewing the changes",
                prompt,
            )
            .await?;
        let given = work.given?.ok_or_else(unfinished)?;
        let verdict: Verdict =
            read(&given).map_err(|error| CrafterError::new(ErrorClass::InvalidOutput, error))?;
        let findings: Vec<_> = verdict.findings.iter().map(ToString::to_string).collect();
        let word = match verdict.verdict {
            Decision::Accept => "accepted",
            Decision::Revise => "to be revised",
            Decision::Reject => "rejected",
        };
        let list: String = findings
            .iter()
            .map(|finding| format!("- {finding}\n"))
            .collect();
        let note = Note::new(
            "review",
            &format!("Review {round}: {word}"),
            &format!("The work is {word}."),
        )
        .with("task", &run.folders.step_id(index))
        .with("run", &run.id.0)
        .with("agent", &work.agent.0)
        .with_body(format!(
            "## Verdict\n\n{word}\n\n## Findings\n\n{list}\n## Checked against\n\n{task}"
        ));
        let path = format!("{}/Review/review-{round:02}.md", run.folders.step(index));
        self.office.save(path, note).await;
        self.timeline(run, &work.agent.0, &format!("The work is {word}"))
            .await;
        match verdict.verdict {
            Decision::Accept => Ok(Vec::new()),
            Decision::Revise if findings.is_empty() => {
                Ok(vec!["The reviewer gave no reason.".into()])
            }
            Decision::Revise => Ok(findings),
            Decision::Reject => Err(CrafterError::new(
                ErrorClass::InvalidOutput,
                format!("The reviewer rejected the work:\n{list}"),
            )),
        }
    }

    /// One agent until its end. If the model was not to be reached and nothing was done yet,
    /// it is tried again.
    async fn session(
        self: &Arc<Self>,
        run: &Arc<Run>,
        role: &Role,
        step: Option<(usize, &Step)>,
        task: &str,
        prompt: String,
    ) -> Result<Work> {
        for wait in PATIENCE {
            let work = self
                .try_session(run, role, step, task, prompt.clone())
                .await?;
            let is_away = |error: &CrafterError| error.class == ErrorClass::ProviderFailure;
            let touched = !work.seen.changes.is_empty() || !work.seen.commands.is_empty();
            if touched || !work.given.as_ref().is_err_and(is_away) {
                return Ok(work);
            }
            // Not all at the same moment.
            let extra = self.clock.now().subsec_nanosecond().unsigned_abs() % 1_000_000_000;
            let wait = wait + Duration::from_nanos(extra.into());
            let line = format!(
                "The model does not answer. Trying again in {} s.",
                wait.as_secs()
            );
            self.timeline(run, "king", &line).await;
            tokio::select! {
                () = sleep(wait) => {}
                () = run.stop.cancelled() => return Err(stopped()),
            }
        }
        self.try_session(run, role, step, task, prompt).await
    }

    async fn try_session(
        self: &Arc<Self>,
        run: &Arc<Run>,
        role: &Role,
        step: Option<(usize, &Step)>,
        task: &str,
        prompt: String,
    ) -> Result<Work> {
        let _slot = tokio::select! {
            slot = run.slots.acquire() => slot,
            () = run.stop.cancelled() => return Err(stopped()),
        };
        while !self.office.has_room() {
            self.king(AgentState::Working, "Waiting for free memory");
            tokio::select! {
                () = sleep(LOOK_AGAIN) => {}
                () = run.stop.cancelled() => return Err(stopped()),
            }
        }
        let cancel = run.stop.child_token();
        let agent = {
            let mut state = lock(&self.state);
            let numbered = |n: u32| AgentId(format!("{}-{n}", role.id));
            let free = (1..).map(numbered).find(|id| !state.live.contains_key(id));
            let agent = free.unwrap_or_else(|| numbered(0));
            let live = Live {
                run: run.clone(),
                step: step.map(|step| step.0),
                given: None,
                seen: Seen::default(),
                guard: Guard::new(self.limits.loops),
                paused: watch::Sender::new(false),
                cancel: cancel.clone(),
                trouble: None,
            };
            state.live.insert(agent.clone(), live);
            agent
        };
        let choice = self.office.choice(&agent);
        lock(&run.agents).insert(agent.clone());
        let agents = lock(&run.agents).len();
        self.board.patch(&run.header, json!({"agents": agents}));
        let number = agent.0.rsplit('-').next().unwrap_or_default();
        self.board.put_agent(Agent {
            id: agent.clone(),
            name: format!("{} {number}", role.label),
            kind: role.id.clone(),
            role: role.about.clone(),
            state: AgentState::Starting,
            task: task.into(),
            progress: 0,
            tokens: 0,
            start: Some(self.clock.now()),
            king_pick: choice.king_pick,
            model_override: choice.model.clone().filter(|_| choice.by_user),
            model: choice.model.clone(),
            effort: Some(choice.status.clone()),
            enforcement: None,
            log: Vec::new(),
            looping: false,
        });
        let line = format!("Started: {task} ({})", choice.label);
        self.timeline(run, &agent.0, &line).await;
        if let Some((index, step)) = step {
            let note = Note::new("task", &step.title, &step.title);
            let line = format!("- {}: {}\n", agent.0, choice.label);
            let path = format!("{}/task.md", run.folders.step(index));
            self.office.append(path, note, line).await;
        }
        let project = &run.project.path;
        let scope = match step {
            Some((_, step)) if role.can_write() && step.paths.is_empty() => vec![project.clone()],
            Some((_, step)) if role.can_write() => {
                step.paths.iter().map(|path| project.join(path)).collect()
            }
            _ => Vec::new(),
        };
        let duty = Duty {
            agent: agent.clone(),
            role: role.id.clone(),
            run: run.id.clone(),
            cwd: run.project.path.clone(),
            step: step.map(|step| step.0),
            task: task.into(),
            resume: lock(&run.saved)
                .play
                .as_ref()
                .and_then(|play| play.session.clone()),
            scope,
            request: run.request.clone(),
            instructions: role.prompt().to_owned(),
            prompt,
            tools: role.tools.clone(),
            shell: role.shell(),
            choice,
        };
        let mut tokens = 0;
        let mut ended = self.follow(run, &agent, duty, &cancel, &mut tokens).await;
        cancel.cancel();
        let live = lock(&self.state).live.remove(&agent);
        let (given, seen, trouble) = match live {
            Some(live) => (live.given, live.seen, live.trouble),
            None => (None, Seen::default(), None),
        };
        // Some hand in and are still talking when their session breaks.
        if given.is_some() {
            ended = Ok(());
        }
        if let Some(trouble) = trouble {
            ended = Err(trouble);
        }
        let state = match &ended {
            _ if run.stop.is_cancelled() => AgentState::Stopped,
            Ok(()) => AgentState::Idle,
            Err(_) => AgentState::Error,
        };
        self.board.change_agent(&agent, |agent| {
            agent.state = state;
            agent.progress = 100;
        });
        if run.stop.is_cancelled() {
            return Err(stopped());
        }
        Ok(Work {
            agent,
            given: ended.map(|()| given),
            seen,
            tokens,
        })
    }

    /// Reads the events of a session until its end.
    async fn follow(
        &self,
        run: &Run,
        agent: &AgentId,
        duty: Duty,
        cancel: &CancellationToken,
        tokens: &mut u64,
    ) -> Result<()> {
        let lent = self.office.lends(&duty.role);
        let (session, mut events) = self.office.start(duty).await?;
        self.board
            .change_agent(agent, |agent| agent.state = AgentState::Working);
        let mut deadline = Instant::now() + self.limits.task_time;
        let mut open: HashMap<String, (String, Value)> = HashMap::new();
        let end = loop {
            let event = tokio::select! {
                event = events.recv() => event,
                () = cancel.cancelled() => break Err(stopped()),
                () = sleep_until(deadline) => {
                    // The time in which the user is asked or holds it does not count.
                    let state = self.board.agent(agent).map(|agent| agent.state);
                    let waits = matches!(state, Some(AgentState::Waiting | AgentState::Paused));
                    if waits || *self.hold.borrow() {
                        deadline += Duration::from_secs(60);
                        continue;
                    }
                    let text = "The task took longer than its limit.";
                    break Err(CrafterError::new(ErrorClass::TaskTimeout, text));
                }
            };
            match event {
                Some(RuntimeEvent::ToolCall { id, tool, input }) => {
                    self.show_call(agent, &tool, &input);
                    open.insert(id, (tool, input));
                }
                Some(RuntimeEvent::ToolResult { id, ok, .. }) => {
                    if let Some((tool, input)) = open.remove(&id) {
                        self.show_result(run, agent, &tool, &input, ok);
                    }
                }
                Some(RuntimeEvent::Usage {
                    input_tokens,
                    output_tokens,
                }) => {
                    *tokens += input_tokens + output_tokens;
                    run.tokens
                        .fetch_add(input_tokens + output_tokens, Ordering::Relaxed);
                    self.board
                        .change_agent(agent, |agent| agent.tokens = *tokens);
                }
                Some(RuntimeEvent::Finished { result }) => {
                    if let Some(live) = lock(&self.state).live.get_mut(agent)
                        && lent
                    {
                        live.given = Some(json!({"status": "completed", "summary": result}));
                    }
                    break Ok(());
                }
                Some(RuntimeEvent::Failed { class, message }) => {
                    break Err(CrafterError::new(class, message));
                }
                Some(_) => {}
                None => {
                    let text = "The session of an agent ended by itself.";
                    break Err(CrafterError::new(ErrorClass::AgentFailure, text));
                }
            }
        };
        self.office.stop(&session).await;
        end
    }

    fn show_call(&self, agent: &AgentId, tool: &str, input: &Value) {
        let what = ["file_path", "command", "pattern", "path", "query", "title"];
        let what = what.iter().find_map(|name| input[*name].as_str());
        let tool = tool.trim_start_matches("mcp__crafter__");
        let line = first_line(&format!("{tool} {}", what.unwrap_or_default()), 120);
        self.board.change_agent(agent, |agent| {
            agent.log.push(line);
            let more = agent.log.len().saturating_sub(MAX_LOG);
            agent.log.drain(..more);
            // Nobody knows how much is left. This only shows that something moves.
            agent.progress += (90 - agent.progress.min(90)) / 12;
        });
        self.show_file(agent, tool, input, FileState::InUse);
    }

    fn show_result(&self, run: &Run, agent: &AgentId, tool: &str, input: &Value, ok: bool) {
        if let Some(live) = lock(&self.state).live.get_mut(agent) {
            live.seen.note(tool, input, ok);
        }
        if ok && matches!(tool, "Edit" | "Write") {
            let path = input["file_path"].as_str().unwrap_or_default();
            lock(&run.files).insert(path.to_owned());
            self.keep(run, |saved| {
                saved.since.insert(path.to_owned());
            });
        }
        let state = if ok {
            FileState::Done
        } else {
            FileState::Blocked
        };
        self.show_file(agent, tool, input, state);
    }

    fn show_file(&self, agent: &AgentId, tool: &str, input: &Value, state: FileState) {
        let op = match tool {
            "Read" => "read",
            "Edit" => "edit",
            "Write" => "create",
            _ => return,
        };
        if let Some(path) = input["file_path"].as_str() {
            self.board.put_file(FileActivity {
                path: path.into(),
                state,
                agent: agent.clone(),
                op: op.into(),
                bytes: None,
                zone: Zone::Green,
            });
        }
    }

    /// `crafter_checkpoint`.
    async fn checkpoint_from(
        &self,
        agent: &AgentId,
        input: &Value,
    ) -> std::result::Result<String, String> {
        let text = |name: &str| input[name].as_str().unwrap_or_default().trim().to_owned();
        let (title, summary, next) = (text("title"), text("summary"), text("next"));
        if title.is_empty() || summary.is_empty() {
            return Err("A checkpoint needs a title and a summary.".into());
        }
        let (run, step, seen) = {
            let mut state = lock(&self.state);
            let live = state.live.get_mut(agent).ok_or("This task is over.")?;
            live.guard.checkpoint();
            (live.run.clone(), live.step, live.seen.clone())
        };
        let Some(step) = step else {
            return Err("Planning has no checkpoints.".into());
        };
        let point = Checkpoint {
            title: &title,
            summary: &summary,
            next: &next,
            open: &[],
            seen: &seen,
        };
        self.checkpoint(&run, step, agent, &point).await;
        Ok("Saved.".into())
    }

    async fn checkpoint(&self, run: &Run, step: usize, agent: &AgentId, point: &Checkpoint<'_>) {
        let n = lock(&run.saved).checkpoints + 1;
        self.keep(run, |saved| saved.checkpoints = n);
        let id = run.folders.step_id(step);
        let note = records::checkpoint_note(point, &id, &run.id.0, &agent.0);
        let name = format!("{n:02}-{}.md", slug(point.title));
        let path = format!("{}/Checkpoints/{name}", run.folders.step(step));
        let path = self.office.save(path, note).await;
        let kept = Point {
            n,
            title: point.title.into(),
            summary: point.summary.into(),
            next: point.next.into(),
            path: path.clone(),
        };
        self.keep(run, |saved| {
            saved.points.insert(step, kept);
            saved.since.clear();
        });
        let line = format!("Checkpoint {n:02}  {}", point.title);
        self.timeline(run, &agent.0, &line).await;
        self.board.bus().publish(
            None,
            Event::Checkpoint {
                run_id: run.id.clone(),
                n,
            },
        );
        self.card(
            run,
            MessageKind::Checkpoint,
            json!({"agent": agent, "n": n, "title": point.title, "summary": point.summary,
                "path": path, "files": point.seen.files().len(),
                "tokens": run.tokens.load(Ordering::Relaxed)}),
        );
    }

    async fn report(&self, run: &Run, plan: &Plan, results: &[String]) {
        self.king(AgentState::Working, "Writing the report");
        let files: Vec<_> = lock(&run.files).iter().cloned().collect();
        let done = plan.steps.iter().zip(results);
        let done: Vec<_> = done
            .map(|(step, result)| format!("{}: {}", step.title, result.trim()))
            .collect();
        let agents = lock(&run.agents).len();
        let (tokens, points) = (
            run.tokens.load(Ordering::Relaxed),
            lock(&run.saved).checkpoints,
        );
        let body = format!(
            "## Outcome\n\n{}\n## What changed\n\n{}\n## Stats\n\n- {agents} agents\n\
             - {points} checkpoints\n- {tokens} tokens (estimated)\n",
            bullets(&done),
            bullets(&files)
        );
        let summary = results.last().map(|result| first_line(result, 200));
        let note = Note::new("report", &run.title, &summary.unwrap_or_default())
            .with("run", &run.id.0)
            .with("project", &run.project.name)
            .with_body(body);
        let path = format!("{}/Reports/final.md", run.folders.tasks);
        let path = self.office.save(path, note).await;
        let bullets: Vec<_> = done.iter().map(|line| first_line(line, 300)).collect();
        self.card(
            run,
            MessageKind::Report,
            json!({"agent": "king", "title": run.title, "bullets": bullets, "path": path,
                "playbookable": lock(&run.saved).play.is_none(),
                "stats": [format!("{agents} agents"), format!("{} files", files.len()),
                    format!("{points} checkpoints"), format!("{tokens} tokens (est.)")]}),
        );
    }

    /// Writes down what the user was asked and what they decided, and shows who waits.
    async fn keep_decisions(self: Arc<Self>, run: Arc<Run>, over: CancellationToken) {
        let mut events = self.board.bus().subscribe();
        loop {
            let envelope = tokio::select! {
                envelope = events.recv() => envelope,
                () = over.cancelled() => return,
            };
            let envelope = match envelope {
                Ok(envelope) => envelope,
                Err(RecvError::Lagged) => continue,
                Err(RecvError::Closed) => return,
            };
            let (card, asked) = match &envelope.event {
                Event::ChatAdd(card) => (Some(card.clone()), true),
                Event::ChatPatch { id, patch } if patch.contains_key("status") => {
                    (self.board.message(id), false)
                }
                _ => continue,
            };
            let Some(card) = card else { continue };
            self.keep_decision(&run, &card, asked).await;
        }
    }

    async fn keep_decision(&self, run: &Run, card: &ChatMessage, asked: bool) {
        let text = |name: &str| {
            card.fields
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        let is_held = card.kind == MessageKind::Action;
        let is_request = matches!(card.kind, MessageKind::Approval | MessageKind::Access);
        if !(is_request || is_held) || text("group") != run.id.0 {
            return;
        }
        let agent = AgentId(text("agent").into());
        let state = if asked {
            AgentState::Waiting
        } else {
            AgentState::Working
        };
        self.board.change_agent(&agent, |agent| {
            if matches!(agent.state, AgentState::Waiting | AgentState::Working) {
                agent.state = state;
            }
        });
        let (op, path) = match is_held {
            true => (text("detail"), text("classLabel")),
            false => (text("action"), text("path")),
        };
        let line = if asked {
            let why = [text("reason"), text("justification")].concat();
            format!("{} asks to {op} `{path}`. {why}", agent.0)
        } else {
            let choice = [text("choice"), text("grant")].concat();
            format!(
                "{} for {} to {op} `{path}`. {choice}",
                text("status"),
                agent.0
            )
        };
        let title = format!("Decisions in {}", run.id.0);
        let new = Note::new("run", &title, "What you were asked, and what you decided.")
            .with_body(format!("# {title}\n\n"));
        let entry = format!("- {}  {}\n", self.time(), line.replace('\n', " "));
        let path = format!("{}/approvals.md", run.folders.run);
        self.office.append(path, new, entry).await;
        self.timeline(run, if asked { &agent.0 } else { "you" }, &line)
            .await;
    }
}

fn steps(plan: &Plan, marks: &[&str]) -> Value {
    let steps = plan.steps.iter().zip(marks);
    steps
        .map(|(step, mark)| json!({"role": step.role, "title": step.title, "state": mark}))
        .collect()
}
