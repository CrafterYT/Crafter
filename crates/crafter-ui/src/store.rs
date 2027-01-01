//! What the interface knows. Events from the core are the only thing that changes it,
//! apart from what is purely visual, such as which run is expanded.

use std::collections::{HashMap, HashSet, VecDeque};

use crafter_core::event::{
    Agent, AgentState, ChatMessage, Envelope, Event, Fields, FileActivity, FileState, Health,
    HealthLevel, HeraldState, MessageKind, NavBadges, Phase, Presence, ShowWhat, Target,
    ThinkingEffort,
};
use crafter_core::ids::{MessageId, RunId};
use crafter_core::model::EffortStatus;
use crafter_core::states::RunState;
use crafter_core::vault::VaultStatus;
use crafter_core::zones::Zones;
use jiff::Timestamp;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Older messages stay in the conversation note.
const MAX_MESSAGES: usize = 400;
const MAX_WRITES: usize = 12;

/// Parts of the interface that need new values.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Dirty {
    pub status: bool,
    pub chat: bool,
    pub hive: bool,
    pub files: bool,
    pub lists: bool,
    pub launch: bool,
    pub vault: bool,
    pub zones: bool,
}

impl Dirty {
    pub const ALL: Self = Self {
        status: true,
        chat: true,
        hive: true,
        files: true,
        lists: true,
        launch: true,
        vault: true,
        zones: true,
    };
}

#[derive(Debug)]
pub struct Message {
    pub inner: ChatMessage,
    pub at: Timestamp,
    /// Goes up with every change, so a view can keep what it built.
    pub revision: u64,
}

impl Message {
    pub fn text(&self, field: &str) -> &str {
        text(&self.inner.fields, field)
    }

    /// The run a card belongs to.
    pub fn group(&self) -> Option<&str> {
        self.inner.fields.get("group").and_then(Value::as_str)
    }

    fn is_pending(&self) -> bool {
        self.text("status") == "pending"
    }

    /// Approvals, locked-zone requests and held actions that still need an answer.
    pub fn waits_for_user(&self) -> bool {
        matches!(
            self.inner.kind,
            MessageKind::Approval | MessageKind::Access | MessageKind::Action
        ) && self.is_pending()
    }

    /// Stays in view while its run is collapsed.
    fn needs_user(&self) -> bool {
        self.waits_for_user()
            || (self.inner.kind == MessageKind::Error && self.text("status") == "needs-you")
    }
}

pub fn text<'a>(fields: &'a Fields, name: &str) -> &'a str {
    fields.get(name).and_then(Value::as_str).unwrap_or_default()
}

/// One line of the thread, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A message at this position. `inside` means it belongs to a run above it.
    Message { index: usize, inside: bool },
    /// The run goes on after someone spoke in between.
    Segment { id: String, run: String, open: bool },
}

#[derive(Debug, Clone)]
pub struct Run {
    pub id: RunId,
    pub title: String,
    pub state: RunState,
    pub started: Timestamp,
}

#[derive(Debug, Clone)]
pub struct Write {
    pub path: String,
    pub at: Timestamp,
}

#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub model: String,
    pub effort: Option<EffortStatus>,
}

