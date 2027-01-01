use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use async_trait::async_trait;
use crafter_core::ids::SessionId;
use crafter_core::model::EffortLevel;
use crafter_core::redact::Redactor;
use crafter_core::{CrafterError, ErrorClass, Result};
use crafter_process::{Launch, Limits, Process, Stopped, minimal_env};
use futures_core::Stream;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use super::files;
use super::probe;
use super::stream::Parser;
use crate::{
    BoxStream, ExecutionRuntime, RuntimeCapabilities, RuntimeEvent, RuntimeHandle, RuntimeStatus,
    SessionSpec, StopOutcome,
};

/// Variables of the user's own set-up that change where Claude Code finds things.
const PASSED_ON: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_GIT_BASH_PATH"];
/// Enough for a warning or two. The log has more.
const MAX_ERROR: usize = 64 * 1024;
/// Time for the program to take what is written to it.
const SAY_WITHIN: Duration = Duration::from_secs(30);

/// The variables of the model route. Empty for the user's own sign-in. Sessions that start
/// later see a change; those that run do not.
#[derive(Debug, Clone, Default)]
pub struct Route(Arc<Mutex<Vec<(String, String)>>>);

impl Route {
    pub fn set(&self, variables: Vec<(String, String)>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = variables;
    }

    pub fn get(&self) -> Vec<(String, String)> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl From<Vec<(String, String)>> for Route {
    fn from(variables: Vec<(String, String)>) -> Self {
        Self(Arc::new(Mutex::new(variables)))
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub program: PathBuf,
    /// Has `crafter-hook.exe` and `crafter-mcp.exe`.
    pub helpers: PathBuf,
    /// One folder for each session goes in here.
    pub sessions: PathBuf,
    pub route: Route,
    pub timeouts: Timeouts,
    pub max_line: usize,
    pub max_output: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    pub start: Duration,
    pub idle: Duration,
}

enum Order {
    Say(String, oneshot::Sender<bool>),
    Stop(Duration, oneshot::Sender<StopOutcome>),
}

struct Session {
    orders: mpsc::Sender<Order>,
    events: Option<mpsc::Receiver<RuntimeEvent>>,
}

pub struct ClaudeCode {
    options: Options,
    redactor: Arc<Redactor>,
    sessions: Mutex<HashMap<SessionId, Session>>,
}

impl ClaudeCode {
    pub fn new(options: Options, redactor: Arc<Redactor>) -> Self {
        Self {
            options,
            redactor,
            sessions: Mutex::default(),
        }
    }

    fn orders(&self, handle: &RuntimeHandle) -> Option<mpsc::Sender<Order>> {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        Some(sessions.get(&handle.session)?.orders.clone())
    }

    fn arguments(&self, spec: &SessionSpec, files: &files::Files) -> Vec<OsString> {
        let mut args: Vec<OsString> = [
            "--print",
            "--verbose",
            "--output-format=stream-json",
            "--input-format=stream-json",
            "--include-partial-messages",
            // Leaves out the user's settings and hooks, and keeps the file tools in the folders.
            "--restricted",
            "--strict-mcp-config",
            // Nobody is there to answer Claude Code itself. What the hook allows, runs.
            "--permission-mode=dontAsk",
        ]
        .map(OsString::from)
        .into();
        let mut add = |name: &str, value: OsString| {
            let mut arg = OsString::from(format!("--{name}="));
            arg.push(value);
            args.push(arg);
        };
        add("tools", spec.tools.join(",").into());
        add("settings", files.settings.clone().into());
        add("mcp-config", files.servers.clone().into());
        for folder in &spec.folders {
            add("add-dir", folder.into());
        }
        if !spec.instructions.is_empty() {
            add(
                "append-system-prompt-file",
                files.instructions.clone().into(),
            );
        }
        if let Some(model) = &spec.model {
            add("model", model.into());
        }
        if let Some(effort) = spec.effort {
            add("effort", effort_flag(effort).into());
        }
        if let Some(session) = &spec.resume {
            add("resume", session.into());
        }
        if spec.private {
            args.push("--no-session-persistence".into());
        }
        args
    }
}

/// Claude Code's names for the five levels, from `claude --help`.
pub(super) fn effort_flag(effort: EffortLevel) -> &'static str {
    match effort {
        EffortLevel::Low => "low",
        EffortLevel::Mid => "medium",
        EffortLevel::High => "high",
        EffortLevel::ExtraHigh => "xhigh",
        EffortLevel::Max => "max",
    }
}

fn turn(text: &str) -> String {
    let content = json!([{"type": "text", "text": text}]);
    let message = json!({"type": "user", "message": {"role": "user", "content": content}});
    format!("{message}\n")
}

fn failed(what: &'static str) -> impl Fn(std::io::Error) -> CrafterError {
    move |error| CrafterError::new(ErrorClass::AgentFailure, what).with_source(error)
}

#[async_trait]
impl ExecutionRuntime for ClaudeCode {
    fn id(&self) -> &str {
        "claude-code"
    }

