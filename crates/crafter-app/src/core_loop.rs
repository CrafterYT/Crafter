//! Receives commands from the GUI, one at a time, and answers each of them.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crafter_config::{Pc, load_settings, set_setting};
use crafter_core::board::{Board, fields};
use crafter_core::bus::{EventBus, Subscription};
use crafter_core::clock::{Clock, SystemClock};
use crafter_core::connect::ConnectCommand;
use crafter_core::event::{Event, Health, HealthLevel, MessageKind, Target};
use crafter_core::facade::{Command, Control, Reply, UiFacade};
use crafter_core::ids::{AgentId, SessionId};
use crafter_core::launch::LaunchCommand;
use crafter_core::money::{self, has_card_number};
use crafter_core::others::OthersCommand;
use crafter_core::preferences::Preference;
use crafter_core::terminal::{Terminal, TerminalCommand};
use crafter_core::vault::{Answer, Query, VaultCommand};
use crafter_core::{CrafterError, ErrorClass, Result};
use crafter_herald::{Herald, Instant, Proposal, app_to_open, asked, parse, phrase};
use crafter_launch::{Launchpad, Outcome, Work};
use crafter_memory::{Memory, Note, slug};
use crafter_orchestration::{King, Play};
use crafter_pc::{App, Assistant, assistant};
use crafter_permissions::Gate;
use jiff::tz::TimeZone;
use serde_json::json;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::blueprint::Blueprint;
use crate::claude::Status;
use crate::comforts::Comforts;
use crate::daily::Daily;
use crate::extensions::Extensions;
use crate::lanes::Lanes;
use crate::office::Desk;
use crate::output::OutputLog;
use crate::outside::Outside;
use crate::sessions::{Sessions, no_claude};
use crate::sheet;
use crate::terminals::Terminals;
use crate::vault::Vault;
use crate::wires::Wires;
use crate::zones;

pub(crate) struct Request {
    command: Command,
    reply: oneshot::Sender<Result<()>>,
}

pub(crate) struct AppFacade {
    pub(crate) commands: mpsc::Sender<Request>,
    pub(crate) bus: Arc<EventBus>,
    pub(crate) vault: Arc<Vault>,
    pub(crate) gate: Arc<Gate>,
    pub(crate) terminals: Arc<Terminals>,
    /// One folder for each session.
    pub(crate) logs: PathBuf,
    pub(crate) workers: tokio::runtime::Handle,
}

impl UiFacade for AppFacade {
    fn send(&self, command: Command) -> Reply {
        let (reply, receiver) = oneshot::channel();
        if let Err(refused) = self.commands.try_send(Request { command, reply }) {
            let (error, request) = match refused {
                mpsc::error::TrySendError::Full(request) => (
                    CrafterError::new(
                        ErrorClass::ResourceExhausted,
                        "Crafter is busy. Try again in a moment.",
                    ),
                    request,
                ),
                mpsc::error::TrySendError::Closed(request) => {
                    (CrafterError::app("Crafter is closing."), request)
                }
            };
            // The receiver is still here, so this cannot fail.
            let _ = request.reply.send(Err(error));
        }
        receiver
    }

    fn ask(&self, query: Query) -> oneshot::Receiver<Result<Answer>> {
        let (reply, receiver) = oneshot::channel();
        let (vault, gate) = (self.vault.clone(), self.gate.clone());
        let logs = self.logs.clone();
        self.workers.spawn_blocking(move || {
            let _ = reply.send(match query {
                Query::Places(folder) => gate.folders(&folder).map(Answer::Places),
                Query::Place(path) => gate.look_at(&path).map(Answer::Place),
                Query::RawOutput(session) => raw_output(&logs, &session).map(Answer::Text),
                query => vault.ask(query),
            });
        });
        receiver
    }

    fn subscribe(&self) -> Subscription {
        self.bus.subscribe()
    }

    fn terminal(&self, id: &str) -> Option<Arc<dyn Terminal>> {
        self.terminals.get(id)
    }
}

/// The end of what a session wrote.
fn raw_output(logs: &Path, session: &SessionId) -> Result<String> {
    const LENGTH: u64 = 256 * 1024;
    let read = || {
        // An id is letters and digits. Anything else would be a path.
        let is_id = session.0.bytes().all(|byte| byte.is_ascii_alphanumeric());
        let name = if is_id { session.0.as_str() } else { "" };
        let mut file = std::fs::File::open(logs.join(name).join("stream.jsonl"))?;
        let start = file.metadata()?.len().saturating_sub(LENGTH);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.take(LENGTH).read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(String::from_utf8_lossy(&bytes).into_owned())
    };
    read().map_err(|e| CrafterError::app("This session has no log any more.").with_source(e))
}

/// What the rows of Settings are made of.
struct Shown {
    bus: Arc<EventBus>,
    settings: PathBuf,
    extensions: Arc<Extensions>,
    comforts: Arc<Comforts>,
    project: Option<PathBuf>,
    memory: Option<Arc<Memory>>,
}

impl Shown {
    fn memory(&self) -> Option<&Memory> {
        self.memory.as_deref()
    }

    fn publish(&self) {
        let mut rows = sheet::rows(&self.settings);
        let apps = load_settings(&self.settings).map(|settings| settings.pc.apps);
        for (name, path) in apps.unwrap_or_default() {
            rows.push(
                json!({"page": "pc", "kind": "danger", "id": format!("app-remove:{name}"),
                "name": name, "note": path, "value": "Remove"}),
            );
        }
        rows.push(
            json!({"page": "pc", "kind": "field", "id": "app-add", "name": "Another app",
            "note": "A name of yours and its program, such as: music = C:\\Apps\\Player.exe"}),
        );
        rows.extend(self.comforts.rows());
        rows.extend(self.extensions.rows(self.project.as_deref(), self.memory()));
        let sheet = json!({"sheet": rows, "assistant": sheet::assistant(&self.settings)});
        self.bus.publish(None, Event::StateLoad(fields(sheet)));
    }
}