pub struct Store {
    pub presence: Presence,
    pub halted: bool,
    pub health: Option<String>,
    pub herald: HeraldState,
    pub badges: NavBadges,
    pub agents: Vec<Agent>,
    files: HashMap<String, (u64, FileActivity)>,
    pub messages: Vec<Message>,
    index: HashMap<MessageId, usize>,
    /// The run the Hive page shows.
    pub run: Option<Run>,
    open_runs: HashSet<String>,
    /// Segments the user opened or closed on their own.
    segments: HashMap<String, bool>,
    pub writes: VecDeque<Write>,
    pub vault: VaultStatus,
    pub zones: Zones,
    /// A folder that was opened now and that no rule covers.
    pub unlisted: Option<String>,
    pub inbox: Vec<Fields>,
    /// What the user calls the voice in the chat.
    pub assistant: String,
    pub sheet: Vec<Fields>,
    pub connections: Vec<Fields>,
    pub others: Vec<Fields>,
    pub other_talks: Vec<Fields>,
    pub playbooks: Vec<Fields>,
    pub profile: Vec<Fields>,
    pub learned: Vec<Fields>,
    pub insights: Vec<Fields>,
    pub today: Vec<Fields>,
    pub days: Vec<Fields>,
    pub schedule: Vec<Fields>,
    pub captures: Vec<Fields>,
    pub models: Vec<Fields>,
    pub brief: Fields,
    pub yesterday: Vec<String>,
    pub recents: Vec<String>,
    pub launch: Vec<Fields>,
    pub keybinds: Vec<Fields>,
    pub project: Option<String>,
    /// Empty until there is a journal.
    pub journal: Fields,
    pub runtime: Fields,
    pub hive_model: Selection,
    pub herald_model: Selection,
    changes: u64,
    dirty: Dirty,
    notices: Vec<String>,
    to_open: Option<String>,
    pub private: bool,
    asked_to_show: Option<ShowWhat>,
    /// Characters Herald wrote since they were last counted.
    pub written: usize,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            presence: Presence {
                phase: Phase::Idle,
                effort: ThinkingEffort::Easy,
                caption: "Ready. Nothing running.".into(),
                tools_running: 0,
                attention: 0,
                last_outcome: None,
                who: None,
            },
            halted: false,
            health: None,
            herald: HeraldState::Ready,
            badges: NavBadges::default(),
            agents: Vec::new(),
            files: HashMap::new(),
            messages: Vec::new(),
            index: HashMap::new(),
            run: None,
            open_runs: HashSet::new(),
            segments: HashMap::new(),
            writes: VecDeque::new(),
            vault: VaultStatus::default(),
            zones: Zones::default(),
            unlisted: None,
            inbox: Vec::new(),
            assistant: "Crafter".into(),
            sheet: Vec::new(),
            connections: Vec::new(),
            others: Vec::new(),
            other_talks: Vec::new(),
            playbooks: Vec::new(),
            profile: Vec::new(),
            learned: Vec::new(),
            insights: Vec::new(),
            today: Vec::new(),
            days: Vec::new(),
            schedule: Vec::new(),
            captures: Vec::new(),
            models: Vec::new(),
            brief: Fields::new(),
            yesterday: Vec::new(),
            recents: Vec::new(),
            launch: Vec::new(),
            keybinds: Vec::new(),
            project: None,
            journal: Fields::new(),
            runtime: Fields::new(),
            hive_model: Selection::default(),
            herald_model: Selection::default(),
            changes: 0,
            dirty: Dirty::ALL,
            notices: Vec::new(),
            to_open: None,
            private: false,
            asked_to_show: None,
            written: 0,
        }
    }
}

