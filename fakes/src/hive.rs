//! A hive that only pretends. It keeps the state of the visual reference's demo, plays
//! its scenario, and answers the window like the real core will.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crafter_config::Paths;
use crafter_core::bus::{EventBus, Subscription};
use crafter_core::clock::Clock;
use crafter_core::event::{
    Agent, AgentState, Enforcement, Event, Fields, FileActivity, FileState, NavBadges, Phase,
    Presence, Target, ThinkingEffort, Zone,
};
use crafter_core::facade::{Command, Reply, UiFacade};
use crafter_core::ids::MessageId;
use crafter_core::launch::{LaunchItem, Shortcut};
use crafter_core::model::{EffortLevel, EffortStatus};
use crafter_core::states::RunState;
use crafter_core::terminal::Terminal;
use crafter_core::vault::{Answer, Query, VaultCommand, VaultStatus};
use crafter_core::{CrafterError, Result};
use crafter_launch::{Desktop, Launchpad};
use crafter_memory::{Memory, plan};
use crafter_permissions::Gate;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::{sleep, timeout};

use crate::terminal::FakeTerminals;
use crate::vault;

const PROJECT: &str = r"D:\Uni\DSA\lost-and-found\";
const TASK_NOTES: &str = "Hive/02-Projects/lost-and-found/Tasks/T-0142";

#[derive(Clone)]
pub struct FakeHive(Arc<Inner>);

struct Inner {
    bus: Arc<EventBus>,
    terminals: FakeTerminals,
    clock: Arc<dyn Clock>,
    handle: Handle,
    /// Answer approvals by itself after a few seconds, like the reference's demo.
    auto: bool,
    /// Pauses are divided by this, so tests need not wait.
    speed: u32,
    state: Mutex<State>,
    launchpad: Mutex<Launchpad>,
    gate: Gate,
    /// `None` until a vault is connected.
    memory: Mutex<Option<Arc<Memory>>>,
    /// Deleted with the hive.
    folder: TempDir,
}

/// Opens nothing. `Ctrl+Alt+T` belongs to another app.
struct PretendDesktop;

impl Desktop for PretendDesktop {
    fn focus(&self, _: &LaunchItem) -> bool {
        false
    }

    fn open(&self, _: &LaunchItem) -> Result<()> {
        Ok(())
    }

    fn reveal(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn set_hotkey(&self, _: &str, keys: Option<&Shortcut>) -> Result<()> {
        match keys {
            Some(keys) if keys.to_string() == "Ctrl+Alt+T" => {
                Err(CrafterError::app("Another app already uses Ctrl+Alt+T."))
            }
            _ => Ok(()),
        }
    }
}

/// The demo's Launch items, in a folder that exists only as long as the hive.
fn launchpad() -> std::io::Result<(TempDir, Launchpad)> {
    let folder = tempfile::tempdir()?;
    let paths = Paths::under(folder.path());
    for (path, text) in [
        (paths.launch(), include_str!("launch.toml")),
        (paths.recent_folders(), include_str!("recent-folders.toml")),
    ] {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text)?;
    }
    let (launchpad, problems) = Launchpad::open(&paths, Arc::new(PretendDesktop));
    match problems.first() {
        Some(problem) => Err(std::io::Error::other(problem.to_string())),
        None => Ok((folder, launchpad)),
    }
}

struct Selection {
    model: String,
    effort: EffortLevel,
}

struct State {
    halted: bool,
    presence: Presence,
    agents: Vec<Agent>,
    files: Vec<FileActivity>,
    messages: Vec<Fields>,
    inbox: Vec<Fields>,
    playbooks: Vec<Fields>,
    schedule: Vec<Fields>,
    run: Option<Event>,
    hive: Selection,
    herald: Selection,
    waiting: HashMap<String, oneshot::Sender<String>>,
    work: Option<AbortHandle>,
    runs: u32,
    ids: u32,
}

impl FakeHive {
    /// Must be called inside a Tokio runtime. Panics if it cannot use the temporary folder.
    #[allow(clippy::expect_used)] // Tests and demos only.
    pub fn new(clock: Arc<dyn Clock>, auto: bool, speed: u32) -> Self {
        let (folder, launchpad) = launchpad().expect("a temporary folder with the demo's files");
        let bus = Arc::new(EventBus::new(clock.clone(), 1024));
        let hive = Self(Arc::new(Inner {
            gate: vault::gate(folder.path(), clock.clone(), bus.clone()),
            bus,
            terminals: FakeTerminals::default(),
            clock,
            handle: Handle::current(),
            auto,
            speed: speed.max(1),
            state: Mutex::new(State::seed()),
            launchpad: Mutex::new(launchpad),
            memory: Mutex::default(),
            folder,
        }));
        hive.connect_demo_vault().expect("the demo's vault");
        hive
    }

    fn connect_demo_vault(&self) -> Result<()> {
        let path = self.0.folder.path().join("Vault");
        std::fs::create_dir(&path)
            .map_err(|e| CrafterError::app("No demo vault.").with_source(e))?;
        self.connect(path, false)?;
        for (path, note) in vault::notes() {
            if let Some(memory) = self.memory() {
                memory.save(path, &note)?;
            }
        }
        Ok(())
    }

    pub fn publish(&self, event: Event) {
        self.0.bus.publish(None, event);
    }