/// What the commands work on.
pub(crate) struct Core {
    pub(crate) bus: Arc<EventBus>,
    pub(crate) settings: PathBuf,
    pub(crate) launchpad: Launchpad,
    pub(crate) board: Arc<Board>,
    pub(crate) lanes: Arc<Lanes>,
    pub(crate) herald: Herald,
    pub(crate) king: King,
    pub(crate) desk: Arc<Desk>,
    pub(crate) blueprint: Arc<Blueprint>,
    pub(crate) daily: Arc<Daily>,
    pub(crate) wires: Arc<Wires>,
    pub(crate) outside: Arc<Outside>,
    pub(crate) extensions: Arc<Extensions>,
    pub(crate) comforts: Arc<Comforts>,
    pub(crate) vault: Arc<Vault>,
    pub(crate) gate: Arc<Gate>,
    pub(crate) terminals: Arc<Terminals>,
    pub(crate) output: Arc<OutputLog>,
    /// `None` if Claude Code is not installed.
    pub(crate) sessions: Option<Arc<Sessions>>,
    pub(crate) runtime: Arc<Mutex<Status>>,
    pub(crate) stop_grace: Duration,
    /// What the user should know about, such as a file that cannot be read.
    pub(crate) problem: Option<String>,
    pub(crate) halted: bool,
    /// An empty folder.
    pub(crate) scratch: PathBuf,
    /// Where the Hand works.
    pub(crate) hand: PathBuf,
}

const HAND_OFF: &str = "The Hand is off. Switch it on in Settings, PC and browser.";

fn app_named(pc: &Pc, name: &str) -> Option<App> {
    crafter_pc::find(&crafter_pc::apps(&pc.apps), name).cloned()
}

fn open_app(app: &App, board: &Board) -> Result<()> {
    crafter_pc::open(app)?;
    let text = format!("Opened {}.", app.name);
    board.add(MessageKind::Text, json!({"agent": "hand", "text": text}));
    Ok(())
}

impl Core {
    pub(crate) async fn run(
        mut self,
        mut commands: mpsc::Receiver<Request>,
        stop: CancellationToken,
    ) {
        zones::end_grants_in_time(&self.gate);
        loop {
            let request = tokio::select! {
                biased;
                () = stop.cancelled() => return,
                request = commands.recv() => match request {
                    Some(request) => request,
                    None => return,
                },
            };
            // The GUI may have stopped waiting for the answer.
            match self.handle(request.command) {
                Ok(Some(work)) => drop(tokio::task::spawn_blocking(move || {
                    let _ = request.reply.send(work());
                })),
                done => {
                    let _ = request.reply.send(done.map(drop));
                }
            }
        }
    }