impl Store {
    pub fn apply(&mut self, envelope: &Envelope) {
        self.changes += 1;
        match &envelope.event {
            Event::StateLoad(state) => self.load(state, envelope.ts),
            Event::Presence(presence) => {
                self.presence = presence.clone();
                self.dirty.status = true;
            }
            Event::AgentUpsert(agent) => {
                match self.agents.iter_mut().find(|a| a.id == agent.id) {
                    Some(old) => *old = (**agent).clone(),
                    None => self.agents.push((**agent).clone()),
                }
                self.dirty.hive = true;
                // The header of a collapsed run names who is working, and rows show names.
                self.dirty.chat = true;
            }
            Event::FileUpsert(file) => {
                self.files
                    .insert(file.path.clone(), (self.changes, file.clone()));
                self.dirty.files = true;
            }
            Event::FileRemove { path } => {
                self.files.remove(path);
                self.dirty.files = true;
            }
            Event::ChatAdd(message) => self.add_message(message.clone(), envelope.ts),
            Event::ChatPatch { id, patch } => self.patch_message(id, patch),
            Event::ChatAppend { id, text } => self.append(id, text),
            Event::ChatRemove { id } => {
                self.messages.retain(|m| m.inner.id != *id);
                self.reindex();
                self.dirty.chat = true;
            }
            Event::HeraldState { state, .. } => {
                self.herald = *state;
                self.dirty.hive = true;
            }
            Event::VaultWrite { path, .. } => {
                self.writes.push_front(Write {
                    path: path.clone(),
                    at: envelope.ts,
                });
                self.writes.truncate(MAX_WRITES);
                self.dirty.files = true;
                self.dirty.vault = true;
            }
            Event::ZonesStatus(zones) => {
                self.zones = zones.clone();
                self.dirty.zones = true;
            }
            Event::VaultStatus(status) => {
                self.vault = status.clone();
                self.dirty.vault = true;
            }
            Event::Run { id, title, state } => {
                let started = match &self.run {
                    Some(run) if run.id == *id => run.started,
                    _ => envelope.ts,
                };
                self.run = Some(Run {
                    id: id.clone(),
                    title: title.clone(),
                    state: *state,
                    started,
                });
                self.dirty.hive = true;
                self.dirty.status = true;
            }
            Event::Halt { halted } => {
                self.halted = *halted;
                self.dirty.status = true;
            }
            Event::ModelChanged {
                target,
                model,
                effort,
            } => {
                let selection = match target {
                    Target::Hive => &mut self.hive_model,
                    Target::Herald => &mut self.herald_model,
                };
                *selection = Selection {
                    model: model.clone(),
                    effort: Some(effort.clone()),
                };
                self.dirty.status = true;
            }
            Event::RuntimeStatus(status) => {
                self.runtime = status.clone();
                self.dirty.status = true;
            }
            Event::InboxUpsert(item) => {
                upsert(&mut self.inbox, item);
                self.dirty.lists = true;
            }
            Event::InboxRemove { id } => {
                self.inbox.retain(|item| text(item, "id") != id);
                self.dirty.lists = true;
            }
            Event::PlaybookUpsert(item) => {
                upsert(&mut self.playbooks, item);
                self.dirty.lists = true;
            }
            Event::ScheduleUpsert(item) => {
                upsert(&mut self.schedule, item);
                self.dirty.lists = true;
            }
            Event::ReminderDue { text, .. } => self.notices.push(format!("Reminder: {text}")),
            Event::JournalStatus(status) => {
                self.journal = status.clone();
                self.dirty.status = true;
            }
            Event::ProjectChanged(project) => {
                self.project = project
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                take(project, "recents", &mut self.recents);
                if project.get("listed") == Some(&Value::Bool(false)) {
                    self.unlisted.clone_from(&self.project);
                }
                self.dirty.launch = true;
                self.dirty.lists = true;
            }
            Event::LaunchUpsert(item) => {
                upsert(&mut self.launch, item);
                self.dirty.launch = true;
            }
            Event::LaunchRemove { id } => {
                self.launch.retain(|item| text(item, "id") != id);
                self.dirty.launch = true;
            }
            Event::KeybindChanged(bind) => {
                let action = text(bind, "action");
                let mut binds = self.keybinds.iter_mut();
                if let Some(old) = binds.find(|old| text(old, "action") == action) {
                    old.clone_from(bind);
                }
                self.dirty.launch = true;
            }
            Event::AppShow { what } => self.asked_to_show = Some(*what),
            Event::AppOpen { note } => self.to_open = Some(note.clone()),
            Event::PrivateMode { on } => {
                self.private = *on;
                self.dirty.status = true;
            }
            Event::AppNotice { text } => self.notices.push(text.clone()),
            Event::AppHealth(Health { level, message, .. }) => {
                self.health = (*level != HealthLevel::Ok).then(|| message.clone());
                self.dirty.status = true;
            }
            Event::NavBadges(badges) => {
                self.badges = *badges;
                self.dirty.status = true;
            }
            // The Terminal view takes these.
            Event::OutputLines { .. } | Event::TerminalTab(_) => {}
            // Shown by pages that arrive in later phases.
            Event::Checkpoint { .. }
            | Event::TaskState { .. }
            | Event::Busy { .. }
            | Event::JobRun(_)
            | Event::ConnectionStatus(_)
            | Event::UsageUpdate(_)
            | Event::ExtagentStatus(_)
            | Event::ExtagentSession(_)
            | Event::ResourceUsage(_) => {}
        }
    }