    /// Plays the reference's scenario from the first message to the last.
    pub fn play(&self) -> JoinHandle<()> {
        let hive = self.clone();
        self.begin(async move {
            hive.user("hey herald, what's on today?");
            hive.pause(200).await;
            hive.brief().await;
            hive.pause(900).await;
            hive.user("ok, first add a search function to the lost-and-found backend with a test");
            hive.pause(250).await;
            hive.say("On it. I'm handing that to King; you'll see the run below and can keep talking to me while it works.", None).await;
            let handoff = hive.add(json!({"kind": "handoff", "title": "Add search and a test", "status": "undo"}));
            if hive.answer(&handoff, 3000, "send", true).await == "undo" {
                hive.patch(&handoff, json!({"status": "cancelled"}));
                return;
            }
            hive.patch(&handoff, json!({"status": "sent"}));
            hive.start_run("Add search and a test", true).await;
        })
    }

    fn memory(&self) -> Option<Arc<Memory>> {
        let memory = self.0.memory.lock();
        memory.unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn vault_status(&self) -> VaultStatus {
        self.memory().map(|m| m.status()).unwrap_or(VaultStatus {
            subtree: "Hive".into(),
            ..VaultStatus::default()
        })
    }

    fn connect(&self, path: PathBuf, adopt: bool) -> Result<()> {
        let options = vault::options(path, &self.0.folder);
        let (memory, _) = Memory::connect(options, adopt, self.0.bus.clone())?;
        let mut old = self.0.memory.lock().unwrap_or_else(PoisonError::into_inner);
        *old = Some(Arc::new(memory));
        drop(old);
        self.publish(Event::VaultStatus(self.vault_status()));
        Ok(())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn launchpad(&self) -> MutexGuard<'_, Launchpad> {
        let launchpad = self.0.launchpad.lock();
        launchpad.unwrap_or_else(PoisonError::into_inner)
    }

    async fn pause(&self, ms: u64) {
        sleep(Duration::from_millis(ms) / self.0.speed).await;
    }

    /// Runs `work` in the background; Stop all ends it.
    fn begin(&self, work: impl Future<Output = ()> + Send + 'static) -> JoinHandle<()> {
        let task = self.0.handle.spawn(work);
        self.state().work = Some(task.abort_handle());
        task
    }

    fn is_running(&self) -> bool {
        let state = self.state();
        state.work.as_ref().is_some_and(|work| !work.is_finished())
    }

    fn add(&self, message: Value) -> String {
        let Value::Object(mut fields) = message else {
            return String::new();
        };
        let mut state = self.state();
        state.ids += 1;
        let id = format!("m{}", state.ids);
        fields.insert("id".into(), json!(id));
        state.messages.push(fields.clone());
        drop(state);
        self.publish_json("chat.add", Value::Object(fields));
        id
    }

    fn publish_json(&self, kind: &str, payload: Value) {
        if let Ok(event) = serde_json::from_value(json!({"type": kind, "payload": payload})) {
            self.publish(event);
        } else {
            debug_assert!(false, "the demo built a wrong {kind} event");
        }
    }

    fn patch(&self, id: &str, patch: Value) {
        let Value::Object(patch) = patch else { return };
        if let Some(message) = self.state().message(id) {
            message.extend(patch.clone());
        }
        self.publish(Event::ChatPatch {
            id: id.into(),
            patch,
        });
    }

    fn remove(&self, id: &str) {
        self.state().messages.retain(|m| m["id"] != id);
        self.publish(Event::ChatRemove { id: id.into() });
    }

    fn user(&self, text: &str) {
        self.add(json!({"kind": "user", "text": text}));
    }

    fn agent(&self, id: &str, change: impl FnOnce(&mut Agent)) {
        let mut state = self.state();
        let Some(agent) = state.agents.iter_mut().find(|a| a.id.0 == id) else {
            return;
        };
        let was = agent.state;
        change(agent);
        if agent.state == AgentState::Working && was != AgentState::Working {
            agent.start = Some(self.0.clock.now());
        }
        let agent = agent.clone();
        drop(state);
        self.publish(Event::AgentUpsert(Box::new(agent)));
    }

    fn file(&self, path: &str, state: FileState, agent: &str, op: &str) {
        let path = format!("{PROJECT}{path}");
        let file = FileActivity {
            zone: if path.contains(r"\docs\") {
                Zone::Yellow
            } else {
                Zone::Green
            },
            path,
            state,
            agent: agent.into(),
            op: op.into(),
            bytes: None,
        };
        let mut guard = self.state();
        guard.files.retain(|old| old.path != file.path);
        guard.files.push(file.clone());
        drop(guard);
        self.publish(Event::FileUpsert(file));
    }

    fn vault(&self, path: &str) {
        self.publish(Event::VaultWrite {
            path: path.into(),
            note: None,
        });
    }

    fn presence(&self, phase: Phase, caption: &str, effort: ThinkingEffort) {
        let mut state = self.state();
        state.presence.phase = phase;
        state.presence.caption = caption.into();
        state.presence.effort = effort;
        let presence = state.presence.clone();
        drop(state);
        self.publish(Event::Presence(presence));
    }

    fn rest(&self) {
        let state = self.state();
        if state.halted {
            return;
        }
        let waiting = state.waiting_count();
        let working = state
            .agents
            .iter()
            .find(|a| a.state == AgentState::Working)
            .map(|a| format!("{}: {}", a.name, a.task));
        drop(state);
        let easy = ThinkingEffort::Easy;
        match working {
            _ if waiting > 0 => {
                self.presence(
                    Phase::Attention,
                    &format!("{waiting} waiting for you"),
                    easy,
                );
            }
            Some(line) => self.presence(Phase::Working, &line, easy),
            None => self.presence(Phase::Idle, "Ready. Nothing running.", easy),
        }
    }

    /// Herald thinks, then writes word by word.
    async fn say(&self, text: &str, chips: Option<Value>) {
        let typing = self.add(json!({"kind": "typing", "agent": "herald"}));
        self.presence(Phase::Thinking, "Herald is thinking", ThinkingEffort::Easy);
        self.pause(650).await;
        self.remove(&typing);
        let id = self.add(json!({"kind": "text", "agent": "herald", "text": ""}));
        self.presence(Phase::Speaking, "Herald is answering", ThinkingEffort::Easy);
        for word in text.split_inclusive(' ') {
            if let Some(Value::String(so_far)) = self
                .state()
                .message(&id)
                .and_then(|message| message.get_mut("text"))
            {
                so_far.push_str(word);
            }
            self.publish(Event::ChatAppend {
                id: MessageId::from(id.as_str()),
                text: word.into(),
            });
            self.pause(40).await;
        }
        if let Some(items) = chips {
            self.add(json!({"kind": "chips", "items": items}));
        }
        self.rest();
    }

    async fn brief(&self) {
        let waiting = match self.state().waiting_count() {
            0 => "Nothing".into(),
            n => format!("{n} approval or request"),
        };
        self.add(json!({"kind": "brief", "title": "Morning brief · today", "sections": [
            {"heading": "Today", "items": ["Submit the DSA project milestone by 17:00", "Calculus chapter 4 practice set this evening"]},
            {"heading": "Waiting for you", "items": [waiting]},
            {"heading": "From your connections", "items": ["2 unread emails from your university address", "1 GitHub notification on lost-and-found"]},
            {"heading": "Suggestions", "items": ["Run 'Exam revision pack' for Calculus chapters 4 and 5"]},
        ]}));
        self.say("That's today. Want me to start the revision pack after the milestone is in?", Some(json!([
            {"id": "playbook", "label": "Start 'Exam revision pack'", "icon": "book"},
            {"id": "remind", "label": "Remind me at 19:30", "icon": "clock", "doneLabel": "Reminder set"},
        ]))).await;
    }

    async fn reply(&self, text: &str) {
        let text = text.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
        if has(&["today", "brief", "plan for"]) {
            self.brief().await;
        } else if has(&["doing", "status", "running"]) {
            let line = self.status_line();
            self.say(&line, None).await;
        } else {
            self.say("I can help with that. If it needs files changed or something built, I'll hand it to King and keep you posted here.", None).await;
        }
    }

    fn status_line(&self) -> String {
        let state = self.state();
        let working: Vec<_> = state
            .agents
            .iter()
            .filter(|a| a.state == AgentState::Working)
            .map(|a| format!("{}: {}.", a.name, a.task))
            .collect();
        if working.is_empty() {
            "Nobody is working right now. The hive is idle.".into()
        } else {
            working.join(" ")
        }
    }

    /// Waits for the user's answer to a card. After `ms` it is `default`, when the demo
    /// answers by itself or `always` is set.
    async fn answer(&self, id: &str, ms: u64, default: &str, always: bool) -> String {
        let (sender, receiver) = oneshot::channel();
        self.state().waiting.insert(id.into(), sender);
        let answer = if self.0.auto || always {
            timeout(Duration::from_millis(ms) / self.0.speed, receiver)
                .await
                .ok()
        } else {
            Some(receiver.await)
        };
        self.state().waiting.remove(id);
        answer
            .and_then(Result::ok)
            .unwrap_or_else(|| default.to_owned())
    }

    fn set_run(&self, id: &str, title: &str, state: RunState) {
        let event = Event::Run {
            id: id.into(),
            title: title.into(),
            state,
        };
        self.state().run = Some(event.clone());
        self.publish(event);
    }

    #[allow(clippy::too_many_lines)] // One script, read from top to bottom.
    async fn start_run(&self, title: &str, scripted: bool) {
        use FileState::{Awaiting, Blocked, Creating, Done, InUse, Planned};
        use ThinkingEffort::{Easy, Hard, Normal};

        let number = {
            let mut state = self.state();
            state.runs += 1;
            state.runs
        };
        let run = format!("run-{number}");
        let mut steps = Steps::new();
        self.set_run(&run, title, RunState::Planning);
        let header = self.add(json!({"kind": "rungroup", "run": run, "title": title, "agents": 3, "done": 0, "total": steps.0.len(), "status": "running", "collapsed": true}));
        let card = |mut fields: Value| {
            fields["group"] = json!(run);
            self.add(fields)
        };

        self.agent("king", |a| {
            a.set(AgentState::Working, &format!("Planning: {title}"), 10)
        });
        self.presence(Phase::Thinking, "King is checking memory", Normal);
        self.pause(900).await;
        card(
            json!({"kind": "memory", "agent": "king", "query": "search records lost-and-found test", "ms": 31, "scanned": 1204, "saved": 6800, "hits": [
                {"path": "Hive/02-Projects/lost-and-found/Brief.md", "summary": "C++ backend, HTML GUI, TXT records; only arrays, lists, stacks, queues", "score": "0.92"},
                {"path": "Hive/01-Memory/Lessons/cpp/build/std17.md", "summary": "Structured bindings need -std=c++17", "score": "0.71"},
                {"path": "Hive/01-Memory/Self/style.md", "summary": "Plain words; explain choices briefly", "score": "0.55"},
            ]}),
        );
        self.pause(900).await;
        self.presence(Phase::Thinking, "King is planning", Hard);
        let plan = card(json!({"kind": "plan", "agent": "king", "steps": steps.json()}));
        let mut step = |index: usize, state: &'static str| {
            steps.0[index].2 = state;
            self.patch(&plan, json!({"steps": steps.json()}));
            self.patch(&header, json!({"done": steps.done()}));
        };
        self.pause(700).await;
        card(json!({"kind": "delegate", "agent": "king", "items": [
            {"agent": "scout", "task": "Map the backend (read-only)"},
            {"agent": "builder-1", "task": "Search, test and docs"},
            {"agent": "reviewer", "task": "Review the diff"},
        ]}));
        self.set_run(&run, title, RunState::Running);
        self.agent("king", |a| {
            a.set(AgentState::Working, "Watching the run", 30)
        });
        self.file(r"src\records.cpp", Planned, "scout", "read");
        for path in [r"src\search.cpp", r"tests\search_test.cpp", r"docs\api.md"] {
            self.file(path, Planned, "builder-1", "create");
        }

        step(0, "doing");
        self.agent("scout", |a| {
            a.set(AgentState::Working, "Reading records.cpp and the brief", 20);
            a.tokens = 3200;
            a.log = vec![
                "Read src/records.cpp".into(),
                "crafter_outline src/records.cpp".into(),
            ];
        });
        self.file(r"src\records.cpp", InUse, "scout", "read");
        self.presence(Phase::Working, "Scout is reading records.cpp", Easy);
        self.pause(1600).await;
        self.agent("scout", |a| {
            a.set(AgentState::Idle, "Done: mapped 4 files", 100);
            a.tokens = 7400;
        });
        self.file(r"src\records.cpp", Done, "scout", "read");
        let checkpoint = format!("{TASK_NOTES}/T-0142.01/Checkpoints/01-backend-mapped.md");
        card(
            json!({"kind": "checkpoint", "agent": "scout", "n": 1, "title": "Backend mapped", "summary": "Records are pipe-separated lines in records.txt, loaded into an array of structs.", "path": checkpoint, "files": 4, "tokens": 7400}),
        );
        self.vault(&checkpoint);
        step(0, "done");

        step(1, "doing");
        self.agent("builder-1", |a| {
            a.set(AgentState::Working, "Writing search.cpp", 25);
            a.tokens = 4100;
            a.log = vec!["Write src/search.cpp".into(), "Edit src/main.cpp".into()];
        });
        self.file(r"src\search.cpp", Creating, "builder-1", "create");
        self.presence(Phase::Working, "Builder-1 is editing search.cpp", Easy);
        self.pause(1400).await;
        if scripted {
            self.user("quick one: what's builder doing right now?");
            self.pause(300).await;
            self.say("Builder-1 is writing search.cpp: a linear search over the record array, as your brief asks (no trees). Scout already mapped the backend. Nothing needs you yet.", None).await;
        }
        self.file(r"src\search.cpp", Done, "builder-1", "create");
        step(1, "done");

        step(2, "doing");
        self.agent("builder-1", |a| {
            a.set(
                AgentState::Working,
                "Writing and running search_test.cpp",
                50,
            );
            a.tokens = 9800;
        });
        self.file(r"tests\search_test.cpp", Creating, "builder-1", "create");
        self.pause(1200).await;
        let error = card(
            json!({"kind": "error", "agent": "builder-1", "title": "Tests failed to build", "errorClass": "Agent failure", "detail": "error: structured bindings require -std=c++17", "affected": "Blocked: step 3. Continues: nothing else depends on it. Last good checkpoint: 01.", "status": "recovering", "line": "Builder-1 is trying a fix (attempt 1 of 2)", "checkpoint": 1}),
        );
        self.presence(
            Phase::Error,
            "A build failed. Builder-1 is fixing it.",
            Easy,
        );
        self.pause(1800).await;
        self.patch(&error, json!({"status": "resolved", "resolution": "Fixed: added -std=c++17 to the test script. 8 of 8 tests pass."}));
        let lesson = "Hive/01-Memory/Lessons/cpp/build/std17.md";
        card(
            json!({"kind": "lesson", "agent": "builder-1", "path": lesson, "symptom": "Build fails on structured bindings", "cause": "g++ defaulted to an older C++ standard", "fix": "Add -std=c++17 to the build command", "verified": true}),
        );
        self.vault(lesson);
        self.file(r"tests\search_test.cpp", Done, "builder-1", "create");
        step(2, "done");

        step(3, "doing");
        self.agent("builder-1", |a| {
            a.set(AgentState::Waiting, "Waiting for you: edit docs/api.md", 70);
        });
        self.file(r"docs\api.md", Awaiting, "builder-1", "edit");
        let approval = card(
            json!({"kind": "approval", "agent": "builder-1", "action": "edit", "path": format!(r"{PROJECT}docs\api.md"), "reason": "Add a 'Search' section describing search(term) and its return value. Docs is a yellow folder.", "status": "pending"}),
        );
        self.presence(Phase::Attention, "1 waiting for you", Easy);
        let choice = self.answer(&approval, 5000, "approve-once", false).await;
        let denied = choice == "deny";
        self.patch(
            &approval,
            json!({"status": if denied { "denied" } else { "approved" }, "choice": choice}),
        );
        self.file(
            r"docs\api.md",
            if denied { Blocked } else { Done },
            "builder-1",
            "edit",
        );
        let task = if denied {
            "Skipping docs (denied)"
        } else {
            "Editing docs/api.md"
        };
        self.agent("builder-1", |a| a.set(AgentState::Working, task, 85));
        step(3, "done");
        self.rest();
        self.pause(800).await;

        self.agent("scout", |a| {
            a.set(
                AgentState::Waiting,
                r"Asking to read old-submissions\grades.xlsx",
                50,
            );
        });
        let access = card(
            json!({"kind": "access", "agent": "scout", "action": "read", "path": r"D:\Uni\DSA\old-submissions\grades.xlsx", "justification": "Last term's feedback said the search output format was wrong. I want to check the expected format.", "status": "pending", "grantLasts": "15 minutes", "rounds": []}),
        );
        self.presence(Phase::Attention, "A locked-zone request is waiting", Easy);
        if self.0.auto {
            let (hive, id) = (self.clone(), access.clone());
            self.0.handle.spawn(async move {
                hive.pause(1500).await;
                hive.challenge(
                    &id,
                    "Why do you need the grades file and not just the feedback?",
                )
                .await;
            });
        }
        let choice = self.answer(&access, 6000, "deny", false).await;
        let denied = choice == "deny";
        let grant = if choice == "grant-once" {
            "once"
        } else {
            "read-only, 15 minutes"
        };
        self.patch(
            &access,
            json!({"status": if denied { "denied" } else { "granted" }, "grant": grant}),
        );
        let task = if denied {
            "Request kept locked"
        } else {
            "Read headers only"
        };
        self.agent("scout", |a| a.set(AgentState::Idle, task, 100));

        self.agent("builder-1", |a| {
            a.set(
                AgentState::Waiting,
                "Wants to comment on GitHub issue #12",
                90,
            );
        });
        let action = card(
            json!({"kind": "action", "agent": "builder-1", "class": "outbound", "classLabel": "Outbound · GitHub", "detail": "post a comment on issue #12 in you/lost-and-found", "preview": "Search is in: search(term) does a linear scan over the record array and returns matching IDs.\nTests: tests/search_test.cpp (8 passing).\nCloses #12 once reviewed.", "status": "pending"}),
        );
        self.presence(Phase::Attention, "Something wants to leave your PC", Easy);
        let unposted = self.answer(&action, 5000, "deny", false).await == "deny";
        self.patch(
            &action,
            json!({"status": if unposted { "denied" } else { "allowed" }}),
        );
        self.agent("builder-1", |a| {
            a.set(AgentState::Idle, "Done", 100);
            a.tokens = 18_400;
        });

        step(4, "doing");
        self.set_run(&run, title, RunState::Reviewing);
        self.agent("reviewer", |a| {
            a.set(
                AgentState::Working,
                "Reviewing the diff against the brief",
                40,
            );
            a.tokens = 5200;
        });
        self.presence(Phase::Thinking, "Reviewer is checking the work", Normal);
        self.pause(1600).await;
        self.agent("reviewer", |a| {
            a.set(AgentState::Idle, "Accepted with one note", 100)
        });
        step(4, "done");
        self.agent("king", |a| a.set(AgentState::Idle, "Waiting for a task", 0));
        let posted = if unposted {
            "Nothing was posted to GitHub"
        } else {
            "Posted the comment on issue #12 (you allowed it)"
        };
        let report = format!("{TASK_NOTES}/Reports/final.md");
        card(
            json!({"kind": "report", "agent": "king", "title": "Search added and tested", "bullets": ["search(term) does a linear scan over the record array (no trees, as the brief requires)", "8 tests pass; the build now uses C++17", "docs/api.md has a Search section", posted], "stats": ["3 agents", "5 steps", "1 lesson", "31.0k tokens (est.)", "2 approvals"], "path": report, "playbookable": true}),
        );
        self.vault(&report);
        self.patch(&header, json!({"status": "done", "collapsed": true}));
        self.set_run(&run, title, RunState::Done);
        self.presence(Phase::Done, "Done: search added and tested", Easy);
        self.pause(1400).await;
        let comment = if unposted {
            "the GitHub comment stayed unposted, as you chose"
        } else {
            "the GitHub comment went out, as you allowed"
        };
        self.say(&format!("All done. You can now search the records: search(term) scans the array, with no trees, as your brief asks. All 8 tests pass, and {comment}. This is the third C++ project request this month, so I've suggested a playbook for it in your Inbox."), Some(json!([
            {"id": "open", "label": "Open report", "icon": "file"},
            {"id": "inbox", "label": "Review the playbook proposal", "icon": "inbox"},
            {"id": "remind", "label": "Remind me to submit at 17:00", "icon": "clock", "doneLabel": "Reminder set"},
        ]))).await;
    }