    async fn probe(&self) -> RuntimeStatus {
        let found = probe::look(&self.options.program).await;
        RuntimeStatus {
            installed: found.version.is_some() && found.problem.is_none(),
            version: found.version,
            // Another route has its own key.
            signed_in: found.signed_in || !self.options.route.get().is_empty(),
        }
    }

    async fn start(&self, spec: SessionSpec) -> Result<RuntimeHandle> {
        let handle = RuntimeHandle {
            session: SessionId::generate(),
        };
        let folder = self.options.sessions.join(&handle.session.0);
        let helper = |name: &str| self.options.helpers.join(name);
        let files = files::write(
            &folder,
            &helper("crafter-hook.exe"),
            &helper("crafter-mcp.exe"),
            &spec,
        )
        .map_err(failed("The files of a session could not be written."))?;
        let mut env = minimal_env();
        env.extend(
            PASSED_ON
                .iter()
                .filter_map(|name| Some(((*name).to_owned(), std::env::var_os(name)?))),
        );
        let given = [
            ("CRAFTER_PIPE", spec.access.pipe.as_str()),
            ("CRAFTER_SESSION_TOKEN", &spec.access.token),
            ("CRAFTER_SESSION_ID", &handle.session.0),
            // A tool of Crafter can wait for the user.
            ("MCP_TOOL_TIMEOUT", "86400000"),
        ];
        env.extend(given.map(|(name, value)| (name.to_owned(), value.into())));
        let secrets = spec.access.secrets.iter();
        env.extend(secrets.map(|(name, value)| (name.clone(), value.into())));
        let route = self.options.route.get().into_iter();
        env.extend(route.map(|(name, value)| {
            // The small helper model has to be one that answers, too.
            let chosen = spec.model.as_ref().filter(|_| name.ends_with("_MODEL"));
            (name, chosen.cloned().unwrap_or(value).into())
        }));
        let launch = Launch {
            program: self.options.program.clone(),
            args: self.arguments(&spec, &files),
            cwd: spec.cwd.clone(),
            env,
            limits: Limits {
                memory: spec.memory_limit,
                processes: Some(64),
            },
            low_priority: spec.background,
        };
        let mut process = launch
            .start()
            .map_err(failed("Claude Code could not be started."))?;
        tracing::info!(
            session = %handle.session.0,
            process = process.id(),
            role = %spec.role,
            cwd = %spec.cwd.display(),
            "session started"
        );
        let log = if spec.private {
            None
        } else {
            let file = tokio::fs::File::create(&files.log).await;
            Some(file.map_err(failed("The log of a session could not be written."))?)
        };
        let (Some(input), Some(output), Some(errors)) = process.pipes() else {
            return Err(CrafterError::app("Claude Code has no input or output."));
        };
        let (orders, ordered) = mpsc::channel(8);
        let (sender, events) = mpsc::channel(1024);
        let watch = Watch {
            process,
            input: Some(input),
            events: sender,
            log,
            redactor: Arc::clone(&self.redactor),
            keep_open: spec.keep_open,
            timeouts: self.options.timeouts,
            max_line: self.options.max_line,
            left: self.options.max_output,
            open_tools: 0,
            turn: true,
        };
        tokio::spawn(watch.run(turn(&spec.prompt), output, errors, ordered));
        let session = Session {
            orders,
            events: Some(events),
        };
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        // Forgets the sessions that have ended.
        sessions.retain(|_, session| !session.orders.is_closed());
        sessions.insert(handle.session.clone(), session);
        Ok(handle)
    }