    /// Replaces the parts a `state.load` names and keeps the rest.
    fn load(&mut self, state: &Fields, at: Timestamp) {
        take(state, "presence", &mut self.presence);
        take(state, "halted", &mut self.halted);
        take(state, "badges", &mut self.badges);
        take(state, "agents", &mut self.agents);
        take(state, "inbox", &mut self.inbox);
        take(state, "assistant", &mut self.assistant);
        take(state, "sheet", &mut self.sheet);
        take(state, "connections", &mut self.connections);
        take(state, "otherAgents", &mut self.others);
        take(state, "otherSessions", &mut self.other_talks);
        take(state, "playbooks", &mut self.playbooks);
        take(state, "self", &mut self.profile);
        take(state, "learned", &mut self.learned);
        take(state, "insights", &mut self.insights);
        take(state, "today", &mut self.today);
        take(state, "days", &mut self.days);
        take(state, "schedule", &mut self.schedule);
        take(state, "captures", &mut self.captures);
        take(state, "models", &mut self.models);
        take(state, "brief", &mut self.brief);
        take(state, "yesterday", &mut self.yesterday);
        take(state, "recents", &mut self.recents);
        take(state, "launch", &mut self.launch);
        take(state, "keybinds", &mut self.keybinds);
        take(state, "project", &mut self.project);
        take(state, "runtime", &mut self.runtime);
        if state.contains_key("files") {
            let mut files: Vec<FileActivity> = Vec::new();
            take(state, "files", &mut files);
            let changes = self.changes;
            self.files = files
                .into_iter()
                .map(|file| (file.path.clone(), (changes, file)))
                .collect();
        }
        if state.contains_key("messages") {
            let mut messages: Vec<ChatMessage> = Vec::new();
            take(state, "messages", &mut messages);
            self.messages.clear();
            self.index.clear();
            for message in messages {
                self.add_message(message, at);
            }
        }
        self.dirty = Dirty::ALL;
    }

    fn add_message(&mut self, message: ChatMessage, at: Timestamp) {
        let id = message.id.clone();
        let message = Message {
            inner: message,
            at,
            revision: self.changes,
        };
        match self.index.get(&id) {
            Some(&index) => self.messages[index] = message,
            None => {
                self.index.insert(id, self.messages.len());
                self.messages.push(message);
            }
        }
        if self.messages.len() > MAX_MESSAGES {
            self.messages.remove(0);
            self.reindex();
        }
        self.dirty.chat = true;
        // The plan and timeline of the Hive page come from the run's cards.
        self.dirty.hive = true;
    }

    fn patch_message(&mut self, id: &MessageId, patch: &Fields) {
        let Some(&index) = self.index.get(id) else {
            return;
        };
        let message = &mut self.messages[index];
        for (name, value) in patch {
            message.inner.fields.insert(name.clone(), value.clone());
        }
        message.revision = self.changes;
        if message.inner.kind == MessageKind::Rungroup
            && let Some(collapsed) = patch.get("collapsed").and_then(Value::as_bool)
        {
            let run = message.text("run").to_owned();
            self.set_run_open(&run, !collapsed);
        }
        self.dirty.chat = true;
        self.dirty.hive = true;
    }