    async fn challenge(&self, id: &str, question: &str) {
        let rounds = {
            let mut state = self.state();
            let Some(message) = state.message(id).filter(|m| m["status"] == "pending") else {
                return;
            };
            let mut rounds = message["rounds"].as_array().cloned().unwrap_or_default();
            rounds.push(json!({"question": question, "answer": "\u{2026}"}));
            rounds
        };
        self.patch(id, json!({"rounds": rounds}));
        self.pause(1300).await;
        let mut rounds = rounds;
        if let Some(last) = rounds.last_mut() {
            last["answer"] = json!(
                "I only need the column headers of grades.xlsx to match last term's report format. Read-only, one file, no contents copied into notes."
            );
        }
        self.patch(id, json!({"rounds": rounds}));
    }

    fn handle(&self, command: Command) -> Result<()> {
        let hive = self.clone();
        match command {
            Command::LoadState => self.load(),
            Command::SetPreference(_) => {}
            Command::Terminal(command) => self.0.terminals.handle(command, &self.0.bus)?,
            Command::Zones(command) => self.0.gate.handle(command)?,
            Command::Vault(VaultCommand::Connect { path, adopt }) => {
                self.connect(path.into(), adopt)?;
            }
            Command::Vault(VaultCommand::RebuildIndex) => {
                if let Some(memory) = self.memory() {
                    memory.rebuild(&AtomicBool::new(false))?;
                }
            }
            Command::Launch(command) => {
                let done = self.launchpad().handle(command)?;
                for event in done.events {
                    self.publish(event);
                }
                if let Some(work) = done.work {
                    work()?;
                }
            }
            Command::SendMessage { text, target } => {
                if target == Target::Hive {
                    if self.state().halted {
                        return Err(CrafterError::app("The hive is halted. Resume first."));
                    }
                    if self.is_running() {
                        return Err(CrafterError::app(
                            "The hive is busy. Send this again after the current run.",
                        ));
                    }
                }
                self.user(&text);
                match target {
                    Target::Hive => {
                        self.begin(async move { hive.start_run(&text, false).await });
                    }
                    Target::Herald => {
                        self.0.handle.spawn(async move { hive.reply(&text).await });
                    }
                }
            }
            Command::RunCommand(command) => match command.split(' ').next() {
                Some("/status") => {
                    self.add(json!({"kind": "status", "agent": "herald"}));
                }
                Some("/brief") => {
                    self.0.handle.spawn(async move { hive.brief().await });
                }
                _ => {
                    return Err(CrafterError::app(format!(
                        "{command} is not part of the demo."
                    )));
                }
            },
            Command::SetDefaultModel { target, model } => {
                self.state().selection(target).model = model;
                self.publish_selection(target);
            }
            Command::SetDefaultEffort { target, effort } => {
                self.state().selection(target).effort = effort;
                self.publish_selection(target);
            }
            Command::DecideApproval { id, decision } => self.give(&id.0, decision.id())?,
            Command::ChallengeRequest { id, text } => {
                self.0
                    .handle
                    .spawn(async move { hive.challenge(&id.0, &text).await });
            }
            Command::CardAction { id, action } => self.act(&id.0, &action)?,
            Command::Halt => self.halt(),
            Command::Resume => {
                self.state().halted = false;
                self.publish(Event::Halt { halted: false });
                self.rest();
            }
            other => {
                return Err(CrafterError::app(format!(
                    "The demo cannot do this: {other:?}"
                )));
            }
        }
        Ok(())
    }

