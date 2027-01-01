//! What is on the chat and Hive pages now. Everything that speaks or works writes here, so
//! the window can load all of it again, and there is one answer to "what is going on".

use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

use crate::bus::EventBus;
use crate::event::{
    Agent, AgentState, ChatMessage, Event, Fields, FileActivity, MessageKind, Phase, Presence,
    ThinkingEffort,
};
use crate::ids::{AgentId, MessageId, RunId};
use crate::states::RunState;

/// The conversation notes keep older ones.
const MAX_MESSAGES: usize = 400;

/// What Herald is doing, for the orb.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Voice {
    phase: Phase,
    caption: String,
}

#[derive(Default)]
struct State {
    messages: VecDeque<ChatMessage>,
    agents: Vec<Agent>,
    files: Vec<FileActivity>,
    run: Option<(RunId, String, RunState)>,
    voice: Option<Voice>,
    /// How hard the hive thinks now.
    effort: Option<ThinkingEffort>,
    halted: bool,
    shown: Option<Presence>,
}

pub struct Board {
    bus: Arc<EventBus>,
    state: Mutex<State>,
}

/// An object of JSON as the fields of a card.
pub fn fields(value: Value) -> Fields {
    match value {
        Value::Object(fields) => fields,
        _ => Fields::new(),
    }
}

fn text<'a>(message: &'a ChatMessage, name: &str) -> &'a str {
    let value = message.fields.get(name).and_then(Value::as_str);
    value.unwrap_or_default()
}

fn waits(message: &ChatMessage) -> bool {
    let asks = matches!(
        message.kind,
        MessageKind::Approval | MessageKind::Access | MessageKind::Action
    );
    asks && text(message, "status") == "pending"
}

impl Board {
    pub fn new(bus: Arc<EventBus>) -> Self {
        Self {
            bus,
            state: Mutex::default(),
        }
    }

    pub fn bus(&self) -> &Arc<EventBus> {
        &self.bus
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes something and tells the window, in the same order for everyone.
    fn change(&self, event: Event, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        change(&mut state);
        self.bus.publish(None, event);
        self.show_presence(&mut state);
    }

    pub fn add(&self, kind: MessageKind, card: Value) -> MessageId {
        let id = MessageId::generate();
        self.add_as(id.clone(), kind, card);
        id
    }

    pub fn add_as(&self, id: MessageId, kind: MessageKind, card: Value) {
        let message = ChatMessage {
            id,
            kind,
            fields: fields(card),
        };
        self.change(Event::ChatAdd(message.clone()), |state| {
            state.messages.push_back(message);
            if state.messages.len() > MAX_MESSAGES {
                state.messages.pop_front();
            }
        });
    }

    pub fn patch(&self, id: &MessageId, patch: Value) {
        let patch = fields(patch);
        let event = Event::ChatPatch {
            id: id.clone(),
            patch: patch.clone(),
        };
        self.change(event, |state| {
            if let Some(message) = state.messages.iter_mut().rev().find(|m| m.id == *id) {
                message.fields.extend(patch);
            }
        });
    }

    /// Adds to the text of a message while it is being written.
    pub fn append(&self, id: &MessageId, more: &str) {
        let event = Event::ChatAppend {
            id: id.clone(),
            text: more.to_owned(),
        };
        self.change(event, |state| {
            let message = state.messages.iter_mut().rev().find(|m| m.id == *id);
            if let Some(Value::String(text)) = message.and_then(|m| m.fields.get_mut("text")) {
                text.push_str(more);
            }
        });
    }

    pub fn remove(&self, id: &MessageId) {
        self.change(Event::ChatRemove { id: id.clone() }, |state| {
            state.messages.retain(|message| message.id != *id);
        });
    }

    pub fn message(&self, id: &MessageId) -> Option<ChatMessage> {
        let state = self.lock();
        state.messages.iter().find(|m| m.id == *id).cloned()
    }

    pub fn agent(&self, id: &AgentId) -> Option<Agent> {
        self.lock().agents.iter().find(|a| a.id == *id).cloned()
    }

    pub fn put_agent(&self, agent: Agent) {
        self.change(
            Event::AgentUpsert(Box::new(agent.clone())),
            |state| match state.agents.iter_mut().find(|old| old.id == agent.id) {
                Some(old) => *old = agent,
                None => state.agents.push(agent),
            },
        );
    }

    pub fn change_agent(&self, id: &AgentId, change: impl FnOnce(&mut Agent)) {
        if let Some(mut agent) = self.agent(id) {
            change(&mut agent);
            self.put_agent(agent);
        }
    }

    pub fn put_file(&self, file: FileActivity) {
        self.change(Event::FileUpsert(file.clone()), |state| {
            state.files.retain(|old| old.path != file.path);
            state.files.push(file);
        });
    }

    pub fn clear_files(&self) {
        let files = std::mem::take(&mut self.lock().files);
        for file in files {
            self.bus
                .publish(None, Event::FileRemove { path: file.path });
        }
    }

    pub fn set_run(&self, id: &RunId, title: &str, run: RunState) {
        let event = Event::Run {
            id: id.clone(),
            title: title.to_owned(),
            state: run,
        };
        self.change(event, |state| {
            state.run = Some((id.clone(), title.to_owned(), run));
        });
    }

    pub fn run(&self) -> Option<(RunId, String, RunState)> {
        self.lock().run.clone()
    }

    pub fn halt(&self, halted: bool) {
        self.change(Event::Halt { halted }, |state| state.halted = halted);
    }

    /// What Herald does. `None` when it is done.
    pub fn voice(&self, phase: Option<(Phase, &str)>) {
        let mut state = self.lock();
        state.voice = phase.map(|(phase, caption)| Voice {
            phase,
            caption: caption.to_owned(),
        });
        self.show_presence(&mut state);
    }

    pub fn think(&self, effort: ThinkingEffort) {
        let mut state = self.lock();
        state.effort = Some(effort);
        self.show_presence(&mut state);
    }

    fn show_presence(&self, state: &mut State) {
        let now = presence(state);
        if state.shown.as_ref() != Some(&now) {
            self.bus.publish(None, Event::Presence(now.clone()));
            state.shown = Some(now);
        }
    }

    /// For `state.load`.
    pub fn load(&self, all: &mut Fields) {
        let state = self.lock();
        let part = json!({
            "messages": state.messages,
            "agents": state.agents,
            "files": state.files,
            "halted": state.halted,
            "presence": presence(&state),
        });
        all.extend(fields(part));
    }

    /// The state in a few lines, made by Crafter and not by a model.
    pub fn snapshot(&self, longest: usize) -> String {
        let state = self.lock();
        let mut lines = String::new();
        let mut add = |line: std::fmt::Arguments<'_>| {
            let _ = writeln!(lines, "{line}");
        };
        if state.halted {
            add(format_args!(
                "The user has stopped all work. Only the user can resume."
            ));
        }
        match &state.run {
            Some((_, title, run)) => {
                add(format_args!("Run \"{title}\": {}", name(run)));
            }
            None => add(format_args!("No run. The hive is idle.")),
        }
        for agent in &state.agents {
            add(format_args!(
                "{} ({}): {} {}",
                agent.name,
                agent.role,
                name(&agent.state),
                agent.task
            ));
        }
        let waiting: Vec<_> = state.messages.iter().filter(|m| waits(m)).collect();
        add(format_args!("Waiting for the user: {}", waiting.len()));
        for card in waiting.iter().take(5) {
            let (agent, action) = (text(card, "agent"), text(card, "action"));
            let why = match text(card, "reason") {
                "" => text(card, "justification"),
                reason => reason,
            };
            add(format_args!(
                "- {agent} asks to {action} {}. {why}",
                text(card, "path")
            ));
        }
        let errors = state.messages.iter().rev();
        for card in errors.filter(|m| m.kind == MessageKind::Error).take(2) {
            add(format_args!("Error: {}", text(card, "title")));
        }
        if lines.len() > longest {
            lines.truncate(lines.floor_char_boundary(longest));
            lines.push('…');
        }
        lines
    }
}