    fn append(&mut self, id: &MessageId, addition: &str) {
        let Some(&index) = self.index.get(id) else {
            return;
        };
        let message = &mut self.messages[index];
        if let Value::String(text) = message
            .inner
            .fields
            .entry("text")
            .or_insert_with(|| Value::String(String::new()))
        {
            text.push_str(addition);
        }
        message.revision = self.changes;
        self.written += addition.chars().count();
        self.dirty.chat = true;
    }

    fn reindex(&mut self) {
        self.index = self
            .messages
            .iter()
            .enumerate()
            .map(|(index, message)| (message.inner.id.clone(), index))
            .collect();
    }

    pub fn message(&self, id: &str) -> Option<&Message> {
        self.index
            .get(&MessageId::from(id))
            .map(|&index| &self.messages[index])
    }

    pub fn is_run_open(&self, run: &str) -> bool {
        self.open_runs.contains(run)
    }

    fn set_run_open(&mut self, run: &str, open: bool) {
        if open {
            self.open_runs.insert(run.to_owned());
        } else {
            self.open_runs.remove(run);
        }
        // The header speaks for all its segments again.
        self.segments.retain(|_, _| false);
        self.dirty.chat = true;
    }

    /// Opens or closes a run, or one continuation of it.
    pub fn toggle(&mut self, id: &str) {
        let segment = self.thread().into_iter().find_map(|row| match row {
            Row::Segment {
                id: found, open, ..
            } if found == id => Some(open),
            _ => None,
        });
        match segment {
            Some(open) => {
                self.segments.insert(id.to_owned(), !open);
                self.dirty.chat = true;
            }
            None => self.set_run_open(id, !self.is_run_open(id)),
        }
    }

    /// The rows to show, in time order. A run's cards sit below its header; when someone
    /// speaks in between, the run goes on in a new segment.
    pub fn thread(&self) -> Vec<Row> {
        let mut rows = Vec::with_capacity(self.messages.len());
        // The run whose cards would go at the bottom, and whether they show.
        let mut current: Option<(&str, bool)> = None;
        let mut pending_segment: Option<Row> = None;
        for (index, message) in self.messages.iter().enumerate() {
            let Some(group) = message.group() else {
                pending_segment = None;
                current = (message.inner.kind == MessageKind::Rungroup).then(|| {
                    let run = message.text("run");
                    (run, self.is_run_open(run))
                });
                rows.push(Row::Message {
                    index,
                    inside: false,
                });
                continue;
            };
            let open = match current {
                Some((run, open)) if run == group => open,
                _ => {
                    let id = format!("segment-{}", message.inner.id);
                    let open = *self.segments.get(&id).unwrap_or(&self.is_run_open(group));
                    pending_segment = Some(Row::Segment {
                        id,
                        run: group.to_owned(),
                        open,
                    });
                    current = Some((group, open));
                    open
                }
            };
            if open || message.needs_user() {
                // A closed segment shows only when something in it needs the user.
                rows.extend(pending_segment.take());
                rows.push(Row::Message {
                    index,
                    inside: true,
                });
            }
        }
        rows
    }

    pub fn waiting(&self) -> impl Iterator<Item = &Message> {
        self.messages.iter().filter(|m| m.waits_for_user())
    }

    /// Who is doing what, in a few words, for the header of a running run.
    pub fn live_line(&self) -> String {
        let busy = self.agents.iter().find(|a| {
            !matches!(a.kind.as_str(), "herald" | "king")
                && matches!(a.state, AgentState::Working | AgentState::Waiting)
        });
        match busy {
            Some(a) if a.state == AgentState::Waiting => format!("{} needs you", a.name),
            Some(a) => format!("{}: {}", a.name, a.task),
            None => "King is planning".into(),
        }
    }

    pub fn is_run_active(&self) -> bool {
        self.run.as_ref().is_some_and(|run| {
            !run.state.is_final() && !matches!(run.state, RunState::Interrupted | RunState::Paused)
        })
    }