    /// Anything that may take a while is returned, so that Stop is never kept waiting.
    fn handle(&mut self, command: Command) -> Result<Option<Work>> {
        match command {
            Command::Halt | Command::Resume => {
                let halt = command == Command::Halt;
                if !halt && !self.halted {
                    // Nothing was stopped, but it may be paused.
                    let _ = self.king.control(&AgentId("king".into()), Control::Resume);
                }
                if self.halted != halt {
                    self.halted = halt;
                    if halt {
                        self.king.stop();
                    }
                    self.halt_sessions(halt);
                    self.board.halt(halt);
                    tracing::info!(halted = halt, "halt changed");
                }
            }
            Command::LoadState => {
                let mut state = self.launchpad.state();
                self.board.load(&mut state);
                self.lanes.load(&mut state);
                state.insert("shells".into(), self.terminals.shells().into());
                self.bus.publish(None, Event::StateLoad(state));
                self.lanes.publish_all();
                let vault = self.vault.status();
                self.bus.publish(None, Event::VaultStatus(vault));
                let zones = self.gate.zones();
                self.bus.publish(None, Event::ZonesStatus(zones));
                let runtime = self.runtime.lock().unwrap_or_else(PoisonError::into_inner);
                self.bus.publish(None, runtime.event());
                drop(runtime);
                self.terminals.publish();
                self.refresh();
                if let Some(message) = &self.problem {
                    let health = Health {
                        level: HealthLevel::Warn,
                        message: message.clone(),
                        details: None,
                    };
                    self.bus.publish(None, Event::AppHealth(health));
                }
            }
            Command::SetPreference(preference) => save_preference(&self.settings, preference)?,
            Command::Launch(LaunchCommand::Pressed(owner)) if owner == "stop-hand" => {
                self.king.stop_role("hand");
            }
            Command::Launch(command) => {
                let Outcome { events, work } = self.launchpad.handle(command)?;
                self.desk.open(self.launchpad.project().map(Path::new));
                for mut event in events {
                    zones::add_zone(&self.gate, &mut event);
                    self.bus.publish(None, event);
                }
                return Ok(work);
            }
            Command::Sheet { id, value } if Extensions::knows(&id) || Comforts::knows(&id) => {
                let (shown, workers) = (self.shown(), tokio::runtime::Handle::current());
                return Ok(Some(Box::new(move || {
                    let (project, memory) = (shown.project.as_deref(), shown.memory());
                    let done = match Comforts::knows(&id) {
                        true => shown.comforts.act(&id, &value, memory),
                        false => {
                            let act = shown.extensions.act(&id, &value, project, memory);
                            workers.block_on(act)
                        }
                    };
                    shown.publish();
                    done
                })));
            }
            Command::Sheet { id, value } => {
                self.sheet(&id, &value)?;
                self.show_sheet();
            }
            Command::Others(OthersCommand::Test(id)) => {
                let (outside, workers) = (self.outside.clone(), tokio::runtime::Handle::current());
                return Ok(Some(Box::new(move || workers.block_on(outside.test(&id)))));
            }
            Command::Others(OthersCommand::GoOn {
                agent,
                session,
                text,
            }) => {
                if self.halted {
                    return Err(CrafterError::app("All work is stopped. Resume first."));
                }
                let (outside, king) = (self.outside.clone(), self.king.clone());
                return Ok(Some(Box::new(move || {
                    let project = outside.go_on(&agent, &session)?;
                    let mut play = Play::task(&agent, &text, Some(project));
                    play.session = Some(session);
                    king.play(play)
                })));
            }
            Command::Others(command) => {
                let outside = self.outside.clone();
                return Ok(Some(Box::new(move || outside.handle(command))));
            }
            Command::Connect(ConnectCommand::Look(id)) => {
                let sessions = self.sessions.clone().ok_or_else(no_claude)?;
                let (cwd, workers) = (self.scratch.clone(), tokio::runtime::Handle::current());
                return Ok(Some(Box::new(move || {
                    workers.block_on(sessions.look(&id, cwd))
                })));
            }
            Command::Connect(command) => {
                let wires = self.wires.clone();
                return Ok(Some(Box::new(move || wires.handle(command))));
            }
            Command::Zones(command) => {
                let (gate, vault) = (self.gate.clone(), self.vault.clone());
                return Ok(Some(Box::new(move || {
                    gate.handle(command)?;
                    vault.mirror(&gate.zones());
                    Ok(())
                })));
            }
            Command::Terminal(command) => match command {
                TerminalCommand::Open(kind) => {
                    let terminals = self.terminals.clone();
                    let project = self.launchpad.project().map(str::to_owned);
                    return Ok(Some(Box::new(move || {
                        terminals.open(kind, project.as_deref())
                    })));
                }
                TerminalCommand::Close(id) => self.terminals.close(&id),
                TerminalCommand::Watch(on) => self.output.watch(on),
                TerminalCommand::SaveOutput(path) => {
                    let output = self.output.clone();
                    return Ok(Some(Box::new(move || output.save(&path))));
                }
            },
            Command::DecideApproval { id, decision } => {
                self.gate.answer(&id, decision)?;
                zones::end_grants_in_time(&self.gate);
                let (gate, vault) = (self.gate.clone(), self.vault.clone());
                return Ok(Some(Box::new(move || {
                    vault.mirror(&gate.zones());
                    Ok(())
                })));
            }
            Command::ChallengeRequest { id, text } => self.gate.challenge(&id, &text)?,
            Command::Vault(command) => {
                let (gate, vault) = (self.gate.clone(), self.vault.clone());
                return Ok(Some(Box::new(move || match command {
                    VaultCommand::Connect { path, adopt } => {
                        vault.connect(&path, adopt)?;
                        gate.lock_always(&vault.marker());
                        vault.mirror(&gate.zones());
                        Ok(())
                    }
                    VaultCommand::RebuildIndex => vault.rebuild(),
                })));
            }
            Command::SendMessage {
                text,
                target: Target::Herald,
            } => match phrase(&text) {
                Some(command) => return self.instant(command),
                None => return self.say(text),
            },
            Command::SendMessage {
                text,
                target: Target::Hive,
            } => self.to_hive(&text)?,
            Command::RunCommand(text) => {
                let command = parse(&text).map_err(CrafterError::app)?;
                return self.instant(command);
            }
            Command::CardAction { id, action } if Blueprint::owns(&id.0) => {
                let (blueprint, king) = (self.blueprint.clone(), self.king.clone());
                return Ok(Some(Box::new(move || {
                    match blueprint.act(&id.0, &action)? {
                        Some(order) => king.order(&order, &order),
                        None => Ok(()),
                    }
                })));
            }
            Command::CardAction { id, action } if action == "save-playbook" => {
                let card = self.board.message(&id);
                let run =
                    card.and_then(|card| Some(card.fields.get("group")?.as_str()?.to_owned()));
                let (blueprint, board) = (self.blueprint.clone(), self.board.clone());
                let bus = self.bus.clone();
                return Ok(Some(Box::new(move || {
                    let note = blueprint.save_playbook(&run.unwrap_or_default())?;
                    board.patch(&id, json!({"playbookable": false}));
                    bus.publish(None, Event::AppOpen { note });
                    Ok(())
                })));
            }
            Command::CardAction { id, action } => {
                if let Some(done) = self.daily.act(&id.0, &action) {
                    return done.map(|()| None);
                }
                if let Some(done) = self.king.act(&id, &action) {
                    if let Some(note) = done? {
                        self.bus.publish(None, Event::AppOpen { note });
                    }
                    return Ok(None);
                }
                let (herald, bus) = (self.herald.clone(), self.bus.clone());
                let (blueprint, daily) = (self.blueprint.clone(), self.daily.clone());
                let king = self.king.clone();
                let workers = tokio::runtime::Handle::current();
                return Ok(Some(Box::new(move || {
                    match workers.block_on(herald.act(&id, &action))? {
                        None => {}
                        Some(Proposal::Note(note)) => {
                            bus.publish(None, Event::AppOpen { note });
                        }
                        Some(Proposal::Forget { section, text }) => {
                            blueprint.forget(&section, &text)?;
                        }
                        Some(Proposal::Remind { when, text }) => {
                            daily.remind(&format!("{when} {text}"))?;
                        }
                        Some(Proposal::Playbook(name)) => {
                            king.play(blueprint.play(&name, &BTreeMap::new())?)?;
                        }
                        Some(Proposal::Handoff(_)) => {}
                    }
                    Ok(())
                })));
            }
            Command::SetDefaultModel { target, model } => self.lanes.set_model(target, model)?,
            Command::SetDefaultEffort { target, effort } => {
                self.lanes.set_effort(target, effort)?;
            }
            Command::SetAgentModel { agent, model } => self.lanes.set_agent(&agent.0, model)?,
            Command::AgentControl { agent, control } => self.king.control(&agent, control)?,
            Command::TaskControl { control, .. } => {
                self.king.control(&AgentId("king".into()), control)?;
            }
            Command::SetGateway(on) => {
                self.lanes.set_gateway(on)?;
                self.vault.withhold(on);
                let mut status = self.runtime.lock().unwrap_or_else(PoisonError::into_inner);
                status.set_gateway(on);
                self.bus.publish(None, status.event());
            }
            Command::CheckModel(model) => {
                let sessions = self.sessions.clone().ok_or_else(no_claude)?;
                let (cwd, workers) = (self.scratch.clone(), tokio::runtime::Handle::current());
                return Ok(Some(Box::new(move || {
                    workers.block_on(sessions.check(model, cwd))
                })));
            }
            Command::SetPrivateMode(on) => self.lanes.set_private(on)?,
            Command::PauseJournal(on) => self.daily.pause(on)?,
            Command::AddFact { section, text } => {
                let blueprint = self.blueprint.clone();
                return Ok(Some(Box::new(move || blueprint.add_fact(&section, &text))));
            }
            Command::Play { playbook, values } => {
                return self.play(playbook, values.into_iter().collect());
            }
            Command::AddJob { ask, at, days } => self.daily.add_job(&ask, &at, &days)?,
        }
        Ok(None)
    }