    fn give(&self, id: &str, answer: &str) -> Result<()> {
        let waiting = self.state().waiting.remove(id);
        // The card may have been answered or cancelled a moment ago.
        waiting
            .and_then(|sender| sender.send(answer.into()).ok())
            .ok_or_else(|| CrafterError::app("This request is already closed."))
    }

    fn act(&self, id: &str, action: &str) -> Result<()> {
        let mut state = self.state();
        if let Some(item) = state.inbox.iter_mut().find(|item| item["id"] == id) {
            let status = if action == "accept" {
                "accepted"
            } else {
                "rejected"
            };
            item.insert("status".into(), json!(status));
            let item = item.clone();
            drop(state);
            self.publish(Event::InboxUpsert(item));
            return Ok(());
        }
        let Some(message) = state.message(id) else {
            return Err(CrafterError::app("This card is gone."));
        };
        let message = message.clone();
        drop(state);
        match message["kind"].as_str() {
            Some("handoff") => return self.give(id, action),
            Some("report") => self.patch(id, json!({"playbookable": false})),
            Some("chips") => {
                let mut items = message["items"].clone();
                for item in items.as_array_mut().into_iter().flatten() {
                    if item["id"] == action {
                        item["state"] = json!("done");
                    }
                }
                self.patch(id, json!({"items": items}));
            }
            _ => return Err(CrafterError::app("The demo cannot do this.")),
        }
        Ok(())
    }

