//! The event contract between core and GUI (build spec, section 28).
//!
//! Payload field names follow the spec's table. Payloads whose shape belongs to a
//! later phase are carried as [`Fields`] until that phase defines them.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ids::{AgentId, MessageId, RunId, SessionId, TaskId};
use crate::model::EffortStatus;
use crate::states::RunState;

pub type Fields = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub seq: u64,
    pub ts: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(flatten)]
    pub event: Event,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum Event {
    #[serde(rename = "state.load")]
    StateLoad(Fields),
    #[serde(rename = "presence")]
    Presence(Presence),
    #[serde(rename = "agent.upsert")]
    AgentUpsert(Box<Agent>),
    #[serde(rename = "file.upsert")]
    FileUpsert(FileActivity),
    #[serde(rename = "file.remove")]
    FileRemove { path: String },
    #[serde(rename = "chat.add")]
    ChatAdd(ChatMessage),
    #[serde(rename = "chat.patch")]
    ChatPatch { id: MessageId, patch: Fields },
    #[serde(rename = "chat.append")]
    ChatAppend { id: MessageId, text: String },
    #[serde(rename = "chat.remove")]
    ChatRemove { id: MessageId },
    #[serde(rename = "herald.state")]
    HeraldState {
        state: HeraldState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        warm: bool,
    },
    #[serde(rename = "vault.write")]
    VaultWrite {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    #[serde(rename = "vault.status")]
    VaultStatus(crate::vault::VaultStatus),
    #[serde(rename = "zones.status")]
    ZonesStatus(crate::zones::Zones),
    #[serde(rename = "checkpoint")]
    Checkpoint { run_id: RunId, n: u32 },
    #[serde(rename = "run")]
    Run {
        id: RunId,
        title: String,
        state: RunState,
    },
    #[serde(rename = "task.state")]
    TaskState {
        task_id: TaskId,
        state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(rename = "busy")]
    Busy { busy: bool },
    #[serde(rename = "halt")]
    Halt { halted: bool },
    #[serde(rename = "model.changed")]
    ModelChanged {
        target: Target,
        model: String,
        effort: EffortStatus,
    },
    #[serde(rename = "runtime.status")]
    RuntimeStatus(Fields),
    #[serde(rename = "inbox.upsert")]
    InboxUpsert(Fields),
    #[serde(rename = "inbox.remove")]
    InboxRemove { id: String },
    #[serde(rename = "playbook.upsert")]
    PlaybookUpsert(Fields),
    #[serde(rename = "schedule.upsert")]
    ScheduleUpsert(Fields),
    #[serde(rename = "job.run")]
    JobRun(Fields),
    #[serde(rename = "reminder.due")]
    ReminderDue {
        id: String,
        text: String,
        due: Timestamp,
    },
    #[serde(rename = "journal.status")]
    JournalStatus(Fields),
    #[serde(rename = "connection.status")]
    ConnectionStatus(Fields),
    #[serde(rename = "usage.update")]
    UsageUpdate(Fields),
    #[serde(rename = "output.lines")]
    OutputLines {
        session: SessionId,
        agent: AgentId,
        lines: Vec<OutputLine>,
    },
    #[serde(rename = "terminal.tab")]
    TerminalTab(Fields),
    #[serde(rename = "project.changed")]
    ProjectChanged(Fields),
    #[serde(rename = "launch.upsert")]
    LaunchUpsert(Fields),
    #[serde(rename = "launch.remove")]
    LaunchRemove { id: String },
    #[serde(rename = "keybind.changed")]
    KeybindChanged(Fields),
    /// Something outside the window asked for it: a shortcut, or a second start of Crafter.
    #[serde(rename = "app.show")]
    AppShow { what: ShowWhat },
    /// A line for the user about something that began outside the window.
    #[serde(rename = "app.notice")]
    AppNotice { text: String },
    /// Opens a note on the Vault page, by its path or name.
    #[serde(rename = "app.open")]
    AppOpen { note: String },
    /// While it is on, no conversation is written down.
    #[serde(rename = "private.mode")]
    PrivateMode { on: bool },
    #[serde(rename = "extagent.status")]
    ExtagentStatus(Fields),
    #[serde(rename = "extagent.session")]
    ExtagentSession(Fields),
    #[serde(rename = "resource.usage")]
    ResourceUsage(Fields),
    #[serde(rename = "app.health")]
    AppHealth(Health),
    #[serde(rename = "nav.badges")]
    NavBadges(NavBadges),
}

impl Event {
    /// Events written to `state.db`.
    pub fn is_persisted(&self) -> bool {
        matches!(
            self,
            Self::ChatAdd(_)
                | Self::ChatPatch { .. }
                | Self::ChatAppend { .. }
                | Self::ChatRemove { .. }
                | Self::Checkpoint { .. }
                | Self::Run { .. }
                | Self::TaskState { .. }
                | Self::Halt { .. }
        )
    }

    /// Progress events carry a full current value, so a slow subscriber can lose an
    /// older one safely. Everything else must arrive.
    pub fn is_progress(&self) -> bool {
        matches!(
            self,
            Self::Presence(_)
                | Self::UsageUpdate(_)
                | Self::ResourceUsage(_)
                | Self::JournalStatus(_)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShowWhat {
    Window,
    Quick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Hive,
    Herald,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Idle,
    Typing,
    Thinking,
    Working,
    Speaking,
    Attention,
    Done,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingEffort {
    Easy,
    Normal,
    Hard,
}

/// Drives the orb and the presence pill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Presence {
    pub phase: Phase,
    pub effort: ThinkingEffort,
    pub caption: String,
    #[serde(default)]
    pub tools_running: u32,
    #[serde(default)]
    pub attention: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<AgentId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeraldState {
    Ready,
    Thinking,
    Streaming,
    WaitingMemory,
    Offline,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Queued,
    Starting,
    Working,
    Waiting,
    Paused,
    Stopping,
    Stopped,
    Idle,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: AgentId,
    pub name: String,
    /// The role key, for example `builder`.
    pub kind: String,
    pub role: String,
    pub state: AgentState,
    #[serde(default)]
    pub task: String,
    /// 0 to 100.
    #[serde(default)]
    pub progress: u8,
    #[serde(default)]
    pub tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Timestamp>,
    #[serde(default)]
    pub king_pick: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<EffortStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforcement: Option<Enforcement>,
    #[serde(default)]
    pub log: Vec<String>,
    #[serde(default)]
    pub looping: bool,
}

/// The lock badge. Only the permission self-test may produce it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Enforcement {
    Hard,
    Partial,
    Advisory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Zone {
    Green,
    Yellow,
    Red,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileState {
    Planned,
    Creating,
    InUse,
    Awaiting,
    Blocked,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileActivity {
    pub path: String,
    pub state: FileState,
    pub agent: AgentId,
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    pub zone: Zone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    User,
    Typing,
    Text,
    Memory,
    Plan,
    Delegate,
    Checkpoint,
    Approval,
    Access,
    Action,
    Error,
    Recovery,
    Lesson,
    Report,
    Handoff,
    Chips,
    Brief,
    Reminder,
    Proposal,
    Connect,
    Status,
    Rungroup,
}

/// A chat message or card. `fields` holds what the GUI spec, section 7.2, lists per kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: MessageId,
    pub kind: MessageKind,
    #[serde(flatten)]
    pub fields: Fields,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputLine {
    pub ts: Timestamp,
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub redacted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthLevel {
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    pub level: HealthLevel,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavBadges {
    pub home: u32,
    pub chat: u32,
    pub hive: u32,
    pub inbox: u32,
    pub schedule: u32,
    pub zones: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn round_trip(value: Value) -> Envelope {
        let envelope: Envelope = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(&envelope).unwrap(), value);
        envelope
    }

    #[test]
    fn envelope_matches_the_contract() {
        let envelope = round_trip(json!({
            "seq": 7, "ts": "2026-12-25T10:00:00Z", "run_id": "run-0142",
            "type": "checkpoint", "payload": {"run_id": "run-0142", "n": 2}
        }));
        assert!(envelope.event.is_persisted());
    }

    #[test]
    fn chat_cards_keep_their_own_fields() {
        let envelope = round_trip(json!({
            "seq": 1, "ts": "2026-12-25T10:00:00Z", "type": "chat.add",
            "payload": {"id": "m1", "kind": "approval", "agent": "builder-1",
                        "path": "D:\\x\\a.rs", "status": "pending"}
        }));
        let Event::ChatAdd(message) = envelope.event else {
            panic!("wrong event")
        };
        assert_eq!(message.kind, MessageKind::Approval);
        assert_eq!(message.fields["status"], "pending");
    }

    #[test]
    fn presence_uses_the_names_in_the_spec() {
        let presence = Event::Presence(Presence {
            phase: Phase::Working,
            effort: ThinkingEffort::Hard,
            caption: "Builder-1 is editing".into(),
            tools_running: 2,
            attention: 0,
            last_outcome: None,
            who: Some("builder-1".into()),
        });
        assert!(presence.is_progress() && !presence.is_persisted());
        assert_eq!(
            serde_json::to_value(presence).unwrap(),
            json!({"type": "presence", "payload": {"phase": "working", "effort": "hard",
                "caption": "Builder-1 is editing", "toolsRunning": 2, "attention": 0,
                "who": "builder-1"}})
        );
    }

    #[test]
    fn unknown_event_types_are_rejected() {
        let bad =
            json!({"seq": 1, "ts": "2026-12-25T10:00:00Z", "type": "zones.edit", "payload": {}});
        assert!(serde_json::from_value::<Envelope>(bad).is_err());
    }
}