    /// Reads what the pages about the user show, which takes a moment.
    fn sheet(&self, id: &str, value: &str) -> Result<()> {
        let (kind, name) = id.split_once(':').unwrap_or((id, ""));
        let live = match kind {
            "set" => sheet::set(&self.settings, name, value)?,
            "app-add" => {
                let (name, path) = value.split_once('=').ok_or_else(|| {
                    CrafterError::app("Write it like this: music = C:\\Apps\\Player.exe")
                })?;
                let path = path.trim().trim_matches('"');
                if !Path::new(path).is_absolute() || !Path::new(path).is_file() {
                    return Err(CrafterError::app(format!("There is no program {path}.")));
                }
                self.change_apps(|apps| {
                    apps.insert(name.trim().to_owned(), path.to_owned());
                })?;
                true
            }
            "app-remove" => {
                self.change_apps(|apps| {
                    apps.remove(name);
                })?;
                true
            }
            _ => return Err(CrafterError::app("There is no such setting.")),
        };
        if live {
            let settings = load_settings(&self.settings)?;
            self.wires.learn(&settings);
            if let Some(sessions) = &self.sessions {
                sessions.learn(&settings);
            }
        }
        Ok(())
    }

    fn change_apps(&self, change: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<()> {
        let mut apps = load_settings(&self.settings)?.pc.apps;
        change(&mut apps);
        let apps: toml_edit::InlineTable = apps.into_iter().collect();
        set_setting(&self.settings, ["pc", "apps"], apps).map(drop)
    }

    fn shown(&self) -> Shown {
        Shown {
            bus: self.bus.clone(),
            settings: self.settings.clone(),
            extensions: self.extensions.clone(),
            comforts: self.comforts.clone(),
            project: self.launchpad.project().map(PathBuf::from),
            memory: self.vault.memory(),
        }
    }

    fn show_sheet(&self) {
        let shown = self.shown();
        tokio::task::spawn_blocking(move || shown.publish());
    }

    fn refresh(&self) {
        self.show_sheet();
        let (blueprint, daily) = (self.blueprint.clone(), self.daily.clone());
        let (wires, outside) = (self.wires.clone(), self.outside.clone());
        tokio::task::spawn_blocking(move || {
            wires.publish();
            outside.publish();
            blueprint.publish();
            daily.publish();
        });
    }

    fn play(&self, name: String, values: BTreeMap<String, String>) -> Result<Option<Work>> {
        if self.halted {
            return Err(CrafterError::app("All work is stopped. Resume first."));
        }
        let (blueprint, king) = (self.blueprint.clone(), self.king.clone());
        Ok(Some(Box::new(move || {
            king.play(blueprint.play(&name, &values)?)
        })))
    }

    /// "Open Spotify" needs no model, if there is an app of exactly this name.
    fn say(&self, text: String) -> Result<Option<Work>> {
        let known = |(who, prompt)| Some((assistant(who)?, prompt));
        if let Some((who, prompt)) = asked(&text).and_then(known) {
            return self.ask(who, prompt.to_owned(), &text);
        }
        let name = app_to_open(&text).filter(|_| !self.halted);
        let pc = name.and_then(|_| Some(load_settings(&self.settings).ok()?.pc));
        let pc = pc.filter(|pc| pc.hand);
        let (Some(name), Some(pc)) = (name.map(str::to_owned), pc) else {
            self.herald.say(text.trim());
            return Ok(None);
        };
        let (herald, board) = (self.herald.clone(), self.board.clone());
        Ok(Some(Box::new(move || {
            match app_named(&pc, &name).filter(|app| app.name.eq_ignore_ascii_case(&name)) {
                Some(app) => {
                    board.add(MessageKind::User, json!({"text": text.trim()}));
                    open_app(&app, &board)
                }
                None => {
                    herald.say(text.trim());
                    Ok(())
                }
            }
        })))
    }

    /// Writes a prompt into the app of another assistant.
    fn ask(&self, who: &'static Assistant, prompt: String, text: &str) -> Result<Option<Work>> {
        if self.halted {
            return Err(CrafterError::app("All work is stopped. Resume first."));
        }
        let pc = load_settings(&self.settings)?.pc;
        if !pc.hand {
            return Err(CrafterError::app(HAND_OFF));
        }
        if has_card_number(&prompt) {
            return Err(CrafterError::app(money::NO));
        }
        let user = json!({"text": text.trim(), "to": "hive"});
        self.board.add(MessageKind::User, user);
        let board = self.board.clone();
        Ok(Some(Box::new(move || {
            let name = who.name;
            who.ask(&crafter_pc::apps(&pc.apps), &prompt, pc.press_enter)?;
            let text = match (prompt.is_empty(), pc.press_enter) {
                (true, _) => format!("Opened {name}."),
                (_, false) => format!("Your prompt is in {name}. Press Enter there to send it."),
                (_, true) => format!("Sent to {name}. The answer is in its window."),
            };
            board.add(MessageKind::Text, json!({"agent": "hand", "text": text}));
            Ok(())
        })))
    }

    fn to_hive(&self, text: &str) -> Result<()> {
        if self.halted {
            return Err(CrafterError::app("All work is stopped. Resume first."));
        }
        self.king.order(text, text)?;
        let card = json!({"text": text.trim(), "to": "hive"});
        self.board.add(MessageKind::User, card);
        Ok(())
    }

    /// What the user typed as a command. No model takes part.
    fn instant(&self, command: Instant) -> Result<Option<Work>> {
        match command {
            Instant::Status => {
                let text = self.board.snapshot(4000);
                let card = json!({"agent": "herald", "text": text});
                self.board.add(MessageKind::Status, card);
            }
            Instant::Hive(text) => self.to_hive(&text)?,
            Instant::Hand(text) => {
                if self.halted {
                    return Err(CrafterError::app("All work is stopped. Resume first."));
                }
                std::fs::create_dir_all(&self.hand).map_err(|e| {
                    CrafterError::app("The Hand has no folder to work in.").with_source(e)
                })?;
                let pc = load_settings(&self.settings)?.pc;
                let name = app_to_open(&text).map(str::to_owned);
                if name.is_some() && !pc.hand {
                    return Err(CrafterError::app(HAND_OFF));
                }
                let (king, board) = (self.king.clone(), self.board.clone());
                let hand = self.hand.clone();
                return Ok(Some(Box::new(move || {
                    let card = json!({"text": text.trim(), "to": "hive"});
                    board.add(MessageKind::User, card);
                    match name.and_then(|name| app_named(&pc, &name)) {
                        Some(app) => open_app(&app, &board),
                        None => king.play(Play::task("hand", &text, Some(hand))),
                    }
                })));
            }
            Instant::Ask(who, prompt) => {
                let known = assistant(&who).ok_or_else(|| {
                    CrafterError::app(
                        "Crafter can ask chatgpt and claude, such as /ask chatgpt draw a cat.",
                    )
                })?;
                let text = format!("Ask {}: {prompt}", known.name);
                return self.ask(known, prompt, text.trim_end_matches([':', ' ']));
            }
            Instant::Agent(id, text) => {
                if self.halted {
                    return Err(CrafterError::app("All work is stopped. Resume first."));
                }
                if !self.outside.registry.works(&id) {
                    let text = format!("{id} is not set up for work. Open Other agents.");
                    return Err(CrafterError::app(text));
                }
                self.king.play(Play::task(&id, &text, None))?;
                let card = json!({"text": text.trim(), "to": "hive"});
                self.board.add(MessageKind::User, card);
            }
            Instant::Private(on) => {
                let on = on.unwrap_or(!self.lanes.is_private());
                self.lanes.set_private(on)?;
            }
            Instant::Open(note) => {
                self.bus.publish(None, Event::AppOpen { note });
            }
            Instant::Note(text) => {
                let (vault, board) = (self.vault.clone(), self.board.clone());
                let blueprint = self.blueprint.clone();
                return Ok(Some(Box::new(move || {
                    let path = capture(&vault, &text)?;
                    blueprint.publish();
                    let said = format!("Saved in your notes: `{path}`");
                    board.add(MessageKind::Text, json!({"agent": "herald", "text": said}));
                    Ok(())
                })));
            }
            Instant::Help => {
                let text = "Ask me anything about your notes, your folders or the hive. \
                    Type `/` for commands: `/status` shows what runs, `/note` keeps a thought, \
                    `/open` opens a note, `/remind` reminds you, `/play` starts a playbook, \
                    `/ask chatgpt` writes your prompt into ChatGPT, \
                    `/brief` shows the brief of the day, `/private` switches private mode and \
                    `/stop` stops all work.";
                let card = json!({"agent": "herald", "text": text});
                self.board.add(MessageKind::Text, card);
            }
            Instant::Pause => {
                self.king.control(&AgentId("king".into()), Control::Pause)?;
            }
            Instant::Play(text) => {
                let (name, values) = played(&text);
                return self.play(name, values);
            }
            Instant::Remind(text) => {
                let said = self.daily.remind(&text)?;
                self.board
                    .add(MessageKind::Text, json!({"agent": "herald", "text": said}));
            }
            Instant::Brief => {
                let text = self.daily.show_brief();
                self.board
                    .add(MessageKind::Text, json!({"agent": "herald", "text": text}));
            }
        }
        Ok(None)
    }

    /// The hook refuses everything at once. Ending the sessions takes a little longer.
    fn halt_sessions(&self, halt: bool) {
        let Some(sessions) = self.sessions.clone() else {
            return;
        };
        sessions.halt(halt);
        if halt {
            let grace = self.stop_grace;
            tokio::spawn(async move { sessions.stop_all(grace).await });
        }
    }
}

/// Splits "exam-pack course=HUM121 topic=The sea" into the name and the values.
fn played(text: &str) -> (String, BTreeMap<String, String>) {
    let (mut name, mut values) = (Vec::new(), Vec::<(&str, String)>::new());
    for word in text.split_whitespace() {
        match (word.split_once('='), values.last_mut()) {
            (Some((key, value)), _) if !key.is_empty() => values.push((key, value.into())),
            (_, Some((_, value))) => {
                value.push(' ');
                value.push_str(word);
            }
            _ => name.push(word),
        }
    }
    let values = values
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value));
    (name.join(" "), values.collect())
}