    pub fn file_count(&self, filter: &str) -> usize {
        self.files
            .values()
            .filter(|(_, file)| matches(file, filter))
            .count()
    }

    /// Files that pass the filter and contain `query`, the latest change first.
    pub fn files(&self, filter: &str, query: &str) -> Vec<&FileActivity> {
        let query = query.trim().to_lowercase();
        let mut found: Vec<_> = self
            .files
            .values()
            .filter(|(_, file)| {
                matches(file, filter)
                    && (query.is_empty() || file.path.to_lowercase().contains(&query))
            })
            .collect();
        found.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
        found.into_iter().map(|(_, file)| file).collect()
    }

    pub fn take_dirty(&mut self) -> Dirty {
        std::mem::take(&mut self.dirty)
    }

    pub fn launch_item(&self, id: &str) -> Option<&Fields> {
        self.launch.iter().find(|item| text(item, "id") == id)
    }

    pub fn keybind(&self, action: &str) -> Option<&Fields> {
        self.keybinds
            .iter()
            .find(|bind| text(bind, "action") == action)
    }

    pub fn last_message(&self) -> Option<MessageId> {
        self.messages.last().map(|message| message.inner.id.clone())
    }

    /// What Herald wrote first after this message. Empty while there is nothing yet.
    pub fn herald_after(&self, id: Option<&MessageId>) -> &str {
        let start = id.and_then(|id| self.index.get(id)).map_or(0, |at| at + 1);
        let answer = self.messages[start..].iter().find(|message| {
            message.inner.kind == MessageKind::Text && message.text("agent") == "herald"
        });
        answer.map_or("", |message| message.text("text"))
    }

    /// The window another start of Crafter or a shortcut asked for.
    pub fn take_asked_to_show(&mut self) -> Option<ShowWhat> {
        self.asked_to_show.take()
    }

    pub fn take_to_open(&mut self) -> Option<String> {
        self.to_open.take()
    }

    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }
}

/// Replaces a value if the state names it.
fn take<T: DeserializeOwned>(state: &Fields, name: &str, into: &mut T) {
    let Some(value) = state.get(name) else { return };
    match T::deserialize(value) {
        Ok(value) => *into = value,
        Err(error) => tracing::warn!(part = name, %error, "part of the state ignored"),
    }
}

fn matches(file: &FileActivity, filter: &str) -> bool {
    match filter {
        "in-use" => file.state == FileState::InUse,
        "creating" => file.state == FileState::Creating,
        "planned" => file.state == FileState::Planned,
        "needs" => matches!(file.state, FileState::Awaiting | FileState::Blocked),
        "done" => file.state == FileState::Done,
        _ => true,
    }
}