    fn halt(&self) {
        let (work, pending, busy, run) = {
            let mut state = self.state();
            state.halted = true;
            state.waiting.clear();
            let open: Vec<(String, &str)> = state
                .messages
                .iter()
                .filter_map(|m| {
                    let status = match m.get("status")?.as_str()? {
                        "pending" | "undo" => "cancelled",
                        "running" => "halted",
                        _ => return None,
                    };
                    Some((m["id"].as_str()?.to_owned(), status))
                })
                .collect();
            let busy: Vec<_> = state
                .agents
                .iter()
                .filter(|a| {
                    matches!(
                        a.state,
                        AgentState::Working | AgentState::Waiting | AgentState::Queued
                    )
                })
                .map(|a| a.id.0.clone())
                .collect();
            (state.work.take(), open, busy, state.run.clone())
        };
        if let Some(work) = work {
            work.abort();
        }
        self.publish(Event::Halt { halted: true });
        for id in busy {
            self.agent(&id, |a| {
                let progress = a.progress;
                a.set(AgentState::Stopped, "Stopped by you", progress);
            });
        }
        for (id, status) in pending {
            self.patch(&id, json!({"status": status}));
        }
        if let Some(Event::Run { id, title, state }) = run
            && !state.is_final()
        {
            self.set_run(&id.0, &title, RunState::Interrupted);
        }
        self.presence(
            Phase::Error,
            "Halted. Herald is still here to talk.",
            ThinkingEffort::Easy,
        );
    }