/// How serde calls it.
fn name(value: &impl serde::Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(name)) => name,
        _ => String::new(),
    }
}

/// The most important thing wins: a question to the user, then Herald's voice, then work.
fn presence(state: &State) -> Presence {
    let waiting = state.messages.iter().filter(|m| waits(m)).count() as u32;
    let working: Vec<_> = state
        .agents
        .iter()
        .filter(|agent| agent.state == AgentState::Working && agent.kind != "herald")
        .collect();
    let now = |phase, caption: String| Presence {
        phase,
        effort: ThinkingEffort::Easy,
        caption,
        tools_running: 0,
        attention: waiting,
        last_outcome: None,
        who: None,
    };
    if let Some(voice) = &state.voice {
        return now(voice.phase, voice.caption.clone());
    }
    if waiting > 0 {
        return now(Phase::Attention, format!("{waiting} waiting for you"));
    }
    if state.halted {
        return now(
            Phase::Idle,
            "Stopped. Nothing runs until you resume.".into(),
        );
    }
    if let Some(agent) = working.first() {
        return Presence {
            effort: state.effort.unwrap_or(ThinkingEffort::Normal),
            tools_running: working.len() as u32,
            who: Some(agent.id.clone()),
            ..now(Phase::Working, format!("{}: {}", agent.name, agent.task))
        };
    }
    now(Phase::Idle, "Ready. Nothing running.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SystemClock;

    fn board() -> Board {
        Board::new(Arc::new(EventBus::new(Arc::new(SystemClock), 64)))
    }

    #[test]
    fn what_was_said_can_be_loaded_again() {
        let board = board();
        let id = board.add(MessageKind::Text, json!({"agent": "herald", "text": "Hel"}));
        board.append(&id, "lo");
        board.patch(&id, json!({"private": true}));
        let gone = board.add(MessageKind::Typing, json!({}));
        board.remove(&gone);
        let mut all = Fields::new();
        board.load(&mut all);
        let messages = all["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["text"], "Hello");
        assert_eq!(messages[0]["private"], true);
    }

    #[test]
    fn a_question_to_the_user_shows_until_it_is_answered() {
        let board = board();
        let phase = || presence(&board.lock()).phase;
        assert_eq!(phase(), Phase::Idle);
        let ask = json!({"agent": "builder-1", "action": "edit", "path": "D:\\a.txt",
            "reason": "The task needs it.", "status": "pending"});
        let id = board.add(MessageKind::Approval, ask);
        assert_eq!(phase(), Phase::Attention);
        assert!(
            board
                .snapshot(1200)
                .contains("builder-1 asks to edit D:\\a.txt. The task")
        );
        board.voice(Some((Phase::Thinking, "Thinking")));
        assert_eq!(phase(), Phase::Thinking);
        board.voice(None);
        board.patch(&id, json!({"status": "approved"}));
        assert_eq!(phase(), Phase::Idle);
        assert!(board.snapshot(20).chars().count() <= 21);
    }
}