/// Keeps a thought in the inbox of the vault.
fn capture(vault: &Vault, text: &str) -> Result<String> {
    let memory = vault.memory();
    let memory = memory.ok_or_else(|| CrafterError::app("Connect a vault first."))?;
    let title: String = text
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(80)
        .collect();
    let now = SystemClock.now().to_zoned_datetime(TimeZone::system());
    let name = format!(
        "05-Inbox/Captures/{}-{}.md",
        now.strftime("%Y-%m-%d-%H%M%S"),
        slug(&title)
    );
    let path = memory.path(&name);
    let note = Note::new("capture", &title, "Written down with /note.").with_body(text);
    memory.save(&path, &note)?;
    Ok(path)
}

fn spot(at: [i32; 2]) -> toml_edit::Value {
    let numbers: toml_edit::Array = at.into_iter().map(i64::from).collect();
    numbers.into()
}

fn save_preference(settings: &Path, preference: Preference) -> Result<()> {
    let save = |name, value: toml_edit::Value| set_setting(settings, ["ui", name], value).map(drop);
    match preference {
        Preference::Theme(theme) => save("theme", theme.id().into()),
        Preference::Accent(accent) => save("accent", accent.id().into()),
        Preference::SidebarOpen(open) => save("sidebar_open", open.into()),
        Preference::ChatTerminal(open) => save("chat_terminal", open.into()),
        Preference::OrbTier(tier) => save("orb_tier", tier.id().into()),
        Preference::OrbMeasured(tier) => save("orb_measured", tier.id().into()),
        Preference::OrbBehind(percent) => save("orb_behind", i64::from(percent).into()),
        Preference::ReducedMotion(on) => save("reduced_motion", on.into()),
        Preference::Window {
            width,
            height,
            maximized,
            at,
        } => {
            save("window_width", i64::from(width).into())?;
            save("window_height", i64::from(height).into())?;
            save("window_maximized", maximized.into())?;
            save("window_at", spot(at))
        }
        Preference::FloatingOrb(on) => save("floating_orb", on.into()),
        Preference::FloatingSize(size) => save("floating_size", i64::from(size).into()),
        Preference::FloatingHides(on) => save("floating_hides", on.into()),
        Preference::FloatingAt(at) => save("floating_at", spot(at)),
        Preference::Tray(on) => save("tray", on.into()),
        Preference::KeepRunning(on) => save("keep_running", on.into()),
        Preference::TrayExplained => save("tray_explained", true.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crafter_config::Paths;
    use crafter_core::clock::SystemClock;
    use crafter_core::event::Target;
    use crafter_core::preferences::{Accent, OrbTier, ThemeChoice, UiPreferences};
    use crafter_launch::WindowsDesktop;

    /// The folder with the files exists as long as the last value.
    fn facade(queue: usize) -> (AppFacade, mpsc::Receiver<Request>, tempfile::TempDir) {
        let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 16));
        let (commands, receiver) = mpsc::channel(queue);
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let settings = load_settings(&paths.settings()).unwrap();
        let facade = AppFacade {
            vault: Arc::new(Vault::start(&settings, &paths, bus.clone())),
            gate: Arc::new(zones::open(&paths, Arc::new(Board::new(bus.clone())))),
            terminals: Arc::new(Terminals::new(bus.clone(), 100, None, Default::default())),
            logs: paths.sessions(),
            workers: tokio::runtime::Handle::current(),
            commands,
            bus,
        };
        (facade, receiver, dir)
    }

    fn start(facade: &AppFacade, receiver: mpsc::Receiver<Request>, dir: &tempfile::TempDir) {
        let paths = Paths::under(dir.path());
        let desktop = WindowsDesktop {
            run: Box::new(|_, _, _| Ok(())),
            set_hotkey: Box::new(|_, _| Ok(())),
        };
        let settings = load_settings(&paths.settings()).unwrap();
        let board = Arc::new(Board::new(facade.bus.clone()));
        let models = crafter_config::load_models(&paths.models()).unwrap();
        let lanes = Lanes::new(
            facade.bus.clone(),
            &settings,
            paths.settings(),
            models,
            Default::default(),
        );
        let lanes = Arc::new(lanes);
        std::fs::create_dir_all(&paths.state).unwrap();
        let blueprint = Arc::new(Blueprint::new(&settings, &paths, &facade.vault, &[]));
        let parts = (&board, &facade.vault, &lanes, &blueprint);
        let clock = Arc::new(SystemClock);
        let (daily, _) = Daily::new(&settings, &paths, parts, None, clock).unwrap();
        let output = OutputLog::new(facade.bus.clone(), Arc::default(), 100);
        let (gate, bus) = (facade.gate.clone(), facade.bus.clone());
        let (outside, _) = Outside::new(&paths, gate, bus, Arc::new(output), 1 << 30);
        let outside = Arc::new(outside);
        let desk = Arc::new(Desk {
            outside: outside.clone(),
            blueprint: blueprint.clone(),
            sessions: None,
            vault: facade.vault.clone(),
            gate: facade.gate.clone(),
            lanes: lanes.clone(),
            project: Mutex::default(),
            max_hits: 6,
            brief_tokens: 1500,
            memory_limit: 1 << 30,
            memory_floor: 0,
            stop_grace: Duration::ZERO,
        });
        let limits = crafter_orchestration::Limits {
            concurrent: 1,
            confirm_steps: 6,
            task_tokens: 1000,
            task_time: Duration::from_secs(60),
            review_lines: 15,
            review_rounds: 2,
            loops: crafter_orchestration::LoopLimits {
                max_identical: 3,
                window: 6,
                poll_budget: 5,
                max_calls_without_checkpoint: 80,
            },
            state: paths.state.join("king.json"),
        };
        let clock = Arc::new(SystemClock);
        let king = King::new(desk.clone(), board.clone(), clock, Vec::new(), limits);
        let voice = crate::voice::Voice {
            king: king.clone(),
            blueprint: blueprint.clone(),
            bus: facade.bus.clone(),
            sessions: None,
            vault: facade.vault.clone(),
            lanes: lanes.clone(),
            desk: desk.clone(),
            folder: paths.herald(),
            hand: paths.hand(),
            memory_limit: 1 << 30,
            memory_floor: 0,
            stop_grace: Duration::ZERO,
        };
        let options = crafter_herald::Options {
            keep_warm: true,
            idle_close: Duration::from_secs(600),
            state: paths.state.join("herald.json"),
        };
        let herald = Herald::new(
            Arc::new(voice),
            board.clone(),
            Arc::new(SystemClock),
            options,
        );
        let core = Core {
            bus: facade.bus.clone(),
            board,
            lanes,
            herald,
            king,
            desk,
            blueprint,
            daily: Arc::new(daily),
            outside,
            wires: Arc::new(Wires::new(&settings, &paths, facade.bus.clone()).0),
            settings: paths.settings(),
            launchpad: Launchpad::open(&paths, Arc::new(desktop)).0,
            extensions: Arc::new(Extensions::new(None, dir.path().join("skills.json"))),
            comforts: Arc::new(Comforts::new(Paths::under(dir.path()))),
            vault: facade.vault.clone(),
            gate: facade.gate.clone(),
            terminals: facade.terminals.clone(),
            output: Arc::new(OutputLog::new(facade.bus.clone(), Arc::default(), 100)),
            sessions: None,
            runtime: Arc::default(),
            stop_grace: Duration::ZERO,
            problem: None,
            scratch: dir.path().join("check"),
            hand: paths.hand(),
            halted: false,
        };
        tokio::spawn(core.run(receiver, CancellationToken::new()));
    }

    #[tokio::test]
    async fn halt_is_announced_once_and_resume_clears_it() {
        let (facade, receiver, dir) = facade(8);
        let mut events = facade.subscribe();
        start(&facade, receiver, &dir);
        for command in [Command::Halt, Command::Halt, Command::Resume] {
            facade.send(command).await.unwrap().unwrap();
        }
        let mut seen = Vec::new();
        while let Some(Ok(envelope)) = events.try_recv() {
            if matches!(envelope.event, Event::Halt { .. }) {
                seen.push(envelope.event.clone());
            }
        }
        assert_eq!(
            seen,
            [Event::Halt { halted: true }, Event::Halt { halted: false }]
        );
    }

    #[tokio::test]
    async fn the_hive_needs_an_open_folder() {
        let (facade, receiver, dir) = facade(8);
        start(&facade, receiver, &dir);
        let message = Command::SendMessage {
            text: "hi".into(),
            target: Target::Hive,
        };
        assert!(facade.send(message).await.unwrap().is_err());
    }

    #[tokio::test]
    async fn typed_commands_work_without_a_model() {
        let (facade, receiver, dir) = facade(8);
        let mut events = facade.subscribe();
        start(&facade, receiver, &dir);
        let run = |text: &str| facade.send(Command::RunCommand(text.into()));
        for text in ["/status", "/private on", "/open Search plan", "/help"] {
            run(text).await.unwrap().unwrap();
        }
        // Without a vault there is no place for a note.
        assert!(run("/note milk").await.unwrap().is_err());
        assert!(run("/fly").await.unwrap().is_err());
        let mut seen = Vec::new();
        while let Some(Ok(envelope)) = events.try_recv() {
            seen.push(match &envelope.event {
                Event::ChatAdd(message) => format!("{:?}", message.kind),
                Event::PrivateMode { on } => format!("private {on}"),
                Event::AppOpen { note } => format!("open {note}"),
                _ => continue,
            });
        }
        assert_eq!(seen, ["Status", "private true", "open Search plan", "Text"]);
        let path = Paths::under(dir.path()).settings();
        assert!(load_settings(&path).unwrap().herald.private);

        let model = |model: &str| Command::SetDefaultModel {
            target: Target::Herald,
            model: model.into(),
        };
        facade.send(model("sonnet")).await.unwrap().unwrap();
        assert!(facade.send(model("gpt")).await.unwrap().is_err());
        assert_eq!(load_settings(&path).unwrap().herald.model, "sonnet");
        facade.send(Command::LoadState).await.unwrap().unwrap();
        let mut models = Vec::new();
        while let Some(Ok(envelope)) = events.try_recv() {
            match &envelope.event {
                Event::StateLoad(state) => {
                    if !state.contains_key("messages") {
                        continue;
                    }
                    assert_eq!(state["messages"].as_array().unwrap().len(), 2);
                    assert_eq!(state["models"][0]["effort"]["Max"], "native");
                }
                Event::ModelChanged { model, .. } => models.push(model.clone()),
                _ => {}
            }
        }
        models.dedup();
        assert_eq!(models, ["sonnet"]);
    }

    #[tokio::test]
    async fn a_full_or_closed_queue_answers_instead_of_blocking() {
        let (facade, receiver, _dir) = facade(1);
        let _waiting = facade.send(Command::Halt);
        let busy = facade.send(Command::Halt).await.unwrap().unwrap_err();
        assert_eq!(busy.class, ErrorClass::ResourceExhausted);
        drop(receiver);
        let closing = facade.send(Command::Halt).await.unwrap().unwrap_err();
        assert_eq!(closing.class, ErrorClass::ApplicationFailure);
    }

    #[tokio::test]
    async fn the_window_gets_the_state_and_its_preferences_are_saved() {
        let (facade, receiver, dir) = facade(8);
        let mut events = facade.subscribe();
        start(&facade, receiver, &dir);
        let path = Paths::under(dir.path()).settings();
        facade.send(Command::LoadState).await.unwrap().unwrap();
        let loaded = events.try_recv().unwrap().unwrap();
        assert!(matches!(&loaded.event, Event::StateLoad(state) if state["halted"] == false));

        for preference in [
            Preference::Theme(ThemeChoice::System),
            Preference::Accent(Accent::Gold),
            Preference::SidebarOpen(true),
            Preference::ChatTerminal(true),
            Preference::OrbTier(OrbTier::Still),
            Preference::OrbMeasured(OrbTier::High),
            Preference::OrbBehind(30),
            Preference::ReducedMotion(true),
            Preference::Window {
                width: 1000,
                height: 700,
                maximized: true,
                at: [-1800, 40],
            },
            Preference::FloatingOrb(true),
            Preference::FloatingSize(112),
            Preference::FloatingHides(false),
            Preference::FloatingAt([5, 6]),
            Preference::Tray(true),
            Preference::KeepRunning(true),
            Preference::TrayExplained,
        ] {
            let saved = facade.send(Command::SetPreference(preference));
            saved.await.unwrap().unwrap();
        }
        let expected = UiPreferences {
            theme: ThemeChoice::System,
            accent: Accent::Gold,
            sidebar_open: true,
            chat_terminal: true,
            orb_tier: OrbTier::Still,
            orb_measured: OrbTier::High,
            orb_behind: 30,
            reduced_motion: true,
            window_width: 1000,
            window_height: 700,
            window_maximized: true,
            window_at: vec![-1800, 40],
            floating_orb: true,
            floating_size: 112,
            floating_hides: false,
            floating_at: vec![5, 6],
            tray: true,
            keep_running: true,
            tray_explained: true,
        };
        assert_eq!(load_settings(&path).unwrap().ui, expected);
        let too_bright = facade.send(Command::SetPreference(Preference::OrbBehind(31)));
        assert!(too_bright.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn a_folder_opens_locked_and_stays_after_a_reload() {
        let (facade, receiver, dir) = facade(8);
        let mut events = facade.subscribe();
        start(&facade, receiver, &dir);
        let folder = dir.path().to_str().unwrap().to_owned();
        let open =
            |path: &str| facade.send(Command::Launch(LaunchCommand::OpenFolder(path.to_owned())));
        open(&folder).await.unwrap().unwrap();
        assert!(open(r"C:\").await.unwrap().is_err());
        facade.send(Command::LoadState).await.unwrap().unwrap();
        let opened = events.try_recv().unwrap().unwrap();
        assert!(matches!(&opened.event, Event::ProjectChanged(project)
            if project["path"] == folder.as_str() && project["zone"] == "red"));
        let loaded = events.try_recv().unwrap().unwrap();
        assert!(matches!(&loaded.event, Event::StateLoad(state)
            if state["project"] == folder.as_str() && state["recents"][0] == folder.as_str()));
    }

    #[tokio::test]
    async fn a_vault_is_connected_searched_and_remembered() {
        let (facade, receiver, dir) = facade(8);
        let mut events = facade.subscribe();
        start(&facade, receiver, &dir);
        let search = || facade.ask(Query::Search("budget".into()));
        assert!(search().await.unwrap().is_err());

        let folder = dir.path().join("vault");
        std::fs::create_dir_all(folder.join("Hive")).unwrap();
        let connect = |adopt| {
            let path = folder.display().to_string();
            facade.send(Command::Vault(VaultCommand::Connect { path, adopt }))
        };
        assert!(connect(false).await.unwrap().is_err());
        connect(true).await.unwrap().unwrap();
        let Answer::Search { hits, .. } = search().await.unwrap().unwrap() else {
            panic!()
        };
        assert_eq!(hits[0].path, "Hive/00-System/Rules/token-budget.md");
        let mut connected = false;
        // Making the folders announces more than this short queue holds.
        while let Some(event) = events.try_recv() {
            connected |=
                event.is_ok_and(|e| matches!(&e.event, Event::VaultStatus(s) if s.notes > 25));
        }
        assert!(connected);

        // The next start opens it again, and says so when it is gone.
        facade.vault.close();
        let paths = Paths::under(dir.path());
        let settings = load_settings(&paths.settings()).unwrap();
        let again = Vault::start(&settings, &paths, facade.bus.clone());
        assert_eq!(again.status().problem, None);
        again.close();
        std::fs::rename(&folder, dir.path().join("moved")).unwrap();
        let gone = Vault::start(&settings, &paths, facade.bus.clone());
        assert!(gone.status().problem.unwrap().contains("not where it was"));
    }

    #[tokio::test]
    async fn an_opened_folder_gets_a_zone_and_the_vault_repeats_it() {
        let (facade, receiver, dir) = facade(64);
        start(&facade, receiver, &dir);
        let vault = dir.path().join("Vault");
        std::fs::create_dir_all(&vault).unwrap();
        let connect = VaultCommand::Connect {
            path: vault.display().to_string(),
            adopt: false,
        };
        facade.send(Command::Vault(connect)).await.unwrap().unwrap();
        let project = dir.path().join("Project");
        std::fs::create_dir_all(&project).unwrap();
        let project = project.display().to_string();
        let mut events = facade.subscribe();
        let open = || Command::Launch(LaunchCommand::OpenFolder(project.clone()));
        let mut opened = async |zone: &str, listed: bool| {
            facade.send(open()).await.unwrap().unwrap();
            while let Some(event) = events.try_recv() {
                if let Ok(event) = event
                    && let Event::ProjectChanged(project) = &event.event
                {
                    assert_eq!(
                        (&project["zone"], &project["listed"]),
                        (&zone.into(), &listed.into())
                    );
                    return;
                }
            }
            panic!("no event");
        };
        opened("red", false).await;
        let rule = crafter_core::zones::ZonesCommand::SetRule {
            path: project.clone(),
            zone: crafter_core::event::Zone::Yellow,
        };
        facade.send(Command::Zones(rule)).await.unwrap().unwrap();
        opened("yellow", true).await;

        let note = std::fs::read_to_string(vault.join("Hive/00-System/Zones/current-zones.md"));
        assert!(note.unwrap().contains("Project` | yellow |"));
        for locked in [facade.vault.marker(), dir.path().join("config")] {
            let place = facade.gate.look_at(&locked.display().to_string()).unwrap();
            assert!(place.always, "{}", locked.display());
        }
    }

    #[tokio::test]
    async fn broken_rules_are_announced_and_repaired() {
        let (mut facade, receiver, dir) = facade(16);
        let paths = Paths::under(dir.path());
        std::fs::create_dir_all(&paths.config).unwrap();
        std::fs::write(paths.permissions(), "{ not json").unwrap();
        facade.gate = Arc::new(zones::open(
            &paths,
            Arc::new(Board::new(facade.bus.clone())),
        ));
        start(&facade, receiver, &dir);
        let mut events = facade.subscribe();
        let mut problem = async |command| {
            facade.send(command).await.unwrap().unwrap();
            let mut last = None;
            while let Some(event) = events.try_recv() {
                if let Ok(event) = event
                    && let Event::ZonesStatus(zones) = &event.event
                {
                    last = Some(zones.problem.is_some());
                }
            }
            last
        };
        assert_eq!(problem(Command::LoadState).await, Some(true));
        let repair = crafter_core::zones::ZonesCommand::Repair;
        assert_eq!(problem(Command::Zones(repair)).await, Some(false));
    }
}