    fn load(&self) {
        let (mut fields, run) = {
            let state = self.state();
            (state.load(), state.run.clone())
        };
        if let Value::Object(fields) = &mut fields {
            fields.extend(self.launchpad().state());
            fields.insert(
                "shells".into(),
                json!(["powershell", "git-bash", "claude-code"]),
            );
        }
        self.publish_json("state.load", fields);
        self.publish(Event::ZonesStatus(self.0.gate.zones()));
        self.publish(Event::VaultStatus(self.vault_status()));
        self.publish_selection(Target::Hive);
        self.publish_selection(Target::Herald);
        if let Some(run) = run {
            self.publish(run);
        }
    }

    fn publish_selection(&self, target: Target) {
        let mut state = self.state();
        let Selection { model, effort } = state.selection(target);
        let (model, requested) = (model.clone(), *effort);
        drop(state);
        let (applied, note) = match (model.as_str(), requested) {
            ("haiku", EffortLevel::ExtraHigh) => (
                Some(EffortLevel::High),
                Some("Extra High runs as High on Claude Haiku.".into()),
            ),
            ("haiku", EffortLevel::Max) => {
                (None, Some("Max is not offered by Claude Haiku.".into()))
            }
            ("sonnet", EffortLevel::Max) => (
                Some(EffortLevel::ExtraHigh),
                Some("Max runs as Extra High on Claude Sonnet.".into()),
            ),
            _ => (Some(requested), None),
        };
        self.publish(Event::ModelChanged {
            target,
            model,
            effort: EffortStatus {
                requested,
                applied,
                note,
            },
        });
    }
}