fn upsert(list: &mut Vec<Fields>, item: &Fields) {
    let id = text(item, "id");
    match list.iter_mut().find(|old| text(old, "id") == id) {
        Some(old) => *old = item.clone(),
        None => list.push(item.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn apply(store: &mut Store, kind: &str, payload: Value) {
        let envelope =
            json!({"seq": 1, "ts": "2026-12-25T10:00:00Z", "type": kind, "payload": payload});
        store.apply(&serde_json::from_value(envelope).unwrap());
    }

    fn add(store: &mut Store, id: &str, kind: &str, group: Option<&str>, status: &str) {
        let mut message = json!({"id": id, "kind": kind, "status": status});
        if let Some(group) = group {
            message["group"] = json!(group);
        }
        if kind == "rungroup" {
            message["run"] = json!("run-1");
        }
        apply(store, "chat.add", message);
    }

    /// Row ids; cards inside a run start with a dot.
    fn shown(store: &Store) -> Vec<String> {
        store
            .thread()
            .into_iter()
            .map(|row| match row {
                Row::Message { index, inside } => {
                    let id = &store.messages[index].inner.id;
                    format!("{}{id}", if inside { "." } else { "" })
                }
                Row::Segment { id, .. } => id,
            })
            .collect()
    }

    fn run_with_an_interruption() -> Store {
        let mut store = Store::default();
        add(&mut store, "run", "rungroup", None, "running");
        add(&mut store, "plan", "plan", Some("run-1"), "");
        add(&mut store, "hello", "user", None, "");
        add(&mut store, "lesson", "lesson", Some("run-1"), "");
        add(&mut store, "ask", "approval", Some("run-1"), "pending");
        store
    }

    #[test]
    fn a_collapsed_run_shows_only_what_needs_the_user() {
        let mut store = run_with_an_interruption();
        assert_eq!(shown(&store), ["run", "hello", "segment-lesson", ".ask"]);
        apply(
            &mut store,
            "chat.patch",
            json!({"id": "ask", "patch": {"status": "resolved"}}),
        );
        assert_eq!(shown(&store), ["run", "hello"]);
    }

    #[test]
    fn an_open_run_keeps_time_order_across_interruptions() {
        let mut store = run_with_an_interruption();
        store.toggle("run-1");
        let all = ["run", ".plan", "hello", "segment-lesson", ".lesson", ".ask"];
        assert_eq!(shown(&store), all);
        // One segment closes on its own.
        store.toggle("segment-lesson");
        assert_eq!(
            shown(&store),
            ["run", ".plan", "hello", "segment-lesson", ".ask"]
        );
        // The core closes the run when it is done.
        apply(
            &mut store,
            "chat.patch",
            json!({"id": "run", "patch": {"collapsed": true}}),
        );
        assert_eq!(shown(&store), ["run", "hello", "segment-lesson", ".ask"]);
    }

    #[test]
    fn streamed_text_is_added_in_place() {
        let mut store = Store::default();
        add(&mut store, "m", "text", None, "");
        let before = store.message("m").unwrap().revision;
        for word in ["Hello ", "there"] {
            apply(&mut store, "chat.append", json!({"id": "m", "text": word}));
        }
        let message = store.message("m").unwrap();
        assert_eq!(message.text("text"), "Hello there");
        assert!(message.revision > before);
        assert_eq!(store.written, 11);
    }

    #[test]
    fn the_thread_is_bounded_and_still_finds_its_messages() {
        let mut store = Store::default();
        for i in 0..MAX_MESSAGES + 5 {
            add(&mut store, &format!("m{i}"), "text", None, "");
        }
        assert_eq!(store.messages.len(), MAX_MESSAGES);
        assert!(store.message("m4").is_none());
        assert_eq!(store.message("m5").unwrap().inner.id.0, "m5");
        apply(&mut store, "chat.remove", json!({"id": "m6"}));
        assert_eq!(store.message("m7").unwrap().inner.id.0, "m7");
    }

    #[test]
    fn a_reload_replaces_the_parts_it_names() {
        let mut store = run_with_an_interruption();
        apply(
            &mut store,
            "state.load",
            json!({"halted": true, "messages": [{"id": "new", "kind": "text"}], "agents": "broken"}),
        );
        assert!(store.halted);
        assert_eq!(shown(&store), ["new"]);
        assert!(store.agents.is_empty());
    }

    #[test]
    fn files_filter_and_put_the_latest_first() {
        let mut store = Store::default();
        for (path, state) in [
            ("D:\\a.rs", "done"),
            ("D:\\b.rs", "awaiting"),
            ("D:\\a.rs", "blocked"),
        ] {
            let file =
                json!({"path": path, "state": state, "agent": "x", "op": "edit", "zone": "green"});
            apply(&mut store, "file.upsert", file);
        }
        let paths = |filter, query| -> Vec<&str> {
            let found = store.files(filter, query).into_iter();
            found.map(|f| f.path.as_str()).collect()
        };
        assert_eq!(paths("needs", ""), ["D:\\a.rs", "D:\\b.rs"]);
        assert_eq!(paths("all", "B.RS"), ["D:\\b.rs"]);
        assert_eq!(store.file_count("done"), 0);
    }
}