    fn events(&self, handle: &RuntimeHandle) -> BoxStream<'static, RuntimeEvent> {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let events = sessions
            .get_mut(&handle.session)
            .and_then(|session| session.events.take());
        Box::pin(Events(events))
    }

    async fn send(&self, handle: &RuntimeHandle, message: String) -> Result<()> {
        let ended = || CrafterError::new(ErrorClass::AgentFailure, "This session has ended.");
        let orders = self.orders(handle).ok_or_else(ended)?;
        let (sender, said) = oneshot::channel();
        let order = Order::Say(turn(&message), sender);
        orders.send(order).await.map_err(|_| ended())?;
        match said.await {
            Ok(true) => Ok(()),
            _ => Err(ended()),
        }
    }

    async fn stop(&self, handle: &RuntimeHandle, grace: Duration) -> StopOutcome {
        let Some(orders) = self.orders(handle) else {
            return StopOutcome::AlreadyExited;
        };
        let (sender, stopped) = oneshot::channel();
        if orders.send(Order::Stop(grace, sender)).await.is_err() {
            return StopOutcome::AlreadyExited;
        }
        stopped.await.unwrap_or(StopOutcome::AlreadyExited)
    }

    fn capabilities(&self) -> RuntimeCapabilities {
        RuntimeCapabilities {
            resume: true,
            streaming_input: true,
            usage: true,
            sandbox: false,
        }
    }
}

struct Events(Option<mpsc::Receiver<RuntimeEvent>>);

impl Stream for Events {
    type Item = RuntimeEvent;

    fn poll_next(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<RuntimeEvent>> {
        match &mut self.0 {
            Some(events) => events.poll_recv(context),
            None => Poll::Ready(None),
        }
    }
}

/// Follows one process until it ends.
struct Watch {
    process: Process,
    input: Option<ChildStdin>,
    events: mpsc::Sender<RuntimeEvent>,
    /// `None` for a private session.
    log: Option<tokio::fs::File>,
    redactor: Arc<Redactor>,
    keep_open: bool,
    timeouts: Timeouts,
    max_line: usize,
    /// How many bytes of output are still kept.
    left: usize,
    /// While a tool runs or waits for the user, silence is normal.
    open_tools: usize,
    /// Whether an answer is being worked on.
    turn: bool,
}

impl Watch {
    async fn run(
        mut self,
        first: String,
        output: ChildStdout,
        mut errors: ChildStderr,
        mut orders: mpsc::Receiver<Order>,
    ) {
        let complaints = tokio::spawn(async move {
            let mut text = Vec::new();
            let _ = (&mut errors)
                .take(MAX_ERROR as u64)
                .read_to_end(&mut text)
                .await;
            // The rest is read as well, or the program would wait for ever.
            let _ = tokio::io::copy(&mut errors, &mut tokio::io::sink()).await;
            String::from_utf8_lossy(&text).into_owned()
        });
        self.say(&first).await;
        let mut parser = Parser::default();
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        let mut deadline = Instant::now() + self.timeouts.start;
        let mut finished = false;
        let mut asked = None;
        loop {
            let silent = self.turn && self.open_tools == 0;
            tokio::select! {
                read = next_line(&mut output, &mut line, self.max_line) => {
                    let Ok(Some(whole)) = read else { break };
                    deadline = Instant::now() + self.timeouts.idle;
                    let text = String::from_utf8_lossy(&line).into_owned();
                    line.clear();
                    self.keep(&text).await;
                    if !whole {
                        self.tell(RuntimeEvent::Truncated).await;
                        continue;
                    }
                    for event in parser.read(&text) {
                        finished |= self.take(event).await;
                    }
                }
                Some(order) = orders.recv() => match order {
                    Order::Say(text, said) => {
                        let ok = self.say(&text).await;
                        self.turn = true;
                        finished = false;
                        deadline = Instant::now() + self.timeouts.idle;
                        let _ = said.send(ok);
                    }
                    Order::Stop(grace, stopped) => {
                        asked = Some((grace, stopped));
                        break;
                    }
                },
                () = tokio::time::sleep_until(deadline), if silent => {
                    self.tell(RuntimeEvent::Failed {
                        class: ErrorClass::TaskTimeout,
                        message: "Claude Code went silent.".into(),
                    }).await;
                    finished = true;
                    break;
                }
            }
        }
        drop(self.input.take());
        let stopping = asked.is_some();
        let grace = asked
            .as_ref()
            .map_or(Duration::from_secs(5), |(grace, _)| *grace);
        // Its last lines have to go somewhere, or it could not end.
        let rest = tokio::spawn(async move {
            let _ = tokio::io::copy(&mut output, &mut tokio::io::sink()).await;
        });
        let outcome = match self.process.stop(grace).await {
            Stopped::Graceful => StopOutcome::Graceful,
            Stopped::Terminated => StopOutcome::Terminated,
            Stopped::AlreadyExited => StopOutcome::AlreadyExited,
        };
        let _ = rest.await;
        let complaints = complaints.await.unwrap_or_default();
        if !complaints.trim().is_empty() {
            let line = json!({"type": "stderr", "text": complaints}).to_string();
            self.keep(&line).await;
        }
        if let Some(log) = &mut self.log {
            let _ = log.flush().await;
        }
        if !finished && !stopping {
            let said = complaints.trim();
            let message = match said.char_indices().nth(400) {
                _ if said.is_empty() => "Claude Code ended without a result.".to_owned(),
                Some((end, _)) => format!("{}…", &said[..end]),
                None => said.to_owned(),
            };
            let message = self.redactor.redact(&message).into_owned();
            self.tell(RuntimeEvent::Failed {
                class: ErrorClass::AgentFailure,
                message,
            })
            .await;
        }
        tracing::info!(?outcome, usage = ?self.process.usage().ok(), "session ended");
        if let Some((_, stopped)) = asked {
            let _ = stopped.send(outcome);
        }
    }