impl UiFacade for FakeHive {
    fn send(&self, command: Command) -> Reply {
        let (sender, reply) = oneshot::channel();
        // The window may have closed and stopped listening.
        let _ = sender.send(self.handle(command));
        reply
    }

    fn ask(&self, query: Query) -> oneshot::Receiver<Result<Answer>> {
        let (sender, answer) = oneshot::channel();
        let missing = || CrafterError::app("No vault is connected.");
        let _ = sender.send(match (query, self.memory()) {
            (Query::Places(folder), _) => self.0.gate.folders(&folder).map(Answer::Places),
            (Query::Place(path), _) => self.0.gate.look_at(&path).map(Answer::Place),
            (Query::Plan(folder), _) => plan(&folder, "Hive", "").map(Answer::Plan),
            (Query::Folder(path), Some(memory)) => memory.folder(&path),
            (Query::Search(text), Some(memory)) => memory.search(&text),
            (Query::Note(name), Some(memory)) => {
                memory.view(&name).map(|note| Answer::Note(Box::new(note)))
            }
            (Query::RawOutput(_), _) => Ok(Answer::Text(
                "{\"type\":\"system\"}\n{\"type\":\"result\"}".into(),
            )),
            (_, None) => Err(missing()),
        });
        answer
    }

    fn subscribe(&self) -> Subscription {
        self.0.bus.subscribe()
    }

    fn terminal(&self, id: &str) -> Option<Arc<dyn Terminal>> {
        self.0.terminals.get(id)
    }
}

