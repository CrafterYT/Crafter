//! Other companies' agents in the app (build spec, section 44). They work in a copy of the
//! project, after a yes, and what they did gets into the project only after its review.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crafter_agents::{Change, Copy, KINDS, Kind, Known, Registry, Said, Tracker};
use crafter_config::Paths;
use crafter_core::board::fields;
use crafter_core::bus::EventBus;
use crafter_core::clock::{Clock, SystemClock};
use crafter_core::event::{Event, Zone};
use crafter_core::ids::{RunId, SessionId};
use crafter_core::others::OthersCommand;
use crafter_core::zones::Op;
use crafter_core::{CrafterError, ErrorClass, Result};
use crafter_launch::split_words;
use crafter_orchestration::Duty;
use crafter_permissions::{Ask, Asker, Gate, Verdict, fsops, is_secret};
use crafter_process::{Launch, Limits, Process, minimal_env};
use crafter_runtime::RuntimeEvent;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use ulid::Ulid;

use crate::output::OutputLog;

/// How often their files are looked at, while one is set up.
const LOOK: Duration = Duration::from_secs(5);
const MOST_PROCESSES: u32 = 60;
const LONGEST_LINE: u64 = 1 << 20;
const LONGEST_ANSWER: usize = 4000;
/// The task, for agents that cannot get it through their input.
const TASK_FILE: &str = "crafter-task.md";
const RULES: &str = "Work only on files in this folder, which is a copy of a project. Do not \
    commit, push, publish or send anything. End with a short summary of what you did.";

/// The work of one step of a run.
struct Work {
    copy: Copy,
    who: Asker,
    /// The changes King has seen already.
    shown: Vec<Change>,
}

type Works = HashMap<(RunId, usize), Arc<Mutex<Work>>>;

pub(crate) struct Outside {
    pub(crate) registry: Registry,
    /// Holds the copies.
    folder: PathBuf,
    trash: PathBuf,
    gate: Arc<Gate>,
    bus: Arc<EventBus>,
    log: Arc<OutputLog>,
    memory: usize,
    tracker: Mutex<Tracker>,
    works: Mutex<Works>,
    running: Mutex<HashMap<SessionId, (String, CancellationToken)>>,
    /// A yes counts for the rest of the run.
    allowed: Mutex<HashSet<(RunId, String)>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

fn broken(text: impl Into<String>) -> CrafterError {
    CrafterError::new(ErrorClass::AgentFailure, text)
}

async fn away<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let done = tokio::task::spawn_blocking(work).await;
    done.unwrap_or_else(|_| Err(CrafterError::app("Crafter failed at this.")))
}

/// How a file is shown to King and to the Reviewer.
fn shown(bytes: Option<&Vec<u8>>) -> String {
    match bytes.map(|bytes| std::str::from_utf8(bytes)) {
        None => String::new(),
        Some(Ok("")) => "(an empty file)".into(),
        Some(Ok(text)) => text.into(),
        Some(Err(_)) => "(not text)".into(),
    }
}

/// What is new since the last look, as King knows it from other agents.
fn news(before: &[Change], now: &[Change]) -> Vec<Change> {
    let old = |path: &Path| before.iter().find(|change| change.path == path);
    let mut news = Vec::new();
    for change in now {
        match old(&change.path) {
            Some(known) if known.after == change.after => {}
            Some(known) => news.push(Change {
                before: known.after.clone(),
                ..change.clone()
            }),
            None => news.push(change.clone()),
        }
    }
    // Put back to how it was.
    let undone = before
        .iter()
        .filter(|known| !now.iter().any(|one| one.path == known.path));
    news.extend(undone.map(|known| Change {
        path: known.path.clone(),
        before: known.after.clone(),
        after: known.before.clone(),
    }));
    news
}