    /// Passes an event on. True if it ends the turn.
    async fn take(&mut self, event: RuntimeEvent) -> bool {
        match &event {
            RuntimeEvent::ToolCall { .. } => self.open_tools += 1,
            RuntimeEvent::ToolResult { .. } => self.open_tools = self.open_tools.saturating_sub(1),
            _ => {}
        }
        let ends = matches!(
            event,
            RuntimeEvent::Finished { .. } | RuntimeEvent::Failed { .. }
        );
        if ends {
            (self.turn, self.open_tools) = (false, 0);
            if !self.keep_open {
                // Without input it ends by itself.
                drop(self.input.take());
            }
        }
        self.tell(event).await;
        ends
    }

    async fn tell(&self, event: RuntimeEvent) {
        // Nobody listens any more: the session goes on until it is stopped.
        let _ = self.events.send(event).await;
    }

    /// False when the text did not get through. A program that stopped reading counts too,
    /// because nothing else is looked at while this waits.
    async fn say(&mut self, text: &str) -> bool {
        let Some(input) = &mut self.input else {
            return false;
        };
        let written = async {
            input.write_all(text.as_bytes()).await?;
            input.flush().await
        };
        matches!(tokio::time::timeout(SAY_WITHIN, written).await, Ok(Ok(())))
    }

    async fn keep(&mut self, line: &str) {
        let line = self.redactor.redact(line);
        if self.left == 0 {
            return;
        }
        if line.len() >= self.left {
            self.left = 0;
            self.tell(RuntimeEvent::Truncated).await;
            return;
        }
        self.left -= line.len();
        let Some(log) = &mut self.log else { return };
        let _ = log.write_all(line.as_bytes()).await;
        if !line.ends_with('\n') {
            let _ = log.write_all(b"\n").await;
        }
    }
}

/// Reads a line into `line`, which can hold the start of one already. `Some(false)` means that
/// the line was longer than `max` and its end is missing. `None` is the end of the output.
///
/// Nothing is lost when this is dropped while it waits.
async fn next_line(
    output: &mut BufReader<ChildStdout>,
    line: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<Option<bool>> {
    loop {
        let bytes = output.fill_buf().await?;
        if bytes.is_empty() {
            return Ok((!line.is_empty()).then_some(line.len() <= max));
        }
        let end = bytes.iter().position(|byte| *byte == b'\n');
        let taken = end.map_or(bytes.len(), |end| end + 1);
        // One byte more than allowed marks a line that was cut.
        let room = (max + 1).saturating_sub(line.len());
        line.extend_from_slice(&bytes[..taken.min(room)]);
        output.consume(taken);
        if end.is_some() {
            return Ok(Some(line.len() <= max));
        }
    }
}
