//! The boundary to whatever runs agents (build spec, section 9.1).
//!
//! King and Herald use only this trait.

pub mod claude_code;

use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use crafter_core::ids::SessionId;
use crafter_core::model::EffortLevel;
use crafter_core::{ErrorClass, Result};
pub use futures_core::stream::BoxStream;
use serde_json::Value;

#[async_trait]
pub trait ExecutionRuntime: Send + Sync {
    /// For example `claude-code`.
    fn id(&self) -> &str;

    async fn probe(&self) -> RuntimeStatus;

    async fn start(&self, spec: SessionSpec) -> Result<RuntimeHandle>;

    /// The session's events. The stream ends when the session does, and can be taken once.
    fn events(&self, handle: &RuntimeHandle) -> BoxStream<'static, RuntimeEvent>;

    /// Sends a follow-up turn to a session that is still open.
    async fn send(&self, handle: &RuntimeHandle, message: String) -> Result<()>;

    async fn stop(&self, handle: &RuntimeHandle, grace: Duration) -> StopOutcome;

    fn capabilities(&self) -> RuntimeCapabilities;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub signed_in: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionSpec {
    pub role: String,
    /// Added to the runtime's own instructions.
    pub instructions: String,
    pub cwd: PathBuf,
    /// Other folders the session may work in.
    pub folders: Vec<PathBuf>,
    pub prompt: String,
    /// The runtime's own tools this session has. Nothing else exists for it.
    pub tools: Vec<String>,
    /// Rules of the runtime itself that lock places, as a second lock.
    pub deny: Vec<String>,
    /// How the session's programs reach Crafter.
    pub access: Access,
    /// Other MCP servers that it gets, by name.
    pub servers: std::collections::BTreeMap<String, Value>,
    /// `None` leaves the choice to the runtime.
    pub model: Option<String>,
    pub effort: Option<EffortLevel>,
    /// The runtime's own id of a session to go on with.
    pub resume: Option<String>,
    /// Nothing of it is written down, neither by Crafter nor by the runtime.
    pub private: bool,
    /// Waits for follow-up turns after the first answer.
    pub keep_open: bool,
    pub memory_limit: Option<usize>,
    /// Never makes the PC feel slow.
    pub background: bool,
}

/// The pipe to Crafter and the secret that belongs to one session.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Access {
    pub pipe: String,
    pub token: String,
    /// Names and values that the servers of this session need.
    pub secrets: Vec<(String, String)>,
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Access(..)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RuntimeHandle {
    pub session: SessionId,
}

/// One normalised event. Nothing outside the adapter reads the runtime's own format.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeEvent {
    /// The runtime's own id for the session, used to resume it.
    SessionId(String),
    /// A piece of an answer while it is being written.
    TextDelta(String),
    /// A whole paragraph of the answer. Repeats what came in pieces.
    Text(String),
    ToolCall {
        id: String,
        tool: String,
        input: Value,
    },
    ToolResult {
        id: String,
        ok: bool,
        /// What the tool returned, as text.
        output: String,
    },
    /// Which tools and servers the session really has.
    Ready {
        tools: Vec<String>,
        failed_servers: Vec<String>,
    },
    /// The output was longer than Crafter keeps.
    Truncated,
    Usage {
        input_tokens: u64,
        output_tokens: u64,
    },
    Finished {
        result: String,
    },
    Failed {
        class: ErrorClass,
        message: String,
    },
}

/// Waits for the next event of a session. `None` when it has ended.
pub async fn next_event(events: &mut BoxStream<'static, RuntimeEvent>) -> Option<RuntimeEvent> {
    std::future::poll_fn(|context| events.as_mut().poll_next(context)).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOutcome {
    Graceful,
    Terminated,
    AlreadyExited,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeCapabilities {
    pub resume: bool,
    pub streaming_input: bool,
    pub usage: bool,
    pub sandbox: bool,
}