impl Outside {
    pub(crate) fn new(
        paths: &Paths,
        gate: Arc<Gate>,
        bus: Arc<EventBus>,
        log: Arc<OutputLog>,
        memory: usize,
    ) -> (Self, Option<CrafterError>) {
        let (registry, problem) = Registry::open(paths.other_agents());
        let outside = Self {
            registry,
            folder: paths.outside(),
            trash: paths.trash(),
            gate,
            bus,
            log,
            memory,
            tracker: Mutex::default(),
            works: Mutex::default(),
            running: Mutex::default(),
            allowed: Mutex::default(),
        };
        (outside, problem)
    }

    /// The folder of a step. The name of the agent comes first, so that turning it off
    /// finds what is left.
    fn place(&self, duty: &Duty) -> PathBuf {
        let step = duty.step.unwrap_or_default();
        self.folder
            .join(format!("{}-{}-{step}", duty.role, duty.run))
    }

    pub(crate) fn start(
        self: &Arc<Self>,
        duty: Duty,
    ) -> Result<(SessionId, mpsc::Receiver<RuntimeEvent>)> {
        let kind = Kind::of(&duty.role).filter(|_| self.registry.works(&duty.role));
        let kind = kind.ok_or_else(|| broken("This agent is not set up."))?;
        let program = self.registry.program(kind.id);
        let program =
            program.ok_or_else(|| broken(format!("{} is not installed any more.", kind.label)))?;
        let session = SessionId(Ulid::generate().to_string());
        let stop = CancellationToken::new();
        lock(&self.running).insert(session.clone(), (kind.id.into(), stop.clone()));
        let (sender, receiver) = mpsc::channel(100);
        let (outside, id) = (self.clone(), session.clone());
        tokio::spawn(async move {
            let who = Asker {
                agent: duty.agent.clone(),
                role: duty.role.clone(),
                run: Some(duty.run.clone()),
            };
            let work = outside.work(kind, &program, &duty, &who, &id, &sender);
            let done = tokio::select! {
                done = work => done,
                () = stop.cancelled() => Err(broken("It was stopped.")),
            };
            outside.gate.end(&who);
            lock(&outside.running).remove(&id);
            let last = match done {
                Ok(result) => RuntimeEvent::Finished { result },
                Err(error) => RuntimeEvent::Failed {
                    class: error.class,
                    message: error.message.clone(),
                },
            };
            outside.log.event(&id, &duty.agent, &last);
            let _ = sender.send(last).await;
        });
        Ok((session, receiver))
    }

    /// Whether the session was one of these.
    pub(crate) fn stop(&self, session: &SessionId) -> bool {
        let found = lock(&self.running).get(session).map(|one| one.1.clone());
        found.inspect(CancellationToken::cancel).is_some()
    }

    async fn ask(&self, kind: &Kind, program: &Path, duty: &Duty, who: &Asker) -> Result<()> {
        let key = (duty.run.clone(), duty.role.clone());
        if lock(&self.allowed).contains(&key) {
            return Ok(());
        }
        let preview = format!(
            "Task: {}\nFolder: {}\nProgram: {}\n\nThe code of this folder goes to {}. {} works in \
             a copy, without locked folders and files that look like secrets. Not locked: \
             Crafter's zones do not hold for this program, only its own do.\n\nYour yes counts \
             for this run.",
            duty.task,
            duty.cwd.display(),
            program.display(),
            kind.company,
            kind.label
        );
        let card = json!({"class": "outbound", "classLabel": "Leaves this PC",
            "detail": format!("give work to {} ({})", kind.label, kind.company),
            "preview": preview});
        self.gate.hold(who, card).await.map_err(broken)?;
        lock(&self.allowed).insert(key);
        Ok(())
    }