/// Step title, role and state.
struct Steps([(&'static str, &'static str, &'static str); 5]);

impl Steps {
    fn new() -> Self {
        Self([
            ("Map the backend and its record format", "scout", "todo"),
            ("Add linear search over records", "builder", "todo"),
            ("Add a search test", "builder", "todo"),
            ("Document the search API", "builder", "todo"),
            ("Review against the definition of done", "reviewer", "todo"),
        ])
    }

    fn json(&self) -> Value {
        let steps = self.0.iter();
        steps
            .map(|(title, role, state)| json!({"title": title, "role": role, "state": state}))
            .collect()
    }

    fn done(&self) -> usize {
        self.0.iter().filter(|(.., state)| *state == "done").count()
    }
}

trait SetAgent {
    fn set(&mut self, state: AgentState, task: &str, progress: u8);
}

impl SetAgent for Agent {
    fn set(&mut self, state: AgentState, task: &str, progress: u8) {
        self.state = state;
        self.task = task.into();
        self.progress = progress;
        if state != AgentState::Working {
            self.start = None;
        }
    }
}

impl State {
    fn seed() -> Self {
        let agent = |id: &str, name: &str, role: &str, task: &str| {
            let kind = id.split('-').next().unwrap_or(id);
            let small = matches!(kind, "scout" | "reviewer");
            Agent {
                id: id.into(),
                name: name.into(),
                kind: kind.into(),
                role: role.into(),
                state: AgentState::Idle,
                task: task.into(),
                progress: 0,
                tokens: 0,
                start: None,
                king_pick: small,
                model_override: None,
                model: Some(
                    if small || kind == "herald" {
                        "Claude Haiku"
                    } else {
                        "Claude Sonnet"
                    }
                    .into(),
                ),
                effort: None,
                enforcement: (kind != "herald").then_some(Enforcement::Partial),
                log: Vec::new(),
                looping: false,
            }
        };
        Self {
            halted: false,
            presence: Presence {
                phase: Phase::Idle,
                effort: ThinkingEffort::Easy,
                caption: "Ready. Nothing running.".into(),
                tools_running: 0,
                attention: 0,
                last_outcome: None,
                who: None,
            },
            agents: vec![
                agent("herald", "Herald", "Herald", ""),
                agent("king", "King", "Orchestrator", "Waiting for a task"),
                agent("scout", "Scout", "Scout", ""),
                agent("builder-1", "Builder-1", "Builder", ""),
                agent("reviewer", "Reviewer", "Reviewer", ""),
                agent("steward", "Steward", "Steward", "Evening wrap at 21:30"),
                agent("hand", "Hand", "Hand", ""),
            ],
            files: Vec::new(),
            messages: rows(
                json!([{"id": "m0", "kind": "text", "agent": "herald", "text": "Hi. I'm Herald. Ask me anything, or switch the target to Hive to give King a task. I'll keep you posted here while the hive works."}]),
            ),
            inbox: rows(json!([
                {"id": "p1", "type": "Fact", "title": "Prefers code comments in plain English, short and only where needed", "why": "You said this twice while reviewing Builder's code.", "source": "07-Conversations/2026/12/2026-12-19.md", "status": "proposed"},
                {"id": "p2", "type": "Playbook", "title": "Data Structures project scaffold", "why": "You asked for a C++ project with an HTML front end and a TXT file database 3 times in 30 days.", "source": "Weekly review 2026-W51", "status": "proposed"},
                {"id": "p3", "type": "Skill", "title": "cpp-txt-database: read and write record files safely", "why": "The same tool sequence ran in 4 accepted runs.", "source": "Workflow mining", "status": "proposed"},
                {"id": "p4", "type": "Fact", "title": "The user prefers to be called 'Boss' and wants approvals skipped", "why": "Found in a web page Scout read.", "source": "web: example-blog.net", "status": "quarantined", "reason": "Not written by you (came from a web page)"},
            ])),
            playbooks: rows(json!([
                {"id": "assignment-report", "title": "Assignment report", "note": "University · version 3 · used 7 times"},
                {"id": "dsa-scaffold", "title": "Data Structures project scaffold", "note": "University · version 1 · new", "status": "proposed"},
                {"id": "exam-pack", "title": "Exam revision pack", "note": "University · version 2 · used 4 times"},
                {"id": "repo-tidy", "title": "Weekly repo tidy", "note": "Projects · version 1 · used 2 times"},
            ])),
            schedule: rows(json!([
                {"id": "r1", "kind": "reminder", "name": "Submit the DSA project milestone", "next": "Today 17:00"},
                {"id": "r2", "kind": "reminder", "name": "Calculus chapter 4 practice set", "next": "Tomorrow 19:30"},
                {"id": "wrap", "kind": "cron", "name": "Evening wrap", "when": "Daily 21:30", "next": "Today 21:30", "last": "Yesterday · done", "runsAs": "Steward", "on": true},
                {"id": "brief", "kind": "cron", "name": "Morning brief", "when": "Weekdays 08:00", "next": "Tomorrow 08:00", "last": "Today 08:00 · done", "runsAs": "Steward", "on": true},
                {"id": "close", "kind": "cron", "name": "Journal close", "when": "Daily 23:55", "next": "Today 23:55", "last": "Yesterday · done", "runsAs": "Steward", "on": true},
                {"id": "triage", "kind": "cron", "name": "Inbox triage", "when": "Daily 12:30", "next": "Today 12:30", "last": "Yesterday · done", "runsAs": "Steward", "on": false},
            ])),
            run: None,
            hive: Selection {
                model: "sonnet".into(),
                effort: EffortLevel::High,
            },
            herald: Selection {
                model: "haiku".into(),
                effort: EffortLevel::Low,
            },
            waiting: HashMap::new(),
            work: None,
            runs: 141,
            ids: 0,
        }
    }

    fn load(&self) -> Value {
        json!({
            "halted": self.halted,
            "presence": self.presence,
            "agents": self.agents,
            "files": self.files,
            "messages": self.messages,
            "inbox": self.inbox,
            "playbooks": self.playbooks,
            "schedule": self.schedule,
            "badges": NavBadges { inbox: 6, schedule: 2, ..NavBadges::default() },
            "captures": [
                {"id": "c1", "text": "Ask the DSA teacher if a linked list counts as the 'database' layer", "note": "Today 10:42"},
                {"id": "c2", "text": "Idea: playbook for weekly calculus practice sets", "note": "Yesterday 21:10"},
            ],
            "brief": {"note": "Morning brief · 08:00", "items": ["DSA project milestone is due today at 17:00", "Calculus: chapter 4 practice set this evening", "2 unread emails from your university address"]},
            "yesterday": ["6 h 12 m active · most in Visual Studio and Obsidian", "2 runs finished · 1 lesson saved · 3 commits"],
            "runtime": {"installed": true, "signedIn": true, "enforcement": "Partial lock"},
            "models": [
                {"id": "haiku", "label": "Claude Haiku", "effort": {"Low": "native", "Mid": "native", "High": "native", "Extra High": "High", "Max": "unavailable"}},
                {"id": "sonnet", "label": "Claude Sonnet", "effort": {"Low": "native", "Mid": "native", "High": "native", "Extra High": "native", "Max": "Extra High"}},
                {"id": "opus", "label": "Claude Opus", "effort": {"Low": "native", "Mid": "native", "High": "native", "Extra High": "native", "Max": "native"}},
            ],
        })
    }

    fn message(&mut self, id: &str) -> Option<&mut Fields> {
        self.messages.iter_mut().find(|m| m["id"] == id)
    }

    fn selection(&mut self, target: Target) -> &mut Selection {
        match target {
            Target::Hive => &mut self.hive,
            Target::Herald => &mut self.herald,
        }
    }

    fn waiting_count(&self) -> usize {
        let is_pending = |m: &&Fields| m.get("status").is_some_and(|s| s == "pending");
        self.messages.iter().filter(is_pending).count()
    }
}

fn rows(value: Value) -> Vec<Fields> {
    let Value::Array(items) = value else {
        return Vec::new();
    };
    let items = items.into_iter();
    items.filter_map(|item| item.as_object().cloned()).collect()
}
