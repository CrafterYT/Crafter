//! The only way the GUI can ask the core for anything (build spec, section 27.1).
//!
//! Commands travel over a bounded queue and answer through a oneshot channel. The
//! answer says whether the command was accepted; outcomes arrive as events. Each phase
//! adds the commands whose types it introduces.

use std::sync::Arc;

use tokio::sync::oneshot;

use crate::Result;
use crate::bus::Subscription;
use crate::connect::ConnectCommand;
use crate::event::Target;
use crate::ids::{AgentId, MessageId, TaskId};
use crate::launch::LaunchCommand;
use crate::model::EffortLevel;
use crate::others::OthersCommand;
use crate::preferences::Preference;
use crate::terminal::{Terminal, TerminalCommand};
use crate::vault::{Answer, Query, VaultCommand};
use crate::zones::ZonesCommand;

pub type Reply = oneshot::Receiver<Result<()>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    ApproveOnce,
    AllowForRun,
    AlwaysAllow,
    GrantReadOnly,
    GrantOnce,
    Deny,
}

impl ApprovalDecision {
    /// As the cards call it.
    pub fn id(self) -> &'static str {
        match self {
            Self::ApproveOnce => "approve-once",
            Self::AllowForRun => "allow-run",
            Self::AlwaysAllow => "always",
            Self::GrantReadOnly => "grant-timed",
            Self::GrantOnce => "grant-once",
            Self::Deny => "deny",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Pause,
    Resume,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    SendMessage {
        text: String,
        target: Target,
    },
    /// An instant `/command`, without a model call.
    RunCommand(String),
    SetDefaultModel {
        target: Target,
        model: String,
    },
    SetDefaultEffort {
        target: Target,
        effort: EffortLevel,
    },
    /// `None` lets King choose again.
    SetAgentModel {
        agent: AgentId,
        model: Option<String>,
    },
    /// Sends the requests of new sessions to OmniRoute, or to Claude.
    SetGateway(bool),
    /// One tiny request, to see whether a model answers. `None`: whatever the route takes.
    CheckModel(Option<String>),
    DecideApproval {
        id: MessageId,
        decision: ApprovalDecision,
    },
    ChallengeRequest {
        id: MessageId,
        text: String,
    },
    /// A button or chip on a card or proposal that is not an approval, by its id.
    CardAction {
        id: MessageId,
        action: String,
    },
    /// Asks for a `state.load` event: at start, and after a subscriber fell behind.
    LoadState,
    SetPreference(Preference),
    Launch(LaunchCommand),
    Connect(ConnectCommand),
    Others(OthersCommand),
    /// Something on a settings page that the core describes itself.
    Sheet {
        id: String,
        value: String,
    },
    Vault(VaultCommand),
    Zones(ZonesCommand),
    Terminal(TerminalCommand),
    AgentControl {
        agent: AgentId,
        control: Control,
    },
    TaskControl {
        task: TaskId,
        control: Control,
    },
    Halt,
    Resume,
    SetPrivateMode(bool),
    PauseJournal(bool),
    /// Something the user writes about themself.
    AddFact {
        section: String,
        text: String,
    },
    /// Starts a playbook, by its note or its title.
    Play {
        playbook: String,
        values: Vec<(String, String)>,
    },
    /// Work for the Steward at a time of the day. Without `days`: every day.
    AddJob {
        ask: String,
        at: String,
        days: Vec<String>,
    },
}

pub trait UiFacade: Send + Sync {
    /// Queues a command and returns at once, so it is safe on the UI thread.
    fn send(&self, command: Command) -> Reply;

    /// Asks something that changes nothing. Returns at once as well.
    fn ask(&self, query: Query) -> oneshot::Receiver<Result<Answer>>;

    fn subscribe(&self) -> Subscription;

    /// An open terminal tab. What is typed there never becomes a command or an event.
    fn terminal(&self, id: &str) -> Option<Arc<dyn Terminal>>;
}