    /// The copy of this step. A second round goes on in the same one.
    async fn copy(&self, duty: &Duty, who: &Asker) -> Result<Arc<Mutex<Work>>> {
        let key = (duty.run.clone(), duty.step.unwrap_or_default());
        if let Some(work) = lock(&self.works).get(&key) {
            return Ok(work.clone());
        }
        let (gate, project, place) = (self.gate.clone(), duty.cwd.clone(), self.place(duty));
        let copy = away(move || {
            let may_leave = |path: &Path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                !is_secret(&name) && gate.zone(&path.display().to_string()) != Zone::Red
            };
            let name = project.file_name().unwrap_or("project".as_ref());
            let copy = Copy::make(&project, place.join(name), &may_leave)?;
            std::fs::write(place.join("project.txt"), project.display().to_string())
                .map_err(|e| CrafterError::app("The copy was not made.").with_source(e))?;
            Ok(copy)
        });
        let work = Work {
            copy: copy.await?,
            who: who.clone(),
            shown: Vec::new(),
        };
        let work = Arc::new(Mutex::new(work));
        lock(&self.works).insert(key, work.clone());
        Ok(work)
    }

    async fn work(
        &self,
        kind: &'static Kind,
        program: &Path,
        duty: &Duty,
        who: &Asker,
        session: &SessionId,
        events: &mpsc::Sender<RuntimeEvent>,
    ) -> Result<String> {
        self.ask(kind, program, duty, who).await?;
        let work = self.copy(duty, who).await?;
        let folder = lock(&work).copy.folder.clone();
        let task = format!("{RULES}\n\n{}", duty.prompt);
        let mut process = self.launch(kind, program, &folder, &task, duty.resume.as_deref())?;
        let answer = self
            .listen(kind, &mut process, &task, duty, session, events)
            .await;
        let _ = std::fs::remove_file(folder.join(TASK_FILE));
        let answer = answer?;

        let new = away(move || {
            let mut work = lock(&work);
            let now = work.copy.changes()?;
            let new = news(&work.shown, &now);
            work.shown = now;
            Ok(new)
        });
        let new = new.await?;
        let mut strays = Vec::new();
        for (change, n) in new.into_iter().zip(1..) {
            if !duty
                .scope
                .iter()
                .any(|place| change.path.starts_with(place))
            {
                strays.push(change.path.display().to_string());
            }
            let path = change.path.display().to_string();
            let after = shown(change.after.as_ref());
            let (tool, input) = match &change.before {
                None => ("Write", json!({"file_path": path, "content": after})),
                before => (
                    "Edit",
                    json!({"file_path": path, "old_string": shown(before.as_ref()),
                        "new_string": after}),
                ),
            };
            let id = format!("change-{n}");
            let call = RuntimeEvent::ToolCall {
                id: id.clone(),
                tool: tool.into(),
                input,
            };
            self.log.event(session, &duty.agent, &call);
            let _ = events.send(call).await;
            let (ok, output) = (true, String::new());
            let _ = events
                .send(RuntimeEvent::ToolResult { id, ok, output })
                .await;
        }
        if !strays.is_empty() {
            let list = strays.join(", ");
            return Err(broken(format!(
                "It changed files that were not its task: {list}"
            )));
        }
        Ok(answer)
    }

    fn launch(
        &self,
        kind: &Kind,
        program: &Path,
        folder: &Path,
        task: &str,
        resume: Option<&str>,
    ) -> Result<Process> {
        let (mut args, needs_file) = crafter_agents::arguments(kind, folder, resume);
        if needs_file {
            std::fs::write(folder.join(TASK_FILE), task)
                .map_err(|e| broken("The task was not written.").with_source(e))?;
            args.push(format!("Read {TASK_FILE} in this folder and do what it says.").into());
        }
        if kind.program.is_empty() {
            let own = self.registry.get(kind.id).map(|known| known.command);
            args.extend(own.into_iter().flatten().skip(1).map(Into::into));
        }
        start(kind, program, args, folder, self.memory)
    }

    /// Follows its output to the end. Returns the last thing it said.
    async fn listen(
        &self,
        kind: &Kind,
        process: &mut Process,
        task: &str,
        duty: &Duty,
        session: &SessionId,
        events: &mpsc::Sender<RuntimeEvent>,
    ) -> Result<String> {
        let (input, output, errors) = process.pipes();
        let task = task.to_owned();
        tokio::spawn(async move {
            if let Some(mut input) = input {
                let _ = input.write_all(task.as_bytes()).await;
            }
        });
        let errors = tokio::spawn(end_of(errors));
        let (mut answer, mut failed) = (String::new(), None);
        let mut lines = output.map(BufReader::new);
        let mut line = Vec::new();
        while let Some(lines) = &mut lines {
            line.clear();
            let size = lines.take(LONGEST_LINE).read_until(b'\n', &mut line).await;
            if size.unwrap_or(0) == 0 {
                break;
            }
            let text = String::from_utf8_lossy(&line);
            let event = match crafter_agents::listen(kind, text.trim_end()) {
                Said::Text(text) => {
                    match kind.id {
                        // Each message is whole.
                        "codex" => answer.clone_from(&text),
                        _ => answer.push_str(&format!("{text}\n")),
                    }
                    RuntimeEvent::Text(text)
                }
                Said::Session(id) => RuntimeEvent::SessionId(id),
                Said::Tokens { input, output } => RuntimeEvent::Usage {
                    input_tokens: input,
                    output_tokens: output,
                },
                Said::Failed(reason) => {
                    failed = Some(reason);
                    continue;
                }
                Said::Nothing => continue,
            };
            self.log.event(session, &duty.agent, &event);
            let _ = events.send(event).await;
        }
        let status = process.wait().await;
        let errors = errors.await.unwrap_or_default();
        if !status.as_ref().is_ok_and(ExitStatus::success) {
            let reason = failed.unwrap_or(errors);
            let hint = "If it says that you are not signed in, sign in to it in a terminal.";
            let text = format!("{} ended with an error. {hint}\n{reason}", kind.label);
            return Err(broken(text));
        }
        let from = answer.len().saturating_sub(LONGEST_ANSWER);
        let answer = &answer[answer.ceil_char_boundary(from)..];
        Ok(match answer.trim() {
            "" => format!("{} is done. It said nothing.", kind.label),
            answer => answer.to_owned(),
        })
    }

    /// King accepted the work: now it goes into the project, by the usual rules.
    pub(crate) async fn accepted(&self, run: &RunId, step: usize) -> Result<()> {
        let key = (run.clone(), step);
        let Some(work) = lock(&self.works).get(&key).cloned() else {
            return Ok(());
        };
        let (who, changes, folder) = {
            let work = lock(&work);
            let folder = work.copy.folder.clone();
            (work.who.clone(), work.shown.clone(), folder)
        };
        if let Some(moved) = changes.iter().find(|change| !change.fits()) {
            return Err(broken(format!(
                "{} changed in the meantime. Nothing was taken over. The work is in {}.",
                moved.path.display(),
                folder.display()
            )));
        }
        // First every yes, then every change.
        let mut allowed = Vec::new();
        for change in changes {
            let op = match (&change.before, &change.after) {
                (None, _) => Op::Create,
                (_, None) => Op::Delete,
                _ => Op::Edit,
            };
            let ask = Ask {
                who: who.clone(),
                op,
                path: change.path.display().to_string(),
                base: None,
                reason: "Taking over work that was accepted".into(),
            };
            match self.gate.authorise(ask).await {
                Verdict::Allowed(place) => allowed.push((place, change.after)),
                Verdict::Denied(reason) => {
                    let path = change.path.display();
                    let text =
                        format!("{path} may not be changed: {reason} Nothing was taken over.");
                    return Err(CrafterError::new(ErrorClass::PermissionDenied, text));
                }
                Verdict::Challenged { .. } => {
                    return Err(broken("You asked something about this. Start it again."));
                }
            }
        }
        let (gate, trash) = (self.gate.clone(), self.trash.clone());
        away(move || {
            for (place, after) in allowed {
                match after {
                    Some(bytes) => fsops::write_to(&place, &bytes)?,
                    None => {
                        fsops::delete_at(&gate, &place, &who, &trash, SystemClock.now())?;
                    }
                }
            }
            Ok(())
        })
        .await?;
        lock(&self.works).remove(&key);
        let _ = std::fs::remove_dir_all(folder);
        Ok(())
    }

    /// The run is over, however it ended.
    pub(crate) fn ended(&self, run: &RunId) {
        lock(&self.works).retain(|(of, _), _| of != run);
        lock(&self.allowed).retain(|(of, _)| of != run);
    }

    /// All but `GoOn`, which is King's.
    pub(crate) fn handle(&self, command: OthersCommand) -> Result<()> {
        match command {
            OthersCommand::SetUp {
                id,
                control,
                command,
            } => self.registry.set_up(Known {
                command: split_words(&command),
                folder: None,
                id,
                control,
            })?,
            OthersCommand::TurnOff(id) => {
                self.registry.turn_off(&id)?;
                for (kind, stop) in lock(&self.running).values() {
                    if *kind == id {
                        stop.cancel();
                    }
                }
                lock(&self.tracker).forget();
                let start = format!("{id}-run-");
                for entry in std::fs::read_dir(&self.folder)
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    if entry.file_name().to_string_lossy().starts_with(&start) {
                        let _ = std::fs::remove_dir_all(entry.path());
                    }
                }
            }
            OthersCommand::Test(_) | OthersCommand::GoOn { .. } => {}
        }
        self.publish();
        Ok(())
    }

    /// Whether it starts at all. It is not asked to do anything.
    pub(crate) async fn test(&self, id: &str) -> Result<()> {
        let kind = Kind::of(id).ok_or_else(|| broken("Crafter does not know this agent."))?;
        let program = self.registry.program(id);
        let program = program.ok_or_else(|| broken(format!("{} was not found.", kind.label)))?;
        std::fs::create_dir_all(&self.folder)
            .map_err(|e| broken("The test has no folder.").with_source(e))?;
        let args = vec!["--version".into()];
        let mut process = start(kind, &program, args, &self.folder, self.memory)?;
        // A program whose output nobody takes ends with an error.
        let (input, _output, _errors) = process.pipes();
        drop(input);
        let ended = tokio::time::timeout(Duration::from_secs(20), process.wait()).await;
        match ended {
            Ok(Ok(status)) if status.success() => Ok(()),
            Ok(_) => Err(broken(format!("{} does not start.", kind.label))),
            Err(_) => {
                process.stop(Duration::ZERO).await;
                Err(broken(format!("{} does not answer.", kind.label)))
            }
        }
    }

    /// The project of a session that has ended, if Crafter may go on with it.
    pub(crate) fn go_on(&self, agent: &str, session: &str) -> Result<PathBuf> {
        let kind = Kind::of(agent).filter(|_| self.registry.works(agent));
        let kind = kind.ok_or_else(|| broken("Crafter may only watch this agent."))?;
        let folder = self.registry.get(agent).and_then(|own| own.sessions());
        let talks = folder.map(|folder| lock(&self.tracker).look(kind, &folder));
        let talk = talks.into_iter().flatten().find(|talk| talk.id == session);
        let talk = talk.ok_or_else(|| broken("This session is not there any more."))?;
        if !talk.may_go_on(SystemClock.now()) {
            let text = "It may still be open somewhere else. Close it there, and try again in \
                a few minutes.";
            return Err(broken(text));
        }
        match self.project_of(&talk.project) {
            project if project.is_absolute() => Ok(project),
            _ => Err(broken("Crafter does not know the folder of this session.")),
        }
    }

    /// A session in one of our copies belongs to the project itself.
    fn project_of(&self, cwd: &str) -> PathBuf {
        let cwd = PathBuf::from(cwd);
        let own = cwd.parent().filter(|_| cwd.starts_with(&self.folder));
        let own = own.and_then(|own| std::fs::read_to_string(own.join("project.txt")).ok());
        own.map_or(cwd, PathBuf::from)
    }

    pub(crate) fn publish(&self) {
        let now = SystemClock.now();
        let known = self.registry.all();
        let (mut agents, mut sessions) = (Vec::new(), Vec::new());
        for kind in &KINDS {
            let own = known.iter().find(|known| known.id == kind.id);
            let status = match (kind.supported, own) {
                (false, _) => "Not supported yet",
                (_, None) => "Not set up",
                (_, Some(own)) if own.control => "On",
                _ => "Watching",
            };
            agents.push(
                json!({"id": kind.id, "label": kind.label, "company": kind.company,
                "status": status, "install": kind.install, "terms": kind.terms,
                "program": kind.program, "on": own.is_some(),
                "control": own.is_some_and(|own| own.control),
                "command": own.map(|own| own.command.join(" ")).unwrap_or_default()}),
            );
            let Some(folder) = own.and_then(Known::sessions) else {
                continue;
            };
            let control = own.is_some_and(|own| own.control);
            for talk in lock(&self.tracker).look(kind, &folder) {
                let project = self.project_of(&talk.project);
                let name = project.file_name().unwrap_or_default().to_string_lossy();
                sessions.push(json!({"id": talk.id, "agent": kind.id, "label": kind.label,
                    "project": name, "task": talk.task, "state": talk.state,
                    "last": talk.last, "model": talk.model, "tokens": talk.tokens,
                    "odd": talk.odd, "ours": Path::new(&talk.project).starts_with(&self.folder),
                    "goOn": control && talk.may_go_on(now)}));
            }
        }
        let page = json!({"otherAgents": agents, "otherSessions": sessions});
        self.bus.publish(None, Event::StateLoad(fields(page)));
    }

    /// Nothing happens here while all of them are off.
    pub(crate) async fn watch(self: Arc<Self>, stop: CancellationToken) {
        loop {
            tokio::select! {
                () = tokio::time::sleep(LOOK) => {}
                () = stop.cancelled() => return,
            }
            if !self.registry.all().is_empty() {
                let outside = self.clone();
                let _ = tokio::task::spawn_blocking(move || outside.publish()).await;
            }
        }
    }
}

fn start(
    kind: &Kind,
    program: &Path,
    args: Vec<std::ffi::OsString>,
    cwd: &Path,
    memory: usize,
) -> Result<Process> {
    // No token of Crafter, and nothing about Claude.
    let mut env = minimal_env();
    let own = kind.variables().iter();
    env.extend(own.filter_map(|name| Some(((*name).to_owned(), std::env::var_os(name)?))));
    let launch = Launch {
        program: program.to_owned(),
        args,
        cwd: cwd.to_owned(),
        env,
        limits: Limits {
            memory: Some(memory),
            processes: Some(MOST_PROCESSES),
        },
        low_priority: false,
    };
    let started = launch.start();
    started.map_err(|e| broken(format!("{} does not start.", kind.label)).with_source(e))
}

/// The end of what a program complained about.
async fn end_of(errors: Option<impl AsyncRead + Unpin>) -> String {
    let mut all = Vec::new();
    if let Some(errors) = errors {
        let mut lines = BufReader::new(errors);
        let mut line = Vec::new();
        while let Ok(1..) = (&mut lines)
            .take(LONGEST_LINE)
            .read_until(b'\n', &mut line)
            .await
        {
            all.append(&mut line);
            let extra = all.len().saturating_sub(2000);
            all.drain(..extra);
        }
    }
    String::from_utf8_lossy(&all).trim().to_owned()
}
